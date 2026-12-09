//! What a container agent's runs are made of: the names and labels of what
//! they make, the three scripts a one-shot container runs, every argument
//! list handed to the engine, and the reading of what the status script
//! printed.
//!
//! Nothing here runs anything. A value (a credential, an identity, a branch,
//! an address) is never part of a script: it is a positional parameter of
//! `sh -c`, so text stays text. No `Debug` here prints a path, a name from
//! `secrets.toml` or a committer's name or email.

use std::collections::BTreeMap;
use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use sha2::{Digest, Sha256};
use smithagents_core::ids::AgentId;
use smithagents_core::intent::{
    ContainerSettings, DEFAULT_CPUS, DEFAULT_MEMORY_MB, MAX_CPUS, MEMORY_MB, MIN_CPUS,
};
use tokio::sync::Notify;

use super::call::REMOVE_TIMEOUT;
use crate::git::CREDENTIAL_HELPER;

/// Where a container's work is: its volume `sa-<id12>-work` is mounted here.
pub const WORK_DIR: &str = "/work";
/// The agent's home in its container: the volume `sa-<id12>-home`.
pub const HOME_DIR: &str = "/home/agent";
/// The user and group a container runs as.
pub const CONTAINER_USER: &str = "1000:1000";
/// The most processes a turn's container may hold.
pub const PIDS_LIMIT: u32 = 512;
/// The label that names the daemon's home.
pub const HOME_LABEL: &str = "smithagents.home";
/// The label that names the agent.
pub const AGENT_LABEL: &str = "smithagents.agent";
/// The variable that keeps git from asking for a password; its value, `0`,
/// is set on the command's environment.
pub const NO_PROMPT_VAR: &str = "GIT_TERMINAL_PROMPT";
/// The user a token is given with when `[container_git]` names none.
pub const DEFAULT_GIT_USER: &str = "x-access-token";
/// The one host a token is given to when `[container_git]` names none.
pub const DEFAULT_GIT_HOST: &str = "github.com";
/// The committer's name when the repository gives none.
pub const DEFAULT_NAME: &str = "SmithAgents agent";
/// The committer's email when the repository gives none.
pub const DEFAULT_EMAIL: &str = "agent@smithagents.invalid";

/// Clones the remote into the work folder and starts the agent's branch.
/// Parameters: the helper (may be empty), the default branch, the remote,
/// the agent's branch, the committer's name and email, and the host the
/// helper is keyed to (lower case: the configured `[container_git].host` or the
/// held host's name, whichever gives the token). The first `-c` resets git's
/// list of helpers; the second gives the helper under that host's own key, so
/// git asks it for that host alone (a redirect elsewhere is given nothing),
/// and an empty helper leaves a public repository asking none.
///
/// Every clone runs with `GIT_ALLOW_PROTOCOL=https` set on that one command
/// and `protocol.http.allow=never`, so a configured `vcs` or any other
/// transport never runs and an http redirect is not followed. Both clones name
/// their remote `origin` themselves, so a configured default remote name
/// cannot name it after a configured remote and fetch from that remote's
/// address. With a token, the clone also checks the host's certificate
/// (`GIT_SSL_NO_VERIFY` unset, `http.sslVerify`), runs no hook of the image's
/// own hook folder (`core.hooksPath`), and goes on only when the address holds
/// no `=` (which a configuration key could not carry), git names that very
/// address for the clone (no `insteadOf` changes it) and the configuration
/// names no `remote.origin.url` or `remote.origin.pushurl`. The image's whole
/// git configuration is the person's own: these checks catch the common
/// settings, and the token still goes only to the host the helper is keyed to.
/// Every other call runs without the token's variables. Git's helper gives the
/// token only to the exact host it is keyed to; a hook of the image's own runs
/// with the token in its environment, as anything in the person's image may.
pub const SETUP_SCRIPT: &str = r#"set -e
if [ -n "$1" ]; then
  case $3 in *=*) echo "the address holds an =, so the token is not given to it" >&2; exit 1 ;; esac
  named=$(env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git ls-remote --get-url "$3" 2>/dev/null) || { echo "git could not say which address it would use" >&2; exit 1; }
  [ "$named" = "$3" ] || { echo "the image's git configuration changes the address git would use, so the token is not given to it" >&2; exit 1; }
  [ -z "$(env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git config --get-all remote.origin.url)$(env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git config --get-all remote.origin.pushurl)" ] || { echo "git would clone from another address than the remote's" >&2; exit 1; }
  env -u GIT_SSL_NO_VERIFY GIT_ALLOW_PROTOCOL=https git -c protocol.http.allow=never -c http.sslVerify=true -c "http.$3.sslVerify=true" -c core.hooksPath=/dev/null -c credential.helper= -c "credential.https://$7.helper=$1" clone --origin origin --single-branch --branch "$2" -- "$3" .
else
  env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER GIT_ALLOW_PROTOCOL=https git -c protocol.http.allow=never -c credential.helper= -c "credential.https://$7.helper=$1" clone --origin origin --single-branch --branch "$2" -- "$3" .
fi
env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git switch -c "$4"
env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git config user.name "$5"
env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git config user.email "$6"
"#;

/// Delivers the agent's branch. Parameters: the helper, the agent's branch,
/// the host repository's origin (https), and its host (lower case). The push
/// is made from a fresh bare repository that fetched the branch from the work
/// folder, so nothing of the agent's own configuration or hooks runs with the
/// token; every call but the push runs without the token's variables (the
/// fetch, the one process that reads what the agent wrote, among them); and
/// the helper is given to the host named by the fourth parameter alone, as
/// [`SETUP_SCRIPT`]'s is (the configured `[container_git].host` or the held
/// host's name).
///
/// The push runs with `GIT_ALLOW_PROTOCOL=https` set on that one command (the
/// local fetch is the `file` transport), `protocol.http.allow=never`, the
/// host's certificate checked, and no hook of the image's own hook folder. It
/// goes to a remote of its own, `sa-push`, added to the fresh bare repository,
/// and only when the address holds no `=` and git names that very address, once,
/// for a fetch and for a push of that remote: a `pushInsteadOf`, an `insteadOf`
/// or a push address of the image's own would otherwise send the token
/// elsewhere. The image's whole git configuration is the person's own: these
/// checks catch the common settings, and the token still goes only to the host
/// the helper is keyed to. Git's helper gives the token only to the exact host
/// it is keyed to; a hook of the image's own runs with the token in its
/// environment, as anything in the person's image may.
pub const PUSH_SCRIPT: &str = r#"set -e
work=$PWD
clean=$(env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER mktemp -d)
trap 'env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER rm -rf "$clean"' EXIT
cd "$clean"
env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git init --bare -q
env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git fetch -q --no-tags "$work" "+refs/heads/$2:refs/heads/$2"
case $3 in *=*) echo "the address holds an =, so the token is not given to it" >&2; exit 1 ;; esac
env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git remote add sa-push -- "$3"
fetch=$(env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git remote get-url --all sa-push 2>/dev/null) || { echo "git could not say which address it would use" >&2; exit 1; }
push=$(env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git remote get-url --push --all sa-push 2>/dev/null) || { echo "git could not say which address it would use" >&2; exit 1; }
{ [ "$fetch" = "$3" ] && [ "$push" = "$3" ]; } || { echo "git would push to another address than the remote's" >&2; exit 1; }
env -u GIT_SSL_NO_VERIFY GIT_ALLOW_PROTOCOL=https git -c protocol.http.allow=never -c http.sslVerify=true -c "http.$3.sslVerify=true" -c core.hooksPath=/dev/null -c credential.helper= -c "credential.https://$4.helper=$1" push sa-push "refs/heads/$2:refs/heads/$2"
env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git rev-parse "refs/heads/$2"
"#;

/// Reads the state of the clone. Parameters: the default branch, the agent's
/// branch, the delivered commit (may be empty). It prints five lines and
/// never fails on the clone's state: a value it cannot read is `-`.
pub const STATUS_SCRIPT: &str = r#"git rev-parse -q --verify "refs/heads/$2^{commit}" || echo -
git rev-parse -q --verify "HEAD^{commit}" || echo -
git rev-list --count "refs/remotes/origin/$1..refs/heads/$2" 2>/dev/null || echo -
git rev-list --count --branches --glob='refs/stas[h]' --not "refs/remotes/origin/$1" "refs/heads/$2" ${3:+"$3"} 2>/dev/null || echo -
s=$(git status --porcelain 2>/dev/null) || s=-
if [ "$s" = - ]; then echo -; elif [ -n "$s" ]; then echo uncommitted; else echo clean; fi
"#;

/// The first 12 hex digits of an agent's id.
fn id12(agent: AgentId) -> String {
    agent.0.simple().to_string()[..12].to_owned()
}

/// The names of what one agent's runs make: `sa-<id12>` and its suffixes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerNames {
    /// The turn's container.
    pub turn: String,
    /// The volume of the work, at [`WORK_DIR`].
    pub work: String,
    /// The volume of the agent's home, at [`HOME_DIR`].
    pub home: String,
    /// The one-shot container that clones.
    pub setup: String,
    /// The one-shot container that pushes.
    pub push: String,
    /// The one-shot container that reads the clone's state.
    pub status: String,
}

impl ContainerNames {
    /// The names of `agent`'s containers and volumes.
    pub fn of(agent: AgentId) -> ContainerNames {
        let base = format!("sa-{}", id12(agent));
        ContainerNames {
            work: format!("{base}-work"),
            home: format!("{base}-home"),
            setup: format!("{base}-setup"),
            push: format!("{base}-push"),
            status: format!("{base}-status"),
            turn: base,
        }
    }
}

/// The 12 hex digits of a name of this scheme (`sa-<12 lowercase hex>` with
/// no suffix, or one of `-work`, `-home`, `-setup`, `-push`, `-status`);
/// `None` for any other name.
pub fn id12_of(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("sa-")?;
    let digits = rest.get(..12)?;
    let tail = &rest[12..];
    let hex = digits
        .bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    let suffix = matches!(
        tail,
        "" | "-work" | "-home" | "-setup" | "-push" | "-status"
    );
    (hex && suffix).then_some(digits)
}

/// The first 16 hex digits of the SHA-256 of `home`'s bytes, canonicalised
/// when that resolves: one home gives one label however it is written.
pub fn home_label(home: &Path) -> String {
    let canonical = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    let digest = Sha256::digest(canonical.as_os_str().as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    hex[..16].to_owned()
}

/// The two labels of everything one agent's runs make. Neither holds a path:
/// the home is a hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Labels {
    /// [`home_label`] of the daemon's home.
    pub home: String,
    /// The agent.
    pub agent: AgentId,
}

impl Labels {
    fn args(&self) -> [String; 4] {
        [
            "--label".to_owned(),
            format!("{HOME_LABEL}={}", self.home),
            "--label".to_owned(),
            format!("{AGENT_LABEL}={}", self.agent),
        ]
    }
}

/// What a turn's container is given.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    /// Memory, in MB.
    pub memory_mb: u32,
    /// CPUs, in steps of one half.
    pub cpus: f32,
}

impl Limits {
    /// The stored settings' memory and CPUs, each read through the settings'
    /// bounds (memory in [`MEMORY_MB`]; CPUs finite, [`MIN_CPUS`] to
    /// [`MAX_CPUS`], a multiple of 0.5) and replaced by its default when out
    /// of them: a stored value is never trusted.
    pub fn of(settings: &ContainerSettings) -> Limits {
        let cpus = settings.cpus;
        let cpus_ok = cpus.is_finite()
            && (MIN_CPUS..=MAX_CPUS).contains(&cpus)
            && (cpus * 2.0).fract() == 0.0;
        Limits {
            memory_mb: if MEMORY_MB.contains(&settings.memory_mb) {
                settings.memory_mb
            } else {
                DEFAULT_MEMORY_MB
            },
            cpus: if cpus_ok { cpus } else { DEFAULT_CPUS },
        }
    }
}

/// The clone's committer. `Debug` prints neither text.
#[derive(Clone, PartialEq, Eq)]
pub struct Identity {
    /// The name.
    pub name: String,
    /// The email.
    pub email: String,
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identity").finish_non_exhaustive()
    }
}

impl Identity {
    /// Each value as given when it is not empty, does not start with `-` and
    /// holds no control character; else [`DEFAULT_NAME`] or
    /// [`DEFAULT_EMAIL`].
    pub fn or_default(name: Option<String>, email: Option<String>) -> Identity {
        fn usable(value: Option<String>, default: &str) -> String {
            value
                .filter(|v| {
                    !v.is_empty() && !v.starts_with('-') && !v.chars().any(char::is_control)
                })
                .unwrap_or_else(|| default.to_owned())
        }
        Identity {
            name: usable(name, DEFAULT_NAME),
            email: usable(email, DEFAULT_EMAIL),
        }
    }
}

fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| (*w).to_owned()).collect()
}

/// `volume create` with the agent's labels.
pub fn volume_create_args(labels: &Labels, volume: &str) -> Vec<String> {
    let mut args = strings(&["volume", "create"]);
    args.extend(labels.args());
    args.push(volume.to_owned());
    args
}

/// `volume ls -q --filter label=smithagents.agent=<id>`: the one positive
/// answer of which of an agent's volumes exist (an inspect's non-zero exit is
/// no such answer).
pub fn volume_ls_agent_args(agent: AgentId) -> Vec<String> {
    vec![
        "volume".to_owned(),
        "ls".to_owned(),
        "-q".to_owned(),
        "--filter".to_owned(),
        format!("label={AGENT_LABEL}={agent}"),
    ]
}

/// `volume rm -f` of these volumes.
pub fn volume_rm_args(volumes: &[&str]) -> Vec<String> {
    let mut args = strings(&["volume", "rm", "-f"]);
    args.extend(strings(volumes));
    args
}

/// The volumes of one daemon home.
pub fn volume_ls_args(home: &str) -> Vec<String> {
    vec![
        "volume".to_owned(),
        "ls".to_owned(),
        "-q".to_owned(),
        "--filter".to_owned(),
        format!("label={HOME_LABEL}={home}"),
    ]
}

/// The containers of one daemon home, running or not.
pub fn ps_args(home: &str) -> Vec<String> {
    vec![
        "ps".to_owned(),
        "-aq".to_owned(),
        "--filter".to_owned(),
        format!("label={HOME_LABEL}={home}"),
    ]
}

/// `rm -f` of these containers.
pub fn rm_args(names: &[&str]) -> Vec<String> {
    let mut args = strings(&["rm", "-f"]);
    args.extend(strings(names));
    args
}

/// A turn's `docker run`, exactly the design's. `env_names` follow
/// `HOME` in the order given and carry no value; `word` is the program's
/// name inside the image.
pub fn turn_args(
    labels: &Labels,
    limits: Limits,
    image: &str,
    env_names: &[String],
    word: &str,
    program_args: &[String],
) -> Vec<String> {
    let names = ContainerNames::of(labels.agent);
    let mut args = strings(&["run", "--rm", "-i", "--init", "--name"]);
    args.push(names.turn);
    args.extend(strings(&[
        "--user",
        CONTAINER_USER,
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges",
        "--memory",
    ]));
    args.push(format!("{}m", limits.memory_mb));
    args.push("--cpus".to_owned());
    args.push(limits.cpus.to_string());
    args.push("--pids-limit".to_owned());
    args.push(PIDS_LIMIT.to_string());
    args.extend(labels.args());
    args.extend(strings(&["--pull", "never", "--tmpfs", "/tmp", "-v"]));
    args.push(format!("{}:{WORK_DIR}", names.work));
    args.push("-v".to_owned());
    args.push(format!("{}:{HOME_DIR}", names.home));
    args.extend(strings(&["-w", WORK_DIR, "-e"]));
    args.push(format!("HOME={HOME_DIR}"));
    for name in env_names {
        args.push("-e".to_owned());
        args.push(name.clone());
    }
    args.push(image.to_owned());
    args.push(word.to_owned());
    args.extend(program_args.iter().cloned());
    args
}

/// A one-shot container: it mounts the work volume, hands `env_names` by
/// name and runs `script` with `params` as its positional parameters.
pub fn one_shot_args(
    name: &str,
    labels: &Labels,
    image: &str,
    env_names: &[&str],
    script: &str,
    params: &[&str],
) -> Vec<String> {
    let mut args = strings(&["run", "--rm", "--name", name]);
    args.extend(strings(&[
        "--user",
        CONTAINER_USER,
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges",
    ]));
    args.extend(labels.args());
    args.push("-v".to_owned());
    args.push(format!(
        "{}:{WORK_DIR}",
        ContainerNames::of(labels.agent).work
    ));
    args.extend(strings(&["-w", WORK_DIR]));
    for env in env_names {
        args.push("-e".to_owned());
        args.push((*env).to_owned());
    }
    args.push(image.to_owned());
    args.extend(strings(&["sh", "-c", script, "sh"]));
    args.extend(strings(params));
    args
}

/// [`SETUP_SCRIPT`]'s parameters: the helper (empty without a credential),
/// the default branch, the remote, the agent's branch, the identity, and the
/// host the helper is keyed to (lower case: the configured
/// `[container_git].host` or the held host's name).
pub fn setup_params(
    helper: bool,
    default: &str,
    remote: &str,
    branch: &str,
    identity: &Identity,
    host: &str,
) -> Vec<String> {
    vec![
        if helper { CREDENTIAL_HELPER } else { "" }.to_owned(),
        default.to_owned(),
        remote.to_owned(),
        branch.to_owned(),
        identity.name.clone(),
        identity.email.clone(),
        host.to_owned(),
    ]
}

/// What a person reads after the runner's `claude exited with <status>` when
/// the status is one the container engine gives: 125, 126, 127 and 137.
/// `None` for any other status.
pub fn exit_sentence(code: i32) -> Option<&'static str> {
    match code {
        125 => Some("The container engine could not start the container."),
        126 | 127 => Some(
            "This version of the image has no claude. Build the image again in Settings, or name another.",
        ),
        137 => Some(
            "The agent's container was stopped: it ran out of memory or was removed. Its work and its conversation are kept.",
        ),
        _ => None,
    }
}

/// The statuses that say the engine or the image failed, never the program:
/// it did not begin.
const NOT_THE_PROGRAMS: [i32; 3] = [125, 126, 127];

/// Whether `message`, the failure of a container's run, begins as the
/// runner's words do for one of the statuses the engine or the image gives
/// ([`NOT_THE_PROGRAMS`]): `<word> exited with exit status: N. <sentence>`.
/// Only those leading words are read: what follows them, the stderr tail,
/// is the program's own text.
pub fn is_engine_failure(message: &str) -> bool {
    let Some((word, rest)) = message.split_once(" exited with exit status: ") else {
        return false;
    };
    if word.is_empty() || word.contains(char::is_whitespace) {
        return false;
    }
    NOT_THE_PROGRAMS.iter().any(|code| {
        exit_sentence(*code)
            .is_some_and(|sentence| rest.starts_with(&format!("{code}. {sentence}")))
    })
}

/// The containers of this daemon while they run, by name, with the engine
/// file that removes each. Each entry has a generation: a new entry of the
/// same name (the agent's next turn) has a later one, so the end of an older
/// guard's removal never takes the newer entry out. `Debug` prints the count
/// only.
#[derive(Clone, Default)]
pub struct InFlight(Arc<Shared>);

struct Shared {
    entries: Mutex<BTreeMap<String, Entry>>,
    /// The last generation given.
    generation: AtomicU64,
    /// Woken whenever an entry is removed or replaced.
    changed: Notify,
    /// True while the daemon's start sweep holds its gate.
    sweeping: tokio::sync::watch::Sender<bool>,
}

impl Default for Shared {
    fn default() -> Shared {
        Shared {
            entries: Mutex::default(),
            generation: AtomicU64::default(),
            changed: Notify::default(),
            sweeping: tokio::sync::watch::channel(false).0,
        }
    }
}

struct Entry {
    file: PathBuf,
    generation: u64,
    /// A removal of this container is running.
    removing: bool,
}

impl InFlight {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Entry>> {
        self.0
            .entries
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes that the container `name` runs, and `file` is the engine that
    /// removes it; answers the entry's generation, for [`Self::remove_if`].
    /// An entry of the same name is replaced.
    pub fn insert(&self, name: &str, file: &Path) -> u64 {
        let generation = self.0.generation.fetch_add(1, Ordering::Relaxed) + 1;
        self.lock().insert(
            name.to_owned(),
            Entry {
                file: file.to_owned(),
                generation,
                removing: false,
            },
        );
        self.0.changed.notify_waiters();
        generation
    }

    /// Notes that `name` is gone, whichever entry it holds.
    pub fn remove(&self, name: &str) {
        self.lock().remove(name);
        self.0.changed.notify_waiters();
    }

    /// Notes that `name` is gone when its entry is still the one of
    /// `generation`; a newer entry of the same name stays.
    pub fn remove_if(&self, name: &str, generation: u64) {
        let mut entries = self.lock();
        if entries
            .get(name)
            .is_some_and(|entry| entry.generation == generation)
        {
            entries.remove(name);
        }
        drop(entries);
        self.0.changed.notify_waiters();
    }

    /// Notes that the removal of the entry of `generation` has begun; a
    /// newer entry of the same name is left as it is.
    pub fn begin_removal(&self, name: &str, generation: u64) {
        if let Some(entry) = self.lock().get_mut(name) {
            if entry.generation == generation {
                entry.removing = true;
            }
        }
    }

    /// Raises the start sweep's gate; the sender drops it again.
    pub(super) fn begin_sweep(&self) -> tokio::sync::watch::Sender<bool> {
        self.0.sweeping.send_replace(true);
        self.0.sweeping.clone()
    }

    /// Answers at once when no sweep is held, else when its gate drops.
    pub async fn after_sweep(&self) {
        let mut gate = self.0.sweeping.subscribe();
        // The sender lives in `self`: the wait cannot fail.
        let _ = gate.wait_for(|held| !*held).await;
    }

    /// What every path that makes a container awaits first: the start's
    /// sweep (it would remove the new container), then the removal of a
    /// container of `name` given up a moment ago (the engine refuses a name
    /// still in use, and the stale `rm -f` would kill the new one). The
    /// removal wait is at most twice [`REMOVE_TIMEOUT`]; nothing is logged.
    pub async fn before_start(&self, name: &str) {
        self.after_sweep().await;
        let _ = tokio::time::timeout(REMOVE_TIMEOUT * 2, self.removed(name)).await;
    }

    /// Answers once no removal of `name` is running (at once when none is).
    /// The removal's own time limit bounds the wait.
    pub async fn removed(&self, name: &str) {
        loop {
            // Taken before the look, so an end between the two is not missed.
            let changed = self.0.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            if !self.lock().get(name).is_some_and(|entry| entry.removing) {
                return;
            }
            changed.await;
        }
    }

    /// The names of the containers in flight, in name order.
    pub fn names(&self) -> Vec<String> {
        self.lock().keys().cloned().collect()
    }

    /// Each container in flight with the engine file that removes it, in
    /// name order.
    pub fn entries(&self) -> Vec<(String, PathBuf)> {
        self.lock()
            .iter()
            .map(|(name, entry)| (name.clone(), entry.file.clone()))
            .collect()
    }
}

impl fmt::Debug for InFlight {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("InFlight").field(&self.lock().len()).finish()
    }
}

/// What [`STATUS_SCRIPT`] printed; `None` is a `-`, a value the clone's
/// state did not give.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// The commit of the agent's branch.
    pub tip: Option<String>,
    /// The commit of `HEAD`.
    pub head: Option<String>,
    /// Commits of the branch not on `origin/<default>`.
    pub ahead: Option<u32>,
    /// Commits of other local branches and of the stash that are on none of
    /// `origin/<default>`, the agent's branch and the delivered commit.
    pub elsewhere: Option<u32>,
    /// Whether the work folder has uncommitted changes.
    pub uncommitted: Option<bool>,
}

impl Status {
    /// At the close: work that would be lost. Uncommitted changes; `HEAD`
    /// not the branch; commits on another local branch or in the stash; with
    /// `delivered`, the branch not at it; without, commits beyond
    /// `origin/<default>`. Any unknown counts as undelivered, but `ahead` is
    /// not read once a delivery is the branch's tip.
    pub fn undelivered(&self, delivered: Option<&str>) -> bool {
        if self.uncommitted != Some(false) || self.elsewhere != Some(0) {
            return true;
        }
        if self.tip.is_none() || self.head != self.tip {
            return true;
        }
        match delivered {
            Some(commit) => self.tip.as_deref() != Some(commit),
            None => self.ahead != Some(0),
        }
    }

    /// At Deliver: no branch, the branch at `delivered`, or nothing ahead. An
    /// unknown `ahead` is no refusal: the push goes, and the remote decides.
    pub fn nothing_to_deliver(&self, delivered: Option<&str>) -> bool {
        match &self.tip {
            None => true,
            Some(tip) => delivered == Some(tip.as_str()) || self.ahead == Some(0),
        }
    }
}

fn commit_line(line: &str) -> Option<Option<String>> {
    if line == "-" {
        return Some(None);
    }
    let hex = line.len() == 40
        && line
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    hex.then(|| Some(line.to_owned()))
}

fn count_line(line: &str) -> Option<Option<u32>> {
    if line == "-" {
        return Some(None);
    }
    if line.is_empty() || !line.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    line.parse().ok().map(Some)
}

fn flag_line(line: &str) -> Option<Option<bool>> {
    match line {
        "-" => Some(None),
        "uncommitted" => Some(Some(true)),
        "clean" => Some(Some(false)),
        _ => None,
    }
}

/// Five lines: the branch's commit and `HEAD`'s (40 hex or `-`), two counts
/// (a number or `-`), `uncommitted`, `clean` or `-`. Anything else is
/// `None`.
pub fn read_status(stdout: &str) -> Option<Status> {
    let lines: Vec<&str> = stdout.lines().collect();
    let [tip, head, ahead, elsewhere, uncommitted] = lines[..] else {
        return None;
    };
    Some(Status {
        tip: commit_line(tip)?,
        head: commit_line(head)?,
        ahead: count_line(ahead)?,
        elsewhere: count_line(elsewhere)?,
        uncommitted: flag_line(uncommitted)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "1a2b3c4d-5e6f-4a8b-9c0d-112233445566";

    fn agent() -> AgentId {
        ID.parse().unwrap()
    }

    #[test]
    fn an_agent_s_names_are_sa_and_twelve_hex() {
        let n = ContainerNames::of(agent());
        assert_eq!(
            (n.turn.as_str(), n.work.as_str(), n.home.as_str()),
            (
                "sa-1a2b3c4d5e6f",
                "sa-1a2b3c4d5e6f-work",
                "sa-1a2b3c4d5e6f-home"
            )
        );
        assert_eq!(
            (n.setup.as_str(), n.push.as_str(), n.status.as_str()),
            (
                "sa-1a2b3c4d5e6f-setup",
                "sa-1a2b3c4d5e6f-push",
                "sa-1a2b3c4d5e6f-status"
            )
        );
        for name in [&n.turn, &n.work, &n.home, &n.setup, &n.push, &n.status] {
            assert_eq!(id12_of(name), Some("1a2b3c4d5e6f"));
        }
        for other in [
            "sa-1a2b3c4d5e6f-x",
            "sa-1a2b3c4d5e6",
            "sa-1A2B3C4D5E6F-work",
            "other-volume",
            "sa--work",
            "sa-1a2b3c4d5e6fé",
        ] {
            assert_eq!(id12_of(other), None, "{other}");
        }
    }

    #[test]
    fn the_home_label_is_sixteen_hex_of_the_canonical_path() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("home");
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, tmp.path().join("link")).unwrap();
        let canonical = std::fs::canonicalize(&real).unwrap();
        let expected: String = Sha256::digest(canonical.as_os_str().as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()[..16]
            .to_owned();
        assert_eq!(home_label(&real), expected);
        assert_eq!(home_label(&tmp.path().join("link")), expected);
        assert_eq!(home_label(&tmp.path().join("missing")).len(), 16);
        assert!(!home_label(&real).contains('/'));
    }

    #[test]
    fn the_turn_s_arguments_are_the_design_s() {
        let labels = Labels {
            home: "0123456789abcdef".into(),
            agent: agent(),
        };
        let names = vec![
            "CLAUDE_CODE_OAUTH_TOKEN".to_owned(),
            "MISE_NOT_FOUND_AUTO_INSTALL".to_owned(),
        ];
        let limits = Limits {
            memory_mb: 4096,
            cpus: 2.0,
        };
        let program = ["-p".to_owned(), "--verbose".to_owned()];
        let args = turn_args(
            &labels,
            limits,
            "smithagents-agent:1",
            &names,
            "claude",
            &program,
        );
        let label = format!("smithagents.agent={ID}");
        assert_eq!(
            args,
            [
                "run",
                "--rm",
                "-i",
                "--init",
                "--name",
                "sa-1a2b3c4d5e6f",
                "--user",
                "1000:1000",
                "--cap-drop",
                "ALL",
                "--security-opt",
                "no-new-privileges",
                "--memory",
                "4096m",
                "--cpus",
                "2",
                "--pids-limit",
                "512",
                "--label",
                "smithagents.home=0123456789abcdef",
                "--label",
                &label,
                "--pull",
                "never",
                "--tmpfs",
                "/tmp",
                "-v",
                "sa-1a2b3c4d5e6f-work:/work",
                "-v",
                "sa-1a2b3c4d5e6f-home:/home/agent",
                "-w",
                "/work",
                "-e",
                "HOME=/home/agent",
                "-e",
                "CLAUDE_CODE_OAUTH_TOKEN",
                "-e",
                "MISE_NOT_FOUND_AUTO_INSTALL",
                "smithagents-agent:1",
                "claude",
                "-p",
                "--verbose",
            ]
        );
        let half = Limits {
            memory_mb: 512,
            cpus: 0.5,
        };
        let half = turn_args(&labels, half, "img", &[], "claude", &[]);
        assert!(half.windows(2).any(|w| w == ["--cpus", "0.5"]));
        assert!(half.windows(2).any(|w| w == ["--memory", "512m"]));
    }

    #[test]
    fn the_other_argument_lists_are_exact() {
        let labels = Labels {
            home: "0123456789abcdef".into(),
            agent: agent(),
        };
        let agent_label = format!("smithagents.agent={ID}");
        let label_args = [
            "--label",
            "smithagents.home=0123456789abcdef",
            "--label",
            &agent_label,
        ];
        assert_eq!(
            volume_create_args(&labels, "sa-1a2b3c4d5e6f-work"),
            [
                &["volume", "create"][..],
                &label_args,
                &["sa-1a2b3c4d5e6f-work"]
            ]
            .concat()
        );
        assert_eq!(
            volume_ls_agent_args(agent()),
            [
                "volume",
                "ls",
                "-q",
                "--filter",
                &format!("label={agent_label}")
            ]
        );
        assert_eq!(
            volume_rm_args(&["a", "b"]),
            ["volume", "rm", "-f", "a", "b"]
        );
        assert_eq!(
            volume_ls_args("h"),
            ["volume", "ls", "-q", "--filter", "label=smithagents.home=h"]
        );
        assert_eq!(
            ps_args("h"),
            ["ps", "-aq", "--filter", "label=smithagents.home=h"]
        );
        assert_eq!(rm_args(&["a"]), ["rm", "-f", "a"]);
        let remote = "https://example.invalid/octo/alpha.git";
        let one = one_shot_args(
            "sa-1a2b3c4d5e6f-push",
            &labels,
            "img",
            &["GIT_TERMINAL_PROMPT", "SMITHAGENTS_GIT_TOKEN"],
            PUSH_SCRIPT,
            &["h", "agent/x", remote],
        );
        let head = [
            "run",
            "--rm",
            "--name",
            "sa-1a2b3c4d5e6f-push",
            "--user",
            "1000:1000",
            "--cap-drop",
            "ALL",
            "--security-opt",
            "no-new-privileges",
        ];
        let tail = [
            "-v",
            "sa-1a2b3c4d5e6f-work:/work",
            "-w",
            "/work",
            "-e",
            "GIT_TERMINAL_PROMPT",
            "-e",
            "SMITHAGENTS_GIT_TOKEN",
            "img",
            "sh",
            "-c",
            PUSH_SCRIPT,
            "sh",
            "h",
            "agent/x",
            remote,
        ];
        assert_eq!(one, [&head[..], &label_args, &tail].concat());
    }

    #[test]
    fn the_setup_s_parameters_carry_text_as_text() {
        let id = Identity::or_default(
            Some("$(touch pwned) \"a b\"; x".into()),
            Some("-x@example.com".into()),
        );
        assert_eq!(
            (id.name.as_str(), id.email.as_str()),
            ("$(touch pwned) \"a b\"; x", DEFAULT_EMAIL)
        );
        let id2 = Identity::or_default(None, Some("e\u{7}@example.com".into()));
        assert_eq!(
            (id2.name.as_str(), id2.email.as_str()),
            (DEFAULT_NAME, DEFAULT_EMAIL)
        );
        let remote = "https://example.invalid/octo/alpha.git";
        assert_eq!(
            setup_params(
                true,
                "main",
                remote,
                "agent/mercury-1a2b3c4d",
                &id,
                "example.invalid"
            ),
            [
                CREDENTIAL_HELPER,
                "main",
                remote,
                "agent/mercury-1a2b3c4d",
                "$(touch pwned) \"a b\"; x",
                DEFAULT_EMAIL,
                "example.invalid"
            ]
        );
        let without = setup_params(false, "main", "r", "b", &id, "example.invalid");
        assert_eq!(
            (without[0].as_str(), without[6].as_str()),
            ("", "example.invalid")
        );
        assert!(!SETUP_SCRIPT.contains("pwned") && !format!("{id:?}").contains("pwned"));
    }

    #[test]
    fn both_scripts_give_the_helper_to_their_host_parameter_alone() {
        // The reset, then the helper under the host's own key: the host is a positional
        // parameter, never part of the script's text.
        let pair = |host: &str| {
            format!("-c credential.helper= -c \"credential.https://{host}.helper=$1\"")
        };
        assert!(SETUP_SCRIPT.contains(&pair("$7")), "{SETUP_SCRIPT}");
        assert!(PUSH_SCRIPT.contains(&pair("$4")), "{PUSH_SCRIPT}");
        assert!(!SETUP_SCRIPT.contains("credential.helper=\"$1\""));
        assert!(!PUSH_SCRIPT.contains("credential.helper=\"$1\""));
        // The fetch reads files the agent wrote: it runs without the token.
        assert!(
            PUSH_SCRIPT.contains("env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git fetch"),
            "{PUSH_SCRIPT}"
        );
    }

    #[test]
    fn the_credentialed_calls_carry_the_clone_s_guards() {
        // The credentialed command is the one line that unsets GIT_SSL_NO_VERIFY.
        let credentialed = |script: &str, sub: &str| -> String {
            script
                .lines()
                .find(|l| l.contains("env -u GIT_SSL_NO_VERIFY") && l.contains(sub))
                .unwrap_or_else(|| panic!("no credentialed {sub}"))
                .to_owned()
        };
        for (line, host) in [
            (credentialed(SETUP_SCRIPT, " clone "), "$7"),
            (credentialed(PUSH_SCRIPT, " push "), "$4"),
        ] {
            for guard in [
                "env -u GIT_SSL_NO_VERIFY",
                "GIT_ALLOW_PROTOCOL=https",
                "-c protocol.http.allow=never",
                "-c http.sslVerify=true",
                "-c \"http.$3.sslVerify=true\"",
                "-c core.hooksPath=/dev/null",
                &format!("-c credential.helper= -c \"credential.https://{host}.helper=$1\""),
            ] {
                assert!(line.contains(guard), "{guard} is not on {line}");
            }
        }
        assert!(PUSH_SCRIPT.contains("push sa-push \"refs/heads/$2:refs/heads/$2\""));
        assert!(
            PUSH_SCRIPT.contains("git remote get-url --all sa-push")
                && PUSH_SCRIPT.contains("git remote get-url --push --all sa-push")
        );
        assert!(SETUP_SCRIPT.contains("git ls-remote --get-url \"$3\""));
        assert!(
            SETUP_SCRIPT.contains("git config --get-all remote.origin.url")
                && SETUP_SCRIPT.contains("git config --get-all remote.origin.pushurl")
                && SETUP_SCRIPT.contains("git would clone from another address than the remote's")
        );
        // Both clones name their remote themselves, so no configured default name can take it.
        assert!(
            credentialed(SETUP_SCRIPT, " clone ").contains("clone --origin origin --single-branch")
        );
        assert_eq!(
            SETUP_SCRIPT
                .matches("clone --origin origin --single-branch")
                .count(),
            2
        );
        // The push script's other programs run without the token's variables too.
        for program in ["mktemp -d", "rm -rf \"$clean\""] {
            let line = PUSH_SCRIPT
                .lines()
                .find(|l| l.contains(program))
                .unwrap_or_else(|| panic!("no {program}"));
            assert!(
                line.contains("env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER "),
                "{line}"
            );
        }
        // Every other git call holds neither of the token's variables (what a line says after
        // `echo` is a refusal's words, not a call).
        for script in [SETUP_SCRIPT, PUSH_SCRIPT] {
            for line in script.lines() {
                let call = line.split("echo").next().unwrap_or(line);
                if call.contains("git ") && !call.contains("env -u GIT_SSL_NO_VERIFY") {
                    assert!(
                        call.contains("env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER "),
                        "{line}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_push_ends_git_s_options_before_the_address() {
        assert!(
            PUSH_SCRIPT.lines().any(|line| line
                == "env -u SMITHAGENTS_GIT_TOKEN -u SMITHAGENTS_GIT_USER git remote add sa-push -- \"$3\""),
            "{PUSH_SCRIPT}"
        );
    }

    #[test]
    fn a_failed_address_question_prints_only_the_script_s_own_sentence() {
        // The questions' own words (a file and a line of the configuration, say) are not passed
        // through: git's standard error is dropped and the fixed sentence stands alone.
        for (script, question) in [
            (SETUP_SCRIPT, "git ls-remote --get-url \"$3\""),
            (PUSH_SCRIPT, "git remote get-url --all sa-push"),
            (PUSH_SCRIPT, "git remote get-url --push --all sa-push"),
        ] {
            let line = script
                .lines()
                .find(|l| l.contains(question))
                .unwrap_or_else(|| panic!("no {question}"));
            let (asked, said) = line
                .split_once("||")
                .unwrap_or_else(|| panic!("no refusal on {line}"));
            assert!(
                asked.contains("2>/dev/null)") && said.contains("git could not say"),
                "{line}"
            );
        }
    }

    #[test]
    fn a_status_answer_is_read_and_anything_else_is_not() {
        let head = "0123456789abcdef0123456789abcdef01234567";
        let other = "89abcdef0123456789abcdef0123456789abcdef";
        assert_eq!(
            read_status(&format!("{head}\n{other}\n2\n0\nclean\n")),
            Some(Status {
                tip: Some(head.into()),
                head: Some(other.into()),
                ahead: Some(2),
                elsewhere: Some(0),
                uncommitted: Some(false)
            })
        );
        assert_eq!(
            read_status("-\n-\n-\n-\n-\n"),
            Some(Status {
                tip: None,
                head: None,
                ahead: None,
                elsewhere: None,
                uncommitted: None
            })
        );
        let dirty = read_status(&format!("{head}\n{head}\n0\n3\nuncommitted\n"));
        assert_eq!(
            dirty.map(|s| (s.elsewhere, s.uncommitted)),
            Some((Some(3), Some(true)))
        );
        let bad = [
            String::new(),
            format!("x\n{head}\n1\n0\nclean\n"),
            format!("{head}\n{head}\nmany\n0\nclean\n"),
            format!("{head}\n{head}\n+1\n0\nclean\n"),
            format!("{head}\n{head}\n1\n0\nmaybe\n"),
            format!("{head}\n{head}\n1\n0\n"),
            format!("{head}\n{head}\n1\n0\nclean\nmore\n"),
        ];
        for bad in bad {
            assert_eq!(read_status(&bad), None, "{bad:?}");
        }
    }

    #[test]
    fn what_is_undelivered_and_what_has_nothing_to_deliver() {
        let (a, b) = (
            "0123456789abcdef0123456789abcdef01234567",
            "89abcdef0123456789abcdef0123456789abcdef",
        );
        let st = |tip: Option<&str>,
                  head: Option<&str>,
                  ahead: Option<u32>,
                  elsewhere: Option<u32>,
                  uncommitted: Option<bool>| Status {
            tip: tip.map(Into::into),
            head: head.map(Into::into),
            ahead,
            elsewhere,
            uncommitted,
        };
        let fresh = st(Some(a), Some(a), Some(0), Some(0), Some(false));
        assert!(!fresh.undelivered(None) && fresh.nothing_to_deliver(None));
        // A commit not delivered.
        assert!(st(Some(a), Some(a), Some(1), Some(0), Some(false)).undelivered(None));
        // Delivered: an unknown `ahead` is not read.
        assert!(!st(Some(a), Some(a), None, Some(0), Some(false)).undelivered(Some(a)));
        // Not delivered: an unknown counts.
        assert!(st(Some(a), Some(a), None, Some(0), Some(false)).undelivered(None));
        // HEAD on another branch.
        assert!(st(Some(a), Some(b), Some(0), Some(0), Some(false)).undelivered(Some(a)));
        // Another branch or the stash, unknown or not.
        assert!(st(Some(a), Some(a), Some(0), Some(2), Some(false)).undelivered(Some(a)));
        assert!(st(Some(a), Some(a), Some(0), None, Some(false)).undelivered(Some(a)));
        assert!(st(Some(a), Some(a), Some(0), Some(0), None).undelivered(Some(a)));
        // The branch is gone.
        assert!(st(None, Some(a), Some(0), Some(0), Some(false)).undelivered(Some(a)));
        assert!(st(None, None, None, None, Some(false)).nothing_to_deliver(None));
        assert!(st(Some(a), Some(a), Some(1), Some(0), Some(false)).nothing_to_deliver(Some(a)));
        assert!(
            !st(Some(a), Some(a), None, Some(0), Some(false)).nothing_to_deliver(None),
            "an unknown count pushes"
        );
        assert!(!st(Some(b), Some(b), Some(2), Some(0), Some(true)).nothing_to_deliver(Some(a)));
    }

    #[test]
    fn stored_limits_out_of_bounds_take_the_defaults() {
        let of = |memory_mb, cpus| {
            Limits::of(&ContainerSettings {
                image: None,
                memory_mb,
                cpus,
            })
        };
        assert_eq!(
            of(2048, 1.5),
            Limits {
                memory_mb: 2048,
                cpus: 1.5
            }
        );
        assert_eq!(of(100, 2.0).memory_mb, DEFAULT_MEMORY_MB);
        for cpus in [0.0, 0.7, 65.0, f32::NAN, f32::INFINITY] {
            assert_eq!(of(4096, cpus).cpus, DEFAULT_CPUS, "{cpus}");
        }
    }

    #[test]
    fn only_the_engine_s_exit_statuses_have_a_sentence() {
        assert_eq!(
            exit_sentence(125),
            Some("The container engine could not start the container.")
        );
        assert_eq!(exit_sentence(126), exit_sentence(127));
        assert_eq!(
            exit_sentence(127),
            Some("This version of the image has no claude. Build the image again in Settings, or name another.")
        );
        assert_eq!(
            exit_sentence(137),
            Some("The agent's container was stopped: it ran out of memory or was removed. Its work and its conversation are kept.")
        );
        for other in [0, 1, 2, 124, 128, 130, 143, -1] {
            assert_eq!(exit_sentence(other), None, "{other}");
        }
    }

    #[test]
    fn only_the_runner_s_leading_words_say_the_engine_or_the_image_failed() {
        let said = |code: i32| {
            let sentence = exit_sentence(code).unwrap_or_default();
            format!("claude exited with exit status: {code}. {sentence}")
        };
        for code in [125, 126, 127] {
            assert!(is_engine_failure(&said(code)), "{code}");
            // The program's own text after them changes nothing.
            let tail = format!("{}; stderr: boom", said(code));
            assert!(is_engine_failure(&tail), "{code}");
        }
        // 137 is the container stopped, not one that did not start.
        assert!(!is_engine_failure(&said(137)));
        assert!(!is_engine_failure("claude exited with exit status: 125"));
        // The program's text before the words, or the words inside its text, is no such failure.
        let inside = format!("claude exited with exit status: 1; stderr: {}", said(125));
        assert!(!is_engine_failure(&inside));
        let before = format!("it said: {}", said(125));
        assert!(!is_engine_failure(&before));
        assert!(!is_engine_failure(""));
    }

    #[test]
    fn in_flight_keeps_each_container_with_its_engine_file_and_prints_a_count() {
        let flying = InFlight::default();
        let shared = flying.clone();
        flying.insert("sa-b", Path::new("/path/to/docker"));
        shared.insert("sa-a", Path::new("/path/to/other"));
        assert_eq!(flying.names(), ["sa-a", "sa-b"]);
        assert_eq!(
            shared.entries(),
            [
                ("sa-a".to_owned(), PathBuf::from("/path/to/other")),
                ("sa-b".to_owned(), PathBuf::from("/path/to/docker"))
            ]
        );
        let text = format!("{flying:?}");
        assert!(text.contains('2') && !text.contains("sa-a") && !text.contains("/path"));
        flying.remove("sa-a");
        flying.remove("sa-unknown");
        assert_eq!(shared.names(), ["sa-b"]);
    }

    #[test]
    fn an_older_generation_never_takes_out_a_newer_entry() {
        let flying = InFlight::default();
        let old = flying.insert("sa-a", Path::new("/path/to/docker"));
        let new = flying.insert("sa-a", Path::new("/path/to/other"));
        assert!(new > old);
        flying.remove_if("sa-a", old);
        assert_eq!(
            flying.entries(),
            [("sa-a".to_owned(), PathBuf::from("/path/to/other"))]
        );
        flying.remove_if("sa-a", new);
        assert!(flying.names().is_empty());
    }

    #[tokio::test]
    async fn a_removal_is_waited_for_until_its_entry_goes_and_a_newer_entry_is_not_waited_for() {
        let flying = InFlight::default();
        // Nothing removing: at once.
        flying.removed("sa-a").await;
        let old = flying.insert("sa-a", Path::new("/path/to/docker"));
        flying.begin_removal("sa-a", old);
        let waiting = tokio::spawn({
            let flying = flying.clone();
            async move { flying.removed("sa-a").await }
        });
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished(), "a removal is running");
        flying.remove_if("sa-a", old);
        waiting
            .await
            .unwrap_or_else(|e| panic!("the waiting task failed: {e}"));
        // A removal begun for an older generation does not hold a newer entry.
        let old = flying.insert("sa-a", Path::new("/path/to/docker"));
        let new = flying.insert("sa-a", Path::new("/path/to/docker"));
        flying.begin_removal("sa-a", old);
        flying.removed("sa-a").await;
        flying.begin_removal("sa-a", new);
        flying.remove("sa-a");
        flying.removed("sa-a").await;
    }
}
