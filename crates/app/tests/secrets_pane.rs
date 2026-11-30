//! Headless checks of Settings -> Secrets: where each of the daemon's
//! secrets points and whether it resolves, the daemon's warning, a
//! `secrets.toml` it cannot use, and Check now, one command at a time.
//! Commands go to `FakeSecrets`, so no daemon runs; the overview reaches the
//! model as the link sends it, by the test.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::secrets::{
    api_error, design_overview, unusable_overview, warned_overview, FakeSecrets, SecretCall,
    SecretReply, DAEMON_WARNING, FILE_SENTENCE,
};
use common::ui::{dark_native, open_shell_options, painted_at, token_background};
use gpui_kit::base::{test_support, Root};
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{px, AppContext as _, Bounds, ElementId, Entity, Pixels, Role, TestAppContext};
use gpui_kit::{Background, WindowHandle};
use smithagents_app::app_state::AppStateStore;
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::secrets_vm::{
    RowTarget, AGENT_ENV_HELP, CHECK_GOES_ON_TEXT, FILE_STOPS_AGENTS, FILE_UNUSABLE_TAIL,
    INHERITED_NOT_MASKED, NOT_SAID_YET_TEXT, NO_VARIABLES_TEXT, NO_WALL, SECRETS_INTRO,
    VARIABLES_UNREADABLE_TEXT,
};
use smithagents_app::shell::ShellOptions;
use smithagents_app::shell_state::ShellState;
use smithagents_app::view_models::{SettingsSection, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use smithagents_app::views::rail::RailEntry;
use smithagents_app::views::settings::{
    plugin_group_id, provider_line_id, secret_change_id, secret_message_id, secret_origin_id,
    secret_remove_id, secret_row_error_id, secret_row_id, secret_state_id, secret_state_mark_id,
    secret_warning_id, secret_warning_mark_id, section_header_id, section_id, sign_in_line_id,
    ADD_VARIABLE_ID, AGENT_ENV_EMPTY_ID, AGENT_ENV_GROUP_ID, AGENT_ENV_HELP_ID,
    AGENT_ENV_INHERITED_ID, AGENT_ENV_NO_WALL_ID, NO_PLUGIN_SECRETS_ID, PROVIDERS_GROUP_ID,
    SECRETS_CHECK_ERROR_ID, SECRETS_CHECK_ID, SECRETS_FILE_ID, SECRETS_FILE_NOTE_ID,
    SECRETS_INTRO_ID, SECRETS_UNKNOWN_ID, UNUSED_LINE_ID,
};
use smithagents_core::secrets::{SecretState, SecretsOverview};

/// How long a command may go unanswered in these tests.
const TIMEOUT: Duration = Duration::from_millis(200);

struct Opened {
    window: WindowHandle<Root>,
    state: Entity<ShellState>,
    fake: Rc<FakeSecrets>,
    _home: tempfile::TempDir,
}

/// Opens the shell with Settings in the right dock, its model holding
/// `overview` (or none), connected or not, for a Workspace on this computer
/// or another machine; its secrets commands go to a [`FakeSecrets`].
fn open_with(
    cx: &mut TestAppContext,
    overview: Option<SecretsOverview>,
    connected: bool,
    remote: bool,
) -> Opened {
    let fake = Rc::new(FakeSecrets::default());
    let home = tempfile::tempdir().unwrap();
    let mut model = ShellModel::new();
    model.apply(Action::Snapshot {
        agents: vec![],
        repos: vec![],
        latest_seq: 1,
    });
    if connected {
        model.apply(Action::ConnectionChanged(Connection::Connected));
    }
    if let Some(overview) = overview {
        model.apply(Action::SecretsLoaded(overview));
    }
    let (window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model,
            secret_commands: Some(fake.clone()),
            app_state: Some(AppStateStore::new(home.path())),
            command_timeout: Some(TIMEOUT),
            workspace_is_remote: remote,
            ..Default::default()
        },
        // Tall enough for every section, so each row of Secrets is painted.
        (1200., 2600.),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    Opened {
        window,
        state,
        fake,
        _home: home,
    }
}

/// [`open_with`], connected, for a Workspace on this computer.
fn open(cx: &mut TestAppContext, overview: Option<SecretsOverview>) -> Opened {
    open_with(cx, overview, true, false)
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

fn bounds(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Bounds<Pixels> {
    let id = id.into();
    with_window(cx, window, |window, _| window.find(id).bounds())
}

/// The color painted at the middle of `id` in the last frame.
fn painted_middle(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Background {
    let at = bounds(cx, window, id).center();
    with_window(cx, window, |window, _| painted_at(window, at))
}

/// The texts painted in the last frame inside the element `id`.
fn texts_within(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: impl Into<ElementId>,
) -> Vec<String> {
    let id = id.into();
    with_window(cx, window, |window, _| {
        test_support::texts(window)
            .into_iter()
            .filter(|text| text.path().contains(&id))
            .map(|text| text.text().to_owned())
            .collect()
    })
}

fn calls(opened: &Opened) -> Vec<SecretCall> {
    opened.fake.calls.borrow().clone()
}

fn dispatch(cx: &mut TestAppContext, opened: &Opened, action: Action) {
    opened
        .state
        .update(cx, |state, cx| state.dispatch(action, cx));
    frame(cx, opened.window);
}

fn variable(name: &str) -> RowTarget {
    RowTarget::Variable { name: name.into() }
}

fn plugin_secret(plugin_id: &str, key: &str) -> RowTarget {
    RowTarget::Plugin {
        plugin_id: plugin_id.into(),
        key: key.into(),
    }
}

/// Every row of the design's overview, as the section draws them.
fn design_rows() -> Vec<RowTarget> {
    vec![
        variable("GH_TOKEN"),
        variable("NPM_TOKEN"),
        plugin_secret("fake-vault", "config"),
        plugin_secret("github", "token"),
        plugin_secret("jira", "token"),
    ]
}

/// Whether the edits (every row's Change and Remove, and Add variable) are
/// all disabled (`true`) or all enabled (`false`); panics on a mix.
fn edits_disabled(cx: &mut TestAppContext, opened: &Opened, rows: &[RowTarget]) -> bool {
    let mut ids: Vec<ElementId> = vec![ADD_VARIABLE_ID.into()];
    for row in rows {
        ids.push(secret_change_id(row));
        if is_shown(cx, opened.window, secret_remove_id(row)) {
            ids.push(secret_remove_id(row));
        }
    }
    let states: Vec<(ElementId, bool)> = ids
        .into_iter()
        .map(|id| (id.clone(), disabled(cx, opened.window, id)))
        .collect();
    let first = states[0].1;
    assert!(
        states.iter().all(|(_, state)| *state == first),
        "some edits disabled, some not: {states:?}"
    );
    first
}

/// Every accessible name and every text drawn inside the Secrets section.
fn section_words(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<String> {
    let section = section_id(SettingsSection::Secrets);
    let mut words = texts_within(cx, window, section.clone());
    with_window(cx, window, |window, _| {
        for element in window.within(section).elements() {
            words.extend(element.label().map(str::to_owned));
            words.extend(element.value().map(str::to_owned));
            words.extend(element.description().map(str::to_owned));
        }
    });
    words
}

/// Asserts nothing the section draws says "this computer" of the daemon.
fn says_nothing_of_this_computer(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    let words = section_words(cx, window);
    assert!(!words.is_empty());
    for word in words {
        assert!(
            !word.to_lowercase().contains("this computer"),
            "the section says {word:?}"
        );
    }
}

/// Asserts the design's rows and lines, in order, inside the Secrets section.
fn assert_design_section(cx: &mut TestAppContext, opened: &Opened) {
    let window = opened.window;
    let (gh, npm) = (variable("GH_TOKEN"), variable("NPM_TOKEN"));
    with_window(cx, window, |window, _| {
        let section = window.find(section_id(SettingsSection::Secrets));
        assert_eq!(section.role(), Some(Role::Group));
        assert_eq!(section.label(), Some("Secrets"));
        let env = window.find(AGENT_ENV_GROUP_ID);
        assert_eq!(env.role(), Some(Role::Group));
        assert_eq!(env.label(), Some("Agent environment"));
        let providers = window.find(PROVIDERS_GROUP_ID);
        assert_eq!(providers.role(), Some(Role::Group));
        assert_eq!(providers.label(), Some("Providers"));
        for (plugin_id, name) in [
            ("fake-vault", "Fake Vault"),
            ("github", "GitHub"),
            ("jira", "Jira"),
        ] {
            let group = window.find(plugin_group_id(plugin_id));
            assert_eq!(group.role(), Some(Role::Group), "{plugin_id}");
            assert_eq!(group.label(), Some(name), "{plugin_id}");
        }

        let in_order: Vec<ElementId> = vec![
            SECRETS_INTRO_ID.into(),
            SECRETS_CHECK_ID.into(),
            AGENT_ENV_GROUP_ID.into(),
            AGENT_ENV_HELP_ID.into(),
            AGENT_ENV_INHERITED_ID.into(),
            AGENT_ENV_NO_WALL_ID.into(),
            secret_row_id(&gh),
            secret_row_id(&npm),
            ADD_VARIABLE_ID.into(),
            PROVIDERS_GROUP_ID.into(),
            provider_line_id(0),
            plugin_group_id("fake-vault"),
            secret_row_id(&plugin_secret("fake-vault", "config")),
            plugin_group_id("github"),
            secret_row_id(&plugin_secret("github", "token")),
            plugin_group_id("jira"),
            secret_row_id(&plugin_secret("jira", "token")),
            UNUSED_LINE_ID.into(),
        ];
        let mut last = None;
        for id in in_order {
            let element = window.find(id.clone());
            assert!(
                element.path().starts_with(section.path()),
                "{id:?} is in Secrets"
            );
            let y = element.bounds().origin.y;
            if let Some((before, at)) = last.replace((id.clone(), y)) {
                assert!(at < y, "{before:?} above {id:?}");
            }
        }
        for id in [
            AGENT_ENV_HELP_ID.into(),
            AGENT_ENV_INHERITED_ID.into(),
            AGENT_ENV_NO_WALL_ID.into(),
            secret_row_id(&gh),
            secret_row_id(&npm),
            ADD_VARIABLE_ID.into(),
        ] {
            let element: ElementId = id;
            assert!(
                window.find(element.clone()).path().starts_with(env.path()),
                "{element:?} is in the agent's environment"
            );
        }
        assert!(window
            .find(provider_line_id(0))
            .path()
            .starts_with(providers.path()));
    });

    // The texts, word for word.
    for (id, text) in [
        (SECRETS_INTRO_ID, SECRETS_INTRO),
        (SECRETS_CHECK_ID, "Check now"),
        (AGENT_ENV_HELP_ID, AGENT_ENV_HELP),
        (AGENT_ENV_INHERITED_ID, INHERITED_NOT_MASKED),
        (AGENT_ENV_NO_WALL_ID, NO_WALL),
        (ADD_VARIABLE_ID, "Add variable"),
        (
            UNUSED_LINE_ID,
            "secrets.toml has entries nothing uses: gihub.token.",
        ),
    ] {
        assert_eq!(label_of(cx, window, id).as_deref(), Some(text), "{id}");
    }
    assert_eq!(
        label_of(cx, window, provider_line_id(0)).as_deref(),
        Some("Fake Vault: ready")
    );
    assert!(!is_shown(cx, window, provider_line_id(1)));
    assert!(!is_shown(cx, window, sign_in_line_id(0)), "no sign-in");
    assert!(!is_shown(cx, window, AGENT_ENV_EMPTY_ID));
    assert!(!is_shown(cx, window, NO_PLUGIN_SECRETS_ID));
    assert!(!is_shown(cx, window, SECRETS_FILE_ID));
    assert!(!is_shown(cx, window, SECRETS_FILE_NOTE_ID));
    assert!(!is_shown(cx, window, SECRETS_UNKNOWN_ID));
    assert!(!is_shown(cx, window, SECRETS_CHECK_ERROR_ID));
    assert!(!disabled(cx, window, SECRETS_CHECK_ID));
    assert!(!edits_disabled(cx, opened, &design_rows()));

    // GH_TOKEN: from Fake Vault, which is not signed in.
    assert_eq!(texts_within(cx, window, secret_row_id(&gh))[0], "GH_TOKEN");
    with_window(cx, window, |window, _| {
        assert_eq!(window.find(secret_row_id(&gh)).label(), Some("GH_TOKEN"));
    });
    for (id, text) in [
        (secret_origin_id(&gh), "Fake Vault: team/github-token"),
        (secret_state_id(&gh), "Not signed in"),
        (secret_message_id(&gh), "Fake Vault is not signed in"),
        (secret_change_id(&gh), "Change GH_TOKEN"),
        (secret_remove_id(&gh), "Remove GH_TOKEN"),
    ] {
        assert_eq!(
            label_of(cx, window, id.clone()).as_deref(),
            Some(text),
            "{id:?}"
        );
    }
    assert!(!is_shown(cx, window, secret_warning_id(&gh)));
    assert!(!is_shown(cx, window, secret_warning_mark_id(&gh)));
    assert!(!is_shown(cx, window, secret_row_error_id(&gh)));
    // NPM_TOKEN: a variable no agent inherits, resolved; no sentence.
    assert_eq!(
        label_of(cx, window, secret_origin_id(&npm)).as_deref(),
        Some("Variable SMITHAGENTS_SECRET_WORK_NPM")
    );
    assert_eq!(
        label_of(cx, window, secret_state_id(&npm)).as_deref(),
        Some("Resolves")
    );
    assert!(!is_shown(cx, window, secret_message_id(&npm)));

    // GitHub's token: its label, its key muted, the plugin's command.
    let github = plugin_secret("github", "token");
    assert_eq!(
        texts_within(cx, window, secret_row_id(&github))[..2],
        ["GitHub sign-in", "token"]
    );
    with_window(cx, window, |window, _| {
        assert_eq!(
            window.find(secret_row_id(&github)).label(),
            Some("GitHub sign-in, token")
        );
    });
    for (id, text) in [
        (secret_origin_id(&github), "GitHub CLI (gh)"),
        (secret_state_id(&github), "Resolves"),
        (secret_change_id(&github), "Change GitHub sign-in"),
    ] {
        assert_eq!(
            label_of(cx, window, id.clone()).as_deref(),
            Some(text),
            "{id:?}"
        );
    }
    assert!(!is_shown(cx, window, secret_remove_id(&github)));
    // Jira's token, from Fake Vault: removable.
    let jira = plugin_secret("jira", "token");
    assert_eq!(
        label_of(cx, window, secret_remove_id(&jira)).as_deref(),
        Some("Remove Jira sign-in")
    );

    // A state is its mark and its word: a 6 px dot in its tone's token.
    let native = dark_native();
    let mark = bounds(cx, window, secret_state_mark_id(&gh));
    assert_eq!((mark.size.width, mark.size.height), (px(6.), px(6.)));
    let word = bounds(cx, window, secret_state_id(&gh));
    assert!(mark.origin.x < word.origin.x, "the mark before the word");
    assert_eq!(
        painted_middle(cx, window, secret_state_mark_id(&gh)),
        token_background(&native, "status-warn")
    );
    assert_eq!(
        painted_middle(cx, window, secret_state_mark_id(&npm)),
        token_background(&native, "status-ok")
    );
    assert_eq!(
        painted_middle(cx, window, secret_state_mark_id(&github)),
        token_background(&native, "status-ok")
    );
}

#[gpui_kit::test]
fn the_section_sits_between_agent_defaults_and_source_repositories_and_shows_each_row(
    cx: &mut TestAppContext,
) {
    assert_eq!(
        SettingsSection::ALL,
        [
            SettingsSection::Appearance,
            SettingsSection::AgentDefaults,
            SettingsSection::Secrets,
            SettingsSection::Repositories,
            SettingsSection::Limits,
        ]
    );
    let opened = open(cx, Some(design_overview()));
    let window = opened.window;
    with_window(cx, window, |window, _| {
        let y = |section| window.find(section_id(section)).bounds().origin.y;
        assert!(y(SettingsSection::AgentDefaults) < y(SettingsSection::Secrets));
        assert!(y(SettingsSection::Secrets) < y(SettingsSection::Repositories));
        let header = window.find(section_header_id(SettingsSection::Secrets));
        assert_eq!(header.label(), Some("Secrets"));
        assert_eq!(header.expanded(), Some(true));
    });
    assert_design_section(cx, &opened);
    // No form is open: nothing of the section speaks of this computer.
    says_nothing_of_this_computer(cx, window);
    assert!(calls(&opened).is_empty(), "drawing it sends nothing");
}

#[gpui_kit::test]
fn the_daemon_s_warning_shows_beside_its_variable_as_a_warning(cx: &mut TestAppContext) {
    let opened = open(cx, Some(warned_overview()));
    let window = opened.window;
    let gateway = variable("GATEWAY_URL");
    assert_eq!(
        label_of(cx, window, secret_warning_id(&gateway)).as_deref(),
        Some(DAEMON_WARNING)
    );
    let native = dark_native();
    assert_eq!(
        painted_middle(cx, window, secret_warning_mark_id(&gateway)),
        token_background(&native, "status-warn")
    );
    let mark = bounds(cx, window, secret_warning_mark_id(&gateway));
    assert_eq!((mark.size.width, mark.size.height), (px(6.), px(6.)));
    // Under the row's state, which is its own: it resolves.
    let (state, warning) = (
        bounds(cx, window, secret_state_id(&gateway)),
        bounds(cx, window, secret_warning_id(&gateway)),
    );
    assert!(state.origin.y < warning.origin.y);
    assert!(mark.origin.x < warning.origin.x, "the mark before the text");
    assert_eq!(
        label_of(cx, window, secret_state_id(&gateway)).as_deref(),
        Some("Resolves")
    );
    assert_eq!(
        painted_middle(cx, window, secret_state_mark_id(&gateway)),
        token_background(&native, "status-ok")
    );
    // A warning, not an error: no failure line, the edits stay.
    assert!(!is_shown(cx, window, secret_row_error_id(&gateway)));
    assert!(!disabled(cx, window, secret_change_id(&gateway)));
    // The variables not warned of have none.
    for name in ["GH_TOKEN", "NPM_TOKEN"] {
        assert!(!is_shown(cx, window, secret_warning_id(&variable(name))));
    }
}

/// The design's overview, with GH_TOKEN resolved since.
fn resolved() -> SecretsOverview {
    let mut overview = design_overview();
    let gh = &mut overview.agent_env[0];
    assert_eq!(gh.name, "GH_TOKEN");
    gh.state = SecretState::Ok;
    gh.message = None;
    overview
}

#[gpui_kit::test]
fn check_now_reads_checking_until_the_answer_and_a_late_overview_still_lands(
    cx: &mut TestAppContext,
) {
    let opened = open(cx, Some(design_overview()));
    let window = opened.window;
    let (gh, npm) = (variable("GH_TOKEN"), variable("NPM_TOKEN"));

    // A check in flight: the one control reads Checking…, every other waits.
    click(cx, window, SECRETS_CHECK_ID);
    assert_eq!(calls(&opened), [SecretCall::Check]);
    assert_eq!(
        label_of(cx, window, SECRETS_CHECK_ID).as_deref(),
        Some("Checking…")
    );
    assert!(disabled(cx, window, SECRETS_CHECK_ID));
    assert!(edits_disabled(cx, &opened, &design_rows()));
    click(cx, window, SECRETS_CHECK_ID);
    assert_eq!(calls(&opened), [SecretCall::Check], "a second press waits");

    // The answer, then the overview through the model, as the link sends it.
    opened.fake.answer(SecretReply::Overview(resolved()));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, SECRETS_CHECK_ID).as_deref(),
        Some("Check now")
    );
    assert!(!disabled(cx, window, SECRETS_CHECK_ID));
    assert!(!edits_disabled(cx, &opened, &design_rows()));
    assert!(!is_shown(cx, window, SECRETS_CHECK_ERROR_ID));
    assert_eq!(
        label_of(cx, window, secret_state_id(&gh)).as_deref(),
        Some("Not signed in"),
        "the section keeps no overview of its own"
    );
    dispatch(cx, &opened, Action::SecretsLoaded(resolved()));
    assert_eq!(
        label_of(cx, window, secret_state_id(&gh)).as_deref(),
        Some("Resolves")
    );
    assert!(!is_shown(cx, window, secret_message_id(&gh)));

    // No answer within the command timeout: the daemon goes on.
    click(cx, window, SECRETS_CHECK_ID);
    assert_eq!(calls(&opened).len(), 2);
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_millis(100));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, SECRETS_CHECK_ID).as_deref(),
        Some("Check now")
    );
    assert!(!disabled(cx, window, SECRETS_CHECK_ID));
    assert!(!edits_disabled(cx, &opened, &design_rows()));
    assert_eq!(
        label_of(cx, window, SECRETS_CHECK_ERROR_ID).as_deref(),
        Some(CHECK_GOES_ON_TEXT)
    );
    with_window(cx, window, |window, _| {
        assert_eq!(
            window.find(SECRETS_CHECK_ERROR_ID).role(),
            Some(Role::Status)
        );
    });
    // Its late answer is never applied, and each state found still lands.
    opened.fake.answer(SecretReply::Failed(api_error(
        409,
        "secrets_file_unusable",
        FILE_SENTENCE,
    )));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, SECRETS_CHECK_ERROR_ID).as_deref(),
        Some(CHECK_GOES_ON_TEXT)
    );
    let mut found = resolved();
    found.agent_env[1].state = SecretState::NotSet;
    dispatch(cx, &opened, Action::SecretsLoaded(found));
    assert_eq!(
        label_of(cx, window, secret_state_id(&npm)).as_deref(),
        Some("Not set")
    );

    // A refusal shows the daemon's sentence under the button.
    opened.fake.queue(SecretReply::Failed(api_error(
        409,
        "secrets_file_unusable",
        FILE_SENTENCE,
    )));
    click(cx, window, SECRETS_CHECK_ID);
    assert_eq!(calls(&opened).len(), 3);
    assert_eq!(
        label_of(cx, window, SECRETS_CHECK_ERROR_ID).as_deref(),
        Some(FILE_SENTENCE)
    );
    assert!(!disabled(cx, window, SECRETS_CHECK_ID));

    // The connection drops while a check waits: it is given up.
    click(cx, window, SECRETS_CHECK_ID);
    assert_eq!(calls(&opened).len(), 4);
    assert!(
        !is_shown(cx, window, SECRETS_CHECK_ERROR_ID),
        "a new check clears the last line"
    );
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(
        label_of(cx, window, SECRETS_CHECK_ERROR_ID).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    assert_eq!(
        label_of(cx, window, SECRETS_CHECK_ID).as_deref(),
        Some("Check now")
    );
    assert!(!edits_disabled(cx, &opened, &design_rows()));
    // Its answer, coming after all, is never applied.
    opened.fake.answer(SecretReply::Failed(api_error(
        409,
        "secrets_file_unusable",
        FILE_SENTENCE,
    )));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, SECRETS_CHECK_ERROR_ID).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );

    // Not connected: Check now is disabled and sends nothing.
    assert!(disabled(cx, window, SECRETS_CHECK_ID));
    click(cx, window, SECRETS_CHECK_ID);
    assert_eq!(calls(&opened).len(), 4);
    // The rows the model kept stay until the next connect reads them.
    assert_eq!(
        label_of(cx, window, secret_state_id(&npm)).as_deref(),
        Some("Not set")
    );
}

#[gpui_kit::test]
fn a_file_that_cannot_be_used_is_said_and_the_edits_wait_for_it(cx: &mut TestAppContext) {
    let opened = open(cx, Some(unusable_overview()));
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, SECRETS_FILE_ID),
        Some(format!("{FILE_SENTENCE}{FILE_UNUSABLE_TAIL}"))
    );
    assert_eq!(
        label_of(cx, window, SECRETS_FILE_NOTE_ID).as_deref(),
        Some(FILE_STOPS_AGENTS)
    );
    with_window(cx, window, |window, _| {
        let (check, file, note, env) = (
            window.find(SECRETS_CHECK_ID).bounds(),
            window.find(SECRETS_FILE_ID).bounds(),
            window.find(SECRETS_FILE_NOTE_ID).bounds(),
            window.find(AGENT_ENV_GROUP_ID).bounds(),
        );
        assert!(check.origin.y < file.origin.y);
        assert!(file.origin.y < note.origin.y);
        assert!(note.origin.y < env.origin.y);
    });
    assert_eq!(
        label_of(cx, window, AGENT_ENV_EMPTY_ID).as_deref(),
        Some(VARIABLES_UNREADABLE_TEXT)
    );
    with_window(cx, window, |window, _| {
        assert!(window.try_find_by_label(NO_VARIABLES_TEXT).is_none());
    });
    // The plugins' rows, as the daemon shows them meanwhile; no edit.
    let rows = [
        plugin_secret("fake-vault", "config"),
        plugin_secret("github", "token"),
        plugin_secret("jira", "token"),
    ];
    for row in &rows {
        assert!(is_shown(cx, window, secret_row_id(row)), "{row:?}");
    }
    assert_eq!(
        label_of(cx, window, secret_message_id(&rows[1])).as_deref(),
        Some(FILE_SENTENCE)
    );
    assert_eq!(
        label_of(cx, window, secret_state_id(&rows[1])).as_deref(),
        Some("Failed")
    );
    assert_eq!(
        painted_middle(cx, window, secret_state_mark_id(&rows[1])),
        token_background(&dark_native(), "status-error")
    );
    assert_eq!(
        label_of(cx, window, secret_origin_id(&rows[2])).as_deref(),
        Some("Nothing")
    );
    assert_eq!(
        painted_middle(cx, window, secret_state_mark_id(&rows[2])),
        token_background(&dark_native(), "muted-foreground")
    );
    assert!(edits_disabled(cx, &opened, &rows));
    // Check now stays, and sends a check.
    assert!(!disabled(cx, window, SECRETS_CHECK_ID));
    click(cx, window, SECRETS_CHECK_ID);
    assert_eq!(calls(&opened), [SecretCall::Check]);

    // The file fixed: the line and its note go.
    opened.fake.answer(SecretReply::Overview(design_overview()));
    dispatch(cx, &opened, Action::SecretsLoaded(design_overview()));
    assert!(!is_shown(cx, window, SECRETS_FILE_ID));
    assert!(!is_shown(cx, window, SECRETS_FILE_NOTE_ID));
    assert!(!edits_disabled(cx, &opened, &design_rows()));
}

#[gpui_kit::test]
fn without_an_overview_only_the_first_line_and_check_now_show(cx: &mut TestAppContext) {
    for (connected, unknown) in [(true, NOT_SAID_YET_TEXT), (false, NOT_CONNECTED_TEXT)] {
        let opened = open_with(cx, None, connected, false);
        let window = opened.window;
        assert_eq!(
            label_of(cx, window, SECRETS_INTRO_ID).as_deref(),
            Some(SECRETS_INTRO)
        );
        assert_eq!(
            label_of(cx, window, SECRETS_UNKNOWN_ID).as_deref(),
            Some(unknown)
        );
        assert_eq!(
            label_of(cx, window, SECRETS_CHECK_ID).as_deref(),
            Some("Check now")
        );
        assert_eq!(disabled(cx, window, SECRETS_CHECK_ID), !connected);
        for id in [
            AGENT_ENV_GROUP_ID,
            ADD_VARIABLE_ID,
            PROVIDERS_GROUP_ID,
            NO_PLUGIN_SECRETS_ID,
            UNUSED_LINE_ID,
            SECRETS_FILE_ID,
            SECRETS_CHECK_ERROR_ID,
        ] {
            assert!(!is_shown(cx, window, id), "{id} ({connected})");
        }
        // The section holds those three alone, under its header.
        let shown: Vec<String> = with_window(cx, window, |window, _| {
            window
                .within(section_id(SettingsSection::Secrets))
                .elements()
                .into_iter()
                .filter_map(|element| element.path().last().map(|id| format!("{id}")))
                .collect()
        });
        assert_eq!(
            shown,
            [
                "settings-header-secrets",
                SECRETS_INTRO_ID,
                SECRETS_CHECK_ID,
                SECRETS_UNKNOWN_ID
            ],
            "{connected}"
        );
        assert!(calls(&opened).is_empty());
    }
}

/// Collapses or expands the Secrets section by its header.
fn toggle_secrets(cx: &mut TestAppContext, opened: &Opened) {
    click(
        cx,
        opened.window,
        section_header_id(SettingsSection::Secrets),
    );
}

fn reveal(cx: &mut TestAppContext, opened: &Opened, entry: RailEntry) {
    opened.state.update(cx, |state, cx| state.reveal(entry, cx));
    frame(cx, opened.window);
}

fn refreshes(opened: &Opened) -> usize {
    calls(opened)
        .iter()
        .filter(|call| **call == SecretCall::Refresh)
        .count()
}

#[gpui_kit::test]
fn the_section_asks_for_the_overview_when_it_comes_into_view(cx: &mut TestAppContext) {
    // At open, Settings shown and Secrets expanded: the connect read it.
    // The section was in view from the start, so nothing that changes
    // after asks either.
    let opened = open(cx, Some(design_overview()));
    assert!(calls(&opened).is_empty());
    dispatch(cx, &opened, Action::SecretsLoaded(resolved()));
    assert!(calls(&opened).is_empty());

    // Expanded by its header.
    toggle_secrets(cx, &opened);
    assert!(!is_shown(cx, opened.window, SECRETS_CHECK_ID), "collapsed");
    assert!(calls(&opened).is_empty(), "collapsing asks nothing");
    toggle_secrets(cx, &opened);
    assert_eq!(calls(&opened), [SecretCall::Refresh]);
    // A refresh blocks nothing; its failure shows nowhere.
    assert!(!disabled(cx, opened.window, SECRETS_CHECK_ID));
    opened.fake.answer(SecretReply::Failed(api_error(
        409,
        "secrets_file_unusable",
        FILE_SENTENCE,
    )));
    frame(cx, opened.window);
    assert!(!is_shown(cx, opened.window, SECRETS_CHECK_ERROR_ID));
    with_window(cx, opened.window, |window, _| {
        assert!(window.try_find_by_label(FILE_SENTENCE).is_none());
    });

    // The right dock turns to Settings, the section expanded.
    reveal(cx, &opened, RailEntry::Intents);
    assert_eq!(refreshes(&opened), 1, "leaving asks nothing");
    reveal(cx, &opened, RailEntry::Settings);
    assert_eq!(refreshes(&opened), 2);

    // Collapsed meanwhile: Settings comes back and asks nothing.
    reveal(cx, &opened, RailEntry::Intents);
    opened.state.update(cx, |state, cx| {
        state.set_settings_section_expanded(SettingsSection::Secrets, false, cx)
    });
    frame(cx, opened.window);
    reveal(cx, &opened, RailEntry::Settings);
    assert_eq!(refreshes(&opened), 2);
    // Expanded again, in view: once.
    toggle_secrets(cx, &opened);
    assert_eq!(refreshes(&opened), 3);
    // Nothing else of the pane asks for it again.
    dispatch(cx, &opened, Action::SecretsLoaded(resolved()));
    assert_eq!(refreshes(&opened), 3);
    assert_eq!(calls(&opened).len(), 3);

    // Not connected: nothing is asked (the connect reads it).
    let offline = open_with(cx, Some(design_overview()), false, false);
    toggle_secrets(cx, &offline);
    toggle_secrets(cx, &offline);
    reveal(cx, &offline, RailEntry::Intents);
    reveal(cx, &offline, RailEntry::Settings);
    assert!(calls(&offline).is_empty());
    // Connected while in view: still nothing.
    dispatch(
        cx,
        &offline,
        Action::ConnectionChanged(Connection::Connected),
    );
    assert!(calls(&offline).is_empty());
}

#[gpui_kit::test]
fn a_workspace_on_another_machine_shows_its_daemon_s_section_the_same_way(cx: &mut TestAppContext) {
    let opened = open_with(cx, Some(design_overview()), true, true);
    assert!(opened
        .state
        .read_with(cx, |state, _| state.workspace_is_remote()));
    assert_design_section(cx, &opened);
    says_nothing_of_this_computer(cx, opened.window);
}
