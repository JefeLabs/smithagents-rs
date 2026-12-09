//! An agent's pull request: drafted from its intent and refused in the design's order, over
//! a plugin of the test's own for `git.example.com` and repositories the test makes.
mod common;

use std::cell::Cell;
use std::sync::Arc;

use chrono::Utc;
use common::hosts::{
    add_repo, agent_on, api, criterion, host_manifest, host_manifest_without_draft, intent_on,
    issue, loaded, manager, plugin_row, repository, role, synced, Api, HostPlugin, Service, HOST,
};
use serde_json::json;
use smithagents_core::action::RunState;
use smithagents_core::agent::{Agent, Delivery, Isolation, Repo, MAX_BRANCH_BYTES};
use smithagents_core::feedback::{FeedbackOrigin, IdeaPackage};
use smithagents_core::hosts::OpenPullRequest;
use smithagents_core::ids::{ActionRunId, AgentId, IntentId};
use smithagents_core::intent::{Intent, IntentOrigin, Item, ItemStatus};
use smithagents_core::plugin::{PluginState, PluginStatus, RecordRef};
use smithagents_core::sandbox::{AgentSandbox, SandboxKind};
use smithagents_core::sign_ins::{SignIn, SignInState};
use smithagents_server::events::EventBus;
use smithagents_server::hosts::{
    check_pull_request, PullRequestChecked, HIDDEN_IN_PULL_REQUEST, INVALID_PULL_REQUEST,
};
use smithagents_server::plugins::{Origin, PluginManager};
use smithagents_server::service::ServiceError;
use smithagents_server::store::Store;
use tempfile::TempDir;

const ALPHA: &str = "git.example.com/octo/alpha";
const ORIGIN: &str = "https://git.example.com/octo/alpha.git";
const PLUG: &str = "hostplug";

/// A ready holder `hostplug` ("Host Plug") whose `repos` lists `repository(ALPHA, ALPHA)` and
/// whose `issues` lists `issue("git.example.com/octo/alpha#7", "#7", "Parser crashes on an
/// empty file", ALPHA)`, both synced, over a repository whose origin is ORIGIN. Each test
/// makes its own agent.
async fn ready() -> Fx {
    Fx::ready_with_role(&role(&[HOST])).await
}

/// The test's world: a manager over one plugin, the routes over it, and a repository.
struct Fx {
    store: Store,
    /// The only place the plugin manager's command finder searches: empty.
    _scratch: TempDir,
    /// Where the test's repositories and worktree folders are.
    dir: TempDir,
    manager: PluginManager,
    /// What the plugin answers its syncs from.
    plugin: Arc<HostPlugin>,
    api: Api,
    /// The repository whose origin is ORIGIN.
    repo: Repo,
    /// How many worktree folders the test has named.
    made: Cell<u32>,
}

impl Fx {
    async fn ready_with_role(role: &str) -> Fx {
        Fx::ready_with_manifest(&host_manifest(PLUG, "Host Plug", role)).await
    }

    /// `ready()` over a holder whose action `open` declares neither `draft` nor `closes`.
    async fn ready_with_lean_action() -> Fx {
        let manifest = host_manifest(PLUG, "Host Plug", &role(&[HOST]))
            .replace(
                "  { key = \"draft\", label = \"Draft\", type = \"bool\" },\n",
                "",
            )
            .replace(
                "  { key = \"closes\", label = \"Closes\", type = \"text\", options_from = { resource = \"issues\" } },\n",
                "",
            );
        assert!(!manifest.contains("\"closes\"") && !manifest.contains("\"draft\""));
        Fx::ready_with_manifest(&manifest).await
    }

    async fn ready_with_manifest(manifest: &str) -> Fx {
        let plugin = Arc::new(HostPlugin::default());
        let plugins = vec![loaded(manifest, Origin::Builtin, &plugin)];
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e:?}"));
        let bus = EventBus::new(4096);
        let scratch = TempDir::new().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
        let dir = TempDir::new().unwrap_or_else(|e| panic!("no repositories folder: {e}"));
        let manager = manager(&store, &bus, scratch.path(), plugins).await;
        let api = api(&store, &bus, &manager);
        plugin.set_records("repos", vec![repository(ALPHA, ALPHA)]);
        plugin.set_records(
            "issues",
            vec![issue(
                "git.example.com/octo/alpha#7",
                "#7",
                "Parser crashes on an empty file",
                ALPHA,
            )],
        );
        synced(&manager, PLUG, "repos").await;
        synced(&manager, PLUG, "issues").await;
        let repo = add_repo(&store, &dir.path().join("alpha"), Some(ORIGIN), Utc::now()).await;
        Fx {
            store,
            _scratch: scratch,
            dir,
            manager,
            plugin,
            api,
            repo,
            made: Cell::new(0),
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

    /// A record of the holder.
    fn record(&self, resource: &str, id: &str) -> RecordRef {
        RecordRef {
            plugin_id: PLUG.into(),
            resource: resource.into(),
            id: id.into(),
        }
    }

    /// An agent of the fixture's repository: on `branch` (none: a folder agent), working on
    /// `intent`.
    async fn agent(&self, branch: Option<&str>, intent: Option<IntentId>) -> Agent {
        self.agent_of(&self.repo, branch, intent).await
    }

    /// An agent of `repo` on `branch`, with no intent.
    async fn agent_in(&self, repo: &Repo, branch: Option<&str>) -> Agent {
        self.agent_of(repo, branch, None).await
    }

    async fn agent_of(&self, repo: &Repo, branch: Option<&str>, intent: Option<IntentId>) -> Agent {
        self.made.set(self.made.get() + 1);
        let worktree = self
            .dir
            .path()
            .join(format!("worktree-{}", self.made.get()));
        agent_on(&self.store, repo, &worktree, branch, intent).await
    }

    /// A repository named `name`, with source control and `origin` when given.
    async fn repo_with_origin(&self, name: &str, origin: Option<&str>) -> Repo {
        add_repo(&self.store, &self.dir.path().join(name), origin, Utc::now()).await
    }

    /// An intent of the fixture's repository.
    async fn intent(
        &self,
        title: &str,
        criteria: Vec<Item>,
        base_branch: Option<&str>,
        record: Option<RecordRef>,
    ) -> Intent {
        intent_on(
            &self.store,
            &self.repo,
            title,
            criteria,
            base_branch,
            record.map(IntentOrigin::Record),
        )
        .await
    }

    /// An intent that prepared an idea.
    async fn intent_with_idea(&self) -> Intent {
        let idea = IdeaPackage {
            explainer: false,
            diagrams: false,
            demo_video: false,
            pr_url: None,
            not_done: None,
            implementation_intent_id: None,
            pr_commit: None,
            pr_pushed: false,
        };
        let origin = FeedbackOrigin {
            folder: "docs/issues/2026-11-26-fix-login".into(),
            branch: "idea/fix-login".into(),
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            idea: Some(idea),
        };
        intent_on(
            &self.store,
            &self.repo,
            "An idea",
            vec![],
            Some("idea/fix-login"),
            Some(IntentOrigin::Feedback(origin)),
        )
        .await
    }

    /// The `GET`'s answer to `agent`, a refusal: its status, `error` and `message`.
    async fn draft_refusal(&self, agent: AgentId) -> (u16, String, String) {
        let (status, body) = self
            .api
            .get(&format!("/v1/agents/{agent}/pull-request"))
            .await;
        let text = |key: &str| body[key].as_str().unwrap_or_default().to_owned();
        (status, text("error"), text("message"))
    }

    /// The `POST`'s answer to `agent` with `body`, a refusal: its status, `error` and
    /// `message`.
    async fn open_refusal(&self, agent: AgentId, body: &str) -> (u16, String, String) {
        let (status, body) = self
            .api
            .post(&format!("/v1/agents/{agent}/pull-request"), body)
            .await;
        let text = |key: &str| body[key].as_str().unwrap_or_default().to_owned();
        (status, text("error"), text("message"))
    }

    /// The test's temporary folder.
    fn root(&self) -> &std::path::Path {
        self.dir.path()
    }
}

/// `check_pull_request` of `agent` with no sign-in row.
async fn check(fx: &Fx, agent: AgentId) -> Result<PullRequestChecked, ServiceError> {
    check_pull_request(&fx.store, &fx.manager, &[], agent).await
}

#[tokio::test]
async fn a_checked_pull_request_prints_no_path_and_no_text() {
    let fx = ready().await;
    let intent = fx
        .intent(
            "A title nobody prints",
            vec![criterion("A body nobody prints.", ItemStatus::Accepted)],
            Some("release-never-printed"),
            Some(fx.record("issues", "git.example.com/octo/alpha#7")),
        )
        .await;
    let agent = fx.agent(Some("agent/secret-branch"), Some(intent.id)).await;
    let checked = check(&fx, agent.id).await.unwrap();
    // The draft carries a body, a base and a `closes`; none of it is printed.
    assert!(!checked.draft.body.is_empty() && checked.draft.closes.is_some());
    assert_eq!(checked.draft.base, "release-never-printed");
    assert_eq!(
        format!("{checked:?}"),
        "PullRequestChecked { plugin_id: \"hostplug\", action: \"open\", .. }"
    );
}

#[tokio::test]
async fn the_draft_is_made_of_the_agent_s_intent() {
    let fx = ready().await;
    let intent = fx
        .intent(
            "Parser reads an empty file",
            vec![
                criterion("An empty file reads as no records.", ItemStatus::Accepted),
                criterion("A dropped one.", ItemStatus::Dropped),
                criterion("The error names the file.", ItemStatus::Accepted),
            ],
            Some("release"),
            Some(fx.record("issues", "git.example.com/octo/alpha#7")),
        )
        .await;
    let agent = fx
        .agent(Some("agent/mercury-1a2b3c4d"), Some(intent.id))
        .await;
    let (status, body) = fx
        .api
        .get(&format!("/v1/agents/{}/pull-request", agent.id))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({
            "agent_id": agent.id.to_string(), "repository": ALPHA,
            "plugin_id": "hostplug", "plugin_name": "Host Plug",
            "head": "agent/mercury-1a2b3c4d", "base": "release",
            "title": "Parser reads an empty file",
            "body": "## Acceptance criteria\n\n- An empty file reads as no records.\n- The error names the file.\n",
            "draft": false, "offers_draft": true,
            "closes": { "id": "git.example.com/octo/alpha#7", "reference": "#7", "title": "Parser crashes on an empty file" },
        })
    );
}

#[tokio::test]
async fn the_draft_says_whether_its_action_offers_a_draft() {
    let offering = ready().await;
    let agent = offering.agent(Some("agent/a"), None).await;
    let draft = check(&offering, agent.id)
        .await
        .unwrap_or_else(|e| panic!("refused: {e}"))
        .draft;
    assert!(draft.offers_draft);
    let manifest = host_manifest_without_draft(PLUG, "Host Plug", &role(&[HOST]));
    let lean = Fx::ready_with_manifest(&manifest).await;
    let agent = lean.agent(Some("agent/a"), None).await;
    let draft = check(&lean, agent.id)
        .await
        .unwrap_or_else(|e| panic!("refused: {e}"))
        .draft;
    assert!(!draft.offers_draft);
}

#[tokio::test]
async fn a_container_agent_not_delivered_is_refused_before_its_host() {
    let fx = ready().await;
    // No plugin serves this repository's host: its own refusal is `no_host_plugin`.
    let gamma = fx
        .repo_with_origin("gamma", Some("https://git.example.org/team/gamma.git"))
        .await;
    let base = fx.agent_of(&gamma, Some("agent/c"), None).await;
    let container = Agent {
        id: AgentId::new(),
        isolation: Isolation::Container,
        ..base
    };
    fx.store
        .insert_agent(&container)
        .await
        .unwrap_or_else(|e| panic!("the agent was not stored: {e:?}"));
    let (status, code, message) = fx.draft_refusal(container.id).await;
    assert_eq!((status, code.as_str()), (409, "not_delivered"));
    assert_eq!(
        message,
        "Deliver this agent's work first: a pull request is opened from a branch on the host."
    );
    // Delivered, it is asked of its host like any agent.
    let delivered = Agent {
        id: AgentId::new(),
        delivery: Some(Delivery {
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            branch: "agent/c".into(),
            remote: "https://git.example.org/team/gamma.git".into(),
            at: Utc::now(),
        }),
        ..container
    };
    fx.store
        .insert_agent(&delivered)
        .await
        .unwrap_or_else(|e| panic!("the agent was not stored: {e:?}"));
    assert_eq!(fx.draft_refusal(delivered.id).await.1, "no_host_plugin");
}

#[tokio::test]
async fn a_delivered_container_agent_s_draft_is_its_intent_s_on_its_delivered_branch() {
    let fx = ready().await;
    let intent = fx
        .intent(
            "Parser reads an empty file",
            vec![criterion(
                "An empty file reads as no records.",
                ItemStatus::Accepted,
            )],
            None,
            None,
        )
        .await;
    let base = fx
        .agent(Some("agent/mercury-1a2b3c4d"), Some(intent.id))
        .await;
    let delivered = Agent {
        id: AgentId::new(),
        isolation: Isolation::Container,
        delivery: Some(Delivery {
            commit: "0123456789abcdef0123456789abcdef01234567".into(),
            branch: "agent/mercury-1a2b3c4d".into(),
            remote: ORIGIN.into(),
            at: Utc::now(),
        }),
        ..base
    };
    fx.store
        .insert_agent(&delivered)
        .await
        .unwrap_or_else(|e| panic!("the agent was not stored: {e:?}"));
    let draft = check(&fx, delivered.id)
        .await
        .unwrap_or_else(|e| panic!("refused: {e}"))
        .draft;
    assert_eq!(
        (
            draft.head.as_str(),
            draft.title.as_str(),
            draft.body.as_str()
        ),
        (
            "agent/mercury-1a2b3c4d",
            "Parser reads an empty file",
            "## Acceptance criteria\n\n- An empty file reads as no records.\n",
        )
    );
    let text = serde_json::to_string(&draft).unwrap_or_else(|e| panic!("the draft: {e}"));
    assert!(
        !text.contains("0123456"),
        "the draft names no commit: the host's branch holds what was delivered"
    );
}

#[tokio::test]
async fn a_sandboxed_worktree_agent_is_not_asked_to_deliver() {
    let fx = ready().await;
    let gamma = fx
        .repo_with_origin("gamma", Some("https://git.example.org/team/gamma.git"))
        .await;
    let base = fx.agent_of(&gamma, Some("agent/s"), None).await;
    let sandboxed = Agent {
        id: AgentId::new(),
        isolation: Isolation::Worktree,
        delivery: None,
        sandbox: Some(AgentSandbox {
            provider: SandboxKind::DockerSandboxes,
            policy: None,
        }),
        ..base
    };
    fx.store
        .insert_agent(&sandboxed)
        .await
        .unwrap_or_else(|e| panic!("the agent was not stored: {e:?}"));
    // It goes on to its host's refusal.
    assert_eq!(fx.draft_refusal(sandboxed.id).await.1, "no_host_plugin");
}

#[tokio::test]
async fn an_agent_without_an_intent_drafts_changes_from_its_branch() {
    let fx = ready().await;
    let agent = fx.agent(Some("agent/mercury-1a2b3c4d"), None).await;
    let draft = check(&fx, agent.id)
        .await
        .unwrap_or_else(|e| panic!("refused: {e}"))
        .draft;
    assert_eq!(
        (
            draft.title.as_str(),
            draft.body.as_str(),
            draft.base.as_str(),
            draft.closes
        ),
        ("Changes from agent/mercury-1a2b3c4d", "", "main", None)
    );
}

#[tokio::test]
async fn closes_is_given_only_for_a_ticket_of_the_holder_on_this_repository() {
    let fx = ready().await;
    fx.plugin.set_records(
        "issues",
        vec![
            issue(
                "git.example.com/octo/alpha#7",
                "#7",
                "Parser crashes on an empty file",
                ALPHA,
            ),
            issue(
                "git.example.com/octo/beta#8",
                "#8",
                "Elsewhere",
                "git.example.com/octo/beta",
            ),
            issue(
                "git.example.com/octo/alpha#10",
                "#10",
                "Mixed case",
                "Git.Example.com/Octo/Alpha",
            ),
        ],
    );
    fx.synced(PLUG, "issues").await;
    let other = RecordRef {
        plugin_id: "other".into(),
        resource: "issues".into(),
        id: "git.example.com/octo/alpha#7".into(),
    };
    for (origin, closes) in [
        // Another repository.
        (
            Some(fx.record("issues", "git.example.com/octo/beta#8")),
            false,
        ),
        // Not stored.
        (
            Some(fx.record("issues", "git.example.com/octo/alpha#9")),
            false,
        ),
        // Another plugin's record.
        (Some(other), false),
        (None, false),
        (
            Some(fx.record("issues", "git.example.com/octo/alpha#7")),
            true,
        ),
        // Its value in mixed case.
        (
            Some(fx.record("issues", "git.example.com/octo/alpha#10")),
            true,
        ),
    ] {
        let intent = fx.intent("Title", vec![], None, origin.clone()).await;
        let agent = fx.agent(Some("agent/b"), Some(intent.id)).await;
        let draft = check(&fx, agent.id)
            .await
            .unwrap_or_else(|e| panic!("refused: {e}"))
            .draft;
        assert_eq!(draft.closes.is_some(), closes, "{origin:?}");
    }
}

#[tokio::test]
async fn each_refusal_answers_in_its_order_with_its_sentence() {
    // Each case fails only its own check, through the router: (status, error, message).
    // `remote_unreadable` is `refusal_of`'s unit test: a read that never answers waits 5 s.
    let fx = ready().await;
    let folder = fx.agent(None, None).await;
    assert_eq!(
        fx.draft_refusal(folder.id).await,
        (
            409,
            "no_branch".into(),
            "This agent works in its folder, with no branch, so there is nothing to open a pull request from.".into()
        )
    );
    let idea = fx.intent_with_idea().await;
    let agent = fx.agent(Some("agent/idea"), Some(idea.id)).await;
    assert_eq!(
        fx.draft_refusal(agent.id).await,
        (
            409,
            "idea_pull_request".into(),
            "This agent prepared an idea. Open its pull request from its intent, with Open pull request, which pushes the idea's branch.".into()
        )
    );
    // `no_branch` comes first: an idea agent with no branch is refused no_branch.
    let both = fx.agent(None, Some(idea.id)).await;
    assert_eq!(fx.draft_refusal(both.id).await.1, "no_branch");
    let gamma = fx
        .repo_with_origin("gamma", Some("https://git.example.org/team/gamma.git"))
        .await;
    let elsewhere = fx.agent_in(&gamma, Some("agent/c")).await;
    assert_eq!(
        fx.draft_refusal(elsewhere.id).await,
        (
            409,
            "no_host_plugin".into(),
            "No plugin serves git.example.org.".into()
        )
    );
    let delta = fx.repo_with_origin("delta", None).await;
    let local = fx.agent_in(&delta, Some("agent/d")).await;
    assert_eq!(
        fx.draft_refusal(local.id).await,
        (
            409,
            "no_remote".into(),
            "This repository has no remote named origin on a host.".into()
        )
    );
    let beta = fx
        .repo_with_origin("beta", Some("https://git.example.com/octo/beta.git"))
        .await;
    let unlisted = fx.agent_in(&beta, Some("agent/e")).await;
    assert_eq!(
        fx.draft_refusal(unlisted.id).await,
        (
            409,
            "repository_not_listed".into(),
            "git.example.com/octo/beta is not among the repositories Host Plug lists on this runtime. Check Host Plug's settings, then try again.".into()
        )
    );
    let (status, body) = fx
        .api
        .get(&format!("/v1/agents/{}/pull-request", AgentId::new()))
        .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (404, Some("agent_not_found"))
    );
    let (status, body) = fx.api.get("/v1/agents/not-an-id/pull-request").await;
    assert_eq!(
        (status, body["message"].as_str()),
        (400, Some("invalid agent id"))
    );
}

#[tokio::test]
async fn a_turned_off_or_unavailable_holder_is_refused_with_its_sentence() {
    let fx = ready().await;
    let agent = fx.agent(Some("agent/a"), None).await;
    fx.manager
        .set_enabled(PLUG, false)
        .await
        .unwrap_or_else(|e| panic!("not turned off: {e:?}"));
    assert_eq!(
        fx.draft_refusal(agent.id).await,
        (
            409,
            "host_plugin_off".into(),
            "Host Plug serves git.example.com and is turned off. Turn on Host Plug to open pull requests and clone with its sign-in.".into()
        )
    );
    fx.manager
        .set_enabled(PLUG, true)
        .await
        .unwrap_or_else(|e| panic!("not turned on: {e:?}"));
    fx.plugin.refuse_syncs();
    fx.synced(PLUG, "repos").await;
    let PluginState::NeedsAuth { message, .. } = fx.status(PLUG).await.state else {
        panic!("not held")
    };
    assert_eq!(
        fx.draft_refusal(agent.id).await,
        (
            409,
            "host_unavailable".into(),
            format!("Host Plug cannot run now: {message}")
        )
    );
}

#[tokio::test]
async fn a_holder_that_binds_no_pull_request_is_refused() {
    let fx = Fx::ready_with_role(NO_PULL_REQUESTS).await;
    let agent = fx.agent(Some("agent/a"), None).await;
    assert_eq!(
        fx.draft_refusal(agent.id).await,
        (
            409,
            "host_opens_no_pull_requests".into(),
            "Host Plug serves git.example.com but opens no pull requests.".into()
        )
    );
}

/// The refusal of `agent`'s pull request with the sign-in rows `rows`; `None` when drafted.
async fn with_rows(fx: &Fx, agent: AgentId, rows: Vec<SignIn>) -> Option<(&'static str, String)> {
    match check_pull_request(&fx.store, &fx.manager, &rows, agent).await {
        Err(ServiceError::Host(r)) => {
            // Every refusal the check makes once the holder is known names it.
            if matches!(
                r.code.code(),
                "host_plugin_off"
                    | "host_unavailable"
                    | "host_opens_no_pull_requests"
                    | "host_signed_out"
                    | "repository_not_listed"
            ) {
                assert_eq!(r.plugin_id.as_deref(), Some(PLUG), "{}", r.code.code());
            }
            Some((r.code.code(), r.sentence))
        }
        Err(e) => panic!("{e}"),
        Ok(_) => None,
    }
}

/// The holder a refusal of `agent`'s pull request names, with its code.
async fn named_holder(fx: &Fx, agent: AgentId) -> (&'static str, Option<String>) {
    match check(fx, agent).await {
        Err(ServiceError::Host(r)) => (r.code.code(), r.plugin_id),
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("drafted"),
    }
}

#[tokio::test]
async fn an_unavailable_holder_and_an_unlisted_repository_name_the_holder() {
    let fx = ready().await;
    let agent = fx.agent(Some("agent/a"), None).await;
    fx.plugin.refuse_syncs();
    fx.synced(PLUG, "repos").await;
    assert_eq!(
        named_holder(&fx, agent.id).await,
        ("host_unavailable", Some(PLUG.to_owned()))
    );
    // A holder that is ready but does not list the repository.
    let unlisted = ready().await;
    let beta = unlisted
        .repo_with_origin("beta", Some("https://git.example.com/octo/beta.git"))
        .await;
    let agent = unlisted.agent_in(&beta, Some("agent/e")).await;
    assert_eq!(
        named_holder(&unlisted, agent.id).await,
        ("repository_not_listed", Some(PLUG.to_owned()))
    );
}

#[tokio::test]
async fn a_signed_out_row_refuses_and_no_row_or_a_signed_in_one_goes_on() {
    let fx = ready().await;
    let agent = fx.agent(Some("agent/a"), None).await;
    let refusal = |rows: Vec<SignIn>| with_rows(&fx, agent.id, rows);
    assert_eq!(
        refusal(vec![plugin_row(
            PLUG,
            SignInState::SignedOut,
            Some("No token is set.")
        )])
        .await,
        Some((
            "host_signed_out",
            "Host Plug is not signed in on this runtime: No token is set.".to_owned()
        ))
    );
    assert_eq!(
        refusal(vec![plugin_row(PLUG, SignInState::Refused, None)]).await,
        Some((
            "host_signed_out",
            "Host Plug is not signed in on this runtime: refused".to_owned()
        ))
    );
    assert_eq!(
        refusal(vec![plugin_row(PLUG, SignInState::SignedOut, None)]).await,
        Some((
            "host_signed_out",
            "Host Plug is not signed in on this runtime: signed out".to_owned()
        ))
    );
    assert_eq!(refusal(vec![]).await, None);
    assert_eq!(
        refusal(vec![plugin_row(PLUG, SignInState::SignedIn, None)]).await,
        None
    );
    assert_eq!(
        refusal(vec![plugin_row("other", SignInState::SignedOut, None)]).await,
        None
    );
}

#[tokio::test]
async fn a_record_whose_id_is_not_lower_case_is_refused_as_not_listed() {
    let fx = ready().await;
    fx.plugin.set_records(
        "repos",
        vec![repository("git.example.com/Octo/Alpha", ALPHA)],
    );
    fx.synced(PLUG, "repos").await;
    let agent = fx.agent(Some("agent/a"), None).await;
    assert_eq!(fx.draft_refusal(agent.id).await.1, "repository_not_listed");
}

/// The role of a holder that serves the host and opens no pull requests.
const NO_PULL_REQUESTS: &str = "[provides.host]\nhosts = [\"git.example.com\"]\n";

#[tokio::test]
async fn an_idea_agent_is_refused_as_an_idea_before_its_host_is_looked_at() {
    let fx = ready().await;
    let idea = fx.intent_with_idea().await;
    let gamma = fx
        .repo_with_origin("gamma", Some("https://git.example.org/team/gamma.git"))
        .await;
    // Both apply: no plugin serves the repository's host, and the agent prepared an idea.
    let agent = fx.agent_of(&gamma, Some("agent/idea"), Some(idea.id)).await;
    assert_eq!(fx.draft_refusal(agent.id).await.1, "idea_pull_request");
}

#[tokio::test]
async fn a_host_state_is_refused_before_a_holder_that_opens_no_pull_requests() {
    let fx = Fx::ready_with_role(NO_PULL_REQUESTS).await;
    fx.manager
        .set_enabled(PLUG, false)
        .await
        .unwrap_or_else(|e| panic!("not turned off: {e:?}"));
    // Both apply: the holder is turned off, and it binds no pull request.
    let agent = fx.agent(Some("agent/a"), None).await;
    assert_eq!(fx.draft_refusal(agent.id).await.1, "host_plugin_off");
}

#[tokio::test]
async fn a_holder_that_opens_no_pull_requests_is_refused_before_its_sign_in() {
    let fx = Fx::ready_with_role(NO_PULL_REQUESTS).await;
    let agent = fx.agent(Some("agent/a"), None).await;
    let rows = vec![plugin_row(PLUG, SignInState::SignedOut, None)];
    let refusal = with_rows(&fx, agent.id, rows).await;
    assert_eq!(refusal.map(|r| r.0), Some("host_opens_no_pull_requests"));
}

#[tokio::test]
async fn a_signed_out_row_is_refused_before_a_repository_that_is_not_listed() {
    let fx = ready().await;
    let beta = fx
        .repo_with_origin("beta", Some("https://git.example.com/octo/beta.git"))
        .await;
    let agent = fx.agent_in(&beta, Some("agent/e")).await;
    // Both apply: the repository is not listed, and the holder's row reads signed out.
    let rows = vec![plugin_row(PLUG, SignInState::SignedOut, None)];
    let refusal = with_rows(&fx, agent.id, rows).await;
    assert_eq!(refusal.map(|r| r.0), Some("host_signed_out"));
    assert_eq!(fx.draft_refusal(agent.id).await.1, "repository_not_listed");
}

#[tokio::test]
async fn the_closes_title_is_cut_to_its_bound() {
    let fx = ready().await;
    let long = "t".repeat(300);
    fx.plugin.set_records(
        "issues",
        vec![issue("git.example.com/octo/alpha#7", "#7", &long, ALPHA)],
    );
    fx.synced(PLUG, "issues").await;
    let record = fx.record("issues", "git.example.com/octo/alpha#7");
    let intent = fx.intent("Title", vec![], None, Some(record)).await;
    let agent = fx.agent(Some("agent/b"), Some(intent.id)).await;
    let closes = check(&fx, agent.id)
        .await
        .unwrap_or_else(|e| panic!("refused: {e}"))
        .draft
        .closes
        .unwrap_or_else(|| panic!("no closes"));
    assert_eq!(closes.title.chars().count(), 200);
    assert!(closes.title.ends_with('\u{2026}'), "{}", closes.title);
}

#[tokio::test]
async fn a_record_of_the_holder_in_another_resource_closes_nothing() {
    let fx = ready().await;
    // A record of the holder's `repos` under the id of a stored issue of this repository: only
    // the resource differs from what `closes` takes.
    let record = fx.record("repos", "git.example.com/octo/alpha#7");
    let intent = fx.intent("Title", vec![], None, Some(record)).await;
    let agent = fx.agent(Some("agent/b"), Some(intent.id)).await;
    let draft = check(&fx, agent.id)
        .await
        .unwrap_or_else(|e| panic!("refused: {e}"))
        .draft;
    assert_eq!(draft.closes, None);
}

const OPEN: &str = r###"{"title": "Parser reads an empty file", "body": "## Acceptance criteria\n\n- One.\n", "base": "main", "draft": true, "closes": true}"###;

/// The `POST`'s path for `agent`.
fn pull_request_path(agent: AgentId) -> String {
    format!("/v1/agents/{agent}/pull-request")
}

#[tokio::test]
async fn the_start_asks_the_holder_s_action_for_the_listed_record_with_what_was_left() {
    let fx = ready().await;
    let intent = fx
        .intent(
            "Title",
            vec![],
            None,
            Some(fx.record("issues", "git.example.com/octo/alpha#7")),
        )
        .await;
    let agent = fx
        .agent(Some("agent/mercury-1a2b3c4d"), Some(intent.id))
        .await;
    let (status, body) = fx.api.post(&pull_request_path(agent.id), OPEN).await;
    assert_eq!(status, 200, "{body}");
    let run = &body["runs"][0];
    assert_eq!(
        (run["state"].as_str(), run["awaits_decision"].as_bool()),
        (Some("proposed"), Some(true))
    );
    let asked = fx.plugin.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(
        (asked[0].action.as_str(), asked[0].resource.as_deref()),
        ("open", Some("repos"))
    );
    assert_eq!(asked[0].target.as_ref().map(|t| t.id.as_str()), Some(ALPHA));
    assert_eq!(
        asked[0].inputs,
        json!({
            "head": "agent/mercury-1a2b3c4d", "base": "main", "title": "Parser reads an empty file",
            "body": "## Acceptance criteria\n\n- One.\n", "draft": true,
            "closes": "git.example.com/octo/alpha#7",
        })
    );
}

#[tokio::test]
async fn draft_is_dropped_and_closes_left_out_for_an_action_that_does_not_declare_them() {
    let fx = Fx::ready_with_lean_action().await;
    let agent = fx.agent(Some("agent/a"), None).await;
    let open = r#"{"title": "T", "base": "main", "draft": true}"#;
    let (status, body) = fx.api.post(&pull_request_path(agent.id), open).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        fx.plugin.asked()[0].inputs,
        json!({"head": "agent/a", "base": "main", "title": "T", "body": ""})
    );
}

#[tokio::test]
async fn closes_asked_of_an_action_that_declares_no_closes_is_refused() {
    let fx = Fx::ready_with_lean_action().await;
    let agent = fx.agent(Some("agent/a"), None).await;
    let open = r#"{"title": "T", "base": "main", "closes": true}"#;
    assert_eq!(
        fx.open_refusal(agent.id, open).await,
        (
            400,
            "invalid_pull_request".into(),
            INVALID_PULL_REQUEST.into()
        )
    );
    assert!(fx.plugin.asked().is_empty());
}

#[tokio::test]
async fn a_body_that_is_not_one_is_refused_with_the_first_sentence() {
    let fx = ready().await;
    let agent = fx.agent(Some("agent/a"), None).await;
    let long_title = "t".repeat(257);
    let long_body = "b".repeat(65_537);
    let long_base = "b".repeat(1_025);
    for body in [
        "not json".to_owned(),
        r#"{"title": "T", "base": "main", "labels": []}"#.into(),
        r#"{"title": 7, "base": "main"}"#.into(),
        r#"{"base": "main"}"#.into(),
        r#"{"title": "T"}"#.into(),
        r#"{"title": "", "base": "main"}"#.into(),
        r#"{"title": "   ", "base": "main"}"#.into(),
        "{\"title\": \"Two\u{85}lines\", \"base\": \"main\"}".into(),
        format!(r#"{{"title": "{long_title}", "base": "main"}}"#),
        r#"{"title": "Two\nlines", "base": "main"}"#.into(),
        r#"{"title": "Two\rlines", "base": "main"}"#.into(),
        "{\"title\": \"Two\u{2028}lines\", \"base\": \"main\"}".into(),
        format!(r#"{{"title": "T", "body": "{long_body}", "base": "main"}}"#),
        r#"{"title": "T", "base": ""}"#.into(),
        r#"{"title": "T", "base": "-main"}"#.into(),
        format!(r#"{{"title": "T", "base": "{long_base}"}}"#),
        // Git takes no such name.
        r#"{"title": "T", "base": "two..dots"}"#.into(),
        // The draft closes nothing.
        r#"{"title": "T", "base": "main", "closes": true}"#.into(),
    ] {
        assert_eq!(
            fx.open_refusal(agent.id, &body).await,
            (
                400,
                "invalid_pull_request".into(),
                INVALID_PULL_REQUEST.into()
            ),
            "{body}"
        );
    }
    assert!(fx.plugin.asked().is_empty());
    // 256 characters and 65,536 bytes are taken.
    let at_most = format!(
        r#"{{"title": "{}", "body": "{}", "base": "main"}}"#,
        "t".repeat(256),
        "b".repeat(65_536)
    );
    assert_eq!(
        fx.api.post(&pull_request_path(agent.id), &at_most).await.0,
        200
    );
    // A base of exactly 1,024 bytes is taken when git takes the name (the first start above
    // still waits on this repository, so this one is asked of a world of its own).
    let fresh = ready().await;
    let agent = fresh.agent(Some("agent/a"), None).await;
    let longest = format!(
        r#"{{"title": "T", "base": "{}"}}"#,
        "b".repeat(MAX_BRANCH_BYTES)
    );
    let (status, answer) = fresh.api.post(&pull_request_path(agent.id), &longest).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(
        fresh.plugin.asked()[0].inputs["base"]
            .as_str()
            .map(str::len),
        Some(MAX_BRANCH_BYTES)
    );
}

#[tokio::test]
async fn a_hidden_character_is_refused_and_nothing_starts() {
    let fx = ready().await;
    let agent = fx.agent(Some("agent/a"), None).await;
    for body in [
        "{\"title\": \"Fix \u{2764}\u{fe0f}\", \"base\": \"main\"}",
        "{\"title\": \"T\", \"body\": \"a\u{200d}b\", \"base\": \"main\"}",
        "{\"title\": \"T\", \"body\": \"a\\tb\", \"base\": \"main\"}",
        "{\"title\": \"T\", \"body\": \"a\\rb\", \"base\": \"main\"}",
        "{\"title\": \"T\", \"body\": \"a\u{2029}b\", \"base\": \"main\"}",
        "{\"title\": \"T\", \"base\": \"ma\u{200b}in\"}",
    ] {
        assert_eq!(
            fx.open_refusal(agent.id, body).await,
            (
                400,
                "invalid_pull_request".into(),
                HIDDEN_IN_PULL_REQUEST.into()
            ),
            "{body}"
        );
    }
    assert!(fx.plugin.asked().is_empty());
    // Line breaks in the body are kept as they are.
    let body = r#"{"title": "T", "body": "one\ntwo\r\nthree", "base": "main"}"#;
    assert_eq!(fx.api.post(&pull_request_path(agent.id), body).await.0, 200);
    assert_eq!(fx.plugin.asked()[0].inputs["body"], "one\ntwo\r\nthree");
}

#[tokio::test]
async fn the_body_is_read_before_the_agent_and_the_agent_s_form_before_the_body() {
    let fx = ready().await;
    let (status, body) = fx
        .api
        .post("/v1/agents/not-an-id/pull-request", "not json")
        .await;
    assert_eq!(
        (status, body["message"].as_str()),
        (400, Some("invalid agent id"))
    );
    assert_eq!(
        fx.open_refusal(AgentId::new(), "not json").await.1,
        "invalid_pull_request"
    );
    assert_eq!(
        fx.open_refusal(AgentId::new(), OPEN).await.1,
        "agent_not_found"
    );
    // The draft's checks come before the base is read by git.
    let folder = fx.agent(None, None).await;
    assert_eq!(
        fx.open_refusal(folder.id, r#"{"title": "T", "base": "two..dots"}"#)
            .await
            .1,
        "no_branch"
    );
}

#[tokio::test]
async fn the_checks_run_again_at_the_start() {
    let fx = ready().await;
    let agent = fx.agent(Some("agent/a"), None).await;
    assert!(check(&fx, agent.id).await.is_ok());
    fx.manager.set_enabled(PLUG, false).await.unwrap();
    assert_eq!(fx.open_refusal(agent.id, OPEN).await.1, "host_plugin_off");
    assert!(fx.plugin.asked().is_empty());
}

#[tokio::test]
async fn a_second_start_while_one_waits_is_pull_request_waiting() {
    let fx = ready().await;
    let agent = fx.agent(Some("agent/a"), None).await;
    let open = r#"{"title": "T", "base": "main"}"#;
    assert_eq!(fx.api.post(&pull_request_path(agent.id), open).await.0, 200);
    // The same repository: the same record.
    let other = fx.agent(Some("agent/b"), None).await;
    assert_eq!(
        fx.open_refusal(other.id, open).await,
        (
            409,
            "pull_request_waiting".into(),
            "A pull request for git.example.com/octo/alpha is waiting for a decision or being sent in Changes. Approve or cancel it, or wait for it, then try again.".into()
        )
    );
    assert_eq!(fx.plugin.asked().len(), 1);
}

#[tokio::test]
async fn the_pull_request_route_logs_ids_and_codes_only() {
    let logs = common::logs::logs();
    let fx = ready().await;
    let agent = fx.agent(Some("agent/secret-branch"), None).await;
    let open = r#"{"title": "A title nobody logs", "body": "A body nobody logs", "base": "release-never-logged"}"#;
    let (_, body) = fx.api.post(&pull_request_path(agent.id), open).await;
    let run = body["runs"][0]["id"].as_str().unwrap().to_owned();
    let other = fx.agent(Some("agent/b"), None).await;
    fx.open_refusal(other.id, open).await;
    let agent_id = agent.id.to_string();
    let other_id = other.id.to_string();
    // Both lines write the plugin's id the same way, quoted.
    assert_eq!(
        logs.lines_with(&[
            agent_id.as_str(),
            "plugin=\"hostplug\"",
            run.as_str(),
            "was asked for"
        ])
        .len(),
        1
    );
    assert_eq!(
        logs.lines_with(&[
            other_id.as_str(),
            "plugin=\"hostplug\"",
            "pull_request_waiting",
            "was refused"
        ])
        .len(),
        1
    );
    // A refusal of the checks, before the start, names the holder it found.
    fx.manager.set_enabled(PLUG, false).await.unwrap();
    let off = fx.agent(Some("agent/c"), None).await;
    assert_eq!(fx.open_refusal(off.id, open).await.1, "host_plugin_off");
    let off_id = off.id.to_string();
    assert_eq!(
        logs.lines_with(&[
            off_id.as_str(),
            "plugin=\"hostplug\"",
            "host_plugin_off",
            "was refused"
        ])
        .len(),
        1
    );
    // A refusal before the checks know the plugin names none, and holds nothing more.
    let folder = fx.agent(None, None).await;
    assert_eq!(fx.open_refusal(folder.id, open).await.1, "no_branch");
    let folder_id = folder.id.to_string();
    let lines = logs.lines_with(&[folder_id.as_str(), "was refused"]);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].ends_with(&format!(
            "agent={folder_id} plugin=\"-\" code=\"no_branch\""
        )),
        "{}",
        lines[0]
    );
    let text = logs.text();
    for never in [
        "A title nobody logs",
        "A body nobody logs",
        "agent/secret-branch",
        "release-never-logged",
        "test-token",
        "git.example.com/octo/alpha",
        fx.root().to_str().unwrap(),
    ] {
        assert!(!text.contains(never), "the log holds {never}");
    }
}

#[tokio::test]
async fn a_pull_request_is_drafted_started_approved_and_sent_once() {
    let service = Service::start().await;
    let fx = ready().await;
    fx.plugin.set_service(&service.url(""));
    let agent = fx.agent(Some("agent/mercury-1a2b3c4d"), None).await;
    let draft = check(&fx, agent.id).await.unwrap().draft;
    let open = OpenPullRequest {
        title: draft.title.clone(),
        body: draft.body.clone(),
        base: draft.base.clone(),
        draft: false,
        closes: false,
    };
    let open = serde_json::to_string(&open).unwrap();
    let (status, batch) = fx.api.post(&pull_request_path(agent.id), &open).await;
    assert_eq!(status, 200, "{batch}");
    let run: ActionRunId = serde_json::from_value(batch["runs"][0]["id"].clone()).unwrap();
    let proposed = fx.manager.action_run(run).await.unwrap();
    assert_eq!(
        (proposed.state, service.posts().len()),
        (RunState::Proposed, 0),
        "nothing is sent before Approve"
    );
    fx.manager
        .approve_run(run, proposed.plan_digest.as_deref())
        .await
        .unwrap();
    fx.manager.settle_runs().await;
    let done = fx.manager.action_run(run).await.unwrap();
    assert_eq!(done.state, RunState::Done, "{:?}", done.error);
    assert_eq!(
        done.outcome.and_then(|o| o.message).as_deref(),
        Some("Opened pull request 12")
    );
    let posts = service.posts();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].0, "/pulls");
    let sent: serde_json::Value = serde_json::from_slice(&posts[0].1).unwrap();
    assert_eq!(
        (sent["head"].as_str(), sent["title"].as_str()),
        (
            Some("agent/mercury-1a2b3c4d"),
            Some("Changes from agent/mercury-1a2b3c4d")
        )
    );
    // A second start once it ended is taken: nothing waits.
    assert_eq!(
        fx.api.post(&pull_request_path(agent.id), &open).await.0,
        200
    );
}

#[tokio::test]
async fn a_changed_source_version_is_a_conflict_and_nothing_is_sent() {
    let service = Service::start().await;
    let fx = ready().await;
    fx.plugin.set_service(&service.url(""));
    let agent = fx.agent(Some("agent/a"), None).await;
    let open = r#"{"title": "T", "base": "main"}"#;
    let (_, batch) = fx.api.post(&pull_request_path(agent.id), open).await;
    let run: ActionRunId = serde_json::from_value(batch["runs"][0]["id"].clone()).unwrap();
    let proposed = fx.manager.action_run(run).await.unwrap();
    // The repository changed on the host since the plan was made.
    fx.plugin.set_version("2");
    fx.manager
        .approve_run(run, proposed.plan_digest.as_deref())
        .await
        .unwrap();
    fx.manager.settle_runs().await;
    let conflict = fx.manager.action_run(run).await.unwrap();
    assert_eq!(
        (conflict.state, conflict.requests_sent),
        (RunState::Conflict, 0)
    );
    assert!(service.posts().is_empty());
}
