//! What the pull request's form is made of, as the app decides it without a window: who is
//! offered one, the form's fields and first line, and the request its button sends.

mod common;

use chrono::Utc;
use common::hosts::{pull_request_draft, ready_host};
use common::intents::intent;
use common::ui::agent;
use serde_json::json;
use smithagents_app::pull_request_vm::{
    delivered_note, first_line_for, form_fields, form_first_line, open_request,
    pull_request_offered,
};
use smithagents_core::agent::{Agent, Delivery, Isolation};
use smithagents_core::feedback::{FeedbackOrigin, IdeaPackage};
use smithagents_core::hosts::{
    ClosesIssue, OpenPullRequest, PullRequestDraft, RepoHost, RepoHostState,
};
use smithagents_core::ids::{AgentId, IntentId, RepoId};
use smithagents_core::intent::{Intent, IntentState, Phase};

/// Intent `id`, made from a Feedback idea.
fn idea_intent(id: IntentId) -> Intent {
    let mut idea = intent("fix-zoom", IntentState::Sent, Phase::Review);
    idea.id = id;
    idea.origin = Some(
        FeedbackOrigin {
            folder: "idea-folder".to_owned(),
            branch: "idea/fix-zoom".to_owned(),
            commit: "c".repeat(40),
            idea: Some(IdeaPackage {
                explainer: true,
                diagrams: false,
                demo_video: false,
                pr_url: None,
                not_done: None,
                implementation_intent_id: None,
                pr_commit: None,
                pr_pushed: false,
            }),
        }
        .into(),
    );
    idea
}

#[test]
fn pull_request_offered_follows_the_design_s_rule() {
    let repo = RepoId::new();
    let ready = ready_host(repo, "git.example.com/octo/alpha");
    let worktree = Agent {
        repo_id: repo,
        branch: Some("agent/mercury-1a2b3c4d".into()),
        ..agent("Mercury")
    };
    assert!(pull_request_offered(&worktree, Some(&ready), None, true));
    assert!(
        pull_request_offered(&worktree, Some(&ready), None, false),
        "an agent with no intent waits for no intents"
    );
    assert!(!pull_request_offered(
        &Agent {
            branch: None,
            ..worktree.clone()
        },
        Some(&ready),
        None,
        true
    ));
    assert!(
        !pull_request_offered(&worktree, None, None, true),
        "hosts not known"
    );
    for host in [
        RepoHost {
            listed: false,
            ..ready.clone()
        },
        RepoHost {
            pull_requests: false,
            ..ready.clone()
        },
        RepoHost {
            state: RepoHostState::PluginOff,
            ..ready.clone()
        },
    ] {
        assert!(
            !pull_request_offered(&worktree, Some(&host), None, true),
            "{host:?}"
        );
    }
    let container = Agent {
        isolation: Isolation::Container,
        ..worktree.clone()
    };
    assert!(
        !pull_request_offered(&container, Some(&ready), None, true),
        "not delivered"
    );
    let delivered = Agent {
        delivery: Some(Delivery {
            commit: "1a2b3c4d".repeat(5),
            branch: "agent/mercury-1a2b3c4d".into(),
            remote: "https://git.example.com/octo/alpha".into(),
            at: Utc::now(),
        }),
        ..container
    };
    assert!(pull_request_offered(&delivered, Some(&ready), None, true));
    let intent = IntentId::new();
    let of_idea = Agent {
        intent_id: Some(intent),
        ..worktree.clone()
    };
    assert!(
        !pull_request_offered(&of_idea, Some(&ready), Some(&idea_intent(intent)), true),
        "an idea's agent"
    );
    assert!(
        !pull_request_offered(&of_idea, Some(&ready), None, false),
        "its intent is not loaded yet"
    );
    assert!(
        pull_request_offered(&of_idea, Some(&ready), None, true),
        "an intent the store no longer has is none"
    );
    assert!(!pull_request_offered(
        &Agent {
            closed_at: Some(Utc::now()),
            ..worktree
        },
        Some(&ready),
        None,
        true
    ));
}

#[test]
fn the_form_offers_a_draft_only_when_the_action_does() {
    let id = AgentId::new();
    let keys = |d: &PullRequestDraft| {
        form_fields(d)
            .into_iter()
            .map(|f| f.key)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        keys(&pull_request_draft(id, false, None)),
        ["title", "body", "base"]
    );
    assert_eq!(
        keys(&pull_request_draft(id, true, None)),
        ["title", "body", "base", "draft"]
    );
    let closes = ClosesIssue {
        id: "git.example.com/octo/alpha#7".into(),
        reference: "#7".into(),
        title: "Parser crashes".into(),
    };
    let fields = form_fields(&pull_request_draft(id, true, Some(closes)));
    assert_eq!(
        fields.last().map(|f| f.label.as_str()),
        Some("Close #7 when it merges: Parser crashes")
    );
    assert_eq!(
        form_first_line(&pull_request_draft(id, true, None)),
        "From agent/mercury-1a2b3c4d into main on git.example.com/octo/alpha. Nothing is sent until you approve the request Host Plug plans."
    );
    assert_eq!(
        open_request(
            &json!({"title": "T", "body": "B", "base": "main", "draft": true, "closes": true})
        ),
        OpenPullRequest {
            title: "T".into(),
            body: "B".into(),
            base: "main".into(),
            draft: true,
            closes: true
        }
    );
    assert_eq!(
        open_request(&json!({"title": "T", "base": "main"})),
        OpenPullRequest {
            title: "T".into(),
            body: String::new(),
            base: "main".into(),
            draft: false,
            closes: false
        }
    );
}

#[test]
fn a_delivered_agent_s_first_line_says_it_opens_from_what_was_last_delivered() {
    let draft = pull_request_draft(AgentId::new(), true, None);
    assert_eq!(first_line_for(&draft, None), form_first_line(&draft));
    let delivery = Delivery {
        commit: "1a2b3c4d".repeat(5),
        branch: "agent/mercury-1a2b3c4d".into(),
        remote: "https://git.example.com/octo/alpha".into(),
        at: Utc::now(),
    };
    assert_eq!(
        delivered_note(&delivery),
        "It opens from what was last delivered, 1a2b3c4, not from commits made since."
    );
    assert_eq!(
        first_line_for(&draft, Some(&delivery)),
        format!("{} {}", form_first_line(&draft), delivered_note(&delivery))
    );
}
