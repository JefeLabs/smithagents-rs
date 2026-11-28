//! The machine the limits read: CPU use, free memory and free disk space.

#[cfg(feature = "test-util")]
use std::collections::{HashMap, HashSet};
use std::path::Path;
#[cfg(feature = "test-util")]
use std::path::PathBuf;
#[cfg(feature = "test-util")]
use std::sync::{Arc, Condvar};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[cfg(feature = "test-util")]
use smithagents_core::limits::GIB;
use smithagents_core::limits::{DiskReading, MemoryReading};
use sysinfo::{MemoryRefreshKind, System, MINIMUM_CPU_UPDATE_INTERVAL};

/// Where the limits read the machine. The methods take `&self` and may be
/// called from several threads at once, so a disk that does not answer holds
/// up no other reading.
pub trait MachineProbe: Send + Sync + 'static {
    /// CPU use of the whole machine since the previous call (or since the probe was
    /// made), as a share of all cores, 0.0 to 100.0. `None`: it cannot be read.
    ///
    /// A figure needs time to measure over: [`SysinfoProbe`] answers `None`
    /// until [`sysinfo::MINIMUM_CPU_UPDATE_INTERVAL`] (200 ms on macOS and
    /// Linux) after it was made, and a call sooner than that after the
    /// previous one gives the previous figure again.
    fn cpu_percent(&self) -> Option<f32>;
    /// Memory a program can still get without swapping, and the machine's memory.
    fn memory(&self) -> Option<MemoryReading>;
    /// Space the daemon's user can still write on the disk that holds `path`, and its size.
    fn disk(&self, path: &Path) -> Option<DiskReading>;
}

/// The real machine: CPU and memory through `sysinfo`, disks through
/// `statvfs`.
pub struct SysinfoProbe {
    /// Only the CPU and memory readings take this lock; a disk read needs
    /// none.
    system: Mutex<System>,
    /// Just after the CPU starting point was taken.
    made: Instant,
}

impl SysinfoProbe {
    /// A probe whose first CPU reading covers the time since it was made:
    /// `sysinfo` measures CPU use between two refreshes, so the first is
    /// taken here.
    pub fn new() -> Self {
        let mut system = System::new();
        system.refresh_cpu_usage();
        Self {
            system: Mutex::new(system),
            // Taken after the refresh, so no CPU figure is given before
            // sysinfo itself measures one.
            made: Instant::now(),
        }
    }

    fn system(&self) -> MutexGuard<'_, System> {
        // A refresh that panicked is mended by the next one.
        self.system.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Default for SysinfoProbe {
    fn default() -> Self {
        Self::new()
    }
}

impl MachineProbe for SysinfoProbe {
    fn cpu_percent(&self) -> Option<f32> {
        let mut system = self.system();
        // Timed before the refresh: when enough time has passed now, the
        // refresh that follows is not ignored.
        let since_made = self.made.elapsed();
        system.refresh_cpu_usage();
        cpu_reading(since_made, system.cpus().len(), system.global_cpu_usage())
    }

    fn memory(&self) -> Option<MemoryReading> {
        let mut system = self.system();
        system.refresh_memory_specifics(MemoryRefreshKind::new().with_ram());
        memory_reading(
            system.available_memory(),
            system.used_memory(),
            system.total_memory(),
        )
    }

    fn disk(&self, path: &Path) -> Option<DiskReading> {
        let stats = fs2::statvfs(path).ok()?;
        disk_reading(stats.available_space(), stats.total_space())
    }
}

/// The CPU figure `sysinfo` gave, as a reading. `None` until more than
/// [`MINIMUM_CPU_UPDATE_INTERVAL`] has passed since the probe was made
/// (`sysinfo` ignores a refresh sooner than that after the previous one, so
/// until then the figure is the average since the machine started), when no
/// CPU could be read (the list is empty and the figure an unmeasured 0), or
/// when the figure is not a finite number. Else clamped to 0..=100.
fn cpu_reading(since_made: Duration, cpus: usize, percent: f32) -> Option<f32> {
    if since_made <= MINIMUM_CPU_UPDATE_INTERVAL || cpus == 0 || !percent.is_finite() {
        return None;
    }
    Some(percent.clamp(0.0, 100.0))
}

/// Memory's numbers as a reading: `None` when the total is 0, or when both
/// the available and the used memory are 0, the starting values `sysinfo`
/// keeps when its first read fails (a machine that is running uses some).
/// Nothing available while some is used is a reading: on macOS the figure is
/// derived and is 0 under heavy memory pressure, when a memory floor must
/// hold.
fn memory_reading(
    available_bytes: u64,
    used_bytes: u64,
    total_bytes: u64,
) -> Option<MemoryReading> {
    let unread = available_bytes == 0 && used_bytes == 0;
    (total_bytes > 0 && !unread).then_some(MemoryReading {
        available_bytes,
        total_bytes,
    })
}

/// A disk's numbers as a reading: `None` when its size is 0, as some network
/// and FUSE volumes always report. A full disk, 0 free of a known size, is a
/// reading.
fn disk_reading(available_bytes: u64, total_bytes: u64) -> Option<DiskReading> {
    (total_bytes > 0).then_some(DiskReading {
        available_bytes,
        total_bytes,
    })
}

/// A machine a test scripts: every answer is `None` until set. Clones share
/// one script, so a test keeps a handle on the probe it gave away.
#[cfg(feature = "test-util")]
#[derive(Clone, Default)]
pub struct ScriptedProbe {
    inner: Arc<Scripted>,
}

#[cfg(feature = "test-util")]
#[derive(Default)]
struct Scripted {
    script: Mutex<Script>,
    /// Woken when a folder's reads are released.
    released: Condvar,
}

#[cfg(feature = "test-util")]
#[derive(Default)]
struct Script {
    cpu: Option<f32>,
    memory: Option<MemoryReading>,
    /// The answer for every folder that has none of its own.
    disks: Option<DiskReading>,
    disk: HashMap<PathBuf, Option<DiskReading>>,
    /// Folders whose reads block until released.
    hung: HashSet<PathBuf>,
    reads: HashMap<PathBuf, usize>,
}

#[cfg(feature = "test-util")]
impl ScriptedProbe {
    /// CPU 100 %, memory 0 of 32 GiB free, every disk 0 of 1000 GiB free.
    pub fn starved() -> Self {
        Self::with(100.0, 0, 0)
    }

    /// CPU 10 %, memory 16 of 32 GiB free, every disk 500 of 1000 GiB free.
    pub fn plenty() -> Self {
        Self::with(10.0, 16, 500)
    }

    /// CPU at `cpu`, `memory_free_gib` of 32 GiB of memory free, and every
    /// disk `disk_free_gib` of 1000 GiB free.
    fn with(cpu: f32, memory_free_gib: u64, disk_free_gib: u64) -> Self {
        let probe = Self::default();
        probe.set_cpu(Some(cpu));
        probe.set_memory(Some(MemoryReading {
            available_bytes: memory_free_gib * GIB,
            total_bytes: 32 * GIB,
        }));
        probe.set_disks(Some(DiskReading {
            available_bytes: disk_free_gib * GIB,
            total_bytes: 1000 * GIB,
        }));
        probe
    }

    pub fn set_cpu(&self, percent: Option<f32>) {
        self.script().cpu = percent;
    }

    pub fn set_memory(&self, reading: Option<MemoryReading>) {
        self.script().memory = reading;
    }

    /// The answer for every folder that has none of its own.
    pub fn set_disks(&self, reading: Option<DiskReading>) {
        self.script().disks = reading;
    }

    pub fn set_disk(&self, folder: &Path, reading: Option<DiskReading>) {
        self.script().disk.insert(folder.to_path_buf(), reading);
    }

    /// Reads of `folder` block, from now until `release_disk(folder)`.
    pub fn hang_disk(&self, folder: &Path) {
        self.script().hung.insert(folder.to_path_buf());
    }

    pub fn release_disk(&self, folder: &Path) {
        self.script().hung.remove(folder);
        self.inner.released.notify_all();
    }

    /// How many times `disk` was asked about `folder`.
    pub fn disk_reads(&self, folder: &Path) -> usize {
        self.script().reads.get(folder).copied().unwrap_or(0)
    }

    fn script(&self) -> MutexGuard<'_, Script> {
        // Nothing under the lock can leave the script half written.
        self.inner.script.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(feature = "test-util")]
impl MachineProbe for ScriptedProbe {
    fn cpu_percent(&self) -> Option<f32> {
        self.script().cpu
    }

    fn memory(&self) -> Option<MemoryReading> {
        self.script().memory
    }

    fn disk(&self, path: &Path) -> Option<DiskReading> {
        let mut script = self.script();
        *script.reads.entry(path.to_path_buf()).or_default() += 1;
        // Waiting gives the lock up, so the other readings go on meanwhile.
        while script.hung.contains(path) {
            script = self
                .inner
                .released
                .wait(script)
                .unwrap_or_else(|e| e.into_inner());
        }
        script.disk.get(path).copied().unwrap_or(script.disks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithagents_core::limits::GIB;

    /// The only test that reads the real machine; it decides nothing else.
    #[test]
    fn sysinfo_answers_are_possible() {
        let probe = SysinfoProbe::new();
        let early = probe.cpu_percent();
        // Timed after the call: if too little time has passed even now, too
        // little had when it answered.
        if probe.made.elapsed() <= MINIMUM_CPU_UPDATE_INTERVAL {
            assert_eq!(early, None, "no CPU figure before it can be measured");
        }
        std::thread::sleep(
            MINIMUM_CPU_UPDATE_INTERVAL.saturating_sub(probe.made.elapsed())
                + Duration::from_millis(1),
        );
        if let Some(p) = probe.cpu_percent() {
            assert!((0.0..=100.0).contains(&p), "{p}");
        }
        if let Some(m) = probe.memory() {
            assert!(m.available_bytes <= m.total_bytes && m.total_bytes > 0);
        }
        let dir = tempfile::tempdir().unwrap();
        let d = probe
            .disk(dir.path())
            .expect("a temporary folder's disk can be read");
        assert!(d.available_bytes <= d.total_bytes);
        assert_eq!(probe.disk(&dir.path().join("gone")), None);
    }

    #[test]
    fn a_cpu_figure_is_given_only_once_it_can_be_measured() {
        let soon = MINIMUM_CPU_UPDATE_INTERVAL;
        let later = MINIMUM_CPU_UPDATE_INTERVAL + Duration::from_millis(1);
        // Until then sysinfo still holds the average since the machine started.
        assert_eq!(cpu_reading(soon, 8, 42.0), None);
        assert_eq!(cpu_reading(later, 8, 42.0), Some(42.0));
        // No CPU could be read: the 0 is nobody's measure.
        assert_eq!(cpu_reading(later, 0, 0.0), None);
        assert_eq!(cpu_reading(later, 8, f32::NAN), None);
        assert_eq!(cpu_reading(later, 8, f32::INFINITY), None);
        assert_eq!(cpu_reading(later, 8, 100.5), Some(100.0));
        assert_eq!(cpu_reading(later, 8, -0.5), Some(0.0));
    }

    #[test]
    fn numbers_a_failed_read_leaves_are_no_reading() {
        assert_eq!(
            memory_reading(16 * GIB, 16 * GIB, 32 * GIB),
            Some(MemoryReading {
                available_bytes: 16 * GIB,
                total_bytes: 32 * GIB,
            })
        );
        // Nothing available under heavy pressure is a reading, the one a
        // memory floor holds on; nothing available and nothing used is the
        // starting 0 of a read that failed.
        assert_eq!(
            memory_reading(0, 32 * GIB, 32 * GIB),
            Some(MemoryReading {
                available_bytes: 0,
                total_bytes: 32 * GIB,
            })
        );
        assert_eq!(memory_reading(0, 0, 32 * GIB), None);
        assert_eq!(memory_reading(16 * GIB, 16 * GIB, 0), None);
        assert_eq!(memory_reading(0, 0, 0), None);
        // A full disk is a reading; a disk with no size is not.
        assert_eq!(
            disk_reading(0, 1000 * GIB),
            Some(DiskReading {
                available_bytes: 0,
                total_bytes: 1000 * GIB,
            })
        );
        assert_eq!(disk_reading(0, 0), None);
        assert_eq!(disk_reading(5, 0), None);
    }

    #[cfg(feature = "test-util")]
    #[test]
    fn a_scripted_probe_answers_per_folder_and_counts_reads() {
        let probe = ScriptedProbe::default();
        let (x, y, z) = (Path::new("/x"), Path::new("/y"), Path::new("/z"));
        assert_eq!(probe.cpu_percent(), None);
        assert_eq!(probe.memory(), None);
        assert_eq!(probe.disk(z), None);

        let a = DiskReading {
            available_bytes: 1,
            total_bytes: 10,
        };
        let b = DiskReading {
            available_bytes: 2,
            total_bytes: 20,
        };
        probe.set_disks(Some(a));
        probe.set_disk(x, Some(b));
        probe.set_disk(y, None);
        assert_eq!(probe.disk(x), Some(b));
        assert_eq!(probe.disk(y), None);
        assert_eq!(probe.disk(z), Some(a));
        assert_eq!(probe.disk_reads(x), 1);
        assert_eq!(probe.disk_reads(z), 2);

        let clone = probe.clone();
        clone.set_cpu(Some(42.0));
        clone.set_disk(z, Some(b));
        assert_eq!(probe.cpu_percent(), Some(42.0));
        assert_eq!(probe.disk(z), Some(b));
        assert_eq!(clone.disk_reads(z), 3);
    }

    #[cfg(feature = "test-util")]
    #[test]
    fn a_hung_disk_answers_once_released_and_holds_up_nothing_else() {
        let probe = ScriptedProbe::plenty();
        let home = Path::new("/home-of-the-daemon");
        probe.hang_disk(home);
        let read = std::thread::spawn({
            let probe = probe.clone();
            move || probe.disk(Path::new("/home-of-the-daemon"))
        });
        while probe.disk_reads(home) == 0 {
            std::thread::yield_now();
        }
        assert_eq!(probe.cpu_percent(), Some(10.0));
        assert_eq!(
            probe.memory(),
            Some(MemoryReading {
                available_bytes: 16 * GIB,
                total_bytes: 32 * GIB,
            })
        );
        assert!(probe.disk(Path::new("/elsewhere")).is_some());
        assert!(!read.is_finished(), "the hung read still waits");

        probe.release_disk(home);
        assert_eq!(
            read.join().unwrap(),
            Some(DiskReading {
                available_bytes: 500 * GIB,
                total_bytes: 1000 * GIB,
            })
        );
    }

    #[cfg(feature = "test-util")]
    #[test]
    fn a_starved_machine_has_nothing_free() {
        let probe = ScriptedProbe::starved();
        assert_eq!(probe.cpu_percent(), Some(100.0));
        assert_eq!(
            probe.memory(),
            Some(MemoryReading {
                available_bytes: 0,
                total_bytes: 32 * GIB,
            })
        );
        assert_eq!(
            probe.disk(Path::new("/any")),
            Some(DiskReading {
                available_bytes: 0,
                total_bytes: 1000 * GIB,
            })
        );
    }
}
