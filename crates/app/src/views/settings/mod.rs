//! The Settings view in the right dock: a scrollable accordion of encapsulated
//! per-section GPUI entities.

mod agent_defaults;
mod appearance;
mod isolation;
mod limits;
mod radio_group;
mod repositories;
mod secrets;
mod sign_in_assign;
mod sign_ins;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::{v_flex, Icon, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, AppContext as _, Context, ElementId, Entity, EventEmitter, FocusHandle,
    Focusable, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window,
};

use crate::secrets_vm::OPEN_SECRETS_LABEL;
use crate::shell::SETTINGS_PANEL;
use crate::shell_state::{AppearanceState, ChromeEvent, ChromeState, RightView, ShellServices};
use crate::view_models::SettingsSection;
use crate::views::pane_heading;
use crate::views::rail::RailEntry;

use agent_defaults::{AgentDefaultsSection, DefaultsCoordinator};
use appearance::AppearanceSection;
use limits::LimitsSection;
use radio_group::Paint;
use repositories::RepositoriesSection;
use sign_ins::SignInsSection;

pub use agent_defaults::{
    queue_limit_item_id, QUEUE_LIMIT_ERROR_ID, QUEUE_LIMIT_HELP, QUEUE_LIMIT_HELP_ID,
    QUEUE_LIMIT_ID, QUEUE_LIMIT_LABEL, QUEUE_LIMIT_LABEL_ID,
};
pub use appearance::{
    init, SelectNextOption, SelectPreviousOption, FONT_LABEL, FONT_OPTIONS_ID, RADIO_KEY_CONTEXT,
    TEXT_SIZE_DOWN_ID, TEXT_SIZE_ID, TEXT_SIZE_LABEL, TEXT_SIZE_UP_ID, TEXT_SIZE_VALUE_ID,
    THEME_LABEL, THEME_OPTIONS_ID,
};
pub use isolation::{
    cpus_item_id, isolation_option_id, memory_item_id, IsolationGroup, BUILD_DESCRIPTION_ID,
    BUILD_IMAGE_ID, CANCEL_BUILD_ID, CONFIRM_BUILD_ID, CPUS_ERROR_ID, CPUS_ID, DELIVERY_NOTE_ID,
    ENGINE_CHECK_ID, ENGINE_ERROR_ID, ENGINE_LINE_ID, IMAGE_ERROR_ID, IMAGE_ROW_ID,
    ISOLATION_ERROR_ID, ISOLATION_GROUP_ID, ISOLATION_HELP_ID, MEMORY_ERROR_ID, MEMORY_ID,
    OWN_IMAGE_ERROR_ID, OWN_IMAGE_ID, OWN_IMAGE_SAVE_ID,
};
pub use limits::{
    limit_error_id, limit_item_id, BUDGETS_HELP_ID, LIMITS_CAPTION_ID, LIMITS_HELP_ID,
    LIMITS_NOW_ID,
};
pub use repositories::{
    repo_meta_tag_id, repo_row_id, repo_source_control_id, repo_switch_error_id, repo_switch_id,
    repo_use_meta_id, ADD_CHOICES_ID, ADD_CHOICES_LABEL, ADD_REPO_ID, BROWSE_REPO_ID, META_TAG,
    REPOS_EMPTY_ID, REPO_LIST_ID, REPO_META_ERROR_ID, REPO_PATH_ERROR_ID, REPO_PATH_INPUT_ID,
    REPO_PATH_LABEL, REPO_PATH_LABEL_ID, TURN_OFF_CANCEL_ID, TURN_OFF_CONFIRM_ID,
    TURN_OFF_DESCRIPTION_ID, TURN_OFF_TITLE_ID,
};
pub use secrets::{
    plugin_group_id, provider_line_id, secret_change_id, secret_message_id, secret_origin_id,
    secret_remove_id, secret_row_error_id, secret_row_id, secret_state_id, secret_state_mark_id,
    secret_warning_id, secret_warning_mark_id, sign_in_line_id, SecretsSection, ADD_VARIABLE_ID,
    AGENT_ENV_EMPTY_ID, AGENT_ENV_GROUP_ID, AGENT_ENV_HELP_ID, AGENT_ENV_INHERITED_ID,
    AGENT_ENV_NO_WALL_ID, CONTAINER_GIT_CAPTION_ID, CONTAINER_GIT_HELP_ID, CONTAINER_GIT_ID,
    CONTAINER_GIT_MESSAGE_ID, CONTAINER_GIT_ORIGIN_ID, CONTAINER_GIT_STATE_ID,
    CONTAINER_GIT_STATE_MARK_ID, CONTAINER_GIT_WARNING_ID, NO_PLUGIN_SECRETS_ID, POINTS_TO_ID,
    PROVIDERS_GROUP_ID, SECRETS_CHECK_ERROR_ID, SECRETS_CHECK_ID, SECRETS_FILE_ID,
    SECRETS_FILE_NOTE_ID, SECRETS_INTRO_ID, SECRETS_UNKNOWN_ID, SECRET_CANCEL_ID,
    SECRET_FIELD_INPUT_ID, SECRET_FIELD_NOTE_ID, SECRET_FIELD_PROBLEM_ID, SECRET_FORM_ERROR_ID,
    SECRET_FORM_ID, SECRET_FORM_NOTE_ID, SECRET_NAME_INPUT_ID, SECRET_NAME_PROBLEM_ID,
    SECRET_REMOTE_NOTE_ID, SECRET_REMOVE_CANCEL_ID, SECRET_REMOVE_CONFIRM_ID,
    SECRET_REMOVE_TEXT_ID, SECRET_REMOVE_TITLE_ID, SECRET_SAVE_ID, UNUSED_LINE_ID,
};

pub use sign_ins::{
    interval_item_id, interval_label, AGENTS_CAPTION, AGENTS_GROUP_ID, ASSIGN_CANCEL_ID,
    ASSIGN_CHOICE_HELP_ID, ASSIGN_ERROR_ID, ASSIGN_FAQ_ID, ASSIGN_FIELD_INPUT_ID,
    ASSIGN_FIELD_NOTE_ID, ASSIGN_FIELD_PROBLEM_ID, ASSIGN_FORM_ID, ASSIGN_HALF_DONE_ID,
    ASSIGN_HOW_ID, ASSIGN_LABEL_HELP_ID, ASSIGN_LABEL_INPUT_ID, ASSIGN_LEAVING_ID,
    ASSIGN_MADE_ON_INPUT_ID, ASSIGN_POINTS_TO_ID, ASSIGN_REMOTE_NOTE_ID, ASSIGN_REMOVES_ID,
    ASSIGN_SAVE_ID, CHECK_EVERY_LABEL, INTERVAL_NOTE, KEEP_FORM_ID, NO_PLUGIN_SIGN_INS_ID,
    NO_PLUGIN_SIGN_INS_TEXT, OTHERS_CAPTION, OTHERS_GROUP_ID, RENEW_FORM_ID, SIGN_INS_CHECK_ALL_ID,
    SIGN_INS_CHECK_ERROR_ID, SIGN_INS_CHECK_EVERY_ID, SIGN_INS_INTERVAL_ID,
    SIGN_INS_INTERVAL_NOTE_ID, SIGN_INS_INTRO, SIGN_INS_INTRO_ID, SIGN_INS_RUNTIME_ID,
    SIGN_INS_UNKNOWN_ID,
};

pub const SETTINGS_TITLE_ID: &str = "settings-title";
pub const SETTINGS_SCROLL_ID: &str = "settings-scroll";

pub fn section_id(section: SettingsSection) -> ElementId {
    ElementId::Name(format!("settings-section-{}", section.as_str()).into())
}

pub fn section_header_id(section: SettingsSection) -> ElementId {
    ElementId::Name(format!("settings-header-{}", section.as_str()).into())
}

pub struct SettingsPane {
    appearance_state: Entity<AppearanceState>,
    chrome: Entity<ChromeState>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    secrets_header_focus: FocusHandle,
    sign_ins_header_focus: FocusHandle,
    appearance: Entity<AppearanceSection>,
    agent_defaults: Entity<AgentDefaultsSection>,
    sign_ins: Entity<SignInsSection>,
    secrets: Entity<SecretsSection>,
    repositories: Entity<RepositoriesSection>,
    limits: Entity<LimitsSection>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsPane {
    pub fn new(services: ShellServices, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let secrets_header_focus = cx.focus_handle();
        let sign_ins_header_focus = cx.focus_handle();
        let coordinator = cx.new(|cx| {
            DefaultsCoordinator::new(services.intents.clone(), services.connection.clone(), cx)
        });
        let appearance = cx.new(|cx| AppearanceSection::new(services.appearance.clone(), cx));
        let isolation =
            cx.new(|cx| IsolationGroup::new(&services, coordinator.clone(), window, cx));
        let agent_defaults = cx.new(|cx| {
            AgentDefaultsSection::new(
                services.appearance.clone(),
                services.intents.clone(),
                coordinator.clone(),
                isolation,
                cx,
            )
        });
        let sign_ins = cx.new(|cx| SignInsSection::new(&services, window, cx));
        let secrets = cx.new(|cx| SecretsSection::new(&services, focus.clone(), window, cx));
        let repositories = cx.new(|cx| {
            RepositoriesSection::new(
                services.appearance.clone(),
                services.agents.clone(),
                services.intents.clone(),
                services.connection.clone(),
                services.meta.clone(),
                window,
                cx,
            )
        });
        let limits = cx.new(|cx| {
            LimitsSection::new(
                services.appearance.clone(),
                services.intents.clone(),
                services.connection.clone(),
                coordinator,
                cx,
            )
        });

        let subscriptions = vec![
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&services.chrome, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &services.chrome,
                window,
                |this, _, event: &ChromeEvent, window, cx| {
                    if let ChromeEvent::FocusSettings(section) = event {
                        this.focus_section(*section, window, cx);
                    }
                },
            ),
        ];

        Self {
            appearance_state: services.appearance,
            chrome: services.chrome,
            focus,
            scroll: ScrollHandle::new(),
            secrets_header_focus,
            sign_ins_header_focus,
            appearance,
            agent_defaults,
            sign_ins,
            secrets,
            repositories,
            limits,
            _subscriptions: subscriptions,
        }
    }

    pub fn secrets_section(&self) -> &Entity<SecretsSection> {
        &self.secrets
    }

    /// Observes all 6 child section entities (`appearance`, `agent_defaults`,
    /// `sign_ins`, `secrets`, `repositories`, `limits`) to verify pure-render
    /// isolation.
    pub fn observe_child_sections(
        &self,
        on_notify: impl Fn() + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        fn watch<T: 'static>(
            entity: &Entity<T>,
            f: impl Fn() + 'static,
            cx: &mut Context<SettingsPane>,
        ) -> Subscription {
            cx.observe(entity, move |_, _, _| f())
        }
        vec![
            watch(&self.appearance, on_notify.clone(), cx),
            watch(&self.agent_defaults, on_notify.clone(), cx),
            watch(&self.sign_ins, on_notify.clone(), cx),
            watch(&self.secrets, on_notify.clone(), cx),
            watch(&self.repositories, on_notify.clone(), cx),
            watch(&self.limits, on_notify, cx),
        ]
    }

    fn focus_section(
        &mut self,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(?section, "focusing a settings section");
        self.scroll.scroll_to_top_of_item(section.index());
        if section == SettingsSection::Repositories {
            self.repositories
                .update(cx, |repo, cx| repo.focus_path_input(window, cx));
        }
        if section == SettingsSection::Secrets {
            self.secrets_header_focus.focus(window, cx);
        }
        if section == SettingsSection::SignIns {
            self.sign_ins_header_focus.focus(window, cx);
        }
        cx.notify();
    }

    fn toggle_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.chrome.update(cx, |chrome, cx| {
            let expanded = chrome.settings_section_expanded(section);
            chrome.set_settings_section_expanded(section, !expanded, cx);
        });
    }

    fn section(
        &self,
        section: SettingsSection,
        content: AnyElement,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let expanded = self.chrome.read(cx).settings_section_expanded(section);
        let title = section.title();
        v_flex()
            .id(section_id(section))
            .role(Role::Group)
            .test_support()
            .aria_label(title)
            .flex_none()
            .w_full()
            .border_b_1()
            .border_color(paint.border)
            .child(
                Button::new(section_header_id(section))
                    .ghost()
                    .small()
                    .w_full()
                    .justify_start()
                    .icon(
                        Icon::new(if expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .text_color(paint.muted_foreground),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(paint.foreground)
                            .child(title),
                    )
                    .accessibility_label(title)
                    .aria_expanded(expanded)
                    .when(section == SettingsSection::Secrets, |header| {
                        header.track_focus(&self.secrets_header_focus)
                    })
                    .when(section == SettingsSection::SignIns, |header| {
                        header.track_focus(&self.sign_ins_header_focus)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_section(section, cx))),
            )
            .when(expanded, |this| {
                this.child(div().w_full().px_3().pt_1().pb_3().child(content))
            })
    }
}

impl BasePanel for SettingsPane {
    fn panel_name(&self) -> &'static str {
        SETTINGS_PANEL
    }

    fn visible(&self, cx: &App) -> bool {
        self.chrome.read(cx).right_view(cx) == RightView::Entry(RailEntry::Settings)
    }

    fn closable(&self, _: &App) -> bool {
        false
    }

    fn zoomable(&self, _: &App) -> bool {
        false
    }
}

impl Panel for SettingsPane {
    fn tab_name(&self, _: &App) -> Option<SharedString> {
        Some("Settings".into())
    }

    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        "Settings"
    }

    fn zoom_control(&self, _: &App) -> Option<PanelControl> {
        None
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }

    fn title_bar(&self, _: &App) -> bool {
        false
    }
}

impl EventEmitter<PanelEvent> for SettingsPane {}

impl Focusable for SettingsPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = Paint::new(self.appearance_state.read(cx).native_theme(), cx);
        let sections: Vec<_> = SettingsSection::ALL
            .into_iter()
            .map(|section| {
                let content = match section {
                    SettingsSection::Appearance => self.appearance.clone().into_any_element(),
                    SettingsSection::AgentDefaults => {
                        self.agent_defaults.clone().into_any_element()
                    }
                    SettingsSection::SignIns => self.sign_ins.clone().into_any_element(),
                    SettingsSection::Secrets => self.secrets.clone().into_any_element(),
                    SettingsSection::Repositories => self.repositories.clone().into_any_element(),
                    SettingsSection::Limits => self.limits.clone().into_any_element(),
                };
                self.section(section, content, &paint, cx)
            })
            .collect();
        v_flex()
            .id(SETTINGS_PANEL)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .bg(paint.surface)
            .text_color(paint.foreground)
            .child(
                pane_heading(SETTINGS_TITLE_ID, "Settings", paint.foreground)
                    .flex_none()
                    .px_3()
                    .pt_3()
                    .pb_2(),
            )
            .child(
                v_flex()
                    .id(SETTINGS_SCROLL_ID)
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(sections),
            )
    }
}

/// "Open Settings, Secrets", a small outline button named by its label, at
/// element id `id`.
pub(crate) fn open_secrets_button(id: &'static str, chrome: &Entity<ChromeState>) -> Button {
    let chrome = chrome.downgrade();
    Button::new(id)
        .label(OPEN_SECRETS_LABEL)
        .outline()
        .small()
        .on_click(move |_, _, cx| {
            tracing::debug!(from = %id, "opening Settings, Secrets");
            let _ = chrome.update(cx, |chrome, cx| {
                chrome.request_settings_focus(SettingsSection::Secrets, cx)
            });
        })
}
