//! The daemon's sign-ins overview for the tests of the app's sign-ins state,
//! built as the daemon sends it, and [`FakeSignIns`], which stands in for the
//! link's sign-in commands: it records each call and answers it when the test
//! says so. Every value is made up.
//!
//! This file uses nothing of the rest of `common`, so the pure model test
//! reaches it alone (by `#[path]`).

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};

use chrono::{DateTime, Duration, Utc};
use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use serde_json::json;
use smithagents_app::link::{AssignError, AssignStep, LinkError, SignInAnswer, SignInCommands};
use smithagents_core::agent::AgentProgram;
use smithagents_core::program::ProgramsStatus;
use smithagents_core::sign_ins::{
    Account, AgentsSignIn, HowToSignIn, HowToSignOut, LastTurn, SignIn, SignInChoice, SignInHold,
    SignInHoldReason, SignInKind, SignInState, SignInsOverview, TurnFound,
};

/// An overview with no row, checked every `mins` minutes.
pub fn overview(mins: u32) -> SignInsOverview {
    SignInsOverview {
        interval_mins: Some(mins),
        sign_ins: vec![],
    }
}

/// The label, the folder and the account of [`one_row`]: what no log and no
/// `Debug` print may hold.
pub const PRIVATE_VALUES: [&str; 4] = [
    "Max (personal)",
    "owner@example.com",
    "Example Org",
    "/path/to/home",
];

/// An overview with Claude Code's row, signed in under the program's own
/// folder, with a label, a folder and an account.
pub fn one_row() -> SignInsOverview {
    serde_json::from_value(json!({
        "interval_mins": 15,
        "sign_ins": [{
            "id": "agents:claude_code",
            "kind": "agents",
            "program": "claude_code",
            "plugin_id": null,
            "name": "Claude Code",
            "state": "signed_in",
            "checking": false,
            "message": null,
            "checked_at": null,
            "sign_in": null,
            "sign_out": null,
            "agents": {
                "choice": "own_folder",
                "variables": [],
                "folder": "/path/to/home/claude-config",
                "label": "Max (personal)",
                "assigned_on": null,
                "auth_method": null,
                "account": {
                    "email": "owner@example.com",
                    "organization": "Example Org",
                    "subscription": "max"
                },
                "ends_at": null,
                "ends_by": null,
                "last_turn": null,
                "hold": null
            }
        }]
    }))
    .unwrap_or_else(|e| panic!("the overview is not the daemon's: {e}"))
}

/// "Now" in the fixtures: 2026-12-07T10:00:00Z.
pub fn now() -> DateTime<Utc> {
    "2026-12-07T10:00:00Z"
        .parse()
        .unwrap_or_else(|e| panic!("the fixture's time is not a time: {e}"))
}

/// Claude Code's row as the daemon sends it when it is signed in under
/// `choice`, with the sign-in variables `variables`, no label, no account
/// and no hold.
pub fn claude_row(choice: SignInChoice, variables: &[&str]) -> SignIn {
    SignIn {
        id: "agents:claude_code".into(),
        kind: SignInKind::Agents,
        program: Some(AgentProgram::ClaudeCode),
        plugin_id: None,
        name: "Claude Code".into(),
        state: SignInState::SignedIn,
        checking: false,
        message: None,
        checked_at: Some(now() - Duration::minutes(4)),
        sign_in: None,
        sign_out: None,
        agents: Some(AgentsSignIn {
            choice,
            variables: variables.iter().map(|name| (*name).to_owned()).collect(),
            folder: None,
            label: None,
            assigned_on: None,
            auth_method: None,
            account: None,
            ends_at: None,
            ends_by: None,
            last_turn: None,
            hold: None,
        }),
    }
}

/// The row as it reads while its program is held for `reason` since `now()`.
pub fn held(mut row: SignIn, reason: SignInHoldReason) -> SignIn {
    if let Some(agents) = row.agents.as_mut() {
        agents.hold = Some(SignInHold {
            reason,
            since: now(),
        });
    }
    row
}

/// An overview of three rows, checked every 15 minutes: Claude Code under
/// its own folder (a label, an account, a last turn and the command that
/// signs it in), a secrets provider that is signed in, and a plugin that is
/// signed out.
pub fn sign_ins_overview() -> SignInsOverview {
    let folder = "/path/to/home/claude-config".to_owned();
    let mut claude = claude_row(SignInChoice::OwnFolder, &[]);
    claude.sign_in = Some(HowToSignIn::Run {
        label: "Claude Code".into(),
        run: vec!["claude".into(), "auth".into(), "login".into()],
        env: BTreeMap::from([("CLAUDE_CONFIG_DIR".to_owned(), folder.clone())]),
        help: None,
    });
    claude.sign_out = Some(HowToSignOut {
        label: "Claude Code".into(),
        run: Some(vec!["claude".into(), "auth".into(), "logout".into()]),
        env: BTreeMap::from([("CLAUDE_CONFIG_DIR".to_owned(), folder.clone())]),
        by_daemon: true,
        help: None,
    });
    if let Some(agents) = claude.agents.as_mut() {
        agents.folder = Some(folder);
        agents.label = Some("Max (personal)".into());
        agents.account = Some(Account {
            email: Some("owner@example.com".into()),
            organization: Some("Example Org".into()),
            subscription: Some("max".into()),
        });
        agents.last_turn = Some(LastTurn {
            at: now() - Duration::minutes(10),
            found: TurnFound::Assigned,
        });
    }
    let provider = SignIn {
        id: "provider:fake-vault".into(),
        kind: SignInKind::Provider,
        program: None,
        plugin_id: Some("fake-vault".into()),
        name: "Fake Vault".into(),
        state: SignInState::SignedIn,
        checking: false,
        message: None,
        checked_at: Some(now() - Duration::minutes(4)),
        sign_in: None,
        sign_out: None,
        agents: None,
    };
    let plugin = SignIn {
        id: "plugin:github".into(),
        kind: SignInKind::Plugin,
        program: None,
        plugin_id: Some("github".into()),
        name: "GitHub".into(),
        state: SignInState::SignedOut,
        checking: false,
        message: Some("GitHub CLI is not signed in.".into()),
        checked_at: Some(now() - Duration::minutes(4)),
        sign_in: Some(HowToSignIn::Run {
            label: "GitHub CLI".into(),
            run: vec!["gh".into(), "auth".into(), "login".into()],
            env: BTreeMap::new(),
            help: None,
        }),
        sign_out: Some(HowToSignOut {
            label: "GitHub CLI".into(),
            run: Some(vec!["gh".into(), "auth".into(), "logout".into()]),
            env: BTreeMap::new(),
            by_daemon: false,
            help: None,
        }),
        agents: None,
    };
    SignInsOverview {
        interval_mins: Some(15),
        sign_ins: vec![claude, provider, plugin],
    }
}

/// One sign-in command, as the app sent it.
#[derive(Debug, Clone, PartialEq)]
pub enum SignInCall {
    Refresh,
    Check(Option<String>),
    Interval(Option<u32>),
    SignOut(AgentProgram),
    TryAgain(AgentProgram),
    Assign(Vec<AssignStep>),
}

/// The daemon's answer to a sign-in command: the overview (a refresh), done
/// (a check, an interval, a sign-out or an assignment), the programs' status
/// (Try again), or a failure (any command; for an assignment, one before its
/// first step) or the failure of an assignment after `done` steps.
pub enum SignInReply {
    Overview(SignInsOverview),
    Done,
    Programs(Box<ProgramsStatus>),
    Failed(LinkError),
    AssignFailed(AssignError),
}

impl SignInReply {
    /// What the reply is, for a panic's message (never its content).
    fn kind(&self) -> &'static str {
        match self {
            SignInReply::Overview(_) => "an overview",
            SignInReply::Done => "a done",
            SignInReply::Programs(_) => "the programs' status",
            SignInReply::Failed(_) => "a failure",
            SignInReply::AssignFailed(_) => "an assignment's failure",
        }
    }

    /// Whether this is an answer `call` can be given.
    fn answers(&self, call: &SignInCall) -> bool {
        matches!(
            (call, self),
            (_, SignInReply::Failed(_))
                | (SignInCall::Refresh, SignInReply::Overview(_))
                | (
                    SignInCall::Check(_)
                        | SignInCall::Interval(_)
                        | SignInCall::SignOut(_)
                        | SignInCall::Assign(_),
                    SignInReply::Done
                )
                | (SignInCall::TryAgain(_), SignInReply::Programs(_))
                | (SignInCall::Assign(_), SignInReply::AssignFailed(_))
        )
    }

    fn overview(self) -> Result<SignInsOverview, LinkError> {
        match self {
            SignInReply::Overview(overview) => Ok(overview),
            SignInReply::Failed(e) => Err(e),
            other => panic!("an overview was answered with {}", other.kind()),
        }
    }

    fn done(self) -> Result<(), LinkError> {
        match self {
            SignInReply::Done => Ok(()),
            SignInReply::Failed(e) => Err(e),
            other => panic!("a done was answered with {}", other.kind()),
        }
    }

    fn programs(self) -> Result<ProgramsStatus, LinkError> {
        match self {
            SignInReply::Programs(status) => Ok(*status),
            SignInReply::Failed(e) => Err(e),
            other => panic!("the programs' status was answered with {}", other.kind()),
        }
    }

    fn assigned(self) -> Result<(), AssignError> {
        match self {
            SignInReply::Done => Ok(()),
            SignInReply::AssignFailed(e) => Err(e),
            SignInReply::Failed(error) => Err(AssignError { done: 0, error }),
            other => panic!("an assignment was answered with {}", other.kind()),
        }
    }
}

/// Sign-in commands that record each call in `calls`, then answer it with
/// the next reply [`FakeSignIns::queue`]d, or else wait until the test
/// [`FakeSignIns::answer`]s it (or forever). As a fake, it leaves the
/// overview's `Action::SignInsLoaded` to the test.
#[derive(Default)]
pub struct FakeSignIns {
    pub calls: RefCell<Vec<SignInCall>>,
    replies: RefCell<VecDeque<SignInReply>>,
    pending: RefCell<VecDeque<(SignInCall, oneshot::Sender<SignInReply>)>>,
}

impl FakeSignIns {
    /// The answer of the next call (calls made before take no queued
    /// answer). A reply of another call's kind panics, naming the call.
    pub fn queue(&self, reply: SignInReply) {
        self.replies.borrow_mut().push_back(reply);
    }

    /// Answers the oldest call still waiting (a reply of another call's kind
    /// panics, naming the call). A call the view gave up on takes its answer
    /// too, and nothing hears it.
    pub fn answer(&self, reply: SignInReply) {
        let (call, sender) = self
            .pending
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| panic!("no sign-in command waits for an answer"));
        assert!(
            reply.answers(&call),
            "{call:?} cannot be answered with {}",
            reply.kind()
        );
        let _ = sender.send(reply);
    }

    /// Records `call`, then gives the queued reply or waits for
    /// [`FakeSignIns::answer`]; `take` reads the reply as `call`'s answer,
    /// and `stopped` is what a call whose answer never comes gives.
    fn reply<T: 'static, E: 'static>(
        &self,
        call: SignInCall,
        take: fn(SignInReply) -> Result<T, E>,
        stopped: fn() -> E,
    ) -> LocalBoxFuture<'static, Result<T, E>> {
        self.calls.borrow_mut().push(call.clone());
        if let Some(reply) = self.replies.borrow_mut().pop_front() {
            assert!(
                reply.answers(&call),
                "{call:?} cannot be answered with {}",
                reply.kind()
            );
            let answer = take(reply);
            return async move { answer }.boxed_local();
        }
        let (tx, rx) = oneshot::channel();
        self.pending.borrow_mut().push_back((call, tx));
        async move {
            match rx.await {
                Ok(reply) => take(reply),
                Err(_) => Err(stopped()),
            }
        }
        .boxed_local()
    }
}

fn link_stopped() -> LinkError {
    LinkError::Stopped
}

fn assign_stopped() -> AssignError {
    AssignError {
        done: 0,
        error: LinkError::Stopped,
    }
}

impl SignInCommands for FakeSignIns {
    fn refresh_sign_ins(&self) -> SignInAnswer<SignInsOverview> {
        self.reply(SignInCall::Refresh, SignInReply::overview, link_stopped)
    }

    fn check_sign_ins(&self, id: Option<&str>) -> SignInAnswer<()> {
        let call = SignInCall::Check(id.map(str::to_owned));
        self.reply(call, SignInReply::done, link_stopped)
    }

    fn set_sign_in_interval(&self, interval_mins: Option<u32>) -> SignInAnswer<()> {
        self.reply(
            SignInCall::Interval(interval_mins),
            SignInReply::done,
            link_stopped,
        )
    }

    fn sign_agents_out(&self, program: AgentProgram) -> SignInAnswer<()> {
        self.reply(
            SignInCall::SignOut(program),
            SignInReply::done,
            link_stopped,
        )
    }

    fn try_again(&self, program: AgentProgram) -> SignInAnswer<ProgramsStatus> {
        self.reply(
            SignInCall::TryAgain(program),
            SignInReply::programs,
            link_stopped,
        )
    }

    fn assign(&self, steps: Vec<AssignStep>) -> LocalBoxFuture<'static, Result<(), AssignError>> {
        self.reply(
            SignInCall::Assign(steps),
            SignInReply::assigned,
            assign_stopped,
        )
    }
}
