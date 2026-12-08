//! The parts of an agent's profile the daemon owns, made again before every
//! turn from the turn's routes.
//!
//! The file names variables and never a value: an inject route becomes an
//! `[egress.sa-N]` table that points at `env://NAME`, a plain route an
//! `[agent.env]` entry that reads `env:NAME`. The values go only into box's
//! environment for the run.

use std::path::{Path, PathBuf};

use smithagents_core::ids::AgentId;
use smithagents_core::sandbox::RouteHeader;
use toml_edit::{value, Array, DocumentMut, InlineTable, Item, Table, TableLike, Value};

use super::grant::{make_ref_folders, table_in, turn_ref_folders};
use super::profile::{could_not_set_up, model_pack, profile_name};
use crate::sandbox::routes::InjectRoute;
use crate::sandbox::{SandboxRefusal, SandboxRun};

/// The key of the profile's packs, a top-level array.
pub const PACKS_KEY: &str = "packs";
/// The pack of an `ANTHROPIC_API_KEY` sign-in, as box writes it in `packs`.
pub const ANTHROPIC_PACK: &str = "@box/anthropic";
/// Claude Code's subscription sign-in pack, as box writes it in `packs`.
pub const SUBSCRIPTION_PACK: &str = "@box/claude-subscription";

/// `<box_home>/profiles/sa-<id12>/profile.toml`.
#[must_use]
pub fn profile_file(box_home: &Path, id: AgentId) -> PathBuf {
    box_home
        .join("profiles")
        .join(profile_name(id))
        .join("profile.toml")
}

/// Why a profile's text cannot be made again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RewriteError {
    /// `packs` is missing or is not an array, or a part the daemon writes
    /// into (`egress`, `agent`, `agent.env`, a grant's tables and arrays)
    /// holds something of another shape.
    Unreadable,
}

/// The parts the daemon owns, made again: the one model pack in `packs`, one
/// `[egress.sa-N]` per inject route, one `[agent.env]` entry per plain route.
///
/// # Errors
/// `Unreadable` when `packs` is missing or is not an array, or `egress`,
/// `agent` or `agent.env` is there and is not a table.
pub fn rewrite(
    doc: &mut DocumentMut,
    pack: &str,
    inject: &[InjectRoute],
    plain: &[String],
) -> Result<(), RewriteError> {
    rewrite_packs(doc, pack)?;
    rewrite_egress(doc, inject)?;
    rewrite_env(doc, plain)
}

/// The table `key` of `parent` when it is there: `None` when it is not,
/// `Unreadable` when it is something that is not a table.
fn existing_table<'a>(
    parent: &'a mut dyn TableLike,
    key: &str,
) -> Result<Option<&'a mut dyn TableLike>, RewriteError> {
    match parent.get_mut(key) {
        None => Ok(None),
        Some(item) => item
            .as_table_like_mut()
            .map(Some)
            .ok_or(RewriteError::Unreadable),
    }
}

/// `packs` without either model pack, then the turn's: `pack` is
/// `anthropic`, else the subscription's.
fn rewrite_packs(doc: &mut DocumentMut, pack: &str) -> Result<(), RewriteError> {
    let packs = doc
        .get_mut(PACKS_KEY)
        .and_then(Item::as_array_mut)
        .ok_or(RewriteError::Unreadable)?;
    packs.retain(|have| !matches!(have.as_str(), Some(ANTHROPIC_PACK | SUBSCRIPTION_PACK)));
    packs.push(if pack == "anthropic" {
        ANTHROPIC_PACK
    } else {
        SUBSCRIPTION_PACK
    });
    Ok(())
}

/// Takes out every key of `table` that `is_own` says the daemon wrote.
fn remove_owned(table: &mut dyn TableLike, is_own: impl Fn(&str, &Item) -> bool) {
    let owned: Vec<String> = table
        .iter()
        .filter(|(name, item)| is_own(name, item))
        .map(|(name, _)| name.to_owned())
        .collect();
    for name in owned {
        table.remove(&name);
    }
}

/// One `[egress.sa-N]` table: the hosts, and the variable's name (and the
/// header, when it is a named one).
fn egress_table(route: &InjectRoute) -> Table {
    let mut secret = Table::new();
    secret.insert("ref", value(format!("env://{}", route.variable)));
    if let RouteHeader::Name(header) = &route.header {
        secret.insert("header", value(header.as_str()));
    }
    let hosts: Array = route.hosts.iter().map(String::as_str).collect();
    let mut table = Table::new();
    table.insert("destinations", Item::Value(hosts.into()));
    table.insert("secret", Item::Table(secret));
    table
}

/// Every `[egress.sa-*]` taken out, then one per route the tool can place,
/// numbered from 1 in the routes' order.
fn rewrite_egress(doc: &mut DocumentMut, inject: &[InjectRoute]) -> Result<(), RewriteError> {
    if let Some(egress) = existing_table(doc.as_table_mut(), "egress")? {
        remove_owned(egress, |name, _| name.starts_with("sa-"));
    }
    let placed: Vec<&InjectRoute> = inject
        .iter()
        .filter(|route| matches!(route.header, RouteHeader::Bearer | RouteHeader::Name(_)))
        .collect();
    if placed.is_empty() {
        return Ok(());
    }
    let egress = table_in(doc.as_table_mut(), "egress").ok_or(RewriteError::Unreadable)?;
    for (at, route) in placed.into_iter().enumerate() {
        egress.insert(&format!("sa-{}", at + 1), Item::Table(egress_table(route)));
    }
    Ok(())
}

/// Whether an `[agent.env]` entry is `NAME = { from = "env:NAME" }`, as the
/// daemon writes them.
fn is_plain_entry(name: &str, item: &Item) -> bool {
    item.as_table_like()
        .and_then(|entry| entry.get("from"))
        .and_then(Item::as_str)
        .is_some_and(|from| from.strip_prefix("env:") == Some(name))
}

/// Every entry of `[agent.env]` the daemon wrote taken out, then one per
/// plain route.
fn rewrite_env(doc: &mut DocumentMut, plain: &[String]) -> Result<(), RewriteError> {
    if let Some(agent) = existing_table(doc.as_table_mut(), "agent")? {
        if let Some(env) = existing_table(agent, "env")? {
            remove_owned(env, is_plain_entry);
        }
    }
    if plain.is_empty() {
        return Ok(());
    }
    let agent = table_in(doc.as_table_mut(), "agent").ok_or(RewriteError::Unreadable)?;
    let env = table_in(agent, "env").ok_or(RewriteError::Unreadable)?;
    for name in plain {
        let mut entry = InlineTable::new();
        entry.insert("from", Value::from(format!("env:{name}")));
        env.insert(name, Item::Value(Value::InlineTable(entry)));
    }
    Ok(())
}

/// The temporary file beside `path`: its name and `.sa-tmp`.
fn temporary_beside(path: &Path) -> Option<PathBuf> {
    let mut name = path.file_name()?.to_owned();
    name.push(".sa-tmp");
    Some(path.with_file_name(name))
}

/// Reads, changes and writes back `path` (a temporary file beside it, then a
/// rename).
///
/// # Errors
/// `sandbox_setup_failed`: `…: its profile could not be read.` or `…: its
/// profile could not be written.`
pub fn edit_profile(
    path: &Path,
    change: impl FnOnce(&mut DocumentMut) -> Result<(), RewriteError>,
) -> Result<(), SandboxRefusal> {
    let unreadable = || could_not_set_up("its profile could not be read");
    let temporary = temporary_beside(path).ok_or_else(unreadable)?;
    let permissions = std::fs::metadata(path)
        .map_err(|_| unreadable())?
        .permissions();
    let text = std::fs::read_to_string(path).map_err(|_| unreadable())?;
    let mut doc: DocumentMut = text.parse().map_err(|_| unreadable())?;
    change(&mut doc).map_err(|_| unreadable())?;
    let written = std::fs::write(&temporary, doc.to_string())
        .and_then(|()| std::fs::set_permissions(&temporary, permissions))
        .and_then(|()| std::fs::rename(&temporary, path));
    if written.is_err() {
        // Best effort: a temporary that stays is written over by the next turn.
        let _ = std::fs::remove_file(&temporary);
        return Err(could_not_set_up("its profile could not be written"));
    }
    Ok(())
}

/// Before a turn: the ref folders made again, then the rewrite for `run`'s
/// routes.
///
/// # Errors
/// As `turn_ref_folders` and `edit_profile`.
pub async fn prepare_turn(box_home: &Path, run: &SandboxRun) -> Result<(), SandboxRefusal> {
    // The agent's own `.git` file is never read here: it is in the folder the
    // boxed agent writes.
    if let Some(grant) = turn_ref_folders(&run.agent).await? {
        tokio::task::spawn_blocking(move || make_ref_folders(&grant))
            .await
            .map_err(|_| could_not_set_up("its repository could not be read"))?
            .map_err(|_| could_not_set_up("its repository could not be read"))?;
    }
    let file = profile_file(box_home, run.agent.id);
    let pack = model_pack(&run.routes.sign_in);
    let (inject, plain) = (run.routes.inject.clone(), run.routes.plain.clone());
    tokio::task::spawn_blocking(move || {
        edit_profile(&file, |doc| rewrite(doc, pack, &inject, &plain))
    })
    .await
    .map_err(|_| could_not_set_up("its profile could not be written"))?
}

#[cfg(test)]
mod tests {
    use smithagents_core::sandbox::RouteHeader;
    use toml_edit::Item;

    use super::*;

    /// What `fake-box` writes for a profile with the `anthropic` pack.
    const CREATED: &str = "packs = [\"@box/claude\", \"@box/anthropic\", \"@box/git\"]\n\n[project]\naccess = \"write\"\n";

    fn strings(item: &Item) -> Vec<String> {
        item.as_array()
            .map(|array| {
                array
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn the_rewrite_replaces_what_the_daemon_owns_and_nothing_else() {
        let mut doc: DocumentMut = CREATED.parse().unwrap_or_else(|e| panic!("{e}"));
        let inject = [
            InjectRoute {
                variable: "GH_TOKEN".into(),
                hosts: vec!["api.github.com".into()],
                header: RouteHeader::Bearer,
            },
            InjectRoute {
                variable: "X_KEY".into(),
                hosts: vec!["api.example.com".into()],
                header: RouteHeader::Name("x-api-key".into()),
            },
        ];
        rewrite(&mut doc, "anthropic", &inject, &["LOG_LEVEL".into()])
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(
            strings(&doc["packs"]),
            ["@box/claude", "@box/git", "@box/anthropic"]
        );
        assert_eq!(
            doc["egress"]["sa-1"]["secret"]["ref"].as_str(),
            Some("env://GH_TOKEN")
        );
        assert!(doc["egress"]["sa-1"]["secret"].get("header").is_none());
        assert_eq!(
            doc["egress"]["sa-2"]["secret"]["header"].as_str(),
            Some("x-api-key")
        );
        assert_eq!(
            strings(&doc["egress"]["sa-2"]["destinations"]),
            ["api.example.com"]
        );
        assert_eq!(
            doc["agent"]["env"]["LOG_LEVEL"]["from"].as_str(),
            Some("env:LOG_LEVEL")
        );
        assert_eq!(doc["project"]["access"].as_str(), Some("write"));
        rewrite(&mut doc, "claude-subscription", &[], &[]).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(
            strings(&doc["packs"]),
            ["@box/claude", "@box/git", "@box/claude-subscription"]
        );
        assert!(doc.get("egress").and_then(|e| e.get("sa-1")).is_none());
        assert!(doc
            .get("agent")
            .and_then(|a| a.get("env"))
            .and_then(|e| e.get("LOG_LEVEL"))
            .is_none());
        let mut broken: DocumentMut = "[project]\n".parse().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            rewrite(&mut broken, "anthropic", &[], &[]),
            Err(RewriteError::Unreadable)
        );
    }

    #[test]
    fn what_box_or_the_person_wrote_is_left_as_it_is() {
        let text = "packs = [\"@box/claude\", \"@box/anthropic\"]\n\n[egress.mine]\ndestinations = [\"example.org\"]\n\n[egress.sa-9]\ndestinations = [\"old.example\"]\n\n[agent.env]\nKEPT = { from = \"env:OTHER\" }\nLITERAL = \"x\"\nOLD = { from = \"env:OLD\" }\n";
        let mut doc: DocumentMut = text.parse().unwrap_or_else(|e| panic!("{e}"));
        rewrite(&mut doc, "anthropic", &[], &["NEW".into()]).unwrap_or_else(|e| panic!("{e:?}"));
        assert!(
            doc["egress"].get("mine").is_some(),
            "the person's table went"
        );
        assert!(doc["egress"].get("sa-9").is_none(), "an old route stayed");
        let env = &doc["agent"]["env"];
        assert_eq!(env["KEPT"]["from"].as_str(), Some("env:OTHER"));
        assert_eq!(env["LITERAL"].as_str(), Some("x"));
        assert!(env.get("OLD").is_none(), "an old plain route stayed");
        assert_eq!(env["NEW"]["from"].as_str(), Some("env:NEW"));
    }

    #[test]
    fn a_profile_whose_tables_are_not_tables_is_refused_not_skipped() {
        let route = InjectRoute {
            variable: "GH_TOKEN".into(),
            hosts: vec!["api.github.com".into()],
            header: RouteHeader::Bearer,
        };
        for text in [
            "packs = []\negress = 1\n",
            "packs = []\negress = [\"a\"]\n",
            "packs = []\nagent = \"x\"\n",
            "packs = []\n[agent]\nenv = 3\n",
        ] {
            let mut doc: DocumentMut = text.parse().unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(
                rewrite(
                    &mut doc,
                    "anthropic",
                    std::slice::from_ref(&route),
                    &["LOG_LEVEL".into()]
                ),
                Err(RewriteError::Unreadable),
                "{text}"
            );
        }
    }

    #[test]
    fn a_route_the_tool_cannot_place_is_passed_over() {
        let mut doc: DocumentMut = CREATED.parse().unwrap_or_else(|e| panic!("{e}"));
        let route = |variable: &str, header| InjectRoute {
            variable: variable.into(),
            hosts: vec!["api.example.com".into()],
            header,
        };
        let inject = [
            route("A_TOKEN", RouteHeader::Token),
            route("B_BASIC", RouteHeader::BasicAuth),
            route("C_KEY", RouteHeader::Bearer),
        ];
        rewrite(&mut doc, "anthropic", &inject, &[]).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(
            doc["egress"]["sa-1"]["secret"]["ref"].as_str(),
            Some("env://C_KEY")
        );
        assert!(doc["egress"].get("sa-2").is_none());
    }

    #[test]
    fn a_profile_is_changed_in_place_and_its_mode_kept() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no folder: {e}"));
        let path = dir.path().join("profile.toml");
        std::fs::write(&path, CREATED).unwrap_or_else(|e| panic!("{e}"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                .unwrap_or_else(|e| panic!("{e}"));
        }
        edit_profile(&path, |doc| rewrite(doc, "claude-subscription", &[], &[]))
            .unwrap_or_else(|r| panic!("refused: {}", r.sentence));
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{e}"));
        assert!(text.contains("@box/claude-subscription"), "{text}");
        assert!(text.contains("[project]"), "{text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path)
                .map(|m| m.permissions().mode() & 0o777)
                .unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(mode, 0o600);
        }
        let left: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap_or_else(|e| panic!("{e}"))
            .filter_map(Result::ok)
            .map(|entry| entry.file_name())
            .collect();
        assert_eq!(left, [std::ffi::OsString::from("profile.toml")]);
    }

    #[test]
    fn a_profile_that_cannot_be_read_or_made_again_is_refused_and_left_as_it_was() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no folder: {e}"));
        let missing = dir.path().join("none.toml");
        let said = |path: &Path| {
            edit_profile(path, |doc| rewrite(doc, "anthropic", &[], &[]))
                .err()
                .unwrap_or_else(|| panic!("a bad profile was accepted"))
                .sentence
        };
        assert_eq!(
            said(&missing),
            "Strands Box could not set up this agent: its profile could not be read."
        );
        let broken = dir.path().join("broken.toml");
        std::fs::write(&broken, "packs = [\n").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            said(&broken),
            "Strands Box could not set up this agent: its profile could not be read."
        );
        let no_packs = dir.path().join("no-packs.toml");
        std::fs::write(&no_packs, "[project]\n").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            said(&no_packs),
            "Strands Box could not set up this agent: its profile could not be read."
        );
        assert_eq!(
            std::fs::read_to_string(&no_packs).ok().as_deref(),
            Some("[project]\n")
        );
    }

    #[test]
    fn the_profile_is_in_the_profile_folder_of_its_name() {
        let id = AgentId::new();
        let name = super::super::profile::profile_name(id);
        assert_eq!(
            profile_file(Path::new("/path/to/box"), id),
            Path::new("/path/to/box/profiles")
                .join(name)
                .join("profile.toml")
        );
    }
}
