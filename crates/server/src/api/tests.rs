use super::*;

use crate::git::GitError;
use crate::program_hold::hold_sentence;
use smithagents_core::intent::Phase;
use smithagents_core::program::HoldReason;

/// The variant's name. Exhaustive on purpose: a new `IntentError`
/// variant does not compile here until it is named, and then fails
/// `every_intent_error_maps_to_a_fixed_status_and_code` until it has a case.
fn variant(e: &IntentError) -> &'static str {
    match e {
        IntentError::NotFound => "NotFound",
        IntentError::RepoNotFound => "RepoNotFound",
        IntentError::AgentNotFound => "AgentNotFound",
        IntentError::InvalidState { .. } => "InvalidState",
        IntentError::Polishing => "Polishing",
        IntentError::AlreadyAnswered => "AlreadyAnswered",
        IntentError::Invalid(_) => "Invalid",
        IntentError::InvalidModel => "InvalidModel",
        IntentError::InvalidIsolation => "InvalidIsolation",
        IntentError::InvalidIsolationSettings => "InvalidIsolationSettings",
        IntentError::InvalidSandboxSettings(_) => "InvalidSandboxSettings",
        IntentError::DependencyCycle => "DependencyCycle",
        IntentError::DependencyCrossRepo => "DependencyCrossRepo",
        IntentError::EvidenceInRepo => "EvidenceInRepo",
        IntentError::FixedDependency => "FixedDependency",
        IntentError::BaseBranchFailed => "BaseBranchFailed",
        IntentError::NeedsSourceControl => "NeedsSourceControl",
        IntentError::ProgramUnavailable(_) => "ProgramUnavailable",
        IntentError::ProgramHeld(_) => "ProgramHeld",
        IntentError::Service(_) => "Service",
        IntentError::Store(_) => "Store",
        IntentError::Panicked => "Panicked",
    }
}

const VARIANTS: [&str; 22] = [
    "NotFound",
    "RepoNotFound",
    "AgentNotFound",
    "InvalidState",
    "Polishing",
    "AlreadyAnswered",
    "Invalid",
    "InvalidModel",
    "InvalidIsolation",
    "InvalidIsolationSettings",
    "InvalidSandboxSettings",
    "DependencyCycle",
    "DependencyCrossRepo",
    "EvidenceInRepo",
    "FixedDependency",
    "BaseBranchFailed",
    "NeedsSourceControl",
    "ProgramUnavailable",
    "ProgramHeld",
    "Service",
    "Store",
    "Panicked",
];

// A feedback error that wraps an intent error answered 5xx is logged as
// the intent service's own errors are: git's words name a branch an
// intent's slug made, which a model's title made.
#[test]
fn a_feedback_error_that_wraps_an_intent_error_is_logged_as_that_error_is() {
    let (log, _capturing) = crate::test_log::Log::capture();
    let git = GitError::Command {
        stderr: "fatal: a branch named 'intent/a1-model-named-slug' already exists".into(),
    };
    let wrapped = FeedbackError::Intent(IntentError::Service(ServiceError::Git(git)));
    let answer = ApiError::from(wrapped);
    assert_eq!(
        (answer.status, answer.code.as_ref()),
        (StatusCode::INTERNAL_SERVER_ERROR, "git_error")
    );
    assert_eq!(log.lines("request failed: git failed: git_error").len(), 1);
    assert!(log.lines("a1-model-named").is_empty());
}

/// Every intent error with the status and code it maps to.
fn intent_error_cases() -> Vec<(IntentError, StatusCode, &'static str)> {
    use StatusCode as S;
    let mut cases = vec![
        (IntentError::NotFound, S::NOT_FOUND, "intent_not_found"),
        (IntentError::RepoNotFound, S::NOT_FOUND, "repo_not_found"),
        (IntentError::AgentNotFound, S::NOT_FOUND, "agent_not_found"),
        (
            IntentError::InvalidState {
                expected: "complete",
                actual: IntentState::Draft,
                phase: Some(Phase::Review),
            },
            S::CONFLICT,
            "invalid_state",
        ),
        (
            IntentError::InvalidState {
                expected: "sent",
                actual: IntentState::Queued,
                phase: None,
            },
            S::CONFLICT,
            "invalid_state",
        ),
        (IntentError::Polishing, S::CONFLICT, "polishing"),
        (
            IntentError::AlreadyAnswered,
            S::CONFLICT,
            "already_answered",
        ),
        (
            IntentError::Invalid("bad".into()),
            S::BAD_REQUEST,
            "invalid",
        ),
        (IntentError::InvalidModel, S::BAD_REQUEST, "invalid_model"),
        (
            IntentError::InvalidIsolation,
            S::BAD_REQUEST,
            "invalid_isolation",
        ),
        (
            IntentError::InvalidIsolationSettings,
            S::BAD_REQUEST,
            "invalid_isolation_settings",
        ),
        (
            IntentError::InvalidSandboxSettings(crate::sandbox::settings::PLAIN_RULE),
            S::BAD_REQUEST,
            "invalid_sandbox_settings",
        ),
        (
            IntentError::DependencyCycle,
            S::CONFLICT,
            "dependency_cycle",
        ),
        (
            IntentError::DependencyCrossRepo,
            S::CONFLICT,
            "dependency_cross_repo",
        ),
        (IntentError::EvidenceInRepo, S::CONFLICT, "evidence_in_repo"),
        (
            IntentError::FixedDependency,
            S::CONFLICT,
            "fixed_dependency",
        ),
        (
            IntentError::BaseBranchFailed,
            S::CONFLICT,
            "base_branch_failed",
        ),
        (
            IntentError::NeedsSourceControl,
            S::CONFLICT,
            "needs_source_control",
        ),
        // A wrapped agent-service error keeps that error's own mapping.
        (
            IntentError::Service(ServiceError::TurnInProgress),
            S::CONFLICT,
            "turn_in_progress",
        ),
        (
            IntentError::Service(ServiceError::AgentClosed),
            S::CONFLICT,
            "agent_closed",
        ),
        (
            IntentError::Service(ServiceError::Git(GitError::BranchExists("intent/x".into()))),
            S::CONFLICT,
            "branch_exists",
        ),
        (
            IntentError::Store(StoreError::Conflict("taken".into())),
            S::INTERNAL_SERVER_ERROR,
            "store_error",
        ),
        (IntentError::Panicked, S::INTERNAL_SERVER_ERROR, "internal"),
    ];
    cases.extend(program_refusal_cases());
    cases
}

#[test]
fn every_intent_error_maps_to_a_fixed_status_and_code() {
    let cases = intent_error_cases();
    let covered: std::collections::BTreeSet<&str> =
        cases.iter().map(|(e, ..)| variant(e)).collect();
    assert_eq!(covered, VARIANTS.into_iter().collect());

    for (e, status, code) in cases {
        let message = e.to_string();
        let api = ApiError::from(e);
        assert_eq!((api.status, api.code.as_ref()), (status, code), "{message}");
        assert_eq!(api.message, message);
    }
}

/// The cases of the two refusals for a program, apart from the long list
/// above, which they would make longer than a function may be.
fn program_refusal_cases() -> Vec<(IntentError, StatusCode, &'static str)> {
    use StatusCode as S;
    let held = hold_sentence(AgentProgram::ClaudeCode, HoldReason::Failing, false);
    vec![
        (
            IntentError::ProgramUnavailable("sentence".into()),
            S::CONFLICT,
            "program_unavailable",
        ),
        (IntentError::ProgramHeld(held), S::CONFLICT, "program_held"),
    ]
}

/// Exhaustive on purpose, as [`variant`] is.
fn feedback_variant(e: &FeedbackError) -> &'static str {
    match e {
        FeedbackError::RepoNotFound => "RepoNotFound",
        FeedbackError::Store(_) => "Store",
        FeedbackError::DefaultBranchMissing(_) => "DefaultBranchMissing",
        FeedbackError::GitIdentityMissing => "GitIdentityMissing",
        FeedbackError::Git { .. } => "Git",
        FeedbackError::NoFreeName => "NoFreeName",
        FeedbackError::NameTaken => "NameTaken",
        FeedbackError::FolderBlocked(_) => "FolderBlocked",
        FeedbackError::BranchBlocked(_) => "BranchBlocked",
        FeedbackError::Io { .. } => "Io",
        FeedbackError::Invalid(_) => "Invalid",
        FeedbackError::UnsupportedFile(_) => "UnsupportedFile",
        FeedbackError::TooLarge(_) => "TooLarge",
        FeedbackError::CommandMissing(_) => "CommandMissing",
        FeedbackError::SubmissionNotFound => "SubmissionNotFound",
        FeedbackError::NoGithubRemote => "NoGithubRemote",
        FeedbackError::GhNotReady(_) => "GhNotReady",
        FeedbackError::Intent(_) => "Intent",
        FeedbackError::NotAnIdea => "NotAnIdea",
        FeedbackError::NotReady(_) => "NotReady",
        FeedbackError::OutOfScope(_) => "OutOfScope",
        FeedbackError::Step(_) => "Step",
        FeedbackError::Unpublished(_) => "Unpublished",
        FeedbackError::IdeaBlocked(_) => "IdeaBlocked",
        FeedbackError::PublicNotAcknowledged(_) => "PublicNotAcknowledged",
        FeedbackError::OriginUnreadable => "OriginUnreadable",
        FeedbackError::NeedsSourceControl => "NeedsSourceControl",
        FeedbackError::Panicked => "Panicked",
    }
}

#[test]
fn every_feedback_error_maps_to_a_fixed_status_code_and_sentence() {
    use StatusCode as S;
    // The system's words are the source: they must not show in the sentence.
    let io = std::io::Error::other("No space left on device (os error 28)");
    let cases = [
            (FeedbackError::RepoNotFound, S::NOT_FOUND, "repo_not_found", "repo not found"),
            (
                FeedbackError::Store(StoreError::Conflict("taken".into())),
                S::INTERNAL_SERVER_ERROR,
                "store_error",
                "conflict: taken",
            ),
            (
                FeedbackError::DefaultBranchMissing("main".into()),
                S::CONFLICT,
                "default_branch_missing",
                "the repository's default branch main does not exist locally",
            ),
            (
                FeedbackError::GitIdentityMissing,
                S::CONFLICT,
                "git_identity_missing",
                "git has no user.name and user.email set for this repository",
            ),
            (
                FeedbackError::Git {
                    step: "commit the files",
                    status: Some(1),
                },
                S::INTERNAL_SERVER_ERROR,
                "git_failed",
                "git could not commit the files (exit status 1)",
            ),
            (
                FeedbackError::NoFreeName,
                S::CONFLICT,
                "no_free_name",
                "99 issue folders with this name already exist",
            ),
            (
                FeedbackError::NameTaken,
                S::CONFLICT,
                "name_taken",
                "an issue folder or branch of this name was created meanwhile; submit again",
            ),
            (
                FeedbackError::FolderBlocked("docs".into()),
                S::CONFLICT,
                "folder_blocked",
                "docs is a file in this repository, so feedback cannot be stored there.",
            ),
            (
                FeedbackError::BranchBlocked("feedback".into()),
                S::CONFLICT,
                "branch_blocked",
                "a branch named feedback exists in this repository, so no branch can be created under feedback/",
            ),
            (
                FeedbackError::Io {
                    what: crate::feedback::STORE_UPLOAD,
                    source: io,
                },
                S::INTERNAL_SERVER_ERROR,
                "io_error",
                "could not store the upload",
            ),
            (
                FeedbackError::Invalid("the main idea is empty".into()),
                S::BAD_REQUEST,
                "invalid",
                "the main idea is empty",
            ),
            (
                FeedbackError::UnsupportedFile("screenshot 1 is not a png file".into()),
                S::BAD_REQUEST,
                "unsupported_file",
                "screenshot 1 is not a png file",
            ),
            (
                FeedbackError::TooLarge("the submission is larger than 100 MB".into()),
                S::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                "the submission is larger than 100 MB",
            ),
            (
                FeedbackError::CommandMissing("agent-browser is not installed".into()),
                S::CONFLICT,
                "command_missing",
                "agent-browser is not installed",
            ),
            (
                FeedbackError::SubmissionNotFound,
                S::NOT_FOUND,
                "submission_not_found",
                "no such submission",
            ),
            (
                FeedbackError::NoGithubRemote,
                S::CONFLICT,
                "no_github_remote",
                "the repository's origin is not a GitHub repository",
            ),
            (
                FeedbackError::GhNotReady("GitHub CLI (gh) is not installed".into()),
                S::CONFLICT,
                "gh_not_ready",
                "GitHub CLI (gh) is not installed",
            ),
            // The intent service's own code and status, also of an error it wraps.
            (
                FeedbackError::Intent(IntentError::NotFound),
                S::NOT_FOUND,
                "intent_not_found",
                "intent not found",
            ),
            (
                FeedbackError::Intent(IntentError::Service(ServiceError::TurnInProgress)),
                S::CONFLICT,
                "turn_in_progress",
                &ServiceError::TurnInProgress.to_string(),
            ),
            (
                FeedbackError::NotAnIdea,
                S::CONFLICT,
                "not_an_idea",
                "this intent is not an idea package",
            ),
            (
                FeedbackError::NotReady("the agent is still working".into()),
                S::CONFLICT,
                "invalid_state",
                "the agent is still working",
            ),
            (
                FeedbackError::OutOfScope("nothing was pushed"),
                S::CONFLICT,
                "idea_out_of_scope",
                "nothing was pushed",
            ),
            // A step's own code and sentence.
            (
                FeedbackError::Step(smithagents_core::feedback::FeedbackFailure {
                    step: smithagents_core::feedback::FeedbackStep::OpenPullRequest,
                    code: "gh_failed".into(),
                    message: "gh could not open the pull request (exit status 1)".into(),
                }),
                S::BAD_GATEWAY,
                "gh_failed",
                "gh could not open the pull request (exit status 1)",
            ),
            (
                FeedbackError::Unpublished(crate::feedback::repo::UNPUSHED_SENTENCE),
                S::CONFLICT,
                "unpushed_commits",
                "The default branch has commits that are not on origin. Push them first, so they are not published with this feedback.",
            ),
            (
                FeedbackError::PublicNotAcknowledged(crate::feedback::PUBLIC_SENTENCE),
                S::CONFLICT,
                "public_not_acknowledged",
                "This repository is public. The screenshots will be visible to anyone. Confirm that before sending.",
            ),
            (
                FeedbackError::IdeaBlocked(crate::feedback::idea::IdeaBlocked::BranchGone),
                S::CONFLICT,
                "idea_branch_missing",
                "the idea agent's branch no longer exists",
            ),
            (
                FeedbackError::OriginUnreadable,
                S::CONFLICT,
                "origin_unreadable",
                "git could not read this repository's settings. Check that its folder is still a git repository.",
            ),
            (
                FeedbackError::NeedsSourceControl,
                S::CONFLICT,
                "needs_source_control",
                "Feedback needs a repository with source control.",
            ),
            (
                FeedbackError::Panicked,
                S::INTERNAL_SERVER_ERROR,
                "internal",
                "internal error",
            ),
        ];
    let covered: std::collections::BTreeSet<&str> =
        cases.iter().map(|(e, ..)| feedback_variant(e)).collect();
    assert_eq!(covered.len(), 28, "{covered:?}");

    for (e, status, code, message) in cases {
        assert_eq!((e.status(), e.code()), (status, code), "{message}");
        let api = ApiError::from(e);
        assert_eq!((api.status, api.code.as_ref()), (status, code), "{message}");
        assert_eq!(api.message, message);
    }
}

#[test]
fn a_command_that_failed_is_a_bad_gateway_with_its_own_sentence() {
    use smithagents_plugin_host::CommandRunError as T;
    for e in [
        T::NotFound,
        T::NotStarted,
        T::OutputLost,
        T::Timeout,
        T::TooMuchOutput { limit: 64 * 1024 },
        T::Failed { status: Some(1) },
        T::Failed { status: None },
    ] {
        let message = e.to_string();
        let api = ApiError::from(ManagerError::Command(e));
        assert_eq!(
            (api.status, api.code.as_ref()),
            (StatusCode::BAD_GATEWAY, "command_failed"),
            "{message}"
        );
        assert_eq!(api.message, message);
    }
    assert_eq!(
        ApiError::from(ManagerError::Command(T::Failed { status: Some(1) })).message,
        "the command failed (exit status 1)"
    );
}

// A panic inside the manager's own detached work for an action run is
// answered as a panic of a route's detached work is.
#[test]
fn a_managers_task_that_panicked_is_an_internal_error() {
    let api = ApiError::from(ManagerError::Panicked);
    assert_eq!(
        (api.status, api.code.as_ref(), api.message.as_str()),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "internal error"
        )
    );
}

// The holder of the daemon's token is told the key and the service's
// sentence; the error itself, as a log would show it, names the key only.
#[test]
fn a_command_whose_secret_does_not_resolve_is_not_ready_with_its_sentence() {
    let pasted = "ghp_api5ecret000000000000000000000000000000";
    let e = ManagerError::CommandSecret {
        key: "token".into(),
        sentence: format!("the variable {pasted} is not set"),
    };
    let logged = format!("{e} {e:?} {e:#?}");
    assert!(logged.contains("token"), "{logged}");
    assert!(!logged.contains(pasted), "{logged}");
    let api = ApiError::from(e);
    assert_eq!(
        (api.status, api.code.as_ref()),
        (StatusCode::CONFLICT, "plugin_not_ready")
    );
    assert_eq!(
        api.message,
        format!("token: the variable {pasted} is not set")
    );
}

fn updated(agent: AgentId, state: AgentState) -> Event {
    let a = Agent {
        id: agent,
        name: "Mercury".into(),
        color: smithagents_core::palette::AgentColor {
            l: 0.5,
            c: 0.25,
            h: 180.0,
        },
        repo_id: RepoId::new(),
        worktree_path: "/tmp/wt".into(),
        branch: Some("agent/x".into()),
        harness_session_id: None,
        state,
        created_at: chrono::Utc::now(),
        closed_at: None,
        intent_id: None,
        program: smithagents_core::agent::AgentProgram::ClaudeCode,
        isolation: smithagents_core::agent::Isolation::Worktree,
        delivery: None,
        sandbox: None,
    };
    Event {
        seq: 1,
        at: chrono::Utc::now(),
        kind: EventKind::AgentUpdated(a),
    }
}

fn appended(agent: AgentId, id: MessageId) -> Event {
    Event {
        seq: 1,
        at: chrono::Utc::now(),
        kind: EventKind::MessageAppended(ChatMessage {
            id,
            agent_id: agent,
            seq: 1,
            role: smithagents_core::agent::Role::User,
            text: "hi".into(),
            created_at: chrono::Utc::now(),
            mode: None,
        }),
    }
}

async fn collect(stream: impl futures::Stream<Item = Result<Bytes, Infallible>>) -> String {
    use futures::StreamExt;
    let parts: Vec<_> = stream.collect().await;
    parts
        .into_iter()
        .map(|p| String::from_utf8(p.unwrap().to_vec()).unwrap())
        .collect()
}

fn stream_of(
    id: AgentId,
    fence: MessageId,
    rx: broadcast::Receiver<Event>,
    deltas: DeltaRx,
    in_flight: bool,
) -> impl futures::Stream<Item = Result<Bytes, Infallible>> {
    chat_stream(ChatStream::new(
        id,
        fence,
        rx,
        deltas,
        Box::new(move || in_flight),
    ))
}

#[tokio::test]
async fn chat_stream_fences_on_its_own_message() {
    let id = AgentId::new();
    let fence = MessageId::new();
    let prev = MessageId::new();
    let (tx, rx) = broadcast::channel(16);
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    // The previous turn's tail, published before our message was appended.
    hub.publish(id, prev, "stale".into());
    tx.send(updated(id, AgentState::Working)).unwrap();
    tx.send(updated(id, AgentState::Done)).unwrap();
    // Another message of this agent is not the fence.
    tx.send(appended(id, MessageId::new())).unwrap();
    hub.publish(id, MessageId::new(), "stale2".into());
    tx.send(appended(id, fence)).unwrap();
    hub.publish(id, fence, "own".into());
    tx.send(updated(id, AgentState::Done)).unwrap();
    let out = collect(stream_of(id, fence, rx, deltas, true)).await;
    assert!(out.contains(r#""delta":"own""#), "{out}");
    assert!(!out.contains("stale"), "{out}");
    assert!(!out.contains("error"), "{out}");
    assert!(out.ends_with("data: [DONE]\n\n"), "{out}");
}

#[tokio::test]
async fn chat_stream_dead_without_working_ends_immediately() {
    let id = AgentId::new();
    let fence = MessageId::new();
    let (tx, rx) = broadcast::channel(16);
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    tx.send(appended(id, fence)).unwrap();
    tx.send(updated(id, AgentState::Dead)).unwrap();
    let out = collect(stream_of(id, fence, rx, deltas, true)).await;
    assert!(out.contains("stopped unexpectedly"), "{out}");
    assert!(out.ends_with("data: [DONE]\n\n"), "{out}");
}

#[tokio::test]
async fn chat_stream_skips_other_agents_and_empty_deltas() {
    let id = AgentId::new();
    let fence = MessageId::new();
    let (tx, rx) = broadcast::channel(16);
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    tx.send(appended(id, fence)).unwrap();
    hub.publish(AgentId::new(), fence, "other".into());
    hub.publish(id, fence, String::new());
    tx.send(updated(AgentId::new(), AgentState::Dead)).unwrap();
    hub.publish(id, fence, "mine".into());
    tx.send(updated(id, AgentState::Done)).unwrap();
    let out = collect(stream_of(id, fence, rx, deltas, true)).await;
    assert!(out.contains(r#""delta":"mine""#), "{out}");
    assert!(!out.contains("other") && !out.contains("error"), "{out}");
    assert_eq!(out.matches("text-delta").count(), 1, "{out}");
}

#[tokio::test]
async fn chat_stream_lag_ends_with_an_error_and_finish_sequence() {
    let id = AgentId::new();
    let fence = MessageId::new();
    let (tx, rx) = broadcast::channel(2);
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    for i in 0..6 {
        tx.send(appended(id, MessageId::new())).unwrap();
        let _ = i;
    }
    let out = collect(stream_of(id, fence, rx, deltas, true)).await;
    assert!(out.contains(LAGGED), "{out}");
    assert!(
        out.contains("finish-step") && out.contains(r#""type":"finish""#),
        "{out}"
    );
    assert!(out.ends_with("data: [DONE]\n\n"), "{out}");
}

#[tokio::test(start_paused = true)]
async fn chat_stream_emits_keep_alive_comments_while_idle() {
    use futures::StreamExt;
    let id = AgentId::new();
    let (tx, rx) = broadcast::channel(16);
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    let mut s = Box::pin(stream_of(id, MessageId::new(), rx, deltas, true));
    let _start = s.next().await;
    let _step = s.next().await;
    let next = s.next().await.unwrap().unwrap();
    assert_eq!(&next[..], b": keep-alive\n\n");
    drop(tx);
}

#[tokio::test(start_paused = true)]
async fn chat_stream_ends_when_the_turn_vanished_without_a_terminal_event() {
    let id = AgentId::new();
    let (_tx, rx) = broadcast::channel(16);
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    let out = collect(stream_of(id, MessageId::new(), rx, deltas, false)).await;
    assert!(out.contains("stopped unexpectedly"), "{out}");
    assert!(out.ends_with("data: [DONE]\n\n"), "{out}");
}

#[tokio::test(start_paused = true)]
async fn chat_stream_streams_queued_events_even_when_the_turn_is_no_longer_in_flight() {
    let id = AgentId::new();
    let fence = MessageId::new();
    let (tx, rx) = broadcast::channel(16);
    let hub = DeltaHub::new();
    let deltas = hub.subscribe(id);
    let mut st = ChatStream::new(id, fence, rx, deltas, Box::new(|| false));
    // Queued but not yet consumed when the tick finds the turn finished.
    tx.send(appended(id, fence)).unwrap();
    hub.publish(id, fence, "ok".into());
    tx.send(updated(id, AgentState::Done)).unwrap();
    st.pending.clear();
    let out = collect(chat_stream(st)).await;
    assert!(out.contains(r#""delta":"ok""#), "{out}");
    assert!(!out.contains("stopped unexpectedly"), "{out}");
}

// ------------------------------------------- events sockets and their peers

mod liveness {
    use std::time::Duration;

    use futures::StreamExt as _;
    use tokio::net::{TcpSocket, TcpStream};
    use tokio::time::Instant;
    use tokio_tungstenite::tungstenite::Message as WsMessage;
    use tokio_tungstenite::WebSocketStream;

    use super::super::*;

    /// Pings every 500 ms; a socket silent for 2 s is closed. The limit
    /// leaves room for a stall of about a second and a half on the one
    /// test thread that runs both the server and the client: a test
    /// that fails under load costs more than these seconds.
    const QUICK: Liveness = Liveness {
        ping_every: Duration::from_millis(500),
        silence_limit: Duration::from_secs(2),
    };
    /// Far longer than anything here should take; only guards against a hang.
    const PATIENCE: Duration = Duration::from_secs(15);

    /// `/events` on 127.0.0.1, served by [`serve_socket`] over `bus` with
    /// `liveness`, and its count of connected clients.
    async fn events_server(bus: EventBus, liveness: Liveness) -> (u16, Arc<AtomicUsize>) {
        let clients = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&clients);
        let app = Router::new().route(
            "/events",
            get(move |ws: WebSocketUpgrade| {
                let (bus, clients) = (bus.clone(), Arc::clone(&counted));
                async move {
                    let sub = bus.subscribe(None).unwrap();
                    ws.on_upgrade(move |socket| serve_socket(socket, sub, clients, liveness))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (port, clients)
    }

    /// A client of `/events` at `port` with a small receive window, which
    /// it never reads, so the daemon's writes soon wait.
    async fn silent_client(port: u16) -> WebSocketStream<TcpStream> {
        let socket = TcpSocket::new_v4().unwrap();
        socket.set_recv_buffer_size(4096).unwrap();
        let tcp = socket.connect(([127, 0, 0, 1], port).into()).await.unwrap();
        let url = format!("ws://127.0.0.1:{port}/events");
        tokio::time::timeout(PATIENCE, tokio_tungstenite::client_async(url, tcp))
            .await
            .expect("the WebSocket did not open")
            .unwrap()
            .0
    }

    /// Waits until `clients` counts `n`.
    async fn counted(clients: &AtomicUsize, n: usize, what: &str) {
        let deadline = Instant::now() + PATIENCE;
        while clients.load(Ordering::SeqCst) != n {
            assert!(Instant::now() < deadline, "{what}: never {n} clients");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn delta(size: usize) -> EventKind {
        EventKind::TurnDelta {
            agent_id: AgentId::new(),
            text: "x".repeat(size),
        }
    }

    #[tokio::test]
    async fn a_socket_whose_client_answers_pings_stays_open() {
        let bus = EventBus::new(16);
        let (port, clients) = events_server(bus.clone(), QUICK).await;
        let url = format!("ws://127.0.0.1:{port}/events");
        let (mut ws, _) = tokio_tungstenite::connect_async(url).await.unwrap();
        // Reading is what answers a ping, as any client of the library does.
        let (texts_tx, mut texts) = tokio::sync::mpsc::unbounded_channel();
        let pings = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&pings);
        tokio::spawn(async move {
            while let Some(Ok(message)) = ws.next().await {
                match message {
                    WsMessage::Ping(_) => {
                        seen.fetch_add(1, Ordering::SeqCst);
                    }
                    WsMessage::Text(text) => {
                        let _ = texts_tx.send(text.to_string());
                    }
                    _ => {}
                }
            }
        });

        // Past the silence limit, and six ping intervals.
        tokio::time::sleep(QUICK.silence_limit + QUICK.ping_every * 2).await;
        assert!(pings.load(Ordering::SeqCst) >= 3, "pinged {:?}", pings);
        assert_eq!(clients.load(Ordering::SeqCst), 1, "closed");
        bus.publish(EventKind::AgentClosed {
            agent_id: AgentId::new(),
        });
        let text = tokio::time::timeout(PATIENCE, texts.recv())
            .await
            .expect("no event")
            .expect("the socket ended");
        assert!(text.contains("agent_closed"), "{text}");
    }

    #[tokio::test]
    async fn a_silent_socket_is_closed_and_no_longer_counted() {
        let bus = EventBus::new(16);
        let (port, clients) = events_server(bus, QUICK).await;
        let started = Instant::now();
        let _silent = silent_client(port).await;
        counted(&clients, 1, "connected").await;
        counted(&clients, 0, "the silent socket").await;
        assert!(
            started.elapsed() >= QUICK.silence_limit,
            "closed before the silence limit"
        );
    }

    #[tokio::test]
    async fn events_sent_to_a_silent_peer_do_not_postpone_its_close() {
        // A trickle, every write of which goes through; and a flood, which
        // fills the socket's buffers and the peer's window so that a
        // write waits. Both go on until the socket closes (or for longer
        // than the wait below): about 5 KB/s, and about 16 MB/s, more
        // than any socket buffer holds within the silence limit. Paced,
        // so the socket keeps up with the bus until a write waits, and no
        // lag can close it in place of the silence.
        for (what, size, pause) in [
            ("a trickle", 100, Duration::from_millis(20)),
            ("a flood", 16 * 1024, Duration::from_millis(1)),
        ] {
            let bus = EventBus::new(512);
            let (port, clients) = events_server(bus.clone(), QUICK).await;
            let _silent = silent_client(port).await;
            let opened = Instant::now();
            counted(&clients, 1, what).await;
            let publisher = tokio::spawn(async move {
                loop {
                    bus.publish(delta(size));
                    tokio::time::sleep(pause).await;
                }
            });
            counted(&clients, 0, what).await;
            publisher.abort();
            // Not postponed: closed at the silence limit, with room for a
            // stall. (A write left to wait is let through by the system
            // only after seconds: about 5 s on macOS.)
            assert!(
                opened.elapsed() < QUICK.silence_limit * 3,
                "{what}: closed {:?} after it opened",
                opened.elapsed()
            );
        }
    }
}

mod compression_tests {
    use std::convert::Infallible;
    use std::io::Read;

    use axum::body::Body;
    use axum::http::{header, Request, StatusCode};
    use axum::response::Response;
    use axum::routing::get;
    use axum::Router;
    use http_body_util::BodyExt;
    use tokio::sync::mpsc;
    use tokio_stream::wrappers::UnboundedReceiverStream;
    use tower::ServiceExt;

    use super::*;

    fn gunzip(bytes: &[u8]) -> Vec<u8> {
        let mut decoder = flate2::read::GzDecoder::new(bytes);
        let mut out = Vec::new();
        decoder.read_to_end(&mut out).unwrap();
        out
    }

    fn unzstd(bytes: &[u8]) -> Vec<u8> {
        zstd::stream::decode_all(bytes).unwrap()
    }

    #[tokio::test]
    async fn compression_layer_compresses_eligible_bodies_and_skips_others() {
        let payload = "x".repeat(2048);
        let small = "x".repeat(COMPRESSION_MIN_BYTES as usize - 1);

        let app =
            Router::new()
                .route(
                    "/json-large",
                    get({
                        let payload = payload.clone();
                        move || async move {
                            (
                                [(header::CONTENT_TYPE, "application/json")],
                                payload.clone(),
                            )
                        }
                    }),
                )
                .route(
                    "/json-small",
                    get({
                        let small = small.clone();
                        move || async move {
                            ([(header::CONTENT_TYPE, "application/json")], small.clone())
                        }
                    }),
                )
                .route(
                    "/text-large",
                    get({
                        let payload = payload.clone();
                        move || async move {
                            (
                                [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                                payload.clone(),
                            )
                        }
                    }),
                )
                .route(
                    "/svg-large",
                    get({
                        let payload = payload.clone();
                        move || async move {
                            (
                                [(header::CONTENT_TYPE, "image/svg+xml; charset=utf-8")],
                                payload.clone(),
                            )
                        }
                    }),
                )
                .route(
                    "/png-large",
                    get({
                        let payload = payload.clone();
                        move || async move {
                            (
                                [(header::CONTENT_TYPE, "image/png")],
                                payload.clone().into_bytes(),
                            )
                        }
                    }),
                )
                .route(
                    "/webp-large",
                    get({
                        let payload = payload.clone();
                        move || async move {
                            (
                                [(header::CONTENT_TYPE, "image/webp")],
                                payload.clone().into_bytes(),
                            )
                        }
                    }),
                )
                .route(
                    "/octet-large",
                    get({
                        let payload = payload.clone();
                        move || async move {
                            (
                                [(header::CONTENT_TYPE, "application/octet-stream")],
                                payload.clone().into_bytes(),
                            )
                        }
                    }),
                )
                .route(
                    "/upgrade",
                    get(|| async {
                        Response::builder()
                            .status(StatusCode::SWITCHING_PROTOCOLS)
                            .header(header::UPGRADE, "websocket")
                            .header(header::CONNECTION, "upgrade")
                            .body(Body::empty())
                            .unwrap()
                    }),
                )
                .layer(compression_layer());

        // Eligible types >= 1024 B compress with gzip and zstd.
        for path in ["/json-large", "/text-large", "/svg-large"] {
            let gz_req = Request::builder()
                .uri(path)
                .header(header::ACCEPT_ENCODING, "gzip")
                .body(Body::empty())
                .unwrap();
            let gz_res = app.clone().oneshot(gz_req).await.unwrap();
            assert_eq!(
                gz_res
                    .headers()
                    .get(header::CONTENT_ENCODING)
                    .and_then(|v| v.to_str().ok()),
                Some("gzip"),
                "{path} gzip"
            );
            let gz_bytes = gz_res.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(
                gunzip(&gz_bytes),
                payload.as_bytes(),
                "{path} gzip roundtrip"
            );

            let zstd_req = Request::builder()
                .uri(path)
                .header(header::ACCEPT_ENCODING, "zstd")
                .body(Body::empty())
                .unwrap();
            let zstd_res = app.clone().oneshot(zstd_req).await.unwrap();
            assert_eq!(
                zstd_res
                    .headers()
                    .get(header::CONTENT_ENCODING)
                    .and_then(|v| v.to_str().ok()),
                Some("zstd"),
                "{path} zstd"
            );
            let zstd_bytes = zstd_res.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(
                unzstd(&zstd_bytes),
                payload.as_bytes(),
                "{path} zstd roundtrip"
            );
        }

        // Below threshold, binary images, octet-stream, and 101 upgrades are never compressed.
        for path in [
            "/json-small",
            "/png-large",
            "/webp-large",
            "/octet-large",
            "/upgrade",
        ] {
            let req = Request::builder()
                .uri(path)
                .header(header::ACCEPT_ENCODING, "gzip, zstd")
                .body(Body::empty())
                .unwrap();
            let res = app.clone().oneshot(req).await.unwrap();
            assert!(
                res.headers().get(header::CONTENT_ENCODING).is_none(),
                "{path} unexpectedly compressed: {:?}",
                res.headers().get(header::CONTENT_ENCODING)
            );
        }
    }

    #[tokio::test]
    async fn compression_layer_leaves_sse_uncompressed_and_unbuffered() {
        let (tx, rx) = mpsc::unbounded_channel::<Result<Bytes, Infallible>>();
        let rx = Arc::new(std::sync::Mutex::new(Some(rx)));
        let app = Router::new()
            .route(
                "/sse",
                get({
                    let rx = Arc::clone(&rx);
                    move || {
                        let stream =
                            UnboundedReceiverStream::new(rx.lock().unwrap().take().unwrap());
                        async move {
                            (
                                [
                                    (
                                        header::CONTENT_TYPE.as_str(),
                                        "text/event-stream; charset=utf-8",
                                    ),
                                    (header::CACHE_CONTROL.as_str(), "no-cache"),
                                    (STREAM_HEADER.0, STREAM_HEADER.1),
                                ],
                                Body::from_stream(stream),
                            )
                        }
                    }
                }),
            )
            .layer(compression_layer());

        let req = Request::builder()
            .uri("/sse")
            .header(header::ACCEPT_ENCODING, "gzip, zstd")
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(res.headers().get(header::CONTENT_ENCODING).is_none());

        let mut body = res.into_body();
        // Send first SSE chunk while stream remains open; it must arrive immediately
        // without waiting for more bytes or EOF.
        let first = "data: {\"type\":\"start\"}\n\n";
        tx.send(Ok(Bytes::from_static(first.as_bytes()))).unwrap();
        let frame = tokio::time::timeout(Duration::from_secs(2), body.frame())
            .await
            .expect("SSE chunk was buffered")
            .unwrap()
            .unwrap();
        assert_eq!(frame.into_data().unwrap().as_ref(), first.as_bytes());

        // Send a large SSE chunk (> 1024 B) and DONE, proving it remains uncompressed.
        let large_chunk = format!("data: {{\"delta\":\"{}\"}}\n\n", "a".repeat(2048));
        tx.send(Ok(Bytes::from(large_chunk.clone()))).unwrap();
        let frame = tokio::time::timeout(Duration::from_secs(2), body.frame())
            .await
            .expect("second SSE chunk arrived")
            .unwrap()
            .unwrap();
        assert_eq!(frame.into_data().unwrap().as_ref(), large_chunk.as_bytes());

        drop(tx);
        assert!(body.frame().await.is_none());
    }
}
