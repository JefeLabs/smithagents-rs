//! The native side of the contract: what crosses the boundary between the
//! daemon and a built-in plugin loaded as a dynamic library.
//!
//! Both sides build against the two stabby interfaces below, and the loader
//! checks stabby's type report for the entry symbol, so a library built
//! against another interface is refused at load. Calls are JSON bytes: the
//! host sends a [`PluginCall`] and the plugin answers a [`PluginReply`];
//! while a call runs, the plugin sends [`HostCall`]s and the host answers
//! [`HostReply`]s. A panic must never unwind across the boundary (that aborts
//! the daemon), so each side catches its own panics and answers with an
//! error instead.

// Catching a panic needs it to unwind; under `panic = "abort"` a plugin's
// panic would take the daemon down.
#[cfg(panic = "abort")]
compile_error!("smithagents plugins rely on unwinding to contain panics");

use std::any::Any;
use std::cell::Cell;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Mutex, MutexGuard, Once, PoisonError};

use stabby::vec::Vec as StableVec;

use crate::envelope::{HostCall, HostReply, PluginCall, PluginReply};
use crate::types::{HostApi, HttpError, HttpRequest, HttpResponse, LogLevel, Plugin};

/// The host as a plugin sees it: [`HostCall`] in, [`HostReply`] out, as JSON.
#[stabby::stabby]
pub trait DylibHost {
    extern "C" fn call(&self, input: StableVec<u8>) -> StableVec<u8>;
}

/// A plugin as the host sees it: [`PluginCall`] in, [`PluginReply`] out, as JSON.
#[stabby::stabby]
pub trait DylibPlugin {
    extern "C" fn call(&self, input: StableVec<u8>) -> StableVec<u8>;
}

pub type BoxedDylibHost = stabby::dynptr!(stabby::boxed::Box<dyn DylibHost + Send + Sync>);
pub type BoxedDylibPlugin = stabby::dynptr!(stabby::boxed::Box<dyn DylibPlugin + Send + Sync>);

/// The library's entry: it receives the host and returns the plugin.
pub type DylibEntry = extern "C" fn(BoxedDylibHost) -> BoxedDylibPlugin;

/// `host` as the [`BoxedDylibHost`] a library's entry takes. Make every one
/// this way: like the entry [`export_dylib_plugin!`](crate::export_dylib_plugin)
/// defines, it holds this module's lock on stabby's vtable registry while it
/// converts.
pub fn boxed_host<H: DylibHost + Send + Sync + 'static>(host: H) -> BoxedDylibHost {
    into_dynptr(host)
}

/// `value` in a stabby `Box`, turned into the `dynptr!` `D` while holding
/// [`one_conversion_at_a_time`]. The one place in the Cargo workspace that
/// makes a stabby `Box`: `clippy.toml` refuses its constructors everywhere
/// else, so no conversion can skip the lock.
#[expect(
    clippy::disallowed_methods,
    reason = "the conversion holds one_conversion_at_a_time"
)]
fn into_dynptr<T, D>(value: T) -> D
where
    stabby::boxed::Box<T>: Into<D>,
{
    let _registry = one_conversion_at_a_time();
    stabby::boxed::Box::new(value).into()
}

/// Held while a value is turned into a stabby `dynptr!`, such as
/// [`BoxedDylibHost`] or [`BoxedDylibPlugin`]; [`into_dynptr`] is the only
/// conversion in the Cargo workspace.
///
/// stabby (72.1.16) keeps the vtable of each type turned into a `dynptr!` in
/// a registry of its own: a lock-free tree (`AtomicArcBTreeSet` in
/// `stabby-abi/src/alloc/collections/arc_btree.rs`, the `VTABLES` static in
/// `stabby-abi/src/vtable/mod.rs`) that every conversion reads, and the first
/// conversion of a type replaces with a tree that holds its vtable. A reader
/// loads the tree's root and only then counts its reference to it; a thread
/// that replaces the root in between frees the old one, and the reader goes
/// on with freed memory: a crash, or a wrong vtable. With two types converted
/// on two threads at once this happens now and then. Conversions that hold
/// this lock never meet in the registry.
///
/// Conversions are not the only way in. Each of these looks up, and if need
/// be adds, a type's vtable in the same registry, and must hold this lock as
/// well: the downcasts `Dyn::downcast_ref`, `Dyn::downcast_mut` and
/// `DynRef::downcast`; `DynRef::from` (or `.into()`) of a reference; a
/// `dynptr!` made from a reference (`&T`, `&mut T`), a stabby `Arc` or its
/// `Weak`. `clippy.toml` refuses the downcasts and the constructors of
/// stabby's `Box` and `Arc`. Clippy cannot name a `From` impl (a call of
/// `from` or `into` is resolved to the trait's method, whatever the types),
/// so the test `tests/stabby_registry.rs` refuses a `DynRef` or a `dynptr!`
/// of a reference anywhere in the Cargo workspace's sources instead.
///
/// Each library carries its own copy of stabby and of this crate, so each
/// registry has its own lock.
fn one_conversion_at_a_time() -> MutexGuard<'static, ()> {
    static REGISTRY: Mutex<()> = Mutex::new(());
    REGISTRY.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The entry's symbol, as [`export_dylib_plugin!`](crate::export_dylib_plugin)
/// names it. A new version gets a new name.
pub const DYLIB_ENTRY_SYMBOL: &[u8] = b"smithagents_plugin_create_v1";

/// Answers the host's calls on the plugin side of the boundary.
///
/// `export_dylib_plugin!(plugin)` serves a [`Plugin`] through
/// [`PluginHandler`]. A crate that needs the envelope itself, such as the call
/// numbers the `Plugin` trait hides, implements this and exports it with
/// `export_dylib_plugin!(handler: value)`.
pub trait DylibHandler: Send + Sync {
    /// Answers one call. A panic here is caught and answered as
    /// [`PluginReply::Panicked`].
    fn handle(&self, host: &HostConnection, call: PluginCall) -> PluginReply;
}

/// Serves a [`Plugin`]: each call runs the matching method
/// ([`Plugin::sync`], [`Plugin::plan_action`], [`Plugin::complete_action`])
/// with a [`HostApi`] that sends its requests and logs under the call's
/// number.
#[derive(Debug)]
pub struct PluginHandler<P>(P);

impl<P: Plugin> PluginHandler<P> {
    pub fn new(plugin: P) -> PluginHandler<P> {
        PluginHandler(plugin)
    }
}

impl<P: Plugin> DylibHandler for PluginHandler<P> {
    fn handle(&self, host: &HostConnection, call: PluginCall) -> PluginReply {
        match call {
            PluginCall::Sync { call, request } => {
                PluginReply::Sync(self.0.sync(&CallHost { host, call }, request))
            }
            PluginCall::PlanAction { call, request } => {
                PluginReply::PlanAction(self.0.plan_action(&CallHost { host, call }, request))
            }
            PluginCall::CompleteAction {
                call,
                request,
                plan,
                responses,
            } => PluginReply::CompleteAction(self.0.complete_action(
                &CallHost { host, call },
                request,
                plan,
                responses,
            )),
        }
    }
}

/// The plugin's line to the host.
pub struct HostConnection {
    host: BoxedDylibHost,
}

impl std::fmt::Debug for HostConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostConnection").finish_non_exhaustive()
    }
}

// A plugin type that holds one of these can derive `Debug`.
const _: () = {
    const fn debug<T: std::fmt::Debug>() {}
    debug::<HostConnection>();
    debug::<PluginHandler<()>>();
};

impl HostConnection {
    /// Sends `call` to the host and returns its answer. A reply the plugin
    /// cannot read comes back as [`HostReply::BadCall`].
    pub fn call(&self, call: &HostCall) -> HostReply {
        let input = match serde_json::to_vec(call) {
            Ok(input) => input,
            Err(e) => {
                return HostReply::BadCall {
                    message: format!("the plugin cannot encode its call: {e}"),
                }
            }
        };
        let output = self.host.call(StableVec::from(input.as_slice()));
        serde_json::from_slice(output.as_slice()).unwrap_or_else(|e| HostReply::BadCall {
            message: format!("the plugin cannot read the host's reply: {e}"),
        })
    }
}

/// The host during one call, as [`Plugin::sync`] and the action calls see
/// it.
struct CallHost<'a> {
    host: &'a HostConnection,
    call: u64,
}

impl HostApi for CallHost<'_> {
    fn http(&self, request: HttpRequest) -> Result<HttpResponse, HttpError> {
        let call = HostCall::Http {
            call: self.call,
            request,
        };
        match self.host.call(&call) {
            HostReply::Http(result) => result,
            HostReply::BadCall { message } => Err(HttpError::Denied { reason: message }),
            HostReply::Done => Err(HttpError::Transport {
                message: "the host answered an HTTP request without a response".into(),
            }),
        }
    }

    fn log(&self, level: LogLevel, message: &str) {
        let call = HostCall::Log {
            call: self.call,
            level,
            message: message.to_string(),
        };
        // Logging is best effort: there is nothing to do if the host refuses.
        let _ = self.host.call(&call);
    }
}

/// What the entry hands the host: the handler, or why it could not be built.
struct Exported<H> {
    handler: Result<H, String>,
    host: HostConnection,
}

impl<H: DylibHandler> Exported<H> {
    fn reply(&self, input: &[u8]) -> PluginReply {
        let handler = match &self.handler {
            Ok(handler) => handler,
            Err(message) => {
                return PluginReply::Panicked {
                    message: message.clone(),
                }
            }
        };
        match serde_json::from_slice(input) {
            Ok(call) => handler.handle(&self.host, call),
            Err(e) => PluginReply::BadCall {
                message: format!("the plugin cannot read the call: {e}"),
            },
        }
    }
}

impl<H: DylibHandler> DylibPlugin for Exported<H> {
    extern "C" fn call(&self, input: StableVec<u8>) -> StableVec<u8> {
        let reply = catch(|| encode(&self.reply(input.as_slice())))
            .unwrap_or_else(|message| encode(&PluginReply::Panicked { message }));
        StableVec::from(reply.as_slice())
    }
}

impl<H> Drop for Exported<H> {
    fn drop(&mut self) {
        // The host drops the plugin through the boundary: a panic while
        // dropping the handler must not unwind into it.
        let handler = std::mem::replace(&mut self.handler, Err(String::new()));
        let _ = catch(move || drop(handler));
    }
}

fn encode(reply: &PluginReply) -> Vec<u8> {
    // Serialising the contract's types does not fail. If it ever did, the
    // empty answer reaches the host as a reply it cannot read.
    serde_json::to_vec(reply).unwrap_or_default()
}

thread_local! {
    /// Set while the plugin answers a call: its panics become replies.
    static ANSWERING: Cell<bool> = const { Cell::new(false) };
    /// Where the last panic caught while answering happened.
    static PANICKED_AT: Cell<Option<String>> = const { Cell::new(None) };
}

/// A panic caught while answering is reported in the reply, so it is not also
/// printed: the hook records where it happened instead. Other panics in the
/// library get the previous hook. A plugin library carries its own copy of
/// `std`, so the hook is the library's alone.
fn install_panic_hook() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            if ANSWERING.get() {
                PANICKED_AT.set(info.location().map(ToString::to_string));
            } else {
                previous(info);
            }
        }));
    });
}

/// Runs `f`, turning a panic into its message and location.
fn catch<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    let outer = ANSWERING.replace(true);
    let result = panic::catch_unwind(AssertUnwindSafe(f));
    ANSWERING.set(outer);
    result.map_err(|payload| {
        let message = panic_message(payload.as_ref());
        match PANICKED_AT.take() {
            Some(at) => format!("{message} (at {at})"),
            None => message,
        }
    })
}

fn panic_message(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "the plugin panicked".to_string())
}

#[doc(hidden)]
pub mod __private {
    pub use stabby::export;

    use super::*;

    /// The body of the entry [`export_dylib_plugin!`](crate::export_dylib_plugin)
    /// defines. If `make` panics, every call is answered as
    /// [`PluginReply::Panicked`].
    pub fn entry<H: DylibHandler + 'static>(
        host: BoxedDylibHost,
        make: impl FnOnce() -> H,
    ) -> BoxedDylibPlugin {
        install_panic_hook();
        let handler =
            catch(make).map_err(|message| format!("the plugin panicked while starting: {message}"));
        let host = HostConnection { host };
        into_dynptr(Exported { handler, host })
    }
}

/// Exports a built-in plugin from a `cdylib` crate: defines the entry
/// [`DYLIB_ENTRY_SYMBOL`](crate::dylib::DYLIB_ENTRY_SYMBOL) that the daemon's
/// loader looks for. Use it once per crate.
///
/// - `export_dylib_plugin!(plugin)`: `plugin` is an expression whose value
///   implements [`Plugin`](crate::Plugin), served through
///   [`PluginHandler`](crate::dylib::PluginHandler).
/// - `export_dylib_plugin!(handler: value)`: `value` implements
///   [`DylibHandler`](crate::dylib::DylibHandler) and sees the envelope itself.
///
/// The expression is evaluated once, when the library is loaded. Every call
/// runs under `catch_unwind`: a panic is answered as `PluginReply::Panicked`,
/// and input the plugin cannot read as `PluginReply::BadCall`.
///
/// The crate depends on this crate with the `dylib` feature and on `stabby`
/// itself: the export attribute looks `stabby` up by name in the calling
/// crate's dependencies.
#[macro_export]
macro_rules! export_dylib_plugin {
    (handler: $handler:expr) => {
        #[$crate::dylib::__private::export]
        pub extern "C" fn smithagents_plugin_create_v1(
            host: $crate::dylib::BoxedDylibHost,
        ) -> $crate::dylib::BoxedDylibPlugin {
            $crate::dylib::__private::entry(host, || $handler)
        }
    };
    ($plugin:expr) => {
        $crate::export_dylib_plugin!(handler: $crate::dylib::PluginHandler::new($plugin));
    };
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use serde_json::json;

    use super::*;
    use crate::types::{
        ActionOutcome, ActionPlan, ActionRequest, PluginError, SyncPage, SyncRequest, NO_ACTIONS,
    };

    /// A host that records each call and refuses it.
    struct RefusingHost(&'static Mutex<Vec<HostCall>>);

    impl DylibHost for RefusingHost {
        extern "C" fn call(&self, input: StableVec<u8>) -> StableVec<u8> {
            let call: HostCall = serde_json::from_slice(input.as_slice()).unwrap();
            self.0.lock().unwrap().push(call);
            let reply = HostReply::BadCall {
                message: "no call is running".into(),
            };
            StableVec::from(serde_json::to_vec(&reply).unwrap().as_slice())
        }
    }

    fn refusing_host(seen: &'static Mutex<Vec<HostCall>>) -> BoxedDylibHost {
        boxed_host(RefusingHost(seen))
    }

    struct Probe;

    impl Plugin for Probe {
        fn sync(&self, host: &dyn HostApi, req: SyncRequest) -> Result<SyncPage, PluginError> {
            match req.resource.as_str() {
                "panic" => panic!("probe panic"),
                "http" => {
                    host.log(LogLevel::Info, "fetching");
                    let err = host
                        .http(HttpRequest {
                            method: crate::types::HttpMethod::Get,
                            url: "https://fixture.invalid/".into(),
                            headers: Vec::new(),
                            body: None,
                            auth: None,
                        })
                        .unwrap_err();
                    Err(PluginError::Http {
                        message: err.to_string(),
                    })
                }
                _ => Ok(SyncPage {
                    upserts: Vec::new(),
                    deletes: Vec::new(),
                    next_cursor: None,
                    done: true,
                    snapshot_complete: true,
                }),
            }
        }

        fn plan_action(
            &self,
            _host: &dyn HostApi,
            req: ActionRequest,
        ) -> Result<ActionPlan, PluginError> {
            Ok(ActionPlan {
                summary: req.action,
                details: Vec::new(),
                requests: vec![HttpRequest {
                    method: crate::types::HttpMethod::Get,
                    url: "https://fixture.invalid/".into(),
                    headers: Vec::new(),
                    body: None,
                    auth: None,
                }],
                source_version: None,
            })
        }

        fn complete_action(
            &self,
            _host: &dyn HostApi,
            _req: ActionRequest,
            _plan: ActionPlan,
            responses: Vec<HttpResponse>,
        ) -> Result<ActionOutcome, PluginError> {
            Ok(ActionOutcome {
                message: format!("{} answers", responses.len()),
                url: None,
                sync: Vec::new(),
            })
        }
    }

    /// A plugin of today: it only syncs.
    struct SyncOnly;

    impl Plugin for SyncOnly {
        fn sync(&self, _host: &dyn HostApi, _req: SyncRequest) -> Result<SyncPage, PluginError> {
            Err(PluginError::Other {
                message: "not asked".into(),
            })
        }
    }

    fn sync(call: u64, resource: &str) -> Vec<u8> {
        let call = PluginCall::Sync {
            call,
            request: SyncRequest {
                resource: resource.into(),
                cursor: None,
                settings: json!({}),
            },
        };
        serde_json::to_vec(&call).unwrap()
    }

    fn action_request(action: &str) -> ActionRequest {
        ActionRequest {
            action: action.into(),
            resource: Some("issue".into()),
            target: None,
            inputs: json!({}),
            settings: json!({}),
        }
    }

    fn plan_call(call: u64, action: &str) -> Vec<u8> {
        let call = PluginCall::PlanAction {
            call,
            request: action_request(action),
        };
        serde_json::to_vec(&call).unwrap()
    }

    fn complete_call(call: u64, action: &str, answers: usize) -> Vec<u8> {
        let response = HttpResponse {
            status: 201,
            headers: Vec::new(),
            body: Vec::new(),
        };
        let call = PluginCall::CompleteAction {
            call,
            request: action_request(action),
            plan: ActionPlan {
                summary: action.into(),
                details: Vec::new(),
                requests: Vec::new(),
                source_version: None,
            },
            responses: vec![response; answers],
        };
        serde_json::to_vec(&call).unwrap()
    }

    fn ask(plugin: &BoxedDylibPlugin, input: &[u8]) -> PluginReply {
        let output = plugin.call(StableVec::from(input));
        serde_json::from_slice(output.as_slice()).unwrap()
    }

    fn probe() -> (BoxedDylibPlugin, &'static Mutex<Vec<HostCall>>) {
        let seen = Box::leak(Box::new(Mutex::new(Vec::new())));
        let plugin = __private::entry(refusing_host(seen), || PluginHandler::new(Probe));
        (plugin, seen)
    }

    #[test]
    fn a_sync_call_is_answered_with_the_plugins_result() {
        let (plugin, _) = probe();
        match ask(&plugin, &sync(1, "ok")) {
            PluginReply::Sync(Ok(page)) => assert!(page.done),
            other => panic!("expected a page, got {other:?}"),
        }
    }

    #[test]
    fn input_the_plugin_cannot_read_is_a_bad_call() {
        let (plugin, _) = probe();
        match ask(&plugin, b"not json") {
            PluginReply::BadCall { message } => {
                assert!(message.contains("cannot read the call"), "{message}")
            }
            other => panic!("expected BadCall, got {other:?}"),
        }
    }

    #[test]
    fn a_panic_is_answered_with_its_message_and_place_and_the_next_call_works() {
        let (plugin, _) = probe();
        match ask(&plugin, &sync(1, "panic")) {
            PluginReply::Panicked { message } => {
                assert!(message.starts_with("probe panic (at "), "{message}");
                assert!(message.contains("dylib.rs"), "{message}");
            }
            other => panic!("expected Panicked, got {other:?}"),
        }
        assert!(matches!(
            ask(&plugin, &sync(2, "ok")),
            PluginReply::Sync(Ok(_))
        ));
    }

    #[test]
    fn a_plugin_that_panics_while_starting_answers_every_call_with_the_panic() {
        let seen = Box::leak(Box::new(Mutex::new(Vec::new())));
        let plugin = __private::entry(refusing_host(seen), || -> PluginHandler<Probe> {
            panic!("no settings")
        });
        for call in 1..=2 {
            match ask(&plugin, &sync(call, "ok")) {
                PluginReply::Panicked { message } => assert!(
                    message.starts_with("the plugin panicked while starting: no settings"),
                    "{message}"
                ),
                other => panic!("expected Panicked, got {other:?}"),
            }
        }
    }

    /// A host of a type of its own for each number, which answers every
    /// call with that number.
    struct Numbered<const N: usize>;

    impl<const N: usize> DylibHost for Numbered<N> {
        extern "C" fn call(&self, _input: StableVec<u8>) -> StableVec<u8> {
            StableVec::from(N.to_string().as_bytes())
        }
    }

    // Each type's first conversion adds its vtable to stabby's registry.
    // Without `one_conversion_at_a_time` in `into_dynptr`, eight threads
    // doing this at once crashed about two runs in three, or came back with
    // a vtable that was not their type's.
    #[test]
    fn hosts_of_many_types_made_on_many_threads_at_once_each_answer_as_their_own() {
        macro_rules! makers {
            ($($n:literal)*) => { [$(|| boxed_host(Numbered::<$n>)),*] };
        }
        let makers: [fn() -> BoxedDylibHost; 64] = makers!(
            0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15
            16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31
            32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47
            48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63
        );
        let threads = 8;
        let start = std::sync::Barrier::new(threads);
        std::thread::scope(|scope| {
            for thread in 0..threads {
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    for i in 0..makers.len() {
                        let n = (i * 7 + thread * 5) % makers.len();
                        let host = makers[n]();
                        let answer = host.call(StableVec::new());
                        assert_eq!(answer.as_slice(), n.to_string().as_bytes());
                    }
                });
            }
        });
    }

    #[test]
    fn host_calls_carry_the_call_number_and_a_refusal_is_a_denied_request() {
        let (plugin, seen) = probe();
        match ask(&plugin, &sync(7, "http")) {
            PluginReply::Sync(Err(PluginError::Http { message })) => {
                assert_eq!(message, "denied: no call is running")
            }
            other => panic!("expected a denied request, got {other:?}"),
        }
        let seen = seen.lock().unwrap();
        assert!(
            matches!(&seen[0], HostCall::Log { call: 7, message, .. } if message == "fetching")
        );
        assert!(matches!(&seen[1], HostCall::Http { call: 7, .. }));
    }

    #[test]
    fn a_plan_and_a_completion_are_answered_by_the_plugin() {
        let (plugin, _) = probe();
        match ask(&plugin, &plan_call(5, "comment")) {
            PluginReply::PlanAction(Ok(plan)) => {
                assert_eq!(plan.summary, "comment");
                assert_eq!(plan.requests.len(), 1);
            }
            other => panic!("expected a plan, got {other:?}"),
        }
        match ask(&plugin, &complete_call(6, "comment", 2)) {
            PluginReply::CompleteAction(Ok(outcome)) => assert_eq!(outcome.message, "2 answers"),
            other => panic!("expected an outcome, got {other:?}"),
        }
        // A sync is still answered as one.
        assert!(matches!(
            ask(&plugin, &sync(7, "ok")),
            PluginReply::Sync(Ok(_))
        ));
    }

    #[test]
    fn a_plugin_without_actions_says_it_carries_out_none() {
        let seen: &'static Mutex<Vec<HostCall>> = Box::leak(Box::new(Mutex::new(Vec::new())));
        let plugin = __private::entry(refusing_host(seen), || PluginHandler::new(SyncOnly));
        let none = PluginError::Other {
            message: NO_ACTIONS.into(),
        };
        match ask(&plugin, &plan_call(1, "comment")) {
            PluginReply::PlanAction(Err(e)) => assert_eq!(e, none),
            other => panic!("expected no plan, got {other:?}"),
        }
        match ask(&plugin, &complete_call(2, "comment", 1)) {
            PluginReply::CompleteAction(Err(e)) => assert_eq!(e, none),
            other => panic!("expected no outcome, got {other:?}"),
        }
        assert!(seen.lock().unwrap().is_empty());
    }
}
