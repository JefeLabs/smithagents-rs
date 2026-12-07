//! A plugin's manifest as this daemon reads its records: the plugin's own,
//! with the overrides a person stored for it, so far as they fit.
//!
//! The rules of an override live in `smithagents_plugin_protocol` (an entry
//! that does not fit is refused there, with its sentence); this module only
//! reads the stored row, applies it leniently and keeps what was and was not
//! applied. The log says how many entries were skipped, never which, and
//! never what a label or a value said.

use smithagents_core::overrides::VocabularyOverrides;
use smithagents_plugin_protocol::{Manifest, Overrides};

use super::clean_message;
use crate::store::Store;

/// The `not_honoured` sentence of a stored row that cannot be read.
pub(super) const UNREADABLE_OVERRIDES: &str =
    "the stored overrides could not be read, so none is applied";

/// A plugin's manifest as this daemon reads its records: the plugin's own,
/// with the overrides that fit applied. `Debug` is not derived (it would
/// print labels a person typed).
pub(super) struct Effective {
    /// As stored, whole, even the entries not applied.
    pub(super) overrides: VocabularyOverrides,
    /// The plugin's manifest with the entries that fit applied.
    // Read by the readers of records, which take it up after this change.
    #[allow(dead_code)]
    pub(super) manifest: Manifest,
    /// One sentence for each entry that is not applied, in the entries' order.
    pub(super) not_honoured: Vec<String>,
    /// One sentence for each applied entry that works only in part.
    pub(super) notes: Vec<String>,
}

impl Effective {
    /// `manifest` with `overrides` applied leniently
    /// ([`Manifest::with_overrides`]): each entry that does not fit is a
    /// sentence of `not_honoured`, and [`Manifest::override_notes`] gives
    /// `notes`.
    pub(super) fn new(manifest: &Manifest, overrides: VocabularyOverrides) -> Effective {
        let (effective, skipped) = manifest.with_overrides(&Overrides::from(&overrides));
        let sentences = |texts: Vec<String>| texts.iter().map(|t| clean_message(t)).collect();
        Effective {
            not_honoured: sentences(skipped.iter().map(ToString::to_string).collect()),
            notes: sentences(manifest.override_notes(&effective)),
            manifest: effective,
            overrides,
        }
    }

    /// Nothing applied, and why: the stored row cannot be read.
    fn unreadable(manifest: &Manifest) -> Effective {
        Effective {
            overrides: VocabularyOverrides::default(),
            manifest: manifest.clone(),
            not_honoured: vec![UNREADABLE_OVERRIDES.to_owned()],
            notes: Vec::new(),
        }
    }
}

/// The stored overrides of `id` over `manifest`. Never fails: a row that does
/// not parse, or a read that fails, applies nothing and is noted
/// ([`UNREADABLE_OVERRIDES`]) and logged by plugin id only; skipped entries
/// are logged as a count.
pub(super) async fn load(store: &Store, id: &str, manifest: &Manifest) -> Effective {
    let stored = match store.plugin_vocabulary(id).await {
        Ok(Some(stored)) => stored,
        Ok(None) => return Effective::new(manifest, VocabularyOverrides::default()),
        Err(_) => return cannot_read(id, manifest),
    };
    let Ok(overrides) = serde_json::from_str::<VocabularyOverrides>(&stored) else {
        return cannot_read(id, manifest);
    };
    let effective = Effective::new(manifest, overrides);
    if !effective.not_honoured.is_empty() {
        let skipped = effective.not_honoured.len();
        tracing::warn!(plugin = %id, skipped, "some of the stored overrides of the plugin's vocabulary no longer fit its manifest and are not applied");
    }
    effective
}

/// [`Effective::unreadable`], logged. Neither the database's error nor
/// serde's is repeated: either may quote what the row holds.
fn cannot_read(id: &str, manifest: &Manifest) -> Effective {
    tracing::warn!(plugin = %id, "the stored overrides of the plugin's vocabulary cannot be read; none is applied");
    Effective::unreadable(manifest)
}
