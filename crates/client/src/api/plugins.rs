//! Plugin, tool, catalog, resource, and icon endpoints.

use futures::StreamExt;
use serde::Deserialize;
use smithagents_core::icon::MAX_ICON_BYTES;
use smithagents_core::overrides::{PluginVocabulary, VocabularyOverrides};
use smithagents_core::plugin::{
    Catalog, InstallAnswer, InstallPlan, ItemsPage, PluginItemsParams, PluginStatus, RecordLinks,
    ToolInfo, ValuesPage,
};

use super::{at_most, Client};
use crate::error::{from_reqwest, ClientError};

impl Client {
    /// `/v1/plugins/<segments>?<params>`, each segment percent-encoded.
    pub(crate) fn plugin_url(
        &self,
        segments: &[&str],
        params: &[(&str, &str)],
    ) -> Result<reqwest::Url, ClientError> {
        self.segments_url("/v1/plugins", segments, params)
    }

    pub async fn plugins(&self) -> Result<Vec<PluginStatus>, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/plugins")))
            .await
    }

    pub async fn plugin(&self, id: &str) -> Result<PluginStatus, ClientError> {
        self.fetch_read(self.http.get(self.plugin_url(&[id], &[])?))
            .await
    }

    pub async fn set_plugin_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<PluginStatus, ClientError> {
        let action = if enabled { "enable" } else { "disable" };
        self.fetch_mutation(self.http.post(self.plugin_url(&[id, action], &[])?))
            .await
    }

    /// The settings as the user gave them, without declared defaults.
    pub async fn plugin_settings(&self, id: &str) -> Result<serde_json::Value, ClientError> {
        self.fetch_read(self.http.get(self.plugin_url(&[id, "settings"], &[])?))
            .await
    }

    /// Replaces the settings; `value` must be a JSON object.
    pub async fn set_plugin_settings(
        &self,
        id: &str,
        value: &serde_json::Value,
    ) -> Result<PluginStatus, ClientError> {
        self.fetch_mutation(
            self.http
                .put(self.plugin_url(&[id, "settings"], &[])?)
                .json(value),
        )
        .await
    }

    /// This daemon's overrides of plugin `id`'s vocabulary, with what it does not apply now.
    ///
    /// # Errors
    ///
    /// [`ClientError::Api`] with the daemon's code (`plugin_not_found`);
    /// [`ClientError::InvalidPathSegment`] for an empty, `.` or `..` id, before any request; or a
    /// transport error.
    pub async fn plugin_vocabulary(&self, id: &str) -> Result<PluginVocabulary, ClientError> {
        self.fetch_read(self.http.get(self.plugin_url(&[id, "vocabulary"], &[])?))
            .await
    }

    /// Replaces them; an empty set removes them. The answer is as `plugin_vocabulary`'s; read the
    /// plugin's status again for its new fields.
    ///
    /// # Errors
    ///
    /// [`ClientError::Api`] with the daemon's code (`invalid_vocabulary` with the refusal's
    /// sentence, `plugin_not_found`, `payload_too_large`, `vocabulary_not_rebuilt`);
    /// [`ClientError::InvalidPathSegment`] for an empty, `.` or `..` id, before any request; or a
    /// transport error.
    pub async fn set_plugin_vocabulary(
        &self,
        id: &str,
        overrides: &VocabularyOverrides,
    ) -> Result<PluginVocabulary, ClientError> {
        self.fetch_mutation(
            self.http
                .put(self.plugin_url(&[id, "vocabulary"], &[])?)
                .json(overrides),
        )
        .await
    }

    /// The open agents and intents of this daemon the stored record `item` of `kind` links to.
    ///
    /// # Errors
    ///
    /// [`ClientError::Api`] with the daemon's code (`plugin_not_found`, `resource_not_found`,
    /// `record_not_found`, `bad_request`); [`ClientError::InvalidPathSegment`] for an empty, `.`
    /// or `..` id or kind, before any request; or a transport error.
    pub async fn record_links(
        &self,
        id: &str,
        kind: &str,
        item: &str,
    ) -> Result<RecordLinks, ClientError> {
        let url = self.record_links_url(id, kind, item)?;
        self.fetch_read(self.http.get(url)).await
    }

    /// The URL [`Client::record_links`] asks for: the plugin and the kind as path segments and
    /// the record's id as the one `item` parameter.
    fn record_links_url(
        &self,
        id: &str,
        kind: &str,
        item: &str,
    ) -> Result<reqwest::Url, ClientError> {
        self.plugin_url(&[id, "resources", kind, "links"], &[("item", item)])
    }

    /// Asks for a sync of one resource now.
    pub async fn sync_plugin_resource(&self, id: &str, kind: &str) -> Result<(), ClientError> {
        let url = self.plugin_url(&[id, "resources", kind, "sync"], &[])?;
        self.send_mutation(self.http.post(url)).await
    }

    /// Installs one of a built-in plugin's command-line programs with mise.
    pub async fn install_plugin_command(
        &self,
        id: &str,
        name: &str,
    ) -> Result<InstallAnswer, ClientError> {
        /// The two shapes of the answer, the newer first.
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Answer {
            Now(InstallAnswer),
            Older(PluginStatus),
        }
        let url = self.plugin_url(&[id, "commands", name, "install"], &[])?;
        Ok(match self.fetch_long_op(self.http.post(url)).await? {
            Answer::Now(answer) => answer,
            Answer::Older(plugin) => InstallAnswer {
                plugin,
                installed: Vec::new(),
            },
        })
    }

    /// What installing `id`'s command `name` would install now.
    pub async fn install_plan(&self, id: &str, name: &str) -> Result<InstallPlan, ClientError> {
        let url = self.plugin_url(&[id, "commands", name, "install"], &[])?;
        self.fetch_read(self.http.get(url)).await
    }

    /// One page of a resource's items, as `params` asks.
    pub async fn plugin_items(
        &self,
        id: &str,
        kind: &str,
        params: &PluginItemsParams,
    ) -> Result<ItemsPage, ClientError> {
        let limit = params.limit.map(|n| n.to_string());
        let filter = params.filter.as_ref().map(serde_json::Value::to_string);
        let params = [
            ("limit", limit.as_deref()),
            ("after", params.after.as_deref()),
            ("q", params.q.as_deref()),
            ("sort", params.sort.as_deref()),
            ("filter", filter.as_deref()),
            ("parent", params.parent.as_deref()),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some((key, value?)))
        .collect::<Vec<_>>();
        let url = self.plugin_url(&[id, "resources", kind, "items"], &params)?;
        self.fetch_read(self.http.get(url)).await
    }

    /// The distinct values of a filterable field of a resource.
    pub async fn plugin_values(
        &self,
        id: &str,
        kind: &str,
        field: &str,
    ) -> Result<ValuesPage, ClientError> {
        let url = self.plugin_url(&[id, "resources", kind, "values"], &[("field", field)])?;
        self.fetch_read(self.http.get(url)).await
    }

    /// The tools of every enabled plugin, in the rail's order.
    pub async fn tools(&self) -> Result<Vec<ToolInfo>, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/tools"))).await
    }

    /// Everything that can be composed: the enabled plugins' resources,
    /// fields and views, and the vocabulary.
    pub async fn catalog(&self) -> Result<Catalog, ClientError> {
        self.fetch_read(self.http.get(self.url("/v1/catalog")))
            .await
    }

    /// The plugin's own icon file.
    pub async fn plugin_icon(&self, id: &str) -> Result<(Vec<u8>, String), ClientError> {
        self.icon(self.plugin_url(&[id, "icon"], &[])?).await
    }

    /// The icon file the tool shows.
    pub async fn tool_icon(&self, id: &str, tool: &str) -> Result<(Vec<u8>, String), ClientError> {
        self.icon(self.plugin_url(&[id, "tools", tool, "icon"], &[])?)
            .await
    }

    async fn icon(&self, url: reqwest::Url) -> Result<(Vec<u8>, String), ClientError> {
        let timeout = self.timeouts.icon;
        let fut = async {
            let response = self
                .http
                .get(url)
                .timeout(timeout)
                .bearer_auth(self.token.expose())
                .send()
                .await
                .map_err(from_reqwest)?;
            let status = response.status();
            let too_large = || ClientError::ResponseTooLarge {
                limit_bytes: MAX_ICON_BYTES,
            };
            if response
                .content_length()
                .is_some_and(|length| length > MAX_ICON_BYTES as u64)
            {
                return Err(too_large());
            }
            let version = response
                .headers()
                .get(reqwest::header::ETAG)
                .and_then(|tag| tag.to_str().ok())
                .map(|tag| tag.trim_matches('"').to_owned())
                .unwrap_or_default();
            let chunks = response.bytes_stream().map(|c| c.map_err(from_reqwest));
            let body = at_most(MAX_ICON_BYTES, chunks, None)
                .await?
                .ok_or_else(too_large)?;
            if !status.is_success() {
                return Err(self.error_answer(status.as_u16(), &String::from_utf8_lossy(&body)));
            }
            Ok((body, version))
        };
        match tokio::time::timeout(timeout, fut).await {
            Ok(res) => res,
            Err(_) => Err(ClientError::Timeout),
        }
    }
}

#[cfg(test)]
mod tests {
    use smithagents_core::daemon::DaemonInfo;

    use super::*;

    /// The URL the links call asks for, read back: the plugin and the kind as path
    /// segments and the record's id as the one `item` parameter, each whole.
    #[test]
    fn a_record_id_with_odd_characters_reaches_the_links_route_whole() {
        let client = Client::new(&DaemonInfo {
            pid: 4242,
            port: 4242,
            token: "a-token-for-the-test".into(),
            version: "0.1.0".into(),
            tls: None,
        });
        for item in ["a/b#c", "a?b=c&d", "100%", "%2e%2e", "a b", "a/../b", "é#"] {
            let url = client
                .record_links_url("fixture-wasm", "items", item)
                .unwrap_or_else(|e| panic!("the URL of {item:?}: {e}"));
            assert_eq!(
                url.path(),
                "/v1/plugins/fixture-wasm/resources/items/links",
                "{item:?} stayed out of the path"
            );
            assert_eq!(url.fragment(), None, "{item:?} made no fragment");
            let pairs: Vec<(String, String)> = url
                .query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            assert_eq!(
                pairs,
                vec![("item".to_owned(), item.to_owned())],
                "{item:?} arrives whole as the one parameter"
            );
        }
    }
}
