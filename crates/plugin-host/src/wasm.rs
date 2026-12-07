//! Runs a plugin as a WebAssembly component under Wasmtime: the sandbox for
//! third-party plugins.
//!
//! A component reaches the outside world only through the `host` and
//! `host-v3` interfaces (HTTP under the policy, and logging) and a small WASI
//! subset: streams, clocks, randomness and a command-line environment with no
//! variables, no arguments and no stdio. Filesystem, sockets and `wasi:http`
//! are not in the linker, so a component that imports them fails to load.
//! Every call runs in a fresh instance under a memory limit, a CPU budget and
//! a call timeout.

use std::path::{Component as PathComponent, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use smithagents_plugin_protocol::{
    ActionOutcome, ActionPlan, ActionRequest, Auth, ContractError, HeaderAuth, HostMode, HttpError,
    HttpMethod, HttpRequest, HttpResponse, Item, LogLevel, PluginError, SyncPage, SyncRequest,
    MAX_BATCH_REQUESTS, MAX_FIELDS_BYTES, MAX_ID_BYTES, MAX_PAGE_ITEMS, MAX_PLAN_DETAILS,
    MAX_PLAN_HEADERS, MAX_PLAN_REQUESTS, MAX_URL_BYTES,
};
use tokio::sync::Semaphore;
use wasmparser::{Encoding, Parser, Payload};
use wasmtime::component::{Component, HasData, HasSelf, Linker, ResourceTable};
use wasmtime::{
    Cache, CacheConfig, Config, Engine, EngineWeak, Inlining, OptLevel, RegallocAlgorithm,
    ResourceLimiter, Store, Trap, UpdateDeadline,
};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

use crate::runtime::{no_actions, CallError, LoadError, PluginRuntime};
use crate::services::{CallCancel, CallHandle};

struct CancelOnDrop(CallCancel);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

mod bindings {
    wasmtime::component::bindgen!({
        path: "../plugin-sdk/wit/plugin.wit",
        world: "plugin",
        imports: { default: async },
        exports: { default: async },
    });
}

use bindings::smithagents::plugin::{host, types as wit};
use bindings::PluginPre;

/// Contract 2's world, `plugin-v2`: the same imports, and the two action
/// exports beside `sync`. Its `types` and `host` are the first world's, so
/// one linker and one host implementation serve both.
mod bindings_v2 {
    wasmtime::component::bindgen!({
        path: "../plugin-sdk/wit/plugin.wit",
        world: "plugin-v2",
        imports: { default: async },
        exports: { default: async },
        with: {
            "smithagents:plugin/types": super::bindings::smithagents::plugin::types,
            "smithagents:plugin/host": super::bindings::smithagents::plugin::host,
        },
    });
}

use bindings_v2::smithagents::plugin::actions as wit_actions;
use bindings_v2::PluginV2Pre;

/// Contract 3's world, `plugin-v3`: adds `http_batch`, `Auth::Headers`, and
/// `Auth::AwsSigV4` while sharing `smithagents:plugin/types` with contracts 1 and 2.
mod bindings_v3 {
    wasmtime::component::bindgen!({
        path: "../plugin-sdk/wit/plugin.wit",
        world: "plugin-v3",
        imports: { default: async },
        exports: { default: async },
        with: {
            "smithagents:plugin/types": super::bindings::smithagents::plugin::types,
        },
    });
}

use bindings_v3::smithagents::plugin::{
    actions_v3 as wit_actions_v3, host_v3 as wit_host_v3, types_v3 as wit_v3,
};
use bindings_v3::PluginV3Pre;

/// How often the epoch advances. The CPU budget is counted in these ticks.
const TICK: Duration = Duration::from_millis(100);
/// Caps on what one instance may create. Every memory and table also counts
/// against the one memory budget.
const MAX_INSTANCES: usize = 64;
const MAX_MEMORIES: usize = 16;
const MAX_TABLES: usize = 64;
/// Host memory a guest can make the host hold, which the memory budget does
/// not see: entries in the store's resource table (streams, pollables), and
/// the bytes one `wasi:random` call may ask for.
const MAX_RESOURCES: usize = 1024;
const MAX_COMPONENT_HANDLES: usize = 1_024;
const MAX_HOSTCALL_BYTES: usize = 8 * 1024 * 1024;
const MAX_WIRE_HTTP_REQUEST_BYTES: usize = 2 * 1024 * 1024;
const MAX_WIRE_LOG_BYTES: usize = 4 * 1024;
const MAX_SYNC_PAGE_WIRE_BYTES: usize = 8 * 1024 * 1024;
const MAX_RANDOM_BYTES: u64 = 1 << 20;
/// Larger component files are refused before they are read.
const MAX_COMPONENT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_WASM_STACK_BYTES: usize = 512 * 1024;
const COMPILE_PERMITS: usize = 2;
const COMPILE_TIMEOUT: Duration = Duration::from_secs(30);

const MAX_WASM_NESTING: usize = 8;
const MAX_WASM_MODULES: usize = 64;
const MAX_WASM_TYPES: usize = 25_000;
const MAX_WASM_FUNCTIONS: usize = 25_000;
const MAX_WASM_TABLES: usize = 256;
const MAX_WASM_MEMORIES: usize = 64;
const MAX_WASM_GLOBALS: usize = 10_000;
const MAX_WASM_LOCALS_PER_FUNC: u32 = 10_000;
const MAX_WASM_FUNC_BYTES: u64 = 2 * 1024 * 1024;

/// The one Wasmtime engine of a daemon, with its epoch ticker thread. The
/// ticker stops once the engine and every runtime built on it are dropped.
pub struct WasmEngine {
    engine: Engine,
    compile_permits: Arc<Semaphore>,
}

impl WasmEngine {
    /// With `cache_dir`, compiled components are cached on disk there after
    /// verifying that `cache_dir` and its ancestors are safe real directories.
    pub fn new(cache_dir: Option<&Path>) -> Result<WasmEngine, LoadError> {
        let mut config = Config::new();
        config.epoch_interruption(true);
        config.cranelift_opt_level(OptLevel::None);
        config.cranelift_regalloc_algorithm(RegallocAlgorithm::SinglePass);
        config.compiler_inlining(Inlining::No);
        config.max_wasm_stack(MAX_WASM_STACK_BYTES);
        config.wasm_backtrace_max_frames(std::num::NonZeroUsize::new(32));
        if let Some(dir) = cache_dir {
            let safe_dir = validate_cache_dir(dir)?;
            let mut cache = CacheConfig::new();
            cache.with_directory(safe_dir);
            let cache = Cache::new(cache).map_err(|e| engine_error("cache", &e))?;
            config.cache(Some(cache));
        }
        let engine = Engine::new(&config).map_err(|e| engine_error("engine", &e))?;
        spawn_ticker(engine.weak())?;
        Ok(WasmEngine {
            engine,
            compile_permits: Arc::new(Semaphore::new(COMPILE_PERMITS)),
        })
    }
}

fn refused(message: impl Into<String>) -> LoadError {
    LoadError::Refused {
        message: message.into(),
    }
}

#[cfg(unix)]
fn check_ancestor_dir(path: &Path, euid: u32) -> Result<PathBuf, LoadError> {
    use std::os::unix::fs::MetadataExt;

    let meta = std::fs::symlink_metadata(path)?;
    #[cfg(target_os = "macos")]
    if meta.file_type().is_symlink()
        && meta.uid() == 0
        && (path == Path::new("/var") || path == Path::new("/tmp"))
    {
        let target = std::fs::read_link(path)?;
        let expected = if path == Path::new("/var") {
            Path::new("private/var")
        } else {
            Path::new("private/tmp")
        };
        if target == expected {
            let priv_meta = std::fs::symlink_metadata("/private")?;
            if priv_meta.file_type().is_symlink()
                || !priv_meta.file_type().is_dir()
                || priv_meta.uid() != 0
                || (priv_meta.mode() & 0o022) != 0
            {
                return Err(refused("wasm cache /private ancestor is not safe"));
            }
            let resolved = Path::new("/").join(expected);
            let res_meta = std::fs::symlink_metadata(&resolved)?;
            if res_meta.file_type().is_symlink()
                || !res_meta.file_type().is_dir()
                || res_meta.uid() != 0
                || ((res_meta.mode() & 0o022) != 0 && (res_meta.mode() & 0o1000) == 0)
            {
                return Err(refused("wasm cache system directory is not safe"));
            }
            return Ok(resolved);
        }
    }

    if meta.file_type().is_symlink() {
        return Err(refused("wasm cache directory has a symlink ancestor"));
    }
    if !meta.file_type().is_dir() {
        return Err(refused("wasm cache directory ancestor is not a directory"));
    }
    let uid = meta.uid();
    let mode = meta.mode();
    if uid != euid && uid != 0 {
        return Err(refused(
            "wasm cache directory ancestor is owned by another user",
        ));
    }
    if (mode & 0o022) != 0 && (mode & 0o1000) == 0 {
        return Err(refused(
            "wasm cache directory ancestor is writable by others without sticky bit",
        ));
    }
    Ok(path.to_path_buf())
}

fn validate_cache_dir(dir: &Path) -> Result<PathBuf, LoadError> {
    let abs = std::path::absolute(dir)?;
    let Some(parent) = abs.parent() else {
        return Err(refused(
            "wasm cache directory cannot be the filesystem root",
        ));
    };

    #[cfg(unix)]
    let resolved_parent = {
        let euid = rustix::process::geteuid().as_raw();
        let mut cur = PathBuf::new();
        for comp in parent.components() {
            match comp {
                PathComponent::RootDir => cur.push(PathComponent::RootDir),
                PathComponent::Normal(part) => {
                    cur.push(part);
                    cur = check_ancestor_dir(&cur, euid)?;
                }
                PathComponent::CurDir => {}
                PathComponent::ParentDir | PathComponent::Prefix(_) => {
                    return Err(refused("wasm cache directory path is not canonical"));
                }
            }
        }
        cur
    };

    #[cfg(not(unix))]
    let resolved_parent = parent.to_path_buf();

    let Some(leaf) = abs.file_name() else {
        return Err(refused("wasm cache directory must have a directory name"));
    };
    let leaf_path = resolved_parent.join(leaf);

    #[cfg(unix)]
    {
        use rustix::fs::{fstat, open, Mode, OFlags};

        let mut builder = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(&leaf_path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(LoadError::Io(e)),
        }
        let fd = open(
            &leaf_path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(|e| {
            refused(format!(
                "wasm cache directory is not a safe real directory: {e}"
            ))
        })?;
        let stat = fstat(&fd).map_err(std::io::Error::from)?;
        if stat.st_uid != rustix::process::geteuid().as_raw() {
            return Err(refused("wasm cache directory is owned by another user"));
        }
        if (stat.st_mode & 0o077) != 0 {
            return Err(refused(
                "wasm cache directory permissions must be 0700 or stricter",
            ));
        }
    }

    #[cfg(not(unix))]
    std::fs::create_dir_all(&leaf_path)?;

    Ok(leaf_path)
}

fn validate_component_structure(bytes: &[u8]) -> Result<(), LoadError> {
    let mut depth: usize = 0;
    let mut modules: usize = 0;
    let mut types: usize = 0;
    let mut functions: usize = 0;
    let mut tables: usize = 0;
    let mut memories: usize = 0;
    let mut globals: usize = 0;

    for payload in Parser::new(0).parse_all(bytes) {
        let payload = payload.map_err(|e| invalid(format!("invalid WebAssembly binary: {e}")))?;
        match payload {
            Payload::Version {
                encoding: Encoding::Component,
                ..
            } => {
                depth = depth.saturating_add(1);
                if depth > MAX_WASM_NESTING {
                    return Err(refused("component nesting exceeds limit"));
                }
            }
            Payload::Version {
                encoding: Encoding::Module,
                ..
            } => {
                depth = depth.saturating_add(1);
                modules = modules.saturating_add(1);
                if depth > MAX_WASM_NESTING {
                    return Err(refused("component module nesting exceeds limit"));
                }
                if modules > MAX_WASM_MODULES {
                    return Err(refused("component contains too many core modules"));
                }
            }
            Payload::End(_) => {
                depth = depth.saturating_sub(1);
            }
            Payload::TypeSection(s) => {
                types = types.saturating_add(usize::try_from(s.count()).unwrap_or(usize::MAX));
                if types > MAX_WASM_TYPES {
                    return Err(refused("component declares too many types"));
                }
            }
            Payload::ComponentTypeSection(s) => {
                types = types.saturating_add(usize::try_from(s.count()).unwrap_or(usize::MAX));
                if types > MAX_WASM_TYPES {
                    return Err(refused("component declares too many types"));
                }
            }
            Payload::FunctionSection(s) => {
                functions =
                    functions.saturating_add(usize::try_from(s.count()).unwrap_or(usize::MAX));
                if functions > MAX_WASM_FUNCTIONS {
                    return Err(refused("component declares too many functions"));
                }
            }
            Payload::TableSection(s) => {
                tables = tables.saturating_add(usize::try_from(s.count()).unwrap_or(usize::MAX));
                if tables > MAX_WASM_TABLES {
                    return Err(refused("component declares too many tables"));
                }
            }
            Payload::MemorySection(s) => {
                memories =
                    memories.saturating_add(usize::try_from(s.count()).unwrap_or(usize::MAX));
                if memories > MAX_WASM_MEMORIES {
                    return Err(refused("component declares too many memories"));
                }
            }
            Payload::GlobalSection(s) => {
                globals = globals.saturating_add(usize::try_from(s.count()).unwrap_or(usize::MAX));
                if globals > MAX_WASM_GLOBALS {
                    return Err(refused("component declares too many globals"));
                }
            }
            Payload::CodeSectionEntry(body) => {
                let range = body.range();
                if range.end.saturating_sub(range.start) > MAX_WASM_FUNC_BYTES {
                    return Err(refused("component function body exceeds size limit"));
                }
                let locals = body
                    .get_locals_reader()
                    .map_err(|e| invalid(format!("invalid WebAssembly function locals: {e}")))?;
                let mut total_locals: u32 = 0;
                for local in locals {
                    let (count, _) = local
                        .map_err(|e| invalid(format!("invalid WebAssembly local entry: {e}")))?;
                    total_locals = total_locals.saturating_add(count);
                    if total_locals > MAX_WASM_LOCALS_PER_FUNC {
                        return Err(refused("component function declares too many locals"));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn engine_error(what: &str, err: &wasmtime::Error) -> LoadError {
    LoadError::Io(std::io::Error::other(format!(
        "cannot start the WebAssembly {what}: {}",
        describe(err)
    )))
}

/// The error and its causes on one line: some Wasmtime messages span lines.
fn describe(err: &wasmtime::Error) -> String {
    format!("{err:#}")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Advances the epoch every [`TICK`] on its own thread, so busy guests on the
/// async workers cannot hold it back.
fn spawn_ticker(engine: EngineWeak) -> Result<(), LoadError> {
    std::thread::Builder::new()
        .name("smithagents-wasm-epoch".into())
        .spawn(move || loop {
            std::thread::sleep(TICK);
            match engine.upgrade() {
                Some(engine) => engine.increment_epoch(),
                None => return,
            }
        })?;
    Ok(())
}

/// What one call may use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WasmLimits {
    /// Linear memories and tables of one instance, together.
    pub memory_bytes: usize,
    /// Time running guest code; waiting on the host does not count.
    pub cpu: Duration,
    /// Wall time for the whole call.
    pub call_timeout: Duration,
}

impl Default for WasmLimits {
    fn default() -> WasmLimits {
        WasmLimits {
            memory_bytes: 64 * 1024 * 1024,
            cpu: Duration::from_secs(10),
            call_timeout: Duration::from_secs(60),
        }
    }
}

impl WasmLimits {
    /// The CPU budget in whole ticks, at least one.
    fn cpu_ticks(&self) -> u64 {
        let ticks = self.cpu.as_nanos().div_ceil(TICK.as_nanos());
        u64::try_from(ticks).unwrap_or(u64::MAX).max(1)
    }
}

enum SyncPre {
    V1(PluginPre<State>),
    V3(PluginV3Pre<State>),
}

enum ActionsPre {
    None,
    V2(PluginV2Pre<State>),
    V3(PluginV3Pre<State>),
}

/// A compiled plugin component, ready to instantiate once per call.
pub struct WasmRuntime {
    engine: Engine,
    pre: SyncPre,
    limits: WasmLimits,
    /// The component bound to contract 2 or 3's world, for action calls;
    /// `ActionsPre::None` when loaded for contract 1 ([`WasmRuntime::load`]).
    actions: ActionsPre,
}

impl WasmRuntime {
    /// Compiles `component`, links it and instantiates it once to check that
    /// it imports nothing beyond what the host provides.
    pub async fn load(
        engine: &WasmEngine,
        component: &Path,
        limits: WasmLimits,
    ) -> Result<WasmRuntime, LoadError> {
        let bytes = read_component(component).await?;
        validate_component_structure(&bytes)?;
        let permit = tokio::time::timeout(
            COMPILE_TIMEOUT,
            engine.compile_permits.clone().acquire_owned(),
        )
        .await
        .map_err(|_| refused("WebAssembly compilation queue timed out"))?
        .map_err(|_| invalid("WebAssembly compiler semaphore closed".into()))?;
        let engine = engine.engine.clone();
        let compiler = engine.clone();
        // Compiling is CPU-bound and bounded by semaphore + timeout.
        let component = tokio::time::timeout(
            COMPILE_TIMEOUT,
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                Component::from_binary(&compiler, &bytes)
            }),
        )
        .await
        .map_err(|_| refused("WebAssembly compilation timed out"))?
        .map_err(|e| invalid(e.to_string()))?
        .map_err(|e| invalid(describe(&e)))?;

        let linker = linker(&engine).map_err(|e| invalid(describe(&e)))?;
        let instance_pre =
            linker
                .instantiate_pre(&component)
                .map_err(|e| LoadError::MissingImport {
                    message: describe(&e),
                })?;
        let pre = match PluginV3Pre::new(instance_pre.clone()) {
            Ok(v3) => SyncPre::V3(v3),
            Err(_) => SyncPre::V1(PluginPre::new(instance_pre).map_err(|e| invalid(describe(&e)))?),
        };
        let runtime = WasmRuntime {
            engine,
            pre,
            limits,
            actions: ActionsPre::None,
        };

        let mut store = runtime.store(None);
        tokio::time::timeout(limits.call_timeout, async {
            match &runtime.pre {
                SyncPre::V1(pre) => {
                    let _ = pre.instantiate_async(&mut store).await?;
                    wasmtime::Result::Ok(())
                }
                SyncPre::V3(pre) => {
                    let _ = pre.instantiate_async(&mut store).await?;
                    wasmtime::Result::Ok(())
                }
            }
        })
        .await
        .map_err(|_| invalid("instantiation timed out".into()))?
        .map_err(|e| invalid(format!("cannot instantiate: {}", describe(&e))))?;
        Ok(runtime)
    }

    /// Loads `component` as [`WasmRuntime::load`] does, bound also to
    /// contract 2 (`plugin-v2`) or contract 3 (`plugin-v3`), so that it plans
    /// actions and reads their answers. For a plugin whose manifest says
    /// `contract = 2` or later.
    ///
    /// # Errors
    ///
    /// As [`WasmRuntime::load`]'s, and [`LoadError::Invalid`] when the
    /// component does not export `plan-action` and `complete-action`.
    pub async fn load_with_actions(
        engine: &WasmEngine,
        component: &Path,
        limits: WasmLimits,
    ) -> Result<WasmRuntime, LoadError> {
        let mut runtime = WasmRuntime::load(engine, component, limits).await?;
        runtime.actions = match &runtime.pre {
            SyncPre::V3(v3) => ActionsPre::V3(v3.clone()),
            SyncPre::V1(v1) => {
                let actions = PluginV2Pre::new(v1.instance_pre().clone()).map_err(|e| {
                    invalid(format!(
                        "a component of contract 2 must export plan-action and complete-action: {}",
                        describe(&e)
                    ))
                })?;
                ActionsPre::V2(actions)
            }
        };
        Ok(runtime)
    }

    /// Runs `run` within the call timeout; dropping it on a timeout or caller
    /// cancellation fires `cancel` and drops its store and instance.
    async fn within<T>(
        &self,
        cancel: CallCancel,
        run: impl std::future::Future<Output = wasmtime::Result<T>>,
    ) -> Result<T, CallError> {
        let _cancel_on_drop = CancelOnDrop(cancel);
        tokio::time::timeout(self.limits.call_timeout, run)
            .await
            .map_err(|_| CallError::Timeout)?
            .map_err(|err| call_error(&err))
    }

    /// A fresh store for one call: the memory limit and the CPU budget.
    fn store(&self, call: Option<CallHandle>) -> Store<State> {
        let mut store = Store::new(&self.engine, State::new(&self.limits, call));
        store.limiter(|s| &mut s.limiter);
        store.set_hostcall_fuel(MAX_HOSTCALL_BYTES);
        store.set_max_component_handles(MAX_COMPONENT_HANDLES);
        // One tick of budget each time the deadline passes while guest code
        // runs; then yield, so a busy guest does not hold an async worker.
        // The next deadline is set after the yield, so time spent waiting on
        // the host or the scheduler is not charged.
        let mut ticks_left = self.limits.cpu_ticks();
        store.set_epoch_deadline(1);
        store.epoch_deadline_callback(move |_| {
            ticks_left = ticks_left.saturating_sub(1);
            Ok(if ticks_left == 0 {
                UpdateDeadline::Interrupt
            } else {
                UpdateDeadline::Yield(1)
            })
        });
        store
    }
}

fn invalid(message: String) -> LoadError {
    LoadError::Invalid { message }
}

/// The component file's bytes. A file over 64 MiB is refused before it is
/// read, and so is one that grew past it since.
async fn read_component(path: &Path) -> Result<Vec<u8>, LoadError> {
    use tokio::io::AsyncReadExt;
    let too_large = || LoadError::Refused {
        message: "the component file is larger than 64 MiB".into(),
    };
    let file = tokio::fs::File::open(path).await?;
    if file.metadata().await?.len() > MAX_COMPONENT_BYTES {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    file.take(MAX_COMPONENT_BYTES + 1)
        .read_to_end(&mut bytes)
        .await?;
    if bytes.len() as u64 > MAX_COMPONENT_BYTES {
        return Err(too_large());
    }
    Ok(bytes)
}

#[async_trait]
impl PluginRuntime for WasmRuntime {
    fn mode(&self) -> HostMode {
        HostMode::Wasm
    }

    async fn sync(&self, call: CallHandle, req: SyncRequest) -> Result<SyncPage, CallError> {
        let cancel = call.cancel_handle();
        let req = wit::SyncRequest {
            resource: req.resource,
            cursor: req.cursor,
            settings: req.settings.to_string(),
        };
        let run = async {
            let mut store = self.store(Some(call));
            match &self.pre {
                SyncPre::V1(pre) => {
                    let plugin = pre.instantiate_async(&mut store).await?;
                    plugin.call_sync(&mut store, &req).await
                }
                SyncPre::V3(pre) => {
                    let plugin = pre.instantiate_async(&mut store).await?;
                    plugin.call_sync(&mut store, &req).await
                }
            }
        };
        let page = self
            .within(cancel, run)
            .await?
            .map_err(|err| CallError::Plugin(plugin_error_from_wit(err)))?;
        let page = page_from_wit(page)?;
        page.validate()?;
        Ok(page)
    }

    async fn plan_action(
        &self,
        call: CallHandle,
        req: ActionRequest,
    ) -> Result<ActionPlan, CallError> {
        // Loaded for contract 1: nothing is instantiated, nothing is called.
        match &self.actions {
            ActionsPre::None => Err(no_actions()),
            ActionsPre::V2(actions) => {
                let cancel = call.cancel_handle();
                let req = action_request_to_wit(req);
                let run = async {
                    let mut store = self.store(Some(call));
                    let plugin = actions.instantiate_async(&mut store).await?;
                    plugin.call_plan_action(&mut store, &req).await
                };
                let plan = self
                    .within(cancel, run)
                    .await?
                    .map_err(|err| CallError::Plugin(action_error_from_wit(err)))?;
                let plan = plan_from_wit(plan)?;
                plan.validate()?;
                Ok(plan)
            }
            ActionsPre::V3(actions) => {
                let cancel = call.cancel_handle();
                let req = action_request_to_wit_v3(req);
                let run = async {
                    let mut store = self.store(Some(call));
                    let plugin = actions.instantiate_async(&mut store).await?;
                    plugin.call_plan_action(&mut store, &req).await
                };
                let plan = self
                    .within(cancel, run)
                    .await?
                    .map_err(|err| CallError::Plugin(action_error_from_wit_v3(err)))?;
                let plan = plan_from_wit_v3(plan)?;
                plan.validate()?;
                Ok(plan)
            }
        }
    }

    async fn complete_action(
        &self,
        call: CallHandle,
        req: ActionRequest,
        plan: ActionPlan,
        responses: Vec<HttpResponse>,
    ) -> Result<ActionOutcome, CallError> {
        let responses: Vec<wit::HttpResponse> =
            responses.into_iter().map(response_to_wit).collect();
        match &self.actions {
            ActionsPre::None => Err(no_actions()),
            ActionsPre::V2(actions) => {
                let cancel = call.cancel_handle();
                let req = action_request_to_wit(req);
                let plan = plan_to_wit(plan);
                let run = async {
                    let mut store = self.store(Some(call));
                    let plugin = actions.instantiate_async(&mut store).await?;
                    plugin
                        .call_complete_action(&mut store, &req, &plan, &responses)
                        .await
                };
                let outcome = self
                    .within(cancel, run)
                    .await?
                    .map_err(|err| CallError::Plugin(action_error_from_wit(err)))?;
                outcome_from_wit(outcome.message, outcome.url, outcome.sync)
            }
            ActionsPre::V3(actions) => {
                let cancel = call.cancel_handle();
                let req = action_request_to_wit_v3(req);
                let plan = plan_to_wit_v3(plan);
                let run = async {
                    let mut store = self.store(Some(call));
                    let plugin = actions.instantiate_async(&mut store).await?;
                    plugin
                        .call_complete_action(&mut store, &req, &plan, &responses)
                        .await
                };
                let outcome = self
                    .within(cancel, run)
                    .await?
                    .map_err(|err| CallError::Plugin(action_error_from_wit_v3(err)))?;
                outcome_from_wit(outcome.message, outcome.url, outcome.sync)
            }
        }
    }
}

fn outcome_from_wit(
    message: String,
    url: Option<String>,
    sync: Vec<String>,
) -> Result<ActionOutcome, CallError> {
    if message.len() > MAX_FIELDS_BYTES {
        return Err(contract(
            "an action outcome's message is larger than 64 KiB",
        ));
    }
    if url.as_ref().is_some_and(|u| u.len() > MAX_URL_BYTES) {
        return Err(contract("an action outcome's URL is longer than 4 KiB"));
    }
    if sync.len() > MAX_PAGE_ITEMS {
        return Err(contract(
            "an action outcome names too many resources to sync",
        ));
    }
    if sync.iter().any(|kind| kind.len() > MAX_ID_BYTES) {
        return Err(contract(
            "an action outcome's sync resource kind is longer than 4 KiB",
        ));
    }
    Ok(ActionOutcome::new(message).with_url(url).with_sync(sync))
}

fn call_error(err: &wasmtime::Error) -> CallError {
    if err.downcast_ref::<MemoryLimit>().is_some() {
        return CallError::Limit {
            what: "memory".into(),
        };
    }
    match err.downcast_ref::<Trap>() {
        Some(Trap::Interrupt) => CallError::Limit { what: "cpu".into() },
        Some(Trap::HostcallFuelExhausted) => CallError::Limit {
            what: "hostcall".into(),
        },
        Some(trap) => CallError::Crashed {
            message: trap.to_string(),
        },
        None => CallError::Crashed {
            message: describe(err),
        },
    }
}

/// What one call's store holds.
struct State {
    wasi: WasiCtx,
    table: ResourceTable,
    limiter: Limiter,
    /// `None` only for the trial instantiation at load, when no call runs.
    call: Option<CallHandle>,
}

impl State {
    fn new(limits: &WasmLimits, call: Option<CallHandle>) -> State {
        let mut table = ResourceTable::new();
        table.set_max_capacity(MAX_RESOURCES);
        State {
            // No environment, arguments or preopens (the builder adds none);
            // stdin reads as closed and stdout and stderr discard.
            wasi: WasiCtx::builder()
                .stdin(tokio::io::empty())
                .stdout(tokio::io::empty())
                .stderr(tokio::io::empty())
                .max_random_size(MAX_RANDOM_BYTES)
                .build(),
            table,
            limiter: Limiter {
                left: limits.memory_bytes,
            },
            call,
        }
    }
}

impl WasiView for State {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl wit::Host for State {}
impl wit_v3::Host for State {}

fn wire_truncate_log(message: &str) -> &str {
    if message.len() <= MAX_WIRE_LOG_BYTES {
        return message;
    }
    let mut end = MAX_WIRE_LOG_BYTES;
    while end > 0 && !message.is_char_boundary(end) {
        end -= 1;
    }
    &message[..end]
}

fn wit_request_wire_bytes(req: &wit::HttpRequest) -> usize {
    let headers: usize = req.headers.iter().map(|(k, v)| k.len() + v.len()).sum();
    let body = req.body.as_ref().map_or(0, Vec::len);
    let auth = match &req.auth {
        None => 0,
        Some(wit::Auth::Bearer(s)) => s.len(),
        Some(wit::Auth::Basic((u, p))) => u.len() + p.len(),
        Some(wit::Auth::Header((n, s))) => n.len() + s.len(),
    };
    req.url.len() + headers + body + auth
}

fn wit_v3_request_wire_bytes(req: &wit_v3::HttpRequestV3) -> usize {
    let headers: usize = req.headers.iter().map(|(k, v)| k.len() + v.len()).sum();
    let body = req.body.as_ref().map_or(0, Vec::len);
    let auth = match &req.auth {
        None => 0,
        Some(wit_v3::AuthV3::Bearer(s)) => s.len(),
        Some(wit_v3::AuthV3::Basic((u, p))) => u.len() + p.len(),
        Some(wit_v3::AuthV3::Header((n, s))) => n.len() + s.len(),
        Some(wit_v3::AuthV3::Headers(list)) => {
            list.iter().map(|h| h.name.len() + h.secret.len()).sum()
        }
        Some(wit_v3::AuthV3::AwsSigv4(a)) => {
            a.access_key_secret.len()
                + a.secret_key_secret.len()
                + a.session_token_secret.as_ref().map_or(0, String::len)
                + a.region.len()
                + a.service.len()
        }
    };
    req.url.len() + headers + body + auth
}

impl host::Host for State {
    async fn http_request(
        &mut self,
        req: host::Request,
    ) -> Result<wit::HttpResponse, wit::HttpError> {
        let Some(call) = &self.call else {
            return Err(wit::HttpError::Denied("no call is running".into()));
        };
        if wit_request_wire_bytes(&req) > MAX_WIRE_HTTP_REQUEST_BYTES {
            return Err(wit::HttpError::Denied(
                "request exceeds 2 MiB hostcall limit".into(),
            ));
        }
        call.http(request_from_wit(req))
            .await
            .map(response_to_wit)
            .map_err(http_error_to_wit)
    }

    async fn log(&mut self, level: wit::LogLevel, message: String) {
        if let Some(call) = &self.call {
            call.log(log_level_from_wit(level), wire_truncate_log(&message));
        }
    }
}

impl wit_host_v3::Host for State {
    async fn http_request(
        &mut self,
        req: wit_host_v3::Request,
    ) -> Result<wit::HttpResponse, wit::HttpError> {
        let Some(call) = &self.call else {
            return Err(wit::HttpError::Denied("no call is running".into()));
        };
        if wit_v3_request_wire_bytes(&req) > MAX_WIRE_HTTP_REQUEST_BYTES {
            return Err(wit::HttpError::Denied(
                "request exceeds 2 MiB hostcall limit".into(),
            ));
        }
        call.http(request_from_wit_v3(req))
            .await
            .map(response_to_wit)
            .map_err(http_error_to_wit)
    }

    async fn http_batch(
        &mut self,
        reqs: Vec<wit_host_v3::Request>,
    ) -> Vec<Result<wit::HttpResponse, wit::HttpError>> {
        let Some(call) = &self.call else {
            return reqs
                .into_iter()
                .map(|_| Err(wit::HttpError::Denied("no call is running".into())))
                .collect();
        };
        if reqs.len() > MAX_BATCH_REQUESTS {
            let msg = format!(
                "batch has {} requests, max {MAX_BATCH_REQUESTS}",
                reqs.len()
            );
            return reqs
                .into_iter()
                .map(|_| Err(wit::HttpError::Denied(msg.clone())))
                .collect();
        }
        if let Some(oversized_idx) = reqs
            .iter()
            .position(|r| wit_v3_request_wire_bytes(r) > MAX_WIRE_HTTP_REQUEST_BYTES)
        {
            let _ = oversized_idx;
            return reqs
                .into_iter()
                .map(|r| {
                    if wit_v3_request_wire_bytes(&r) > MAX_WIRE_HTTP_REQUEST_BYTES {
                        Err(wit::HttpError::Denied(
                            "request exceeds 2 MiB hostcall limit".into(),
                        ))
                    } else {
                        Err(wit::HttpError::Denied(
                            "batch aborted: another request exceeds 2 MiB hostcall limit".into(),
                        ))
                    }
                })
                .collect();
        }
        let converted: Vec<HttpRequest> = reqs.into_iter().map(request_from_wit_v3).collect();
        call.http_batch(converted)
            .await
            .into_iter()
            .map(|res| res.map(response_to_wit).map_err(http_error_to_wit))
            .collect()
    }

    async fn log(&mut self, level: wit::LogLevel, message: String) {
        if let Some(call) = &self.call {
            call.log(log_level_from_wit(level), wire_truncate_log(&message));
        }
    }
}

/// The linker: the `host` interface and the WASI subset a Rust `std` guest
/// imports. Nothing else, so filesystem and socket imports fail to link.
fn linker(engine: &Engine) -> wasmtime::Result<Linker<State>> {
    use wasmtime_wasi::cli::{WasiCli, WasiCliView};
    use wasmtime_wasi::clocks::{WasiClocks, WasiClocksView};
    use wasmtime_wasi::p2::bindings::{cli, clocks, random};
    use wasmtime_wasi::random::{WasiRandom, WasiRandomView};
    use wasmtime_wasi_io::bindings::wasi::io;

    let mut l = Linker::new(engine);
    io::error::add_to_linker::<State, HasIo>(&mut l, |s| &mut s.table)?;
    io::poll::add_to_linker::<State, HasIo>(&mut l, |s| &mut s.table)?;
    io::streams::add_to_linker::<State, HasIo>(&mut l, |s| &mut s.table)?;
    clocks::wall_clock::add_to_linker::<State, WasiClocks>(&mut l, State::clocks)?;
    clocks::monotonic_clock::add_to_linker::<State, WasiClocks>(&mut l, State::clocks)?;
    random::random::add_to_linker::<State, WasiRandom>(&mut l, State::random)?;
    random::insecure::add_to_linker::<State, WasiRandom>(&mut l, State::random)?;
    random::insecure_seed::add_to_linker::<State, WasiRandom>(&mut l, State::random)?;
    cli::exit::add_to_linker::<State, WasiCli>(&mut l, State::cli)?;
    cli::environment::add_to_linker::<State, WasiCli>(&mut l, State::cli)?;
    cli::stdin::add_to_linker::<State, WasiCli>(&mut l, State::cli)?;
    cli::stdout::add_to_linker::<State, WasiCli>(&mut l, State::cli)?;
    cli::stderr::add_to_linker::<State, WasiCli>(&mut l, State::cli)?;
    cli::terminal_input::add_to_linker::<State, WasiCli>(&mut l, State::cli)?;
    cli::terminal_output::add_to_linker::<State, WasiCli>(&mut l, State::cli)?;
    cli::terminal_stdin::add_to_linker::<State, WasiCli>(&mut l, State::cli)?;
    cli::terminal_stdout::add_to_linker::<State, WasiCli>(&mut l, State::cli)?;
    cli::terminal_stderr::add_to_linker::<State, WasiCli>(&mut l, State::cli)?;
    bindings::smithagents::plugin::types::add_to_linker::<State, HasSelf<State>>(&mut l, |s| s)?;
    bindings::smithagents::plugin::host::add_to_linker::<State, HasSelf<State>>(&mut l, |s| s)?;
    bindings_v3::smithagents::plugin::types_v3::add_to_linker::<State, HasSelf<State>>(
        &mut l,
        |s| s,
    )?;
    bindings_v3::smithagents::plugin::host_v3::add_to_linker::<State, HasSelf<State>>(
        &mut l,
        |s| s,
    )?;
    Ok(l)
}

/// `wasi:io` sees only the resource table (`wasmtime-wasi` keeps its own
/// equivalent private).
struct HasIo;

impl HasData for HasIo {
    type Data<'a> = &'a mut ResourceTable;
}

/// One memory budget for the whole store: every linear memory and table
/// counts against it, so declaring many memories does not multiply the limit.
/// Going over traps with [`MemoryLimit`].
struct Limiter {
    left: usize,
}

#[derive(Debug, thiserror::Error)]
#[error("the plugin exceeded its memory limit")]
struct MemoryLimit;

impl Limiter {
    fn take(&mut self, bytes: usize) -> wasmtime::Result<bool> {
        if bytes > self.left {
            return Err(wasmtime::Error::new(MemoryLimit));
        }
        self.left -= bytes;
        Ok(true)
    }
}

impl ResourceLimiter for Limiter {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if maximum.is_some_and(|max| desired > max) {
            return Ok(false);
        }
        self.take(desired.saturating_sub(current))
    }

    fn table_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if maximum.is_some_and(|max| desired > max) {
            return Ok(false);
        }
        // Wasmtime stores a pointer per table element.
        let elements = desired.saturating_sub(current);
        self.take(elements.saturating_mul(std::mem::size_of::<usize>()))
    }

    fn instances(&self) -> usize {
        MAX_INSTANCES
    }

    fn tables(&self) -> usize {
        MAX_TABLES
    }

    fn memories(&self) -> usize {
        MAX_MEMORIES
    }
}

// ---------------------------------------------------------------- conversions

fn contract(message: &str) -> CallError {
    CallError::Contract {
        message: message.to_string(),
    }
}

fn page_from_wit(page: wit::SyncPage) -> Result<SyncPage, CallError> {
    if page.upserts.len() > MAX_PAGE_ITEMS {
        return Err(ContractError::TooManyUpserts(page.upserts.len()).into());
    }
    if page.deletes.len() > MAX_PAGE_ITEMS {
        return Err(contract("a sync page deletes too many items"));
    }
    if page.deletes.iter().any(|id| id.len() > MAX_ID_BYTES) {
        return Err(contract("a sync page's deleted id is longer than 4 KiB"));
    }
    if page
        .upserts
        .iter()
        .any(|item| item.fields.len() > MAX_FIELDS_BYTES)
    {
        return Err(contract("an item's fields are larger than 64 KiB"));
    }
    let wire_bytes: usize = page
        .upserts
        .iter()
        .map(|item| {
            item.id.len()
                + item.title.len()
                + item.url.as_ref().map_or(0, String::len)
                + item.updated_at.as_ref().map_or(0, String::len)
                + item.version.as_ref().map_or(0, String::len)
                + item.fields.len()
        })
        .sum::<usize>()
        + page.deletes.iter().map(String::len).sum::<usize>()
        + page.next_cursor.as_ref().map_or(0, String::len);
    if wire_bytes > MAX_SYNC_PAGE_WIRE_BYTES {
        return Err(contract("sync page exceeds 8 MiB wire limit"));
    }
    Ok(SyncPage::new(
        page.upserts
            .into_iter()
            .map(item_from_wit)
            .collect::<Result<_, _>>()?,
    )
    .with_deletes(page.deletes)
    .with_next_cursor(page.next_cursor)
    .with_done(page.done)
    .with_snapshot_complete(page.snapshot_complete))
}

fn item_from_wit(item: wit::Item) -> Result<Item, CallError> {
    let fields = serde_json::from_str(&item.fields)
        .map_err(|e| contract(&format!("an item's fields are not JSON: {e}")))?;
    let updated_at = item
        .updated_at
        .map(|t| DateTime::parse_from_rfc3339(&t).map(|t| t.with_timezone(&Utc)))
        .transpose()
        .map_err(|e| {
            contract(&format!(
                "an item's updated-at is not an RFC 3339 time: {e}"
            ))
        })?;
    Ok(Item::new(item.id, item.title)
        .with_url(item.url)
        .with_updated_at(updated_at)
        .with_version(item.version)
        .with_fields(fields))
}

fn plugin_error_from_wit(err: wit::PluginError) -> PluginError {
    match err {
        wit::PluginError::Auth(message) => PluginError::Auth { message },
        wit::PluginError::RateLimited((retry_after_secs, message)) => PluginError::RateLimited {
            retry_after_secs,
            message,
        },
        wit::PluginError::Settings(message) => PluginError::Settings { message },
        wit::PluginError::Http(message) => PluginError::Http { message },
        wit::PluginError::Other(message) => PluginError::Other { message },
    }
}

fn http_method_from_wit(method: wit::HttpMethod) -> HttpMethod {
    match method {
        wit::HttpMethod::Get => HttpMethod::Get,
        wit::HttpMethod::Head => HttpMethod::Head,
        wit::HttpMethod::Post => HttpMethod::Post,
        wit::HttpMethod::Put => HttpMethod::Put,
        wit::HttpMethod::Patch => HttpMethod::Patch,
        wit::HttpMethod::Delete => HttpMethod::Delete,
    }
}

fn http_method_to_wit(method: HttpMethod) -> wit::HttpMethod {
    match method {
        HttpMethod::Get => wit::HttpMethod::Get,
        HttpMethod::Head => wit::HttpMethod::Head,
        HttpMethod::Post => wit::HttpMethod::Post,
        HttpMethod::Put => wit::HttpMethod::Put,
        HttpMethod::Patch => wit::HttpMethod::Patch,
        HttpMethod::Delete => wit::HttpMethod::Delete,
        _ => wit::HttpMethod::Get,
    }
}

fn request_from_wit(req: wit::HttpRequest) -> HttpRequest {
    let method = http_method_from_wit(req.method);
    let auth = req.auth.map(|auth| match auth {
        wit::Auth::Bearer(secret) => Auth::Bearer { secret },
        wit::Auth::Basic((user_secret, password_secret)) => Auth::Basic {
            user_secret,
            password_secret,
        },
        wit::Auth::Header((name, secret)) => Auth::Header { name, secret },
    });
    HttpRequest::new(method, req.url)
        .with_headers(req.headers)
        .with_body(req.body)
        .with_auth(auth)
}

fn request_from_wit_v3(req: wit_v3::HttpRequestV3) -> HttpRequest {
    let method = http_method_from_wit(req.method);
    let auth = req.auth.map(|auth| match auth {
        wit_v3::AuthV3::Bearer(secret) => Auth::Bearer { secret },
        wit_v3::AuthV3::Basic((user_secret, password_secret)) => Auth::Basic {
            user_secret,
            password_secret,
        },
        wit_v3::AuthV3::Header((name, secret)) => Auth::Header { name, secret },
        wit_v3::AuthV3::Headers(list) => Auth::Headers {
            headers: list
                .into_iter()
                .map(|h| HeaderAuth::new(h.name, h.secret))
                .collect(),
        },
        wit_v3::AuthV3::AwsSigv4(a) => Auth::AwsSigV4 {
            access_key_secret: a.access_key_secret,
            secret_key_secret: a.secret_key_secret,
            session_token_secret: a.session_token_secret,
            region: a.region,
            service: a.service,
        },
    });
    HttpRequest::new(method, req.url)
        .with_headers(req.headers)
        .with_body(req.body)
        .with_auth(auth)
}

fn response_to_wit(resp: HttpResponse) -> wit::HttpResponse {
    wit::HttpResponse {
        status: resp.status,
        headers: resp.headers,
        body: resp.body,
    }
}

fn http_error_to_wit(err: HttpError) -> wit::HttpError {
    match err {
        HttpError::Denied { reason } => wit::HttpError::Denied(reason),
        HttpError::SecretMissing { key } => wit::HttpError::SecretMissing(key),
        HttpError::Timeout => wit::HttpError::Timeout,
        HttpError::TooLarge => wit::HttpError::TooLarge,
        HttpError::Transport { message } => wit::HttpError::Transport(message),
        _ => wit::HttpError::Transport(err.to_string()),
    }
}

fn log_level_from_wit(level: wit::LogLevel) -> LogLevel {
    match level {
        wit::LogLevel::Debug => LogLevel::Debug,
        wit::LogLevel::Info => LogLevel::Info,
        wit::LogLevel::Warn => LogLevel::Warn,
        wit::LogLevel::Error => LogLevel::Error,
    }
}

/// An action's request as the guest reads it: JSON as text, a time as
/// RFC 3339, as the guest adapter writes them.
fn action_request_to_wit(req: ActionRequest) -> wit_actions::ActionRequest {
    wit_actions::ActionRequest {
        action: req.action,
        resource: req.resource,
        target: req.target.map(|item| wit::Item {
            id: item.id,
            title: item.title,
            url: item.url,
            updated_at: item
                .updated_at
                .map(|t| t.to_rfc3339_opts(SecondsFormat::AutoSi, true)),
            version: item.version,
            fields: item.fields.to_string(),
        }),
        inputs: req.inputs.to_string(),
        settings: req.settings.to_string(),
    }
}

fn action_request_to_wit_v3(req: ActionRequest) -> wit_actions_v3::ActionRequestV3 {
    wit_actions_v3::ActionRequestV3 {
        action: req.action,
        resource: req.resource,
        target: req.target.map(|item| wit::Item {
            id: item.id,
            title: item.title,
            url: item.url,
            updated_at: item
                .updated_at
                .map(|t| t.to_rfc3339_opts(SecondsFormat::AutoSi, true)),
            version: item.version,
            fields: item.fields.to_string(),
        }),
        inputs: req.inputs.to_string(),
        settings: req.settings.to_string(),
    }
}

/// The guest's plan as the contract's. Nothing in it is parsed, but its
/// counts are checked before it is converted, as a page's are; the rest of
/// [`ActionPlan::validate`] follows.
fn plan_from_wit(plan: wit_actions::ActionPlan) -> Result<ActionPlan, CallError> {
    if !(1..=MAX_PLAN_REQUESTS).contains(&plan.requests.len()) {
        return Err(ContractError::PlanRequests(plan.requests.len()).into());
    }
    if plan.details.len() > MAX_PLAN_DETAILS {
        return Err(ContractError::TooManyPlanDetails(plan.details.len()).into());
    }
    if plan.summary.len() > MAX_FIELDS_BYTES {
        return Err(contract("an action plan's summary is larger than 64 KiB"));
    }
    if let Some(r) = plan
        .requests
        .iter()
        .find(|r| r.headers.len() > MAX_PLAN_HEADERS)
    {
        return Err(ContractError::TooManyPlanHeaders(r.headers.len()).into());
    }
    if plan
        .requests
        .iter()
        .any(|r| wit_request_wire_bytes(r) > MAX_WIRE_HTTP_REQUEST_BYTES)
    {
        return Err(contract("an action plan request exceeds 2 MiB wire limit"));
    }
    Ok(ActionPlan::new(
        plan.summary,
        plan.requests.into_iter().map(request_from_wit).collect(),
    )
    .with_details(plan.details)
    .with_source_version(plan.source_version))
}

fn plan_from_wit_v3(plan: wit_actions_v3::ActionPlanV3) -> Result<ActionPlan, CallError> {
    if !(1..=MAX_PLAN_REQUESTS).contains(&plan.requests.len()) {
        return Err(ContractError::PlanRequests(plan.requests.len()).into());
    }
    if plan.details.len() > MAX_PLAN_DETAILS {
        return Err(ContractError::TooManyPlanDetails(plan.details.len()).into());
    }
    if plan.summary.len() > MAX_FIELDS_BYTES {
        return Err(contract("an action plan's summary is larger than 64 KiB"));
    }
    if let Some(r) = plan
        .requests
        .iter()
        .find(|r| r.headers.len() > MAX_PLAN_HEADERS)
    {
        return Err(ContractError::TooManyPlanHeaders(r.headers.len()).into());
    }
    if plan
        .requests
        .iter()
        .any(|r| wit_v3_request_wire_bytes(r) > MAX_WIRE_HTTP_REQUEST_BYTES)
    {
        return Err(contract("an action plan request exceeds 2 MiB wire limit"));
    }
    Ok(ActionPlan::new(
        plan.summary,
        plan.requests.into_iter().map(request_from_wit_v3).collect(),
    )
    .with_details(plan.details)
    .with_source_version(plan.source_version))
}

/// A plan as the guest reads it, for `complete-action`.
fn plan_to_wit(plan: ActionPlan) -> wit_actions::ActionPlan {
    wit_actions::ActionPlan {
        summary: plan.summary,
        details: plan.details,
        requests: plan.requests.into_iter().map(request_to_wit).collect(),
        source_version: plan.source_version,
    }
}

fn plan_to_wit_v3(plan: ActionPlan) -> wit_actions_v3::ActionPlanV3 {
    wit_actions_v3::ActionPlanV3 {
        summary: plan.summary,
        details: plan.details,
        requests: plan.requests.into_iter().map(request_to_wit_v3).collect(),
        source_version: plan.source_version,
    }
}

fn request_to_wit(req: HttpRequest) -> wit::HttpRequest {
    wit::HttpRequest {
        method: http_method_to_wit(req.method),
        url: req.url,
        headers: req.headers,
        body: req.body,
        auth: req.auth.and_then(|auth| match auth {
            Auth::Bearer { secret } => Some(wit::Auth::Bearer(secret)),
            Auth::Basic {
                user_secret,
                password_secret,
            } => Some(wit::Auth::Basic((user_secret, password_secret))),
            Auth::Header { name, secret } => Some(wit::Auth::Header((name, secret))),
            _ => None,
        }),
    }
}

fn request_to_wit_v3(req: HttpRequest) -> wit_v3::HttpRequestV3 {
    wit_v3::HttpRequestV3 {
        method: http_method_to_wit(req.method),
        url: req.url,
        headers: req.headers,
        body: req.body,
        auth: req.auth.and_then(|auth| match auth {
            Auth::Bearer { secret } => Some(wit_v3::AuthV3::Bearer(secret)),
            Auth::Basic {
                user_secret,
                password_secret,
            } => Some(wit_v3::AuthV3::Basic((user_secret, password_secret))),
            Auth::Header { name, secret } => Some(wit_v3::AuthV3::Header((name, secret))),
            Auth::Headers { headers } => Some(wit_v3::AuthV3::Headers(
                headers
                    .into_iter()
                    .map(|h| wit_v3::HeaderAuth {
                        name: h.name,
                        secret: h.secret,
                    })
                    .collect(),
            )),
            Auth::AwsSigV4 {
                access_key_secret,
                secret_key_secret,
                session_token_secret,
                region,
                service,
            } => Some(wit_v3::AuthV3::AwsSigv4(wit_v3::AwsSigv4Auth {
                access_key_secret,
                secret_key_secret,
                session_token_secret,
                region,
                service,
            })),
            _ => None,
        }),
    }
}

fn action_error_from_wit(err: wit_actions::ActionError) -> PluginError {
    use wit_actions::ActionError as E;
    match err {
        E::Auth(message) => PluginError::Auth { message },
        E::RateLimited((retry_after_secs, message)) => PluginError::RateLimited {
            retry_after_secs,
            message,
        },
        E::Settings(message) => PluginError::Settings { message },
        E::Http(message) => PluginError::Http { message },
        E::Other(message) => PluginError::Other { message },
        E::Refused(message) => PluginError::Refused { message },
        E::Conflict(message) => PluginError::Conflict { message },
    }
}

fn action_error_from_wit_v3(err: wit_actions_v3::ActionErrorV3) -> PluginError {
    use wit_actions_v3::ActionErrorV3 as E;
    match err {
        E::Auth(message) => PluginError::Auth { message },
        E::RateLimited((retry_after_secs, message)) => PluginError::RateLimited {
            retry_after_secs,
            message,
        },
        E::Settings(message) => PluginError::Settings { message },
        E::Http(message) => PluginError::Http { message },
        E::Other(message) => PluginError::Other { message },
        E::Refused(message) => PluginError::Refused { message },
        E::Conflict(message) => PluginError::Conflict { message },
    }
}

#[cfg(test)]
mod tests {
    use chrono::{SecondsFormat, TimeZone};

    use super::*;

    fn wit_item(fields: &str, updated_at: Option<&str>) -> wit::Item {
        wit::Item {
            id: "a".into(),
            title: "A".into(),
            url: None,
            updated_at: updated_at.map(str::to_string),
            version: None,
            fields: fields.into(),
        }
    }

    fn wit_page(upserts: Vec<wit::Item>) -> wit::SyncPage {
        wit::SyncPage {
            upserts,
            deletes: Vec::new(),
            next_cursor: None,
            done: true,
            snapshot_complete: true,
        }
    }

    fn is_contract(result: Result<SyncPage, CallError>) -> bool {
        matches!(result, Err(CallError::Contract { .. }))
    }

    #[test]
    fn times_in_the_guest_adapter_format_are_read_back() {
        // The guest adapter writes `to_rfc3339_opts(AutoSi, true)`.
        let at = Utc.with_ymd_and_hms(2026, 11, 26, 9, 30, 0).unwrap()
            + chrono::Duration::milliseconds(250);
        let text = at.to_rfc3339_opts(SecondsFormat::AutoSi, true);
        let page = page_from_wit(wit_page(vec![wit_item("{\"n\":1}", Some(&text))])).unwrap();
        assert_eq!(page.upserts[0].updated_at, Some(at));
        assert_eq!(page.upserts[0].fields["n"], 1);
    }

    #[test]
    fn fields_that_are_not_json_break_the_contract() {
        assert!(is_contract(page_from_wit(wit_page(vec![wit_item(
            "{", None
        )]))));
    }

    #[test]
    fn a_time_that_is_not_rfc_3339_breaks_the_contract() {
        let item = wit_item("{}", Some("yesterday"));
        assert!(is_contract(page_from_wit(wit_page(vec![item]))));
    }

    #[test]
    fn oversized_pages_are_refused_before_parsing() {
        let many = (0..=MAX_PAGE_ITEMS).map(|_| wit_item("{", None)).collect();
        assert_eq!(
            page_from_wit(wit_page(many)).unwrap_err(),
            CallError::from(ContractError::TooManyUpserts(MAX_PAGE_ITEMS + 1))
        );
        let big = format!("{{\"x\":\"{}\"}}", "y".repeat(MAX_FIELDS_BYTES));
        match page_from_wit(wit_page(vec![wit_item(&big, None)])) {
            Err(CallError::Contract { message }) => {
                assert!(message.contains("64 KiB"), "{message}")
            }
            other => panic!("expected a contract error, got {other:?}"),
        }
    }

    #[test]
    fn every_memory_and_table_draws_on_one_budget() {
        let mut limiter = Limiter { left: 1000 };
        assert!(limiter.memory_growing(0, 600, None).unwrap());
        // A second memory cannot take what the first one used.
        assert!(limiter.memory_growing(0, 600, None).is_err());
        assert!(limiter.memory_growing(0, 300, None).unwrap());
        // 100 bytes left: 12 table elements fit, 13 do not.
        assert!(limiter.table_growing(0, 12, None).unwrap());
        let err = limiter.table_growing(12, 13, None).unwrap_err();
        assert!(err.downcast_ref::<MemoryLimit>().is_some());
        // Past a memory's own maximum, growth fails without a trap.
        assert!(!limiter.memory_growing(0, 10, Some(5)).unwrap());
    }

    #[test]
    fn a_calls_resource_table_is_capped() {
        let state = State::new(&WasmLimits::default(), None);
        assert_eq!(state.table.max_capacity(), MAX_RESOURCES);
        assert_eq!(MAX_RESOURCES, 1024);
        assert_eq!(MAX_RANDOM_BYTES, 1024 * 1024);
    }

    #[test]
    fn traps_map_to_call_errors() {
        let cpu = wasmtime::Error::new(Trap::Interrupt);
        assert_eq!(call_error(&cpu), CallError::Limit { what: "cpu".into() });
        let hostcall = wasmtime::Error::new(Trap::HostcallFuelExhausted);
        assert_eq!(
            call_error(&hostcall),
            CallError::Limit {
                what: "hostcall".into()
            }
        );
        let memory = wasmtime::Error::new(MemoryLimit).context("while growing");
        assert_eq!(
            call_error(&memory),
            CallError::Limit {
                what: "memory".into()
            }
        );
        let unreachable = wasmtime::Error::new(Trap::UnreachableCodeReached);
        assert!(matches!(
            call_error(&unreachable),
            CallError::Crashed { .. }
        ));
    }

    #[test]
    fn the_cpu_budget_is_counted_in_whole_ticks() {
        let ticks = |cpu| {
            WasmLimits {
                cpu,
                ..WasmLimits::default()
            }
            .cpu_ticks()
        };
        assert_eq!(ticks(Duration::from_secs(10)), 100);
        assert_eq!(ticks(Duration::from_millis(450)), 5);
        assert_eq!(ticks(Duration::ZERO), 1);
    }

    fn wit_plan(requests: usize, details: usize, headers: usize) -> wit_actions::ActionPlan {
        let request = wit::HttpRequest {
            method: wit::HttpMethod::Get,
            url: "https://fixture.invalid/".into(),
            headers: vec![("x-fixture".into(), "v".into()); headers],
            body: None,
            auth: None,
        };
        wit_actions::ActionPlan {
            summary: "Read".into(),
            details: vec!["d".into(); details],
            requests: vec![request; requests],
            source_version: None,
        }
    }

    #[test]
    fn a_plans_counts_are_checked_before_it_is_converted() {
        let refused = |plan, err: ContractError| {
            assert_eq!(plan_from_wit(plan).unwrap_err(), CallError::from(err));
        };
        refused(wit_plan(0, 0, 0), ContractError::PlanRequests(0));
        refused(wit_plan(11, 0, 0), ContractError::PlanRequests(11));
        refused(wit_plan(1, 21, 0), ContractError::TooManyPlanDetails(21));
        refused(wit_plan(1, 0, 33), ContractError::TooManyPlanHeaders(33));
        let plan = plan_from_wit(wit_plan(10, 20, 32)).unwrap();
        assert_eq!(plan.requests.len(), 10);
        assert!(plan.validate().is_ok());
    }
}
