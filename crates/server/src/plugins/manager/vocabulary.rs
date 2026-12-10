//! A plugin's manifest as this daemon reads its records: the plugin's own,
//! with the overrides a person stored for it, so far as they fit.
//!
//! The rules of an override live in `smithagents_plugin_protocol` (an entry
//! that does not fit is refused there, with its sentence); this module only
//! reads the stored row, applies it leniently and keeps what was and was not
//! applied. The log says how many entries were skipped, never which, and
//! never what a label or a value said.

use std::sync::{Arc, PoisonError};

use chrono::{DateTime, Utc};
use smithagents_core::overrides::{PluginVocabulary, VocabularyOverrides};
use smithagents_plugin_protocol::{split_schema, stored_schema, Manifest, Overrides, ResourceDecl};

use super::{clean_message, Inner, Managed, ManagerError, PluginManager};
use crate::store::{Store, StoreError};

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

impl PluginManager {
    /// Replaces this daemon's overrides of plugin `id` with `overrides` (an
    /// empty set removes them), rebuilds the stored values of each resource
    /// whose indexed fields change, and publishes `plugin_updated`. Lists
    /// nothing from the service and asks for no sync: a monitor sees the
    /// change at its resource's next sync.
    ///
    /// The plugin's `config_writes` is held from before anything is written
    /// until the manifest is swapped and the event published, so two
    /// replacements never interleave; `sync_writes` is taken inside it, in the
    /// order [`PluginManager::set_settings`] takes them. Each unfinished mark
    /// the rebuild needs is recorded before the row is written
    /// ([`Inner::mark_changed`]), so a mark the store refuses stores nothing:
    /// the earlier set is still the one stored, applied and served, and
    /// nothing is published. A plugin is taken in any state, a disabled one
    /// and one whose stored state could not be read too (for that one nothing
    /// is rebuilt: a repair drops its stored schema, and the next full
    /// listing rebuilds the values and lists again).
    ///
    /// # Errors
    ///
    /// `UnknownPlugin`; `InvalidVocabulary` (nothing changed); `Store` when
    /// a stored schema cannot be read or marked, or the row cannot be written
    /// (the earlier set stays stored and applied; a mark already recorded
    /// makes the next `PUT` or start rebuild values that are as they were);
    /// `VocabularyNotRebuilt`: the overrides are saved and applied, but some
    /// resource's values could not be rebuilt, and the next `PUT` or start
    /// rebuilds them.
    pub async fn set_vocabulary(
        &self,
        id: &str,
        overrides: VocabularyOverrides,
    ) -> Result<PluginVocabulary, ManagerError> {
        let inner = &self.inner;
        let plugin = inner.plugin(id)?;
        check(plugin, &overrides)?;
        // An empty set is no row; what is served is the same.
        let overrides = if overrides.is_empty() {
            VocabularyOverrides::default()
        } else {
            overrides
        };
        let _config = plugin.config_writes.lock().await;
        let effective = Effective::new(&plugin.manifest, overrides);
        let answer = PluginVocabulary {
            overrides: effective.overrides.clone(),
            not_honoured: effective.not_honoured.clone(),
            notes: effective.notes.clone(),
        };
        let writes = plugin.sync_writes.lock().await;
        // The route logs the store's error, as it does for every store that
        // refuses; nothing is stored, swapped or published.
        let planned = inner.mark_changed(plugin, &effective).await?;
        store_row(&inner.store, id, &effective.overrides, inner.now()).await?;
        let done = inner.rebuild_planned(plugin, planned, effective).await;
        drop(writes);
        inner.publish_status(plugin).await;
        tracing::info!(plugin = %id, rebuilt = done.rebuilt, "the overrides of the plugin's vocabulary changed");
        if done.failed {
            return Err(ManagerError::VocabularyNotRebuilt);
        }
        Ok(answer)
    }
}

/// Whether `overrides` fit the plugin's own manifest. The sentence of the
/// first refusal names a resource and a field or a place, never a label or a
/// value. Nothing is locked or changed.
fn check(plugin: &Managed, overrides: &VocabularyOverrides) -> Result<(), ManagerError> {
    plugin
        .manifest
        .check_overrides(&Overrides::from(overrides))
        .map(|_| ())
        .map_err(|e| ManagerError::InvalidVocabulary(clean_message(&e.to_string())))
}

/// Writes the plugin's row: none for an empty set.
async fn store_row(
    store: &Store,
    id: &str,
    overrides: &VocabularyOverrides,
    at: DateTime<Utc>,
) -> Result<(), ManagerError> {
    let json = if overrides.is_empty() {
        None
    } else {
        // Its error would say what the overrides hold.
        let written = serde_json::to_string(overrides).map_err(|_| {
            StoreError::Corrupt("the overrides cannot be written as text".to_owned())
        })?;
        Some(written)
    };
    store.set_plugin_vocabulary(id, json.as_deref(), at).await?;
    Ok(())
}

/// The Texts table's ERROR line for a resource whose values a change of the
/// overrides could not bring in line, by plugin and resource. The error's text
/// is added only when it is not an unreadable row, which may quote what an
/// item holds.
fn log_failed(id: &str, kind: &str, error: &StoreError) {
    let text = (!super::is_unreadable_row(error)).then_some(error);
    super::log_unrebuilt(id, kind, false, text);
}

/// Before a rebuild of `declared`'s resource, whose batches are committed one
/// at a time under overrides its stored schema does not name: records a
/// schema no [`stored_schema`] produces, the plugin's fingerprint, a newline
/// and `!` (an overlay starts with `[`). The schema still begins with the
/// plugin's own fingerprint, so nothing is listed again, but no set of
/// overrides equals it: until the rebuild has recorded its own schema, the
/// next `PUT` or start rebuilds, even back to the set the old schema named.
/// Gives the schema recorded.
///
/// # Errors
///
/// Returns the store's error when the schema cannot be recorded. A start then
/// rebuilds nothing, and keeps the mark in memory ([`unfinished_mark`]) so that
/// a later `PUT` in this run rebuilds; a `PUT` stores nothing.
pub(super) async fn mark_unfinished(
    store: &Store,
    id: &str,
    declared: &ResourceDecl,
) -> Result<String, StoreError> {
    let marked = unfinished_mark(declared);
    store.record_schema(id, &declared.kind, &marked).await?;
    Ok(marked)
}

/// The schema [`mark_unfinished`] records for `declared`'s resource.
pub(super) fn unfinished_mark(declared: &ResourceDecl) -> String {
    format!("{}\n!", declared.fingerprint())
}

/// What [`Inner::rebuild_planned`] did.
#[derive(Default)]
struct Rebuilt {
    /// The resources whose values were rebuilt.
    rebuilt: usize,
    /// Some resource's values could not be rebuilt.
    failed: bool,
}

/// What became of one planned resource.
enum Outcome {
    Rebuilt,
    Failed,
}

/// One resource whose stored values a `PUT` rebuilds, as planned before
/// anything is stored.
struct Planned {
    /// The resource's kind.
    kind: String,
    /// The schema its stored values are to be recorded under, once rebuilt.
    wanted: String,
    /// Its unfinished mark was recorded before the row: the rebuild records
    /// `wanted` over it. Not so when the stored schema did not begin with the
    /// plugin's own fingerprint (a start left the plugin's own declaration
    /// half applied, and the re-listing owed is the next start's).
    marked: bool,
}

impl Managed {
    /// Makes `effective` what every reader of the plugin's records serves.
    fn swap_effective(&self, effective: Effective) {
        *self
            .vocabulary
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Arc::new(effective);
    }
}

impl Inner {
    /// Under `sync_writes` (the caller holds it and `config_writes`): each
    /// resource of the plugin's own manifest whose stored schema, or the mark
    /// kept in memory, is not what `effective` wants ([`stored_schema`]). Where
    /// the stored schema begins with the plugin's own fingerprint, its
    /// unfinished mark is recorded here, before the row ([`mark_unfinished`]):
    /// it stays until the rebuild records the new schema, so a failure at any
    /// later point, with batches committed, leaves a schema no set of
    /// overrides equals. A plugin whose stored state could not be read plans
    /// nothing.
    ///
    /// # Errors
    ///
    /// The store's error of the first read or mark that fails. The marks
    /// recorded before it stay: each makes the next `PUT` or start rebuild
    /// values that are as they were.
    async fn mark_changed(
        &self,
        plugin: &Managed,
        effective: &Effective,
    ) -> Result<Vec<Planned>, StoreError> {
        let mut planned = Vec::new();
        if plugin.is_unreadable() {
            return Ok(planned);
        }
        let id = &plugin.id;
        for declared in plugin.manifest.resources() {
            let kind = &declared.kind;
            let decl = effective.manifest.resource(kind).unwrap_or(declared);
            let wanted = stored_schema(declared, decl);
            let state = self.store.sync_state(id, kind).await?;
            // None reads as no fields, as at a start. A mark a start could
            // not write is kept in memory: it, not the stored schema, says
            // what the values are indexed by (no one set, so every `PUT`
            // rebuilds).
            let mark = unfinished_mark(declared);
            let kept_in_memory = plugin
                .live()
                .resource(kind)
                .is_some_and(|r| r.sync.schema.as_deref() == Some(mark.as_str()));
            let stored = if kept_in_memory {
                mark
            } else {
                state.schema.unwrap_or_default()
            };
            if stored == wanted {
                continue;
            }
            let marked = split_schema(&stored).0 == declared.fingerprint();
            if marked {
                let mark = mark_unfinished(&self.store, id, declared).await?;
                if let Some(r) = plugin.live().resource_mut(kind) {
                    r.sync.schema = Some(mark);
                }
            }
            planned.push(Planned {
                kind: kind.clone(),
                wanted,
                marked,
            });
        }
        Ok(planned)
    }

    /// Rebuilds the values of each planned resource under `effective`, records
    /// its schema where it was marked (keeping the cursor and the listing),
    /// and then makes `effective` what the plugin's records are read by. The
    /// caller holds `sync_writes` and `config_writes`: a page stored while the
    /// values are rebuilt waits, and the swap is made before the lock is let
    /// go, so the page that waited is indexed by the new overrides and not by
    /// the old ones over rebuilt values. Nothing is listed from the service. A
    /// failure is logged by plugin and resource, and counted.
    async fn rebuild_planned(
        &self,
        plugin: &Managed,
        planned: Vec<Planned>,
        effective: Effective,
    ) -> Rebuilt {
        let mut done = Rebuilt::default();
        for one in planned {
            let decl = effective
                .manifest
                .resource(&one.kind)
                .or_else(|| plugin.manifest.resource(&one.kind));
            let Some(decl) = decl else { continue };
            match self.rebuild_resource(plugin, &one, decl).await {
                Outcome::Rebuilt => done.rebuilt += 1,
                Outcome::Failed => done.failed = true,
            }
        }
        plugin.swap_effective(effective);
        done
    }

    /// Rebuilds the values of the resource `one` under `decl` (it with the
    /// new overrides), then records `one.wanted` over the mark where there was
    /// one. A failure is logged by plugin and resource.
    async fn rebuild_resource(
        &self,
        plugin: &Managed,
        one: &Planned,
        decl: &ResourceDecl,
    ) -> Outcome {
        let (id, kind) = (&plugin.id, &one.kind);
        if let Err(e) = self.store.rebuild_values(id, decl).await {
            log_failed(id, kind, &e);
            return Outcome::Failed;
        }
        if one.marked {
            if let Err(e) = self.store.record_schema(id, kind, &one.wanted).await {
                log_failed(id, kind, &e);
                return Outcome::Failed;
            }
            if let Some(r) = plugin.live().resource_mut(kind) {
                r.sync.schema = Some(one.wanted.clone());
            }
        }
        Outcome::Rebuilt
    }
}
