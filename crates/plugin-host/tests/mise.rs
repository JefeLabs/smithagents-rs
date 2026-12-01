//! Installing mise when an install finds none: downloaded from a loopback
//! stand-in this test runs, checked against its size and SHA-256, placed as
//! one file in `~/.local/bin` of a temporary home, and proved by running it.
//!
//! Every installer here is `MiseInstaller::loopback(<the stand-in's port>,
//! <a table the test makes>, <a TempDir>)`: no test reads `HOME`, none asks
//! a `published` installer to install, and no request leaves 127.0.0.1. The
//! file a test downloads and proves is a shell script the stand-in serves,
//! never a real mise; it runs nothing installed on the machine but `sh`.
#![cfg(unix)]

mod common;

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use common::stand_in::{names_in, release_of, served_mise, Reply, StandIn};
use smithagents_core::plugin::MISE_INSTALL_STARTED;
use smithagents_plugin_host::{
    MiseFolder, MiseInstallError, MiseInstaller, Unproved, WriteReason, MISE_VERSION,
};
use tempfile::TempDir;

/// The fake mise's `--version` line, as mise prints its own.
const VERSION_LINE: &str = "2026.11.9 macos-arm64 (2026-11-16)";

fn bin(home: &Path) -> PathBuf {
    home.join(".local/bin")
}

/// The permission bits of `path` itself (a link is not followed).
fn mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path).unwrap().mode() & 0o7777
}

fn set_mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn is_root() -> bool {
    rustix::process::geteuid().is_root()
}

/// A stand-in serving one fake mise, the log its runs write, and a loopback
/// installer for `home` whose table holds the fake's bytes.
struct Served {
    stand: StandIn,
    log: PathBuf,
    mise: MiseInstaller,
    _work: TempDir,
}

async fn served(home: &Path, then: &str) -> Served {
    let work = TempDir::new().unwrap();
    let log = work.path().join("mise.log");
    let bytes = served_mise(&log, VERSION_LINE, then);
    let file = bytes.clone();
    let stand = StandIn::start(move |_| Reply::File(file.clone())).await;
    let mise = MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.into());
    Served {
        stand,
        log,
        mise,
        _work: work,
    }
}

/// Everything this test binary logs, every crate at `TRACE` (global: one
/// subscriber per test binary).
fn logs() -> &'static Logs {
    static LOGS: OnceLock<Logs> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs = Logs::default();
        let sink = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(move || sink.clone())
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("the only global subscriber");
        logs
    })
}

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<u8>>>);

impl Logs {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

impl std::io::Write for Logs {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What a test compares before and after: a name's kind, mode, length,
/// modified time, link target and bytes (links not followed but for the
/// bytes).
fn snapshot(path: &Path) -> String {
    let meta = std::fs::symlink_metadata(path).unwrap();
    format!(
        "{:?} {:o} {} {:?} {:?} {:?}",
        meta.file_type(),
        meta.mode(),
        meta.len(),
        meta.modified().unwrap(),
        std::fs::read_link(path).ok(),
        std::fs::read(path).ok(),
    )
}

#[tokio::test]
async fn a_missing_mise_is_downloaded_checked_placed_and_proved() {
    let (home, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let log = work.path().join("mise.log");
    let bytes = served_mise(
        &log,
        &format!("{MISE_VERSION} macos-arm64 (2026-11-16)"),
        "exit 0",
    );
    let file = bytes.clone();
    let stand = StandIn::start(move |_| Reply::File(file.clone())).await;
    let mise = MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.path().into());

    let placed = mise.install().await.unwrap();

    let bin = bin(home.path());
    assert_eq!(placed, bin.join("mise"));
    assert_eq!(std::fs::read(&placed).unwrap(), bytes);
    assert_eq!(mode(&placed), 0o755);
    assert_eq!(
        (mode(&home.path().join(".local")), mode(&bin)),
        (0o755, 0o755),
        "made, so 0755"
    );
    assert_eq!(names_in(&bin), ["mise"], "no .part left");
    assert_eq!(stand.paths(), [format!("/v{MISE_VERSION}/mise-test")]);
    let head = stand.heads()[0].to_ascii_lowercase();
    for header in ["authorization:", "cookie:", "proxy-authorization:"] {
        assert!(!head.contains(header), "{head}");
    }
    assert!(head.contains("user-agent: smithagents/"), "{head}");
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "--version\n",
        "proved, nothing else run"
    );
    let seen = std::fs::read_to_string(work.path().join("mise.log.env")).unwrap();
    let seen: Vec<&str> = seen.lines().collect();
    assert_eq!(seen.len(), 3, "{seen:?}");
    for (line, want) in seen.into_iter().zip([
        "MISE_NOT_FOUND_AUTO_INSTALL=false",
        "MISE_DISABLE_UPDATE_WARNING=1",
        "MISE_STATE_DIR=/dev/null/mise",
    ]) {
        assert_eq!(line, want, "the proof runs as every check runs");
    }
}

#[tokio::test]
async fn a_file_that_is_not_the_published_one_is_deleted_and_never_run() {
    let work = TempDir::new().unwrap();
    let log = work.path().join("mise.log");
    let bytes = served_mise(&log, VERSION_LINE, "exit 0");
    // One byte of its version line changed: `(2026-11-16)` becomes `(2026-11-17)`.
    let mut changed = bytes.clone();
    let at = changed
        .windows(VERSION_LINE.len())
        .position(|w| w == VERSION_LINE.as_bytes())
        .unwrap()
        + VERSION_LINE.len()
        - 2;
    changed[at] = b'7';
    let half = bytes[..bytes.len() / 2].to_vec();
    for reply in [Reply::File(changed), Reply::Chunked(half)] {
        let home = TempDir::new().unwrap();
        let reply = Mutex::new(Some(reply));
        let stand = StandIn::start(move |_| reply.lock().unwrap().take().unwrap()).await;
        let mise =
            MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.path().into());

        let err = mise.install().await.unwrap_err();

        assert_eq!(err, MiseInstallError::Checksum);
        assert_eq!(
            err.to_string(),
            "the mise 2026.11.9 that was downloaded is not the file mise published (its SHA-256 differs), so it was deleted; nothing was installed"
        );
        assert_eq!(names_in(&bin(home.path())), Vec::<String>::new());
        assert!(!log.exists(), "never run");
    }
}

#[tokio::test]
async fn a_body_longer_than_the_published_file_is_refused() {
    let work = TempDir::new().unwrap();
    let log = work.path().join("mise.log");
    let bytes = served_mise(&log, VERSION_LINE, "exit 0");
    let longer = [bytes.as_slice(), b"\n"].concat();
    // Refused at its `Content-Length`, then stopped one byte past the size.
    for reply in [Reply::File(longer.clone()), Reply::Chunked(longer)] {
        let home = TempDir::new().unwrap();
        let reply = Mutex::new(Some(reply));
        let stand = StandIn::start(move |_| reply.lock().unwrap().take().unwrap()).await;
        let mise =
            MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.path().into());

        let err = mise.install().await.unwrap_err();

        assert_eq!(err, MiseInstallError::TooLarge);
        assert_eq!(
            err.to_string(),
            "mise 2026.11.9 could not be downloaded: it was larger than the file mise published; nothing was installed"
        );
        assert_eq!(names_in(&bin(home.path())), Vec::<String>::new());
        assert!(!log.exists(), "never run");
    }
}

#[tokio::test]
async fn an_http_status_answers_its_sentence() {
    let logs = logs();
    let work = TempDir::new().unwrap();
    let bytes = served_mise(&work.path().join("mise.log"), VERSION_LINE, "exit 0");
    for (code, reason) in [(404, "Not Found"), (500, "Internal Server Error")] {
        let home = TempDir::new().unwrap();
        let stand = StandIn::start(move |_| Reply::Status(code, reason)).await;
        let mise =
            MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.path().into());

        let err = mise.install().await.unwrap_err();

        assert_eq!(err, MiseInstallError::Status(code));
        assert_eq!(
            err.to_string(),
            format!(
                "mise 2026.11.9 could not be downloaded (HTTP status {code}); nothing was installed"
            )
        );
        assert!(!format!("{err:?}").contains("5ecret"), "{err:?}");
        assert!(!err.to_string().contains("5ecret"), "{err}");
        assert_eq!(names_in(&bin(home.path())), Vec::<String>::new());
    }
    assert!(!logs.text().contains("5ecret"));
}

#[tokio::test]
async fn a_connection_that_fails_answers_its_sentence() {
    let work = TempDir::new().unwrap();
    let bytes = served_mise(&work.path().join("mise.log"), VERSION_LINE, "exit 0");
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let cut = Reply::CutShort {
        length: bytes.len() as u64,
        sent: bytes[..bytes.len() / 2].to_vec(),
    };
    let cut = Mutex::new(Some(cut));
    let stand = StandIn::start(move |_| cut.lock().unwrap().take().unwrap()).await;
    for port in [closed, stand.port] {
        let home = TempDir::new().unwrap();
        let mise = MiseInstaller::loopback(port, vec![release_of(&bytes)], home.path().into());

        let err = mise.install().await.unwrap_err();

        assert_eq!(err, MiseInstallError::Connection, "port {port}");
        assert_eq!(
            err.to_string(),
            "mise 2026.11.9 could not be downloaded (the connection failed); nothing was installed"
        );
        assert_eq!(names_in(&bin(home.path())), Vec::<String>::new());
    }
}

// What it proves: that the download's time limit is answered `TimedOut`, is
// ten minutes on the paused clock, and leaves nothing behind. A paused clock
// skips ahead as soon as the runtime waits on the loopback connection, so the
// limit may fire before the stand-in has read the request: this test does
// not claim that a stall in mid-body is what was cut.
#[tokio::test(start_paused = true)]
async fn a_download_that_passes_ten_minutes_is_stopped() {
    let (home, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let bytes = served_mise(&work.path().join("mise.log"), VERSION_LINE, "exit 0");
    let stall = Mutex::new(Some(Reply::Stall {
        length: bytes.len() as u64,
        sent: bytes[..10].to_vec(),
    }));
    let stand = StandIn::start(move |_| stall.lock().unwrap().take().unwrap()).await;
    let mise = MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.path().into());
    let began = tokio::time::Instant::now();

    let err = mise.install().await.unwrap_err();

    assert!(
        began.elapsed() >= Duration::from_secs(600),
        "the paused clock advanced {:?}",
        began.elapsed()
    );
    assert_eq!(err, MiseInstallError::TimedOut);
    assert_eq!(
        err.to_string(),
        "mise 2026.11.9 could not be downloaded within 10 minutes; nothing was installed"
    );
    assert_eq!(names_in(&bin(home.path())), Vec::<String>::new());
}

#[tokio::test]
async fn a_redirect_is_followed_only_to_the_base_itself_or_to_https() {
    let first = format!("/v{MISE_VERSION}/mise-test");

    // To the base's own origin: followed.
    let home = TempDir::new().unwrap();
    let work = TempDir::new().unwrap();
    let bytes = served_mise(&work.path().join("mise.log"), VERSION_LINE, "exit 0");
    let (file, at) = (bytes.clone(), first.clone());
    let stand = StandIn::start(move |path| {
        if path == at {
            Reply::Redirect("/moved/mise-test".into())
        } else {
            Reply::File(file.clone())
        }
    })
    .await;
    let mise = MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.path().into());
    assert_eq!(mise.install().await.unwrap(), bin(home.path()).join("mise"));
    assert_eq!(stand.paths(), [first.clone(), "/moved/mise-test".into()]);

    // To another origin over `http`: not followed, answered by its status.
    let home = TempDir::new().unwrap();
    let file = bytes.clone();
    let other = StandIn::start(move |_| Reply::File(file.clone())).await;
    let elsewhere = format!("http://127.0.0.1:{}/elsewhere", other.port);
    let stand = StandIn::start(move |_| Reply::Redirect(elsewhere.clone())).await;
    let mise = MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.path().into());

    let err = mise.install().await.unwrap_err();

    assert_eq!(err, MiseInstallError::Status(302));
    assert_eq!(stand.paths(), [first]);
    assert_eq!(other.paths(), Vec::<String>::new());
    assert_eq!(names_in(&bin(home.path())), Vec::<String>::new());
}

#[tokio::test]
async fn something_named_mise_already_there_is_never_replaced() {
    let work = TempDir::new().unwrap();
    let script = work.path().join("persons-mise");
    std::fs::write(&script, "#!/bin/sh\necho the person's own\n").unwrap();
    set_mode(&script, 0o755);
    let kinds = [
        "the person's own script",
        "a file others can write",
        "a link to that script",
        "a dangling link",
        "an empty folder",
    ];
    for kind in kinds {
        let home = TempDir::new().unwrap();
        let served = served(home.path(), "exit 0").await;
        let bin = bin(home.path());
        std::fs::create_dir_all(&bin).unwrap();
        let mise = bin.join("mise");
        match kind {
            "the person's own script" => {
                std::fs::write(&mise, "#!/bin/sh\necho the person's own\n").unwrap();
                set_mode(&mise, 0o755);
            }
            "a file others can write" => {
                std::fs::write(&mise, "#!/bin/sh\necho anyone's\n").unwrap();
                set_mode(&mise, 0o777);
            }
            "a link to that script" => std::os::unix::fs::symlink(&script, &mise).unwrap(),
            "a dangling link" => {
                std::os::unix::fs::symlink(work.path().join("not-there"), &mise).unwrap()
            }
            _ => std::fs::create_dir(&mise).unwrap(),
        }
        let before = (snapshot(&mise), names_in(&bin), snapshot(&script));

        let err = served.mise.install().await.unwrap_err();

        assert_eq!(err, MiseInstallError::Write(WriteReason::NotOurs), "{kind}");
        assert_eq!(
            err.to_string(),
            "mise could not be written to ~/.local/bin (a file named mise is there that the daemon does not run); nothing was installed"
        );
        assert_eq!(
            (snapshot(&mise), names_in(&bin), snapshot(&script)),
            before,
            "{kind}"
        );
        assert_eq!(served.stand.paths(), Vec::<String>::new(), "{kind}");
        assert!(!served.log.exists(), "{kind}");
    }
}

#[tokio::test]
async fn one_that_appears_during_the_download_is_left_as_it_is() {
    let home = TempDir::new().unwrap();
    let work = TempDir::new().unwrap();
    let log = work.path().join("mise.log");
    let bytes = served_mise(&log, VERSION_LINE, "exit 0");
    let mise = bin(home.path()).join("mise");
    let (file, at) = (bytes.clone(), mise.clone());
    let stand = StandIn::start(move |_| {
        std::fs::write(&at, "#!/bin/sh\necho the person's own\n").unwrap();
        set_mode(&at, 0o755);
        Reply::File(file.clone())
    })
    .await;
    let installer =
        MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.path().into());

    let err = installer.install().await.unwrap_err();

    assert_eq!(err, MiseInstallError::Write(WriteReason::NotOurs));
    assert_eq!(
        std::fs::read_to_string(&mise).unwrap(),
        "#!/bin/sh\necho the person's own\n"
    );
    assert_eq!(mode(&mise), 0o755);
    assert_eq!(names_in(&bin(home.path())), ["mise"], "no .part");
    assert!(!log.exists(), "never run");
}

#[tokio::test]
async fn nothing_else_in_the_person_s_folder_is_touched() {
    let home = TempDir::new().unwrap();
    let local = home.path().join(".local");
    let bin = bin(home.path());
    std::fs::create_dir_all(&bin).unwrap();
    set_mode(&local, 0o700);
    set_mode(&bin, 0o750);
    let other = bin.join("other");
    std::fs::write(&other, "the person's own file\n").unwrap();
    set_mode(&other, 0o700);
    let made_up = SystemTime::UNIX_EPOCH + Duration::from_secs(1_234_567_890);
    std::fs::File::options()
        .write(true)
        .open(&other)
        .unwrap()
        .set_modified(made_up)
        .unwrap();
    let served = served(home.path(), "exit 0").await;

    served.mise.install().await.unwrap();

    assert_eq!(mode(&local), 0o700);
    assert_eq!(mode(&bin), 0o750);
    assert_eq!(
        std::fs::read_to_string(&other).unwrap(),
        "the person's own file\n"
    );
    assert_eq!(mode(&other), 0o700);
    assert_eq!(
        std::fs::metadata(&other).unwrap().modified().unwrap(),
        made_up
    );
    assert_eq!(names_in(&bin), ["mise", "other"]);
}

#[tokio::test]
async fn a_folder_the_daemon_cannot_write_answers_permission_denied() {
    if is_root() {
        // Root writes into a folder whatever its mode: there is no refusal to see.
        return;
    }
    let home = TempDir::new().unwrap();
    let bin = bin(home.path());
    std::fs::create_dir_all(&bin).unwrap();
    set_mode(&bin, 0o555);
    let served = served(home.path(), "exit 0").await;

    let err = served.mise.install().await.unwrap_err();

    assert_eq!(err, MiseInstallError::Write(WriteReason::PermissionDenied));
    assert_eq!(
        err.to_string(),
        "mise could not be written to ~/.local/bin (permission denied); nothing was installed"
    );
    assert_eq!(names_in(&bin), Vec::<String>::new());
    assert_eq!(mode(&bin), 0o555);
    assert_eq!(served.stand.paths(), Vec::<String>::new());
    // So that the TempDir can be removed.
    set_mode(&bin, 0o755);
}

#[tokio::test]
async fn a_folder_others_can_write_is_refused() {
    let home = TempDir::new().unwrap();
    let folder = bin(home.path());
    std::fs::create_dir_all(&folder).unwrap();
    set_mode(&folder, 0o777);
    let wide = served(home.path(), "exit 0").await;

    let err = wide.mise.install().await.unwrap_err();

    assert_eq!(
        err,
        MiseInstallError::Write(WriteReason::OthersCanWrite(MiseFolder::Bin))
    );
    assert_eq!(
        err.to_string(),
        "mise could not be written to ~/.local/bin (other users can write ~/.local/bin); nothing was installed"
    );
    assert_eq!(names_in(&folder), Vec::<String>::new());
    assert_eq!(mode(&folder), 0o777);
    assert_eq!(wide.stand.paths(), Vec::<String>::new());

    // A `~/.local/bin` that is a dangling link is no folder at all.
    let home = TempDir::new().unwrap();
    let link = bin(home.path());
    std::fs::create_dir(home.path().join(".local")).unwrap();
    std::os::unix::fs::symlink(home.path().join("not-there"), &link).unwrap();
    let before = snapshot(&link);
    let dangling = served(home.path(), "exit 0").await;

    let err = dangling.mise.install().await.unwrap_err();

    assert_eq!(err, MiseInstallError::Write(WriteReason::FileSystem));
    assert_eq!(
        err.to_string(),
        "mise could not be written to ~/.local/bin (a file system error); nothing was installed"
    );
    assert_eq!(snapshot(&link), before);
    assert!(!home.path().join("not-there").exists());
    assert_eq!(names_in(&home.path().join(".local")), ["bin"]);
    assert_eq!(dangling.stand.paths(), Vec::<String>::new());
}

#[tokio::test]
async fn a_home_that_is_not_there_is_no_home() {
    let dir = TempDir::new().unwrap();
    let not_there = dir.path().join("not-there");
    let a_file = dir.path().join("a-file");
    std::fs::write(&a_file, "not a folder\n").unwrap();
    for home in [&not_there, &a_file] {
        let served = served(home, "exit 0").await;

        let err = served.mise.install().await.unwrap_err();

        assert_eq!(err, MiseInstallError::Write(WriteReason::NoHome));
        assert_eq!(
            err.to_string(),
            "mise could not be written to ~/.local/bin (the daemon has no home folder); nothing was installed"
        );
        assert_eq!(served.mise.check_destination(), Err(err));
        assert_eq!(served.stand.paths(), Vec::<String>::new());
    }
    assert!(!not_there.exists());
    assert_eq!(std::fs::read_to_string(&a_file).unwrap(), "not a folder\n");
    assert_eq!(names_in(dir.path()), ["a-file"]);
}

#[tokio::test]
async fn a_mise_that_does_not_prove_itself_is_removed() {
    let logs = logs();
    // Its `--version` names another version.
    let work = TempDir::new().unwrap();
    let log = work.path().join("mise.log");
    let other = served_mise(&log, "9.9.9 other", "exit 0");
    // Its interpreter does not exist: it cannot start at all.
    let no_shell = String::from_utf8(other.clone())
        .unwrap()
        .replacen("#!/bin/sh", "#!/nonexistent/interpreter", 1)
        .into_bytes();
    for (bytes, ran) in [(other, true), (no_shell, false)] {
        let home = TempDir::new().unwrap();
        let file = bytes.clone();
        let stand = StandIn::start(move |_| Reply::File(file.clone())).await;
        let mise =
            MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.path().into());

        let err = mise.install().await.unwrap_err();

        assert_eq!(err, MiseInstallError::Proof(Unproved::Removed));
        assert_eq!(
            err.to_string(),
            "mise 2026.11.9 was written to ~/.local/bin but does not run on this runtime, so it was removed; nothing was installed"
        );
        assert_eq!(names_in(&bin(home.path())), Vec::<String>::new());
        if ran {
            assert_eq!(
                std::fs::read_to_string(&log).unwrap(),
                "--version\n",
                "proved, never used"
            );
        }
    }
    assert!(logs.text().contains("proof=removed"), "{}", logs.text());
}

#[tokio::test]
async fn the_log_names_no_path_but_the_folder() {
    let logs = logs();
    // A whole install.
    let installed = TempDir::new().unwrap();
    served(installed.path(), "exit 0")
        .await
        .mise
        .install()
        .await
        .unwrap();
    // A refusal: something named mise is there.
    let refused = TempDir::new().unwrap();
    std::fs::create_dir_all(bin(refused.path()).join("mise")).unwrap();
    let err = served(refused.path(), "exit 0")
        .await
        .mise
        .install()
        .await
        .unwrap_err();
    assert_eq!(err, MiseInstallError::Write(WriteReason::NotOurs));
    // A failure: the file is not the published one.
    let failed = TempDir::new().unwrap();
    let work = TempDir::new().unwrap();
    let bytes = served_mise(&work.path().join("mise.log"), VERSION_LINE, "exit 0");
    let stand = StandIn::start(|_| Reply::File(b"#!/bin/sh\nexit 0\n".to_vec())).await;
    let mise = MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], failed.path().into());
    assert_eq!(mise.install().await, Err(MiseInstallError::Checksum));

    let text = logs.text();
    // The capture works: the installer's own lines are in it.
    assert!(
        text.contains("mise 2026.11.9 was installed into ~/.local/bin"),
        "{text}"
    );
    assert!(text.contains("step=write"), "{text}");
    assert!(text.contains("step=checksum"), "{text}");
    let own: Vec<&str> = text
        .lines()
        .filter(|line| line.contains(" smithagents_plugin_host"))
        .collect();
    assert!(!own.is_empty(), "{text}");
    for home in [&installed, &refused, &failed, &work] {
        let path = home.path().to_string_lossy();
        assert!(!own.iter().any(|line| line.contains(&*path)), "{own:#?}");
    }
    assert!(
        !own.iter().any(|line| line.contains("127.0.0.1")),
        "{own:#?}"
    );
    // Only the published installer announces an install.
    assert!(!text.contains(MISE_INSTALL_STARTED), "{text}");
}

// A `.part` swapped for another file during the download, as another program
// of the user's could: the verified file is no longer at that name, so
// nothing is named mise, nothing runs, and the other file is left as it is.
#[tokio::test]
async fn a_part_file_replaced_during_the_download_is_never_named_mise() {
    let (home, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let log = work.path().join("mise.log");
    let bytes = served_mise(&log, VERSION_LINE, "exit 0");
    let folder = bin(home.path());
    let swapped = Arc::new(Mutex::new(None::<PathBuf>));
    let (file, at, seen) = (bytes.clone(), folder.clone(), swapped.clone());
    let stand = StandIn::start(move |_| {
        let part = names_in(&at)
            .into_iter()
            .find(|name| name.starts_with(".mise-"))
            .map(|name| at.join(name))
            .expect("the .part file is there while it downloads");
        let other = at.join("other");
        std::fs::write(&other, "another program's file\n").unwrap();
        std::fs::rename(&other, &part).unwrap();
        *seen.lock().unwrap() = Some(part);
        Reply::File(file.clone())
    })
    .await;
    let mise = MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.path().into());

    let err = mise.install().await.unwrap_err();

    assert_eq!(err, MiseInstallError::Write(WriteReason::FileSystem));
    let part = swapped
        .lock()
        .unwrap()
        .clone()
        .expect("the stand-in swapped it");
    assert_eq!(
        std::fs::read_to_string(&part).unwrap(),
        "another program's file\n",
        "left byte for byte"
    );
    let name = part.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(names_in(&folder), [name], "no mise");
    assert!(!log.exists(), "never run");
}

// A `Content-Length` one byte over the release's size is refused before any
// body byte: `TooLarge`. The stand-in sends only its head and holds the
// connection, so a download that did not look at it would wait for the body
// and end at the time limit instead (`TimedOut`). The clock is paused, and
// it does not move while a blocking task runs (tokio's documented rule): one
// holds it still until the install has returned, so what the download made of
// the head decides however loaded the machine is. Only a download still
// waiting for a body after a minute would see the clock skip to the limit.
#[tokio::test(start_paused = true)]
async fn a_length_over_the_published_size_is_refused_before_the_body() {
    let (home, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let bytes = served_mise(&work.path().join("mise.log"), VERSION_LINE, "exit 0");
    let (done, ended) = std::sync::mpsc::channel::<()>();
    let hold = tokio::task::spawn_blocking(move || {
        let _ = ended.recv_timeout(Duration::from_secs(60));
    });
    let stall = Mutex::new(Some(Reply::Stall {
        length: bytes.len() as u64 + 1,
        sent: Vec::new(),
    }));
    let stand = StandIn::start(move |_| stall.lock().unwrap().take().unwrap()).await;
    let mise = MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.path().into());

    let err = mise.install().await.unwrap_err();
    drop(done);

    assert_eq!(err, MiseInstallError::TooLarge);
    assert_eq!(names_in(&bin(home.path())), Vec::<String>::new());
    hold.await.unwrap();
}

#[tokio::test]
async fn ten_redirects_are_followed_and_an_eleventh_is_not() {
    let work = TempDir::new().unwrap();
    let bytes = served_mise(&work.path().join("mise.log"), VERSION_LINE, "exit 0");
    for (redirects, followed) in [(10, true), (11, false)] {
        let home = TempDir::new().unwrap();
        let file = bytes.clone();
        // The first request goes to `/r/1`, and each `/r/<n>` to the next,
        // until `/r/<redirects>` answers the file.
        let stand = StandIn::start(move |path| {
            let n: usize = path
                .strip_prefix("/r/")
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            if n < redirects {
                Reply::Redirect(format!("/r/{}", n + 1))
            } else {
                Reply::File(file.clone())
            }
        })
        .await;
        let mise =
            MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.path().into());

        let answer = mise.install().await;

        // The first request and ten followed redirects, either way.
        assert_eq!(stand.paths().len(), 11, "{redirects}");
        assert_eq!(stand.paths().last().unwrap(), "/r/10");
        if followed {
            assert_eq!(answer, Ok(bin(home.path()).join("mise")));
        } else {
            assert_eq!(answer, Err(MiseInstallError::Status(302)));
            assert_eq!(names_in(&bin(home.path())), Vec::<String>::new());
        }
    }
}

#[tokio::test]
async fn a_home_others_can_write_is_refused() {
    let home = TempDir::new().unwrap();
    set_mode(home.path(), 0o777);
    let served = served(home.path(), "exit 0").await;

    let err = served.mise.install().await.unwrap_err();

    assert_eq!(
        err,
        MiseInstallError::Write(WriteReason::OthersCanWrite(MiseFolder::Home))
    );
    assert_eq!(
        err.to_string(),
        "mise could not be written to ~/.local/bin (other users can write the home folder); nothing was installed"
    );
    assert_eq!(names_in(home.path()), Vec::<String>::new(), "nothing made");
    assert_eq!(mode(home.path()), 0o777);
    assert_eq!(served.stand.paths(), Vec::<String>::new());
    set_mode(home.path(), 0o700);
}

#[tokio::test]
async fn a_local_folder_others_can_write_is_refused() {
    let home = TempDir::new().unwrap();
    let local = home.path().join(".local");
    std::fs::create_dir(&local).unwrap();
    set_mode(&local, 0o777);
    let served = served(home.path(), "exit 0").await;

    let err = served.mise.install().await.unwrap_err();

    assert_eq!(
        err,
        MiseInstallError::Write(WriteReason::OthersCanWrite(MiseFolder::Local))
    );
    assert_eq!(
        err.to_string(),
        "mise could not be written to ~/.local/bin (other users can write ~/.local); nothing was installed"
    );
    assert_eq!(names_in(&local), Vec::<String>::new(), "no bin made");
    assert_eq!(mode(&local), 0o777);
    assert_eq!(served.stand.paths(), Vec::<String>::new());
}

// The proof's run waits until the test has put another file where it was
// placed, as another program of the user's could, then names another
// version. What is there is not this install's: it is left as it is, and the
// sentence does not say it was removed. The script uses `sh`'s own commands
// only.
#[tokio::test]
async fn a_mise_replaced_before_its_proof_failed_is_left_and_not_called_removed() {
    let logs = logs();
    let (home, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let (started, go) = (work.path().join("started"), work.path().join("go"));
    let bytes = format!(
        "#!/bin/sh\n: > '{}'\nwhile [ ! -e '{}' ]; do :; done\necho 9.9.9 other\n",
        started.display(),
        go.display()
    )
    .into_bytes();
    let file = bytes.clone();
    let stand = StandIn::start(move |_| Reply::File(file.clone())).await;
    let mise = MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.path().into());
    let install = tokio::spawn(async move { mise.install().await });
    let deadline = Instant::now() + Duration::from_secs(60);
    while !started.exists() {
        assert!(Instant::now() < deadline, "the proof never ran");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let placed = bin(home.path()).join("mise");
    let other = bin(home.path()).join("other");
    std::fs::write(&other, "#!/bin/sh\necho the person's own\n").unwrap();
    set_mode(&other, 0o755);
    std::fs::rename(&other, &placed).unwrap();
    std::fs::write(&go, "").unwrap();

    let err = install.await.unwrap().unwrap_err();

    assert_eq!(err, MiseInstallError::Proof(Unproved::Replaced));
    assert_eq!(
        err.to_string(),
        "mise 2026.11.9 was written to ~/.local/bin, but the file there now is not the one SmithAgents placed, so it was left as it is; nothing was installed"
    );
    assert!(logs.text().contains("proof=replaced"), "{}", logs.text());
    assert_eq!(
        std::fs::read_to_string(&placed).unwrap(),
        "#!/bin/sh\necho the person's own\n"
    );
    assert_eq!(names_in(&bin(home.path())), ["mise"]);
    drop(stand);
}

// A mise that does not run in a `~/.local/bin` made read-only while its
// proof ran: it cannot be removed, and the sentence says to remove it. The
// served script waits, with `sh`'s own commands only, until the test has
// changed the folder's mode.
#[tokio::test]
async fn a_mise_that_does_not_run_and_cannot_be_removed_says_so() {
    if is_root() {
        // Root removes a file from a read-only folder: there is no refusal to see.
        return;
    }
    let logs = logs();
    let (home, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let (started, go) = (work.path().join("started"), work.path().join("go"));
    let bytes = format!(
        "#!/bin/sh\n: > '{}'\nwhile [ ! -e '{}' ]; do :; done\necho 9.9.9 other\n",
        started.display(),
        go.display()
    )
    .into_bytes();
    let file = bytes.clone();
    let stand = StandIn::start(move |_| Reply::File(file.clone())).await;
    let mise = MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.path().into());
    let install = tokio::spawn(async move { mise.install().await });
    let deadline = Instant::now() + Duration::from_secs(60);
    while !started.exists() {
        assert!(Instant::now() < deadline, "the proof never ran");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let folder = bin(home.path());
    set_mode(&folder, 0o555);
    std::fs::write(&go, "").unwrap();

    let err = install.await.unwrap().unwrap_err();
    // So that the TempDir can be removed.
    set_mode(&folder, 0o755);

    assert_eq!(err, MiseInstallError::Proof(Unproved::NotRemoved));
    assert_eq!(
        err.to_string(),
        "mise 2026.11.9 was written to ~/.local/bin but does not run on this runtime, and it could not be removed; remove ~/.local/bin/mise before installing again"
    );
    assert_eq!(
        std::fs::read(folder.join("mise")).unwrap(),
        bytes,
        "still there"
    );
    assert_eq!(names_in(&folder), ["mise"]);
    assert!(logs.text().contains("proof=not_removed"), "{}", logs.text());
    drop(stand);
}

// The proof alone has a minute, where every other check has ten seconds: a
// placed mise whose `--version` never answers is cut at sixty seconds of the
// paused clock, then removed as one that does not run. The clock does not
// move while a blocking task runs (tokio's documented rule): one holds it
// still until the proof's run has written its mark, so neither the download
// nor the run is cut by the clock before then, and the proof's limit, set
// when the run started, is counted from there. The test does not wait the
// minute.
#[tokio::test(start_paused = true)]
async fn the_proof_is_given_a_minute() {
    let (home, work) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let started = work.path().join("started");
    // `exec`, so the process the limit kills is the one sleeping.
    let bytes = format!("#!/bin/sh\n: > '{}'\nexec sleep 600\n", started.display()).into_bytes();
    let file = bytes.clone();
    let stand = StandIn::start(move |_| Reply::File(file.clone())).await;
    let mise = MiseInstaller::loopback(stand.port, vec![release_of(&bytes)], home.path().into());
    let mark = started.clone();
    let hold = tokio::task::spawn_blocking(move || {
        let deadline = Instant::now() + Duration::from_secs(60);
        while !mark.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    let real = Instant::now();
    let began = tokio::time::Instant::now();

    let err = mise.install().await.unwrap_err();

    hold.await.unwrap();
    let waited = began.elapsed();
    assert!(
        waited >= Duration::from_secs(60) && waited < Duration::from_secs(61),
        "the paused clock advanced {waited:?}"
    );
    assert!(
        real.elapsed() < Duration::from_secs(60),
        "{:?}",
        real.elapsed()
    );
    assert!(started.exists(), "the proof never ran");
    assert_eq!(err, MiseInstallError::Proof(Unproved::Removed));
    assert_eq!(
        err.to_string(),
        "mise 2026.11.9 was written to ~/.local/bin but does not run on this runtime, so it was removed; nothing was installed"
    );
    assert_eq!(names_in(&bin(home.path())), Vec::<String>::new());
}
