//! Parser for `claude -p --output-format stream-json --verbose
//! --include-partial-messages` lines.

use chrono::{DateTime, Utc};
use serde_json::Value;
use smithagents_core::limits::{PlanStatus, RateLimitReading, TurnUsage};

use super::{HarnessEvent, KeySource, Refusal, SignInReading};

#[derive(Debug, thiserror::Error)]
pub enum ParseError {
    #[error("invalid json: {0}")]
    InvalidJson(#[from] serde_json::Error),
}

const SUMMARY_MAX_CHARS: usize = 80;
/// The longest plan window name kept as written.
const WINDOW_MAX_CHARS: usize = 40;
/// A reset time of this many or more is in milliseconds, not seconds (in
/// seconds it would be past the year 5000).
const RESET_MILLIS_FROM: f64 = 1e11;
/// The first moment past the year 9999, in milliseconds since 1970. The
/// store keeps a time with four digits of year, so a reset time from here on
/// (a reset given in microseconds is one) is not read.
const RESET_MILLIS_BEFORE: f64 = 253_402_300_800_000.0;

/// Parse one stream-json line into at most one event.
///
/// Whole-message `assistant` text blocks are ignored because the same text
/// already arrived as `text_delta` stream events (with
/// `--include-partial-messages`); mapping both would double-count. The start
/// of each text block is reported, so separate blocks can be kept apart.
/// Stream events of sub-agents (a non-null `parent_tool_use_id`) are ignored.
/// If one
/// `assistant` message holds several `tool_use` blocks only the first is
/// returned here; use [`parse_events`] to get all of them.
///
/// The event is the first that [`parse_events`] yields, so a `result` line
/// that reports its usage gives its [`HarnessEvent::Usage`] and its
/// `TurnCompleted` is dropped. Only tests call this; the harness reads every
/// line with [`parse_events`].
pub fn parse_line(line: &str) -> Result<Option<HarnessEvent>, ParseError> {
    Ok(parse_events(line)?.into_iter().next())
}

/// Like [`parse_line`] but returns every event the line yields. A `result`
/// line yields its [`HarnessEvent::Usage`] (when it has one) before its
/// [`HarnessEvent::TurnCompleted`].
pub fn parse_events(line: &str) -> Result<Vec<HarnessEvent>, ParseError> {
    let v: Value = serde_json::from_str(line)?;
    let str_at = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
    let events = match v.get("type").and_then(Value::as_str) {
        Some("system") if v.get("subtype").and_then(Value::as_str) == Some("init") => {
            str_at(&v, "session_id")
                .map(|session_id| HarnessEvent::SessionStarted { session_id })
                .into_iter()
                .chain(
                    key_source_of(&v)
                        .map(|key| HarnessEvent::SignIn(SignInReading::KeySource(key))),
                )
                .collect()
        }
        // A sub-agent (Task tool) streams its own messages, marked with the id
        // of the tool call that started it; they are not this agent's reply.
        Some("stream_event") if v.get("parent_tool_use_id").is_some_and(|p| !p.is_null()) => {
            Vec::new()
        }
        Some("stream_event") => {
            let event = v.get("event");
            match type_of(event) {
                Some("content_block_start")
                    if type_of(event.and_then(|e| e.get("content_block"))) == Some("text") =>
                {
                    vec![HarnessEvent::TextBlockStarted]
                }
                Some("content_block_delta") => {
                    let delta = event.and_then(|e| e.get("delta"));
                    match delta.and_then(|d| str_at(d, "text")) {
                        Some(text) if type_of(delta) == Some("text_delta") => {
                            vec![HarnessEvent::AssistantText { text }]
                        }
                        _ => Vec::new(),
                    }
                }
                _ => Vec::new(),
            }
        }
        // A refusal comes before the line's tool calls (a refused turn has none).
        Some("assistant") => refusal_of(&v)
            .map(HarnessEvent::Refusal)
            .into_iter()
            .chain(
                v.get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(Value::as_array)
                    .map(|blocks| {
                        blocks
                            .iter()
                            .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"))
                            .filter_map(|b| {
                                Some(HarnessEvent::ToolUse {
                                    name: str_at(b, "name")?,
                                    summary: b
                                        .get("input")
                                        .map(summarize_input)
                                        .unwrap_or_default(),
                                })
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default(),
            )
            .collect(),
        // The usage is reported whether or not the turn can complete, and a
        // refusal comes before the completion it ends.
        Some("result") => usage_of(&v)
            .map(HarnessEvent::Usage)
            .into_iter()
            .chain(refusal_of(&v).map(HarnessEvent::Refusal))
            .chain(result_readings(&v).map(HarnessEvent::SignIn))
            .chain(
                str_at(&v, "session_id").map(|session_id| HarnessEvent::TurnCompleted {
                    session_id,
                    is_error: v.get("is_error").and_then(Value::as_bool).unwrap_or(false),
                    result_text: str_at(&v, "result"),
                }),
            )
            .collect(),
        // The spelling of this line is not documented: one that cannot be
        // read is skipped, never failing the turn.
        Some("rate_limit_event") => match rate_limit_of(&v) {
            Some(reading) => vec![HarnessEvent::RateLimit(reading)],
            None => {
                // Only the status is logged, cut to a window name's length:
                // the rest of the line can be of any size.
                let status: Option<String> = v
                    .pointer("/rate_limit_info/status")
                    .and_then(Value::as_str)
                    .map(|status| status.chars().take(WINDOW_MAX_CHARS).collect());
                tracing::debug!(?status, "skipping a rate-limit line that cannot be read");
                Vec::new()
            }
        },
        _ => Vec::new(),
    };
    Ok(events)
}

/// What an `assistant` or a `result` line says about the program's sign-in,
/// by members whose values are fixed words or a number, never the text.
///
/// In this order: `api_error` of `no_credential` (the program has no sign-in
/// at all; it wins over the line's `error` word, so a signed-out turn reads
/// one category, not two); then an `assistant` line's `error` of
/// `authentication_failed`, `account_on_hold` or `oauth_org_not_allowed`;
/// then an error `result` line's (`is_error` true) `api_error_status` of the
/// integer 401. Nothing else is read: `terminal_reason` and the text appear
/// in a refusal and in other errors alike, and the text is the program's own.
fn refusal_of(line: &Value) -> Option<Refusal> {
    if line.get("api_error").and_then(Value::as_str) == Some("no_credential") {
        return Some(Refusal::NotSignedIn);
    }
    match type_of(Some(line)) {
        Some("assistant") => match line.get("error").and_then(Value::as_str)? {
            "authentication_failed" => Some(Refusal::AuthenticationFailed),
            "account_on_hold" => Some(Refusal::AccountOnHold),
            "oauth_org_not_allowed" => Some(Refusal::OrganizationNotAllowed),
            _ => None,
        },
        // Only an error result: one that is not an error is an answer.
        Some("result") => (line.get("is_error").and_then(Value::as_bool) == Some(true)
            && line.get("api_error_status").and_then(Value::as_u64) == Some(401))
        .then_some(Refusal::Unauthorized),
        _ => None,
    }
}

/// Where the init line says the run's key came from: its `apiKeySource`, one
/// of four spellings. Any other value, or none, is no reading.
fn key_source_of(init: &Value) -> Option<KeySource> {
    match init.get("apiKeySource").and_then(Value::as_str)? {
        "ANTHROPIC_API_KEY" => Some(KeySource::AnthropicApiKey),
        "apiKeyHelper" => Some(KeySource::ApiKeyHelper),
        "/login managed key" => Some(KeySource::LoginManagedKey),
        "none" => Some(KeySource::None),
        _ => None,
    }
}

/// What a `result` line says of the sign-in beside a refusal: that it has an
/// `api_error_status` member at all (a null one too, as the recorded stream
/// of an answered turn has), and when the login ends
/// (`credential_expires_at`, a time as RFC 3339; anything else is no reading).
fn result_readings(result: &Value) -> impl Iterator<Item = SignInReading> {
    let status = result
        .get("api_error_status")
        .map(|_| SignInReading::ResultCarriesStatus);
    let ends = result
        .get("credential_expires_at")
        .and_then(Value::as_str)
        .and_then(|at| at.parse::<DateTime<Utc>>().ok())
        .map(SignInReading::CredentialExpiresAt);
    status.into_iter().chain(ends)
}

/// A result object's usage: `usage.input_tokens`, `usage.output_tokens`,
/// `usage.cache_creation_input_tokens`, `usage.cache_read_input_tokens` (a missing or
/// non-integer count is 0) and `total_cost_usd` (a finite number >= 0, else `None`).
/// `None` when the object has neither a `usage` object nor a cost.
pub fn usage_of(result: &Value) -> Option<TurnUsage> {
    let usage = result.get("usage").filter(|u| u.is_object());
    let cost_usd = result
        .get("total_cost_usd")
        .and_then(Value::as_f64)
        .filter(|c| c.is_finite() && *c >= 0.0);
    if usage.is_none() && cost_usd.is_none() {
        return None;
    }
    let count = |key: &str| {
        usage
            .and_then(|u| u.get(key))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    Some(TurnUsage {
        input_tokens: count("input_tokens"),
        output_tokens: count("output_tokens"),
        cache_creation_tokens: count("cache_creation_input_tokens"),
        cache_read_tokens: count("cache_read_input_tokens"),
        cost_usd,
    })
}

/// The reading under a `rate_limit_event` line's `rate_limit_info`; `None` when it
/// cannot be read (no such object, or a status that is not one of the three).
///
/// Each value is looked for in both spellings, the camelCase key first; the
/// other is read when the first is missing or cannot be read.
pub fn rate_limit_of(line: &Value) -> Option<RateLimitReading> {
    let info = line.get("rate_limit_info").filter(|i| i.is_object())?;
    let status = match info.get("status").and_then(Value::as_str)? {
        "allowed" => PlanStatus::Allowed,
        "allowed_warning" => PlanStatus::AllowedWarning,
        "rejected" => PlanStatus::Rejected,
        _ => return None,
    };
    Some(RateLimitReading {
        status,
        window: first_read(info, ["rateLimitType", "rate_limit_type"], window_name)
            .unwrap_or_else(|| "unknown".to_owned()),
        resets_at: first_read(info, ["resetsAt", "resets_at"], reset_time),
        utilization: info
            .get("utilization")
            .and_then(Value::as_f64)
            .filter(|u| u.is_finite())
            .map(|u| u.clamp(0.0, 1.0)),
    })
}

/// The value of the first of `keys` in `object` that `read` can read.
fn first_read<T>(object: &Value, keys: [&str; 2], read: impl Fn(&Value) -> Option<T>) -> Option<T> {
    keys.into_iter()
        .find_map(|key| object.get(key).and_then(&read))
}

/// A plan window's name: 1 to 40 of `a-z`, `0-9` and `_`.
fn window_name(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|name| {
            (1..=WINDOW_MAX_CHARS).contains(&name.len())
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
        .map(str::to_owned)
}

/// A reset time: a finite number of at least 0, of seconds since 1970 to the
/// millisecond, or of milliseconds from [`RESET_MILLIS_FROM`] on; `None` for
/// a time past the year 9999 ([`RESET_MILLIS_BEFORE`]).
fn reset_time(v: &Value) -> Option<DateTime<Utc>> {
    let n = v.as_f64().filter(|n| n.is_finite() && *n >= 0.0)?;
    let millis = if n >= RESET_MILLIS_FROM {
        n
    } else {
        n * 1000.0
    };
    // Rounded first, so a fraction below the bound cannot round up past it.
    let millis = millis.round();
    if millis >= RESET_MILLIS_BEFORE {
        return None;
    }
    DateTime::from_timestamp_millis(millis as i64)
}

/// The `type` field of an optional JSON object.
fn type_of(v: Option<&Value>) -> Option<&str> {
    v.and_then(|v| v.get("type")).and_then(Value::as_str)
}

/// Short human-readable description of a tool call's input.
fn summarize_input(input: &Value) -> String {
    const KEYS: [&str; 6] = [
        "command",
        "file_path",
        "path",
        "pattern",
        "url",
        "description",
    ];
    let text = KEYS
        .iter()
        .find_map(|k| input.get(k).and_then(Value::as_str))
        .unwrap_or_default();
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(SUMMARY_MAX_CHARS).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, Utc};
    use smithagents_core::limits::{PlanStatus, RateLimitReading, TurnUsage};

    use super::*;

    const SID: &str = "e878731e-acb9-4f03-83cb-9e255971ab46";
    const RESET: i64 = 1_795_887_600; // 2026-11-28T17:40:00Z

    fn t(s: &str) -> DateTime<Utc> {
        s.parse().unwrap()
    }

    /// A result line of a turn that went well, with `fields` added.
    fn result_with(fields: &str) -> String {
        format!(
            r#"{{"type":"result","is_error":false,"result":"ok","session_id":"{SID}"{fields}}}"#
        )
    }

    fn completed() -> HarnessEvent {
        HarnessEvent::TurnCompleted {
            session_id: SID.into(),
            is_error: false,
            result_text: Some("ok".into()),
        }
    }

    /// What a rate-limit line whose `rate_limit_info` is `info` yields.
    fn reading(info: &str) -> Option<RateLimitReading> {
        let line = format!(r#"{{"type":"rate_limit_event","rate_limit_info":{info}}}"#);
        match parse_events(&line).unwrap().as_slice() {
            [] => None,
            [HarnessEvent::RateLimit(reading)] => Some(reading.clone()),
            other => panic!("{line} yields {other:?}"),
        }
    }

    /// The reading of a `rejected` line with `fields` added.
    fn rejected_with(fields: &str) -> RateLimitReading {
        let info = format!(r#"{{"status":"rejected"{fields}}}"#);
        reading(&info).unwrap_or_else(|| panic!("{info} is not read"))
    }

    #[test]
    fn a_result_line_reports_its_usage_before_completing() {
        let line = format!(
            r#"{{"type":"result","is_error":false,"result":"ok","session_id":"{SID}","total_cost_usd":0.5,"usage":{{"input_tokens":10,"output_tokens":20,"cache_creation_input_tokens":30,"cache_read_input_tokens":40}}}}"#
        );
        assert_eq!(
            parse_events(&line).unwrap(),
            [
                HarnessEvent::Usage(TurnUsage {
                    input_tokens: 10,
                    output_tokens: 20,
                    cache_creation_tokens: 30,
                    cache_read_tokens: 40,
                    cost_usd: Some(0.5),
                }),
                completed(),
            ]
        );
    }

    #[test]
    fn a_missing_count_is_zero_and_a_line_with_neither_reports_no_usage() {
        let events = |fields: &str| parse_events(&result_with(fields)).unwrap();
        assert_eq!(
            events(r#","usage":{"output_tokens":5}"#),
            [
                HarnessEvent::Usage(TurnUsage {
                    output_tokens: 5,
                    ..Default::default()
                }),
                completed(),
            ]
        );
        assert_eq!(
            events(r#","total_cost_usd":0.01"#),
            [
                HarnessEvent::Usage(TurnUsage {
                    cost_usd: Some(0.01),
                    ..Default::default()
                }),
                completed(),
            ]
        );
        assert_eq!(events(""), [completed()]);
        assert_eq!(
            events(
                r#","usage":{"input_tokens":-3,"output_tokens":"x","cache_read_input_tokens":2.5}"#
            ),
            [HarnessEvent::Usage(TurnUsage::default()), completed()]
        );

        // A cost is a finite number of at least 0; a usage is an object.
        assert_eq!(
            usage_of(&serde_json::json!({"usage": {}, "total_cost_usd": -1})),
            Some(TurnUsage::default())
        );
        for neither in [
            serde_json::json!({"total_cost_usd": -0.5}),
            serde_json::json!({"total_cost_usd": "0.5"}),
            serde_json::json!({"usage": null, "total_cost_usd": null}),
            serde_json::json!({"usage": "lots"}),
        ] {
            assert_eq!(usage_of(&neither), None, "{neither}");
        }
    }

    #[test]
    fn an_error_result_reports_its_usage_too() {
        let line = format!(
            r#"{{"type":"result","subtype":"error_during_execution","is_error":true,"session_id":"{SID}","total_cost_usd":0.0012,"usage":{{"input_tokens":3,"cache_read_input_tokens":11800}}}}"#
        );
        let usage = HarnessEvent::Usage(TurnUsage {
            input_tokens: 3,
            cache_read_tokens: 11_800,
            cost_usd: Some(0.0012),
            ..Default::default()
        });
        assert_eq!(
            parse_events(&line).unwrap(),
            [
                usage.clone(),
                HarnessEvent::TurnCompleted {
                    session_id: SID.into(),
                    is_error: true,
                    result_text: None,
                },
            ]
        );

        // Without a session id the turn cannot complete, but its usage is
        // still reported.
        let no_session = line.replace(&format!(r#""session_id":"{SID}","#), "");
        assert_eq!(parse_events(&no_session).unwrap(), [usage]);
    }

    #[test]
    fn a_rate_limit_line_is_read_in_either_spelling() {
        let camel = format!(
            r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"rejected","resetsAt":{RESET},"rateLimitType":"five_hour","utilization":0.97}}}}"#
        );
        let snake = format!(
            r#"{{"type":"rate_limit_event","rate_limit_info":{{"status":"rejected","resets_at":{RESET},"rate_limit_type":"five_hour","utilization":0.97}}}}"#
        );
        let expected = HarnessEvent::RateLimit(RateLimitReading {
            status: PlanStatus::Rejected,
            window: "five_hour".into(),
            resets_at: Some(t("2026-11-28T17:40:00Z")),
            utilization: Some(0.97),
        });
        assert_eq!(
            parse_events(&camel).unwrap(),
            std::slice::from_ref(&expected)
        );
        assert_eq!(parse_events(&snake).unwrap(), [expected]);

        // Every status the CLI names is read.
        for (status, read) in [
            ("allowed", PlanStatus::Allowed),
            ("allowed_warning", PlanStatus::AllowedWarning),
            ("rejected", PlanStatus::Rejected),
        ] {
            let info = format!(r#"{{"status":"{status}"}}"#);
            assert_eq!(reading(&info).map(|r| r.status), Some(read), "{info}");
        }

        // The camelCase key is read first; the other spelling is read when
        // the first cannot be.
        let both = rejected_with(
            r#","rateLimitType":"five_hour","rate_limit_type":"seven_day","resetsAt":1795887600,"resets_at":1"#,
        );
        assert_eq!(both.window, "five_hour");
        assert_eq!(both.resets_at, Some(t("2026-11-28T17:40:00Z")));
        let fallback = rejected_with(
            r#","rateLimitType":"Five Hour","rate_limit_type":"seven_day","resetsAt":"soon","resets_at":1795887600"#,
        );
        assert_eq!(fallback.window, "seven_day");
        assert_eq!(fallback.resets_at, Some(t("2026-11-28T17:40:00Z")));
    }

    #[test]
    fn a_reset_time_in_milliseconds_is_read_as_such() {
        let reset = |value: &str| rejected_with(&format!(r#","resetsAt":{value}"#)).resets_at;
        assert_eq!(reset("1795887600000"), Some(t("2026-11-28T17:40:00Z")));
        assert_eq!(reset("1795887600.5"), Some(t("2026-11-28T17:40:00.500Z")));
        assert_eq!(
            rejected_with(r#","resets_at":1795887600000"#).resets_at,
            Some(t("2026-11-28T17:40:00Z"))
        );
        // 10^11 is where seconds end and milliseconds begin.
        assert_eq!(
            reset("99999999999"),
            DateTime::from_timestamp(99_999_999_999, 0)
        );
        assert_eq!(
            reset("100000000000"),
            DateTime::from_timestamp(100_000_000, 0)
        );
        assert_eq!(reset("0"), DateTime::from_timestamp(0, 0));
    }

    #[test]
    fn what_cannot_be_read_is_left_out() {
        // The line itself.
        assert_eq!(reading(r#"{"status":"blocked"}"#), None);
        assert_eq!(reading(r#"{"status":"REJECTED"}"#), None);
        assert_eq!(reading("{}"), None);
        assert_eq!(reading("null"), None);
        assert_eq!(reading(r#""rejected""#), None);
        assert_eq!(parse_events(r#"{"type":"rate_limit_event"}"#).unwrap(), []);

        // The window.
        let window = |fields: &str| rejected_with(fields).window;
        assert_eq!(window(r#","rateLimitType":"Five Hour""#), "unknown");
        assert_eq!(
            window(&format!(r#","rateLimitType":"{}""#, "a".repeat(41))),
            "unknown"
        );
        assert_eq!(window(r#","rateLimitType":"""#), "unknown");
        assert_eq!(window(r#","rateLimitType":5"#), "unknown");
        assert_eq!(window(""), "unknown");
        assert_eq!(
            window(r#","rateLimitType":"seven_day_opus""#),
            "seven_day_opus"
        );
        let forty = "a".repeat(40);
        assert_eq!(window(&format!(r#","rate_limit_type":"{forty}""#)), forty);

        // The reset time.
        let reset = |fields: &str| rejected_with(fields).resets_at;
        assert_eq!(reset(r#","resetsAt":"soon""#), None);
        assert_eq!(reset(r#","resetsAt":-5"#), None);
        assert_eq!(reset(r#","resetsAt":null"#), None);
        assert_eq!(reset(r#","resetsAt":1e300"#), None);
        assert_eq!(reset(""), None);
        // A time past the year 9999, which the store could not read back:
        // a reset in microseconds is one.
        assert_eq!(reset(r#","resetsAt":1795887600000000"#), None);
        assert_eq!(reset(r#","resetsAt":253402300800000"#), None);
        assert_eq!(reset(r#","resetsAt":253402300799999.6"#), None);
        assert_eq!(
            reset(r#","resetsAt":253402300799999"#),
            Some(t("9999-12-31T23:59:59.999Z"))
        );

        // The share used.
        let used = |fields: &str| rejected_with(fields).utilization;
        assert_eq!(used(r#","utilization":1.7"#), Some(1.0));
        assert_eq!(used(r#","utilization":-0.2"#), Some(0.0));
        assert_eq!(used(r#","utilization":"x""#), None);
        assert_eq!(used(""), None);
    }

    #[test]
    fn parses_system_init_to_session_started() {
        let line =
            format!(r#"{{"type":"system","subtype":"init","session_id":"{SID}","tools":[]}}"#);
        assert_eq!(
            parse_line(&line).unwrap(),
            Some(HarnessEvent::SessionStarted {
                session_id: SID.into()
            })
        );
    }

    #[test]
    fn non_init_system_events_are_ignored() {
        let line = format!(r#"{{"type":"system","subtype":"status","session_id":"{SID}"}}"#);
        assert_eq!(parse_line(&line).unwrap(), None);
    }

    #[test]
    fn parses_text_delta_to_assistant_text() {
        let line = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hi! How"}}}"#;
        assert_eq!(
            parse_line(line).unwrap(),
            Some(HarnessEvent::AssistantText {
                text: "Hi! How".into()
            })
        );
    }

    #[test]
    fn text_block_start_marks_a_block_boundary() {
        let line = r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}},"parent_tool_use_id":null}"#;
        assert_eq!(
            parse_line(line).unwrap(),
            Some(HarnessEvent::TextBlockStarted)
        );
    }

    #[test]
    fn non_text_block_starts_are_ignored() {
        let line = r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t1","name":"Read","input":{}}}}"#;
        assert_eq!(parse_line(line).unwrap(), None);
    }

    #[test]
    fn sub_agent_stream_events_are_ignored() {
        // A sub-agent (Task tool) streams its own messages, marked with the id
        // of the tool call that started it; they are not the agent's reply.
        for event in [
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
            r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"sub"}}"#,
        ] {
            let line = format!(
                r#"{{"type":"stream_event","event":{event},"parent_tool_use_id":"toolu_01","session_id":"{SID}"}}"#
            );
            assert_eq!(parse_line(&line).unwrap(), None, "{line}");
        }
        // The agent's own deltas carry a null parent.
        let own = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"own"}},"parent_tool_use_id":null}"#;
        assert_eq!(
            parse_line(own).unwrap(),
            Some(HarnessEvent::AssistantText { text: "own".into() })
        );
    }

    #[test]
    fn non_text_deltas_are_ignored() {
        let line = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{"}}}"#;
        assert_eq!(parse_line(line).unwrap(), None);
    }

    #[test]
    fn assistant_text_blocks_are_ignored_to_avoid_double_counting() {
        let line = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Hi!"}]}}"#;
        assert_eq!(parse_line(line).unwrap(), None);
    }

    #[test]
    fn parses_tool_use_block_to_tool_use() {
        let line = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"ok"},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls -la","description":"list"}}]}}"#;
        assert_eq!(
            parse_line(line).unwrap(),
            Some(HarnessEvent::ToolUse {
                name: "Bash".into(),
                summary: "ls -la".into()
            })
        );
    }

    #[test]
    fn tool_use_summary_is_truncated() {
        let long = "x".repeat(500);
        let line = format!(
            r#"{{"type":"assistant","message":{{"content":[{{"type":"tool_use","name":"Bash","input":{{"command":"{long}"}}}}]}}}}"#
        );
        match parse_line(&line).unwrap() {
            Some(HarnessEvent::ToolUse { summary, .. }) => {
                assert!(summary.chars().count() <= 81, "{}", summary.len());
                assert!(summary.starts_with("xxx"));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn tool_use_without_input_has_empty_summary() {
        let line =
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Task"}]}}"#;
        assert_eq!(
            parse_line(line).unwrap(),
            Some(HarnessEvent::ToolUse {
                name: "Task".into(),
                summary: String::new()
            })
        );
    }

    #[test]
    fn parses_result_success() {
        let line = format!(
            r#"{{"type":"result","subtype":"success","is_error":false,"result":"Hi!","session_id":"{SID}"}}"#
        );
        assert_eq!(
            parse_line(&line).unwrap(),
            Some(HarnessEvent::TurnCompleted {
                session_id: SID.into(),
                is_error: false,
                result_text: Some("Hi!".into())
            })
        );
    }

    #[test]
    fn parses_result_error() {
        let line = format!(
            r#"{{"type":"result","subtype":"error_during_execution","is_error":true,"session_id":"{SID}"}}"#
        );
        assert_eq!(
            parse_line(&line).unwrap(),
            Some(HarnessEvent::TurnCompleted {
                session_id: SID.into(),
                is_error: true,
                result_text: None
            })
        );
    }

    #[test]
    fn missing_fields_never_panic() {
        for line in [
            r#"{}"#,
            r#"{"type":"system"}"#,
            r#"{"type":"system","subtype":"init"}"#,
            r#"{"type":"stream_event"}"#,
            r#"{"type":"stream_event","event":{"type":"content_block_delta"}}"#,
            r#"{"type":"assistant"}"#,
            r#"{"type":"assistant","message":{"content":"str"}}"#,
            r#"{"type":"result"}"#,
            r#"[1,2]"#,
            r#"null"#,
        ] {
            assert_eq!(parse_line(line).unwrap(), None, "{line}");
        }
    }

    #[test]
    fn unknown_event_type_returns_none() {
        assert_eq!(parse_line(r#"{"type":"brand_new"}"#).unwrap(), None);
    }

    #[test]
    fn invalid_json_returns_err() {
        assert!(matches!(
            parse_line("not json"),
            Err(ParseError::InvalidJson(_))
        ));
    }

    #[test]
    fn parser_handles_megabyte_line() {
        let text = "a".repeat(1024 * 1024);
        let line = format!(
            r#"{{"type":"stream_event","event":{{"type":"content_block_delta","index":0,"delta":{{"type":"text_delta","text":"{text}"}}}}}}"#
        );
        assert!(line.len() >= 1024 * 1024);
        assert_eq!(
            parse_line(&line).unwrap(),
            Some(HarnessEvent::AssistantText { text })
        );
    }

    #[test]
    fn tool_use_fixture_keeps_text_blocks_and_tool_call_in_order() {
        let raw = include_str!("../../tests/fixtures/claude_stream_tool_use.jsonl");
        let events: Vec<HarnessEvent> = raw
            .lines()
            .flat_map(|l| parse_events(l).expect("fixture line parses"))
            .collect();
        let text = |t: &str| HarnessEvent::AssistantText { text: t.into() };
        assert_eq!(
            events,
            [
                HarnessEvent::SessionStarted {
                    session_id: "5d1c1e5a-0f3b-4c7e-9a52-7b0f3e9d2c41".into()
                },
                // The init line's `apiKeySource` of `none`.
                HarnessEvent::SignIn(SignInReading::KeySource(KeySource::None)),
                HarnessEvent::TextBlockStarted,
                text("I'll check "),
                text("the file."),
                HarnessEvent::ToolUse {
                    name: "Read".into(),
                    summary: "README.md".into()
                },
                HarnessEvent::TextBlockStarted,
                text("The file is "),
                text("a short README."),
                HarnessEvent::TextBlockStarted,
                text("It has one heading."),
                // That result line has `"total_cost_usd":0` and no `usage`.
                HarnessEvent::Usage(TurnUsage {
                    cost_usd: Some(0.0),
                    ..Default::default()
                }),
                HarnessEvent::TurnCompleted {
                    session_id: "5d1c1e5a-0f3b-4c7e-9a52-7b0f3e9d2c41".into(),
                    is_error: false,
                    result_text: Some("The file is a short README.\n\nIt has one heading.".into())
                },
            ]
        );
    }

    #[test]
    fn fixture_parses_to_started_then_text_then_completed() {
        let raw = include_str!("../../tests/fixtures/claude_stream_hello.jsonl");
        let events: Vec<HarnessEvent> = raw
            .lines()
            .filter(|l| !l.trim().is_empty())
            .flat_map(|l| parse_events(l).expect("fixture line parses"))
            .collect();
        assert!(matches!(
            events.first(),
            Some(HarnessEvent::SessionStarted { .. })
        ));
        assert!(matches!(
            events.last(),
            Some(HarnessEvent::TurnCompleted {
                is_error: false,
                ..
            })
        ));
        // The usage, then the result's `api_error_status` (null), then the
        // completion.
        assert_eq!(
            events[events.len() - 3],
            HarnessEvent::Usage(TurnUsage {
                input_tokens: 2,
                output_tokens: 13,
                cache_creation_tokens: 22_678,
                cache_read_tokens: 12_067,
                cost_usd: Some(0.0920527),
            })
        );
        assert_eq!(
            events[events.len() - 2],
            HarnessEvent::SignIn(SignInReading::ResultCarriesStatus)
        );
        assert_eq!(
            events[1],
            HarnessEvent::SignIn(SignInReading::KeySource(KeySource::None))
        );
        // The captured rate-limit line has had its content removed.
        assert!(!events
            .iter()
            .any(|e| matches!(e, HarnessEvent::RateLimit(_))));
        let text: String = events
            .iter()
            .filter_map(|e| match e {
                HarnessEvent::AssistantText { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(!text.is_empty());
        // No double counting: concatenated deltas equal the final result text.
        match events.last() {
            Some(HarnessEvent::TurnCompleted { result_text, .. }) => {
                assert_eq!(result_text.as_deref(), Some(text.as_str()));
            }
            _ => unreachable!(),
        }
    }

    /// The events of every line of a recorded stream.
    fn events_of(raw: &str) -> Vec<HarnessEvent> {
        raw.lines()
            .filter(|l| !l.trim().is_empty())
            .flat_map(|l| parse_events(l).unwrap_or_else(|e| panic!("{l} does not parse: {e}")))
            .collect()
    }

    /// An `assistant` line with `fields` added.
    fn assistant_with(fields: &str) -> String {
        format!(
            r#"{{"type":"assistant","message":{{"content":[{{"type":"text","text":"made-up"}}]}},"session_id":"{SID}"{fields}}}"#
        )
    }

    #[test]
    fn an_assistant_error_of_a_sign_in_category_is_a_refusal() {
        for (word, category) in [
            ("authentication_failed", Refusal::AuthenticationFailed),
            ("account_on_hold", Refusal::AccountOnHold),
            ("oauth_org_not_allowed", Refusal::OrganizationNotAllowed),
        ] {
            let line = assistant_with(&format!(r#","error":"{word}""#));
            assert_eq!(
                parse_events(&line).unwrap(),
                [HarnessEvent::Refusal(category)],
                "{word}"
            );
        }
    }

    #[test]
    fn billing_error_and_rate_limit_are_not_refusals() {
        for fields in [
            r#","error":"billing_error""#,
            r#","error":"rate_limit""#,
            r#","error":"some_other_word""#,
            r#","error":401"#,
            r#","error":{"authentication_failed":true}"#,
            r#","error":null"#,
            r#","api_error_status":401"#,
        ] {
            assert_eq!(
                parse_events(&assistant_with(fields)).unwrap(),
                [],
                "{fields}"
            );
        }
    }

    #[test]
    fn an_assistant_line_without_error_is_as_before() {
        let line = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"a.md"}}]}}"#;
        assert_eq!(
            parse_events(line).unwrap(),
            [HarnessEvent::ToolUse {
                name: "Read".into(),
                summary: "a.md".into()
            }]
        );
    }

    #[test]
    fn a_result_with_api_error_status_401_is_a_refusal_before_its_completion() {
        let line = format!(
            r#"{{"type":"result","is_error":true,"api_error_status":401,"result":"made-up","session_id":"{SID}"}}"#
        );
        assert_eq!(
            parse_events(&line).unwrap(),
            [
                HarnessEvent::Refusal(Refusal::Unauthorized),
                HarnessEvent::SignIn(SignInReading::ResultCarriesStatus),
                HarnessEvent::TurnCompleted {
                    session_id: SID.into(),
                    is_error: true,
                    result_text: Some("made-up".into()),
                },
            ]
        );
        let with_usage = format!(
            r#"{{"type":"result","is_error":true,"api_error_status":401,"result":"made-up","session_id":"{SID}","total_cost_usd":0}}"#
        );
        let events = parse_events(&with_usage).unwrap();
        assert!(
            matches!(
                events.as_slice(),
                [
                    HarnessEvent::Usage(_),
                    HarnessEvent::Refusal(Refusal::Unauthorized),
                    HarnessEvent::SignIn(SignInReading::ResultCarriesStatus),
                    HarnessEvent::TurnCompleted { is_error: true, .. },
                ]
            ),
            "{events:?}"
        );
    }

    #[test]
    fn a_401_on_a_result_that_is_not_an_error_is_no_refusal() {
        let line = result_with(r#","api_error_status":401"#);
        assert_eq!(
            parse_events(&line).unwrap(),
            [
                HarnessEvent::SignIn(SignInReading::ResultCarriesStatus),
                completed()
            ]
        );
        let no_flag = format!(
            r#"{{"type":"result","api_error_status":401,"result":"ok","session_id":"{SID}"}}"#
        );
        let events = parse_events(&no_flag).unwrap();
        assert!(
            !events.iter().any(|e| matches!(e, HarnessEvent::Refusal(_))),
            "{events:?}"
        );
    }

    #[test]
    fn an_api_error_status_that_is_not_401_is_no_refusal() {
        for status in ["429", "500", "null", r#""401""#, "401.5", "-401"] {
            let line = result_with(&format!(r#","api_error_status":{status}"#));
            assert_eq!(
                parse_events(&line).unwrap(),
                [
                    HarnessEvent::SignIn(SignInReading::ResultCarriesStatus),
                    completed()
                ],
                "{status}"
            );
        }
    }

    #[test]
    fn a_turn_with_no_sign_in_is_a_refusal() {
        let events = events_of(include_str!(
            "../../tests/fixtures/claude_stream_not_signed_in.jsonl"
        ));
        assert!(
            matches!(
                events.as_slice(),
                [
                    HarnessEvent::SessionStarted { .. },
                    HarnessEvent::Refusal(Refusal::NotSignedIn),
                    HarnessEvent::Usage(_),
                    HarnessEvent::Refusal(Refusal::NotSignedIn),
                    HarnessEvent::SignIn(SignInReading::ResultCarriesStatus),
                    HarnessEvent::TurnCompleted { is_error: true, .. },
                ]
            ),
            "{events:?}"
        );
        assert!(!events
            .iter()
            .any(|e| matches!(e, HarnessEvent::Refusal(Refusal::AuthenticationFailed))));
    }

    #[test]
    fn no_credential_wins_over_the_error_word() {
        let line =
            assistant_with(r#","error":"authentication_failed","api_error":"no_credential""#);
        assert_eq!(
            parse_events(&line).unwrap(),
            [HarnessEvent::Refusal(Refusal::NotSignedIn)]
        );
    }

    #[test]
    fn a_result_with_api_error_of_another_word_is_not_a_refusal() {
        let line = result_with(r#","api_error":"rate_limit","api_error_status":null"#);
        assert_eq!(
            parse_events(&line).unwrap(),
            [
                HarnessEvent::SignIn(SignInReading::ResultCarriesStatus),
                completed()
            ]
        );
    }

    #[test]
    fn the_auth_failed_fixture_parses_to_a_refusal_and_a_failed_completion() {
        let events = events_of(include_str!(
            "../../tests/fixtures/claude_stream_auth_failed.jsonl"
        ));
        assert!(
            matches!(
                events.as_slice(),
                [
                    HarnessEvent::SessionStarted { .. },
                    HarnessEvent::Refusal(Refusal::AuthenticationFailed),
                    HarnessEvent::Usage(_),
                    HarnessEvent::Refusal(Refusal::Unauthorized),
                    HarnessEvent::SignIn(SignInReading::ResultCarriesStatus),
                    HarnessEvent::TurnCompleted { is_error: true, .. },
                ]
            ),
            "{events:?}"
        );
    }

    #[test]
    fn the_init_lines_api_key_source_is_read_and_another_spelling_is_ignored() {
        for (spelling, want) in [
            ("ANTHROPIC_API_KEY", KeySource::AnthropicApiKey),
            ("apiKeyHelper", KeySource::ApiKeyHelper),
            ("/login managed key", KeySource::LoginManagedKey),
            ("none", KeySource::None),
        ] {
            let line = format!(
                r#"{{"type":"system","subtype":"init","session_id":"s1","apiKeySource":"{spelling}"}}"#
            );
            assert!(
                parse_events(&line)
                    .unwrap()
                    .contains(&HarnessEvent::SignIn(SignInReading::KeySource(want))),
                "{spelling}"
            );
        }
        let other =
            r#"{"type":"system","subtype":"init","session_id":"s1","apiKeySource":"vault"}"#;
        assert!(!parse_events(other)
            .unwrap()
            .iter()
            .any(|e| matches!(e, HarnessEvent::SignIn(_))));
        // The line without the member, and the member that is no word.
        for line in [
            r#"{"type":"system","subtype":"init","session_id":"s1"}"#,
            r#"{"type":"system","subtype":"init","session_id":"s1","apiKeySource":5}"#,
        ] {
            assert!(!parse_events(line)
                .unwrap()
                .iter()
                .any(|e| matches!(e, HarnessEvent::SignIn(_))));
        }
    }

    #[test]
    fn a_result_carrying_api_error_status_is_a_reading_even_when_it_is_null() {
        let null = r#"{"type":"result","is_error":true,"session_id":"s1","api_error_status":null,"result":"boom"}"#;
        assert!(parse_events(null)
            .unwrap()
            .contains(&HarnessEvent::SignIn(SignInReading::ResultCarriesStatus)));
        let absent = r#"{"type":"result","is_error":true,"session_id":"s1","result":"boom"}"#;
        assert!(!parse_events(absent)
            .unwrap()
            .iter()
            .any(|e| matches!(e, HarnessEvent::SignIn(SignInReading::ResultCarriesStatus))));
        let ends = r#"{"type":"result","is_error":false,"session_id":"s1","credential_expires_at":"2026-12-20T17:04:11Z"}"#;
        assert!(parse_events(ends).unwrap().contains(&HarnessEvent::SignIn(
            SignInReading::CredentialExpiresAt(t("2026-12-20T17:04:11Z"))
        )));
        // A time that cannot be read is no reading.
        for bad in [r#""soon""#, "1795887600", "null"] {
            let line = format!(
                r#"{{"type":"result","is_error":false,"session_id":"s1","credential_expires_at":{bad}}}"#
            );
            assert!(
                !parse_events(&line).unwrap().iter().any(|e| matches!(
                    e,
                    HarnessEvent::SignIn(SignInReading::CredentialExpiresAt(_))
                )),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_sign_in_reading_has_no_text_to_log() {
        assert_eq!(
            format!(
                "{:?}",
                HarnessEvent::SignIn(SignInReading::KeySource(KeySource::ApiKeyHelper))
            ),
            "SignIn(KeySource(ApiKeyHelper))"
        );
    }

    #[test]
    fn a_refusal_event_has_no_text_to_log() {
        for (category, shown) in [
            (Refusal::Unauthorized, "Refusal(Unauthorized)"),
            (Refusal::NotSignedIn, "Refusal(NotSignedIn)"),
        ] {
            assert_eq!(format!("{:?}", HarnessEvent::Refusal(category)), shown);
        }
    }
}
