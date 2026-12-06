//! A daemon's monitors, their alerts, and records by shape.

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use smithagents_core::ids::AlertId;
use smithagents_core::monitor::{Alert, Monitor, NewMonitor, ShapeRecords};

use super::Client;
use crate::error::ClientError;

/// Which alerts a listing holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertStates {
    /// Those still going: the daemon's default.
    Open,
    /// Those that recovered, kept for 30 days.
    Recovered,
    /// Both.
    All,
}

impl AlertStates {
    fn name(self) -> &'static str {
        match self {
            AlertStates::Open => "open",
            AlertStates::Recovered => "recovered",
            AlertStates::All => "all",
        }
    }
}

/// What [`Client::alerts`] asks for; every field left `None` is the daemon's
/// default (open alerts, newest first, 100 of them).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AlertFilter {
    pub state: Option<AlertStates>,
    /// Only the alerts of this monitor.
    pub monitor: Option<String>,
    /// Only alerts older than this one: the last of the page before.
    pub before: Option<AlertId>,
    /// At most this many (the daemon holds it to 1 to 500).
    pub limit: Option<u32>,
}

/// What [`Client::records_by_shape`] asks for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShapeQuery {
    /// A shape's name, such as `ticket`.
    pub shape: String,
    /// A filter over the shape's roles, as a JSON object.
    pub filter: Option<Value>,
    /// `title`, `title:desc`, `updated_at` or `updated_at:desc`.
    pub sort: Option<String>,
    /// At most this many (the daemon holds it to 1 to 200).
    pub limit: Option<u32>,
}

/// A mute's body: `{}` for ever, else `{"until": "<time>"}`.
fn mute_body(until: Option<DateTime<Utc>>) -> Value {
    until.map_or_else(|| json!({}), |until| json!({ "until": until }))
}

impl Client {
    /// The daemon's monitors: a plugin's declared ones, then a person's.
    /// `plugin` keeps only that plugin's.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code (the Texts table).
    pub async fn monitors(&self, plugin: Option<&str>) -> Result<Vec<Monitor>, ClientError> {
        let mut url = self.parse_url("/v1/monitors")?;
        if let Some(plugin) = plugin {
            url.query_pairs_mut().append_pair("plugin", plugin);
        }
        self.fetch_read(self.http.get(url)).await
    }

    /// Monitor `id`: a plugin's (`github:review-waiting`) or a person's.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code (the Texts table); and
    /// [`ClientError::InvalidPathSegment`] for an empty, `.` or `..` id.
    pub async fn monitor(&self, id: &str) -> Result<Monitor, ClientError> {
        let url = self.segments_url("/v1/monitors", &[id], &[])?;
        self.fetch_read(self.http.get(url)).await
    }

    /// Makes a person's monitor, which is on and evaluated before this
    /// answers.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code (the Texts table).
    pub async fn create_monitor(&self, new: &NewMonitor) -> Result<Monitor, ClientError> {
        let url = self.url("/v1/monitors");
        self.fetch_mutation(self.http.post(url).json(new)).await
    }

    /// Replaces a person's monitor `id`; a plugin's is not edited.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code (the Texts table); and
    /// [`ClientError::InvalidPathSegment`] for an empty, `.` or `..` id.
    pub async fn update_monitor(&self, id: &str, new: &NewMonitor) -> Result<Monitor, ClientError> {
        let url = self.segments_url("/v1/monitors", &[id], &[])?;
        self.fetch_mutation(self.http.put(url).json(new)).await
    }

    /// Removes a person's monitor `id`, with its alerts.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code (the Texts table); and
    /// [`ClientError::InvalidPathSegment`] for an empty, `.` or `..` id.
    pub async fn delete_monitor(&self, id: &str) -> Result<(), ClientError> {
        let url = self.segments_url("/v1/monitors", &[id], &[])?;
        self.send_mutation(self.http.delete(url)).await
    }

    /// Turns monitor `id` on or off. Turning it off recovers its alerts.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code (the Texts table); and
    /// [`ClientError::InvalidPathSegment`] for an empty, `.` or `..` id.
    pub async fn set_monitor_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<Monitor, ClientError> {
        let verb = if enabled { "enable" } else { "disable" };
        let url = self.segments_url("/v1/monitors", &[id, verb], &[])?;
        self.fetch_mutation(self.http.post(url)).await
    }

    /// Mutes monitor `id` until `until`, or for ever.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code (the Texts table); and
    /// [`ClientError::InvalidPathSegment`] for an empty, `.` or `..` id.
    pub async fn mute_monitor(
        &self,
        id: &str,
        until: Option<DateTime<Utc>>,
    ) -> Result<Monitor, ClientError> {
        let url = self.segments_url("/v1/monitors", &[id, "mute"], &[])?;
        self.fetch_mutation(self.http.post(url).json(&mute_body(until)))
            .await
    }

    /// Ends the mute of monitor `id`.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code (the Texts table); and
    /// [`ClientError::InvalidPathSegment`] for an empty, `.` or `..` id.
    pub async fn unmute_monitor(&self, id: &str) -> Result<Monitor, ClientError> {
        let url = self.segments_url("/v1/monitors", &[id, "unmute"], &[])?;
        self.fetch_mutation(self.http.post(url)).await
    }

    /// One page of the alerts `filter` asks for, newest first.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code (the Texts table).
    pub async fn alerts(&self, filter: &AlertFilter) -> Result<Vec<Alert>, ClientError> {
        let before = filter.before.map(|id| id.to_string());
        let limit = filter.limit.map(|n| n.to_string());
        let params = [
            ("state", filter.state.map(AlertStates::name)),
            ("monitor", filter.monitor.as_deref()),
            ("before", before.as_deref()),
            ("limit", limit.as_deref()),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some((key, value?)))
        .collect::<Vec<_>>();
        let mut url = self.parse_url("/v1/alerts")?;
        // `query_pairs_mut` always adds a `?`, so an unfiltered call would
        // ask `/v1/alerts?`.
        if !params.is_empty() {
            url.query_pairs_mut().extend_pairs(&params);
        }
        self.fetch_read(self.http.get(url)).await
    }

    /// Mutes alert `id` until `until`, or for ever.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code (the Texts table).
    pub async fn mute_alert(
        &self,
        id: AlertId,
        until: Option<DateTime<Utc>>,
    ) -> Result<Alert, ClientError> {
        let url = self.url(&format!("/v1/alerts/{id}/mute"));
        self.fetch_mutation(self.http.post(url).json(&mute_body(until)))
            .await
    }

    /// Ends the mute of alert `id`.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code (the Texts table).
    pub async fn unmute_alert(&self, id: AlertId) -> Result<Alert, ClientError> {
        let url = self.url(&format!("/v1/alerts/{id}/unmute"));
        self.fetch_mutation(self.http.post(url)).await
    }

    /// The first records of a shape over every resource that has it, and the
    /// resources it left out.
    ///
    /// # Errors
    ///
    /// [`ClientError`] when the daemon cannot be reached or answers an
    /// error, with its code (the Texts table).
    pub async fn records_by_shape(&self, query: &ShapeQuery) -> Result<ShapeRecords, ClientError> {
        let filter = query.filter.as_ref().map(Value::to_string);
        let limit = query.limit.map(|n| n.to_string());
        let params = [
            ("shape", Some(query.shape.as_str())),
            ("filter", filter.as_deref()),
            ("sort", query.sort.as_deref()),
            ("limit", limit.as_deref()),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some((key, value?)))
        .collect::<Vec<_>>();
        let mut url = self.parse_url("/v1/records")?;
        url.query_pairs_mut().extend_pairs(&params);
        self.fetch_read(self.http.get(url)).await
    }
}
