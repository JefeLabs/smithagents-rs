//! The clone's address, its credential, its refusals and the route's choice, with a test plugin for git.example.com.
mod common;

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use axum::http::StatusCode;
use common::clone::{
    files_holding_token, gits, Answer, Call, World, ADDRESS, BAD_HOOK, IDENTITY, TOKEN,
};
use common::hosts::{
    api, host_manifest, loaded, manager, plugin_row, role, role_without_git, synced, HostPlugin,
    HOST,
};
use common::logs::logs;
use serde_json::{json, Value};
use smithagents_core::agent::{Repo, MAX_CLONE_SOURCE_BYTES};
use smithagents_core::hosts::RepoHostState;
use smithagents_core::plugin::{PluginState, PluginStatus};
use smithagents_core::sign_ins::{SignIn, SignInState};
use smithagents_plugin_host::{Secret, SecretError, SecretSource, Unresolved};
use smithagents_plugin_protocol::PluginId;
use smithagents_server::events::EventBus;
use smithagents_server::git::{runs_hooks_from_configuration, with_git_program, GitError};
use smithagents_server::hosts::CloneCode::{
    self, CloneNotHttps as NotHttps, InvalidCloneSource as Invalid,
};
use smithagents_server::hosts::{
    clone_credential, clone_repo, clone_source, CLONE_HOOKS_WOULD_RUN, CLONE_NOT_HTTPS,
    INVALID_CLONE_SOURCE,
};
use smithagents_server::paths::Paths;
use smithagents_server::plugins::{Origin, PluginManager};
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::service::ServiceError;
use smithagents_server::store::Store;
use tempfile::TempDir;

const PLUG: &str = "hostplug";

/// A plugin to start: its id, its name, its `[provides.host]` text and its origin.
type Spec = (&'static str, &'static str, String, Origin);

/// A manager over its own store and plugins.
struct Fx {
    /// The only place the plugin manager's command finder searches: empty.
    _scratch: TempDir,
    store: Store,
    bus: EventBus,
    manager: PluginManager,
    /// What every plugin of the test answers its syncs from.
    plugin: Arc<HostPlugin>,
}

impl Fx {
    async fn start(specs: Vec<Spec>) -> Fx {
        let plugin = Arc::new(HostPlugin::default());
        let plugins = specs
            .into_iter()
            .map(|(id, name, role, origin)| {
                loaded(&host_manifest(id, name, &role), origin, &plugin)
            })
            .collect();
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e:?}"));
        let bus = EventBus::new(4096);
        let scratch = TempDir::new().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
        let manager = manager(&store, &bus, scratch.path(), plugins).await;
        Fx {
            _scratch: scratch,
            store,
            bus,
            manager,
            plugin,
        }
    }

    async fn synced(&self, plugin: &str, resource: &str) {
        synced(&self.manager, plugin, resource).await;
    }

    async fn status(&self, id: &str) -> PluginStatus {
        self.manager
            .get(id)
            .await
            .unwrap_or_else(|| panic!("no plugin {id}"))
    }
}

/// One plugin, `hostplug`, built in, with `role` as its `[provides.host]`.
fn holder(role: String) -> Vec<Spec> {
    vec![(PLUG, "Host Plug", role, Origin::Builtin)]
}

/// A secret source that counts what it is asked: the made-up token for `(hostplug, token)`,
/// or, made with [`Counting::refusing`], nothing for anything.
struct Counting {
    asked: AtomicUsize,
    refuses: bool,
}

impl Counting {
    fn new() -> Counting {
        Counting {
            asked: AtomicUsize::new(0),
            refuses: false,
        }
    }

    fn refusing() -> Counting {
        Counting {
            asked: AtomicUsize::new(0),
            refuses: true,
        }
    }

    fn count(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl SecretSource for Counting {
    async fn get(&self, _: &PluginId, _: &str) -> Result<Option<Secret>, SecretError> {
        Ok(None)
    }

    async fn resolve(&self, plugin: &PluginId, key: &str) -> Result<Secret, Unresolved> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        if !self.refuses && plugin.to_string() == PLUG && key == "token" {
            Ok(Secret::new(TOKEN))
        } else {
            Err(Unresolved("nothing is configured for it".to_owned()))
        }
    }
}

#[test]
fn an_address_is_taken_only_as_an_https_address_of_a_hosted_repository() {
    let long = format!(
        "https://git.example.com/octo/{}",
        "a".repeat(MAX_CLONE_SOURCE_BYTES)
    );
    for (text, code) in [
        ("http://git.example.com/octo/alpha.git", NotHttps),
        ("HTTP://git.example.com/octo/alpha.git", NotHttps),
        ("ssh://git@git.example.com/octo/alpha.git", NotHttps),
        ("git://git.example.com/octo/alpha.git", NotHttps),
        ("file:///path/to/alpha", NotHttps),
        ("git@git.example.com:octo/alpha.git", NotHttps),
        ("HTTPS://git.example.com/octo/alpha.git", Invalid),
        ("https://user@git.example.com/octo/alpha.git", Invalid),
        (
            "https://user:password@git.example.com/octo/alpha.git",
            Invalid,
        ),
        ("https://git.example.com:8443/octo/alpha.git", Invalid),
        ("https://git.example.com./octo/alpha.git", Invalid),
        ("https://git_example.com/octo/alpha.git", Invalid),
        // U+212A KELVIN SIGN would lower-case to `k` with `to_lowercase`: a host outside
        // ASCII is refused.
        ("https://\u{212A}.example.com/octo/alpha.git", Invalid),
        ("https://git.example.com/octo/alpha.git?tab=1", Invalid),
        ("https://git.example.com/octo/alpha.git#top", Invalid),
        ("https://git.example.com/alpha", Invalid),
        ("https://git.example.com/octo/../alpha", Invalid),
        ("https://git.example.com/octo/al pha", Invalid),
        ("https://git.example.com/octo/al\u{200b}pha", Invalid),
        ("https://git.example.com", Invalid),
        ("/path/to/alpha", Invalid),
        ("", Invalid),
        (long.as_str(), Invalid),
    ] {
        let Err(refused) = clone_source(text) else {
            panic!("{text} was taken");
        };
        assert_eq!(refused.code, code, "{text}");
        let want = if code == NotHttps {
            CLONE_NOT_HTTPS
        } else {
            INVALID_CLONE_SOURCE
        };
        assert_eq!(refused.sentence, want, "{text}");
    }
    let Ok(source) = clone_source("https://Git.Example.com/Octo/Alpha.git") else {
        panic!("a plain address was refused");
    };
    assert_eq!(
        (source.address(), source.host(), source.identity()),
        (
            "https://Git.Example.com/Octo/Alpha.git",
            "git.example.com",
            "git.example.com/octo/alpha"
        )
    );
    assert!(!format!("{source:?}").contains("Octo"));
}

#[tokio::test]
async fn a_credential_is_given_only_for_a_host_its_holder_names_exactly() {
    let fx = Fx::start(holder(role(&[HOST]))).await;
    let secrets = Counting::new();
    for host in [
        "sub.git.example.com",
        "git.example.com.example.org",
        "xgit.example.com",
        "git.example.co",
        "example.com",
    ] {
        let Ok(source) = clone_source(&format!("https://{host}/octo/alpha.git")) else {
            panic!("{host} was refused as an address");
        };
        assert!(
            clone_credential(&fx.manager, &secrets, &source)
                .await
                .is_none(),
            "{host}"
        );
    }
    assert_eq!(secrets.count(), 0, "a secret was resolved for another host");
    for address in [ADDRESS, "https://GIT.example.com/octo/alpha.git"] {
        let Ok(source) = clone_source(address) else {
            panic!("{address} was refused");
        };
        let Some(given) = clone_credential(&fx.manager, &secrets, &source).await else {
            panic!("no credential for {address}");
        };
        assert_eq!(
            (given.plugin_id.as_str(), given.plugin_name.as_str()),
            (PLUG, "Host Plug")
        );
        assert_eq!(
            (
                given.credential.user.as_str(),
                given.credential.host.as_str()
            ),
            ("x-access-token", HOST)
        );
        assert!(
            given.credential.token.expose() == TOKEN,
            "the credential does not hold the holder's secret"
        );
        assert!(!format!("{given:?}").contains(TOKEN));
    }
    // The hosts the status names are the hosts git can be given the secret for.
    assert_eq!(fx.status(PLUG).await.git_hosts, vec![HOST.to_owned()]);
}

#[tokio::test]
async fn no_credential_without_a_ready_holder_whose_role_gives_git() {
    let Ok(source) = clone_source(ADDRESS) else {
        panic!("the address was refused");
    };
    let secrets = Counting::new();
    let fx = Fx::start(holder(role_without_git(&[HOST]))).await;
    assert!(
        clone_credential(&fx.manager, &secrets, &source)
            .await
            .is_none(),
        "a role without git"
    );
    let fx = Fx::start(holder(role(&[HOST]))).await;
    fx.manager
        .set_enabled(PLUG, false)
        .await
        .unwrap_or_else(|e| panic!("the plugin was not turned off: {e:?}"));
    assert!(
        clone_credential(&fx.manager, &secrets, &source)
            .await
            .is_none(),
        "a holder turned off"
    );
    let fx = Fx::start(holder(role(&[HOST]))).await;
    fx.plugin.refuse_syncs();
    fx.synced(PLUG, "repos").await;
    let PluginState::NeedsAuth { .. } = fx.status(PLUG).await.state else {
        panic!("the holder is not held");
    };
    assert!(
        clone_credential(&fx.manager, &secrets, &source)
            .await
            .is_none(),
        "a holder that cannot run"
    );
    assert_eq!(
        secrets.count(),
        0,
        "a secret was resolved for a holder that cannot give it"
    );
    let fx = Fx::start(holder(role(&[HOST]))).await;
    let refusing = Counting::refusing();
    assert!(
        clone_credential(&fx.manager, &refusing, &source)
            .await
            .is_none(),
        "a secret that does not resolve"
    );
    assert_eq!(refusing.count(), 1);
}

/// A world with a remote on `trunk`, the plugins of `Fx` and a coordinator over the same
/// store whose home is `<root>/daemon/home`.
struct Cloning {
    fx: Fx,
    w: World,
    coord: RepoCoordinator,
    secrets: Counting,
}

impl Cloning {
    /// The world runs the first git that runs hooks from configuration, else the first.
    async fn new(role: Option<String>) -> Cloning {
        let mut all = gits();
        let at = all
            .iter()
            .position(|(_, version)| runs_hooks_from_configuration(version))
            .unwrap_or(0);
        let (real, version) = all.remove(at);
        let w = World::new(&real, &version);
        w.remote("trunk");
        let fx = Fx::start(role.map_or_else(Vec::new, holder)).await;
        let home = w.path("daemon/home");
        let coord = RepoCoordinator::new(fx.store.clone(), Paths { home });
        Cloning {
            fx,
            w,
            coord,
            secrets: Counting::new(),
        }
    }

    /// The clone into `<root>/<name>`, through the world's stand-in.
    async fn clone(
        &self,
        name: &str,
        clone_from: Option<&str>,
        rows: &[SignIn],
    ) -> Result<Repo, ServiceError> {
        with_git_program(
            self.w.git.clone(),
            clone_repo(
                &self.coord,
                &self.fx.manager,
                &self.secrets,
                rows,
                &self.w.path(name),
                clone_from,
            ),
        )
        .await
    }
}

/// The code and sentence of a clone's refusal; its status is its code's.
fn clone_refusal(r: Result<Repo, ServiceError>) -> (CloneCode, String) {
    let e = r
        .err()
        .unwrap_or_else(|| panic!("the clone was not refused"));
    let (status, code) = e.status_and_code();
    match e {
        ServiceError::Clone(refusal) => {
            assert_eq!((status, code), (refusal.code.status(), refusal.code.code()));
            (refusal.code, refusal.sentence)
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_clone_with_the_holders_sign_in_gives_git_the_token_only_by_name() {
    let logs = logs();
    let c = Cloning::new(Some(role(&[HOST]))).await;
    let repo = c
        .clone("alpha", Some(ADDRESS), &[])
        .await
        .unwrap_or_else(|e| panic!("{e:?}"));
    let calls = c.w.calls();
    let given: Vec<&str> = calls
        .iter()
        .filter(|call| call.token == "given")
        .map(Call::sub)
        .collect();
    assert_eq!(given, ["ls-remote", "fetch"]);
    assert!(calls
        .iter()
        .all(|call| call.args.iter().all(|a| !a.contains(TOKEN))));
    assert_eq!(
        files_holding_token(&c.w.path("alpha")),
        Vec::<PathBuf>::new()
    );
    assert_eq!(
        files_holding_token(&c.w.path("daemon")),
        Vec::<PathBuf>::new()
    );
    assert_eq!(c.secrets.count(), 1);
    assert!(!logs.text().contains(TOKEN), "the token is in the log");
    let root = c.w.root.display().to_string();
    for line in logs.lines_with(&["clone"]) {
        for never in [ADDRESS, "octo/alpha", root.as_str()] {
            assert!(!line.contains(never), "{line}");
        }
    }
    assert!(
        !logs.lines_with(&["a clone started", PLUG]).is_empty(),
        "{}",
        logs.text()
    );
    let host = with_git_program(
        c.w.git.clone(),
        smithagents_server::hosts::host_of(&c.fx.manager, &repo),
    )
    .await;
    assert_eq!(
        (
            host.state,
            host.identity.as_deref(),
            host.plugin_id.as_deref()
        ),
        (RepoHostState::Ready, Some(IDENTITY), Some(PLUG))
    );
}

#[tokio::test]
async fn a_refused_clone_names_the_holders_sign_in_row_or_says_none_gave_one() {
    const NEEDS: &str =
        "git.example.com refused the clone: it needs a sign-in that can read the repository.";
    let c = Cloning::new(Some(role(&[HOST]))).await;
    c.w.answer(Answer::Refused);
    let rows = [plugin_row(
        PLUG,
        SignInState::SignedOut,
        Some("No token is set."),
    )];
    for (name, rows, want) in [
        (
            "one",
            &rows[..],
            format!("{NEEDS} Host Plug on this runtime: No token is set."),
        ),
        (
            "two",
            &[][..],
            format!("{NEEDS} Host Plug on this runtime: signed in."),
        ),
    ] {
        assert_eq!(
            clone_refusal(c.clone(name, Some(ADDRESS), rows).await),
            (CloneCode::CloneRefused, want)
        );
        assert!(!c.w.path(name).exists(), "{name} is left");
    }
    // A row with no message reads its own state's words, never "signed in" for another state.
    for (name, state, words) in [
        ("in", SignInState::SignedIn, "signed in"),
        ("out", SignInState::SignedOut, "signed out"),
        ("refused", SignInState::Refused, "refused"),
        ("other", SignInState::OtherSignIn, "another sign-in"),
        ("unknown", SignInState::Unknown, "cannot tell"),
        ("unchecked", SignInState::Unchecked, "not checked"),
    ] {
        let rows = [plugin_row(PLUG, state, None)];
        let want = format!("{NEEDS} Host Plug on this runtime: {words}.");
        assert_eq!(
            clone_refusal(c.clone(name, Some(ADDRESS), &rows).await),
            (CloneCode::CloneRefused, want),
            "{name}"
        );
    }
    let c = Cloning::new(None).await;
    c.w.answer(Answer::Refused);
    assert_eq!(
        clone_refusal(c.clone("three", Some(ADDRESS), &[]).await),
        (
            CloneCode::CloneRefused,
            "git.example.com refused the clone: it needs a sign-in that can read the repository, and no plugin on this runtime gives one for git.example.com, so git used this machine's own setup.".to_owned()
        )
    );
    assert!(!c.w.path("three").exists());
}

#[tokio::test]
async fn a_failed_clone_says_which_repository_and_why() {
    let c = Cloning::new(Some(role(&[HOST]))).await;
    c.w.answer(Answer::Missing);
    assert_eq!(
        clone_refusal(c.clone("one", Some(ADDRESS), &[]).await),
        (
            CloneCode::CloneFailed,
            "The clone of git.example.com/octo/alpha failed: fatal: repository 'https://git.example.com/octo/alpha.git/' not found. The repository may not exist, or it needs a sign-in that can read it.".to_owned()
        )
    );
    c.w.answer(Answer::Leaky);
    let (code, sentence) = clone_refusal(c.clone("two", Some(ADDRESS), &[]).await);
    assert_eq!(code, CloneCode::CloneFailed);
    assert!(
        sentence.contains("[SMITHAGENTS_GIT_TOKEN]") && !sentence.contains(TOKEN),
        "{sentence}"
    );
    c.w.answer(Answer::Head(String::new()));
    let e = c.clone("three", Some(ADDRESS), &[]).await.unwrap_err();
    assert!(
        matches!(e, ServiceError::Git(GitError::NoDefaultBranch)),
        "{e:?}"
    );
    assert_eq!(
        e.status_and_code(),
        (StatusCode::BAD_REQUEST, "no_default_branch")
    );
    if c.w.runs_hooks_from_configuration() {
        let c = Cloning::new(Some(role(&[HOST]))).await;
        c.w.config(BAD_HOOK);
        assert_eq!(
            clone_refusal(c.clone("four", Some(ADDRESS), &[]).await),
            (
                CloneCode::CloneHooksWouldRun,
                CLONE_HOOKS_WOULD_RUN.to_owned()
            )
        );
    }
}

#[tokio::test]
async fn an_address_that_is_not_https_is_refused_before_any_secret_or_git() {
    let c = Cloning::new(Some(role(&[HOST]))).await;
    for (clone_from, code, sentence) in [
        (
            Some("http://git.example.com/octo/alpha.git"),
            NotHttps,
            CLONE_NOT_HTTPS,
        ),
        (
            Some("ssh://git@git.example.com/octo/alpha.git"),
            NotHttps,
            CLONE_NOT_HTTPS,
        ),
        (None, Invalid, INVALID_CLONE_SOURCE),
    ] {
        assert_eq!(
            clone_refusal(c.clone("alpha", clone_from, &[]).await),
            (code, sentence.to_owned()),
            "{clone_from:?}"
        );
    }
    assert_eq!(
        c.secrets.count(),
        0,
        "a secret was resolved for an address that is refused"
    );
    assert!(c.w.calls().is_empty(), "git ran");
    assert!(!c.w.path("alpha").exists());
}

#[tokio::test]
async fn the_log_holds_codes_only() {
    let logs = logs();
    let c = Cloning::new(Some(role(&[HOST]))).await;
    c.w.answer(Answer::Refused);
    clone_refusal(c.clone("refused", Some(ADDRESS), &[]).await);
    c.w.answer(Answer::Missing);
    clone_refusal(c.clone("missing", Some(ADDRESS), &[]).await);
    let lines = logs.lines_with(&["clone"]);
    assert!(
        lines.iter().any(|l| l.contains("clone_refused"))
            && lines.iter().any(|l| l.contains("clone_failed")),
        "{lines:?}"
    );
    let root = c.w.root.display().to_string();
    for line in &lines {
        for never in [
            TOKEN,
            ADDRESS,
            "octo",
            "not found",
            "Authentication failed",
            root.as_str(),
        ] {
            assert!(!line.contains(never), "{line}");
        }
    }
}

#[tokio::test]
async fn an_address_git_would_change_is_told_so_without_the_url() {
    let c = Cloning::new(Some(role(&[HOST]))).await;
    let rewritten = "https://user:made-up-rewrite-secret@git.example.org/octo/alpha.git";
    c.w.answer(Answer::GetUrl(rewritten.to_owned()));
    let (code, sentence) = clone_refusal(c.clone("one", Some(ADDRESS), &[]).await);
    assert_eq!(code, CloneCode::CloneFailed);
    assert_eq!(
        sentence,
        "The clone of git.example.com/octo/alpha failed: this computer's git configuration changes the address git would use (a url.\u{2026}insteadOf rule or another remote.origin.url), so the host's sign-in is not used for it; narrow that rule, then try again."
    );
    assert!(
        !sentence.contains("made-up-rewrite-secret") && !sentence.contains("example.org"),
        "{sentence}"
    );
    assert!(
        c.w.calls().iter().all(|call| call.token != "given"),
        "a call carried the credential"
    );
    assert!(!c.w.path("one").exists());
}

#[tokio::test]
async fn the_route_refuses_a_clone_it_cannot_take_before_git_runs() {
    let fx = Fx::start(vec![]).await;
    let api = api(&fx.store, &fx.bus, &fx.manager);
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no folder: {e}"));
    let at = dir.path().join("alpha");
    let body = |v: &Value| v.to_string();
    for (sent, status, code) in [
        (
            json!({ "path": at, "source_control": "clone" }),
            400,
            "invalid_clone_source",
        ),
        (
            json!({ "path": at, "source_control": "clone", "clone_from": "http://git.example.com/octo/alpha.git" }),
            400,
            "clone_not_https",
        ),
        (
            json!({ "path": at, "source_control": "git", "clone_from": ADDRESS }),
            400,
            "bad_request",
        ),
        (
            json!({ "path": at, "clone_from": ADDRESS }),
            400,
            "bad_request",
        ),
    ] {
        let (got, answer) = api.post("/v1/repos", &body(&sent)).await;
        assert_eq!(
            (got, answer["error"].as_str()),
            (status, Some(code)),
            "{sent}"
        );
        assert!(!at.exists());
    }
}
