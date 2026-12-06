//! The record of the sign-in service: its settings, as one JSON value under
//! the key [`SIGN_INS_KEY`] of the `settings` table. No migration is its own.
//!
//! The record keeps what it does not know: a member a later build wrote is
//! held in [`SignInsRecord::other`] and written back, so a rollback to this
//! build and a write by it drop nothing.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use smithagents_core::sign_ins::{DEFAULT_INTERVAL_MINS, INTERVAL_CHOICES};

use crate::store::{Store, StoreError};

/// The `settings` key the record is stored under.
pub const SIGN_INS_KEY: &str = "sign_ins";
/// The version this build writes.
pub const RECORD_VERSION: u32 = 2;

fn record_version() -> u32 {
    RECORD_VERSION
}

fn default_interval() -> Option<u32> {
    Some(DEFAULT_INTERVAL_MINS)
}

/// The service's settings and whatever else its record holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignInsRecord {
    #[serde(default = "record_version")]
    pub version: u32,
    /// Minutes between checks; `None` is "Only when asked". Absent: 15.
    /// Read it through [`interval_mins`](Self::interval_mins), which holds
    /// the choices only.
    #[serde(default = "default_interval")]
    pub interval_mins: Option<u32>,
    /// Every other member, kept as it was read.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

impl Default for SignInsRecord {
    fn default() -> SignInsRecord {
        SignInsRecord {
            version: RECORD_VERSION,
            interval_mins: default_interval(),
            other: serde_json::Map::new(),
        }
    }
}

impl SignInsRecord {
    /// `interval_mins` when it is one of the choices or `None`; else the
    /// default.
    pub fn interval_mins(&self) -> Option<u32> {
        match self.interval_mins {
            None => None,
            Some(mins) if INTERVAL_CHOICES.contains(&mins) => Some(mins),
            Some(_) => default_interval(),
        }
    }

    /// [`interval_mins`](Self::interval_mins) as a duration.
    pub fn interval(&self) -> Option<Duration> {
        self.interval_mins()
            .map(|mins| Duration::from_secs(u64::from(mins) * 60))
    }
}

/// The record, or the default when there is none or it cannot be read (said
/// once at `warn`, by key: nothing of what is stored).
pub async fn load(store: &Store) -> SignInsRecord {
    match store.get_setting::<SignInsRecord>(SIGN_INS_KEY).await {
        Ok(record) => record.unwrap_or_default(),
        Err(_) => {
            tracing::warn!(
                key = SIGN_INS_KEY,
                "sign-in settings cannot be read; the defaults are used"
            );
            SignInsRecord::default()
        }
    }
}

/// Writes the record.
///
/// # Errors
/// The store's, when the record cannot be written.
pub async fn save(store: &Store, record: &SignInsRecord) -> Result<(), StoreError> {
    store.set_setting(SIGN_INS_KEY, record).await
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::*;

    #[test]
    fn a_missing_interval_is_fifteen_null_is_only_when_asked_and_another_number_the_default() {
        let read = |v: Value| {
            serde_json::from_value::<SignInsRecord>(v)
                .unwrap()
                .interval_mins()
        };
        assert_eq!(read(json!({"version": 2})), Some(15));
        assert_eq!(read(json!({"version": 2, "interval_mins": null})), None);
        assert_eq!(read(json!({"interval_mins": 7})), Some(15));
        assert_eq!(read(json!({"interval_mins": 1440})), Some(1440));
    }

    #[test]
    fn the_interval_is_a_duration_in_minutes() {
        let record = SignInsRecord::default();
        assert_eq!(record.interval(), Some(Duration::from_secs(15 * 60)));
        let off = SignInsRecord {
            interval_mins: None,
            ..SignInsRecord::default()
        };
        assert_eq!(off.interval(), None);
    }

    #[test]
    fn what_a_later_build_keeps_in_the_record_survives_a_write() {
        let stored = json!({"version": 2, "interval_mins": 30, "agents": {"claude_code":
            {"choice": "own_folder", "label": "Max (personal)", "assigned_on": "2026-11-29"}}});
        let mut record: SignInsRecord = serde_json::from_value(stored.clone()).unwrap();
        record.interval_mins = Some(60);
        let written = serde_json::to_value(&record).unwrap();
        assert_eq!(
            (written["agents"].clone(), written["interval_mins"].clone()),
            (stored["agents"].clone(), json!(60))
        );
    }

    #[tokio::test]
    async fn the_record_lives_in_the_settings_table() {
        let store = Store::open_in_memory().await.unwrap();
        assert_eq!(load(&store).await, SignInsRecord::default());
        save(
            &store,
            &SignInsRecord {
                interval_mins: None,
                ..SignInsRecord::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(load(&store).await.interval_mins(), None);
        store
            .set_setting(SIGN_INS_KEY, &json!("not a record"))
            .await
            .unwrap();
        assert_eq!(load(&store).await, SignInsRecord::default());
    }

    #[tokio::test]
    async fn an_unreadable_record_logs_one_warning_naming_the_key_and_none_of_its_text() {
        let (log, _capturing) = crate::test_log::Log::capture();
        let store = Store::open_in_memory().await.unwrap();
        store
            .set_setting(
                SIGN_INS_KEY,
                &json!({"version": 2, "interval_mins": "LEAK-5ecret"}),
            )
            .await
            .unwrap();
        assert_eq!(load(&store).await, SignInsRecord::default());
        let lines = log.lines("");
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("WARN"), "{lines:?}");
        assert!(lines[0].contains(SIGN_INS_KEY), "{lines:?}");
        assert!(!lines[0].contains("LEAK-5ecret"), "{lines:?}");
    }
}
