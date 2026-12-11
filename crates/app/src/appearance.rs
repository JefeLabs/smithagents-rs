//! The appearance settings at runtime: the saved [`AppearanceSettings`], the
//! [`ThemeController`] that resolves them against the OS appearance, and the
//! store they are saved to.
//!
//! [`AppearanceRuntime`] is pure (no GPUI): the shell state owns one and
//! applies what it resolves
//! ([`crate::shell_state::ShellState::set_appearance`]). The text size's step
//! and reset ([`step_text_scale`], [`reset_text_scale`]), which the Settings
//! stepper and the shell's keys share, go through that state.

use std::io;
use std::sync::Arc;

use gpui_kit::Context;
use smithagents_theme::state::{AppearanceSettings, ThemeController, ThemeState};
use smithagents_theme::tokens::{Appearance, TextScale, ThemeSet};

use crate::persistence::PersistenceWorker;
use crate::settings::{AppSettingsStore, SETTINGS_FILE_NAME};
use crate::shell_state::AppearanceState;
use crate::view_models::{stepped_text_scale, text_scale_steps};

/// What one settings change did.
#[derive(Debug, Default)]
pub struct AppearanceChange {
    /// The newly resolved theme, when it differs from the one before.
    pub state: Option<ThemeState>,
    /// The changed settings could not be saved. They still apply for this run.
    pub save_error: Option<io::Error>,
}

pub struct AppearanceRuntime {
    set: &'static ThemeSet,
    controller: ThemeController,
    settings: AppearanceSettings,
    /// `None` keeps the settings in memory only.
    store: Option<AppSettingsStore>,
    persistence: Option<Arc<PersistenceWorker>>,
}

impl AppearanceRuntime {
    /// Starts from the settings `store` holds (defaults when it is missing,
    /// empty or corrupt, or when there is no store) and the OS's `system`
    /// appearance.
    pub fn new(
        set: &'static ThemeSet,
        store: Option<AppSettingsStore>,
        system: Appearance,
    ) -> Self {
        let settings = store
            .as_ref()
            .map(AppSettingsStore::load)
            .unwrap_or_default();
        Self {
            set,
            controller: ThemeController::new(set.clone(), settings.clone(), system),
            settings,
            store,
            persistence: None,
        }
    }

    pub fn with_persistence(mut self, persistence: Option<Arc<PersistenceWorker>>) -> Self {
        self.persistence = persistence;
        self
    }

    pub fn set(&self) -> &'static ThemeSet {
        self.set
    }

    /// The user's choices as saved (not resolved: a stale theme id stays).
    pub fn settings(&self) -> &AppearanceSettings {
        &self.settings
    }

    /// The theme the settings resolve to now.
    pub fn state(&self) -> ThemeState {
        self.controller.state()
    }

    /// Takes the user's new `settings`. Changed settings are saved even when
    /// they resolve to the theme already in effect (choosing "Smith Dark"
    /// while "System" shows it is still a choice to remember); unchanged
    /// ones write nothing.
    pub fn update_settings(&mut self, settings: AppearanceSettings) -> AppearanceChange {
        if settings == self.settings {
            return AppearanceChange::default();
        }
        self.settings = settings.clone();
        let state = self.controller.update_settings(settings);
        let save_error = self.store.as_ref().and_then(|store| {
            if let Some(worker) = &self.persistence {
                match store.save_bytes(&self.settings) {
                    Ok(bytes) => {
                        worker.enqueue(
                            store.home().to_path_buf(),
                            SETTINGS_FILE_NAME.to_string(),
                            bytes,
                            Some(Box::new(move |err| {
                                tracing::warn!(kind = ?err.kind(), "cannot save the app settings");
                            })),
                        );
                        None
                    }
                    Err(err) => Some(err),
                }
            } else {
                store.save(&self.settings).err()
            }
        });
        AppearanceChange { state, save_error }
    }

    /// The OS appearance changed; returns the new theme if that changes it
    /// (only while the theme choice is "System").
    pub fn set_system_appearance(&mut self, system: Appearance) -> Option<ThemeState> {
        self.controller.set_system_appearance(system)
    }
}

/// Makes the text one step of the Settings stepper larger (`up`) or smaller,
/// applied and saved as [`AppearanceState::set_appearance`] applies and
/// saves any change. Returns the new scale, or `None` at either end, where
/// nothing changes and nothing is saved.
pub fn step_text_scale(
    appearance: &mut AppearanceState,
    up: bool,
    cx: &mut Context<AppearanceState>,
) -> Option<f64> {
    let steps = text_scale_steps(&appearance.theme_set().base.text_scale);
    let next = stepped_text_scale(&steps, appearance.theme_state().text_scale, up)?;
    set_text_scale(appearance, next, cx);
    Some(next)
}

/// Returns the text to the theme set's default size, clamped into its
/// bounds, applied and saved as [`step_text_scale`] does. Returns the new
/// scale, or `None` when the text is at that size already, where nothing is
/// saved.
pub fn reset_text_scale(
    appearance: &mut AppearanceState,
    cx: &mut Context<AppearanceState>,
) -> Option<f64> {
    let next = default_text_scale(&appearance.theme_set().base.text_scale);
    if appearance.theme_state().text_scale == next {
        return None;
    }
    set_text_scale(appearance, next, cx);
    Some(next)
}

fn set_text_scale(appearance: &mut AppearanceState, next: f64, cx: &mut Context<AppearanceState>) {
    tracing::debug!(next, "text size stepped");
    let settings = AppearanceSettings {
        text_scale: next,
        ..appearance.appearance_settings().clone()
    };
    appearance.set_appearance(settings, cx);
}

/// `scale`'s default clamped into its bounds: 1.0 for a default that is not
/// a number, and the default as it is when the bounds are not finite or are
/// inverted (as [`text_scale_steps`] reads them).
fn default_text_scale(scale: &TextScale) -> f64 {
    let default = if scale.default.is_finite() {
        scale.default
    } else {
        1.0
    };
    if scale.min.is_finite() && scale.max.is_finite() && scale.min <= scale.max {
        default.clamp(scale.min, scale.max)
    } else {
        default
    }
}
