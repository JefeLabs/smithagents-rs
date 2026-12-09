//! Headless checks of Settings -> Secrets: where each of the daemon's
//! secrets points and whether it resolves, the daemon's warning, a
//! `secrets.toml` it cannot use, Check now, and the form that changes a
//! pointer (Change, Add variable) and Remove, one command at a time.
//! Commands go to `FakeSecrets`, so no daemon runs; the overview reaches the
//! model as the link sends it, by the test.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::rc::Rc;
use std::time::Duration;

use common::page::{type_into, value_of};
use common::secrets::{
    api_error, command, design_overview, env, overview_with_container_git, prov, unusable_overview,
    variable as agent_variable, warned_overview, FakeSecrets, SecretCall, SecretReply,
    DAEMON_WARNING, FILE_SENTENCE,
};
use common::sign_ins::{claude_row, one_row};
use common::tools::{github_status, needs_auth, with_state, FakeTools};
use common::ui::{dark_native, open_shell_options, painted_at, token_background};
use gpui_kit::base::{test_support, Root};
use gpui_kit::component::dock::DockPlacement;
use gpui_kit::component::WindowExt as _;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{px, AppContext as _, Bounds, ElementId, Entity, Pixels, Role, TestAppContext};
use gpui_kit::{Background, WindowHandle};
use smithagents_app::app_state::AppStateStore;
use smithagents_app::layout_store::{saved_dock, LayoutStore};
use smithagents_app::model::{Action, Connection, ShellModel};
use smithagents_app::secrets_vm::{
    kept_sign_in_remove_text, origin_text, sign_in_line, RowTarget, AGENT_ENV_HELP, CHANGE_LABEL,
    CHECK_GOES_ON_TEXT, COMMAND_BY_HAND_NOTE, CONTAINER_GIT_CAPTION, CONTAINER_GIT_HELP,
    FIELD_NOTE, FILE_STOPS_AGENTS, FILE_UNUSABLE_TAIL, INHERITED_NOT_MASKED, NOT_SAID_YET_TEXT,
    NO_PLUGIN_SECRETS_TEXT, NO_VARIABLES_TEXT, NO_WALL, POINTER_NOT_AS_TYPED, REMOTE_VARIABLE_NOTE,
    REMOVE_COMMAND_TEXT, REMOVE_LABEL, REMOVE_SIGN_IN_TEXT, SECRETS_INTRO,
    VARIABLES_UNREADABLE_TEXT,
};
use smithagents_app::shell::{Shell, ShellOptions, SETTINGS_PANEL};
use smithagents_app::shell_state::ShellState;
use smithagents_app::tools_vm::tool_button_id;
use smithagents_app::view_models::{SettingsSection, DAEMON_SILENT_TEXT, NOT_CONNECTED_TEXT};
use smithagents_app::views::rail::RailEntry;
use smithagents_app::views::settings::{
    plugin_group_id, provider_line_id, secret_change_id, secret_git_line_id, secret_message_id,
    secret_origin_id, secret_remove_id, secret_row_error_id, secret_row_id, secret_state_id,
    secret_state_mark_id, secret_warning_id, secret_warning_mark_id, section_header_id, section_id,
    sign_in_line_id, ADD_VARIABLE_ID, AGENT_ENV_EMPTY_ID, AGENT_ENV_GROUP_ID, AGENT_ENV_HELP_ID,
    AGENT_ENV_INHERITED_ID, AGENT_ENV_NO_WALL_ID, CONTAINER_GIT_CAPTION_ID, CONTAINER_GIT_HELP_ID,
    CONTAINER_GIT_ID, CONTAINER_GIT_MESSAGE_ID, CONTAINER_GIT_ORIGIN_ID, CONTAINER_GIT_STATE_ID,
    CONTAINER_GIT_STATE_MARK_ID, CONTAINER_GIT_WARNING_ID, NO_PLUGIN_SECRETS_ID, POINTS_TO_ID,
    PROVIDERS_GROUP_ID, SECRETS_CHECK_ERROR_ID, SECRETS_CHECK_ID, SECRETS_FILE_ID,
    SECRETS_FILE_NOTE_ID, SECRETS_INTRO_ID, SECRETS_UNKNOWN_ID, SECRET_CANCEL_ID,
    SECRET_FIELD_INPUT_ID, SECRET_FIELD_NOTE_ID, SECRET_FIELD_PROBLEM_ID, SECRET_FORM_ERROR_ID,
    SECRET_FORM_ID, SECRET_FORM_NOTE_ID, SECRET_NAME_INPUT_ID, SECRET_NAME_PROBLEM_ID,
    SECRET_REMOTE_NOTE_ID, SECRET_REMOVE_CANCEL_ID, SECRET_REMOVE_CONFIRM_ID,
    SECRET_REMOVE_TEXT_ID, SECRET_REMOVE_TITLE_ID, SECRET_SAVE_ID, SETTINGS_SCROLL_ID,
    UNUSED_LINE_ID,
};
use smithagents_app::views::tool_view::TOOL_SECRETS_ID;
use smithagents_core::secrets::{
    PointerInput, SecretOrigin, SecretState, SecretStatus, SecretsOverview,
};
use smithagents_core::sign_ins::SignInChoice;

/// How long a command may go unanswered in these tests.
const TIMEOUT: Duration = Duration::from_millis(200);

struct Opened {
    window: WindowHandle<Root>,
    shell: Entity<Shell>,
    state: Entity<ShellState>,
    fake: Rc<FakeSecrets>,
    _home: Rc<tempfile::TempDir>,
}

/// Opens the shell with Settings in the right dock, its model holding
/// `overview` (or none), connected or not, for a Workspace whose runtime is
/// this computer or another machine; its secrets commands go to a
/// [`FakeSecrets`].
fn open_with(
    cx: &mut TestAppContext,
    overview: Option<SecretsOverview>,
    connected: bool,
    remote: bool,
) -> Opened {
    let home = Rc::new(tempfile::tempdir().unwrap());
    open_in(cx, overview, connected, remote, home, None, TALL)
}

/// Tall enough for every section, so each row of Secrets is painted.
const TALL: f32 = 3200.;

/// [`open_with`], remembering its state in `home`, and its dock layout in
/// `layout` when there is one, in a window `height` high; its tools'
/// commands go to a [`FakeTools`].
fn open_in(
    cx: &mut TestAppContext,
    overview: Option<SecretsOverview>,
    connected: bool,
    remote: bool,
    home: Rc<tempfile::TempDir>,
    layout: Option<LayoutStore>,
    height: f32,
) -> Opened {
    let fake = Rc::new(FakeSecrets::default());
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
            layout,
            tool_commands: Some(Rc::new(FakeTools::default())),
            ..Default::default()
        },
        (1200., height),
    );
    let state = shell.read_with(cx, |shell, _| shell.state().clone());
    frame(cx, window);
    Opened {
        window,
        shell,
        state,
        fake,
        _home: home,
    }
}

/// [`open_with`], connected, for a Workspace whose runtime is this computer.
fn open(cx: &mut TestAppContext, overview: Option<SecretsOverview>) -> Opened {
    open_with(cx, overview, true, false)
}

#[gpui_kit::test]
fn the_git_line_shows_under_the_secret_it_is_about(cx: &mut TestAppContext) {
    let mut overview = design_overview();
    for group in &mut overview.plugins {
        if group.plugin_id == "github" {
            group.secrets[0].git_hosts = vec!["github.com".into()];
        }
    }
    let opened = open(cx, Some(overview));
    assert_eq!(
        label_of(cx, opened.window, secret_git_line_id("github", "token")).as_deref(),
        Some("Also given to git for github.com.")
    );
    assert!(!is_shown(
        cx,
        opened.window,
        secret_git_line_id("fake-vault", "config")
    ));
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
            SettingsSection::SignIns,
            SettingsSection::Secrets,
            SettingsSection::Repositories,
            SettingsSection::Limits,
        ]
    );
    let opened = open(cx, Some(design_overview()));
    let window = opened.window;
    with_window(cx, window, |window, _| {
        let y = |section| window.find(section_id(section)).bounds().origin.y;
        assert!(y(SettingsSection::AgentDefaults) < y(SettingsSection::SignIns));
        assert!(y(SettingsSection::SignIns) < y(SettingsSection::Secrets));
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

/// Clicks `entry` on the rail: shows its pane, or closes the dock when that
/// pane is on screen.
fn rail(cx: &mut TestAppContext, opened: &Opened, entry: RailEntry) {
    click(cx, opened.window, entry.element_id());
}

fn dock_open(cx: &mut TestAppContext, opened: &Opened) -> bool {
    let dock = opened.shell.read_with(cx, |shell, _| shell.dock().clone());
    dock.read_with(cx, |dock, _| dock.is_dock_open(DockPlacement::Right))
}

#[gpui_kit::test]
fn the_section_asks_again_when_the_dock_opens_on_it(cx: &mut TestAppContext) {
    let opened = open(cx, Some(design_overview()));
    assert!(dock_open(cx, &opened));
    assert!(calls(&opened).is_empty());

    // Closed and opened again by the rail: the section came into view.
    rail(cx, &opened, RailEntry::Settings);
    assert!(!dock_open(cx, &opened));
    assert!(calls(&opened).is_empty(), "closing asks nothing");
    rail(cx, &opened, RailEntry::Settings);
    assert!(dock_open(cx, &opened));
    assert_eq!(calls(&opened), [SecretCall::Refresh]);

    // By the shortcut.
    press(cx, opened.window, "cmd-alt-b");
    assert!(!dock_open(cx, &opened));
    assert_eq!(refreshes(&opened), 1);
    press(cx, opened.window, "cmd-alt-b");
    assert!(dock_open(cx, &opened));
    assert_eq!(refreshes(&opened), 2);

    // Opened again on another view: nothing.
    rail(cx, &opened, RailEntry::Intents);
    rail(cx, &opened, RailEntry::Intents);
    assert!(!dock_open(cx, &opened));
    rail(cx, &opened, RailEntry::Intents);
    assert!(dock_open(cx, &opened));
    assert_eq!(refreshes(&opened), 2);
    // Closed on Intents and opened by the rail on Settings: once.
    rail(cx, &opened, RailEntry::Intents);
    rail(cx, &opened, RailEntry::Settings);
    assert!(dock_open(cx, &opened));
    assert_eq!(refreshes(&opened), 3);

    // Collapsed: the dock opening on Settings asks nothing.
    opened.state.update(cx, |state, cx| {
        state.set_settings_section_expanded(SettingsSection::Secrets, false, cx)
    });
    frame(cx, opened.window);
    rail(cx, &opened, RailEntry::Settings);
    rail(cx, &opened, RailEntry::Settings);
    assert!(dock_open(cx, &opened));
    assert_eq!(calls(&opened).len(), 3);
}

#[gpui_kit::test]
fn a_dock_closed_at_start_asks_when_it_opens_on_the_section(cx: &mut TestAppContext) {
    // A layout saved with the dock closed on Settings.
    let home = Rc::new(tempfile::tempdir().unwrap());
    let layout = LayoutStore::new(home.path());
    let first = open_in(
        cx,
        Some(design_overview()),
        true,
        false,
        home.clone(),
        Some(layout.clone()),
        TALL,
    );
    rail(cx, &first, RailEntry::Settings);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    let saved = layout.load().expect("the layout was saved");
    assert_eq!(
        saved_dock(&saved, DockPlacement::Right).map(|dock| dock.open),
        Some(false)
    );

    // The next start: the pane is made with the dock closed and asks
    // nothing; the dock opening on the section asks once.
    let opened = open_in(
        cx,
        Some(design_overview()),
        true,
        false,
        home,
        Some(layout),
        TALL,
    );
    assert!(!dock_open(cx, &opened));
    assert!(calls(&opened).is_empty());
    rail(cx, &opened, RailEntry::Settings);
    assert!(dock_open(cx, &opened));
    assert_eq!(calls(&opened), [SecretCall::Refresh]);
    assert!(calls(&first).is_empty());
}

/// How far the Secrets section's header is below the top of the pane's
/// scrolling area (0 when scrolled to it).
fn secrets_below_top(cx: &mut TestAppContext, opened: &Opened) -> Pixels {
    let scroll = bounds(cx, opened.window, SETTINGS_SCROLL_ID);
    let header = bounds(
        cx,
        opened.window,
        section_header_id(SettingsSection::Secrets),
    );
    header.top() - scroll.top()
}

#[gpui_kit::test]
fn open_settings_secrets_opens_the_closed_dock_on_the_section_and_asks_once(
    cx: &mut TestAppContext,
) {
    // A short window: Secrets starts below the fold, under Appearance and
    // Agent defaults.
    let home = Rc::new(tempfile::tempdir().unwrap());
    let opened = open_in(cx, Some(design_overview()), true, false, home, None, 700.);
    assert!(secrets_below_top(cx, &opened) > px(300.));
    // The dock closed on Settings, and a tool whose plugin waits for a
    // secret open in the bottom pane.
    let plugins = vec![with_state(github_status(), needs_auth())];
    let tools = plugins.iter().flat_map(|p| p.tools.clone()).collect();
    dispatch(cx, &opened, Action::PluginsLoaded { plugins, tools });
    rail(cx, &opened, RailEntry::Settings);
    assert!(!dock_open(cx, &opened));
    click(cx, opened.window, tool_button_id("github:issues"));
    assert!(calls(&opened).is_empty());

    // The dock opens on Settings, scrolled to the section, and the section
    // asks once; the focus is on the section's header, in the Settings
    // pane, so the next Tab stays in the section: Check now.
    click(cx, opened.window, TOOL_SECRETS_ID);
    assert!(dock_open(cx, &opened));
    assert_eq!(calls(&opened), [SecretCall::Refresh]);
    assert!(secrets_below_top(cx, &opened).abs() < px(1.));
    assert!(focused(cx, opened.window, SETTINGS_PANEL));
    let header = section_header_id(SettingsSection::Secrets);
    assert!(focused(cx, opened.window, header.clone()));
    press(cx, opened.window, "tab");
    assert!(focused(cx, opened.window, SECRETS_CHECK_ID));

    // Collapsed meanwhile: the button expands it (remembered), and asks once.
    rail(cx, &opened, RailEntry::Settings);
    assert!(!dock_open(cx, &opened));
    opened.state.update(cx, |state, cx| {
        state.set_settings_section_expanded(SettingsSection::Secrets, false, cx)
    });
    click(cx, opened.window, TOOL_SECRETS_ID);
    assert!(dock_open(cx, &opened));
    assert!(opened.state.read_with(cx, |state, _| {
        state.settings_section_expanded(SettingsSection::Secrets)
    }));
    assert!(is_shown(cx, opened.window, SECRETS_CHECK_ID));
    assert_eq!(refreshes(&opened), 2);
    assert!(secrets_below_top(cx, &opened).abs() < px(1.));
    assert!(focused(cx, opened.window, header.clone()));

    // Already in view: it scrolls to the section and asks nothing more; the
    // header has the focus again.
    press(cx, opened.window, "tab");
    click(cx, opened.window, TOOL_SECRETS_ID);
    assert_eq!(calls(&opened), [SecretCall::Refresh, SecretCall::Refresh]);
    assert!(focused(cx, opened.window, header));
}

#[gpui_kit::test]
fn a_runtime_on_another_machine_shows_its_daemon_s_section_the_same_way(cx: &mut TestAppContext) {
    let opened = open_with(cx, Some(design_overview()), true, true);
    assert!(opened
        .state
        .read_with(cx, |state, _| state.workspace_is_remote()));
    assert_design_section(cx, &opened);
    says_nothing_of_this_computer(cx, opened.window);
}

// ---- The form: Change, Add variable; Remove ------------------------------------

fn press(cx: &mut TestAppContext, window: WindowHandle<Root>, key: &str) {
    with_window(cx, window, |window, cx| window.press(key, cx));
    frame(cx, window);
}

/// A field's accessible name and its placeholder.
fn field_names(
    cx: &mut TestAppContext,
    window: WindowHandle<Root>,
    id: &'static str,
) -> (Option<String>, Option<String>) {
    with_window(cx, window, |window, _| {
        let field = window.find(id);
        (
            field.label().map(str::to_owned),
            field.placeholder().map(str::to_owned),
        )
    })
}

fn focused(cx: &mut TestAppContext, window: WindowHandle<Root>, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    with_window(cx, window, |window, _| {
        window.try_find(id).and_then(|element| element.focused()) == Some(true)
    })
}

/// The form's "Points to" as drawn: each choice's label, whether it is
/// checked and whether it is disabled.
fn points_to(cx: &mut TestAppContext, window: WindowHandle<Root>) -> Vec<(String, bool, bool)> {
    with_window(cx, window, |window, _| {
        window
            .within(POINTS_TO_ID)
            .find_all_by_role(Role::RadioButton)
            .iter()
            .map(|radio| {
                (
                    radio.label().unwrap_or_default().to_owned(),
                    radio.checked() == Some(true),
                    radio.disabled() == Some(true),
                )
            })
            .collect()
    })
}

/// The labels of the choices, and the one checked.
fn choices(cx: &mut TestAppContext, window: WindowHandle<Root>) -> (Vec<String>, String) {
    let drawn = points_to(cx, window);
    let checked: Vec<String> = drawn
        .iter()
        .filter(|(_, checked, _)| *checked)
        .map(|(label, _, _)| label.clone())
        .collect();
    assert_eq!(checked.len(), 1, "one choice checked: {drawn:?}");
    (
        drawn.into_iter().map(|(label, _, _)| label).collect(),
        checked[0].clone(),
    )
}

/// Clicks the choice labelled `label` of the form's "Points to".
fn choose(cx: &mut TestAppContext, window: WindowHandle<Root>, label: &str) {
    with_window(cx, window, |window, cx| {
        let target = window.within(POINTS_TO_ID).find_by_label(label);
        window
            .within(POINTS_TO_ID)
            .click(target.path().last().unwrap().clone(), cx);
    });
    frame(cx, window);
}

/// How many forms are drawn, and how many text fields the one form holds.
fn form_fields(cx: &mut TestAppContext, window: WindowHandle<Root>) -> (usize, usize) {
    with_window(cx, window, |window, _| {
        (
            window.find_all(SECRET_FORM_ID).len(),
            window
                .within(SECRET_FORM_ID)
                .find_all_by_role(Role::TextInput)
                .len(),
        )
    })
}

/// Whether every button and choice of the open form waits (`true`) or none
/// does; panics on a mix. (An input exposes no disabled flag: see
/// [`assert_typing_waits`].)
fn form_waits(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    let mut states: Vec<(String, bool)> = [SECRET_SAVE_ID, SECRET_CANCEL_ID]
        .into_iter()
        .map(|id| (id.to_owned(), disabled(cx, window, id)))
        .collect();
    states.extend(
        points_to(cx, window)
            .into_iter()
            .map(|(label, _, disabled)| (label, disabled)),
    );
    let first = states[0].1;
    assert!(
        states.iter().all(|(_, state)| *state == first),
        "some of the form waits, some not: {states:?}"
    );
    first
}

/// Types into the field, which has the focus, while the form waits: the
/// field takes nothing.
fn assert_typing_waits(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    assert!(focused(cx, window, SECRET_FIELD_INPUT_ID));
    let before = value_of(cx, window, SECRET_FIELD_INPUT_ID);
    with_window(cx, window, |window, cx| window.input("Z", cx));
    frame(cx, window);
    assert_eq!(
        value_of(cx, window, SECRET_FIELD_INPUT_ID),
        before,
        "the field waits"
    );
}

/// The daemon's answer to a set of the agent's variable `name`.
fn set_answer(name: &str, origin: SecretOrigin) -> SecretReply {
    SecretReply::Variable(agent_variable(name, origin))
}

/// The daemon's answer to a set or a remove of a plugin's secret.
fn status_answer(key: &str, label: &str, origin: SecretOrigin) -> SecretReply {
    SecretReply::Status(SecretStatus {
        key: key.into(),
        label: label.into(),
        help: None,
        origin,
        state: SecretState::Unchecked,
        message: None,
        checked_at: None,
        git_hosts: Vec::new(),
    })
}

/// The design's overview without its variable `name`, as after its Remove.
fn without_variable(name: &str) -> SecretsOverview {
    let mut overview = design_overview();
    overview.agent_env.retain(|variable| variable.name != name);
    overview
}

fn set_variable(name: &str, pointer: PointerInput) -> SecretCall {
    SecretCall::SetVariable {
        name: name.into(),
        pointer,
    }
}

fn env_pointer(name: &str) -> PointerInput {
    PointerInput::Env { name: name.into() }
}

const VARIABLE_CHOICE: &str = "A variable of the daemon";

#[gpui_kit::test]
fn change_opens_the_form_from_the_row_and_save_sends_its_pointer(cx: &mut TestAppContext) {
    // Review Focus 2.
    let opened = open(cx, Some(design_overview()));
    let window = opened.window;
    let gh = variable("GH_TOKEN");
    assert!(!is_shown(cx, window, SECRET_FORM_ID), "no form at first");

    // Change on GH_TOKEN: the form under its row, from the row's pointer.
    click(cx, window, secret_change_id(&gh));
    with_window(cx, window, |window, _| {
        let form = window.find(SECRET_FORM_ID);
        let row = window.find(secret_row_id(&gh));
        assert_eq!(form.role(), Some(Role::Group));
        assert_eq!(form.label(), Some("Change GH_TOKEN"));
        assert!(form.path().starts_with(row.path()), "in GH_TOKEN's row");
        let change = window.find(secret_change_id(&gh)).bounds();
        assert!(change.origin.y < form.bounds().origin.y, "under the row");
        let group = window.find(POINTS_TO_ID);
        assert_eq!(group.role(), Some(Role::RadioGroup));
        assert_eq!(group.label(), Some("Points to"));
        // Top to bottom: the choice, the note, the field, Save and Cancel.
        let y = |id: &'static str| window.find(id).bounds().origin.y;
        assert!(y(POINTS_TO_ID) < y(SECRET_FORM_NOTE_ID));
        assert!(y(SECRET_FORM_NOTE_ID) < y(SECRET_FIELD_INPUT_ID));
        assert!(y(SECRET_FIELD_INPUT_ID) < y(SECRET_SAVE_ID));
        for id in [
            POINTS_TO_ID,
            SECRET_FORM_NOTE_ID,
            SECRET_FIELD_INPUT_ID,
            SECRET_SAVE_ID,
            SECRET_CANCEL_ID,
        ] {
            assert!(window.find(id).path().starts_with(form.path()), "{id}");
        }
        // Its first field has the focus.
        assert_eq!(window.find(SECRET_FIELD_INPUT_ID).focused(), Some(true));
    });
    assert_eq!(
        choices(cx, window),
        (
            vec![VARIABLE_CHOICE.to_owned(), "Fake Vault".to_owned()],
            "Fake Vault".to_owned()
        )
    );
    assert_eq!(
        field_names(cx, window, SECRET_FIELD_INPUT_ID),
        (Some("Path".into()), Some("team/github-token".into()))
    );
    assert_eq!(
        value_of(cx, window, SECRET_FIELD_INPUT_ID),
        "team/github-token"
    );
    assert!(!is_shown(cx, window, SECRET_NAME_INPUT_ID));
    assert_eq!(form_fields(cx, window), (1, 1), "one form, one field");
    assert_eq!(
        label_of(cx, window, SECRET_FORM_NOTE_ID).as_deref(),
        Some(COMMAND_BY_HAND_NOTE)
    );
    assert!(
        !is_shown(cx, window, SECRET_REMOTE_NOTE_ID),
        "this computer"
    );
    assert!(!is_shown(cx, window, SECRET_FIELD_PROBLEM_ID));
    assert!(!is_shown(cx, window, SECRET_FORM_ERROR_ID));
    assert_eq!(
        label_of(cx, window, SECRET_SAVE_ID).as_deref(),
        Some("Save")
    );
    assert_eq!(
        label_of(cx, window, SECRET_CANCEL_ID).as_deref(),
        Some("Cancel")
    );
    assert!(!form_waits(cx, window));
    assert!(calls(&opened).is_empty(), "opening sends nothing");

    // The variable chosen: its label and placeholder; the text stays.
    choose(cx, window, VARIABLE_CHOICE);
    assert_eq!(choices(cx, window).1, VARIABLE_CHOICE);
    assert_eq!(
        field_names(cx, window, SECRET_FIELD_INPUT_ID),
        (
            Some("Variable name".into()),
            Some("SMITHAGENTS_SECRET_WORK_NPM".into())
        )
    );
    assert_eq!(
        value_of(cx, window, SECRET_FIELD_INPUT_ID),
        "team/github-token"
    );
    type_into(
        cx,
        window,
        SECRET_FIELD_INPUT_ID,
        "SMITHAGENTS_SECRET_A1_PANE",
    );
    let idle_width = bounds(cx, window, SECRET_SAVE_ID).size.width;

    // Save: the form waits, Save with its spinner, until the answer.
    click(cx, window, SECRET_SAVE_ID);
    assert_eq!(
        calls(&opened),
        [set_variable(
            "GH_TOKEN",
            env_pointer("SMITHAGENTS_SECRET_A1_PANE")
        )]
    );
    assert!(form_waits(cx, window));
    assert_typing_waits(cx, window);
    assert!(
        bounds(cx, window, SECRET_SAVE_ID).size.width > idle_width,
        "Save shows its spinner"
    );
    assert!(edits_disabled(cx, &opened, &design_rows()));
    assert!(
        disabled(cx, window, SECRETS_CHECK_ID),
        "one command at a time"
    );
    click(cx, window, SECRET_SAVE_ID);
    press(cx, window, "enter");
    assert_eq!(calls(&opened).len(), 1, "a second Save waits");
    // The answer closes the form; the row changes with the overview only.
    opened
        .fake
        .answer(set_answer("GH_TOKEN", env("SMITHAGENTS_SECRET_A1_PANE")));
    frame(cx, window);
    assert!(!is_shown(cx, window, SECRET_FORM_ID));
    assert!(
        focused(cx, window, secret_change_id(&gh)),
        "the focus is back on Change"
    );
    assert!(!edits_disabled(cx, &opened, &design_rows()));
    assert!(!disabled(cx, window, SECRETS_CHECK_ID));
    assert_eq!(
        label_of(cx, window, secret_origin_id(&gh)).as_deref(),
        Some("Fake Vault: team/github-token"),
        "nothing is optimistic"
    );

    // GitHub's token, from its plugin's command: the variable or Fake Vault,
    // starting on the variable, empty.
    let github = plugin_secret("github", "token");
    click(cx, window, secret_change_id(&github));
    assert_eq!(
        choices(cx, window),
        (
            vec![VARIABLE_CHOICE.to_owned(), "Fake Vault".to_owned()],
            VARIABLE_CHOICE.to_owned()
        )
    );
    assert_eq!(value_of(cx, window, SECRET_FIELD_INPUT_ID), "");
    assert!(disabled(cx, window, SECRET_SAVE_ID), "an empty field");
    with_window(cx, window, |window, _| {
        let form = window.find(SECRET_FORM_ID);
        assert_eq!(form.label(), Some("Change GitHub sign-in"));
        assert!(form
            .path()
            .starts_with(window.find(secret_row_id(&github)).path()));
    });
    // Fake Vault's own secret: the variable only.
    let config = plugin_secret("fake-vault", "config");
    click(cx, window, secret_change_id(&config));
    assert_eq!(
        choices(cx, window),
        (vec![VARIABLE_CHOICE.to_owned()], VARIABLE_CHOICE.to_owned())
    );
    assert_eq!(form_fields(cx, window), (1, 1));

    // Change on NPM_TOKEN while GH_TOKEN's form is open: one form, NPM_TOKEN's;
    // what was typed is gone.
    click(cx, window, secret_change_id(&gh));
    type_into(cx, window, SECRET_FIELD_INPUT_ID, "team/a1-typed");
    let npm = variable("NPM_TOKEN");
    click(cx, window, secret_change_id(&npm));
    assert_eq!(form_fields(cx, window), (1, 1));
    with_window(cx, window, |window, _| {
        assert!(window
            .find(SECRET_FORM_ID)
            .path()
            .starts_with(window.find(secret_row_id(&npm)).path()));
    });
    assert_eq!(choices(cx, window).1, VARIABLE_CHOICE);
    assert_eq!(
        value_of(cx, window, SECRET_FIELD_INPUT_ID),
        "SMITHAGENTS_SECRET_WORK_NPM"
    );
    click(cx, window, secret_change_id(&gh));
    assert_eq!(
        value_of(cx, window, SECRET_FIELD_INPUT_ID),
        "team/github-token"
    );
    assert_eq!(calls(&opened).len(), 1, "opening and closing send nothing");
}

#[gpui_kit::test]
fn the_daemon_s_warning_never_stops_a_save(cx: &mut TestAppContext) {
    let opened = open(cx, Some(warned_overview()));
    let window = opened.window;
    let gateway = variable("GATEWAY_URL");
    click(cx, window, secret_change_id(&gateway));
    assert_eq!(
        value_of(cx, window, SECRET_FIELD_INPUT_ID),
        "A1_GATEWAY_URL"
    );
    // The form shows no warning of its own; the row's stays the daemon's.
    let in_form = texts_within(cx, window, SECRET_FORM_ID);
    assert!(!in_form.is_empty());
    for text in &in_form {
        assert!(!text.contains(DAEMON_WARNING), "the form says {text:?}");
    }
    with_window(cx, window, |window, _| {
        assert_eq!(window.find_all(secret_warning_id(&gateway)).len(), 1);
        assert!(!window
            .find(secret_warning_id(&gateway))
            .path()
            .starts_with(window.find(SECRET_FORM_ID).path()));
    });
    type_into(cx, window, SECRET_FIELD_INPUT_ID, "A1_OTHER_GATEWAY");
    assert!(!disabled(cx, window, SECRET_SAVE_ID));
    click(cx, window, SECRET_SAVE_ID);
    assert_eq!(
        calls(&opened),
        [set_variable("GATEWAY_URL", env_pointer("A1_OTHER_GATEWAY"))]
    );
}

/// The daemon's refusal of a name that is its own.
const RESERVED_NAME: &str = "The names SMITHAGENTS_*, LD_*, DYLD_*, PATH and HOME are the \
                             daemon's: an agent's variable cannot have one.";

#[gpui_kit::test]
fn add_variable_asks_for_a_name_and_a_refusal_keeps_what_was_typed(cx: &mut TestAppContext) {
    // Review Focus 2.
    let opened = open(cx, Some(design_overview()));
    let window = opened.window;

    // The form under Add variable: the Name, then the choice and the field.
    click(cx, window, ADD_VARIABLE_ID);
    with_window(cx, window, |window, _| {
        let form = window.find(SECRET_FORM_ID);
        assert_eq!(form.role(), Some(Role::Group));
        assert_eq!(form.label(), Some("Add variable"));
        assert!(form
            .path()
            .starts_with(window.find(AGENT_ENV_GROUP_ID).path()));
        let y = |id: &'static str| window.find(id).bounds().origin.y;
        assert!(y(ADD_VARIABLE_ID) < y(SECRET_FORM_ID), "under Add variable");
        assert!(y(SECRET_NAME_INPUT_ID) < y(POINTS_TO_ID));
        assert!(y(POINTS_TO_ID) < y(SECRET_FIELD_INPUT_ID));
        assert_eq!(
            window.find(SECRET_NAME_INPUT_ID).focused(),
            Some(true),
            "the Name has the focus"
        );
    });
    assert_eq!(form_fields(cx, window), (1, 2), "the Name and the field");
    assert_eq!(
        field_names(cx, window, SECRET_NAME_INPUT_ID),
        (Some("Name".into()), Some("GH_TOKEN".into()))
    );
    assert_eq!(
        field_names(cx, window, SECRET_FIELD_INPUT_ID),
        (
            Some("Variable name".into()),
            Some("SMITHAGENTS_SECRET_WORK_NPM".into())
        )
    );
    assert_eq!(
        choices(cx, window),
        (
            vec![VARIABLE_CHOICE.to_owned(), "Fake Vault".to_owned()],
            VARIABLE_CHOICE.to_owned()
        )
    );
    // Save waits for both, each trimmed.
    assert!(disabled(cx, window, SECRET_SAVE_ID));
    type_into(cx, window, SECRET_NAME_INPUT_ID, "PATH");
    assert!(disabled(cx, window, SECRET_SAVE_ID), "no pointer yet");
    type_into(cx, window, SECRET_FIELD_INPUT_ID, "SMITHAGENTS_SECRET_A1_X");
    assert!(!disabled(cx, window, SECRET_SAVE_ID));
    type_into(cx, window, SECRET_NAME_INPUT_ID, "   ");
    assert!(disabled(cx, window, SECRET_SAVE_ID), "a blank name");
    type_into(cx, window, SECRET_NAME_INPUT_ID, " PATH ");
    // Enter in the Name saves too.
    press(cx, window, "enter");
    assert_eq!(
        calls(&opened),
        [set_variable("PATH", env_pointer("SMITHAGENTS_SECRET_A1_X"))]
    );
    opened.fake.answer(SecretReply::Failed(api_error(
        400,
        "invalid_variable",
        RESERVED_NAME,
    )));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, SECRET_FORM_ERROR_ID).as_deref(),
        Some(RESERVED_NAME)
    );
    with_window(cx, window, |window, _| {
        let error = window.find(SECRET_FORM_ERROR_ID);
        assert_eq!(error.role(), Some(Role::Status));
        assert!(error.path().starts_with(window.find(SECRET_FORM_ID).path()));
        assert!(window.find(SECRET_SAVE_ID).bounds().origin.y < error.bounds().origin.y);
    });
    assert_eq!(value_of(cx, window, SECRET_NAME_INPUT_ID), " PATH ");
    assert_eq!(
        value_of(cx, window, SECRET_FIELD_INPUT_ID),
        "SMITHAGENTS_SECRET_A1_X"
    );
    assert!(!form_waits(cx, window));
    // Typing clears it.
    type_into(cx, window, SECRET_NAME_INPUT_ID, "A1_WORK_NPM");
    assert!(!is_shown(cx, window, SECRET_FORM_ERROR_ID));

    // A Save not answered: the form stays, with what was typed.
    click(cx, window, SECRET_SAVE_ID);
    assert_eq!(calls(&opened).len(), 2);
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_millis(100));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, SECRET_FORM_ERROR_ID).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    assert!(!form_waits(cx, window));
    assert_eq!(value_of(cx, window, SECRET_NAME_INPUT_ID), "A1_WORK_NPM");
    // Its answer, coming after all, never closes the form.
    opened
        .fake
        .answer(set_answer("A1_WORK_NPM", env("SMITHAGENTS_SECRET_A1_X")));
    frame(cx, window);
    assert!(is_shown(cx, window, SECRET_FORM_ID));
    assert_eq!(
        label_of(cx, window, SECRET_FORM_ERROR_ID).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );

    // Enter in the field saves; the answer closes the form, and the focus
    // goes back to Add variable.
    with_window(cx, window, |window, cx| {
        window.click(SECRET_FIELD_INPUT_ID, cx)
    });
    press(cx, window, "enter");
    assert_eq!(
        calls(&opened)[2],
        set_variable("A1_WORK_NPM", env_pointer("SMITHAGENTS_SECRET_A1_X"))
    );
    opened
        .fake
        .answer(set_answer("A1_WORK_NPM", env("SMITHAGENTS_SECRET_A1_X")));
    frame(cx, window);
    assert!(!is_shown(cx, window, SECRET_FORM_ID));
    assert!(focused(cx, window, ADD_VARIABLE_ID));

    // Escape in a field closes the form, and so does Cancel; nothing more is
    // sent, and the focus goes back to Add variable.
    click(cx, window, ADD_VARIABLE_ID);
    type_into(cx, window, SECRET_NAME_INPUT_ID, "A1_ESCAPED");
    press(cx, window, "escape");
    assert!(!is_shown(cx, window, SECRET_FORM_ID));
    assert!(focused(cx, window, ADD_VARIABLE_ID));
    click(cx, window, ADD_VARIABLE_ID);
    assert_eq!(value_of(cx, window, SECRET_NAME_INPUT_ID), "", "a new form");
    type_into(
        cx,
        window,
        SECRET_FIELD_INPUT_ID,
        "SMITHAGENTS_SECRET_A1_CANCELLED",
    );
    click(cx, window, SECRET_CANCEL_ID);
    assert!(!is_shown(cx, window, SECRET_FORM_ID));
    assert!(focused(cx, window, ADD_VARIABLE_ID));
    assert_eq!(calls(&opened).len(), 3);
}

#[gpui_kit::test]
fn a_pointer_that_would_not_show_as_typed_is_never_sent(cx: &mut TestAppContext) {
    let opened = open(cx, Some(design_overview()));
    let window = opened.window;
    click(cx, window, ADD_VARIABLE_ID);
    type_into(cx, window, SECRET_NAME_INPUT_ID, "A1_HIDDEN");

    // A zero-width space pasted with the name: the sentence under the field,
    // live, and Save off, saying why.
    type_into(
        cx,
        window,
        SECRET_FIELD_INPUT_ID,
        "SMITHAGENTS_SECRET_A1_X\u{200B}",
    );
    assert_eq!(
        label_of(cx, window, SECRET_FIELD_PROBLEM_ID).as_deref(),
        Some(POINTER_NOT_AS_TYPED)
    );
    with_window(cx, window, |window, _| {
        let problem = window.find(SECRET_FIELD_PROBLEM_ID);
        assert_eq!(problem.role(), Some(Role::Status));
        assert!(problem
            .path()
            .starts_with(window.find(SECRET_FORM_ID).path()));
        let y = |id: &'static str| window.find(id).bounds().origin.y;
        assert!(y(SECRET_FIELD_INPUT_ID) < y(SECRET_FIELD_PROBLEM_ID));
        assert!(y(SECRET_FIELD_PROBLEM_ID) < y(SECRET_SAVE_ID));
        let save = window.find(SECRET_SAVE_ID);
        assert_eq!(save.disabled(), Some(true));
        assert_eq!(save.description(), Some(POINTER_NOT_AS_TYPED));
    });
    assert!(!is_shown(cx, window, SECRET_FORM_ERROR_ID), "not an error");
    click(cx, window, SECRET_SAVE_ID);
    press(cx, window, "enter");
    assert!(calls(&opened).is_empty(), "neither Save nor Enter sends it");
    // Typing does not take it away; removing the character does.
    with_window(cx, window, |window, cx| window.input("Y", cx));
    frame(cx, window);
    assert!(is_shown(cx, window, SECRET_FIELD_PROBLEM_ID));
    press(cx, window, "backspace");
    press(cx, window, "backspace");
    assert_eq!(
        value_of(cx, window, SECRET_FIELD_INPUT_ID),
        "SMITHAGENTS_SECRET_A1_X"
    );
    assert!(!is_shown(cx, window, SECRET_FIELD_PROBLEM_ID));
    assert!(!disabled(cx, window, SECRET_SAVE_ID));
    with_window(cx, window, |window, _| {
        assert_eq!(window.find(SECRET_SAVE_ID).description(), None);
    });

    // Two spaces in a row in a reference: the same.
    choose(cx, window, "Fake Vault");
    type_into(cx, window, SECRET_FIELD_INPUT_ID, "team/a1  ref");
    assert!(is_shown(cx, window, SECRET_FIELD_PROBLEM_ID));
    assert!(disabled(cx, window, SECRET_SAVE_ID));
    press(cx, window, "enter");
    assert!(calls(&opened).is_empty());
    type_into(cx, window, SECRET_FIELD_INPUT_ID, " team/a1 ref ");
    assert!(!is_shown(cx, window, SECRET_FIELD_PROBLEM_ID));
    press(cx, window, "enter");
    assert_eq!(
        calls(&opened),
        [set_variable(
            "A1_HIDDEN",
            PointerInput::Provider {
                provider: "fake-vault".into(),
                reference: "team/a1 ref".into(),
            }
        )]
    );
}

#[gpui_kit::test]
fn the_choice_in_effect_follows_the_overview_and_is_what_save_sends(cx: &mut TestAppContext) {
    // A provider no longer listed reads as the variable: the radio, the
    // field's label and the pointer sent never disagree.
    let opened = open(cx, Some(design_overview()));
    let window = opened.window;
    let gh = variable("GH_TOKEN");
    click(cx, window, secret_change_id(&gh));
    assert_eq!(choices(cx, window).1, "Fake Vault");

    let mut unlisted = design_overview();
    unlisted.providers.clear();
    dispatch(cx, &opened, Action::SecretsLoaded(unlisted.clone()));
    assert_eq!(
        choices(cx, window),
        (vec![VARIABLE_CHOICE.to_owned()], VARIABLE_CHOICE.to_owned())
    );
    assert_eq!(
        field_names(cx, window, SECRET_FIELD_INPUT_ID),
        (
            Some("Variable name".into()),
            Some("SMITHAGENTS_SECRET_WORK_NPM".into())
        )
    );
    assert_eq!(
        value_of(cx, window, SECRET_FIELD_INPUT_ID),
        "team/github-token",
        "the text stays"
    );
    // Listed again: the owner's choice holds again.
    dispatch(cx, &opened, Action::SecretsLoaded(design_overview()));
    assert_eq!(choices(cx, window).1, "Fake Vault");
    assert_eq!(
        field_names(cx, window, SECRET_FIELD_INPUT_ID),
        (Some("Path".into()), Some("team/github-token".into()))
    );
    // Gone again, and saved: the variable it reads as.
    dispatch(cx, &opened, Action::SecretsLoaded(unlisted));
    type_into(
        cx,
        window,
        SECRET_FIELD_INPUT_ID,
        "SMITHAGENTS_SECRET_A1_FALLBACK",
    );
    click(cx, window, SECRET_SAVE_ID);
    assert_eq!(
        calls(&opened),
        [set_variable(
            "GH_TOKEN",
            env_pointer("SMITHAGENTS_SECRET_A1_FALLBACK")
        )]
    );
}

#[gpui_kit::test]
fn remove_is_offered_for_entries_of_the_file_only_and_sends_its_target(cx: &mut TestAppContext) {
    // A question closes at once: no frame of its exit follows.
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx, Some(design_overview()));
    let window = opened.window;
    let (gh, npm) = (variable("GH_TOKEN"), variable("NPM_TOKEN"));
    let github = plugin_secret("github", "token");
    let config = plugin_secret("fake-vault", "config");
    let jira = plugin_secret("jira", "token");
    // A plugin's command and the daemon's variable are no entries of the file.
    assert!(!is_shown(cx, window, secret_remove_id(&github)));
    assert!(!is_shown(cx, window, secret_remove_id(&config)));

    // GH_TOKEN's Remove, while its form is open, once its question goes
    // ahead: one command, and the section waits for it.
    click(cx, window, secret_change_id(&gh));
    let idle_width = bounds(cx, window, secret_remove_id(&gh)).size.width;
    click(cx, window, secret_remove_id(&gh));
    assert!(calls(&opened).is_empty(), "a variable's Remove asks first");
    click(cx, window, SECRET_REMOVE_CONFIRM_ID);
    assert_eq!(
        calls(&opened),
        [SecretCall::RemoveVariable {
            name: "GH_TOKEN".into()
        }]
    );
    assert!(
        bounds(cx, window, secret_remove_id(&gh)).size.width > idle_width,
        "Remove shows its spinner"
    );
    assert!(edits_disabled(cx, &opened, &design_rows()));
    assert!(form_waits(cx, window));
    assert_typing_waits(cx, window);
    assert!(disabled(cx, window, SECRETS_CHECK_ID));
    click(cx, window, secret_remove_id(&npm));
    assert!(
        !dialog_open(cx, window),
        "no question while a command waits"
    );
    assert_eq!(calls(&opened).len(), 1, "one command at a time");
    opened.fake.answer(SecretReply::Removed);
    frame(cx, window);
    assert!(!edits_disabled(cx, &opened, &design_rows()));
    assert!(!is_shown(cx, window, secret_row_error_id(&gh)));
    assert!(
        is_shown(cx, window, secret_row_id(&gh)),
        "nothing is optimistic"
    );
    // The overview without it: the row and its form are gone; the focus,
    // which was in the form, goes to Add variable.
    assert!(focused(cx, window, SECRET_FIELD_INPUT_ID));
    dispatch(
        cx,
        &opened,
        Action::SecretsLoaded(without_variable("GH_TOKEN")),
    );
    assert!(!is_shown(cx, window, secret_row_id(&gh)));
    assert!(!is_shown(cx, window, SECRET_FORM_ID));
    assert!(focused(cx, window, ADD_VARIABLE_ID));

    // Jira's token, from Fake Vault: its plugin and key; a refusal shows in
    // its row.
    opened.fake.queue(SecretReply::Failed(api_error(
        409,
        "secrets_file_unusable",
        FILE_SENTENCE,
    )));
    click(cx, window, secret_remove_id(&jira));
    assert_eq!(
        calls(&opened)[1],
        SecretCall::RemovePlugin {
            plugin_id: "jira".into(),
            key: "token".into()
        }
    );
    assert_eq!(
        label_of(cx, window, secret_row_error_id(&jira)).as_deref(),
        Some(FILE_SENTENCE)
    );
    with_window(cx, window, |window, _| {
        let error = window.find(secret_row_error_id(&jira));
        assert_eq!(error.role(), Some(Role::Status));
        assert!(error
            .path()
            .starts_with(window.find(secret_row_id(&jira)).path()));
    });
    assert!(!edits_disabled(cx, &opened, &[npm.clone(), jira.clone()]));

    // A Remove not answered: "The daemon did not answer" in its row; its
    // answer, coming after all, changes nothing.
    click(cx, window, secret_remove_id(&npm));
    click(cx, window, SECRET_REMOVE_CONFIRM_ID);
    assert_eq!(
        calls(&opened)[2],
        SecretCall::RemoveVariable {
            name: "NPM_TOKEN".into()
        }
    );
    assert!(
        !is_shown(cx, window, secret_row_error_id(&jira)),
        "a new command clears the last line"
    );
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_millis(100));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, secret_row_error_id(&npm)).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    assert!(!edits_disabled(cx, &opened, &[npm.clone(), jira.clone()]));
    opened.fake.answer(SecretReply::Failed(api_error(
        404,
        "variable_not_found",
        "no variable of that name",
    )));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, secret_row_error_id(&npm)).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
}

#[gpui_kit::test]
fn a_lost_link_gives_save_and_remove_up_and_their_answers_never_land(cx: &mut TestAppContext) {
    // Review Focus 5.
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx, Some(design_overview()));
    let window = opened.window;
    let npm = variable("NPM_TOKEN");

    click(cx, window, secret_change_id(&npm));
    type_into(
        cx,
        window,
        SECRET_FIELD_INPUT_ID,
        "SMITHAGENTS_SECRET_A1_DROPPED",
    );
    click(cx, window, SECRET_SAVE_ID);
    assert!(form_waits(cx, window));
    assert_typing_waits(cx, window);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(
        label_of(cx, window, SECRET_FORM_ERROR_ID).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    assert!(!form_waits(cx, window));
    assert_eq!(
        value_of(cx, window, SECRET_FIELD_INPUT_ID),
        "SMITHAGENTS_SECRET_A1_DROPPED"
    );
    opened.fake.answer(set_answer(
        "NPM_TOKEN",
        env("SMITHAGENTS_SECRET_A1_DROPPED"),
    ));
    frame(cx, window);
    assert!(is_shown(cx, window, SECRET_FORM_ID), "the form stays open");
    assert_eq!(
        label_of(cx, window, SECRET_FORM_ERROR_ID).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );

    // Connected again: a Remove, then the link lost while it waits.
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    click(cx, window, SECRET_CANCEL_ID);
    click(cx, window, secret_remove_id(&npm));
    click(cx, window, SECRET_REMOVE_CONFIRM_ID);
    assert_eq!(calls(&opened).len(), 2);
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert_eq!(
        label_of(cx, window, secret_row_error_id(&npm)).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    assert!(!edits_disabled(cx, &opened, &design_rows()));
    opened.fake.answer(SecretReply::Failed(api_error(
        409,
        "secrets_file_unusable",
        FILE_SENTENCE,
    )));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, secret_row_error_id(&npm)).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
}

#[gpui_kit::test]
fn the_form_waits_while_any_secrets_command_runs(cx: &mut TestAppContext) {
    let opened = open(cx, Some(design_overview()));
    let window = opened.window;
    click(cx, window, ADD_VARIABLE_ID);
    type_into(cx, window, SECRET_NAME_INPUT_ID, "A1_WAITING");
    type_into(
        cx,
        window,
        SECRET_FIELD_INPUT_ID,
        "SMITHAGENTS_SECRET_A1_WAITING",
    );
    click(cx, window, SECRETS_CHECK_ID);
    assert_eq!(calls(&opened), [SecretCall::Check]);
    assert!(form_waits(cx, window));
    assert_typing_waits(cx, window);
    // Nothing of the form runs meanwhile: Save, Enter, Escape, a choice.
    click(cx, window, SECRET_SAVE_ID);
    press(cx, window, "enter");
    press(cx, window, "escape");
    choose(cx, window, "Fake Vault");
    assert_eq!(calls(&opened), [SecretCall::Check]);
    assert!(is_shown(cx, window, SECRET_FORM_ID));
    assert_eq!(choices(cx, window).1, VARIABLE_CHOICE);
    opened.fake.answer(SecretReply::Overview(design_overview()));
    frame(cx, window);
    assert!(!form_waits(cx, window));
    assert_eq!(value_of(cx, window, SECRET_NAME_INPUT_ID), "A1_WAITING");

    // While the file cannot be used, Save is off (the daemon would refuse it).
    dispatch(cx, &opened, Action::SecretsLoaded(unusable_overview()));
    assert!(is_shown(cx, window, SECRET_FORM_ID));
    assert!(disabled(cx, window, SECRET_SAVE_ID));
    click(cx, window, SECRET_CANCEL_ID);
    assert!(!is_shown(cx, window, SECRET_FORM_ID));
}

#[gpui_kit::test]
fn a_remove_by_the_keyboard_leaves_the_focus_on_the_nearest_control(cx: &mut TestAppContext) {
    // A question closes at once: no frame of its exit follows.
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx, Some(design_overview()));
    let window = opened.window;
    let npm = variable("NPM_TOKEN");
    // Escape gives the focus back to Change; Tab goes on to Remove.
    click(cx, window, secret_change_id(&npm));
    assert!(focused(cx, window, SECRET_FIELD_INPUT_ID));
    press(cx, window, "escape");
    assert!(focused(cx, window, secret_change_id(&npm)));
    press(cx, window, "tab");
    assert!(focused(cx, window, secret_remove_id(&npm)));
    // Its question: Cancel has the focus; Tab, then Space, goes ahead, and
    // the focus is back on Remove.
    press(cx, window, "enter");
    assert!(dialog_open(cx, window));
    assert!(focused(cx, window, SECRET_REMOVE_CANCEL_ID));
    assert!(calls(&opened).is_empty());
    press(cx, window, "tab");
    assert!(focused(cx, window, SECRET_REMOVE_CONFIRM_ID));
    press(cx, window, "space");
    assert!(!dialog_open(cx, window));
    assert_eq!(
        calls(&opened),
        [SecretCall::RemoveVariable {
            name: "NPM_TOKEN".into()
        }]
    );
    assert!(focused(cx, window, secret_remove_id(&npm)));
    // The overview first, as the link sends it: the variable's row goes
    // with its Remove, and Add variable takes the focus at once; the answer
    // after it changes nothing more.
    dispatch(
        cx,
        &opened,
        Action::SecretsLoaded(without_variable("NPM_TOKEN")),
    );
    assert!(!is_shown(cx, window, secret_row_id(&npm)));
    assert!(focused(cx, window, ADD_VARIABLE_ID));
    opened.fake.answer(SecretReply::Removed);
    frame(cx, window);
    assert!(focused(cx, window, ADD_VARIABLE_ID));

    // A plugin's secret from a provider goes at once and keeps its row, but
    // not its Remove (no entry is left): its Change takes the focus as the
    // overview comes.
    let jira = plugin_secret("jira", "token");
    click(cx, window, secret_change_id(&jira));
    press(cx, window, "escape");
    assert!(focused(cx, window, secret_change_id(&jira)));
    press(cx, window, "tab");
    assert!(focused(cx, window, secret_remove_id(&jira)));
    press(cx, window, "space");
    assert!(!dialog_open(cx, window), "a provider's entry goes at once");
    assert_eq!(
        calls(&opened)[1],
        SecretCall::RemovePlugin {
            plugin_id: "jira".into(),
            key: "token".into()
        }
    );
    let mut removed = without_variable("NPM_TOKEN");
    removed.plugins[2].secrets[0].origin = SecretOrigin::None;
    dispatch(cx, &opened, Action::SecretsLoaded(removed));
    assert!(!is_shown(cx, window, secret_remove_id(&jira)));
    assert!(focused(cx, window, secret_change_id(&jira)));
    opened
        .fake
        .answer(status_answer("token", "Jira sign-in", SecretOrigin::None));
    frame(cx, window);
    assert!(focused(cx, window, secret_change_id(&jira)));

    // The answer first (a fake can): the focus moves as it comes.
    let gh = variable("GH_TOKEN");
    click(cx, window, secret_change_id(&gh));
    press(cx, window, "escape");
    press(cx, window, "tab");
    assert!(focused(cx, window, secret_remove_id(&gh)));
    press(cx, window, "enter");
    press(cx, window, "tab");
    press(cx, window, "space");
    assert_eq!(calls(&opened).len(), 3);
    opened.fake.answer(SecretReply::Removed);
    frame(cx, window);
    assert!(focused(cx, window, ADD_VARIABLE_ID));

    // A refusal leaves the form's controls reachable again by Tab.
    click(cx, window, secret_change_id(&gh));
    opened.fake.queue(SecretReply::Failed(api_error(
        409,
        "secrets_file_unusable",
        FILE_SENTENCE,
    )));
    press(cx, window, "enter");
    assert!(is_shown(cx, window, SECRET_FORM_ERROR_ID));
    assert!(focused(cx, window, SECRET_FIELD_INPUT_ID));
    press(cx, window, "tab");
    assert!(focused(cx, window, SECRET_SAVE_ID));
    press(cx, window, "tab");
    assert!(focused(cx, window, SECRET_CANCEL_ID));
}

#[gpui_kit::test]
fn on_another_machine_the_variable_choice_says_where_its_variables_come_from(
    cx: &mut TestAppContext,
) {
    let opened = open_with(cx, Some(design_overview()), true, true);
    let window = opened.window;
    click(cx, window, ADD_VARIABLE_ID);
    assert_eq!(choices(cx, window).1, VARIABLE_CHOICE);
    assert_eq!(
        label_of(cx, window, SECRET_REMOTE_NOTE_ID).as_deref(),
        Some(REMOTE_VARIABLE_NOTE)
    );
    with_window(cx, window, |window, _| {
        let y = |id: &'static str| window.find(id).bounds().origin.y;
        assert!(y(SECRET_FORM_NOTE_ID) < y(SECRET_REMOTE_NOTE_ID));
        assert!(y(SECRET_REMOTE_NOTE_ID) < y(SECRET_FIELD_INPUT_ID));
    });
    choose(cx, window, "Fake Vault");
    assert!(!is_shown(cx, window, SECRET_REMOTE_NOTE_ID));
    choose(cx, window, VARIABLE_CHOICE);
    assert!(is_shown(cx, window, SECRET_REMOTE_NOTE_ID));
    // GH_TOKEN's form starts on Fake Vault: no note.
    click(cx, window, secret_change_id(&variable("GH_TOKEN")));
    assert!(!is_shown(cx, window, SECRET_REMOTE_NOTE_ID));

    // A Workspace whose runtime is this computer: never drawn.
    let local = open(cx, Some(design_overview()));
    click(cx, local.window, ADD_VARIABLE_ID);
    assert_eq!(choices(cx, local.window).1, VARIABLE_CHOICE);
    assert!(!is_shown(cx, local.window, SECRET_REMOTE_NOTE_ID));
    says_nothing_of_this_computer(cx, local.window);
    choose(cx, local.window, "Fake Vault");
    assert!(!is_shown(cx, local.window, SECRET_REMOTE_NOTE_ID));
}

// ---- What the app could not undo; the lines under the fields ------------------

/// Whether a question is open over the window.
fn dialog_open(cx: &mut TestAppContext, window: WindowHandle<Root>) -> bool {
    with_window(cx, window, |window, cx| window.has_active_dialog(cx))
}

/// The design's overview, with GitHub's token from a command and a variable
/// that assigns Claude Code's sign-in, from a command too.
fn with_commands() -> SecretsOverview {
    let mut overview = design_overview();
    overview.plugins[1].secrets[0].origin = command("/opt/homebrew/bin/gh", 2);
    overview.agent_env.insert(
        0,
        agent_variable(
            "CLAUDE_CODE_OAUTH_TOKEN",
            command("/opt/a1/bin/claude-token", 1),
        ),
    );
    overview
}

#[gpui_kit::test]
fn remove_asks_first_where_the_app_cannot_put_the_entry_back(cx: &mut TestAppContext) {
    // A question closes at once: no frame of its exit follows.
    cx.update(|cx| cx.set_reduce_motion(true));
    let opened = open(cx, Some(with_commands()));
    let window = opened.window;
    let npm = variable("NPM_TOKEN");

    // A variable's Remove asks first: nothing is sent yet, and Cancel has
    // the focus.
    click(cx, window, secret_remove_id(&npm));
    assert!(dialog_open(cx, window));
    assert!(calls(&opened).is_empty());
    for (id, text) in [
        (SECRET_REMOVE_TITLE_ID, "Remove NPM_TOKEN?"),
        (
            SECRET_REMOVE_TEXT_ID,
            "Agents will no longer be given NPM_TOKEN.",
        ),
        (SECRET_REMOVE_CANCEL_ID, "Cancel"),
        (SECRET_REMOVE_CONFIRM_ID, "Remove"),
    ] {
        assert_eq!(label_of(cx, window, id).as_deref(), Some(text), "{id}");
    }
    assert!(focused(cx, window, SECRET_REMOVE_CANCEL_ID));
    // Enter is Cancel; so is Cancel.
    press(cx, window, "enter");
    assert!(!dialog_open(cx, window));
    click(cx, window, secret_remove_id(&npm));
    click(cx, window, SECRET_REMOVE_CANCEL_ID);
    assert!(!dialog_open(cx, window));
    assert!(calls(&opened).is_empty(), "Enter and Cancel remove nothing");
    // Only its Remove goes ahead.
    click(cx, window, secret_remove_id(&npm));
    click(cx, window, SECRET_REMOVE_CONFIRM_ID);
    assert!(!dialog_open(cx, window));
    assert_eq!(
        calls(&opened),
        [SecretCall::RemoveVariable {
            name: "NPM_TOKEN".into()
        }]
    );
    opened.fake.answer(SecretReply::Removed);
    frame(cx, window);

    // A variable that assigns a sign-in, from a command: all three
    // sentences, in order.
    let claude = variable("CLAUDE_CODE_OAUTH_TOKEN");
    click(cx, window, secret_remove_id(&claude));
    assert_eq!(
        label_of(cx, window, SECRET_REMOVE_TITLE_ID).as_deref(),
        Some("Remove CLAUDE_CODE_OAUTH_TOKEN?")
    );
    assert_eq!(
        label_of(cx, window, SECRET_REMOVE_TEXT_ID),
        Some(format!(
            "Agents will no longer be given CLAUDE_CODE_OAUTH_TOKEN. {REMOVE_SIGN_IN_TEXT} \
             {REMOVE_COMMAND_TEXT}"
        ))
    );
    click(cx, window, SECRET_REMOVE_CANCEL_ID);

    // Claude Code's sign-in is assigned to its variables in Sign-ins: the
    // daemon's own sign-in is no longer what the agents fall back on, and
    // the question says what happens.
    let mut kept = one_row();
    kept.sign_ins[0] = claude_row(SignInChoice::Secrets, &["CLAUDE_CODE_OAUTH_TOKEN"]);
    dispatch(cx, &opened, Action::SignInsLoaded(kept));
    click(cx, window, secret_remove_id(&claude));
    assert_eq!(
        label_of(cx, window, SECRET_REMOVE_TEXT_ID),
        Some(format!(
            "Agents will no longer be given CLAUDE_CODE_OAUTH_TOKEN. {} {REMOVE_COMMAND_TEXT}",
            kept_sign_in_remove_text("Claude Code")
        ))
    );
    assert!(!label_of(cx, window, SECRET_REMOVE_TEXT_ID)
        .unwrap_or_default()
        .contains(REMOVE_SIGN_IN_TEXT));
    click(cx, window, SECRET_REMOVE_CANCEL_ID);
    // The machine's own sign-in again: the daemon's sentence is true again.
    dispatch(cx, &opened, Action::SignInsLoaded(one_row()));
    click(cx, window, secret_remove_id(&claude));
    assert!(label_of(cx, window, SECRET_REMOVE_TEXT_ID)
        .unwrap_or_default()
        .contains(REMOVE_SIGN_IN_TEXT));
    click(cx, window, SECRET_REMOVE_CANCEL_ID);

    // A plugin's secret from a command: its plugin, its label, the command.
    let github = plugin_secret("github", "token");
    click(cx, window, secret_remove_id(&github));
    assert_eq!(
        label_of(cx, window, SECRET_REMOVE_TITLE_ID).as_deref(),
        Some("Remove GitHub sign-in?")
    );
    assert_eq!(
        label_of(cx, window, SECRET_REMOVE_TEXT_ID),
        Some(format!(
            "GitHub will no longer get GitHub sign-in from this entry. {REMOVE_COMMAND_TEXT}"
        ))
    );
    click(cx, window, SECRET_REMOVE_CONFIRM_ID);
    assert_eq!(
        calls(&opened)[1],
        SecretCall::RemovePlugin {
            plugin_id: "github".into(),
            key: "token".into()
        }
    );
    opened
        .fake
        .answer(status_answer("token", "GitHub sign-in", SecretOrigin::None));
    frame(cx, window);

    // A plugin's secret from a provider goes at once: its row stays, and
    // Change puts one back.
    let jira = plugin_secret("jira", "token");
    click(cx, window, secret_remove_id(&jira));
    assert!(!dialog_open(cx, window));
    assert_eq!(
        calls(&opened)[2],
        SecretCall::RemovePlugin {
            plugin_id: "jira".into(),
            key: "token".into()
        }
    );
    // While it waits, no Remove asks anything.
    let gh = variable("GH_TOKEN");
    click(cx, window, secret_remove_id(&gh));
    assert!(!dialog_open(cx, window));
    assert_eq!(calls(&opened).len(), 3);
    opened
        .fake
        .answer(status_answer("token", "Jira sign-in", SecretOrigin::None));
    frame(cx, window);

    // The row leaves the overview while its question is open: its Remove
    // then does nothing, and says nothing.
    click(cx, window, secret_remove_id(&gh));
    assert!(dialog_open(cx, window));
    let mut without = with_commands();
    without
        .agent_env
        .retain(|variable| variable.name != "GH_TOKEN");
    dispatch(cx, &opened, Action::SecretsLoaded(without));
    click(cx, window, SECRET_REMOVE_CONFIRM_ID);
    assert!(!dialog_open(cx, window));
    assert_eq!(calls(&opened).len(), 3, "nothing is sent");
    assert!(!is_shown(cx, window, SECRETS_CHECK_ERROR_ID));
    for row in [&npm, &claude, &github, &jira, &gh] {
        assert!(!is_shown(cx, window, secret_row_error_id(row)), "{row:?}");
    }
    assert!(!disabled(cx, window, SECRETS_CHECK_ID), "nothing waits");

    // A row that stays but is no entry of the file any more (removed
    // elsewhere) while its question is open: the same.
    let mut commands = with_commands();
    commands
        .agent_env
        .retain(|variable| variable.name != "GH_TOKEN");
    dispatch(cx, &opened, Action::SecretsLoaded(commands.clone()));
    click(cx, window, secret_remove_id(&github));
    assert!(dialog_open(cx, window));
    commands.plugins[1].secrets[0].origin = SecretOrigin::PluginCommand {
        command: "gh".into(),
        label: "GitHub CLI".into(),
    };
    dispatch(cx, &opened, Action::SecretsLoaded(commands));
    click(cx, window, SECRET_REMOVE_CONFIRM_ID);
    assert!(!dialog_open(cx, window));
    assert_eq!(calls(&opened).len(), 3, "nothing is sent");
    assert!(!is_shown(cx, window, secret_row_error_id(&github)));
}

#[gpui_kit::test]
fn add_variable_never_replaces_a_variable_already_listed(cx: &mut TestAppContext) {
    let opened = open(cx, Some(design_overview()));
    let window = opened.window;
    click(cx, window, ADD_VARIABLE_ID);
    type_into(cx, window, SECRET_FIELD_INPUT_ID, "SMITHAGENTS_SECRET_A1_X");
    type_into(cx, window, SECRET_NAME_INPUT_ID, " GH_TOKEN ");
    let taken = "GH_TOKEN is already a variable: use its Change.";
    assert_eq!(
        label_of(cx, window, SECRET_NAME_PROBLEM_ID).as_deref(),
        Some(taken)
    );
    with_window(cx, window, |window, _| {
        let problem = window.find(SECRET_NAME_PROBLEM_ID);
        assert_eq!(problem.role(), Some(Role::Status));
        assert!(problem
            .path()
            .starts_with(window.find(SECRET_FORM_ID).path()));
        let y = |id: &'static str| window.find(id).bounds().origin.y;
        assert!(y(SECRET_NAME_INPUT_ID) < y(SECRET_NAME_PROBLEM_ID));
        assert!(y(SECRET_NAME_PROBLEM_ID) < y(POINTS_TO_ID));
        let save = window.find(SECRET_SAVE_ID);
        assert_eq!(save.disabled(), Some(true));
        assert_eq!(save.description(), Some(taken));
    });
    // Neither Save nor Enter, in the Name or in the field, sends it.
    click(cx, window, SECRET_SAVE_ID);
    press(cx, window, "enter");
    with_window(cx, window, |window, cx| {
        window.click(SECRET_FIELD_INPUT_ID, cx)
    });
    press(cx, window, "enter");
    assert!(calls(&opened).is_empty());
    assert!(!is_shown(cx, window, SECRET_FORM_ERROR_ID), "not an error");

    // The daemon's names exactly: another case is another variable.
    type_into(cx, window, SECRET_NAME_INPUT_ID, "gh_token");
    assert!(!is_shown(cx, window, SECRET_NAME_PROBLEM_ID));
    assert!(!disabled(cx, window, SECRET_SAVE_ID));
    with_window(cx, window, |window, _| {
        assert_eq!(window.find(SECRET_SAVE_ID).description(), None);
    });
    // A variable listed after the form opened counts, at the next frame.
    let mut later = design_overview();
    later.agent_env.push(agent_variable(
        "gh_token",
        env("SMITHAGENTS_SECRET_A1_LATER"),
    ));
    dispatch(cx, &opened, Action::SecretsLoaded(later));
    assert_eq!(
        label_of(cx, window, SECRET_NAME_PROBLEM_ID).as_deref(),
        Some("gh_token is already a variable: use its Change.")
    );
    assert!(disabled(cx, window, SECRET_SAVE_ID));
    // Gone again: Save sends the new variable.
    dispatch(cx, &opened, Action::SecretsLoaded(design_overview()));
    assert!(!is_shown(cx, window, SECRET_NAME_PROBLEM_ID));
    click(cx, window, SECRET_SAVE_ID);
    assert_eq!(
        calls(&opened),
        [set_variable(
            "gh_token",
            env_pointer("SMITHAGENTS_SECRET_A1_X")
        )]
    );
}

/// Asserts the line under the open form's field: the field takes a
/// pointer, never the secret itself.
fn assert_field_note(cx: &mut TestAppContext, window: WindowHandle<Root>) {
    assert_eq!(
        label_of(cx, window, SECRET_FIELD_NOTE_ID).as_deref(),
        Some(FIELD_NOTE)
    );
    with_window(cx, window, |window, _| {
        assert!(window
            .find(SECRET_FIELD_NOTE_ID)
            .path()
            .starts_with(window.find(SECRET_FORM_ID).path()));
        let y = |id: &'static str| window.find(id).bounds().origin.y;
        assert!(y(SECRET_FIELD_INPUT_ID) < y(SECRET_FIELD_NOTE_ID));
        assert!(y(SECRET_FIELD_NOTE_ID) < y(SECRET_SAVE_ID));
    });
}

#[gpui_kit::test]
fn the_form_says_its_field_is_never_the_secret_itself(cx: &mut TestAppContext) {
    let opened = open(cx, Some(design_overview()));
    let window = opened.window;
    assert!(!is_shown(cx, window, SECRET_FIELD_NOTE_ID), "no form");
    // A provider chosen, the variable chosen, a new variable: always.
    click(cx, window, secret_change_id(&variable("GH_TOKEN")));
    assert_eq!(choices(cx, window).1, "Fake Vault");
    assert_field_note(cx, window);
    choose(cx, window, VARIABLE_CHOICE);
    assert_field_note(cx, window);
    click(cx, window, ADD_VARIABLE_ID);
    assert_field_note(cx, window);
    // Above the line that says the text cannot be shown as typed.
    type_into(
        cx,
        window,
        SECRET_FIELD_INPUT_ID,
        "SMITHAGENTS_SECRET_A1\u{200b}X",
    );
    with_window(cx, window, |window, _| {
        let y = |id: &'static str| window.find(id).bounds().origin.y;
        assert!(y(SECRET_FIELD_NOTE_ID) < y(SECRET_FIELD_PROBLEM_ID));
        assert!(y(SECRET_FIELD_PROBLEM_ID) < y(SECRET_SAVE_ID));
    });
    click(cx, window, SECRET_CANCEL_ID);
    assert!(!is_shown(cx, window, SECRET_FIELD_NOTE_ID));
}

#[gpui_kit::test]
fn a_later_success_clears_a_row_s_failure_and_a_drop_clears_the_check_s_line(
    cx: &mut TestAppContext,
) {
    let opened = open(cx, Some(design_overview()));
    let window = opened.window;
    let jira = plugin_secret("jira", "token");

    // A Remove that gets no answer says so in its row; its late answer is
    // never applied.
    click(cx, window, secret_remove_id(&jira));
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_millis(100));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, secret_row_error_id(&jira)).as_deref(),
        Some(DAEMON_SILENT_TEXT)
    );
    opened
        .fake
        .answer(status_answer("token", "Jira sign-in", SecretOrigin::None));
    frame(cx, window);
    // A check that succeeds clears it.
    click(cx, window, SECRETS_CHECK_ID);
    assert!(
        is_shown(cx, window, secret_row_error_id(&jira)),
        "until then"
    );
    opened.fake.answer(SecretReply::Overview(design_overview()));
    frame(cx, window);
    assert!(!is_shown(cx, window, secret_row_error_id(&jira)));

    // So does a Save that succeeds.
    opened.fake.queue(SecretReply::Failed(api_error(
        409,
        "secrets_file_unusable",
        FILE_SENTENCE,
    )));
    click(cx, window, secret_remove_id(&jira));
    assert_eq!(
        label_of(cx, window, secret_row_error_id(&jira)).as_deref(),
        Some(FILE_SENTENCE)
    );
    let npm = variable("NPM_TOKEN");
    click(cx, window, secret_change_id(&npm));
    type_into(
        cx,
        window,
        SECRET_FIELD_INPUT_ID,
        "SMITHAGENTS_SECRET_A1_SAVED",
    );
    opened
        .fake
        .queue(set_answer("NPM_TOKEN", env("SMITHAGENTS_SECRET_A1_SAVED")));
    click(cx, window, SECRET_SAVE_ID);
    assert!(!is_shown(cx, window, SECRET_FORM_ID));
    assert!(!is_shown(cx, window, secret_row_error_id(&jira)));

    // A check that outlasts the timeout says the daemon goes on, until the
    // connection drops.
    click(cx, window, SECRETS_CHECK_ID);
    cx.executor()
        .advance_clock(TIMEOUT + Duration::from_millis(100));
    frame(cx, window);
    assert_eq!(
        label_of(cx, window, SECRETS_CHECK_ERROR_ID).as_deref(),
        Some(CHECK_GOES_ON_TEXT)
    );
    opened.fake.answer(SecretReply::Overview(design_overview()));
    frame(cx, window);
    assert!(is_shown(cx, window, SECRETS_CHECK_ERROR_ID));
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert!(!is_shown(cx, window, SECRETS_CHECK_ERROR_ID));
    // And a refused check's line goes with the connection too.
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Connected),
    );
    opened.fake.queue(SecretReply::Failed(api_error(
        409,
        "secrets_file_unusable",
        FILE_SENTENCE,
    )));
    click(cx, window, SECRETS_CHECK_ID);
    assert_eq!(
        label_of(cx, window, SECRETS_CHECK_ERROR_ID).as_deref(),
        Some(FILE_SENTENCE)
    );
    dispatch(
        cx,
        &opened,
        Action::ConnectionChanged(Connection::Reconnecting),
    );
    assert!(!is_shown(cx, window, SECRETS_CHECK_ERROR_ID));
}

#[gpui_kit::test]
fn a_save_whose_row_went_while_it_waited_closes_its_form_whatever_the_answer(
    cx: &mut TestAppContext,
) {
    let opened = open(cx, Some(design_overview()));
    let window = opened.window;
    let npm = variable("NPM_TOKEN");
    for refused in [true, false] {
        dispatch(cx, &opened, Action::SecretsLoaded(design_overview()));
        click(cx, window, secret_change_id(&npm));
        type_into(
            cx,
            window,
            SECRET_FIELD_INPUT_ID,
            "SMITHAGENTS_SECRET_A1_GONE",
        );
        press(cx, window, "enter");
        assert!(form_waits(cx, window), "{refused}");
        // The row goes while Save waits: its form is not drawn, and waits.
        dispatch(
            cx,
            &opened,
            Action::SecretsLoaded(without_variable("NPM_TOKEN")),
        );
        assert!(!is_shown(cx, window, SECRET_FORM_ID));
        if refused {
            opened.fake.answer(SecretReply::Failed(api_error(
                400,
                "invalid_variable",
                RESERVED_NAME,
            )));
        } else {
            cx.executor()
                .advance_clock(TIMEOUT + Duration::from_millis(100));
        }
        frame(cx, window);
        // The form closes; the focus, which was in it, goes to Add variable.
        assert!(focused(cx, window, ADD_VARIABLE_ID), "{refused}");
        assert!(!disabled(cx, window, ADD_VARIABLE_ID));
        // The row back: no form of it is left to draw.
        dispatch(cx, &opened, Action::SecretsLoaded(design_overview()));
        assert!(!is_shown(cx, window, SECRET_FORM_ID), "{refused}");
        if !refused {
            // The late answer is never applied.
            opened
                .fake
                .answer(set_answer("NPM_TOKEN", env("SMITHAGENTS_SECRET_A1_GONE")));
            frame(cx, window);
            assert!(!is_shown(cx, window, SECRET_FORM_ID));
        }
    }
    assert_eq!(calls(&opened).len(), 2);
}

#[gpui_kit::test]
fn change_on_the_row_whose_form_is_open_keeps_what_was_typed(cx: &mut TestAppContext) {
    let opened = open(cx, Some(design_overview()));
    let window = opened.window;
    let gh = variable("GH_TOKEN");
    click(cx, window, secret_change_id(&gh));
    type_into(cx, window, SECRET_FIELD_INPUT_ID, "team/a1-typed");
    press(cx, window, "tab");
    assert!(!focused(cx, window, SECRET_FIELD_INPUT_ID));
    // Its Change again: the open form takes the focus, as it was.
    click(cx, window, secret_change_id(&gh));
    assert_eq!(form_fields(cx, window), (1, 1));
    assert!(focused(cx, window, SECRET_FIELD_INPUT_ID));
    assert_eq!(value_of(cx, window, SECRET_FIELD_INPUT_ID), "team/a1-typed");
    // Add variable again, its form open: its Name, as typed.
    click(cx, window, ADD_VARIABLE_ID);
    type_into(cx, window, SECRET_NAME_INPUT_ID, "A1_KEPT");
    press(cx, window, "tab");
    click(cx, window, ADD_VARIABLE_ID);
    assert!(focused(cx, window, SECRET_NAME_INPUT_ID));
    assert_eq!(value_of(cx, window, SECRET_NAME_INPUT_ID), "A1_KEPT");
    assert!(calls(&opened).is_empty());
}

#[gpui_kit::test]
fn the_lines_that_stand_for_what_is_not_there_are_drawn(cx: &mut TestAppContext) {
    // No variable, no plugin that declares a secret, and a provider that
    // cannot be used, with its own sentence.
    let mut bare = design_overview();
    bare.agent_env.clear();
    bare.plugins.clear();
    bare.unused.clear();
    bare.providers[0].usable = false;
    bare.providers[0].message = Some("Fake Vault is turned off".into());
    let opened = open(cx, Some(bare.clone()));
    let window = opened.window;
    for (id, text) in [
        (ElementId::from(AGENT_ENV_EMPTY_ID), NO_VARIABLES_TEXT),
        (NO_PLUGIN_SECRETS_ID.into(), NO_PLUGIN_SECRETS_TEXT),
        (provider_line_id(0), "Fake Vault is turned off"),
    ] {
        assert_eq!(
            label_of(cx, window, id.clone()).as_deref(),
            Some(text),
            "{id:?}"
        );
    }
    with_window(cx, window, |window, _| {
        let env = window.find(AGENT_ENV_GROUP_ID);
        let empty = window.find(AGENT_ENV_EMPTY_ID);
        assert!(empty.path().starts_with(env.path()));
        let y = |id: ElementId| window.find(id).bounds().origin.y;
        assert!(y(AGENT_ENV_NO_WALL_ID.into()) < y(AGENT_ENV_EMPTY_ID.into()));
        assert!(y(AGENT_ENV_EMPTY_ID.into()) < y(ADD_VARIABLE_ID.into()));
        assert!(y(provider_line_id(0)) < y(NO_PLUGIN_SECRETS_ID.into()));
        assert!(window
            .find(NO_PLUGIN_SECRETS_ID)
            .path()
            .starts_with(window.find(section_id(SettingsSection::Secrets)).path()));
    });
    assert!(!is_shown(cx, window, sign_in_line_id(0)));
    // A provider that cannot be used and says nothing.
    bare.providers[0].message = None;
    dispatch(cx, &opened, Action::SecretsLoaded(bare.clone()));
    assert_eq!(
        label_of(cx, window, provider_line_id(0)).as_deref(),
        Some("Fake Vault: not ready")
    );

    // A variable that assigns Claude Code's sign-in: its line, under the
    // variables and above Add variable; no "No variables." any more.
    bare.agent_env.push(agent_variable(
        "CLAUDE_CODE_OAUTH_TOKEN",
        prov("fake-vault", "team/claude"),
    ));
    dispatch(cx, &opened, Action::SecretsLoaded(bare));
    let claude = variable("CLAUDE_CODE_OAUTH_TOKEN");
    assert_eq!(
        label_of(cx, window, sign_in_line_id(0)),
        Some(sign_in_line("Claude Code"))
    );
    assert!(!is_shown(cx, window, sign_in_line_id(1)));
    assert!(!is_shown(cx, window, AGENT_ENV_EMPTY_ID));
    with_window(cx, window, |window, _| {
        let line = window.find(sign_in_line_id(0));
        assert!(line
            .path()
            .starts_with(window.find(AGENT_ENV_GROUP_ID).path()));
        let y = |id: ElementId| window.find(id).bounds().origin.y;
        assert!(y(secret_row_id(&claude)) < y(sign_in_line_id(0)));
        assert!(y(sign_in_line_id(0)) < y(ADD_VARIABLE_ID.into()));
    });
}

#[gpui_kit::test]
fn the_container_push_token_shows_after_the_agent_environment_with_no_edit(
    cx: &mut TestAppContext,
) {
    let opened = open(cx, Some(overview_with_container_git(SecretState::Ok)));
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, CONTAINER_GIT_CAPTION_ID).as_deref(),
        Some(CONTAINER_GIT_CAPTION)
    );
    assert_eq!(
        label_of(cx, window, CONTAINER_GIT_HELP_ID).as_deref(),
        Some(CONTAINER_GIT_HELP)
    );
    assert_eq!(
        label_of(cx, window, CONTAINER_GIT_ORIGIN_ID),
        Some(origin_text(&command("gh", 2), &[]))
    );
    assert_eq!(
        label_of(cx, window, CONTAINER_GIT_STATE_ID).as_deref(),
        Some("Resolves")
    );
    assert!(!is_shown(cx, window, CONTAINER_GIT_MESSAGE_ID));
    assert!(!is_shown(cx, window, CONTAINER_GIT_WARNING_ID));
    let words = texts_within(cx, window, CONTAINER_GIT_ID);
    assert!(
        !words.iter().any(|w| w == CHANGE_LABEL || w == REMOVE_LABEL),
        "{words:?}"
    );
    let (env, git) = (
        bounds(cx, window, AGENT_ENV_GROUP_ID),
        bounds(cx, window, CONTAINER_GIT_ID),
    );
    assert!(env.origin.y < git.origin.y, "after the agent environment");
}

#[gpui_kit::test]
fn the_container_push_token_shows_its_sentence_and_warning_under_it(cx: &mut TestAppContext) {
    let mut overview = overview_with_container_git(SecretState::SignedOut);
    if let Some(token) = overview.container_git.as_mut() {
        token.message = Some("gh has no login on this computer".into());
        token.warning = Some(DAEMON_WARNING.into());
    }
    let opened = open(cx, Some(overview));
    let window = opened.window;
    assert_eq!(
        label_of(cx, window, CONTAINER_GIT_STATE_ID).as_deref(),
        Some("Not signed in")
    );
    assert_eq!(
        label_of(cx, window, CONTAINER_GIT_MESSAGE_ID).as_deref(),
        Some("gh has no login on this computer")
    );
    assert_eq!(
        label_of(cx, window, CONTAINER_GIT_WARNING_ID).as_deref(),
        Some(DAEMON_WARNING)
    );
    let (state, message, warning) = (
        bounds(cx, window, CONTAINER_GIT_STATE_ID),
        bounds(cx, window, CONTAINER_GIT_MESSAGE_ID),
        bounds(cx, window, CONTAINER_GIT_WARNING_ID),
    );
    assert!(state.origin.y < message.origin.y && message.origin.y < warning.origin.y);
    let mark = bounds(cx, window, CONTAINER_GIT_STATE_MARK_ID);
    assert!(
        mark.origin.x < state.origin.x,
        "the state's mark sits before its words"
    );
}

#[gpui_kit::test]
fn a_file_without_the_table_draws_no_push_token(cx: &mut TestAppContext) {
    let opened = open(cx, Some(design_overview()));
    assert!(!is_shown(cx, opened.window, CONTAINER_GIT_ID));
}
