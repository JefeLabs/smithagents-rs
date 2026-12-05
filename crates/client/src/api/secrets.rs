//! Secrets endpoints.

use smithagents_core::secrets::{
    AgentVariable, CheckRequest, PointerInput, SecretStatus, SecretsOverview,
};

use super::Client;
use crate::error::ClientError;

impl Client {
    fn plugin_secret_url(&self, plugin_id: &str, key: &str) -> Result<reqwest::Url, ClientError> {
        self.segments_url("/v1/secrets/plugins", &[plugin_id, key], &[])
    }

    fn agent_variable_url(&self, name: &str) -> Result<reqwest::Url, ClientError> {
        self.segments_url("/v1/secrets/agent-env", &[name], &[])
    }

    /// Where each loaded plugin's secrets point and how the last check or use found them.
    pub async fn secrets(&self) -> Result<SecretsOverview, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/secrets")))
            .await
    }

    /// Resolves the plugin's secrets now, `None`: every plugin's.
    pub async fn check_secrets(
        &self,
        plugin_id: Option<&str>,
    ) -> Result<SecretsOverview, ClientError> {
        let body = CheckRequest {
            plugin_id: plugin_id.map(str::to_owned),
            agent_env: false,
        };
        self.fetch_mutation(self.http.post(self.url("/v1/secrets/check")).json(&body))
            .await
    }

    /// Points the plugin's secret `key` at `pointer` in `secrets.toml`.
    pub async fn set_plugin_secret(
        &self,
        plugin_id: &str,
        key: &str,
        pointer: &PointerInput,
    ) -> Result<SecretStatus, ClientError> {
        let url = self.plugin_secret_url(plugin_id, key)?;
        self.fetch_mutation(self.http.put(url).json(pointer)).await
    }

    /// Removes the plugin's entry for `key` from `secrets.toml`.
    pub async fn remove_plugin_secret(
        &self,
        plugin_id: &str,
        key: &str,
    ) -> Result<SecretStatus, ClientError> {
        let url = self.plugin_secret_url(plugin_id, key)?;
        self.fetch_mutation(self.http.delete(url)).await
    }

    /// Resolves every variable of the daemon's `[agent_env]` now.
    pub async fn check_agent_env(&self) -> Result<SecretsOverview, ClientError> {
        let body = CheckRequest {
            plugin_id: None,
            agent_env: true,
        };
        self.fetch_mutation(self.http.post(self.url("/v1/secrets/check")).json(&body))
            .await
    }

    /// Adds or updates `[agent_env]` variable `name`.
    pub async fn set_agent_variable(
        &self,
        name: &str,
        pointer: &PointerInput,
    ) -> Result<AgentVariable, ClientError> {
        let url = self.agent_variable_url(name)?;
        self.fetch_mutation(self.http.put(url).json(pointer)).await
    }

    /// Removes `[agent_env]` variable `name`.
    pub async fn remove_agent_variable(&self, name: &str) -> Result<(), ClientError> {
        let url = self.agent_variable_url(name)?;
        self.send_mutation(self.http.delete(url)).await
    }
}
