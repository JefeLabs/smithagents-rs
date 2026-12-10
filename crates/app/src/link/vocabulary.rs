//! What the fields sheet asks of the daemon about a plugin's vocabulary: the
//! overrides it stores, a save that replaces them, and the words the daemon
//! knows (the roles each field type may take, and the categories).
//!
//! None of the three tells the model anything. A save's new fields come by the
//! plugin's `plugin_updated` event, which the daemon publishes before it
//! answers, and the shell reads the plugin's status then: this module reads no
//! status of its own, so two reads of one status can never land out of order.
//! Nothing here logs: a field's label and key and a value are text a person
//! typed, and a refusal's sentence can quote one.

use futures::future::LocalBoxFuture;
use futures::FutureExt as _;
use smithagents_client::ClientError;
use smithagents_core::overrides::{PluginVocabulary, VocabularyOverrides};
use smithagents_core::plugin::Vocabulary;

use super::{DaemonLink, LinkError};

/// What a save of a plugin's overrides came to. `Debug` prints what a person
/// typed: never logged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VocabularySaved {
    /// Stored and applied: the daemon's answer.
    Saved(PluginVocabulary),
    /// Stored and applied, but not every stored value could be rebuilt
    /// (`vocabulary_not_rebuilt`): the daemon's sentence, as it gave it.
    NotRebuilt(String),
    /// Nothing sent: the daemon's set was neither the one read nor the one to
    /// save (another client saved meanwhile); what it holds now.
    Changed(PluginVocabulary),
}

/// What the fields sheet asks of the daemon about a plugin's vocabulary.
/// [`DaemonLink`] is the production implementation; headless tests inject a
/// fake through `ShellOptions::vocabulary_commands`. The futures are
/// `'static` and need not be `Send`, as for
/// [`AgentCommands`](super::AgentCommands). None tells the model anything: a
/// save's new fields come by the plugin's `plugin_updated` event, which the
/// daemon publishes before it answers.
pub trait VocabularyCommands {
    /// This daemon's overrides of `plugin`'s vocabulary, as stored, with what
    /// it does not apply now and what it applies in part. Reads only.
    fn plugin_vocabulary(
        &self,
        plugin: &str,
    ) -> LocalBoxFuture<'static, Result<PluginVocabulary, LinkError>>;
    /// Replaces `plugin`'s overrides with `overrides` unless the daemon's are
    /// no longer `expected` (the set the caller read) nor already
    /// `overrides` ([`VocabularySaved::Changed`], nothing sent). A whole-set
    /// replace: sent twice, it stores the same.
    fn save_plugin_vocabulary(
        &self,
        plugin: &str,
        expected: VocabularyOverrides,
        overrides: VocabularyOverrides,
    ) -> LocalBoxFuture<'static, Result<VocabularySaved, LinkError>>;
    /// The roles (and the field types each may take), shapes, categories and
    /// tones this daemon knows: the catalog's `vocabulary`. Reads only.
    fn host_vocabulary(&self) -> LocalBoxFuture<'static, Result<Vocabulary, LinkError>>;
}

/// Whether a save over `now` (the daemon's set, read just before) would
/// overwrite another client's: `now` is neither `expected` (what the caller
/// read) nor `overrides` (what it sends).
pub(super) fn changed_meanwhile(
    now: &VocabularyOverrides,
    expected: &VocabularyOverrides,
    overrides: &VocabularyOverrides,
) -> bool {
    now != expected && now != overrides
}

/// The daemon's answer to the `PUT` as a save's outcome: `Ok` is `Saved`; an
/// `Api` error whose code is `vocabulary_not_rebuilt` is `NotRebuilt` with its
/// message; any other error stays one.
///
/// # Errors
///
/// The client's error, but for `vocabulary_not_rebuilt`.
pub(super) fn saved_from(
    answer: Result<PluginVocabulary, ClientError>,
) -> Result<VocabularySaved, ClientError> {
    match answer {
        Ok(saved) => Ok(VocabularySaved::Saved(saved)),
        Err(ClientError::Api { code, message, .. }) if code == "vocabulary_not_rebuilt" => {
            Ok(VocabularySaved::NotRebuilt(message))
        }
        Err(error) => Err(error),
    }
}

/// Each command is the client's call with its owned arguments, sent on the
/// link's runtime as the tools' commands are.
impl VocabularyCommands for DaemonLink {
    fn plugin_vocabulary(
        &self,
        plugin: &str,
    ) -> LocalBoxFuture<'static, Result<PluginVocabulary, LinkError>> {
        let plugin = plugin.to_owned();
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.plugin_vocabulary(&plugin).await?) })
            .boxed_local()
    }

    fn save_plugin_vocabulary(
        &self,
        plugin: &str,
        expected: VocabularyOverrides,
        overrides: VocabularyOverrides,
    ) -> LocalBoxFuture<'static, Result<VocabularySaved, LinkError>> {
        let plugin = plugin.to_owned();
        self.cmd
            .clone()
            .run(move |c, _| async move {
                let now = c.plugin_vocabulary(&plugin).await?;
                if changed_meanwhile(&now.overrides, &expected, &overrides) {
                    return Ok(VocabularySaved::Changed(now));
                }
                Ok(saved_from(
                    c.set_plugin_vocabulary(&plugin, &overrides).await,
                )?)
            })
            .boxed_local()
    }

    fn host_vocabulary(&self) -> LocalBoxFuture<'static, Result<Vocabulary, LinkError>> {
        self.cmd
            .clone()
            .run(move |c, _| async move { Ok(c.catalog().await?.vocabulary) })
            .boxed_local()
    }
}

#[cfg(test)]
mod tests {
    use smithagents_core::overrides::{FieldOverride, ResourceOverrides};

    use super::*;

    /// One resource of kind `kind` with one role entry.
    fn set(kind: &str) -> VocabularyOverrides {
        VocabularyOverrides {
            resources: vec![ResourceOverrides {
                kind: kind.into(),
                fields: vec![FieldOverride {
                    key: "a".into(),
                    role: Some("body".into()),
                    ..FieldOverride::default()
                }],
                values: Vec::new(),
            }],
        }
    }

    #[test]
    fn a_save_is_sent_only_over_the_set_read_or_the_set_wanted() {
        let (none, a, b) = (VocabularyOverrides::default(), set("a"), set("b"));
        assert!(!changed_meanwhile(&none, &none, &a), "as read");
        assert!(
            !changed_meanwhile(&a, &none, &a),
            "already what is sent: sent again"
        );
        assert!(changed_meanwhile(&b, &none, &a), "another client's");
    }

    #[test]
    fn the_daemon_s_answer_to_a_save_is_its_outcome() {
        let api = |status: u16, code: &str, message: &str| ClientError::Api {
            status,
            code: code.into(),
            message: message.into(),
        };
        assert_eq!(
            saved_from(Ok(PluginVocabulary::default())).unwrap(),
            VocabularySaved::Saved(PluginVocabulary::default())
        );
        assert_eq!(
            saved_from(Err(api(
                500,
                "vocabulary_not_rebuilt",
                "the overrides are saved, but …"
            )))
            .unwrap(),
            VocabularySaved::NotRebuilt("the overrides are saved, but …".into())
        );
        assert!(matches!(
            saved_from(Err(api(400, "invalid_vocabulary", "resource \"issue\" …"))),
            Err(ClientError::Api { status: 400, .. })
        ));
        assert!(matches!(
            saved_from(Err(api(500, "internal", "internal error"))),
            Err(ClientError::Api { status: 500, .. })
        ));
        assert!(matches!(
            saved_from(Err(ClientError::Timeout)),
            Err(ClientError::Timeout)
        ));
    }
}
