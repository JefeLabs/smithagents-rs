use super::*;

// ---------------------------------------------------------------- errors

/// JSON error `{ "error": <code>, "message": <text> }`.
#[derive(Debug)]
pub struct ApiError {
    pub(super) status: StatusCode,
    /// One of the daemon's own codes (a feedback step's is a `String`).
    pub(super) code: Cow<'static, str>,
    pub(super) message: String,
}

impl ApiError {
    pub(super) fn new(
        status: StatusCode,
        code: impl Into<Cow<'static, str>>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            status,
            code: code.into(),
            message: message.into(),
        }
    }

    pub(super) fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }

    pub(super) fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "missing or invalid bearer token",
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            error: self.code.into_owned(),
            message: self.message,
        };
        (self.status, Json(body)).into_response()
    }
}

impl From<ServiceError> for ApiError {
    fn from(e: ServiceError) -> Self {
        let (status, code) = e.status_and_code();
        if status.is_server_error() {
            tracing::error!("request failed: {}", e.logged());
        }
        Self::new(status, code, e.to_string())
    }
}

impl From<IntentError> for ApiError {
    fn from(e: IntentError) -> Self {
        let (status, code) = e.status_and_code();
        if status.is_server_error() {
            tracing::error!("request failed: {}", e.logged());
        }
        Self::new(status, code, e.to_string())
    }
}

impl From<FeedbackError> for ApiError {
    fn from(e: FeedbackError) -> Self {
        let status = e.status();
        if status.is_server_error() {
            // The system's own words (an `io_error`'s source) go to the log
            // only: the answer is the fixed sentence. A wrapped intent error
            // is logged as the intent service's own are.
            match (&e, std::error::Error::source(&e)) {
                (FeedbackError::Intent(inner), _) => {
                    tracing::error!("request failed: {}", inner.logged());
                }
                (_, Some(source)) => tracing::error!("request failed: {e}: {source}"),
                (_, None) => tracing::error!("request failed: {e}"),
            }
        }
        Self::new(status, e.code().to_owned(), e.to_string())
    }
}

impl From<StoreError> for ApiError {
    fn from(e: StoreError) -> Self {
        ServiceError::Store(e).into()
    }
}

/// Runs `fut` to completion on `tasks` so a dropped request cannot cancel it.
impl<E: Into<ApiError>> From<crate::tasks::DetachedError<E>> for ApiError {
    fn from(e: crate::tasks::DetachedError<E>) -> Self {
        match e {
            crate::tasks::DetachedError::Service(inner) => inner.into(),
            crate::tasks::DetachedError::Panicked | crate::tasks::DetachedError::Cancelled => {
                ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal",
                    "internal error",
                )
            }
        }
    }
}

pub(super) async fn detached<T, E, F>(tasks: &TaskScope, fut: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    E: Into<ApiError> + Send + 'static,
    F: Future<Output = Result<T, E>> + Send + 'static,
{
    tasks.run_detached(fut).await.map_err(ApiError::from)
}

impl From<ManagerError> for ApiError {
    /// For the routes where `Disabled` and `InvalidSettings` have no better
    /// reading than these; the sync route answers them itself.
    fn from(e: ManagerError) -> Self {
        use StatusCode as S;
        match e {
            ManagerError::UnknownPlugin => {
                Self::new(S::NOT_FOUND, "plugin_not_found", "no such plugin")
            }
            ManagerError::UnknownResource => Self::new(
                S::NOT_FOUND,
                "resource_not_found",
                "the plugin has no such resource",
            ),
            ManagerError::Disabled => Self::new(
                S::CONFLICT,
                "plugin_disabled",
                "the plugin is disabled or cannot run",
            ),
            ManagerError::Busy => Self::new(
                S::CONFLICT,
                "sync_in_progress",
                "this resource is syncing now",
            ),
            ManagerError::InvalidSettings(message) => {
                Self::new(S::BAD_REQUEST, "invalid_settings", message)
            }
            ManagerError::NotAllowed => Self::new(
                S::FORBIDDEN,
                "not_allowed",
                "only a built-in plugin's command-line programs can be installed",
            ),
            ManagerError::UnknownCommand => Self::new(
                S::NOT_FOUND,
                "command_not_found",
                "the plugin declares no such command",
            ),
            ManagerError::UnknownTool => Self::new(
                S::NOT_FOUND,
                "tool_not_found",
                "the plugin declares no such tool",
            ),
            ManagerError::NoIconFile => Self::new(
                S::NOT_FOUND,
                "icon_not_found",
                "this icon is not a file the daemon serves: it is a catalog name, \
                 none is named, or its file was refused",
            ),
            ManagerError::InstallInProgress => Self::new(
                S::CONFLICT,
                "install_in_progress",
                "a command-line program is being installed now; try again when it ends",
            ),
            ManagerError::Install(e) => install_error(e),
            // A fixed sentence with an exit status at most: nothing the command
            // printed.
            ManagerError::Command(e) => Self::new(
                S::BAD_GATEWAY,
                "command_failed",
                clean_message(&e.to_string()),
            ),
            // The key and the secrets service's sentence, for the holder of
            // the daemon's token. The sentence can name what secrets.toml
            // points at: it is answered here and never logged.
            ManagerError::CommandSecret { key, sentence } => Self::new(
                S::CONFLICT,
                "plugin_not_ready",
                format!("{key}: {sentence}"),
            ),
            e @ ManagerError::InvalidSort(_) => Self::new(
                S::BAD_REQUEST,
                "invalid_sort",
                clean_message(&e.to_string()),
            ),
            ManagerError::InvalidFilter(e) => Self::new(
                S::BAD_REQUEST,
                "invalid_filter",
                clean_message(&e.to_string()),
            ),
            ManagerError::NotATicket => Self::new(
                S::CONFLICT,
                "not_a_ticket",
                "only a ticket's record can become an intent",
            ),
            ManagerError::UnknownRecord => Self::new(
                S::NOT_FOUND,
                "record_not_found",
                "the plugin has no stored record with that id",
            ),
            ManagerError::Store(StoreError::BadCursor) => {
                Self::new(S::BAD_REQUEST, "bad_cursor", "malformed items cursor")
            }
            // Includes `BadQuery`: the manager checks a listing before the
            // store sees it, so a listing the store refuses after those
            // checks is the daemon's fault, and logged as one.
            ManagerError::Store(e) => {
                tracing::error!("plugin request failed: {e}");
                Self::new(S::INTERNAL_SERVER_ERROR, "internal", "internal error")
            }
            ManagerError::UnknownAction => Self::new(
                S::NOT_FOUND,
                "action_not_found",
                "the plugin declares no such action",
            ),
            ManagerError::InvalidTargets(message) => {
                Self::new(S::BAD_REQUEST, "invalid_targets", message)
            }
            ManagerError::InvalidInputs(message) => {
                Self::new(S::BAD_REQUEST, "invalid_inputs", message)
            }
            ManagerError::ActionInProgress => Self::new(
                S::CONFLICT,
                "action_in_progress",
                "a run of this action on one of these records has not ended",
            ),
            ManagerError::UnknownRun => {
                Self::new(S::NOT_FOUND, "action_run_not_found", "no such action run")
            }
            ManagerError::UnknownBatch => Self::new(
                S::NOT_FOUND,
                "action_batch_not_found",
                "no such batch of action runs",
            ),
            ManagerError::NotCancellable => Self::new(
                S::CONFLICT,
                "not_cancellable",
                "only a run that has not started can be cancelled",
            ),
            ManagerError::NotApprovable => Self::new(
                S::CONFLICT,
                "not_approvable",
                "only a run that awaits a decision can be approved: a proposed run not yet \
                 approved, or a run in conflict that holds a new plan",
            ),
            ManagerError::PlanChanged => Self::new(
                S::CONFLICT,
                "plan_changed",
                "the plan is not the one shown: read the run again and approve what it shows",
            ),
            ManagerError::BadApprovals(message) => {
                Self::new(S::BAD_REQUEST, "bad_request", message)
            }
            // Logged where it was caught, without the panic's text.
            ManagerError::Panicked => {
                Self::new(S::INTERNAL_SERVER_ERROR, "internal", "internal error")
            }
            // The daemon was started with SMITHAGENTS_NO_MISE_INSTALL=1: its
            // sentence says so, and how to install mise.
            ManagerError::MiseTakenAway => {
                Self::new(S::CONFLICT, "mise_missing", crate::plugins::MISE_TAKEN_AWAY)
            }
            // The sentence names a resource and a field or a place of the
            // overrides, never a label or a value.
            ManagerError::InvalidVocabulary(message) => {
                Self::new(S::BAD_REQUEST, "invalid_vocabulary", message)
            }
            // Saved and applied: only the stored values are not rebuilt yet.
            e @ ManagerError::VocabularyNotRebuilt => Self::new(
                S::INTERNAL_SERVER_ERROR,
                "vocabulary_not_rebuilt",
                e.to_string(),
            ),
        }
    }
}

/// The answer to an install mise did not complete. Messages carry mise's
/// exit status at most, never its output.
pub(super) fn install_error(e: InstallError) -> ApiError {
    use smithagents_core::plugin::InstallItem;
    use smithagents_plugin_host::{MiseInstallError, MISE_INSTALL_URL};
    use StatusCode as S;
    // No mise, and none for this kind of machine.
    let mise_missing = |install_url: &str| {
        (
            S::CONFLICT,
            "mise_missing",
            format!(
                "mise is not installed, and SmithAgents has no mise for this kind of machine \
                 ({} {}); install it from {install_url}, then try again",
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
        )
    };
    let (status, code, message) = match e {
        InstallError::NoMiseSpec => (
            S::BAD_REQUEST,
            "no_installer",
            "the command has no mise package to install; see its install hints".to_owned(),
        ),
        InstallError::MiseMissing { install_url } => mise_missing(&install_url),
        InstallError::Failed { status: Some(code) } => (
            S::BAD_GATEWAY,
            "install_failed",
            format!("mise failed with exit status {code}"),
        ),
        InstallError::Failed { status: None } => (
            S::BAD_GATEWAY,
            "install_failed",
            "mise failed without an exit status".to_owned(),
        ),
        InstallError::Timeout => (
            S::BAD_GATEWAY,
            "install_failed",
            "mise did not finish within 10 minutes".to_owned(),
        ),
        // Its sentence names the flag, never the file.
        e @ InstallError::Overridden { .. } => (S::CONFLICT, "command_overridden", e.to_string()),
        // Never answered by the plugin host, which says `MiseMissing`.
        InstallError::MiseInstall(MiseInstallError::NoRelease) => mise_missing(MISE_INSTALL_URL),
        // A fixed sentence: nothing the server sent or mise printed, no path
        // but `~/.local/bin`.
        InstallError::MiseInstall(e) => (S::BAD_GATEWAY, "mise_install_failed", e.to_string()),
        // The failure's own status and code; its message names what stays
        // installed.
        InstallError::AfterInstalling { installed, error } => {
            let failed = install_error(*error);
            let items: Vec<String> = installed.iter().map(InstallItem::said).collect();
            let message = format!(
                "{}. Installed before it failed: {}.",
                failed.message,
                items.join(", ")
            );
            return ApiError::new(failed.status, failed.code, clean_message(&message));
        }
        // Node.js, installed first for an `npm:` spec, failed: its sentence
        // names the command, which was not installed.
        e @ (InstallError::NodeFailed { .. } | InstallError::NodeTimeout { .. }) => {
            (S::BAD_GATEWAY, "install_failed", e.to_string())
        }
    };
    ApiError::new(status, code, clean_message(&message))
}

impl From<SecretsError> for ApiError {
    /// Each message is a fixed sentence or the file's own sentence (a table,
    /// a key or a line, never what a line holds), so it is answered as it
    /// is, to the holder of the daemon's token, and never logged: the log
    /// never holds text from `secrets.toml`, and a table or a key can be a
    /// pasted token. The service logged an `Io`'s kind already.
    fn from(e: SecretsError) -> Self {
        use StatusCode as S;
        let (status, code) = match &e {
            SecretsError::UnknownPlugin => (S::NOT_FOUND, "plugin_not_found"),
            SecretsError::NotDeclared => (S::NOT_FOUND, "secret_not_declared"),
            SecretsError::InvalidPointer(_) => (S::BAD_REQUEST, "invalid_pointer"),
            SecretsError::UnknownProvider => (S::BAD_REQUEST, "unknown_provider"),
            SecretsError::FileUnusable(_) => (S::CONFLICT, "secrets_file_unusable"),
            SecretsError::Io => (S::INTERNAL_SERVER_ERROR, "io_error"),
            SecretsError::InvalidVariable(_) => (S::BAD_REQUEST, "invalid_variable"),
            SecretsError::VariableNotFound => (S::NOT_FOUND, "variable_not_found"),
        };
        Self::new(status, code, e.to_string())
    }
}
