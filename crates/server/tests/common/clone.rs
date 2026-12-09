//! A git host of the test's own for the clone. `https://git.example.com/` is rewritten to a
//! folder of bare repositories, and the daemon's git is a stand-in that records each call
//! and runs the real git with the world's own HOME, where only `file` may be used.

use std::path::{Path, PathBuf};
use std::process::Command;

use smithagents_plugin_host::Secret;
use smithagents_server::git::{programs_to_test, runs_hooks_from_configuration};
use smithagents_server::secrets::GitCredential;
use tempfile::TempDir;

pub const ADDRESS: &str = "https://git.example.com/octo/alpha.git";
pub const IDENTITY: &str = "git.example.com/octo/alpha";
pub const TOKEN: &str = "made-up-clone-token-0123";
pub const USER: &str = "x-access-token";

/// A hook whose name no argument can hold, for `reference-transaction`.
pub const BAD_HOOK: &str =
    "[hook \"bad name\"]\n\tevent = reference-transaction\n\tcommand = true\n";

/// What the stand-in answers itself instead of the real git.
#[derive(Clone)]
pub enum Answer {
    /// `git hook list` names one hook that would run.
    HookListEnabled,
    /// `ls-remote` prints this text and exits 0.
    Head(String),
    /// `ls-remote` says the sign-in was refused (exit 128).
    Refused,
    /// `ls-remote` says the repository is not found (exit 128).
    Missing,
    /// `ls-remote` fails with a line that holds the token as git might print it.
    Leaky,
    /// `fetch` writes its process id to `<root>/pid` and waits two minutes: longer than any
    /// time a test gives a clone, so only the clone's time-out ends it.
    Slow,
    /// `ls-remote` and `fetch` each wait three seconds, then run the real git.
    Delayed,
    /// `fetch` fails with a line that holds the token as git might print it (exit 128).
    FetchLeaky,
    /// `fetch` says the sign-in was refused (exit 128).
    FetchRefused,
    /// `show-ref` fails as a broken repository would (exit 128).
    ShowRefBroken,
    /// `ls-remote --get-url` prints exactly this text and exits 0. Without it the stand-in
    /// runs that question with the real git from a home that holds no rewrite.
    GetUrl(String),
    /// `ls-remote --get-url` prints exactly this text and exits 1.
    GetUrlFailing(String),
    /// `fetch` touches `<root>/answers/fetching`, then waits (for a minute at most) while
    /// this answer is in place, then runs as usual. [`World::fetching`] waits for the first,
    /// [`World::release`] ends the second.
    Held,
}

impl Answer {
    fn file(&self) -> &'static str {
        match self {
            Answer::HookListEnabled => "hook-list-enabled",
            Answer::Head(_) => "head",
            Answer::Refused => "refused",
            Answer::Missing => "missing",
            Answer::Leaky => "leaky",
            Answer::Slow => "slow",
            Answer::Delayed => "delayed",
            Answer::FetchLeaky => "fetch-leaky",
            Answer::FetchRefused => "fetch-refused",
            Answer::ShowRefBroken => "show-ref-broken",
            Answer::GetUrl(_) => "get-url",
            Answer::GetUrlFailing(_) => "get-url-failing",
            Answer::Held => "held",
        }
    }

    /// What the answer's file holds.
    fn text(&self) -> &str {
        match self {
            Answer::Head(text) | Answer::GetUrl(text) | Answer::GetUrlFailing(text) => text,
            _ => "",
        }
    }
}

/// One call the stand-in recorded.
pub struct Call {
    pub args: Vec<String>,
    /// `given` when `SMITHAGENTS_GIT_TOKEN` held [`TOKEN`], `other` for another value, `none`
    /// unset.
    pub token: String,
    /// The variables' values, or `<unset>`.
    pub user: String,
    pub prompt: String,
    pub askpass: String,
    /// `GIT_ALLOW_PROTOCOL` as the product passed it, or `<unset>` (the stand-in then sets
    /// its own, for the real git it runs).
    pub allow: String,
    pub global: String,
    pub pwd: PathBuf,
}

impl Call {
    /// The subcommand: the first argument that is neither a `-c` pair nor an option; the
    /// question of which URL `origin` has (`ls-remote --get-url`), which reaches no host, is
    /// `get-url`.
    pub fn sub(&self) -> &str {
        let mut args = self.args.iter();
        while let Some(arg) = args.next() {
            if arg == "-c" {
                args.next();
            } else if !arg.starts_with('-') {
                if arg == "ls-remote" && self.holds("--get-url") {
                    return "get-url";
                }
                return arg;
            }
        }
        ""
    }

    pub fn holds(&self, arg: &str) -> bool {
        self.args.iter().any(|held| held == arg)
    }
}

/// `root` is `tmp`'s canonical path: the system's temporary folder can be behind a link,
/// and git matches `gitdir:` against the real path.
pub struct World {
    pub tmp: TempDir,
    pub root: PathBuf,
    pub home: PathBuf,
    /// The stand-in the code under test runs as git.
    pub git: PathBuf,
    /// The real git the stand-in runs, and the test's own calls.
    pub real: PathBuf,
    pub version: String,
}

/// The stand-in's text; `@NAME@` is replaced by the world's own values.
const STAND_IN: &str = r#"calls='@CALLS@'
{
printf 'args'
for a in "$@"; do printf '\037%s' "$a"; done
printf '\n'
if [ "${SMITHAGENTS_GIT_TOKEN+set}" != set ]; then echo token=none
elif [ "$SMITHAGENTS_GIT_TOKEN" = '@TOKEN@' ]; then echo token=given
else echo token=other; fi
echo "user=${SMITHAGENTS_GIT_USER-<unset>}"
echo "prompt=${GIT_TERMINAL_PROMPT-<unset>}"
echo "askpass=${GIT_ASKPASS-<unset>}"
echo "allow=${GIT_ALLOW_PROTOCOL-<unset>}"
echo "global=${GIT_CONFIG_GLOBAL-<unset>}"
echo "pwd=$(pwd -P)"
echo end
} >> "$calls"
sub=''; skip=0
for a in "$@"; do
  if [ "$skip" = 1 ]; then skip=0; continue; fi
  case "$a" in -c) skip=1 ;; -*) ;; *) sub="$a"; break ;; esac
done
if [ "$sub" = ls-remote ]; then
  for a in "$@"; do [ "$a" = --get-url ] && sub=get-url; done
fi
if [ "$sub" = get-url ] && [ -e '@ANSWERS@/get-url' ]; then
  cat '@ANSWERS@/get-url'
  exit 0
fi
if [ "$sub" = get-url ] && [ -e '@ANSWERS@/get-url-failing' ]; then
  cat '@ANSWERS@/get-url-failing'
  exit 1
fi
if [ "$sub" = get-url ]; then
  export HOME='@BARE@' XDG_CONFIG_HOME='@BARE@/.config' GIT_CONFIG_NOSYSTEM=1
  unset GIT_CONFIG_GLOBAL GIT_CONFIG_PARAMETERS GIT_CONFIG_COUNT
  exec '@REAL@' "$@"
fi
if [ "$sub" = hook ] && [ -e '@ANSWERS@/hook-list-enabled' ]; then
  printf 'global\tstand-in\0'
  exit 0
fi
if [ "$sub" = ls-remote ] && [ -e '@ANSWERS@/head' ]; then
  cat '@ANSWERS@/head'
  exit 0
fi
if [ "$sub" = ls-remote ] && [ -e '@ANSWERS@/refused' ]; then
  echo "fatal: Authentication failed for 'https://git.example.com/octo/alpha.git/'" >&2
  exit 128
fi
if [ "$sub" = ls-remote ] && [ -e '@ANSWERS@/missing' ]; then
  echo 'remote: Repository not found.' >&2
  echo "fatal: repository 'https://git.example.com/octo/alpha.git/' not found" >&2
  exit 128
fi
if [ "$sub" = ls-remote ] && [ -e '@ANSWERS@/leaky' ]; then
  echo "fatal: unable to access 'https://x-access-token:$SMITHAGENTS_GIT_TOKEN@git.example.com/octo/alpha.git/': The requested URL returned error: 500" >&2
  exit 128
fi
if [ "$sub" = fetch ] && [ -e '@ANSWERS@/slow' ]; then
  echo $$ > '@PID@'
  exec sleep 120
fi
if [ "$sub" = fetch ] && [ -e '@ANSWERS@/fetch-leaky' ]; then
  echo "fatal: unable to access 'https://x-access-token:$SMITHAGENTS_GIT_TOKEN@git.example.com/octo/alpha.git/': The requested URL returned error: 500" >&2
  exit 128
fi
if [ "$sub" = fetch ] && [ -e '@ANSWERS@/fetch-refused' ]; then
  echo "fatal: Authentication failed for 'https://git.example.com/octo/alpha.git/'" >&2
  exit 128
fi
if [ "$sub" = show-ref ] && [ -e '@ANSWERS@/show-ref-broken' ]; then
  echo 'fatal: bad object HEAD' >&2
  exit 128
fi
if [ "$sub" = fetch ]; then
  key=$(pwd -P | tr / _)
  if [ -e "@HOLDS@/$key" ]; then
    : > "@HOLDS@/$key.fetching"
    waited=0
    while [ -e "@HOLDS@/$key" ] && [ "$waited" -lt 1200 ]; do
      sleep 0.05
      waited=$((waited + 1))
    done
  fi
  if [ -e "@HOLDS@/$key.fail" ]; then
    echo "fatal: Authentication failed for 'https://git.example.com/octo/alpha.git/'" >&2
    exit 128
  fi
fi
if [ "$sub" = fetch ] && [ -e '@ANSWERS@/held' ]; then
  : > '@ANSWERS@/fetching'
  waited=0
  while [ -e '@ANSWERS@/held' ] && [ "$waited" -lt 1200 ]; do
    sleep 0.05
    waited=$((waited + 1))
  done
fi
if { [ "$sub" = ls-remote ] || [ "$sub" = fetch ]; } && [ -e '@ANSWERS@/delayed' ]; then
  sleep 3
fi
export HOME='@HOME@' XDG_CONFIG_HOME='@HOME@/.config' GIT_CONFIG_NOSYSTEM=1 GIT_ALLOW_PROTOCOL=file
unset GIT_CONFIG_GLOBAL GIT_CONFIG_PARAMETERS GIT_CONFIG_COUNT
exec '@REAL@' "$@""#;

impl World {
    /// A world over the real git `real`, whose `--version` said `version`:
    /// `<root>/home/.gitconfig` holds the rewrite and `[init] defaultBranch = main`.
    pub fn new(real: &Path, version: &str) -> World {
        // The product treats a git whose version does not parse as one that runs hooks from
        // configuration, so a test that would skip it must fail instead.
        let number = version
            .strip_prefix("git version ")
            .and_then(|rest| rest.split_whitespace().next())
            .unwrap_or_default();
        let mut parts = number.split('.');
        let numeric = |part: Option<&str>| {
            part.is_some_and(|p| p.chars().next().is_some_and(|c| c.is_ascii_digit()))
        };
        assert!(
            numeric(parts.next()) && numeric(parts.next()),
            "a git's version does not parse: {version}"
        );
        let tmp = TempDir::new().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
        let root = tmp
            .path()
            .canonicalize()
            .unwrap_or_else(|e| panic!("no canonical path: {e}"));
        let home = root.join("home");
        // A home with no configuration at all: the real question of `get-url` runs in it, so
        // no rewrite of the world's own changes the answer.
        let bare = root.join("bare-home");
        for dir in [
            home.join(".config"),
            bare.join(".config"),
            root.join("bin"),
            root.join("answers"),
            root.join("holds"),
        ] {
            std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("no folder: {e}"));
        }
        std::fs::write(
            home.join(".gitconfig"),
            format!(
                "[url \"file://{}/hosts/git.example.com/\"]\n\tinsteadOf = https://git.example.com/\n[init]\n\tdefaultBranch = main\n",
                root.display()
            ),
        )
        .unwrap_or_else(|e| panic!("no configuration: {e}"));
        let body = STAND_IN
            .replace("@CALLS@", &root.join("calls").display().to_string())
            .replace("@PID@", &root.join("pid").display().to_string())
            .replace("@TOKEN@", TOKEN)
            .replace("@ANSWERS@", &root.join("answers").display().to_string())
            .replace("@HOLDS@", &root.join("holds").display().to_string())
            .replace("@HOME@", &home.display().to_string())
            .replace("@BARE@", &bare.display().to_string())
            .replace("@REAL@", &real.display().to_string());
        let git = smithagents_test_support::shell_script(&root.join("bin/git"), &body);
        World {
            tmp,
            root,
            home,
            git,
            real: real.to_owned(),
            version: version.to_owned(),
        }
    }

    /// Appends `text` to `<root>/home/.gitconfig`.
    pub fn config(&self, text: &str) {
        let file = self.home.join(".gitconfig");
        let mut held = std::fs::read_to_string(&file).unwrap_or_default();
        held.push_str(text);
        std::fs::write(&file, held).unwrap_or_else(|e| panic!("no configuration: {e}"));
    }

    /// Writes `text` to `<root>/<name>`, making the folders above it; answers its path.
    pub fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.root.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("no folder: {e}"));
        }
        std::fs::write(&path, text).unwrap_or_else(|e| panic!("no file {name}: {e}"));
        path
    }

    /// A bare repository at `<root>/hosts/git.example.com/octo/alpha.git` whose `HEAD` names
    /// `branch`: a commit with the file `README` on it, one more on `other`, the tag `v1` on
    /// `branch`'s commit (made with [`World::git_out`]).
    pub fn remote(&self, branch: &str) {
        let source = self.root.join("remote-source");
        self.git_out(&self.root, &["init", "-q", "-b", branch, "remote-source"]);
        self.file("remote-source/README", "alpha\n");
        self.git_out(&source, &["add", "README"]);
        self.git_out(&source, &["commit", "-q", "-m", "one"]);
        self.git_out(&source, &["tag", "v1"]);
        self.git_out(&source, &["checkout", "-q", "-b", "other"]);
        self.git_out(&source, &["commit", "-q", "--allow-empty", "-m", "two"]);
        self.git_out(&source, &["checkout", "-q", branch]);
        let bare = self.root.join("hosts/git.example.com/octo/alpha.git");
        if let Some(parent) = bare.parent() {
            std::fs::create_dir_all(parent).unwrap_or_else(|e| panic!("no folder: {e}"));
        }
        self.git_out(
            &self.root,
            &[
                "clone",
                "-q",
                "--bare",
                &source.display().to_string(),
                &bare.display().to_string(),
            ],
        );
    }

    /// A git repository on `main` with one empty commit at `<root>/<name>`.
    pub fn repo(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        self.git_out(&self.root, &["init", "-q", "-b", "main", name]);
        self.git_out(&path, &["commit", "-q", "--allow-empty", "-m", "init"]);
        path
    }

    /// The test's own git (the real one) in `dir`, with the world's `HOME`,
    /// `GIT_CONFIG_NOSYSTEM=1`, `LC_ALL=C` and a fixed identity on its own `Command`; its
    /// output trimmed; a panic when it fails.
    pub fn git_out(&self, dir: &Path, args: &[&str]) -> String {
        let out = Command::new(&self.real)
            .current_dir(dir)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("LC_ALL", "C")
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .env_remove("GIT_CONFIG_GLOBAL")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap_or_else(|e| panic!("git {args:?} did not start: {e}"));
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// The calls recorded so far, in order (none when nothing ran).
    pub fn calls(&self) -> Vec<Call> {
        let Ok(text) = std::fs::read_to_string(self.root.join("calls")) else {
            return Vec::new();
        };
        let mut calls = Vec::new();
        let mut open: Option<Call> = None;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("args") {
                open = Some(Call {
                    args: rest.split('\u{1f}').skip(1).map(str::to_owned).collect(),
                    token: String::new(),
                    user: String::new(),
                    prompt: String::new(),
                    askpass: String::new(),
                    allow: String::new(),
                    global: String::new(),
                    pwd: PathBuf::new(),
                });
            } else if line == "end" {
                calls.extend(open.take());
            } else if let Some(call) = open.as_mut() {
                match line.split_once('=') {
                    Some(("token", value)) => call.token = value.to_owned(),
                    Some(("user", value)) => call.user = value.to_owned(),
                    Some(("prompt", value)) => call.prompt = value.to_owned(),
                    Some(("askpass", value)) => call.askpass = value.to_owned(),
                    Some(("allow", value)) => call.allow = value.to_owned(),
                    Some(("global", value)) => call.global = value.to_owned(),
                    Some(("pwd", value)) => call.pwd = PathBuf::from(value),
                    _ => {}
                }
            }
        }
        calls
    }

    /// From now on the stand-in answers so; it replaces the answer before.
    pub fn answer(&self, answer: Answer) {
        let dir = self.root.join("answers");
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                std::fs::remove_file(entry.path())
                    .unwrap_or_else(|e| panic!("an answer was not removed: {e}"));
            }
        }
        std::fs::write(dir.join(answer.file()), answer.text())
            .unwrap_or_else(|e| panic!("no answer: {e}"));
    }

    /// Waits (polling every 20 ms, for 30 s at most) until a fetch held by [`Answer::Held`]
    /// has begun; a panic when none does.
    pub async fn fetching(&self) {
        let began = self.root.join("answers/fetching");
        for _ in 0..1500 {
            if began.exists() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("no fetch began in 30 seconds");
    }

    /// Lets the fetch [`Answer::Held`] holds go on.
    pub fn release(&self) {
        match std::fs::remove_file(self.root.join("answers/held")) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => panic!("the held fetch was not released: {e}"),
        }
    }

    /// The file that holds, fails or marks the fetch run in `<root>/<name>`.
    fn hold_file(&self, name: &str, suffix: &str) -> PathBuf {
        let key = self.root.join(name).display().to_string().replace('/', "_");
        self.root.join("holds").join(format!("{key}{suffix}"))
    }

    /// From now on a `fetch` run in `<root>/<name>` waits (a minute at most) until
    /// [`World::release_in`], whatever the other answers are; fetches in other folders are
    /// not held.
    pub fn hold_fetch_in(&self, name: &str) {
        std::fs::write(self.hold_file(name, ""), "")
            .unwrap_or_else(|e| panic!("no hold for {name}: {e}"));
    }

    /// Makes the fetch held in `<root>/<name>` say the sign-in was refused (exit 128) when it
    /// is let go.
    pub fn fail_fetch_in(&self, name: &str) {
        std::fs::write(self.hold_file(name, ".fail"), "")
            .unwrap_or_else(|e| panic!("no failure for {name}: {e}"));
    }

    /// Waits (polling every 20 ms, for 30 s at most) until the fetch held in `<root>/<name>`
    /// has begun; a panic when none does.
    pub async fn fetching_in(&self, name: &str) {
        let began = self.hold_file(name, ".fetching");
        for _ in 0..1500 {
            if began.exists() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("no fetch began in {name} in 30 seconds");
    }

    /// Lets the fetch held in `<root>/<name>` go on.
    pub fn release_in(&self, name: &str) {
        match std::fs::remove_file(self.hold_file(name, "")) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => panic!("the held fetch in {name} was not released: {e}"),
        }
    }

    /// The id of the process the [`Answer::Slow`] fetch wrote, if any.
    pub fn waiting_pid(&self) -> Option<u32> {
        std::fs::read_to_string(self.root.join("pid"))
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    /// `<root>/clone-templates`.
    pub fn templates(&self) -> PathBuf {
        self.root.join("clone-templates")
    }

    /// `<root>/<name>`, not made.
    pub fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    pub fn runs_hooks_from_configuration(&self) -> bool {
        runs_hooks_from_configuration(&self.version)
    }
}

/// Each git `programs_to_test` names, by its absolute path (the first `git` of an absolute
/// folder of `PATH` for the one on `PATH`), with what its `--version` said.
pub fn gits() -> Vec<(PathBuf, String)> {
    programs_to_test()
        .into_iter()
        .map(|(program, version)| {
            if program.is_absolute() {
                return (program, version);
            }
            let path = std::env::var_os("PATH").unwrap_or_default();
            let found = std::env::split_paths(&path)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(&program))
                .find(|file| file.is_file())
                .unwrap_or_else(|| panic!("no {} on PATH", program.display()));
            (found, version)
        })
        .collect()
}

/// The credential a holder would give: `USER`, `git.example.com`, `TOKEN`.
pub fn credential() -> GitCredential {
    GitCredential {
        user: USER.to_owned(),
        host: "git.example.com".to_owned(),
        token: Secret::new(TOKEN),
    }
}

/// Every file under `dir` (links not followed) whose bytes hold `TOKEN`.
pub fn files_holding_token(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            found.extend(files_holding_token(&path));
        } else if kind.is_file() {
            let bytes = std::fs::read(&path).unwrap_or_default();
            if bytes
                .windows(TOKEN.len())
                .any(|window| window == TOKEN.as_bytes())
            {
                found.push(path);
            }
        }
    }
    found
}
