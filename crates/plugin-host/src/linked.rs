//! Runs a plugin linked into the daemon's own process.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use smithagents_plugin_protocol::{
    ActionOutcome, ActionPlan, ActionRequest, HostApi, HostMode, HttpError, HttpRequest,
    HttpResponse, LogLevel, Plugin, PluginError, SyncPage, SyncRequest,
};

use crate::runtime::{no_actions, CallError, PluginRuntime};
use crate::services::{CallCancel, CallHandle};

/// Default cap on abandoned blocking threads (stuck past timeout and ignoring
/// cancellation) before further calls are refused until stuck threads exit.
pub const MAX_ABANDONED: usize = 2;

const STATE_RUNNING: u8 = 0;
const STATE_FINISHED: u8 = 1;
const STATE_ABANDONED: u8 = 2;

pub struct LinkedRuntime {
    plugin: Arc<dyn Plugin>,
    call_timeout: Duration,
    max_abandoned: usize,
    abandoned: Arc<AtomicUsize>,
}

impl LinkedRuntime {
    pub fn new(plugin: Arc<dyn Plugin>, call_timeout: Duration) -> LinkedRuntime {
        LinkedRuntime {
            plugin,
            call_timeout,
            max_abandoned: MAX_ABANDONED,
            abandoned: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Number of currently abandoned blocking calls still unwinding.
    pub fn abandoned_count(&self) -> usize {
        self.abandoned.load(Ordering::Acquire)
    }

    /// Runs `f` on a blocking thread within the call timeout, a panic
    /// caught: the one way every call into the plugin runs.
    async fn run<T, F>(&self, call: CallHandle, f: F) -> Result<T, CallError>
    where
        T: Send + 'static,
        F: FnOnce(&dyn Plugin, &dyn HostApi) -> Result<T, PluginError> + Send + 'static,
    {
        if self.abandoned.load(Ordering::Acquire) >= self.max_abandoned {
            return Err(CallError::Limit {
                what: "too many stuck in-process calls".into(),
            });
        }
        let cancel = call.cancel_handle();
        let exit = Arc::new(CallExit {
            state: AtomicU8::new(STATE_RUNNING),
            abandoned: Arc::clone(&self.abandoned),
        });
        let mut caller_guard = CallerWaitGuard {
            cancel,
            exit: Arc::clone(&exit),
            active: true,
        };
        let plugin = Arc::clone(&self.plugin);
        let host = LinkedHost {
            call,
            handle: tokio::runtime::Handle::current(),
        };
        let task = tokio::task::spawn_blocking(move || {
            let _closure_guard = ClosureExitGuard { exit };
            catch_unwind(AssertUnwindSafe(|| f(plugin.as_ref(), &host)))
        });
        let outcome = match tokio::time::timeout(self.call_timeout, task).await {
            Ok(outcome) => {
                caller_guard.disarm();
                outcome
            }
            Err(_) => {
                caller_guard.abandon();
                return Err(CallError::Timeout);
            }
        };
        match outcome {
            Ok(Ok(result)) => result.map_err(CallError::Plugin),
            Ok(Err(payload)) => Err(CallError::Crashed {
                message: panic_message(payload.as_ref()),
            }),
            Err(join) => Err(CallError::Crashed {
                message: join.to_string(),
            }),
        }
    }
}

struct CallExit {
    state: AtomicU8,
    abandoned: Arc<AtomicUsize>,
}

struct CallerWaitGuard {
    cancel: CallCancel,
    exit: Arc<CallExit>,
    active: bool,
}

impl CallerWaitGuard {
    fn disarm(&mut self) {
        self.active = false;
    }

    fn abandon(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        self.cancel.cancel();
        if self
            .exit
            .state
            .compare_exchange(
                STATE_RUNNING,
                STATE_ABANDONED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            self.exit.abandoned.fetch_add(1, Ordering::AcqRel);
        }
    }
}

impl Drop for CallerWaitGuard {
    fn drop(&mut self) {
        if self.active {
            self.abandon();
        }
    }
}

struct ClosureExitGuard {
    exit: Arc<CallExit>,
}

impl Drop for ClosureExitGuard {
    fn drop(&mut self) {
        let prev = self.exit.state.swap(STATE_FINISHED, Ordering::AcqRel);
        if prev == STATE_ABANDONED {
            self.exit.abandoned.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

/// The plugin's view of the host: blocking calls into the async services,
/// on the runtime that called `sync` (its connection pool lives there).
struct LinkedHost {
    call: CallHandle,
    handle: tokio::runtime::Handle,
}

impl HostApi for LinkedHost {
    fn http(&self, req: HttpRequest) -> Result<HttpResponse, HttpError> {
        self.handle.block_on(self.call.http(req))
    }

    fn http_batch(&self, reqs: Vec<HttpRequest>) -> Vec<Result<HttpResponse, HttpError>> {
        self.handle.block_on(self.call.http_batch(reqs))
    }

    fn log(&self, level: LogLevel, message: &str) {
        self.call.log(level, message);
    }
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "the plugin panicked".to_string())
}

#[async_trait]
impl PluginRuntime for LinkedRuntime {
    fn mode(&self) -> HostMode {
        HostMode::InProcess
    }

    async fn sync(&self, call: CallHandle, req: SyncRequest) -> Result<SyncPage, CallError> {
        let page = self
            .run(call, move |plugin, host| plugin.sync(host, req))
            .await?;
        page.validate()?;
        Ok(page)
    }

    async fn plan_action(
        &self,
        call: CallHandle,
        req: ActionRequest,
    ) -> Result<ActionPlan, CallError> {
        if !self.plugin.supports_actions() {
            return Err(no_actions());
        }
        let plan = self
            .run(call, move |plugin, host| plugin.plan_action(host, req))
            .await?;
        plan.validate()?;
        Ok(plan)
    }

    async fn complete_action(
        &self,
        call: CallHandle,
        req: ActionRequest,
        plan: ActionPlan,
        responses: Vec<HttpResponse>,
    ) -> Result<ActionOutcome, CallError> {
        if !self.plugin.supports_actions() {
            return Err(no_actions());
        }
        self.run(call, move |plugin, host| {
            plugin.complete_action(host, req, plan, responses)
        })
        .await
    }
}
