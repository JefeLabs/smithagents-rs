//! An agent's pull request: drafted from its intent and refused in the design's order, over
//! a plugin of the test's own for `git.example.com` and repositories the test makes.
mod common;

use std::cell::Cell;
use std::sync::Arc;

use chrono::Utc;
use common::hosts::{
    add_repo, agent_on, api, criterion, host_manifest, intent_on, issue, loaded, manager,
    plugin_row, repository, role, synced, Api, HostPlugin, HOST,
};
use serde_json::json;
use smithagents_core::agent::{Agent, Repo};
use smithagents_core::feedback::{FeedbackOrigin, IdeaPackage};
use smithagents_core::ids::{AgentId, IntentId};
use smithagents_core::intent::{Intent, IntentOrigin, Item, ItemStatus};
use smithagents_core::plugin::{PluginState, PluginStatus, RecordRef};
use smithagents_core::sign_ins::{SignIn, SignInState};
use smithagents_server::events::EventBus;
use smithagents_server::hosts::{check_pull_request, PullRequestChecked};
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
        let plugin = Arc::new(HostPlugin::default());
        let plugins = vec![loaded(
            &host_manifest(PLUG, "Host Plug", role),
            Origin::Builtin,
            &plugin,
        )];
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
}

/// `check_pull_request` of `agent` with no sign-in row.
async fn check(fx: &Fx, agent: AgentId) -> Result<PullRequestChecked, ServiceError> {
    check_pull_request(&fx.store, &fx.manager, &[], agent).await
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
            "draft": false,
            "closes": { "id": "git.example.com/octo/alpha#7", "reference": "#7", "title": "Parser crashes on an empty file" },
        })
    );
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
        Err(ServiceError::Host(r)) => Some((r.code.code(), r.sentence)),
        Err(e) => panic!("{e}"),
        Ok(_) => None,
    }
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
