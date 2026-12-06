//! Key-value settings persistence.

use smithagents_core::intent::AgentDefaults;

use super::{corrupt, Store, StoreError};

/// Settings key of [`AgentDefaults`].
pub(crate) const AGENT_DEFAULTS_KEY: &str = "agent_defaults";

impl Store {
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] if reading or
    /// deserializing fails.
    pub async fn get_setting<T: serde::de::DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<T>, StoreError> {
        let v: Option<String> = sqlx::query_scalar("SELECT value_json FROM settings WHERE key = ?")
            .bind(key)
            .fetch_optional(self.state.reader())
            .await?;
        v.map(|s| serde_json::from_str(&s).map_err(corrupt))
            .transpose()
    }

    /// # Errors
    ///
    /// Returns [`StoreError::Corrupt`] or [`StoreError::Sqlx`] if serializing
    /// or writing fails.
    pub async fn set_setting<T: serde::Serialize>(
        &self,
        key: &str,
        value: &T,
    ) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO settings (key, value_json) VALUES (?, ?) \
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
        )
        .bind(key)
        .bind(serde_json::to_string(value).map_err(corrupt)?)
        .execute(self.state.writer())
        .await?;
        Ok(())
    }

    /// Reads the stored [`AgentDefaults`], normalizing zero limits/queue_limit to off.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlx`] or [`StoreError::Corrupt`] if reading or
    /// deserializing fails.
    pub async fn agent_defaults(&self) -> Result<AgentDefaults, StoreError> {
        let stored: Option<AgentDefaults> = self.get_setting(AGENT_DEFAULTS_KEY).await?;
        let stored = stored.unwrap_or_default();
        Ok(AgentDefaults {
            queue_limit: stored.queue_limit.filter(|&n| n > 0),
            limits: stored.limits.without_zeros(),
            program: stored.program,
            programs: stored.programs,
            isolation: stored.isolation,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn settings_round_trip() {
        let store = Store::open_in_memory().await.unwrap();
        assert_eq!(store.get_setting::<u32>("limit").await.unwrap(), None);
        store.set_setting("limit", &3u32).await.unwrap();
        assert_eq!(store.get_setting::<u32>("limit").await.unwrap(), Some(3));
        store.set_setting("limit", &5u32).await.unwrap();
        assert_eq!(store.get_setting::<u32>("limit").await.unwrap(), Some(5));
    }
}
