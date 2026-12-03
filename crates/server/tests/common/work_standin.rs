//! A stand-in for the command `work`, for the tests of command plugins: a
//! shell script a test writes into its own temporary folder and hands to a
//! `CommandFinder` or the daemon's `--work-bin` flag. No test runs a real
//! `work`: the stand-in answers a listing from the pages the test wrote, and
//! writes down how it was run (its arguments, its folder, the variables it
//! was given) for the test to read.

#![allow(dead_code)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use smithagents_plugin_host::CommandFinder;
use tempfile::TempDir;

/// A made-up secret holding the two characters a JSON writer may escape (`/`
/// as `\/`, `é` as `\u00e9`).
pub const WORK_TOKEN: &str = "w0rk/5ecret-pagé-value";

/// The script. `{dir}` is the stand-in's folder. `--version` answers the
/// contents of `version` (0.5.0 without one). A run notes itself in `out`;
/// the third argument is the kind of resource, the fifth the cursor when
/// the fourth is `--cursor`. `fail`, `slow` (past a one second limit),
/// `flood` (one byte over 5 MiB) and `empty` misbehave; any other kind
/// prints the page the test wrote for that kind and cursor.
const SCRIPT: &str = r#"#!/bin/sh
D='{dir}'
if [ "$1" = "--version" ]; then echo version >> "$D/out/versions"; printf 'work %s\n' "$(cat "$D/version" 2>/dev/null || echo 0.5.0)"; exit 0; fi
echo run >> "$D/out/runs"
printf '%s\n' "$@" > "$D/out/args"
pwd -P > "$D/out/cwd"
env | grep '^SMITHAGENTS_' > "$D/out/smith" || true
printf '%s' "$WORK_TOKEN" > "$D/out/token"
while [ -e "$D/hold" ]; do sleep 0.02; done
kind="$3"; cursor=first; [ "$4" = "--cursor" ] && cursor="$5"
case "$kind" in
  fail) exit 1 ;;
  slow) sleep 5 ;;
  flood) head -c 5242881 /dev/zero | tr '\0' x ;;
  empty) ;;
  *) cat "$D/pages/$kind.$cursor.json" ;;
esac
"#;

/// The stand-in's folder: `commands` holds `work`; `pages` the pages it
/// prints; `out` what it noted of its runs.
pub struct StandIn {
    dir: TempDir,
}

/// A stand-in `work` installed in a new temporary folder.
pub fn standin() -> StandIn {
    let dir = TempDir::new().unwrap();
    for folder in ["commands", "pages", "out"] {
        std::fs::create_dir(dir.path().join(folder)).unwrap();
    }
    let standin = StandIn { dir };
    standin.install_command();
    standin
}

impl StandIn {
    fn root(&self) -> &Path {
        self.dir.path()
    }

    /// The file the finder finds as `work`.
    pub fn command_path(&self) -> PathBuf {
        self.root().join("commands").join("work")
    }

    /// A stand-in whose first page of each `(kind, json)` is the document.
    pub fn with_pages(pages: &[(&str, &str)]) -> StandIn {
        let standin = standin();
        for (kind, json) in pages {
            standin.page(kind, None, json);
        }
        standin
    }

    /// A finder that searches only the stand-in's `commands` folder.
    pub fn finder(&self) -> CommandFinder {
        CommandFinder::new(vec![self.root().join("commands")])
    }

    /// The page printed for `kind` when it is asked for with `cursor` (the
    /// first page when none).
    pub fn page(&self, kind: &str, cursor: Option<&str>, json: &str) {
        let name = format!("{kind}.{}.json", cursor.unwrap_or("first"));
        std::fs::write(self.root().join("pages").join(name), json).unwrap();
    }

    /// Holds every listing open, after it noted its run, until
    /// [`Self::release`].
    pub fn hold(&self) {
        std::fs::write(self.root().join("hold"), "").unwrap();
    }

    /// Lets the held listings print their pages.
    pub fn release(&self) {
        std::fs::remove_file(self.root().join("hold")).unwrap();
    }

    /// What `--version` says from now on.
    pub fn set_version(&self, version: &str) {
        std::fs::write(self.root().join("version"), version).unwrap();
    }

    /// Takes `work` away: the finder finds none.
    pub fn remove_command(&self) {
        std::fs::remove_file(self.command_path()).unwrap();
    }

    /// Writes `work` (again), executable and never writable by the group.
    pub fn install_command(&self) {
        let script = SCRIPT.replace("{dir}", &self.root().display().to_string());
        let path = self.command_path();
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn out(&self, name: &str) -> PathBuf {
        self.root().join("out").join(name)
    }

    /// The arguments of the last run, taken: `None` when there was none
    /// since the last call.
    pub fn args(&self) -> Option<Vec<String>> {
        let path = self.out("args");
        let text = std::fs::read_to_string(&path).ok()?;
        std::fs::remove_file(&path).unwrap();
        Some(text.lines().map(str::to_owned).collect())
    }

    /// Forgets the runs so far: [`Self::runs`] counts from here, and no
    /// arguments are left to take.
    pub fn forget_runs(&self) {
        for name in ["runs", "versions", "args"] {
            let _ = std::fs::remove_file(self.out(name));
        }
    }

    /// How many times a listing ran (`--version` is counted by `version_runs`).
    pub fn runs(&self) -> usize {
        std::fs::read_to_string(self.out("runs")).map_or(0, |text| text.lines().count())
    }

    /// How many times `--version` was asked since the runs were forgotten.
    pub fn version_runs(&self) -> usize {
        std::fs::read_to_string(self.out("versions")).map_or(0, |text| text.lines().count())
    }

    /// The folder the last run was in, as the system names it.
    pub fn cwd(&self) -> PathBuf {
        PathBuf::from(std::fs::read_to_string(self.out("cwd")).unwrap().trim_end())
    }

    /// What the last run saw as `WORK_TOKEN`.
    pub fn token_seen(&self) -> String {
        std::fs::read_to_string(self.out("token")).unwrap()
    }

    /// The `SMITHAGENTS_*` variables the last run saw: none, when the
    /// text is empty.
    pub fn smithagents_vars(&self) -> String {
        std::fs::read_to_string(self.out("smith")).unwrap()
    }
}
