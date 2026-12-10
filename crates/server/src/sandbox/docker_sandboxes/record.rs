//! A turn's record: the differences of sbx's running totals.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::env::SbxConfig;
use super::runner::{call_sbx, SbxCall, SbxOut};
use crate::sandbox::record::{RECORD_MAX_BYTES, RECORD_READ_FOR};
use crate::sandbox::{RecordEntry, ToolRecord};

/// One host's running total in sbx's log, allowed or blocked.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostTotal {
    pub host: String,
    pub blocked: bool,
    /// How many requests sbx counted for the host since the sandbox was made.
    pub count: u64,
    pub proxy_type: Option<String>,
    pub rule: Option<String>,
    pub reason: Option<String>,
}

impl fmt::Debug for HostTotal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostTotal")
            .field("blocked", &self.blocked)
            .field("count", &self.count)
            .finish_non_exhaustive()
    }
}

/// What a record says when sbx's totals fell since the last turn: every total
/// is shown as it is, and these are not this turn's alone.
pub const RESET_NOTE: &str = "Counted since this sandbox was made, not for this turn alone.";

/// The members of the one allowed entry that has been recorded; an entry in an
/// array with no `rule` and no `reason` is allowed only when it has no other.
const ALLOWED_MEMBERS: [&str; 6] = [
    "count",
    "host",
    "proxy_type",
    "sandbox_id",
    "first_seen",
    "last_seen",
];

/// A host and whether it was blocked: what a total is counted by.
type Key = (String, bool);

/// `policy log N --json --limit 0`: sbx's running totals of the sandbox, every
/// host, whatever the limit would cut.
#[must_use]
pub fn policy_log_args(name: &str) -> Vec<String> {
    super::runner::args(&["policy", "log", name, "--json", "--limit", "0"])
}

/// Where an entry stands in the answer, which says whether it was blocked.
#[derive(Clone, Copy)]
enum Group {
    Allowed,
    Blocked,
    /// A bare array: the entry's own members say.
    Array,
}

/// A string member that may be missing: `Some(None)` for none (a `null` is
/// none too), `None` for one that is there and is not a string.
fn optional_text(object: &serde_json::Map<String, Value>, key: &str) -> Option<Option<String>> {
    match object.get(key) {
        None | Some(Value::Null) => Some(None),
        Some(value) => value.as_str().map(|text| Some(text.to_owned())),
    }
}

/// One entry, or `None` when it cannot be read: no string `host`, no
/// non-negative integer `count`, a `proxy_type`, `rule` or `reason` that is
/// neither a string nor `null` (a `null` is the member absent), or, in a bare
/// array, no sign of being blocked and a member the recorded allowed entry has
/// not. No other member's value is read.
fn entry_of(value: &Value, group: Group) -> Option<HostTotal> {
    let object = value.as_object()?;
    let host = object.get("host")?.as_str()?.to_owned();
    let count = object.get("count")?.as_u64()?;
    let proxy_type = optional_text(object, "proxy_type")?;
    let rule = optional_text(object, "rule")?;
    let reason = optional_text(object, "reason")?;
    let blocked = match group {
        Group::Allowed => false,
        Group::Blocked => true,
        Group::Array if rule.is_some() || reason.is_some() => true,
        Group::Array if object.keys().all(|k| ALLOWED_MEMBERS.contains(&k.as_str())) => false,
        Group::Array => return None,
    };
    Some(HostTotal {
        host,
        blocked,
        count,
        proxy_type,
        rule,
        reason,
    })
}

/// The totals in what `policy log --json` printed: a JSON array of per-host
/// objects, or an object whose array members `allowed` and `blocked` hold
/// them. Anything else at the top is `None`. With the totals, how many
/// entries could not be read: those are counted, never taken as allowed.
#[must_use]
pub fn totals_of(stdout: &[u8]) -> Option<(Vec<HostTotal>, u64)> {
    let value: Value = serde_json::from_slice(stdout).ok()?;
    let mut groups: Vec<(&Vec<Value>, Group)> = Vec::new();
    match &value {
        Value::Array(items) => groups.push((items, Group::Array)),
        Value::Object(object) => {
            for (key, group) in [("allowed", Group::Allowed), ("blocked", Group::Blocked)] {
                match object.get(key) {
                    None => {}
                    Some(Value::Array(items)) => groups.push((items, group)),
                    Some(_) => return None,
                }
            }
            if groups.is_empty() {
                return None;
            }
        }
        _ => return None,
    }
    let (mut totals, mut unreadable) = (Vec::new(), 0u64);
    for (items, group) in groups {
        for item in items {
            match entry_of(item, group) {
                Some(total) => totals.push(total),
                None => unreadable += 1,
            }
        }
    }
    Some((totals, unreadable))
}

/// The totals by host, an entry counted again under a key adding to it.
fn counted(totals: &[HostTotal]) -> BTreeMap<Key, u64> {
    let mut by_key = BTreeMap::new();
    for total in totals {
        let kept: &mut u64 = by_key
            .entry((total.host.clone(), total.blocked))
            .or_default();
        *kept = kept.saturating_add(total.count);
    }
    by_key
}

/// One entry of a record: `host`, `count`, `result` and, when sbx gave them,
/// `proxy_type`, `rule` and `reason`.
fn entry_for(total: &HostTotal, count: u64) -> RecordEntry {
    let mut fields = serde_json::Map::new();
    fields.insert("host".into(), Value::from(total.host.clone()));
    fields.insert("count".into(), Value::from(count));
    let result = if total.blocked { "blocked" } else { "allowed" };
    fields.insert("result".into(), Value::from(result));
    for (key, member) in [
        ("proxy_type", &total.proxy_type),
        ("rule", &total.rule),
        ("reason", &total.reason),
    ] {
        if let Some(text) = member {
            fields.insert(key.into(), Value::from(text.clone()));
        }
    }
    RecordEntry {
        denied: total.blocked,
        fields,
    }
}

/// The record of a turn from sbx's totals now (`unreadable`: the entries of
/// that answer that could not be read) and the totals the last read kept. With
/// none, the first turn, every total is an entry; so it is when a total fell
/// or a host of `before` is gone (sbx's log was reset), and then `note` says
/// so. Otherwise an entry is the rise of each total that rose.
#[must_use]
pub fn turn_record(now: &[HostTotal], unreadable: u64, before: Option<&[HostTotal]>) -> ToolRecord {
    let now_by = counted(now);
    let before_by = before.map(counted);
    let reset = before_by.as_ref().is_some_and(|kept| {
        kept.iter()
            .any(|(key, count)| now_by.get(key).is_none_or(|now| now < count))
    });
    let by_rise = before_by.as_ref().filter(|_| !reset);
    let mut seen = BTreeSet::new();
    let mut entries = Vec::new();
    for total in now {
        let key = (total.host.clone(), total.blocked);
        if !seen.insert(key.clone()) {
            continue;
        }
        let count = now_by.get(&key).copied().unwrap_or(total.count);
        let shown = match by_rise {
            Some(kept) => count.saturating_sub(kept.get(&key).copied().unwrap_or(0)),
            None => count,
        };
        if by_rise.is_none() || shown > 0 {
            entries.push(entry_for(total, shown));
        }
    }
    let of = |denied: bool| {
        let found = entries.iter().filter(|e| e.denied == denied).count();
        u64::try_from(found).unwrap_or(u64::MAX)
    };
    let mut hosts = BTreeMap::from([
        ("allowed".to_owned(), of(false)),
        ("blocked".to_owned(), of(true)),
    ]);
    if unreadable > 0 {
        hosts.insert("unreadable".to_owned(), unreadable);
    }
    ToolRecord::Read {
        entries,
        counts: BTreeMap::from([("hosts".to_owned(), hosts)]),
        totals: serde_json::to_value(now).ok(),
        note: reset.then(|| RESET_NOTE.to_owned()),
    }
}

/// sbx's totals for the sandbox `name`: the call is bounded by
/// `RECORD_READ_FOR` and its stdout kept up to `RECORD_MAX_BYTES`. A non-zero
/// exit, a cut, a call that did not answer or an answer that cannot be read is
/// `None`.
pub async fn read_totals(
    file: &Path,
    config: &SbxConfig,
    name: &str,
) -> Option<(Vec<HostTotal>, u64)> {
    let answer = call_sbx(
        file,
        SbxCall {
            args: policy_log_args(name),
            cwd: config.paths.home.clone(),
            env: config.env.call_env(&[]),
            stdin: None,
            stdout: SbxOut::Keep {
                max: RECORD_MAX_BYTES,
            },
            timeout: RECORD_READ_FOR,
        },
    )
    .await
    .ok()?;
    if answer.code != Some(0) {
        return None;
    }
    totals_of(&answer.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn total(host: &str, blocked: bool, count: u64) -> HostTotal {
        HostTotal {
            host: host.into(),
            blocked,
            count,
            proxy_type: Some("forward".into()),
            rule: blocked.then(|| "default".into()),
            reason: blocked.then(|| "not allowed".into()),
        }
    }

    /// The rows of a read record: each entry's host and count.
    fn rows(entries: &[crate::sandbox::RecordEntry]) -> Vec<(String, u64)> {
        entries
            .iter()
            .map(|e| {
                let host = e.fields.get("host").and_then(|v| v.as_str());
                let count = e.fields.get("count").and_then(serde_json::Value::as_u64);
                (
                    host.unwrap_or_else(|| panic!("an entry has no host"))
                        .to_owned(),
                    count.unwrap_or_else(|| panic!("an entry has no count")),
                )
            })
            .collect()
    }

    #[test]
    fn a_turn_s_entries_are_the_rises_since_the_last_turn() {
        let before = [
            total("api.anthropic.com", false, 10),
            total("telemetry.example.com", true, 2),
        ];
        let now = [
            total("api.anthropic.com", false, 14),
            total("telemetry.example.com", true, 2),
            total("registry.npmjs.org", false, 3),
        ];
        let ToolRecord::Read {
            entries,
            counts,
            totals,
            note,
        } = turn_record(&now, 0, Some(&before))
        else {
            panic!("unreadable")
        };
        assert_eq!(
            rows(&entries),
            [
                ("api.anthropic.com".to_owned(), 4),
                ("registry.npmjs.org".to_owned(), 3)
            ]
        );
        assert_eq!(counts["hosts"]["allowed"], 2);
        assert_eq!(counts["hosts"]["blocked"], 0);
        assert_eq!(note, None);
        assert_eq!(
            totals
                .unwrap_or_else(|| panic!("no totals"))
                .as_array()
                .map(Vec::len),
            Some(3)
        );
    }

    #[test]
    fn the_first_turn_is_the_totals_and_a_fall_is_a_reset() {
        let now = [
            total("api.anthropic.com", false, 5),
            total("telemetry.example.com", true, 1),
        ];
        let ToolRecord::Read { entries, note, .. } = turn_record(&now, 0, None) else {
            panic!("unreadable")
        };
        assert_eq!(entries.len(), 2);
        assert!(entries[1].denied);
        assert_eq!(note, None);
        let before = [total("api.anthropic.com", false, 9)];
        let ToolRecord::Read { entries, note, .. } = turn_record(&now, 0, Some(&before)) else {
            panic!("unreadable")
        };
        assert_eq!(entries.len(), 2);
        assert_eq!(note.as_deref(), Some(RESET_NOTE));
    }

    #[test]
    fn entries_that_could_not_be_read_are_counted_beside_the_hosts() {
        let now = [total("api.anthropic.com", false, 5)];
        let ToolRecord::Read { counts, .. } = turn_record(&now, 2, None) else {
            panic!("unreadable")
        };
        assert_eq!(counts["hosts"]["unreadable"], 2);
        assert_eq!(counts["hosts"]["allowed"], 1);
        let ToolRecord::Read { counts, .. } = turn_record(&now, 0, None) else {
            panic!("unreadable")
        };
        assert!(!counts["hosts"].contains_key("unreadable"));
    }

    #[test]
    fn the_totals_are_read_in_either_shape_and_nothing_else() {
        let array = br#"[{"count":3,"first_seen":"t","last_seen":"t","host":"api.anthropic.com","proxy_type":"forward","sandbox_id":"s"},
                    {"count":1,"host":"telemetry.example.com","proxy_type":"forward","rule":"default","reason":"not allowed","sandbox_id":"s"}]"#;
        let (read, unreadable) = totals_of(array).unwrap_or_else(|| panic!("unreadable"));
        assert_eq!(unreadable, 0);
        assert_eq!(read.len(), 2);
        assert!(!read[0].blocked && read[1].blocked);
        let object = br#"{"allowed":[{"count":3,"host":"api.anthropic.com"}],"blocked":[{"count":1,"host":"telemetry.example.com"}]}"#;
        assert_eq!(
            totals_of(object)
                .unwrap_or_else(|| panic!("unreadable"))
                .0
                .len(),
            2
        );
        for bad in [&b"not json"[..], br#"{"rows":[]}"#] {
            assert_eq!(totals_of(bad), None);
        }
        // An entry it cannot read is counted as unreadable, never as allowed.
        for odd in [
            &br#"[{"count":-1,"host":"h"}]"#[..],
            br#"[{"count":1}]"#,
            br#"[{"count":1,"host":"h","verdict":"deny"}]"#,
        ] {
            assert_eq!(totals_of(odd), Some((vec![], 1)));
        }
        let (read, unreadable) =
            totals_of(br#"{"allowed":[],"blocked":[{"count":2,"host":"h","verdict":"deny"}]}"#)
                .unwrap_or_else(|| panic!("unreadable"));
        assert!(read[0].blocked && unreadable == 0);
    }

    #[test]
    fn the_totals_are_read_from_the_members_sbx_recorded() {
        // The members of an entry as sbx printed them, with invented values.
        let answer = br#"{
            "allowed":[{"sandbox_id":"sa-000000-000000000001","host":"api.example.invalid","proxy_type":"forward","count":7,"first_seen":"2026-01-01T00:00:00Z","last_seen":"2026-01-01T00:05:00Z"}],
            "blocked":[{"sandbox_id":"sa-000000-000000000001","host":"tracker.example.invalid","proxy_type":"transparent","count":2,"first_seen":"2026-01-01T00:01:00Z","last_seen":"2026-01-01T00:02:00Z","rule":"deny-all","reason":"no rule allows it"}]
        }"#;
        let (read, unreadable) = totals_of(answer).unwrap_or_else(|| panic!("unreadable"));
        assert_eq!(unreadable, 0);
        assert_eq!(
            read,
            [
                HostTotal {
                    host: "api.example.invalid".into(),
                    blocked: false,
                    count: 7,
                    proxy_type: Some("forward".into()),
                    rule: None,
                    reason: None,
                },
                HostTotal {
                    host: "tracker.example.invalid".into(),
                    blocked: true,
                    count: 2,
                    proxy_type: Some("transparent".into()),
                    rule: Some("deny-all".into()),
                    reason: Some("no rule allows it".into()),
                },
            ]
        );
    }

    #[test]
    fn a_member_that_is_not_text_makes_an_entry_unreadable_and_a_null_is_absent() {
        for member in ["proxy_type", "rule", "reason"] {
            for odd in ["3", "true", "[\"x\"]", "{}"] {
                let answer =
                    format!(r#"{{"blocked":[{{"host":"h","count":1,"{member}":{odd}}}]}}"#);
                assert_eq!(
                    totals_of(answer.as_bytes()),
                    Some((vec![], 1)),
                    "{member}: {odd}"
                );
            }
        }
        let nulls = br#"{"allowed":[{"host":"a","count":1,"proxy_type":null}],"blocked":[{"host":"b","count":2,"proxy_type":null,"rule":null,"reason":null}]}"#;
        let (read, unreadable) = totals_of(nulls).unwrap_or_else(|| panic!("unreadable"));
        assert_eq!(unreadable, 0, "a null was taken for an unreadable entry");
        assert_eq!(read.len(), 2);
        assert!(!read[0].blocked && read[1].blocked);
        assert_eq!(
            (&read[1].proxy_type, &read[1].rule, &read[1].reason),
            (&None, &None, &None)
        );
    }

    #[test]
    fn an_object_with_one_group_and_one_that_is_no_list_are_told_apart() {
        let (read, _) = totals_of(br#"{"allowed":[{"host":"a","count":2}]}"#)
            .unwrap_or_else(|| panic!("a one-member object was refused"));
        assert_eq!(read.len(), 1);
        assert!(!read[0].blocked);
        let (read, _) = totals_of(br#"{"blocked":[{"host":"b","count":1}]}"#)
            .unwrap_or_else(|| panic!("a one-member object was refused"));
        assert!(read[0].blocked);
        for bad in [
            &br#"{"allowed":3,"blocked":[]}"#[..],
            br#"{"allowed":null}"#,
            br#"{"allowed":[],"blocked":{"host":"b"}}"#,
        ] {
            assert_eq!(totals_of(bad), None);
        }
    }

    #[test]
    fn a_total_that_is_gone_since_the_last_turn_is_a_reset() {
        let before = [
            total("api.anthropic.com", false, 9),
            total("telemetry.example.com", true, 2),
        ];
        let now = [total("api.anthropic.com", false, 12)];
        let ToolRecord::Read { entries, note, .. } = turn_record(&now, 0, Some(&before)) else {
            panic!("unreadable")
        };
        assert_eq!(note.as_deref(), Some(RESET_NOTE));
        assert_eq!(rows(&entries), [("api.anthropic.com".to_owned(), 12)]);
    }

    #[test]
    fn a_rise_of_nothing_gives_no_entry() {
        let totals = [total("api.anthropic.com", false, 9)];
        let ToolRecord::Read {
            entries, counts, ..
        } = turn_record(&totals, 0, Some(&totals))
        else {
            panic!("unreadable")
        };
        assert!(entries.is_empty(), "{:?}", rows(&entries));
        assert_eq!(counts["hosts"]["allowed"], 0);
    }

    #[test]
    fn two_entries_of_one_host_and_flag_are_one_total_added_together() {
        let now = [
            total("api.anthropic.com", false, 3),
            total("api.anthropic.com", false, 4),
            total("api.anthropic.com", true, 1),
        ];
        let ToolRecord::Read {
            entries, counts, ..
        } = turn_record(&now, 0, None)
        else {
            panic!("unreadable")
        };
        assert_eq!(
            rows(&entries),
            [
                ("api.anthropic.com".to_owned(), 7),
                ("api.anthropic.com".to_owned(), 1)
            ]
        );
        assert_eq!(counts["hosts"]["allowed"], 1);
        assert_eq!(counts["hosts"]["blocked"], 1);
        // And the rise is taken from the sum.
        let before = [
            total("api.anthropic.com", false, 5),
            total("api.anthropic.com", true, 1),
        ];
        let ToolRecord::Read { entries, .. } = turn_record(&now, 0, Some(&before)) else {
            panic!("unreadable")
        };
        assert_eq!(rows(&entries), [("api.anthropic.com".to_owned(), 2)]);
    }
}
