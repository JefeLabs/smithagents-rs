//! Headless checks of Settings -> Agent defaults, the limit on agents working
//! at once, and Settings -> Limits, the limits that hold the queue and the
//! `Now` block of what the daemon measures. Both edit one record, with one
//! change in flight across the two sections. Commands go to `FakeIntents`,
//! so no daemon runs, and the shell's clock is fixed.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use common::intents::{fixed_clock, intent, model_with, FakeIntents, IntentCall};
use common::programs::{programs_status, FakePrograms, ProgramCall};
use common::ui::open_shell_options;
use gpui_kit::base::Root;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{ElementSnapshot, TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{App, AppContext as _, ElementId, Entity, Role, TestAppContext, WindowHandle};
use smithagents_app::isolation_vm::{
    BUILD_CONFIRM_TEXT, CONTAINER_LABEL, DELIVERY_NOTE, ENGINE_NOT_CHECKED_TEXT,
    ENGINE_NOT_WANTED_TEXT, ISOLATION_HELP, WORKTREE_LABEL,
};
use smithagents_app::limits_vm::{LimitField, BUDGETS_HELP, LIMITS_HELP};
use smithagents_app::model::{Action, Connection};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::{IsolationChosen, ShellState};
use smithagents_app::view_models::{SettingsSection, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use smithagents_app::views::settings::{
    cpus_item_id, isolation_option_id, limit_error_id, limit_item_id, memory_item_id,
    queue_limit_item_id, section_header_id, section_id, BUDGETS_HELP_ID, BUILD_DESCRIPTION_ID,
    BUILD_IMAGE_ID, CANCEL_BUILD_ID, CONFIRM_BUILD_ID, CPUS_ID, DELIVERY_NOTE_ID, ENGINE_CHECK_ID,
    ENGINE_ERROR_ID, ENGINE_LINE_ID, IMAGE_ERROR_ID, IMAGE_ROW_ID, ISOLATION_ERROR_ID,
    ISOLATION_GROUP_ID, ISOLATION_HELP_ID, LIMITS_CAPTION_ID, LIMITS_HELP_ID, LIMITS_NOW_ID,
    MEMORY_ID, OWN_IMAGE_ERROR_ID, OWN_IMAGE_ID, OWN_IMAGE_SAVE_ID, QUEUE_LIMIT_ERROR_ID,
    QUEUE_LIMIT_HELP, QUEUE_LIMIT_HELP_ID, QUEUE_LIMIT_ID, QUEUE_LIMIT_LABEL, QUEUE_LIMIT_LABEL_ID,
};
use smithagents_core::agent::Isolation;
use smithagents_core::intent::{AgentDefaults, IntentState, Phase};
use smithagents_core::limits::{Limits, LimitsStatus};
use smithagents_core::program::{EngineState, ImageState, ImageStatus, ProgramsStatus};

/// The design's moment: Saturday 2026-11-28, on a machine five hours behind
/// UTC.
const NOW: &str = "2026-11-28T10:04:05-05:00";

/// The design's `GET /v1/limits` example.
const EXAMPLE: &str = r#"{
  "at": "2026-11-28T15:04:05Z",
  "machine": {
    "cpu_percent": 91.3,
    "memory": {"available_bytes": 6549825126, "total_bytes": 17179869184},
    "disks": [
      {"repo_id": null, "available_bytes": 128849018880,
       "total_bytes": 494384795648},
      {"repo_id": "2b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c35",
       "available_bytes": 85899345920, "total_bytes": 1000204886016}
    ]
  },
  "usage": {
    "day": {"from": "2026-11-28T05:00:00Z", "to": "2026-11-29T05:00:00Z",
            "counted_tokens": 3200000, "input_tokens": 41000,
            "output_tokens": 310000, "cache_creation_tokens": 2849000,
            "cache_read_tokens": 61200000, "cost_usd": 41.2, "runs": 57},
    "week": {"from": "2026-11-23T05:00:00Z", "to": "2026-11-30T05:00:00Z",
             "counted_tokens": 18900000, "input_tokens": 230000,
             "output_tokens": 1870000, "cache_creation_tokens": 16800000,
             "cache_read_tokens": 402000000, "cost_usd": 212.0, "runs": 301}
  },
  "plan": [
    {"window": "five_hour", "status": "allowed_warning", "utilization": 0.82,
     "resets_at": "2026-11-28T17:40:00Z", "seen_at": "2026-11-28T14:52:00Z"}
  ],
  "holds": [
    {"kind": "cpu", "percent": 91.3, "max_percent": 85}
  ]
}"#;

fn example() -> LimitsStatus {
    serde_json::from_str(EXAMPLE).unwrap()
}

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    fake: Rc<FakeIntents>,
    home: tempfile::TempDir,
}

/// The defaults with this queue limit and every limit off.
fn queue_limit(limit: Option<u32>) -> AgentDefaults {
    AgentDefaults {
        queue_limit: limit,
        ..AgentDefaults::default()
    }
}

/// Opens the shell, connected, its clock at [`NOW`], with `defaults` loaded
/// (or none at all) and `status` loaded (or none), and the Settings pane on
/// screen.
fn open(
    cx: &mut TestAppContext,
    defaults: Option<AgentDefaults>,
    status: Option<LimitsStatus>,
) -> Opened {
    open_at(cx, defaults, status, NOW)
}

/// [`open`], with the shell's clock at `now` (RFC 3339, in the offset the
/// app shows times in).
fn open_at(
    cx: &mut TestAppContext,
    defaults: Option<AgentDefaults>,
    status: Option<LimitsStatus>,
    now: &str,
) -> Opened {
    let fake = Rc::new(FakeIntents::default());
    let home = tempfile::tempdir().unwrap();
    let mut model = model_with(vec![], vec![], vec![]);
    if let Some(defaults) = defaults {
        model.apply(Action::AgentDefaultsLoaded(defaults));
    }
    if let Some(status) = status {
        model.apply(Action::LimitsLoaded(status));
    }
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            intent_commands: Some(fake.clone()),
            app_state: Some(smithagents_app::app_state::AppStateStore::new(home.path())),
            clock: Some(fixed_clock(now)),
            ..Default::default()
        },
        // Tall enough for every section, so each limit, in the last, can be
        // clicked (the theme gallery and the Isolation group above them need
        // the room they take).
        (1200., 2700.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    Opened {
        window,
        state,
        fake,
        home,
    }
}

fn frame(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    cx.run_until_parked();
    cx.update_window(window.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
}

fn with_window<R>(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    f: impl FnOnce(&mut gpui_kit::Window, &mut gpui_kit::App) -> R,
) -> R {
    let mut out = None;
    cx.update_window(window.into(), |_, window, cx| {
        window.render_frame(cx);
        out = Some(f(window, cx));
    })
    .unwrap();
    out.unwrap()
}

fn click(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) {
    let id = id.into();
    with_window(cx, window, |window, cx| window.click(id, cx));
    frame(cx, window);
}

fn label_of(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Option<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window
            .try_find(id)
            .and_then(|element| element.value().or(element.label()).map(str::to_owned))
    })
}

fn is_shown(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| window.try_find(id).is_some())
}

fn disabled(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.find(id).disabled() == Some(true)
    })
}

/// Every control of the section: the queue limit and the six limits.
fn controls() -> Vec<ElementId> {
    std::iter::once(QUEUE_LIMIT_ID.into())
        .chain(LimitField::ALL.map(|field| field.id().into()))
        .collect()
}

/// Whether every control of the section is disabled (`true`) or enabled
/// (`false`); panics on a mix.
fn all_disabled(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    let states: Vec<(ElementId, bool)> = controls()
        .into_iter()
        .map(|id| (id.clone(), disabled(cx, window, id)))
        .collect();
    let first = states[0].1;
    assert!(
        states.iter().all(|(_, state)| *state == first),
        "some controls disabled, some not: {states:?}"
    );
    first
}

/// The open menu's entries with these ids, in this order, with each one's
/// text and whether it is checked; an id the menu lacks is left out.
fn entries(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    ids: Vec<ElementId>,
) -> Vec<(String, String, bool)> {
    with_window(cx, window, |window, _| {
        let menu = window.within("popup-menu");
        let items = menu.find_all_by_role(Role::MenuItem);
        ids.into_iter()
            .filter_map(|id| {
                let entry = menu.try_find(id.clone())?;
                let item = items
                    .iter()
                    .find(|item| entry.path().starts_with(item.path()))?;
                Some((
                    id.to_string(),
                    entry.label().unwrap_or_default().to_owned(),
                    item.checked() == Some(true),
                ))
            })
            .collect()
    })
}

/// How many entries the open menu has.
fn menu_len(cx: &mut TestAppContext, window: WindowHandle<Root>) -> usize {
    with_window(cx, window, |window, _| {
        window
            .within("popup-menu")
            .find_all_by_role(Role::MenuItem)
            .len()
    })
}

/// The queue limit's entries, in the menu's order, by element id, with
/// whether each is checked.
fn menu_entries(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<(String, bool)> {
    let ids = std::iter::once(None)
        .chain((1..=16).map(Some))
        .map(queue_limit_item_id)
        .collect();
    entries(cx, window, ids)
        .into_iter()
        .map(|(id, _, checked)| (id, checked))
        .collect()
}

fn calls(opened: &Opened) -> Vec<IntentCall> {
    opened.fake.calls.borrow().clone()
}

fn choose(cx: &mut TestAppContext, opened: &Opened, limit: Option<u32>) {
    click(cx, opened.window, QUEUE_LIMIT_ID);
    with_window(cx, opened.window, |window, cx| {
        window
            .within("popup-menu")
            .click(queue_limit_item_id(limit), cx)
    });
    frame(cx, opened.window);
}

/// Opens `field`'s menu and picks `value`.
fn choose_limit(cx: &mut TestAppContext, opened: &Opened, field: LimitField, value: Option<u64>) {
    click(cx, opened.window, field.id());
    with_window(cx, opened.window, |window, cx| {
        window
            .within("popup-menu")
            .click(limit_item_id(field, value), cx)
    });
    frame(cx, opened.window);
}

/// The daemon stores `defaults`: the change in flight is answered, and the
/// stored record reaches the model through the link.
fn store(cx: &mut TestAppContext, opened: &Opened, defaults: AgentDefaults) {
    opened.fake.answer(Ok(common::intents::intent(
        "x",
        IntentState::Draft,
        Phase::Review,
    )));
    opened.state.update(cx, |state, cx| {
        state.dispatch(Action::AgentDefaultsLoaded(defaults), cx)
    });
    frame(cx, opened.window);
}

fn set_connection(cx: &mut TestAppContext, opened: &Opened, connection: Connection) {
    opened.state.update(cx, |state, cx| {
        state.dispatch(Action::ConnectionChanged(connection), cx)
    });
    frame(cx, opened.window);
}

fn open_pane(cx: &mut TestAppContext, opened: &Opened) {
    let _ = &opened.state;
    let _ = &opened.home;
    frame(cx, opened.window);
}

#[gpui_kit::test]
fn the_section_shows_the_current_limit(cx: &mut TestAppContext) {
    for (limit, shown) in [(None, "No limit"), (Some(3), "3")] {
        let opened = open(cx, Some(queue_limit(limit)), None);
        open_pane(cx, &opened);
        let window = opened.window;
        assert_eq!(label_of(cx, window, QUEUE_LIMIT_ID).as_deref(), Some(shown));
        assert_eq!(
            label_of(cx, window, QUEUE_LIMIT_LABEL_ID).as_deref(),
            Some(QUEUE_LIMIT_LABEL)
        );
        assert_eq!(
            label_of(cx, window, QUEUE_LIMIT_HELP_ID).as_deref(),
            Some(QUEUE_LIMIT_HELP)
        );
        assert!(!disabled(cx, window, QUEUE_LIMIT_ID));
    }
}

#[gpui_kit::test]
fn the_menu_offers_no_limit_and_one_to_sixteen(cx: &mut TestAppContext) {
    let opened = open(cx, Some(queue_limit(Some(3))), None);
    click(cx, opened.window, QUEUE_LIMIT_ID);
    let entries = menu_entries(cx, opened.window);
    assert_eq!(entries.len(), 17);
    let expected: Vec<(String, bool)> = std::iter::once(("queue-limit-none".to_owned(), false))
        .chain((1..=16).map(|n| (format!("queue-limit-{n}"), n == 3)))
        .collect();
    assert_eq!(entries, expected);
}

#[gpui_kit::test]
fn choosing_a_number_puts_it(cx: &mut TestAppContext) {
    let opened = open(cx, Some(queue_limit(None)), None);
    let window = opened.window;
    choose(cx, &opened, Some(4));
    assert_eq!(
        calls(&opened),
        [IntentCall::SetDefaults(queue_limit(Some(4)))]
    );
    assert_eq!(
        label_of(cx, window, QUEUE_LIMIT_ID).as_deref(),
        Some("No limit")
    );
    assert!(
        disabled(cx, window, QUEUE_LIMIT_ID),
        "disabled until the answer"
    );

    // The daemon's answer reaches the model through the link.
    store(cx, &opened, queue_limit(Some(4)));
    assert_eq!(label_of(cx, window, QUEUE_LIMIT_ID).as_deref(), Some("4"));
    assert!(!disabled(cx, window, QUEUE_LIMIT_ID));
    assert_eq!(calls(&opened).len(), 1, "one request per press");
}

#[gpui_kit::test]
fn choosing_no_limit_puts_null(cx: &mut TestAppContext) {
    let opened = open(cx, Some(queue_limit(Some(5))), None);
    choose(cx, &opened, None);
    assert_eq!(calls(&opened), [IntentCall::SetDefaults(queue_limit(None))]);
}

#[gpui_kit::test]
fn choosing_a_queue_limit_keeps_the_limits(cx: &mut TestAppContext) {
    // The record is replaced whole, so a change sends the limits the model
    // has: sending none would turn every limit off.
    let limits = Limits {
        memory_min_free_gb: Some(8),
        tokens_per_day: Some(5_000_000),
        hold_on_plan_limit: true,
        ..Limits::default()
    };
    let opened = open(
        cx,
        Some(AgentDefaults {
            queue_limit: None,
            limits: limits.clone(),
            ..AgentDefaults::default()
        }),
        None,
    );
    choose(cx, &opened, Some(4));
    assert_eq!(
        calls(&opened),
        [IntentCall::SetDefaults(AgentDefaults {
            queue_limit: Some(4),
            limits,
            ..AgentDefaults::default()
        })]
    );
}

#[gpui_kit::test]
fn a_failure_is_shown_under_the_control(cx: &mut TestAppContext) {
    let opened = open(cx, Some(queue_limit(None)), None);
    let window = opened.window;
    opened.fake.queue(Err(FakeIntents::api_error(
        400,
        "invalid",
        "queue limit must be at most 64",
    )));
    choose(cx, &opened, Some(16));
    assert_eq!(
        label_of(cx, window, QUEUE_LIMIT_ERROR_ID).as_deref(),
        Some("Queue limit must be at most 64")
    );
    with_window(cx, window, |window, _| {
        assert_eq!(window.find(QUEUE_LIMIT_ERROR_ID).role(), Some(Role::Status));
    });
    assert!(!disabled(cx, window, QUEUE_LIMIT_ID));
    assert_eq!(
        label_of(cx, window, QUEUE_LIMIT_ID).as_deref(),
        Some("No limit")
    );
}

#[gpui_kit::test]
fn nothing_can_be_chosen_before_the_defaults_load(cx: &mut TestAppContext) {
    let opened = open(cx, None, None);
    let window = opened.window;
    assert!(all_disabled(cx, window));
    assert_eq!(
        label_of(cx, window, QUEUE_LIMIT_HELP_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    // A limit that is not known yet never reads as off, and the Limits
    // section says why, as Agent defaults does.
    for field in LimitField::ALL {
        assert_eq!(
            label_of(cx, window, field.id()).as_deref(),
            Some("Unavailable"),
            "{field:?}"
        );
    }
    assert_eq!(
        label_of(cx, window, LIMITS_HELP_ID).as_deref(),
        Some(NOT_CONNECTED_TEXT)
    );
    assert_eq!(
        label_of(cx, window, BUDGETS_HELP_ID).as_deref(),
        Some(BUDGETS_HELP)
    );
    for id in controls() {
        click(cx, window, id);
        with_window(cx, window, |window, _| {
            assert!(window.try_find("popup-menu").is_none());
        });
    }
    assert!(calls(&opened).is_empty());
}

#[gpui_kit::test]
fn a_larger_stored_limit_is_shown_as_is(cx: &mut TestAppContext) {
    let opened = open(cx, Some(queue_limit(Some(40))), None);
    let window = opened.window;
    assert_eq!(label_of(cx, window, QUEUE_LIMIT_ID).as_deref(), Some("40"));
    click(cx, window, QUEUE_LIMIT_ID);
    let entries = menu_entries(cx, window);
    assert_eq!(entries.len(), 17);
    assert!(entries.iter().all(|(_, checked)| !checked));
}

#[gpui_kit::test]
fn the_section_collapses_and_is_remembered(cx: &mut TestAppContext) {
    let opened = open(cx, Some(queue_limit(Some(2))), None);
    let window = opened.window;
    click(
        cx,
        window,
        section_header_id(SettingsSection::AgentDefaults),
    );
    with_window(cx, window, |window, _| {
        assert!(window.try_find(QUEUE_LIMIT_ID).is_none());
        assert_eq!(
            window
                .find(section_header_id(SettingsSection::AgentDefaults))
                .expanded(),
            Some(false)
        );
        // The limits are another section, still open.
        assert!(window.try_find(LimitField::Cpu.id()).is_some());
    });
    assert_eq!(
        collapsed_sections(&opened),
        serde_json::json!(["agent_defaults"])
    );
}

/// The sections `app-state.json` remembers as collapsed.
fn collapsed_sections(opened: &Opened) -> serde_json::Value {
    let json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(opened.home.path().join("app-state.json")).unwrap(),
    )
    .unwrap();
    json["collapsed_settings_sections"].clone()
}

#[gpui_kit::test]
fn the_limits_are_a_section_of_their_own_after_source_repositories(cx: &mut TestAppContext) {
    let opened = open(cx, Some(queue_limit(None)), Some(example()));
    with_window(cx, opened.window, |window, _| {
        let limits = window.find(section_id(SettingsSection::Limits));
        assert_eq!(limits.role(), Some(Role::Group));
        assert_eq!(limits.label(), Some("Limits"));
        let defaults = window.find(section_id(SettingsSection::AgentDefaults));
        let repositories = window.find(section_id(SettingsSection::Repositories));
        assert!(repositories.bounds().origin.y < limits.bounds().origin.y);
        let inside = |id: ElementId, section: &ElementSnapshot| {
            window.find(id).path().starts_with(section.path())
        };
        for id in [
            LIMITS_CAPTION_ID,
            LIMITS_HELP_ID,
            BUDGETS_HELP_ID,
            LIMITS_NOW_ID,
        ]
        .map(ElementId::from)
        .into_iter()
        .chain(LimitField::ALL.map(|field| field.id().into()))
        {
            assert!(inside(id.clone(), &limits), "{id:?} is in Limits");
            assert!(
                !inside(id.clone(), &defaults),
                "{id:?} is not in Agent defaults"
            );
        }
        assert!(inside(QUEUE_LIMIT_ID.into(), &defaults));
        assert!(!inside(QUEUE_LIMIT_ID.into(), &limits));
    });
}

#[gpui_kit::test]
fn the_limits_section_collapses_and_is_remembered(cx: &mut TestAppContext) {
    let opened = open(cx, Some(queue_limit(Some(2))), Some(example()));
    let window = opened.window;
    click(cx, window, section_header_id(SettingsSection::Limits));
    with_window(cx, window, |window, _| {
        for id in [LIMITS_CAPTION_ID, LIMITS_NOW_ID]
            .map(ElementId::from)
            .into_iter()
            .chain(LimitField::ALL.map(|field| field.id().into()))
        {
            assert!(window.try_find(id.clone()).is_none(), "{id:?}");
        }
        assert_eq!(
            window
                .find(section_header_id(SettingsSection::Limits))
                .expanded(),
            Some(false)
        );
        assert!(window.try_find(QUEUE_LIMIT_ID).is_some());
    });
    assert_eq!(collapsed_sections(&opened), serde_json::json!(["limits"]));
}

#[gpui_kit::test]
fn one_change_is_in_flight_for_the_record_across_both_sections(cx: &mut TestAppContext) {
    let opened = open(cx, Some(queue_limit(None)), None);
    let window = opened.window;

    // The queue limit's change in flight disables the six limits too.
    choose(cx, &opened, Some(4));
    assert!(all_disabled(cx, window), "every limit waits too");
    click(cx, window, LimitField::Cpu.id());
    with_window(cx, window, |window, _| {
        assert!(window.try_find("popup-menu").is_none());
    });
    assert_eq!(calls(&opened).len(), 1);
    store(cx, &opened, queue_limit(Some(4)));
    assert!(!all_disabled(cx, window));

    // A limit's change in flight disables the queue limit.
    choose_limit(cx, &opened, LimitField::Cpu, Some(80));
    assert!(all_disabled(cx, window), "the queue limit waits too");
    click(cx, window, QUEUE_LIMIT_ID);
    with_window(cx, window, |window, _| {
        assert!(window.try_find("popup-menu").is_none());
    });
    let sent = AgentDefaults {
        queue_limit: Some(4),
        limits: Limits {
            cpu_max_percent: Some(80),
            ..Limits::default()
        },
        ..AgentDefaults::default()
    };
    assert_eq!(calls(&opened)[1..], [IntentCall::SetDefaults(sent.clone())]);
    store(cx, &opened, sent);
    assert!(!all_disabled(cx, window));
    assert_eq!(calls(&opened).len(), 2);
}

#[gpui_kit::test]
fn the_limits_are_off_with_the_designs_captions_and_help(cx: &mut TestAppContext) {
    let opened = open(cx, Some(queue_limit(None)), None);
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, LIMITS_CAPTION_ID).as_deref(),
        Some("Hold the queue while")
    );
    for field in LimitField::ALL {
        assert_eq!(
            label_of(cx, window, field.id()).as_deref(),
            Some("Off"),
            "{field:?}"
        );
        // The control is in a group its caption names.
        with_window(cx, window, |window, _| {
            let group = window.find_by_label(field.label());
            assert_eq!(group.role(), Some(Role::Group), "{field:?}");
            assert!(window.find(field.id()).path().starts_with(group.path()));
        });
        assert!(!is_shown(cx, window, limit_error_id(field)));
    }
    assert!(!all_disabled(cx, window));
    assert_eq!(
        label_of(cx, window, LIMITS_HELP_ID).as_deref(),
        Some(LIMITS_HELP)
    );
    assert_eq!(
        label_of(cx, window, BUDGETS_HELP_ID).as_deref(),
        Some(BUDGETS_HELP)
    );
    // No status yet: no `Now` block.
    assert!(!is_shown(cx, window, LIMITS_NOW_ID));

    click(cx, window, LimitField::Cpu.id());
    let ids = [
        "limit-cpu-off",
        "limit-cpu-50",
        "limit-cpu-60",
        "limit-cpu-70",
        "limit-cpu-80",
        "limit-cpu-90",
        "limit-cpu-95",
    ];
    assert_eq!(menu_len(cx, window), ids.len());
    assert_eq!(
        entries(cx, window, ids.map(ElementId::from).to_vec()),
        [
            ("limit-cpu-off", "Off", true),
            ("limit-cpu-50", "50%", false),
            ("limit-cpu-60", "60%", false),
            ("limit-cpu-70", "70%", false),
            ("limit-cpu-80", "80%", false),
            ("limit-cpu-90", "90%", false),
            ("limit-cpu-95", "95%", false),
        ]
        .map(|(id, text, checked)| (id.to_owned(), text.to_owned(), checked))
    );
    with_window(cx, window, |window, cx| window.press("escape", cx));
    frame(cx, window);

    click(cx, window, LimitField::Plan.id());
    assert_eq!(menu_len(cx, window), 2);
    assert_eq!(
        entries(
            cx,
            window,
            vec!["limit-plan-off".into(), "limit-plan-on".into()]
        ),
        [
            ("limit-plan-off".to_owned(), "Off".to_owned(), true),
            ("limit-plan-on".to_owned(), "On".to_owned(), false),
        ]
    );
}

#[gpui_kit::test]
fn a_stored_value_not_offered_shows_as_it_is(cx: &mut TestAppContext) {
    let defaults = AgentDefaults {
        queue_limit: None,
        limits: Limits {
            cpu_max_percent: Some(85),
            tokens_per_week: Some(50_000_000),
            ..Limits::default()
        },
        ..AgentDefaults::default()
    };
    let opened = open(cx, Some(defaults), None);
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, LimitField::Cpu.id()).as_deref(),
        Some("85%")
    );
    click(cx, window, LimitField::Cpu.id());
    let ids: Vec<ElementId> = std::iter::once(None)
        .chain([50, 60, 70, 80, 90, 95].map(Some))
        .map(|value| limit_item_id(LimitField::Cpu, value))
        .collect();
    let shown = entries(cx, window, ids);
    assert_eq!(shown.len(), 7);
    assert!(shown.iter().all(|(_, _, checked)| !checked), "{shown:?}");
    with_window(cx, window, |window, cx| window.press("escape", cx));
    frame(cx, window);

    // An offered value is checked in its menu.
    assert_eq!(
        label_of(cx, window, LimitField::TokensWeek.id()).as_deref(),
        Some("50M")
    );
    click(cx, window, LimitField::TokensWeek.id());
    let checked: Vec<String> = entries(
        cx,
        window,
        [None, Some(5_000_000), Some(50_000_000)]
            .map(|value| limit_item_id(LimitField::TokensWeek, value))
            .to_vec(),
    )
    .into_iter()
    .filter(|(_, _, checked)| *checked)
    .map(|(id, _, _)| id)
    .collect();
    assert_eq!(checked, ["limit-tokens-week-50000000"]);
}

#[gpui_kit::test]
fn choosing_a_limit_sends_the_whole_record_with_one_value_changed(cx: &mut TestAppContext) {
    let stored = AgentDefaults {
        queue_limit: Some(3),
        limits: Limits {
            memory_min_free_gb: Some(8),
            tokens_per_week: Some(50_000_000),
            ..Limits::default()
        },
        ..AgentDefaults::default()
    };
    let opened = open(cx, Some(stored.clone()), None);
    let window = opened.window;

    choose_limit(cx, &opened, LimitField::Cpu, Some(80));
    let sent = AgentDefaults {
        queue_limit: Some(3),
        limits: Limits {
            cpu_max_percent: Some(80),
            memory_min_free_gb: Some(8),
            tokens_per_week: Some(50_000_000),
            ..Limits::default()
        },
        ..AgentDefaults::default()
    };
    assert_eq!(calls(&opened), [IntentCall::SetDefaults(sent.clone())]);
    // Nothing changes until the daemon answers, and nothing else can be
    // chosen meanwhile.
    assert_eq!(
        label_of(cx, window, LimitField::Cpu.id()).as_deref(),
        Some("Off")
    );
    assert!(
        all_disabled(cx, window),
        "every control waits for the answer"
    );
    click(cx, window, LimitField::Disk.id());
    with_window(cx, window, |window, _| {
        assert!(window.try_find("popup-menu").is_none());
    });
    assert_eq!(
        calls(&opened).len(),
        1,
        "a choice in flight sends nothing more"
    );

    store(cx, &opened, sent.clone());
    assert_eq!(
        label_of(cx, window, LimitField::Cpu.id()).as_deref(),
        Some("80%")
    );
    assert!(!all_disabled(cx, window));

    // The plan's switch, then a limit turned off: each time the record the
    // model has, with the one value changed.
    choose_limit(cx, &opened, LimitField::Plan, Some(1));
    let plan_on = AgentDefaults {
        limits: Limits {
            hold_on_plan_limit: true,
            ..sent.limits.clone()
        },
        ..sent.clone()
    };
    assert_eq!(calls(&opened)[1], IntentCall::SetDefaults(plan_on.clone()));
    store(cx, &opened, plan_on.clone());
    assert_eq!(
        label_of(cx, window, LimitField::Plan.id()).as_deref(),
        Some("On")
    );

    choose_limit(cx, &opened, LimitField::Memory, None);
    let memory_off = AgentDefaults {
        limits: Limits {
            memory_min_free_gb: None,
            ..plan_on.limits.clone()
        },
        ..plan_on.clone()
    };
    assert_eq!(
        calls(&opened)[2],
        IntentCall::SetDefaults(memory_off.clone())
    );
    store(cx, &opened, memory_off);
    assert_eq!(
        label_of(cx, window, LimitField::Memory.id()).as_deref(),
        Some("Off")
    );
    assert_eq!(calls(&opened).len(), 3);
    assert_eq!(
        label_of(cx, window, QUEUE_LIMIT_ID).as_deref(),
        Some("3"),
        "the queue limit is kept"
    );
}

#[gpui_kit::test]
fn a_refused_limit_says_why_under_its_own_control(cx: &mut TestAppContext) {
    let opened = open(cx, Some(queue_limit(None)), None);
    let window = opened.window;
    opened.fake.queue(Err(FakeIntents::api_error(
        400,
        "invalid",
        "cpu_max_percent must be 10 to 99 (0 or null turns it off)",
    )));
    choose_limit(cx, &opened, LimitField::Cpu, Some(50));
    assert_eq!(
        label_of(cx, window, limit_error_id(LimitField::Cpu)).as_deref(),
        Some("Cpu_max_percent must be 10 to 99 (0 or null turns it off)")
    );
    with_window(cx, window, |window, _| {
        assert_eq!(
            window.find(limit_error_id(LimitField::Cpu)).role(),
            Some(Role::Status)
        );
    });
    assert!(!is_shown(cx, window, QUEUE_LIMIT_ERROR_ID));
    for field in LimitField::ALL.into_iter().skip(1) {
        assert!(!is_shown(cx, window, limit_error_id(field)), "{field:?}");
    }
    assert_eq!(
        label_of(cx, window, LimitField::Cpu.id()).as_deref(),
        Some("Off")
    );
    assert!(!all_disabled(cx, window));

    // The next refusal shows under its own control, and the last one goes.
    opened.fake.queue(Err(FakeIntents::api_error(
        400,
        "invalid",
        "queue limit must be at most 64",
    )));
    choose(cx, &opened, Some(16));
    assert_eq!(
        label_of(cx, window, QUEUE_LIMIT_ERROR_ID).as_deref(),
        Some("Queue limit must be at most 64")
    );
    assert!(!is_shown(cx, window, limit_error_id(LimitField::Cpu)));
}

#[gpui_kit::test]
fn a_limit_change_given_up_says_so_under_its_own_control(cx: &mut TestAppContext) {
    let opened = open(cx, Some(queue_limit(None)), None);
    let window = opened.window;
    opened.state.update(cx, |state, _| {
        state.set_command_timeout(Duration::from_secs(5))
    });

    // No answer within the command timeout.
    choose_limit(cx, &opened, LimitField::Disk, Some(10));
    cx.executor().advance_clock(Duration::from_secs(6));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, limit_error_id(LimitField::Disk)).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    assert!(!all_disabled(cx, window));

    // The connection drops while a change waits.
    choose_limit(cx, &opened, LimitField::TokensDay, Some(5_000_000));
    assert!(!is_shown(cx, window, limit_error_id(LimitField::Disk)));
    set_connection(cx, &opened, Connection::Reconnecting);
    assert_eq!(
        label_of(cx, window, limit_error_id(LimitField::TokensDay)).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    assert!(!all_disabled(cx, window));
    assert_eq!(calls(&opened).len(), 2);
}

/// The `Now` block's lines, by element id, as drawn.
fn now_block(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<(String, String)> {
    let ids = [
        "limits-now-cpu",
        "limits-now-memory",
        "limits-now-disk",
        "limits-now-day",
        "limits-now-week",
        "limits-now-plan",
        "limits-now-plan-five_hour",
    ];
    ids.into_iter()
        .filter_map(|id| Some((id.to_owned(), label_of(cx, window, id)?)))
        .collect()
}

fn lines(lines: &[(&str, &str)]) -> Vec<(String, String)> {
    lines
        .iter()
        .map(|(id, text)| ((*id).to_owned(), (*text).to_owned()))
        .collect()
}

#[gpui_kit::test]
fn the_now_block_draws_the_status_while_connected(cx: &mut TestAppContext) {
    let defaults = AgentDefaults {
        queue_limit: None,
        limits: Limits {
            tokens_per_day: Some(5_000_000),
            ..Limits::default()
        },
        ..AgentDefaults::default()
    };
    let opened = open(cx, Some(defaults.clone()), Some(example()));
    let window = opened.window;
    with_window(cx, window, |window, _| {
        let block = window.find(LIMITS_NOW_ID);
        assert_eq!(block.role(), Some(Role::Group));
        assert_eq!(block.label(), Some("Now"));
    });
    let expected = lines(&[
        ("limits-now-cpu", "CPU 91% over the last minute"),
        ("limits-now-memory", "Memory 6.1 GB free of 16 GB"),
        ("limits-now-disk", "Disk 80 GB free"),
        (
            "limits-now-day",
            "Today: 3.2M of 5M tokens, est. $41.20, 57 runs",
        ),
        (
            "limits-now-week",
            "This week: 18.9M tokens, est. $212.00, 301 runs",
        ),
        (
            "limits-now-plan-five_hour",
            "5-hour window: 82% used, resets at 12:40 PM, read 12m ago",
        ),
    ]);
    assert_eq!(now_block(cx, window), expected);
    // Each line is a label in the block.
    with_window(cx, window, |window, _| {
        let block = window.find(LIMITS_NOW_ID);
        for (id, _) in &expected {
            let line = window.find(ElementId::Name(id.clone().into()));
            assert_eq!(line.role(), Some(Role::Label), "{id}");
            assert!(line.path().starts_with(block.path()), "{id}");
        }
    });

    // Not connected: the block goes, the controls stay.
    set_connection(cx, &opened, Connection::Reconnecting);
    assert!(!is_shown(cx, window, LIMITS_NOW_ID));
    assert!(now_block(cx, window).is_empty());
    assert_eq!(
        label_of(cx, window, LimitField::TokensDay.id()).as_deref(),
        Some("5M")
    );
    // Connected again, the status the model kept is drawn.
    set_connection(cx, &opened, Connection::Connected);
    assert_eq!(now_block(cx, window), expected);

    // A plan with no reading yet says so.
    let mut unread = example();
    unread.plan.clear();
    opened.state.update(cx, |state, cx| {
        state.dispatch(Action::LimitsLoaded(unread), cx)
    });
    frame(cx, window);
    assert_eq!(
        now_block(cx, window).last(),
        Some(&(
            "limits-now-plan".to_owned(),
            "Plan usage: not known yet. The agent reports it with each turn.".to_owned()
        ))
    );
}

#[gpui_kit::test]
fn the_now_block_reads_times_in_the_apps_zone(cx: &mut TestAppContext) {
    // The design's instant on a clock five hours and 45 minutes ahead of
    // UTC: the plan's reset at 17:40 UTC is 11:25 PM there, whatever zone
    // the machine running the test is in.
    let opened = open_at(
        cx,
        Some(queue_limit(None)),
        Some(example()),
        "2026-11-28T20:49:05+05:45",
    );
    assert_eq!(
        label_of(cx, opened.window, "limits-now-plan-five_hour").as_deref(),
        Some("5-hour window: 82% used, resets at 11:25 PM, read 12m ago")
    );
}

/// The defaults with `isolation` the default and nothing else changed.
fn isolated(isolation: Isolation) -> AgentDefaults {
    let mut defaults = AgentDefaults::default();
    defaults.isolation.default = isolation;
    defaults
}

/// The programs status with the engine in `state` (version 27.3.1 when ready),
/// its `sentence`, and SmithAgents' image in `image`.
fn engine(state: EngineState, sentence: Option<&str>, image: Option<ImageState>) -> ProgramsStatus {
    let mut status = programs_status(state);
    status.container_engine.version = (state == EngineState::Ready).then(|| "27.3.1".to_owned());
    status.container_engine.sentence = sentence.map(Into::into);
    status.container_engine.image = image.map(|state| ImageStatus {
        name: "smithagents-agent:1".into(),
        state,
        sentence: None,
    });
    status
}

/// `open_at`'s shell at `NOW`, with `defaults` and `programs` (or none) loaded
/// and `FakePrograms` for its program commands.
fn open_isolation(
    cx: &mut TestAppContext,
    defaults: AgentDefaults,
    programs: Option<ProgramsStatus>,
) -> (Opened, Rc<FakePrograms>) {
    open_isolation_with(cx, defaults, programs, None)
}

/// [`open_isolation`], the shell given `isolation_chosen` as the app root
/// gives it.
fn open_isolation_with(
    cx: &mut TestAppContext,
    defaults: AgentDefaults,
    programs: Option<ProgramsStatus>,
    isolation_chosen: Option<IsolationChosen>,
) -> (Opened, Rc<FakePrograms>) {
    let fake = Rc::new(FakeIntents::default());
    let fake_programs = Rc::new(FakePrograms::default());
    let home = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch home: {e}"));
    let mut model = model_with(vec![], vec![], vec![]);
    model.apply(Action::AgentDefaultsLoaded(defaults));
    if let Some(status) = programs {
        model.apply(Action::ProgramsLoaded(status));
    }
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            intent_commands: Some(fake.clone()),
            program_commands: Some(fake_programs.clone()),
            isolation_chosen,
            app_state: Some(smithagents_app::app_state::AppStateStore::new(home.path())),
            clock: Some(fixed_clock(NOW)),
            ..Default::default()
        },
        (1200., 2600.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    (
        Opened {
            window,
            state,
            fake,
            home,
        },
        fake_programs,
    )
}

/// Whether the option labelled `label` of the radio group `group` is chosen.
fn checked(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    group: &'static str,
    label: &str,
) -> bool {
    with_window(cx, window, |window, _| {
        window.within(group).find_by_label(label).checked() == Some(true)
    })
}

/// Clicks the field `id`, which gives it the focus, and types `typed`.
fn type_into(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
    typed: &str,
) {
    let id = id.into();
    with_window(cx, window, |window, cx| {
        window.click(id, cx);
        window.input(typed, cx);
    });
    frame(cx, window);
}

/// Opens the menu `menu` and picks `item`, as `choose_limit` does.
fn pick(cx: &mut TestAppContext, window: WindowHandle<Root>, menu: &'static str, item: ElementId) {
    click(cx, window, menu);
    with_window(cx, window, |window, cx| {
        window.within("popup-menu").click(item, cx)
    });
    frame(cx, window);
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

#[gpui_kit::test]
fn the_isolation_group_shows_worktree_first_with_the_design_s_help(cx: &mut TestAppContext) {
    let (opened, _programs) = open_isolation(
        cx,
        AgentDefaults::default(),
        Some(programs_status(EngineState::Unknown)),
    );
    let window = opened.window;
    assert!(checked(cx, window, ISOLATION_GROUP_ID, WORKTREE_LABEL));
    assert!(!checked(cx, window, ISOLATION_GROUP_ID, CONTAINER_LABEL));
    assert_eq!(
        label_of(cx, window, ISOLATION_HELP_ID).as_deref(),
        Some(ISOLATION_HELP)
    );
    assert_eq!(
        label_of(cx, window, DELIVERY_NOTE_ID).as_deref(),
        Some(DELIVERY_NOTE)
    );
    assert_eq!(label_of(cx, window, MEMORY_ID).as_deref(), Some("4096 MB"));
    assert_eq!(label_of(cx, window, CPUS_ID).as_deref(), Some("2 CPUs"));
    assert_eq!(
        label_of(cx, window, ENGINE_LINE_ID).as_deref(),
        Some(ENGINE_NOT_WANTED_TEXT)
    );
    assert!(
        !is_shown(cx, window, ENGINE_CHECK_ID),
        "nothing wants Docker: no Check"
    );
    assert!(!is_shown(cx, window, IMAGE_ROW_ID));
}

#[gpui_kit::test]
fn choosing_container_saves_the_whole_record_with_it(cx: &mut TestAppContext) {
    let mut stored = AgentDefaults {
        queue_limit: Some(3),
        ..AgentDefaults::default()
    };
    stored.limits.memory_min_free_gb = Some(8);
    stored.isolation.container.memory_mb = 8192;
    let (opened, _programs) = open_isolation(cx, stored.clone(), None);
    click(cx, opened.window, isolation_option_id(Isolation::Container));
    let mut sent = stored;
    sent.isolation.default = Isolation::Container;
    assert_eq!(calls(&opened), [IntentCall::SetDefaults(sent)]);
}

#[gpui_kit::test]
fn a_refused_isolation_says_why_under_the_radio(cx: &mut TestAppContext) {
    let (opened, _programs) = open_isolation(cx, AgentDefaults::default(), None);
    let window = opened.window;
    opened.fake.queue(Err(FakeIntents::api_error(
        400,
        "invalid_isolation_settings",
        "the isolation settings are not valid",
    )));
    click(cx, window, isolation_option_id(Isolation::Container));
    assert_eq!(
        label_of(cx, window, ISOLATION_ERROR_ID).as_deref(),
        Some("The isolation settings are not valid")
    );
    assert!(
        checked(cx, window, ISOLATION_GROUP_ID, WORKTREE_LABEL),
        "the stored choice stays"
    );
}

#[gpui_kit::test]
fn check_asks_the_daemon_and_its_error_shows_under_the_line(cx: &mut TestAppContext) {
    let (opened, programs) = open_isolation(
        cx,
        isolated(Isolation::Container),
        Some(programs_status(EngineState::Unknown)),
    );
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, ENGINE_LINE_ID).as_deref(),
        Some(ENGINE_NOT_CHECKED_TEXT)
    );
    programs.queue(Err(FakeIntents::api_error(
        503,
        "programs_unavailable",
        "the programs' status cannot be read on this runtime",
    )));
    click(cx, window, ENGINE_CHECK_ID);
    assert_eq!(*programs.calls.borrow(), [ProgramCall::Check]);
    assert_eq!(
        label_of(cx, window, ENGINE_ERROR_ID).as_deref(),
        Some("The programs' status cannot be read on this runtime")
    );
    // An answer reaches the view as the link sends it.
    dispatch(
        cx,
        &opened,
        Action::ProgramsLoaded(engine(EngineState::Ready, None, Some(ImageState::Present))),
    );
    assert_eq!(
        label_of(cx, window, ENGINE_LINE_ID).as_deref(),
        Some("Docker 27.3.1 is ready.")
    );
    assert_eq!(
        label_of(cx, window, IMAGE_ROW_ID).as_deref(),
        Some("smithagents-agent:1 is built.")
    );
    assert!(!is_shown(cx, window, BUILD_IMAGE_ID));
}

#[gpui_kit::test]
fn build_image_asks_first_and_cancel_builds_nothing(cx: &mut TestAppContext) {
    let (opened, programs) = open_isolation(
        cx,
        isolated(Isolation::Container),
        Some(engine(EngineState::Ready, None, Some(ImageState::Missing))),
    );
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, IMAGE_ROW_ID).as_deref(),
        Some("smithagents-agent:1 is not built yet.")
    );
    click(cx, window, BUILD_IMAGE_ID);
    with_window(cx, window, |window, cx| {
        assert!(window.has_active_dialog(cx), "a question first");
        assert_eq!(
            window.find(BUILD_DESCRIPTION_ID).value(),
            Some(BUILD_CONFIRM_TEXT)
        );
        assert_eq!(
            window.find(CANCEL_BUILD_ID).focused(),
            Some(true),
            "Cancel is the default"
        );
        window.press("enter", cx);
    });
    frame(cx, window);
    with_window(cx, window, |window, cx| {
        assert!(
            !window.has_active_dialog(cx),
            "Enter dismisses the question"
        );
    });
    click(cx, window, BUILD_IMAGE_ID);
    click(cx, window, CANCEL_BUILD_ID);
    assert!(
        programs.calls.borrow().is_empty(),
        "Enter and Cancel build nothing"
    );
    click(cx, window, BUILD_IMAGE_ID);
    click(cx, window, CONFIRM_BUILD_ID);
    assert_eq!(*programs.calls.borrow(), [ProgramCall::Build]);
    dispatch(
        cx,
        &opened,
        Action::ProgramsLoaded(engine(EngineState::Ready, None, Some(ImageState::Building))),
    );
    assert_eq!(
        label_of(cx, window, IMAGE_ROW_ID).as_deref(),
        Some("Building smithagents-agent:1…")
    );
    assert!(!is_shown(cx, window, BUILD_IMAGE_ID));
}

#[gpui_kit::test]
fn docker_not_running_shows_its_sentence_and_no_image_row(cx: &mut TestAppContext) {
    let sentence = "Docker is installed but not running. Start it, then press Check.";
    let (opened, _programs) = open_isolation(
        cx,
        isolated(Isolation::Container),
        Some(engine(EngineState::NotRunning, Some(sentence), None)),
    );
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, ENGINE_LINE_ID).as_deref(),
        Some(sentence)
    );
    assert!(is_shown(cx, window, ENGINE_CHECK_ID));
    assert!(!is_shown(cx, window, IMAGE_ROW_ID));
    assert!(!is_shown(cx, window, BUILD_IMAGE_ID));
}

/// A Check found the engine ready and the image missing; the owner then chooses
/// Worktree. The held answer is stale once nothing wants the engine: no Check,
/// no image row and no Build image, until Container is chosen again.
#[gpui_kit::test]
fn a_stale_ready_engine_is_hidden_after_worktree_is_chosen_and_back_with_container(
    cx: &mut TestAppContext,
) {
    let (opened, _programs) = open_isolation(
        cx,
        isolated(Isolation::Container),
        Some(engine(EngineState::Ready, None, Some(ImageState::Missing))),
    );
    let window = opened.window;
    assert!(is_shown(cx, window, ENGINE_CHECK_ID));
    assert!(is_shown(cx, window, BUILD_IMAGE_ID));
    let loaded = |isolation| Action::AgentDefaultsLoaded(isolated(isolation));
    dispatch(cx, &opened, loaded(Isolation::Worktree));
    assert_eq!(
        label_of(cx, window, ENGINE_LINE_ID).as_deref(),
        Some(ENGINE_NOT_WANTED_TEXT)
    );
    assert!(!is_shown(cx, window, ENGINE_CHECK_ID));
    assert!(!is_shown(cx, window, IMAGE_ROW_ID));
    assert!(!is_shown(cx, window, BUILD_IMAGE_ID));
    dispatch(cx, &opened, loaded(Isolation::Container));
    assert_eq!(
        label_of(cx, window, ENGINE_LINE_ID).as_deref(),
        Some("Docker 27.3.1 is ready.")
    );
    assert!(is_shown(cx, window, ENGINE_CHECK_ID));
    assert_eq!(
        label_of(cx, window, IMAGE_ROW_ID).as_deref(),
        Some("smithagents-agent:1 is not built yet.")
    );
    assert!(is_shown(cx, window, BUILD_IMAGE_ID));
}

#[gpui_kit::test]
fn the_own_image_field_saves_a_name_and_empty_clears_it(cx: &mut TestAppContext) {
    let (opened, _programs) = open_isolation(cx, isolated(Isolation::Container), None);
    let window = opened.window;
    type_into(cx, window, OWN_IMAGE_ID, "  octo/agent:2 ");
    click(cx, window, OWN_IMAGE_SAVE_ID);
    let mut named = isolated(Isolation::Container);
    named.isolation.container.image = Some("octo/agent:2".into());
    assert_eq!(calls(&opened), [IntentCall::SetDefaults(named.clone())]);
    store(cx, &opened, named);
    with_window(cx, window, |window, cx| {
        window.click(OWN_IMAGE_ID, cx);
        window.press("cmd-a", cx);
        window.press("backspace", cx);
    });
    frame(cx, window);
    click(cx, window, OWN_IMAGE_SAVE_ID);
    assert_eq!(
        calls(&opened)[1],
        IntentCall::SetDefaults(isolated(Isolation::Container)),
        "an empty field is the built image"
    );
}

#[gpui_kit::test]
fn a_refused_image_name_says_why_under_the_field(cx: &mut TestAppContext) {
    let (opened, _programs) = open_isolation(cx, isolated(Isolation::Container), None);
    let window = opened.window;
    opened.fake.queue(Err(FakeIntents::api_error(
        400,
        "invalid_isolation_settings",
        "the image name is not one Docker accepts",
    )));
    type_into(cx, window, OWN_IMAGE_ID, "Octo Agent");
    click(cx, window, OWN_IMAGE_SAVE_ID);
    assert_eq!(
        label_of(cx, window, OWN_IMAGE_ERROR_ID).as_deref(),
        Some("The image name is not one Docker accepts")
    );
}

#[gpui_kit::test]
fn memory_and_cpus_are_menus_that_save_the_record_one_change_at_a_time(cx: &mut TestAppContext) {
    let (opened, _programs) = open_isolation(cx, isolated(Isolation::Container), None);
    let window = opened.window;
    pick(cx, window, MEMORY_ID, memory_item_id(8192));
    let mut more = isolated(Isolation::Container);
    more.isolation.container.memory_mb = 8192;
    assert_eq!(calls(&opened), [IntentCall::SetDefaults(more.clone())]);
    assert!(disabled(cx, window, CPUS_ID), "one change at a time");
    store(cx, &opened, more.clone());
    assert_eq!(label_of(cx, window, MEMORY_ID).as_deref(), Some("8192 MB"));
    pick(cx, window, CPUS_ID, cpus_item_id(4.0));
    let mut faster = more;
    faster.isolation.container.cpus = 4.0;
    assert_eq!(calls(&opened)[1], IntentCall::SetDefaults(faster));
}

#[gpui_kit::test]
fn the_isolation_controls_are_unavailable_until_the_defaults_load(cx: &mut TestAppContext) {
    let opened = open(cx, None, None);
    let window = opened.window;
    for menu in [MEMORY_ID, CPUS_ID] {
        assert_eq!(
            label_of(cx, window, menu).as_deref(),
            Some("Unavailable"),
            "{menu}"
        );
        assert!(disabled(cx, window, menu), "{menu}");
    }
    assert!(disabled(cx, window, OWN_IMAGE_SAVE_ID));
    assert!(!checked(cx, window, ISOLATION_GROUP_ID, WORKTREE_LABEL));
    assert!(!checked(cx, window, ISOLATION_GROUP_ID, CONTAINER_LABEL));
    dispatch(
        cx,
        &opened,
        Action::AgentDefaultsLoaded(AgentDefaults::default()),
    );
    assert_eq!(label_of(cx, window, MEMORY_ID).as_deref(), Some("4096 MB"));
    assert!(!disabled(cx, window, MEMORY_ID));
    assert!(!disabled(cx, window, OWN_IMAGE_SAVE_ID));
    assert!(checked(cx, window, ISOLATION_GROUP_ID, WORKTREE_LABEL));
}

#[gpui_kit::test]
fn a_refused_build_says_why_under_the_image_row(cx: &mut TestAppContext) {
    let (opened, programs) = open_isolation(
        cx,
        isolated(Isolation::Container),
        Some(engine(EngineState::Ready, None, Some(ImageState::Missing))),
    );
    let window = opened.window;
    programs.queue(Err(FakeIntents::api_error(
        409,
        "image_building",
        "the agent image is being built already",
    )));
    click(cx, window, BUILD_IMAGE_ID);
    click(cx, window, CONFIRM_BUILD_ID);
    assert_eq!(*programs.calls.borrow(), [ProgramCall::Build]);
    assert_eq!(
        label_of(cx, window, IMAGE_ERROR_ID).as_deref(),
        Some("The agent image is being built already")
    );
    assert!(
        !is_shown(cx, window, ENGINE_ERROR_ID),
        "the Check's line stays empty"
    );
}

#[gpui_kit::test]
fn an_isolation_choice_tells_the_app_when_it_is_sent(cx: &mut TestAppContext) {
    let told = Rc::new(Cell::new(0usize));
    let hook: IsolationChosen = {
        let told = told.clone();
        Rc::new(move |_: &mut App| told.set(told.get() + 1))
    };
    let (opened, _programs) =
        open_isolation_with(cx, isolated(Isolation::Container), None, Some(hook));
    let window = opened.window;
    opened
        .fake
        .queue(Ok(intent("fix-zoom", IntentState::Draft, Phase::Review)));
    pick(cx, window, MEMORY_ID, memory_item_id(8192));
    assert_eq!(told.get(), 0, "a memory change tells nothing");
    opened.fake.queue(Err(FakeIntents::api_error(
        503,
        "store_unavailable",
        "the store cannot be read",
    )));
    click(cx, window, isolation_option_id(Isolation::Worktree));
    assert_eq!(
        told.get(),
        1,
        "a choice sent tells the app, one the daemon refuses too"
    );
    click(cx, window, isolation_option_id(Isolation::Worktree)); // no answer queued: in flight
    assert_eq!(told.get(), 2, "told at the send, before any answer");
    click(cx, window, isolation_option_id(Isolation::Worktree));
    assert_eq!(
        told.get(),
        2,
        "nothing is sent while a save is in flight, so nothing is told"
    );
    assert_eq!(calls(&opened).len(), 3);
}
