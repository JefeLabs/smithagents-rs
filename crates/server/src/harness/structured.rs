//! Parsing of the Claude CLI's `--output-format json` result object.

use serde_json::Value;

use super::claude_parser::usage_of;
use super::{HarnessError, StructuredResult};

/// Parse the CLI's stdout: the last JSON object wins, noise lines before it
/// are ignored. `is_error: true` is `Failed`, or `Refused` when the result
/// shows a sign-in refusal (`api_error_status` 401, or `api_error` of
/// `no_credential`: a pass prints no assistant line to show it); success needs
/// `structured_output`.
pub fn parse_cli_result(stdout: &str) -> Result<StructuredResult, HarnessError> {
    let obj = last_json_object(stdout)
        .ok_or_else(|| HarnessError::InvalidOutput("no JSON object in claude output".into()))?;
    if obj.get("is_error").and_then(Value::as_bool) == Some(true) {
        let msg = obj
            .get("result")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("claude reported an error");
        let refused = obj.get("api_error_status").and_then(Value::as_u64) == Some(401)
            || obj.get("api_error").and_then(Value::as_str) == Some("no_credential");
        return Err(if refused {
            HarnessError::Refused(msg.to_owned())
        } else {
            HarnessError::Failed(msg.to_owned())
        });
    }
    match obj.get("structured_output") {
        Some(v) if !v.is_null() => Ok(StructuredResult {
            value: v.clone(),
            usage: usage_of(&obj),
        }),
        _ => Err(HarnessError::InvalidOutput(
            "claude result has no structured_output".into(),
        )),
    }
}

fn last_json_object(stdout: &str) -> Option<Value> {
    let is_obj = |v: &Value| v.is_object();
    if let Ok(v) = serde_json::from_str::<Value>(stdout.trim()) {
        if is_obj(&v) {
            return Some(v);
        }
    }
    stdout
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok())
        .find(is_obj)
}

#[cfg(test)]
mod tests {
    use smithagents_core::limits::TurnUsage;

    use super::*;

    #[test]
    fn parses_the_verified_shape() {
        let out = r#"{"type":"result","subtype":"success","is_error":false,"result":"{\"title\":\"probe\"}","structured_output":{"title":"probe","count":2},"total_cost_usd":0.007,"session_id":"s"}"#;
        let r = parse_cli_result(out).unwrap();
        assert_eq!(r.value, serde_json::json!({"title":"probe","count":2}));
        assert_eq!(
            r.usage,
            Some(TurnUsage {
                cost_usd: Some(0.007),
                ..Default::default()
            })
        );
    }

    #[test]
    fn reads_the_runs_token_counts() {
        let out = r#"{"is_error":false,"structured_output":{"a":1},"total_cost_usd":0.02,"usage":{"input_tokens":4,"output_tokens":90,"cache_creation_input_tokens":1500,"cache_read_input_tokens":12000}}"#;
        assert_eq!(
            parse_cli_result(out).unwrap().usage,
            Some(TurnUsage {
                input_tokens: 4,
                output_tokens: 90,
                cache_creation_tokens: 1_500,
                cache_read_tokens: 12_000,
                cost_usd: Some(0.02),
            })
        );
    }

    #[test]
    fn is_error_is_failed_with_result_text() {
        let out = r#"{"is_error":true,"result":"boom","structured_output":{"a":1}}"#;
        assert!(matches!(parse_cli_result(out), Err(HarnessError::Failed(m)) if m == "boom"));
    }

    #[test]
    fn an_error_result_with_401_is_refused() {
        let out = r#"{"is_error":true,"api_error_status":401,"result":"made-up text"}"#;
        assert!(
            matches!(parse_cli_result(out), Err(HarnessError::Refused(m)) if m == "made-up text")
        );
    }

    #[test]
    fn an_error_result_with_no_credential_is_refused() {
        let out = r#"{"is_error":true,"api_error_status":null,"api_error":"no_credential","result":"made-up text"}"#;
        assert!(
            matches!(parse_cli_result(out), Err(HarnessError::Refused(m)) if m == "made-up text")
        );
    }

    #[test]
    fn an_error_result_with_another_status_is_failed() {
        for fields in [
            r#""api_error_status":429"#,
            r#""api_error_status":null"#,
            r#""api_error_status":"401""#,
            r#""api_error":"rate_limit","api_error_status":null"#,
        ] {
            let out = format!(r#"{{"is_error":true,{fields},"result":"boom"}}"#);
            assert!(
                matches!(parse_cli_result(&out), Err(HarnessError::Failed(m)) if m == "boom"),
                "{fields}"
            );
        }
    }

    #[test]
    fn a_401_on_a_result_that_is_not_an_error_is_not_a_refusal() {
        let out = r#"{"is_error":false,"api_error_status":401,"structured_output":{"a":1}}"#;
        assert!(parse_cli_result(out).is_ok());
    }

    #[test]
    fn missing_structured_output_is_invalid() {
        let out = r#"{"is_error":false,"result":"{\"a\":1}"}"#;
        assert!(matches!(
            parse_cli_result(out),
            Err(HarnessError::InvalidOutput(_))
        ));
    }

    #[test]
    fn noise_before_the_object_is_ignored() {
        let out = "warming up\nnot json {\n{\"is_error\":false,\"structured_output\":{\"a\":1}}\n";
        let r = parse_cli_result(out).unwrap();
        assert_eq!(r.value, serde_json::json!({"a":1}));
        assert_eq!(r.usage, None);
    }

    #[test]
    fn empty_stdout_is_invalid() {
        assert!(matches!(
            parse_cli_result(""),
            Err(HarnessError::InvalidOutput(_))
        ));
        assert!(matches!(
            parse_cli_result("  \n"),
            Err(HarnessError::InvalidOutput(_))
        ));
    }
}
