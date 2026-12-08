//! The record a sandbox tool kept of a turn: how much of it is kept, how long
//! it is read for and how long it stays.

use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::Value;
use smithagents_core::ids::AgentId;
use smithagents_core::sandbox::{record_unreadable, RecordState, RecordSummary, SandboxKind};
use tokio::task::JoinHandle;

use super::{RecordEntry, ToolRecord};
use crate::secrets::Masker;
use crate::store::{Store, StoreError};
use crate::tasks::TaskScope;

/// The most entries a stored record holds: every denied one first, then the
/// rest in the tool's order. The summary's counts cover all of them.
pub const MAX_RECORD_ENTRIES: usize = 5_000;

/// The most bytes of a tool's JSON a reader takes in.
pub const RECORD_MAX_BYTES: usize = 16 * 1024 * 1024;

/// The longest a reader waits for a tool's JSON.
pub const RECORD_READ_FOR: Duration = Duration::from_secs(20);

/// How long a record is kept after its turn ended. An agent's being closed
/// changes nothing.
pub const RECORD_RETENTION: TimeDelta = TimeDelta::days(90);

/// How often old records are looked for after the first time, at the start.
const PRUNE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// A turn's record as it is kept: masked, with the home folder said as `~`,
/// cut to [`MAX_RECORD_ENTRIES`].
pub(crate) struct KeptRecord {
    pub state: RecordState,
    pub summary: RecordSummary,
    pub entries: Vec<Value>,
    pub totals: Option<Value>,
    /// How many entries of the whole record the tool denied.
    pub denied: usize,
}

/// `record` as kept: every denied entry first, then the rest in the tool's
/// order, at most [`MAX_RECORD_ENTRIES`] (`truncated` when more); every
/// string and key of every entry masked by `masker`, and each occurrence of
/// `home` that stands alone written `~` (see `home_as_tilde`); `held_back` in the
/// summary; an unreadable record is `Unreadable` with
/// [`record_unreadable`]'s sentence and no entries.
pub(crate) fn keep(
    kind: SandboxKind,
    record: ToolRecord,
    masker: &Masker,
    home: Option<&Path>,
    held_back: Vec<String>,
) -> KeptRecord {
    let home = home
        .and_then(Path::to_str)
        .map(|home| home.trim_end_matches('/'));
    let home = home.filter(|home| !home.is_empty());
    let clean = |text: &str| match home {
        Some(home) => home_as_tilde(&masker.mask(text), home),
        None => masker.mask(text),
    };
    let ToolRecord::Read {
        entries,
        counts,
        totals,
        note,
    } = record
    else {
        return KeptRecord {
            state: RecordState::Unreadable,
            summary: RecordSummary {
                held_back,
                sentence: Some(record_unreadable(kind)),
                ..RecordSummary::default()
            },
            entries: Vec::new(),
            totals: None,
            denied: 0,
        };
    };
    let denied = entries.iter().filter(|entry| entry.denied).count();
    let truncated = entries.len() > MAX_RECORD_ENTRIES;
    let (first, rest): (Vec<RecordEntry>, Vec<RecordEntry>) =
        entries.into_iter().partition(|entry| entry.denied);
    let kept = first
        .into_iter()
        .chain(rest)
        .take(MAX_RECORD_ENTRIES)
        .map(|entry| cleaned(Value::Object(entry.fields), masker, home))
        .collect();
    let counts = counts
        .into_iter()
        .map(|(group, words)| {
            let words = words
                .into_iter()
                .map(|(word, count)| (clean(&word), count))
                .collect();
            (clean(&group), words)
        })
        .collect();
    KeptRecord {
        state: RecordState::Read,
        summary: RecordSummary {
            counts,
            held_back,
            truncated,
            note: note.map(|note| clean(&note)),
            sentence: None,
        },
        entries: kept,
        totals: totals.map(|totals| cleaned(totals, masker, home)),
        denied,
    }
}

/// `value` with every string and every key masked, then every `home` as `~`.
fn cleaned(mut value: Value, masker: &Masker, home: Option<&str>) -> Value {
    masker.mask_json(&mut value);
    if let Some(home) = home {
        let mut stack = vec![&mut value];
        while let Some(value) = stack.pop() {
            match value {
                Value::String(text) => *text = home_as_tilde(text, home),
                Value::Array(items) => stack.extend(items.iter_mut()),
                Value::Object(fields) => {
                    tilde_keys(fields, home);
                    stack.extend(fields.values_mut());
                }
                Value::Null | Value::Bool(_) | Value::Number(_) => {}
            }
        }
    }
    value
}

/// Writes `home` as `~` in each key of `fields`, keeping their order. A key
/// that comes to equal another gets " (2)", " (3)", ... after it.
fn tilde_keys(fields: &mut serde_json::Map<String, Value>, home: &str) {
    if !fields.keys().any(|key| key.contains(home)) {
        return;
    }
    let mut kept = serde_json::Map::new();
    for (key, value) in std::mem::take(fields) {
        let tilded = home_as_tilde(&key, home);
        let mut free = tilded.clone();
        let mut n = 1;
        while kept.contains_key(&free) {
            n += 1;
            free = format!("{tilded} ({n})");
        }
        kept.insert(free, value);
    }
    *fields = kept;
}

/// Whether `c` can go on a path's name, so that a home folder next to it is
/// part of a longer name and not the home folder.
fn continues_a_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '~')
}

/// `text` with each `home` that stands alone written `~`: it does not follow
/// a character that can go on a path's name, and it is followed by `/`, ends
/// the text, or is followed by a character that cannot go on a path's name
/// (a quote, a space, `:`, `;`, `,`, `)`, a newline), or by a `.` that no
/// such character follows (a sentence's end). A longer name that
/// holds it, such as `/mnt/HOME/x` or `HOMEother`, is left as it is.
pub(crate) fn home_as_tilde(text: &str, home: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut copied = 0;
    for (at, _) in text.match_indices(home) {
        if at < copied {
            continue;
        }
        let before = text[..at].chars().next_back();
        let mut after = text[at + home.len()..].chars();
        let alone_before = before.is_none_or(|c| !continues_a_name(c));
        let alone_after = match after.next() {
            None | Some('/') => true,
            // A dot goes on the name only when a name character follows it:
            // "in /home." ends a sentence, "/home.bak" is another name.
            Some('.') => after.next().is_none_or(|c| !continues_a_name(c)),
            Some(c) => !continues_a_name(c),
        };
        if alone_before && alone_after {
            out.push_str(&text[copied..at]);
            out.push('~');
            copied = at + home.len();
        }
    }
    out.push_str(&text[copied..]);
    out
}

/// Logs a kept record at `info`: the agent, the tool, the state and the
/// counts, and nothing else. The record's text and the home folder are never
/// in it.
pub(crate) fn log_kept(agent: AgentId, kind: SandboxKind, kept: &KeptRecord) {
    let state = match kept.state {
        RecordState::Read => "read",
        RecordState::Unreadable => "unreadable",
    };
    tracing::info!(
        agent_id = %agent,
        provider = %kind.word(),
        state,
        entries = kept.entries.len(),
        denied = kept.denied,
        "sandbox record kept"
    );
}

/// Deletes the records whose turn ended more than [`RECORD_RETENTION`] before
/// `now`, and answers how many.
///
/// # Errors
///
/// [`StoreError`] when the store fails.
pub async fn prune(store: &Store, now: DateTime<Utc>) -> Result<u64, StoreError> {
    store
        .prune_sandbox_records_before(now - RECORD_RETENTION)
        .await
}

/// [`prune`] at once, then every 24 hours, until `tasks` is cancelled. A
/// failure is logged by its class, never its text, and tried again next time.
///
/// The loop is not one of `tasks`' counted tasks: those hold off the daemon's
/// idle exit while they run, and this one never ends before the daemon does.
pub fn spawn_pruning(store: Store, tasks: &TaskScope) {
    spawn_pruning_with(store, tasks, PRUNE_EVERY, Utc::now);
}

/// [`spawn_pruning`] with its own interval and the time read from `now`, so a
/// test places records and waits as little as it likes. The handle ends when
/// `tasks` is cancelled.
fn spawn_pruning_with<F>(
    store: Store,
    tasks: &TaskScope,
    period: Duration,
    now: F,
) -> JoinHandle<()>
where
    F: Fn() -> DateTime<Utc> + Send + 'static,
{
    let cancel = tasks.child_token();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(period);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            // The first tick is at once.
            tokio::select! {
                () = cancel.cancelled() => return,
                _ = every.tick() => {}
            }
            match prune(&store, now()).await {
                Ok(0) => {}
                Ok(removed) => tracing::info!(removed, "old sandbox records pruned"),
                Err(e) => tracing::warn!(class = e.class(), "sandbox records could not be pruned"),
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use chrono::{TimeDelta, Utc};
    use serde_json::json;
    use smithagents_core::ids::{AgentId, MessageId};
    use smithagents_plugin_host::Secret;

    use super::*;
    use crate::secrets::AgentEnv;
    use crate::store::tests::seeded;
    use crate::store::{NewSandboxRecord, Store};

    /// Stores a record of a turn that ended at `ended`.
    async fn stored(store: &Store, agent: AgentId, ended: DateTime<Utc>) -> i64 {
        let summary = RecordSummary::default();
        let entries = [json!({"command": "git status"})];
        let record = NewSandboxRecord {
            agent_id: agent,
            message_id: MessageId::new(),
            provider: SandboxKind::StrandsBox,
            started_at: ended - TimeDelta::minutes(5),
            ended_at: ended,
            state: RecordState::Read,
            summary: &summary,
            entries: &entries,
            totals: None,
        };
        store
            .insert_sandbox_record(&record)
            .await
            .unwrap_or_else(|e| panic!("no record stored: {e}"))
    }

    #[tokio::test]
    async fn the_daily_pruning_is_not_a_task_that_holds_off_the_idle_exit() {
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e}"));
        let agent = seeded(&store, &["amber"]).await[0].id;
        stored(&store, agent, Utc::now() - TimeDelta::days(91)).await;
        let tasks = TaskScope::new();

        spawn_pruning(store.clone(), &tasks);

        // The first prune has run once the old record is gone.
        let mut waited = 0;
        while !store
            .sandbox_records(agent, None, 100)
            .await
            .unwrap()
            .is_empty()
        {
            assert!(waited < 500, "the first prune never ran");
            waited += 1;
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(tasks.active_count(), 0, "the loop is counted as a task");
        tasks.cancel();
    }

    /// Waits until the agent has `left` records.
    async fn wait_for_records(store: &Store, agent: AgentId, left: usize) {
        for _ in 0..500 {
            let held = store.sandbox_records(agent, None, 100).await.unwrap().len();
            if held == left {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the agent never came to hold {left} records");
    }

    // The interval is a few milliseconds here, not a paused clock's day: a
    // paused clock jumps ahead while the store's own thread works, so ticks
    // would come at once and the count would say nothing.
    #[tokio::test]
    async fn pruning_runs_at_once_then_again_and_stops_when_cancelled() {
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e}"));
        let agent = seeded(&store, &["amber"]).await[0].id;
        let now = Utc::now();
        let period = Duration::from_millis(300);
        let ticks = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&ticks);
        let tasks = TaskScope::new();
        stored(&store, agent, now - TimeDelta::days(91)).await;
        stored(&store, agent, now - TimeDelta::days(1)).await;

        let handle = spawn_pruning_with(store.clone(), &tasks, period, move || {
            counted.fetch_add(1, Ordering::SeqCst);
            now
        });

        // The first tick prunes at once: the old record goes, the young stays.
        wait_for_records(&store, agent, 1).await;
        assert!(ticks.load(Ordering::SeqCst) >= 1);

        // A later tick prunes what was stored since.
        stored(&store, agent, now - TimeDelta::days(95)).await;
        wait_for_records(&store, agent, 1).await;

        // Cancelling ends the loop: no tick comes after it.
        tasks.cancel();
        handle
            .await
            .unwrap_or_else(|e| panic!("the loop did not end cleanly: {e}"));
        let after = ticks.load(Ordering::SeqCst);
        assert!(after >= 2, "no later tick ran: {after}");
        tokio::time::sleep(period * 3).await;
        assert_eq!(ticks.load(Ordering::SeqCst), after);
    }

    #[tokio::test]
    async fn records_older_than_90_days_are_pruned_and_closed_agents_keep_theirs() {
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e}"));
        let agents = seeded(&store, &["amber"]).await;
        let agent = agents[0].id;
        let now = Utc::now();
        // The agent is closed: its records are kept all the same.
        store.close_agent(agent, now).await.unwrap();
        let summary = RecordSummary::default();
        let entries = [json!({"command": "git status"})];
        let mut ids = Vec::new();
        for days in [91, 89, 0] {
            let ended = now - TimeDelta::days(days);
            let record = NewSandboxRecord {
                agent_id: agent,
                message_id: MessageId::new(),
                provider: SandboxKind::StrandsBox,
                started_at: ended - TimeDelta::minutes(5),
                ended_at: ended,
                state: RecordState::Read,
                summary: &summary,
                entries: &entries,
                totals: None,
            };
            ids.push(store.insert_sandbox_record(&record).await.unwrap());
        }

        assert_eq!(prune(&store, now).await.unwrap(), 1);

        let left = store.sandbox_records(agent, None, 100).await.unwrap();
        // Newest first: the one that ended now, then the one 89 days ago.
        assert_eq!(
            left.iter().map(|row| row.id).collect::<Vec<_>>(),
            [ids[2], ids[1]]
        );
        for id in [ids[2], ids[1]] {
            let whole = store.sandbox_record(agent, id).await.unwrap();
            assert_eq!(whole.map(|r| r.entries), Some(entries.to_vec()));
        }
        assert!(store.sandbox_record(agent, ids[0]).await.unwrap().is_none());
        // Nothing more is due, and the cut is the retention itself.
        assert_eq!(prune(&store, now).await.unwrap(), 0);
        assert_eq!(RECORD_RETENTION, TimeDelta::days(90));
    }

    fn masker() -> Masker {
        Masker::new(&AgentEnv::new(vec![(
            "GH_TOKEN".into(),
            Secret::new("5ecret-gh-0042"),
        )]))
    }

    fn entry(denied: bool, n: u64, resource: &str) -> RecordEntry {
        let mut fields = serde_json::Map::new();
        fields.insert("time".into(), n.into());
        fields.insert(
            "result".into(),
            (if denied { "deny" } else { "permit" }).into(),
        );
        fields.insert("resource".into(), resource.into());
        RecordEntry { denied, fields }
    }

    #[test]
    fn a_kept_record_is_masked_and_says_home_as_a_tilde() {
        let record = ToolRecord::Read {
            entries: vec![
                entry(
                    false,
                    1,
                    "curl -H 'Authorization: token 5ecret-gh-0042' https://api.github.com",
                ),
                entry(false, 2, "/path/to/home/.ssh/id_ed25519"),
                entry(false, 3, "/path/to/homework/notes"),
                entry(false, 4, "/path/to/home"),
            ],
            counts: BTreeMap::from([("result".into(), BTreeMap::from([("permit".into(), 4)]))]),
            totals: None,
            note: None,
        };
        let kept = keep(
            SandboxKind::StrandsBox,
            record,
            &masker(),
            Some(Path::new("/path/to/home")),
            vec!["NPM_TOKEN".into()],
        );
        let text = serde_json::to_string(&kept.entries).unwrap();
        assert!(
            !text.contains("5ecret-gh-0042") && text.contains("[GH_TOKEN]"),
            "{text}"
        );
        assert!(
            text.contains("~/.ssh/id_ed25519") && !text.contains("/path/to/home/"),
            "{text}"
        );
        assert!(
            text.contains("/path/to/homework/notes"),
            "a longer name is not the home: {text}"
        );
        assert!(
            text.contains("\"resource\":\"~\""),
            "the home itself is a tilde: {text}"
        );
        assert_eq!(kept.summary.held_back, ["NPM_TOKEN"]);
        assert_eq!(kept.summary.counts["result"]["permit"], 4);
        assert_eq!(kept.state, RecordState::Read);
    }

    #[test]
    fn denied_first_then_the_tool_s_order_and_at_most_5000() {
        let entries: Vec<RecordEntry> =
            (0..6_000).map(|n| entry(n % 1000 == 999, n, "x")).collect();
        let record = ToolRecord::Read {
            entries,
            counts: BTreeMap::new(),
            totals: None,
            note: None,
        };
        let kept = keep(SandboxKind::StrandsBox, record, &masker(), None, vec![]);
        assert_eq!(kept.entries.len(), MAX_RECORD_ENTRIES);
        assert!(kept.summary.truncated);
        assert_eq!(kept.denied, 6);
        let times: Vec<u64> = kept
            .entries
            .iter()
            .map(|e| e["time"].as_u64().unwrap())
            .collect();
        assert_eq!(&times[..6], &[999, 1999, 2999, 3999, 4999, 5999]);
        assert_eq!(&times[6..9], &[0, 1, 2]);
    }

    #[test]
    fn an_unreadable_record_says_so() {
        let kept = keep(
            SandboxKind::DockerSandboxes,
            ToolRecord::Unreadable,
            &masker(),
            None,
            vec!["NPM_TOKEN".into()],
        );
        assert_eq!(kept.state, RecordState::Unreadable);
        assert_eq!(
            kept.summary.sentence.as_deref(),
            Some("The record Docker Sandboxes kept of this turn could not be read.")
        );
        assert!(kept.entries.is_empty());
        assert_eq!(kept.summary.held_back, ["NPM_TOKEN"]);
    }

    /// The `resource` of each of `resources` as kept, home `/path/to/home`.
    fn kept_resources(resources: &[&str]) -> Vec<String> {
        let record = ToolRecord::Read {
            entries: resources
                .iter()
                .zip(1..)
                .map(|(resource, n)| entry(false, n, resource))
                .collect(),
            counts: BTreeMap::new(),
            totals: None,
            note: None,
        };
        let kept = keep(
            SandboxKind::StrandsBox,
            record,
            &masker(),
            Some(Path::new("/path/to/home")),
            vec![],
        );
        kept.entries
            .iter()
            .map(|e| e["resource"].as_str().unwrap_or_default().to_owned())
            .collect()
    }

    #[test]
    fn the_home_is_a_tilde_where_it_stands_alone_at_both_edges() {
        let kept = kept_resources(&[
            "cd '/path/to/home' ",
            "HOME=/path/to/home git",
            "PATH=/path/to/home:/usr/bin",
            "\"/path/to/home\"",
            "(/path/to/home)",
            "/mnt/path/to/home/x",
            "/path/to/homeother",
            "/path/to/home.bak",
            "a/path/to/home",
            "in /path/to/home.",
            "/path/to/home.d/x",
        ]);
        assert_eq!(
            kept,
            [
                "cd '~' ",
                "HOME=~ git",
                "PATH=~:/usr/bin",
                "\"~\"",
                "(~)",
                "/mnt/path/to/home/x",
                "/path/to/homeother",
                "/path/to/home.bak",
                "a/path/to/home",
                "in ~.",
                "/path/to/home.d/x",
            ]
        );
    }

    #[test]
    fn a_key_holding_the_home_is_kept_with_a_tilde() {
        let mut fields = serde_json::Map::new();
        fields.insert("/path/to/home/.ssh".into(), json!({"/path/to/home": 1}));
        let record = ToolRecord::Read {
            entries: vec![RecordEntry {
                denied: false,
                fields,
            }],
            counts: BTreeMap::new(),
            totals: Some(json!({"/path/to/home/x": "5ecret-gh-0042"})),
            note: None,
        };
        let kept = keep(
            SandboxKind::StrandsBox,
            record,
            &masker(),
            Some(Path::new("/path/to/home")),
            vec![],
        );
        assert_eq!(kept.entries, [json!({"~/.ssh": {"~": 1}})]);
        assert_eq!(kept.totals, Some(json!({"~/x": "[GH_TOKEN]"})));
    }
}
