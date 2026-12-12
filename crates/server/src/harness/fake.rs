//! Scripted in-memory harness for tests.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use futures::stream::{self, BoxStream, StreamExt};
use smithagents_core::limits::TurnUsage;

use super::{
    Harness, HarnessError, HarnessEvent, StructuredRequest, StructuredResult, TurnRequest,
};

/// Replays pre-scripted turns and records every request it receives.
#[derive(Debug, Clone)]
pub struct FakeHarness {
    scripts: Arc<Mutex<VecDeque<Vec<HarnessEvent>>>>,
    requests: Arc<Mutex<Vec<TurnRequest>>>,
    delay: Duration,
    structured: Arc<Mutex<VecDeque<Result<serde_json::Value, HarnessError>>>>,
    structured_requests: Arc<Mutex<Vec<StructuredRequest>>>,
    structured_usage: Arc<Mutex<Option<TurnUsage>>>,
}

impl FakeHarness {
    /// Each `run_turn` call consumes the next script, in order.
    pub fn scripted(turns: Vec<Vec<HarnessEvent>>) -> Self {
        Self {
            scripts: Arc::new(Mutex::new(turns.into())),
            requests: Arc::new(Mutex::new(Vec::new())),
            delay: Duration::ZERO,
            structured: Arc::default(),
            structured_requests: Arc::default(),
            structured_usage: Arc::default(),
        }
    }

    /// Sleep this long before yielding each event.
    pub fn with_delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    /// Each `run_structured` call consumes the next entry, in order.
    pub fn script_structured(&self, results: Vec<Result<serde_json::Value, HarnessError>>) {
        self.structured.lock().unwrap().extend(results);
    }

    /// Every structured result from now on carries `usage`.
    pub fn set_structured_usage(&self, usage: Option<TurnUsage>) {
        *self.structured_usage.lock().unwrap() = usage;
    }

    pub fn structured_calls(&self) -> Vec<StructuredRequest> {
        self.structured_requests.lock().unwrap().clone()
    }

    pub fn requests(&self) -> Vec<TurnRequest> {
        self.requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl Harness for FakeHarness {
    async fn run_turn(
        &self,
        req: TurnRequest,
    ) -> Result<BoxStream<'static, HarnessEvent>, HarnessError> {
        self.requests.lock().unwrap().push(req);
        let events = self.scripts.lock().unwrap().pop_front().unwrap_or_else(|| {
            vec![HarnessEvent::Failed {
                message: "FakeHarness: no scripted turn left".into(),
            }]
        });
        let delay = self.delay;
        Ok(stream::iter(events)
            .then(move |event| async move {
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
                event
            })
            .boxed())
    }

    async fn run_structured(
        &self,
        req: StructuredRequest,
    ) -> Result<StructuredResult, HarnessError> {
        self.structured_requests.lock().unwrap().push(req);
        let next = self.structured.lock().unwrap().pop_front();
        match next {
            Some(Ok(value)) => Ok(StructuredResult {
                value,
                usage: *self.structured_usage.lock().unwrap(),
            }),
            Some(Err(e)) => Err(e),
            None => Err(HarnessError::InvalidOutput(
                "no scripted structured result".into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use smithagents_core::agent::AgentProgram;

    use super::*;
    use crate::secrets::AgentEnv;

    fn req(prompt: &str) -> TurnRequest {
        TurnRequest {
            program: AgentProgram::ClaudeCode,
            prompt: prompt.into(),
            cwd: PathBuf::from("/tmp/x"),
            resume_session_id: None,
            model: None,
            effort: None,
            system_prompt_append: None,
            env: AgentEnv::default(),
            place: crate::harness::TurnPlace::Host,
            mode: smithagents_core::agent::TurnMode::Agent,
        }
    }

    fn text(t: &str) -> HarnessEvent {
        HarnessEvent::AssistantText { text: t.into() }
    }

    #[tokio::test]
    async fn replays_scripts_in_order_and_records_requests() {
        let h = FakeHarness::scripted(vec![vec![text("a"), text("b")], vec![text("c")]]);
        let first: Vec<_> = h.run_turn(req("one")).await.unwrap().collect().await;
        let second: Vec<_> = h.run_turn(req("two")).await.unwrap().collect().await;
        assert_eq!(first, vec![text("a"), text("b")]);
        assert_eq!(second, vec![text("c")]);
        let prompts: Vec<_> = h.requests().into_iter().map(|r| r.prompt).collect();
        assert_eq!(prompts, ["one", "two"]);
    }

    #[tokio::test]
    async fn structured_queue_in_order_then_invalid() {
        let h = FakeHarness::scripted(vec![]);
        h.script_structured(vec![
            Ok(serde_json::json!({"a":1})),
            Err(HarnessError::Timeout),
        ]);
        let sreq = || StructuredRequest {
            program: AgentProgram::ClaudeCode,
            prompt: "p".into(),
            cwd: PathBuf::from("/tmp/x"),
            schema: serde_json::json!({}),
            model: None,
            effort: None,
            system_prompt_append: None,
            timeout: Duration::from_secs(1),
            env: AgentEnv::default(),
        };
        assert_eq!(
            h.run_structured(sreq()).await.unwrap().value,
            serde_json::json!({"a":1})
        );
        assert!(matches!(
            h.run_structured(sreq()).await,
            Err(HarnessError::Timeout)
        ));
        assert!(matches!(
            h.run_structured(sreq()).await,
            Err(HarnessError::InvalidOutput(_))
        ));
        assert_eq!(h.structured_calls().len(), 3);
    }

    #[tokio::test]
    async fn structured_results_carry_the_usage_set() {
        let h = FakeHarness::scripted(vec![]);
        let sreq = || StructuredRequest {
            program: AgentProgram::ClaudeCode,
            prompt: "p".into(),
            cwd: PathBuf::from("/tmp/x"),
            schema: serde_json::json!({}),
            model: None,
            effort: None,
            system_prompt_append: None,
            timeout: Duration::from_secs(1),
            env: AgentEnv::default(),
        };
        let usage = TurnUsage {
            output_tokens: 7,
            cost_usd: Some(0.01),
            ..Default::default()
        };
        h.script_structured(vec![
            Ok(serde_json::json!({"a":1})),
            Ok(serde_json::json!({"a":2})),
            Ok(serde_json::json!({"a":3})),
        ]);
        assert_eq!(h.run_structured(sreq()).await.unwrap().usage, None);
        // Set on a clone: the usage is shared like the scripts.
        h.clone().set_structured_usage(Some(usage));
        assert_eq!(h.run_structured(sreq()).await.unwrap().usage, Some(usage));
        h.set_structured_usage(None);
        assert_eq!(h.run_structured(sreq()).await.unwrap().usage, None);
    }

    #[tokio::test]
    async fn exhausted_script_yields_failed_event() {
        let h = FakeHarness::scripted(vec![]);
        let events: Vec<_> = h.run_turn(req("x")).await.unwrap().collect().await;
        assert!(matches!(events.as_slice(), [HarnessEvent::Failed { .. }]));
    }

    #[tokio::test]
    async fn delay_is_applied_per_event() {
        let h = FakeHarness::scripted(vec![vec![text("a"), text("b")]])
            .with_delay(Duration::from_millis(30));
        let start = Instant::now();
        let events: Vec<_> = h.run_turn(req("x")).await.unwrap().collect().await;
        assert_eq!(events.len(), 2);
        assert!(start.elapsed() >= Duration::from_millis(60));
    }
}
