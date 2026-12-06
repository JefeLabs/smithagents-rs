//! The made-up secrets provider of the tests: the plugin `fake-vault` and its
//! command, the script `tests/bin/fake-vault`, copied into a test's own
//! directory, which is the only place a [`CommandFinder`] from
//! [`FakeVault::finder`] looks. No vault or password manager of the machine
//! is ever found or run.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use smithagents_plugin_host::{CallError, CallHandle, CommandFinder, PluginRuntime};
use smithagents_plugin_protocol::{HostMode, Manifest, SyncPage, SyncRequest};
use smithagents_server::plugins::{LoadedPlugin, Origin, PluginBackend};

/// The vault's manifest: its command, given the vault's own secret `config`
/// as `FAKE_VAULT_CONFIG`, the secrets role bound to that command, and its
/// `[sign_in]` (Task 2 of the sign-in service: `login`, `logout` and a
/// `status` check whose exit 4 means signed out).
pub const VAULT_MANIFEST: &str = r#"id = "fake-vault"
name = "Fake Vault"
version = "0.1.0"
contract = 1
host = "in-process"

[[commands]]
name = "fake-vault"
label = "Fake Vault CLI"
env = { FAKE_VAULT_CONFIG = "config" }

[[secrets]]
key = "config"
label = "Device configuration"
help = "Set FAKE_VAULT_CONFIG where the daemon starts."

[provides.secrets]
reference_label = "Path"
reference_example = "team/github-token"

[provides.secrets.command]
name = "fake-vault"
args = ["get", "{reference}"]
timeout_secs = 10
not_found_exit = [3]
signed_out_exit = [4]

[sign_in]
label = "Fake Vault"
secrets = []
help = "Sign in with the Fake Vault CLI where the daemon runs."

[sign_in.command]
command = "fake-vault"
sign_in = ["login"]
sign_out = ["logout"]
check = ["status"]
signed_out_exit = [4]
"#;

const FAKE_VAULT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/bin/fake-vault");

/// One test's fake vault. `bin` holds the command `fake-vault`; `dir` is its
/// control directory (the script finds it as `<bin>/../vault` when
/// `FAKE_VAULT_DIR` is unset, which no test sets).
pub struct FakeVault {
    pub bin: PathBuf,
    pub dir: PathBuf,
}

impl FakeVault {
    /// Copies the script to `<root>/bin/fake-vault` (mode 0755) and creates
    /// `<root>/vault`. Called again with the same root, it puts the command
    /// back and keeps what the control directory holds.
    pub fn new(root: &Path) -> FakeVault {
        let (bin, dir) = (root.join("bin"), root.join("vault"));
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(&dir).unwrap();
        let to = bin.join("fake-vault");
        fs::copy(FAKE_VAULT, &to).unwrap();
        fs::set_permissions(&to, fs::Permissions::from_mode(0o755)).unwrap();
        // Run once, untimed, writing nothing: a first start of a new file
        // can be slow or refused under load.
        smithagents_test_support::warm(&to);
        FakeVault { bin, dir }
    }

    /// A finder that searches `bin` only.
    pub fn finder(&self) -> CommandFinder {
        CommandFinder::new(vec![self.bin.clone()])
    }

    /// Every run so far, in order: its arguments joined by spaces.
    pub fn calls(&self) -> Vec<String> {
        self.read("calls.log").lines().map(str::to_owned).collect()
    }

    /// Of every run, one after the other, the variables it was given whose
    /// names begin with `FAKE_VAULT_` or `SMITHAGENTS_`. It holds the vault's
    /// own made-up secret: it stays in the test's scratch folder and is never
    /// printed whole.
    pub fn env_log(&self) -> String {
        self.read("env.log")
    }

    /// The working directory of every run, a line each.
    pub fn cwd_log(&self) -> String {
        self.read("cwd.log")
    }

    /// Writes the control file `file` (`value`, `delay`, `version`, `hang`,
    /// `fail`, `killed`, `signed-out`, `not-found`, `two-lines`, `too-much`,
    /// `not-text`).
    pub fn set(&self, file: &str, text: &str) {
        fs::write(self.dir.join(file), text).unwrap();
    }

    /// Removes the control file `file`, if it is there.
    pub fn clear(&self, file: &str) {
        let _ = fs::remove_file(self.dir.join(file));
    }

    /// A file of the control directory, empty when it is missing.
    pub fn read(&self, file: &str) -> String {
        fs::read_to_string(self.dir.join(file)).unwrap_or_default()
    }
}

/// A provider is never synced: it declares no resource.
struct NeverSynced;

#[async_trait]
impl PluginRuntime for NeverSynced {
    fn mode(&self) -> HostMode {
        HostMode::InProcess
    }

    async fn sync(&self, _call: CallHandle, _req: SyncRequest) -> Result<SyncPage, CallError> {
        panic!("a secrets provider is never synced");
    }
}

/// The vault as a built-in plugin, from [`VAULT_MANIFEST`].
pub fn vault_plugin() -> LoadedPlugin {
    vault_plugin_of(VAULT_MANIFEST, Origin::Builtin)
}

/// A vault plugin of the manifest `text` (the vault's, changed by the test)
/// and `origin`, with a runtime that is never synced.
pub fn vault_plugin_of(text: &str, origin: Origin) -> LoadedPlugin {
    LoadedPlugin {
        manifest: Manifest::parse(text).unwrap(),
        origin,
        backend: Ok(PluginBackend::Code(Arc::new(NeverSynced))),
        icons: Vec::new(),
        notes: Vec::new(),
    }
}
