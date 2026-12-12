// The sign-ins fixture alone, not the whole shared tree (gpui, the daemon's
// helpers): this binary tests the pure model and stays light.
#[path = "common/sign_ins.rs"]
#[allow(dead_code)]
mod sign_ins_fixture;

use chrono::{DateTime, Utc};
use sign_ins_fixture::{one_row, overview, PRIVATE_VALUES};
use smithagents_app::model::{Action, Connection, Effect, ShellModel};
use smithagents_client::remote::{ForwardReason, PathInUse};
use smithagents_core::agent::{Agent, AgentProgram, AgentState, Isolation, Repo, SourceControl};
use smithagents_core::daemon::HostInfo;
use smithagents_core::event::{Event, EventKind};
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::limits::{
    Hold, LimitsStatus, MachineStatus, PeriodUsage, PlanStatus, PlanWindow, UsageStatus,
};
use smithagents_core::palette::AgentColor;
use smithagents_core::program::{EngineState, ProgramsStatus};
use smithagents_core::secrets::SecretsOverview;

fn t(min: u32) -> DateTime<Utc> {
    format!("2026-11-24T09:{min:02}:00Z").parse().unwrap()
}

fn agent(name: &str, min: u32) -> Agent {
    Agent {
        id: AgentId::new(),
        name: name.into(),
        color: AgentColor {
            l: 0.5,
            c: 0.2,
            h: 100.0,
        },
        repo_id: RepoId::new(),
        worktree_path: "/tmp/wt".into(),
        branch: Some(format!("agent/{name}")),
        harness_session_id: None,
        state: AgentState::Idle,
        created_at: t(min),
        closed_at: None,
        intent_id: None,
        program: AgentProgram::ClaudeCode,
        isolation: Isolation::Worktree,
        delivery: None,
        sandbox: None,
    }
}

fn repo() -> Repo {
    Repo {
        id: RepoId::new(),
        path: "/tmp/r".into(),
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: t(0),
    }
}

fn ev(seq: u64, kind: EventKind) -> Action {
    Action::Event(Event {
        seq,
        at: t(30),
        kind,
    })
}

fn snapshot(agents: Vec<Agent>, seq: u64) -> Action {
    Action::Snapshot {
        agents,
        repos: vec![],
        latest_seq: seq,
    }
}

fn with(agents: &[&Agent]) -> ShellModel {
    let mut m = ShellModel::new();
    m.apply(snapshot(agents.iter().map(|a| (*a).clone()).collect(), 1));
    m
}

fn names(m: &ShellModel) -> Vec<String> {
    m.agents().iter().map(|a| a.name.clone()).collect()
}

#[test]
fn starts_empty_and_connecting() {
    let m = ShellModel::new();
    assert!(m.agents().is_empty() && m.repos().is_empty() && m.tabs().is_empty());
    assert_eq!(
        (m.selected(), m.active_tab(), m.last_seq()),
        (None, None, None)
    );
    assert_eq!(m.connection(), Connection::Connecting);
}

#[test]
fn snapshot_replaces_agents_repos_and_sets_seq() {
    let (a, b) = (agent("B", 2), agent("A", 1));
    let r = repo();
    let mut m = ShellModel::new();
    let fx = m.apply(Action::Snapshot {
        agents: vec![a, b],
        repos: vec![r.clone()],
        latest_seq: 9,
    });
    assert!(fx.is_empty());
    assert_eq!(names(&m), ["A", "B"]);
    assert_eq!(m.repos(), [r]);
    assert_eq!(m.last_seq(), Some(9));
    m.apply(snapshot(vec![agent("C", 3)], 12));
    assert_eq!(names(&m), ["C"]);
    assert!(m.repos().is_empty());
    assert_eq!(m.last_seq(), Some(12));
}

#[test]
fn snapshot_excludes_closed_agents() {
    let mut closed = agent("Old", 1);
    closed.closed_at = Some(t(5));
    let m = with(&[&closed, &agent("New", 2)]);
    assert_eq!(names(&m), ["New"]);
}

#[test]
fn snapshot_leaves_connection_alone() {
    let mut m = ShellModel::new();
    m.apply(Action::ConnectionChanged(Connection::Connected));
    m.apply(snapshot(vec![], 1));
    assert_eq!(m.connection(), Connection::Connected);
}

#[test]
fn snapshot_drops_vanished_agents_and_tabs() {
    let (a, b) = (agent("A", 1), agent("B", 2));
    let mut m = with(&[&a, &b]);
    m.apply(Action::OpenTab(a.id));
    m.apply(Action::OpenTab(b.id));
    let fx = m.apply(snapshot(vec![a.clone()], 5));
    assert_eq!(names(&m), ["A"]);
    assert_eq!(m.tabs(), [a.id]);
    assert_eq!(m.active_tab(), Some(a.id));
    assert_eq!(m.selected(), None);
    assert_eq!(
        fx,
        [Effect::CloseCenterTab(b.id), Effect::FocusCenterTab(a.id)]
    );
}

#[test]
fn snapshot_closing_every_tab_clears_active() {
    let a = agent("A", 1);
    let mut m = with(&[&a]);
    m.apply(Action::OpenTab(a.id));
    let fx = m.apply(snapshot(vec![], 5));
    assert_eq!(fx, [Effect::CloseCenterTab(a.id)]);
    assert_eq!((m.active_tab(), m.selected()), (None, None));
}

#[test]
fn snapshot_with_now_closed_agent_closes_its_tab() {
    let a = agent("A", 1);
    let mut m = with(&[&a]);
    m.apply(Action::OpenTab(a.id));
    let mut closed = a.clone();
    closed.closed_at = Some(t(9));
    let fx = m.apply(snapshot(vec![closed], 5));
    assert_eq!(fx, [Effect::CloseCenterTab(a.id)]);
    assert!(m.agents().is_empty());
}

#[test]
fn agents_sorted_by_created_at_then_id() {
    let mut x = agent("X", 1);
    let mut y = agent("Y", 1);
    if x.id.0 > y.id.0 {
        std::mem::swap(&mut x, &mut y);
    }
    let late = agent("Late", 5);
    let m = with(&[&late, &y, &x]);
    assert_eq!(names(&m), [x.name.clone(), y.name.clone(), "Late".into()]);
}

#[test]
fn duplicate_or_older_event_is_ignored() {
    let a = agent("A", 1);
    let mut m = ShellModel::new();
    m.apply(snapshot(vec![], 5));
    for seq in [5, 3] {
        assert!(m
            .apply(ev(seq, EventKind::AgentCreated(a.clone())))
            .is_empty());
        assert!(m.agents().is_empty());
        assert_eq!(m.last_seq(), Some(5));
    }
    m.apply(ev(6, EventKind::AgentCreated(a)));
    assert_eq!(m.agents().len(), 1);
    assert_eq!(m.last_seq(), Some(6));
}

#[test]
fn first_event_without_snapshot_is_applied() {
    let mut m = ShellModel::new();
    m.apply(ev(0, EventKind::AgentCreated(agent("A", 1))));
    assert_eq!(m.agents().len(), 1);
    assert_eq!(m.last_seq(), Some(0));
}

#[test]
fn created_and_updated_upsert() {
    let a = agent("A", 1);
    let mut m = with(&[]);
    m.apply(ev(2, EventKind::AgentCreated(a.clone())));
    m.apply(ev(3, EventKind::AgentCreated(a.clone())));
    assert_eq!(m.agents().len(), 1);
    let mut renamed = a.clone();
    renamed.name = "Renamed".into();
    m.apply(ev(4, EventKind::AgentUpdated(renamed)));
    assert_eq!(names(&m), ["Renamed"]);
    // Update for an agent not yet known inserts it.
    m.apply(ev(5, EventKind::AgentUpdated(agent("Z", 2))));
    assert_eq!(m.agents().len(), 2);
}

#[test]
fn dead_agent_stays_listed_with_state_dead() {
    let a = agent("A", 1);
    let mut m = with(&[&a]);
    let mut dead = a.clone();
    dead.state = AgentState::Dead;
    m.apply(ev(2, EventKind::AgentUpdated(dead)));
    let listed = m.agents();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].state, AgentState::Dead);
}

#[test]
fn closed_agent_removed_and_its_tab_closes_next_activates() {
    let (a, b) = (agent("A", 1), agent("B", 2));
    let mut m = with(&[&a, &b]);
    m.apply(Action::OpenTab(a.id));
    m.apply(Action::OpenTab(b.id));
    m.apply(Action::SelectAgent(b.id));
    let fx = m.apply(ev(2, EventKind::AgentClosed { agent_id: b.id }));
    assert_eq!(
        fx,
        [Effect::CloseCenterTab(b.id), Effect::FocusCenterTab(a.id)]
    );
    assert_eq!(names(&m), ["A"]);
    assert_eq!(m.tabs(), [a.id]);
    assert_eq!(m.active_tab(), Some(a.id));
    assert_eq!(m.selected(), None);
}

#[test]
fn closing_the_first_active_tab_activates_the_next() {
    let (a, b) = (agent("A", 1), agent("B", 2));
    let mut m = with(&[&a, &b]);
    m.apply(Action::OpenTab(a.id));
    m.apply(Action::OpenTab(b.id));
    m.apply(Action::OpenTab(a.id));
    let fx = m.apply(ev(2, EventKind::AgentClosed { agent_id: a.id }));
    assert_eq!(
        fx,
        [Effect::CloseCenterTab(a.id), Effect::FocusCenterTab(b.id)]
    );
    assert_eq!(m.active_tab(), Some(b.id));
}

#[test]
fn closed_unknown_agent_is_harmless_but_advances_seq() {
    let mut m = with(&[]);
    let fx = m.apply(ev(
        7,
        EventKind::AgentClosed {
            agent_id: AgentId::new(),
        },
    ));
    assert!(fx.is_empty());
    assert_eq!(m.last_seq(), Some(7));
}

#[test]
fn updated_with_closed_at_acts_like_closed() {
    let a = agent("A", 1);
    let mut m = with(&[&a]);
    m.apply(Action::OpenTab(a.id));
    let mut closed = a.clone();
    closed.closed_at = Some(t(9));
    let fx = m.apply(ev(2, EventKind::AgentUpdated(closed)));
    assert_eq!(fx, [Effect::CloseCenterTab(a.id)]);
    assert!(m.agents().is_empty() && m.tabs().is_empty());
}

#[test]
fn ignored_kinds_advance_seq_only() {
    use smithagents_core::agent::{ChatMessage, Role};
    let a = agent("A", 1);
    let mut m = with(&[&a]);
    let msg = ChatMessage {
        id: smithagents_core::ids::MessageId::new(),
        agent_id: a.id,
        seq: 1,
        role: Role::User,
        text: "hi".into(),
        created_at: t(3),
        mode: None,
    };
    assert!(m.apply(ev(2, EventKind::MessageAppended(msg))).is_empty());
    assert_eq!(m.last_seq(), Some(2));
    let delta = EventKind::TurnDelta {
        agent_id: a.id,
        text: "x".into(),
    };
    assert!(m.apply(ev(3, delta)).is_empty());
    assert_eq!(m.last_seq(), Some(3));
    assert_eq!(names(&m), ["A"]);
}

#[test]
fn accent_effect_only_when_color_changed_and_tab_open() {
    let a = agent("A", 1);
    let mut m = with(&[&a]);
    let mut recolored = a.clone();
    recolored.color.h = 200.0;
    // No tab open: no effect.
    assert!(m
        .apply(ev(2, EventKind::AgentUpdated(recolored.clone())))
        .is_empty());
    m.apply(Action::OpenTab(a.id));
    // Same color: no effect.
    assert!(m
        .apply(ev(3, EventKind::AgentUpdated(recolored.clone())))
        .is_empty());
    let mut again = recolored.clone();
    again.color.h = 300.0;
    let fx = m.apply(ev(4, EventKind::AgentUpdated(again)));
    assert_eq!(fx, [Effect::UpdateTabAccent(a.id)]);
}

#[test]
fn select_selects_without_opening() {
    let a = agent("A", 1);
    let mut m = with(&[&a]);
    assert!(m.apply(Action::SelectAgent(a.id)).is_empty());
    assert_eq!(m.selected(), Some(a.id));
    assert!(m.tabs().is_empty());
    assert_eq!(m.active_tab(), None);
}

#[test]
fn select_unknown_agent_is_a_noop() {
    let mut m = with(&[]);
    assert!(m.apply(Action::SelectAgent(AgentId::new())).is_empty());
    assert_eq!(m.selected(), None);
}

#[test]
fn open_tab_opens_selects_and_activates() {
    let (a, b) = (agent("A", 1), agent("B", 2));
    let mut m = with(&[&a, &b]);
    assert_eq!(
        m.apply(Action::OpenTab(a.id)),
        [Effect::OpenCenterTab(a.id)]
    );
    assert_eq!(
        m.apply(Action::OpenTab(b.id)),
        [Effect::OpenCenterTab(b.id)]
    );
    assert_eq!(m.tabs(), [a.id, b.id]);
    assert_eq!((m.selected(), m.active_tab()), (Some(b.id), Some(b.id)));
}

#[test]
fn opening_same_agent_twice_yields_one_tab_and_focus() {
    let (a, b) = (agent("A", 1), agent("B", 2));
    let mut m = with(&[&a, &b]);
    m.apply(Action::OpenTab(a.id));
    m.apply(Action::OpenTab(b.id));
    let fx = m.apply(Action::OpenTab(a.id));
    assert_eq!(fx, [Effect::FocusCenterTab(a.id)]);
    assert_eq!(m.tabs(), [a.id, b.id]);
    assert_eq!((m.selected(), m.active_tab()), (Some(a.id), Some(a.id)));
}

#[test]
fn open_tab_for_unknown_or_closed_agent_is_a_noop() {
    let mut m = with(&[]);
    assert!(m.apply(Action::OpenTab(AgentId::new())).is_empty());
    let a = agent("A", 1);
    m.apply(ev(2, EventKind::AgentCreated(a.clone())));
    m.apply(ev(3, EventKind::AgentClosed { agent_id: a.id }));
    assert!(m.apply(Action::OpenTab(a.id)).is_empty());
    assert!(m.tabs().is_empty() && m.selected().is_none());
}

#[test]
fn closing_active_tab_activates_previous() {
    let (a, b, c) = (agent("A", 1), agent("B", 2), agent("C", 3));
    let mut m = with(&[&a, &b, &c]);
    for x in [&a, &b, &c] {
        m.apply(Action::OpenTab(x.id));
    }
    m.apply(Action::OpenTab(b.id));
    let fx = m.apply(Action::CloseTab(b.id));
    assert_eq!(
        fx,
        [Effect::CloseCenterTab(b.id), Effect::FocusCenterTab(a.id)]
    );
    assert_eq!(
        (m.tabs(), m.active_tab()),
        ([a.id, c.id].as_slice(), Some(a.id))
    );
}

#[test]
fn closing_inactive_tab_keeps_active() {
    let (a, b) = (agent("A", 1), agent("B", 2));
    let mut m = with(&[&a, &b]);
    m.apply(Action::OpenTab(a.id));
    m.apply(Action::OpenTab(b.id));
    let fx = m.apply(Action::CloseTab(a.id));
    assert_eq!(fx, [Effect::CloseCenterTab(a.id)]);
    assert_eq!(m.active_tab(), Some(b.id));
}

#[test]
fn closing_last_tab_leaves_no_active_and_keeps_agent() {
    let a = agent("A", 1);
    let mut m = with(&[&a]);
    m.apply(Action::OpenTab(a.id));
    let fx = m.apply(Action::CloseTab(a.id));
    assert_eq!(fx, [Effect::CloseCenterTab(a.id)]);
    assert_eq!(m.active_tab(), None);
    assert_eq!(m.agents().len(), 1);
}

#[test]
fn closing_a_tab_that_is_not_open_is_a_noop() {
    let a = agent("A", 1);
    let mut m = with(&[&a]);
    assert!(m.apply(Action::CloseTab(a.id)).is_empty());
}

#[test]
fn connection_changes_are_recorded() {
    let mut m = ShellModel::new();
    assert!(m
        .apply(Action::ConnectionChanged(Connection::Connected))
        .is_empty());
    assert_eq!(m.connection(), Connection::Connected);
    m.apply(Action::ConnectionChanged(Connection::Reconnecting));
    assert_eq!(m.connection(), Connection::Reconnecting);
}

#[test]
fn repo_added_upserts_by_id() {
    let mut m = ShellModel::new();
    let r = repo();
    m.apply(Action::RepoAdded(r.clone()));
    m.apply(Action::RepoAdded(r.clone()));
    assert_eq!(m.repos().len(), 1);
    let mut changed = r.clone();
    changed.source_control = Some(SourceControl::Git {
        default_branch: "trunk".into(),
    });
    m.apply(Action::RepoAdded(changed));
    assert_eq!(m.repos().len(), 1);
    assert_eq!(m.repos()[0].default_branch(), Some("trunk"));
    m.apply(Action::RepoAdded(repo()));
    assert_eq!(m.repos().len(), 2);
}

#[test]
fn repo_updated_replaces_the_repository_of_that_id() {
    let mut m = ShellModel::new();
    let (a, b) = (repo(), repo());
    m.apply(Action::RepoAdded(a.clone()));
    m.apply(Action::RepoAdded(b.clone()));
    let before = m.revision();
    let plain = Repo {
        source_control: None,
        ..a.clone()
    };
    m.apply(Action::RepoUpdated(plain.clone()));
    assert_eq!(m.repos(), [plain.clone(), b.clone()], "in its place");
    assert_eq!(m.revision(), before + 1);
    // The same copy again changes nothing.
    m.apply(Action::RepoUpdated(plain.clone()));
    assert_eq!(m.revision(), before + 1);
    // A repository the model does not have is not added.
    m.apply(Action::RepoUpdated(repo()));
    assert_eq!(m.repos(), [plain, b]);
    assert_eq!(m.revision(), before + 1);
}

#[test]
fn snapshot_after_daemon_restart_resets_seq_and_accepts_new_events() {
    let mut m = ShellModel::new();
    m.apply(snapshot(vec![], 50));
    assert_eq!(m.last_seq(), Some(50));
    m.apply(snapshot(vec![], 2));
    assert_eq!(m.last_seq(), Some(2));
    m.apply(ev(3, EventKind::AgentCreated(agent("A", 1))));
    assert_eq!(names(&m), ["A"]);
    assert_eq!(m.last_seq(), Some(3));
}

#[test]
fn seq_gap_is_accepted() {
    let mut m = ShellModel::new();
    m.apply(ev(1, EventKind::AgentCreated(agent("A", 1))));
    m.apply(ev(7, EventKind::AgentCreated(agent("B", 2))));
    assert_eq!(names(&m), ["A", "B"]);
    assert_eq!(m.last_seq(), Some(7));
}

#[test]
fn snapshot_dropping_all_tabs_emits_no_focus() {
    let (a, b) = (agent("A", 1), agent("B", 2));
    let mut m = with(&[&a, &b]);
    m.apply(Action::OpenTab(b.id));
    m.apply(Action::OpenTab(a.id));
    let fx = m.apply(snapshot(vec![], 5));
    assert_eq!(
        fx,
        [Effect::CloseCenterTab(b.id), Effect::CloseCenterTab(a.id)]
    );
    assert_eq!(m.active_tab(), None);
    assert!(m.tabs().is_empty());
}

#[test]
fn snapshot_dropping_active_and_earlier_tab_focuses_survivor_once() {
    let (a, b, c) = (agent("A", 1), agent("B", 2), agent("C", 3));
    let mut m = with(&[&a, &b, &c]);
    for x in [&a, &b, &c] {
        m.apply(Action::OpenTab(x.id));
    }
    m.apply(Action::OpenTab(b.id));
    let fx = m.apply(snapshot(vec![c.clone()], 5));
    assert_eq!(
        fx,
        [
            Effect::CloseCenterTab(a.id),
            Effect::CloseCenterTab(b.id),
            Effect::FocusCenterTab(c.id)
        ]
    );
    assert_eq!((m.tabs(), m.active_tab()), ([c.id].as_slice(), Some(c.id)));
}

#[test]
fn the_revision_counts_only_what_the_shell_draws() {
    let a = agent("A", 1);
    let mut m = with(&[&a]);
    let r = m.revision();
    // Chat content, replays and no-op changes leave it alone.
    m.apply(ev(
        2,
        EventKind::TurnDelta {
            agent_id: a.id,
            text: "chunk".into(),
        },
    ));
    m.apply(ev(2, EventKind::AgentUpdated(a.clone())));
    m.apply(ev(3, EventKind::AgentUpdated(a.clone())));
    m.apply(Action::ConnectionChanged(Connection::Connecting));
    m.apply(Action::CloseTab(a.id));
    m.apply(Action::SelectAgent(AgentId::new()));
    assert_eq!(m.revision(), r);
    // A state change, a selection, a tab, the connection: each counts.
    let working = Agent {
        state: AgentState::Working,
        ..a.clone()
    };
    m.apply(ev(4, EventKind::AgentUpdated(working)));
    assert_eq!(m.revision(), r + 1);
    m.apply(Action::SelectAgent(a.id));
    m.apply(Action::OpenTab(a.id));
    m.apply(Action::ConnectionChanged(Connection::Connected));
    assert_eq!(m.revision(), r + 4);
}

#[test]
fn reverting_an_open_gives_back_the_active_tab_and_the_selection() {
    let (a, b, c, d) = (agent("A", 1), agent("B", 2), agent("C", 3), agent("D", 4));
    let mut m = with(&[&a, &b, &c, &d]);
    for x in [&a, &b, &c, &a] {
        m.apply(Action::OpenTab(x.id));
    }
    m.apply(Action::SelectAgent(b.id));
    m.apply(Action::OpenTab(d.id));
    let effects = m.apply(Action::RevertOpen {
        id: d.id,
        active: Some(a.id),
        selected: Some(b.id),
    });
    assert_eq!(
        effects,
        vec![Effect::CloseCenterTab(d.id), Effect::FocusCenterTab(a.id)]
    );
    assert_eq!(m.tabs(), [a.id, b.id, c.id]);
    assert_eq!((m.active_tab(), m.selected()), (Some(a.id), Some(b.id)));

    // With no tab before it, nothing is active and nothing selected.
    let mut m = with(&[&a]);
    m.apply(Action::OpenTab(a.id));
    let effects = m.apply(Action::RevertOpen {
        id: a.id,
        active: None,
        selected: None,
    });
    assert_eq!(effects, vec![Effect::CloseCenterTab(a.id)]);
    assert_eq!((m.active_tab(), m.selected()), (None, None));
    assert!(m.tabs().is_empty());
}

/// A limits status whose CPU mean is `cpu`; nothing else is known or used.
fn status(cpu: Option<f64>) -> LimitsStatus {
    let period = PeriodUsage {
        from: t(0),
        to: t(59),
        counted_tokens: 0,
        input_tokens: 0,
        output_tokens: 0,
        cache_creation_tokens: 0,
        cache_read_tokens: 0,
        cost_usd: None,
        runs: 0,
    };
    LimitsStatus {
        at: t(30),
        machine: MachineStatus {
            cpu_percent: cpu,
            memory: None,
            disks: vec![],
        },
        usage: UsageStatus {
            day: period.clone(),
            week: period,
        },
        plan: vec![],
        holds: vec![],
    }
}

#[test]
fn the_limits_status_is_loaded_then_replaced_by_its_event() {
    let mut m = ShellModel::new();
    m.apply(snapshot(vec![], 5));
    assert_eq!(m.limits(), None);
    let first = status(Some(42.0));
    let r0 = m.revision();
    m.apply(Action::LimitsLoaded(first.clone()));
    assert_eq!((m.limits(), m.revision()), (Some(&first), r0 + 1));
    m.apply(ev(6, EventKind::LimitsUpdated(first.clone())));
    assert_eq!(m.revision(), r0 + 1, "an equal status changes nothing");
    let second = status(Some(43.0));
    m.apply(ev(7, EventKind::LimitsUpdated(second.clone())));
    assert_eq!((m.limits(), m.revision()), (Some(&second), r0 + 2));
    // A read that brings the same status again changes nothing either.
    m.apply(Action::LimitsLoaded(second.clone()));
    assert_eq!(m.revision(), r0 + 2);
    m.apply(Action::ConnectionChanged(Connection::Reconnecting));
    assert_eq!(m.limits(), Some(&second), "kept across a reconnect");
}

#[test]
fn a_read_that_fails_at_connect_leaves_no_status() {
    // The status of an earlier connection may be from a daemon that has
    // restarted since: a reconnect whose read fails drops it.
    let mut m = ShellModel::new();
    let first = status(Some(42.0));
    m.apply(Action::LimitsLoaded(first.clone()));
    m.apply(Action::ConnectionChanged(Connection::Reconnecting));
    let r = m.revision();
    m.apply(Action::LimitsUnknown);
    assert_eq!((m.limits(), m.revision()), (None, r + 1));
    m.apply(Action::LimitsUnknown);
    assert_eq!(m.revision(), r + 1, "with no status, nothing changes");

    // The next read that succeeds brings it back.
    m.apply(Action::LimitsLoaded(first.clone()));
    assert_eq!((m.limits(), m.revision()), (Some(&first), r + 2));
}

#[test]
fn a_status_read_again_unchanged_is_kept_without_a_redraw() {
    // The daemon stamps every read with its time (`at`): a status that
    // differs only there is stored, so `at` stays current, but nothing the
    // shell draws changed.
    let base = status(Some(42.0));
    let mut m = ShellModel::new();
    m.apply(Action::LimitsLoaded(base.clone()));
    let r = m.revision();
    let later = LimitsStatus {
        at: t(45),
        ..base.clone()
    };
    m.apply(Action::LimitsLoaded(later.clone()));
    assert_eq!((m.limits(), m.revision()), (Some(&later), r));
    let latest = LimitsStatus {
        at: t(50),
        ..base.clone()
    };
    m.apply(ev(1, EventKind::LimitsUpdated(latest.clone())));
    assert_eq!((m.limits(), m.revision()), (Some(&latest), r));

    // The usage, the plan and the holds each count, as the machine does.
    let changed = [
        LimitsStatus {
            usage: UsageStatus {
                day: PeriodUsage {
                    runs: 1,
                    ..base.usage.day.clone()
                },
                ..base.usage.clone()
            },
            ..base.clone()
        },
        LimitsStatus {
            plan: vec![PlanWindow {
                program: AgentProgram::ClaudeCode,
                window: "five_hour".into(),
                status: PlanStatus::Allowed,
                utilization: Some(0.5),
                resets_at: None,
                seen_at: t(20),
            }],
            ..base.clone()
        },
        LimitsStatus {
            holds: vec![Hold::Spacing { until: t(31) }],
            ..base.clone()
        },
    ];
    for status in changed {
        m.apply(Action::LimitsLoaded(base.clone()));
        let r = m.revision();
        m.apply(Action::LimitsLoaded(status.clone()));
        assert_eq!(m.revision(), r + 1, "{status:?}");
    }
}

#[test]
fn the_host_and_the_path_are_kept_until_replaced() {
    let mut m = ShellModel::new();
    assert_eq!((m.daemon_host(), m.data_path()), (None, None));
    let host = HostInfo {
        os: "linux".into(),
        arch: "x86_64".into(),
        user_home: Some("/path/to/home".into()),
    };
    let https = PathInUse::Https {
        host: "build.example".into(),
        port: 7443,
    };
    let r = m.revision();
    m.apply(Action::DaemonHostLoaded(Some(host.clone())));
    m.apply(Action::DataPathChanged(Some(https.clone())));
    assert_eq!(
        (m.daemon_host(), m.data_path()),
        (Some(&host), Some(&https))
    );
    assert_eq!(m.revision(), r + 2, "each is drawn");

    // Kept across a reconnect, and the same again is no change.
    m.apply(Action::ConnectionChanged(Connection::Reconnecting));
    let r = m.revision();
    m.apply(Action::DaemonHostLoaded(Some(host.clone())));
    m.apply(Action::DataPathChanged(Some(https.clone())));
    assert_eq!(
        (m.daemon_host(), m.data_path()),
        (Some(&host), Some(&https))
    );
    assert_eq!(m.revision(), r);

    // Replaced by the next connect's.
    let forward = PathInUse::PortForward(ForwardReason::Impostor {
        host: "build.example".into(),
        port: 7443,
    });
    m.apply(Action::DataPathChanged(Some(forward.clone())));
    assert_eq!(m.data_path(), Some(&forward));
    assert_eq!(m.revision(), r + 1);

    // None clears: a daemon too old to say its host, a daemon on this
    // computer.
    m.apply(Action::DaemonHostLoaded(None));
    m.apply(Action::DataPathChanged(None));
    assert_eq!((m.daemon_host(), m.data_path()), (None, None));
    assert_eq!(m.revision(), r + 3);
}

/// A secrets overview with one plugin, `plugin_id`, of one secret that
/// points nowhere; no variable, no unused entry.
fn overview_with(plugin_id: &str) -> SecretsOverview {
    serde_json::from_value(serde_json::json!({
        "file": {"state": "ok", "message": null},
        "providers": [],
        "plugins": [{
            "plugin_id": plugin_id,
            "name": "Plain Plug",
            "secrets": [{
                "key": "token",
                "label": "Token",
                "help": null,
                "origin": {"kind": "none"},
                "state": "not_set",
                "message": null,
                "checked_at": null
            }]
        }],
        "agent_env": [],
        "unused": []
    }))
    .unwrap()
}

#[test]
fn the_overview_is_replaced_and_dropped_and_counts_as_a_change() {
    let mut m = ShellModel::new();
    assert!(m.secrets().is_none());
    let r0 = m.revision();
    m.apply(Action::SecretsLoaded(overview_with("plain-plug")));
    assert_eq!(m.secrets().unwrap().plugins[0].plugin_id, "plain-plug");
    assert!(m.revision() > r0);
    let r1 = m.revision();
    m.apply(Action::SecretsLoaded(overview_with("plain-plug")));
    assert_eq!(m.revision(), r1, "the same overview changes nothing");
    // Another overview replaces it.
    m.apply(Action::SecretsLoaded(overview_with("other-plug")));
    assert_eq!(m.secrets().unwrap().plugins[0].plugin_id, "other-plug");
    assert!(m.revision() > r1, "another overview is a change");
    let r1 = m.revision();
    m.apply(Action::SecretsUnknown);
    assert!(m.secrets().is_none());
    assert!(m.revision() > r1);
    let r2 = m.revision();
    m.apply(Action::SecretsUnknown);
    assert_eq!(m.revision(), r2, "nothing to drop");
}

#[test]
fn the_sign_ins_overview_is_replaced_and_dropped_and_counts_as_a_change() {
    let mut m = ShellModel::new();
    assert!(m.sign_ins().is_none());
    let r0 = m.revision();
    m.apply(Action::SignInsLoaded(overview(15)));
    assert_eq!(m.sign_ins(), Some(&overview(15)));
    assert!(m.revision() > r0);
    let r1 = m.revision();
    m.apply(Action::SignInsLoaded(overview(15)));
    assert_eq!(m.revision(), r1, "the same overview changes nothing");
    m.apply(Action::SignInsLoaded(overview(60)));
    assert_eq!(m.sign_ins(), Some(&overview(60)));
    assert!(m.revision() > r1, "another overview is a change");
    let r2 = m.revision();
    m.apply(Action::SignInsUnknown);
    assert!(m.sign_ins().is_none());
    assert!(m.revision() > r2);
    let r3 = m.revision();
    m.apply(Action::SignInsUnknown);
    assert_eq!(m.revision(), r3, "nothing to drop");
    // the event changes nothing in the model: the link reads the overview again
    m.apply(ev(1, EventKind::SignInsUpdated {}));
    assert_eq!(m.revision(), r3);
}

fn programs_with(engine: EngineState) -> ProgramsStatus {
    let mut status: ProgramsStatus = serde_json::from_value(serde_json::json!({
        "programs": [],
        "git": {"state": "ok", "path": null, "version": null, "message": null, "checked_at": null}
    }))
    .unwrap_or_else(|e| panic!("a programs status: {e}"));
    status.container_engine.state = engine;
    status
}

#[test]
fn the_programs_status_is_replaced_and_dropped_and_counts_as_a_change() {
    let mut m = ShellModel::new();
    assert!(m.programs().is_none());
    let r0 = m.revision();
    m.apply(Action::ProgramsLoaded(programs_with(EngineState::Unknown)));
    assert_eq!(m.programs(), Some(&programs_with(EngineState::Unknown)));
    assert!(m.revision() > r0);
    let r1 = m.revision();
    m.apply(Action::ProgramsLoaded(programs_with(EngineState::Unknown)));
    assert_eq!(m.revision(), r1, "the same status changes nothing");
    m.apply(Action::ProgramsLoaded(programs_with(EngineState::Ready)));
    assert_eq!(m.programs(), Some(&programs_with(EngineState::Ready)));
    assert!(m.revision() > r1, "another status is a change");
    let r2 = m.revision();
    m.apply(Action::ProgramsUnknown);
    assert!(m.programs().is_none());
    assert!(m.revision() > r2);
    let r3 = m.revision();
    m.apply(Action::ProgramsUnknown);
    assert_eq!(m.revision(), r3, "nothing to drop");
    // the event changes nothing in the model: the link reads the status again
    m.apply(ev(1, EventKind::ProgramsUpdated {}));
    assert_eq!(m.revision(), r3);
}

/// An action that holds the programs status prints no file, no command, no
/// link and no sentence a program or git, the engine or an image printed.
#[test]
fn an_action_with_the_programs_status_prints_no_path_command_or_sentence() {
    const PRIVATE: [&str; 6] = [
        "/path/to/claude",
        "/path/to/git",
        "/path/to/docker",
        "a-private-command",
        "https://example.invalid/private-setup",
        "a private sentence",
    ];
    let status: ProgramsStatus = serde_json::from_value(serde_json::json!({
        "programs": [{
            "program": "claude_code", "plugin_id": "claude-code", "name": "Claude Code",
            "command": "a-private-command", "state": "ok", "path": "/path/to/claude",
            "version": "2.1.337", "minimum": "2.1.331", "installable": true,
            "install_url": "https://example.invalid/private-setup",
            "message": "a private sentence", "checked_at": null, "hold": null
        }],
        "git": {"state": "ok", "path": "/path/to/git", "version": "2.47.1",
                "message": "a private sentence", "checked_at": null},
        "container_engine": {"state": "ready", "version": "27.3.1",
                "sentence": "a private sentence", "path": "/path/to/docker",
                "image": {"name": "smithagents-agent:1", "state": "failed",
                          "sentence": "a private sentence"}}
    }))
    .unwrap();
    let printed = format!("{:?}", Action::ProgramsLoaded(status));
    assert!(printed.contains("ProgramsLoaded"), "{printed}");
    for private in PRIVATE {
        assert!(!printed.contains(private), "{private}: {printed}");
    }
}

#[test]
fn an_action_with_the_overview_prints_no_label_account_or_folder() {
    let printed = format!("{:?}", Action::SignInsLoaded(one_row()));
    assert!(printed.contains("SignInsLoaded"), "{printed}");
    for secret in PRIVATE_VALUES {
        assert!(!printed.contains(secret), "{secret}");
    }
}
