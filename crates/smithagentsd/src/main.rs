//! `smithagentsd`: the SmithAgents daemon.
//!
//! Startup: take the instance lock (exit 3 if another daemon holds it), bind
//! the `--listen` address if one was given (exit 4 if it cannot be bound,
//! and the line says [`LISTEN_IN_USE`] when it is in use),
//! open the store, bind 127.0.0.1 on a random port, generate the token (and,
//! with `--listen`, the HTTPS certificate), write the lockfile, then serve
//! on both until idle (never with `--no-idle-exit`), SIGTERM, SIGHUP or
//! ctrl-c. On the way out the lockfile is removed and the process exits 0.
//! `--version` prints the version line and exits 0 before any of that.

use std::collections::BTreeMap;
use std::error::Error;
use std::ffi::{OsStr, OsString};
use std::future::{Future, IntoFuture as _};
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use smithagents_core::daemon::{DaemonInfo, DaemonVersion, TlsEndpoint, LISTEN_IN_USE};
use smithagents_core::sandbox::SandboxKind;
use smithagents_plugin_host::{CommandFinder, CommandOverride, MiseInstaller, WasmEngine};
use smithagents_server::api::{https_router, router, AppState};
use smithagents_server::engine::lookup::{engine_dirs, EngineLookup, DOCKER, DOCKER_BIN_FLAG};
use smithagents_server::engine::{sweep_at_start, ContainerEngine, NO_ENGINE_LOOKUP};
use smithagents_server::events::{DeltaHub, EventBus};
use smithagents_server::feedback::FeedbackService;
use smithagents_server::git;
use smithagents_server::harness::programs::Programs;
use smithagents_server::harness::Harness;
use smithagents_server::intents::{IntentService, IntentServiceConfig};
use smithagents_server::lifecycle::{
    acquire_instance_lock, generate_instance_id, generate_token, remove_lockfile, write_lockfile,
    write_panic_line, IdleMonitor, LockError,
};
use smithagents_server::limits::{LimitsMonitor, SysinfoProbe, SystemClock};
use smithagents_server::monitors::{MonitorEngine, MonitorService};
use smithagents_server::paths::{ensure_private_real_dir, Paths};
use smithagents_server::plugins::{
    builtin_plugins_dir, discover, embedded_first, guard_command_plugin_lookup,
    guard_program_lookup, guard_sandbox_lookup, load_backend, LoadedPlugin, ManagerConfig,
    PluginManager, NO_PROGRAM_LOOKUP,
};
use smithagents_server::plugins::{guard_mise_lookup, mise_install_taken_away, NO_MISE_INSTALL};
use smithagents_server::programs::ProgramService;
use smithagents_server::queue::Scheduler;
use smithagents_server::repo_coord::RepoCoordinator;
use smithagents_server::repo_lock::RepoLocks;
use smithagents_server::sandbox::docker_sandboxes::env::{SbxConfig, SbxEnv};
use smithagents_server::sandbox::docker_sandboxes::DockerSandboxes;
use smithagents_server::sandbox::lookup::sandbox_dirs;
use smithagents_server::sandbox::machine::Machine;
use smithagents_server::sandbox::record::spawn_pruning;
use smithagents_server::sandbox::service::{sweep_sandboxes_at_start, SandboxConfig};
use smithagents_server::sandbox::strands_box::env::BoxConfig;
use smithagents_server::sandbox::strands_box::StrandsBox;
use smithagents_server::sandbox::{SandboxAdapters, SandboxService, NO_SANDBOX_LOOKUP};
use smithagents_server::secrets::SecretsService;
use smithagents_server::service::{AgentService, AgentServiceConfig};
use smithagents_server::sign_ins::sources::DaemonSources;
use smithagents_server::sign_ins::{SignInService, SignInServiceHandle};
use smithagents_server::store::Store;
use smithagents_server::tasks::TaskScope;
use smithagents_server::tls::{
    self, make_server_config, TlsLimits, TlsListener, HANDSHAKE_LIMIT, HEAD_LIMIT, MAX_PER_ADDRESS,
    MAX_TLS_CONNECTIONS,
};
use tokio::net::TcpListener;

mod remote_ops;

const USAGE: &str = "usage: smithagentsd [--home <dir>] [--claude-bin <path>] [--agy-bin <path>] \
                     [--codex-bin <path>] [--work-bin <path>] [--git-bin <path>] [--docker-bin <path>] \
                     [--box-bin <path>] [--sbx-bin <path>] [--idle-timeout-secs <n>] [--no-idle-exit] [--listen <ip>:<port>] [--version]\n\
                     remote subcommands: status, stop, log, tools, start, activate, verify-copy";
/// The flag that gives Strands Box's file: the program finder's override for
/// `box` and the sandbox service's flag for Strands Box are the same.
const BOX_BIN_FLAG: &str = "--box-bin";
/// The flag that gives Docker Sandboxes' file: the program finder's override
/// for `sbx` and the sandbox service's flag for Docker Sandboxes are the same.
const SBX_BIN_FLAG: &str = "--sbx-bin";
const EXIT_USAGE: u8 = 2;
const EXIT_ALREADY_RUNNING: u8 = 3;
/// The `--listen` address could not be bound.
const EXIT_CANNOT_LISTEN: u8 = 4;

const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(600);
/// A running turn with no harness output for this long is shown as quiet.
const QUIET_AFTER: Duration = Duration::from_secs(30);
/// Events kept for clients that reconnect with `since`.
const EVENT_BUFFER: usize = 4096;
/// How long open requests get to finish once shutdown starts.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

#[derive(Debug, PartialEq)]
struct Options {
    /// `None` means `SMITHAGENTS_HOME`, else `~/.smithagents`.
    home: Option<PathBuf>,
    claude_bin: PathBuf,
    /// `--agy-bin`: what the command `agy` is, as `--claude-bin` is for
    /// `claude` ([`program_finder`]). Defaults to the command's own name,
    /// which overrides nothing.
    agy_bin: PathBuf,
    /// `--codex-bin`: what the command `codex` is, as `--claude-bin` is for
    /// `claude` ([`program_finder`]). Defaults to the command's own name,
    /// which overrides nothing.
    codex_bin: PathBuf,
    /// `--work-bin`: what the command `work` is (the built-in command plugin
    /// of workbrokr runs it), as `--claude-bin` is for `claude`
    /// ([`program_finder`]). Defaults to the command's own name, which
    /// overrides nothing.
    work_bin: PathBuf,
    /// The git program; repositories without source control need none.
    git_bin: PathBuf,
    /// `--docker-bin`: what the command `docker` is, as `--claude-bin` is for
    /// `claude` ([`engine_lookup`]). Defaults to the command's own name,
    /// which overrides nothing.
    docker_bin: PathBuf,
    /// `--box-bin`: what the command `box` is (Strands Box's), as
    /// `--claude-bin` is for `claude` ([`program_finder`]). Defaults to the
    /// command's own name, which overrides nothing.
    box_bin: PathBuf,
    /// `--sbx-bin`: what the command `sbx` is (Docker Sandboxes'), as
    /// `--box-bin` is for `box` ([`program_finder`]). Defaults to the
    /// command's own name, which overrides nothing.
    sbx_bin: PathBuf,
    idle_timeout: Duration,
    /// False with `--no-idle-exit`: the daemon then never exits for being
    /// idle, only for a signal.
    idle_exit: bool,
    /// `--listen`: also serve the API over HTTPS on this address.
    listen: Option<SocketAddr>,
}

// One value, made once at the start: the size of `Run` costs nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, PartialEq)]
enum Invocation {
    Run(Options),
    Help,
    /// `--version`: print [`DaemonVersion::line`] and exit.
    Version,
}

/// `--version` anywhere among the arguments wins over everything else,
/// an argument that is not valid included: whatever a wrapper puts before
/// it, a client asking for the version gets the line or nothing.
fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<Invocation, String> {
    let args: Vec<OsString> = args.into_iter().collect();
    if args.iter().any(|arg| arg == "--version") {
        return Ok(Invocation::Version);
    }
    let mut opts = Options {
        home: None,
        claude_bin: PathBuf::from("claude"),
        agy_bin: PathBuf::from("agy"),
        codex_bin: PathBuf::from("codex"),
        work_bin: PathBuf::from("work"),
        git_bin: PathBuf::from("git"),
        docker_bin: PathBuf::from("docker"),
        box_bin: PathBuf::from("box"),
        sbx_bin: PathBuf::from("sbx"),
        idle_timeout: DEFAULT_IDLE_TIMEOUT,
        idle_exit: true,
        listen: None,
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let Some(flag) = arg.to_str() else {
            return Err(format!("unknown argument {arg:?}"));
        };
        match flag {
            "-h" | "--help" => return Ok(Invocation::Help),
            "--home" => opts.home = Some(flag_value(&mut args, flag)?.into()),
            "--claude-bin" => opts.claude_bin = flag_value(&mut args, flag)?.into(),
            "--agy-bin" => opts.agy_bin = flag_value(&mut args, flag)?.into(),
            "--codex-bin" => opts.codex_bin = flag_value(&mut args, flag)?.into(),
            "--work-bin" => opts.work_bin = flag_value(&mut args, flag)?.into(),
            "--git-bin" => opts.git_bin = flag_value(&mut args, flag)?.into(),
            "--docker-bin" => opts.docker_bin = flag_value(&mut args, flag)?.into(),
            BOX_BIN_FLAG => opts.box_bin = flag_value(&mut args, flag)?.into(),
            SBX_BIN_FLAG => opts.sbx_bin = flag_value(&mut args, flag)?.into(),
            "--idle-timeout-secs" => {
                let raw = flag_value(&mut args, flag)?;
                let secs = raw
                    .to_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or_else(|| format!("{flag} expects whole seconds, got {raw:?}"))?;
                opts.idle_timeout = Duration::from_secs(secs);
            }
            "--no-idle-exit" => opts.idle_exit = false,
            "--listen" => {
                let raw = flag_value(&mut args, flag)?;
                let address = raw
                    .to_str()
                    .and_then(|s| s.parse::<SocketAddr>().ok())
                    .ok_or_else(|| format!("{flag} expects <ip>:<port>, got {raw:?}"))?;
                opts.listen = Some(address);
            }
            other => return Err(format!("unknown argument '{other}'")),
        }
    }
    Ok(Invocation::Run(opts))
}

fn flag_value(args: &mut impl Iterator<Item = OsString>, flag: &str) -> Result<OsString, String> {
    match args.next() {
        Some(v) if !v.is_empty() => Ok(v),
        _ => Err(format!("{flag} needs a value")),
    }
}

/// `--home` when given, else `SMITHAGENTS_HOME` or `~/.smithagents`, made
/// absolute so stored worktree paths do not depend on the working directory.
///
/// A home whose path is not UTF-8 is refused: the worktrees under it are
/// stored as text and sent as JSON, in answers and in events, and neither
/// can hold such a path.
fn resolve_paths(home: Option<PathBuf>) -> io::Result<Paths> {
    let home = match home {
        Some(home) => home,
        None => Paths::from_env().home,
    };
    let home = std::path::absolute(home)?;
    if home.to_str().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the home directory must be a UTF-8 path",
        ));
    }
    Ok(Paths { home })
}

fn main() -> ExitCode {
    let raw_args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(code) = remote_ops::try_dispatch(&raw_args) {
        return code;
    }
    let opts = match parse_args(raw_args) {
        Ok(Invocation::Run(opts)) => opts,
        Ok(Invocation::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        // Before logging, the lock or the home: nothing is created or written.
        Ok(Invocation::Version) => {
            println!("{}", DaemonVersion::this_build().line());
            return ExitCode::SUCCESS;
        }
        Err(msg) => {
            eprintln!("smithagentsd: {msg}\n{USAGE}");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    init_logging();
    // Right after logging, before anything can panic: Rust's own hook
    // prints a panic's message to standard error, the daemon's log, and a
    // message can quote a value or the text of secrets.toml.
    std::panic::set_hook(Box::new(|info| {
        let _ = write_panic_line(info, &mut io::stderr().lock());
    }));
    // Before anything runs git. Nothing does at start: where git is not
    // installed, running it can open the system's dialog offering to
    // install it, and a daemon whose repositories are all plain folders needs none.
    git::set_program(opts.git_bin.clone());

    let paths = match resolve_paths(opts.home.clone()) {
        Ok(paths) => paths,
        Err(e) => {
            eprintln!("smithagentsd: could not resolve the home directory: {e}");
            return ExitCode::FAILURE;
        }
    };
    // Held until main returns; the lockfile is removed before that.
    let _instance = match acquire_instance_lock(&paths) {
        Ok(lock) => lock,
        Err(LockError::AlreadyRunning) => {
            eprintln!(
                "smithagentsd: another daemon is already running for {}",
                paths.home.display()
            );
            return ExitCode::from(EXIT_ALREADY_RUNNING);
        }
        Err(e) => {
            eprintln!("smithagentsd: {e}");
            return ExitCode::FAILURE;
        }
    };
    // After the lock, so a second daemon for the home still exits 3; before
    // anything starts, so a taken port leaves nothing behind.
    let https = match opts.listen {
        None => None,
        Some(address) => match std::net::TcpListener::bind(address) {
            Ok(listener) => Some(listener),
            Err(e) => {
                // "In use" has a word of its own, for a client to read: the
                // system's sentence after it is not one to match.
                let in_use = if e.kind() == io::ErrorKind::AddrInUse {
                    format!("{LISTEN_IN_USE}: ")
                } else {
                    String::new()
                };
                eprintln!("smithagentsd: could not listen on {address}: {in_use}{e}");
                return ExitCode::from(EXIT_CANNOT_LISTEN);
            }
        },
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("smithagentsd: could not start the async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(run(&paths, opts, https));
    // Turns still in flight are dropped here, which kills their processes.
    runtime.shutdown_timeout(Duration::from_secs(1));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("smithagentsd stopped: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The model for polish passes: unset or blank means the CLI's default.
fn polish_model_from(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

/// `https` is the `--listen` address, bound.
async fn run(
    paths: &Paths,
    opts: Options,
    https: Option<std::net::TcpListener>,
) -> Result<(), Box<dyn Error>> {
    // Registered before the lockfile exists, so a signal cannot leave it behind.
    let signal = shutdown_signal()?;
    paths.ensure_dirs()?;
    let store = Store::open(&paths.db_path()).await?;
    // Turns recorded as running belonged to a previous process and died with it.
    let stale = store.mark_stale_running_agents_dead().await?;
    tracing::info!(
        count = stale,
        "marked agents left working or quiet by a previous daemon as dead"
    );
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let port = listener.local_addr()?.port();
    let token = generate_token()?;
    let instance_id = generate_instance_id()?;
    // The certificate is made here, at each start, and kept in memory only.
    let (https, tls) = match https {
        Some(listener) => {
            listener.set_nonblocking(true)?;
            let listener = TcpListener::from_std(listener)?;
            let address = listener.local_addr()?;
            let (config, fingerprint) = make_server_config()?;
            let limits = TlsLimits {
                handshake: HANDSHAKE_LIMIT,
                head: HEAD_LIMIT,
                max_open: MAX_TLS_CONNECTIONS,
                max_per_address: MAX_PER_ADDRESS,
            };
            let endpoint = TlsEndpoint {
                port: address.port(),
                fingerprint,
            };
            let listener = TlsListener::new(listener, config, limits);
            (Some((listener, address)), Some(endpoint))
        }
        None => (None, None),
    };

    let tasks = TaskScope::new();
    // Records a sandbox tool kept are pruned now and once a day.
    spawn_pruning(store.clone(), &tasks);
    let bus = EventBus::new(EVENT_BUFFER);
    let deltas = DeltaHub::new();
    let repo_coord = RepoCoordinator::new(store.clone(), paths.clone());
    // A clone a stopped daemon left mid-way leaves only its empty template folders.
    repo_coord.remove_clone_templates().await;
    let (kicker, sched_rx) = Scheduler::channel();
    let no_lookup = std::env::var_os(NO_PROGRAM_LOOKUP);
    if let Some(line) = guard_notice(no_lookup.as_deref()) {
        tracing::info!("{line}");
    }
    let no_engine_lookup = std::env::var_os(NO_ENGINE_LOOKUP);
    if let Some(line) = engine_guard_notice(no_engine_lookup.as_deref()) {
        tracing::info!("{line}");
    }
    let no_sandbox_lookup = std::env::var_os(NO_SANDBOX_LOOKUP);
    if let Some(line) = sandbox_guard_notice(no_sandbox_lookup.as_deref()) {
        tracing::info!("{line}");
    }
    let commands = program_finder(&opts, no_lookup.as_deref(), no_sandbox_lookup.as_deref());
    // Read once, for both: under the switch the daemon installs no mise and
    // looks none of this computer's up.
    let no_mise_install = std::env::var_os(NO_MISE_INSTALL);
    if let Some(line) = mise_notice(no_mise_install.as_deref()) {
        tracing::info!("{line}");
    }
    let commands = guard_mise_lookup(commands, no_mise_install.as_deref());
    let mise = mise_installer(no_mise_install, std::env::var_os("HOME"));
    // Strands Box's and Docker Sandboxes' adapters: their plugins are honoured
    // and the programs status lists the tools. The daemon never installs,
    // updates or configures `box` or `sbx`.
    let sandbox_adapters = SandboxAdapters::default()
        .with(SandboxKind::StrandsBox, Arc::new(strands_box(paths)))
        .with(
            SandboxKind::DockerSandboxes,
            Arc::new(docker_sandboxes(paths, repo_coord.git_locks())),
        );
    let (plugins, secrets) =
        start_plugins(paths, &store, &bus, commands, mise, &sandbox_adapters).await?;
    let engine = ContainerEngine::new(
        engine_lookup(&opts, no_engine_lookup.as_deref()),
        store.clone(),
    );
    let sandboxes = sandbox_service(
        &opts,
        sandbox_adapters,
        no_sandbox_lookup.as_deref(),
        &plugins,
        &store,
    );
    // Cloned before `with_sandboxes` takes the service.
    let sweeping_sandboxes = sandboxes.clone();
    let program_service = ProgramService::new(plugins.clone())
        .with_engine(engine.clone())
        .with_sandboxes(sandboxes)
        .with_holds(store.clone(), Arc::new(SystemClock))
        .await?;
    // After `mark_stale_running_agents_dead`: a crash's agents are open
    // `Dead` rows by now. Every container path waits behind the gate until
    // the sweep is done; it runs only when the engine is wanted.
    let sweep_gate = engine.begin_sweep();
    tasks.spawn(sweep_at_start(
        engine.clone(),
        store.clone(),
        paths.home.clone(),
        sweep_gate,
    ));
    // The same for each sandbox tool: what closed agents and earlier turns
    // left is cleaned before anything is prepared. A tool whose file the
    // lookup does not find is not run.
    let sandbox_gate = sweeping_sandboxes.begin_sweep();
    tasks.spawn(sweep_sandboxes_at_start(
        sweeping_sandboxes,
        store.clone(),
        sandbox_gate,
    ));
    let held_programs = program_service.clone();
    let program_handle = program_service.start(bus.clone(), tasks.child_token());
    let (sign_ins, sign_in_handle) = start_sign_ins(
        &store,
        &secrets,
        &plugins,
        &program_service,
        paths,
        &bus,
        &tasks,
    );
    let (monitors, monitor_engine) = start_monitors(&store, &bus, &plugins, &tasks);
    let programs = Programs::new(program_service.clone(), tasks.clone());
    let harness: Arc<dyn Harness> = Arc::new(programs);
    // Connected before anything can run a turn: a turn reads the monitor
    // once, at its start, and one started earlier would record nothing.
    let limits = LimitsMonitor::new(
        store.clone(),
        bus.clone(),
        paths.home.clone(),
        Arc::new(SysinfoProbe::new()),
        Arc::new(SystemClock),
        Some(kicker.clone()),
    );
    // The gate answers from the last sample and never waits for one, and
    // before the first a memory or disk floor holds nothing: while a limit is
    // on, the scheduler's first pass is judged on this one (a disk read is
    // given up on after its timeout, so it ends). With every limit off none
    // is waited for; the sampler takes the first at once.
    limits.sample_at_start().await;
    let service = AgentService::new(AgentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        deltas: deltas.clone(),
        harness: harness.clone(),
        paths: paths.clone(),
        quiet_after: QUIET_AFTER,
        tasks: tasks.clone(),
        repo_coord: repo_coord.clone(),
        limits: Some(limits.clone()),
        programs: Some(program_service.clone()),
        // The sign-in service answers for the secrets service: it adds the
        // program's own sign-in folder and holds an assignment that is gone.
        // The secrets service stays in `AppState` for its own routes.
        agent_env: Some(Arc::new(sign_ins.clone())),
    });
    let intents = IntentService::new(IntentServiceConfig {
        store: store.clone(),
        bus: bus.clone(),
        harness,
        agents: service.clone(),
        paths: paths.clone(),
        kicker: Some(kicker),
        tasks: tasks.clone(),
    })
    .with_polish_model(polish_model_from(
        std::env::var("SMITHAGENTS_POLISH_MODEL").ok(),
    ));
    // Polish passes that were running when the last daemon died are marked
    // failed, so the user can retry them. Must precede the scheduler.
    let recovered = intents.recover().await?;
    tracing::info!(count = recovered, "recovered intents left polishing");
    // Runs a first pass at once, so queued intents whose dependencies
    // resolved while the daemon was down start now.
    let scheduler = Scheduler::spawn(
        sched_rx,
        intents.clone(),
        service.clone(),
        store.clone(),
        bus.clone(),
    );
    let sampler = limits.spawn_sampler();
    let ws_clients = Arc::new(AtomicUsize::new(0));
    let feedback = FeedbackService::new(
        store.clone(),
        intents.clone(),
        service.clone(),
        repo_coord,
        plugins.clone(),
        paths.clone(),
        tasks.clone(),
    );
    // Uploads and worktrees of submissions a previous daemon did not finish.
    // Only one daemon runs per home, and none is served yet.
    feedback.remove_leftovers().await;
    let state = AppState {
        service: service.clone(),
        intents,
        feedback,
        bus,
        deltas,
        store: store.clone(),
        plugins: plugins.clone(),
        secrets,
        limits: Some(limits.clone()),
        programs: Some(program_service),
        sign_ins: Some(sign_ins.clone()),
        monitors: Some(monitors.clone()),
        tasks: tasks.clone(),
        token: Arc::from(token.as_str()),
        instance_id: Arc::from(instance_id.as_str()),
        ws_clients: Arc::clone(&ws_clients),
        started_at: Instant::now(),
    };
    let info = DaemonInfo {
        pid: std::process::id(),
        port,
        token: token.into(),
        version: smithagents_core::VERSION.to_owned(),
        tls,
    };
    write_lockfile(paths, &info)?;
    tracing::info!(
        pid = info.pid,
        port,
        version = %info.version,
        home = %paths.home.display(),
        "listening on 127.0.0.1"
    );
    // The address, never the fingerprint.
    if let Some((_, address)) = &https {
        tracing::info!(%address, "listening for HTTPS");
    }

    // A submission whose client went away still runs: the daemon stopping
    // under it would leave a commit without its record. An intent a limit
    // holds waits for the hold to end, often by the clock alone: a daemon
    // that went away would start it only when next started. An install, of
    // up to 30 minutes, asked for by a script with no app connected, would
    // be dropped in its middle.
    let running_submissions = state.feedback.clone();
    // An approved action run is carried out whether a client waits or not.
    let running_actions = plugins.clone();
    let installs = plugins.clone();
    let active_tasks = tasks.clone();
    let scheduler_passing = scheduler.busy_flag();
    // A monitor that is on keeps the daemon up: it never needs a client open.
    let watching = monitors;
    let idle = opts.idle_exit.then(|| {
        IdleMonitor::new(opts.idle_timeout, ws_clients, move || {
            watching.watching()
                + service.running_agent_count()
                + running_submissions.running_submissions()
                + limits.waiting()
                + held_programs.waiting()
                + running_actions.busy_runs()
                + usize::from(installs.installing())
                + usize::from(scheduler_passing.load(Ordering::Acquire))
                + active_tasks.active_count()
        })
    });
    // With `--no-idle-exit` only a signal stops the daemon.
    let stop = async move {
        match idle {
            Some(idle) => tokio::select! {
                () = idle.wait_idle_exit() => tracing::info!("idle, shutting down"),
                name = signal => tracing::info!("received {name}, shutting down"),
            },
            None => {
                let name = signal.await;
                tracing::info!("received {name}, shutting down");
            }
        }
    };
    let https = https.map(|(listener, _)| listener);
    let served = serve(listener, https, state, stop).await;
    // Cancel active turns, polish jobs, and detached service calls, then wait up to SHUTDOWN_GRACE.
    tasks.shutdown(SHUTDOWN_GRACE).await;
    // A turn whose task ended too late to remove its container leaves none.
    let removed = engine.remove_in_flight().await;
    if removed > 0 {
        tracing::info!(count = removed, "removed containers left running at stop");
    }
    program_handle.shutdown().await;
    monitor_engine.shutdown().await;
    // A check in flight is dropped and its process group killed; none is
    // waited for, and none outlives the store.
    sign_in_handle.shutdown().await;
    // No sample wakes the scheduler once it has stopped; a sample in
    // progress is cut short, a disk read that hangs left to its thread.
    sampler.shutdown().await;
    // Let a pass in progress finish before the runtime goes away.
    scheduler.shutdown().await;
    plugins.shutdown().await;
    store.close().await;
    remove_lockfile(paths);
    Ok(served?)
}

/// Builds the sign-in service over the daemon's own parts and starts it:
/// its checks of Claude Code at the start, on the interval and after a
/// change. It runs on a tracker of its own, never on `tasks`, so a check
/// never keeps the daemon from its idle exit; its token is a child of the
/// daemon's, so a stopping daemon waits for no check. Nothing here delays
/// readiness: the start's checks run in the service's own tasks.
fn start_sign_ins(
    store: &Store,
    secrets: &SecretsService,
    plugins: &PluginManager,
    programs: &ProgramService,
    paths: &Paths,
    bus: &EventBus,
    tasks: &TaskScope,
) -> (SignInService, SignInServiceHandle) {
    let sources = DaemonSources::new(
        store.clone(),
        secrets.clone(),
        plugins.clone(),
        programs.clone(),
        paths.home.clone(),
    );
    let service = SignInService::new(Arc::new(sources), bus, tasks.child_token());
    let handle = service.start(bus);
    (service, handle)
}

/// `CommandFinder::default()` with the overrides the six flags make:
/// `--claude-bin` for `claude`, `--agy-bin` for `agy`, `--codex-bin` for
/// `codex`, `--work-bin` for `work`, `--box-bin` for `box` and `--sbx-bin` for
/// `sbx`. When `no_lookup`, the value of SMITHAGENTS_NO_PROGRAM_LOOKUP, is
/// exactly `1`, each of the three agent programs that no flag overrides is
/// never looked up ([`guard_program_lookup`]), and `work` likewise, silently
/// ([`guard_command_plugin_lookup`]). When `no_sandbox_lookup`, the value of
/// SMITHAGENTS_NO_SANDBOX_LOOKUP, is exactly `1`, `box` and `sbx` are never
/// looked up either ([`guard_sandbox_lookup`], which keeps an overridden
/// command): under the guard each is looked up only where its flag
/// (`--box-bin`, `--sbx-bin`) names it.
fn program_finder(
    opts: &Options,
    no_lookup: Option<&OsStr>,
    no_sandbox_lookup: Option<&OsStr>,
) -> CommandFinder {
    let finder = [
        ("--claude-bin", &opts.claude_bin, "claude"),
        ("--agy-bin", &opts.agy_bin, "agy"),
        ("--codex-bin", &opts.codex_bin, "codex"),
        ("--work-bin", &opts.work_bin, "work"),
        (BOX_BIN_FLAG, &opts.box_bin, "box"),
        (SBX_BIN_FLAG, &opts.sbx_bin, "sbx"),
    ]
    .into_iter()
    .fold(
        CommandFinder::default(),
        |finder, (flag, value, command)| match CommandOverride::from_flag(flag, value, command) {
            Some(over) => finder.with_override(command, over),
            None => finder,
        },
    );
    guard_sandbox_lookup(
        guard_command_plugin_lookup(guard_program_lookup(finder, no_lookup), no_lookup),
        no_sandbox_lookup,
    )
}

/// What a daemon under the program guard logs once, at `info`, when it
/// starts: the variable and what follows from it, and no path.
const GUARD_NOTICE: &str = "SMITHAGENTS_NO_PROGRAM_LOOKUP is 1: claude, agy and codex are found \
                            only where --claude-bin, --agy-bin and --codex-bin give them, and \
                            with no --claude-bin agents do not run";

/// [`GUARD_NOTICE`] when `no_lookup`, the value of
/// SMITHAGENTS_NO_PROGRAM_LOOKUP, is exactly `1`; else nothing is logged.
fn guard_notice(no_lookup: Option<&OsStr>) -> Option<&'static str> {
    (no_lookup == Some(OsStr::new("1"))).then_some(GUARD_NOTICE)
}

/// The container engine's lookup: `--docker-bin` (an override), else the
/// engine's folders from the daemon's `PATH` and `HOME`; when `no_lookup`, the
/// value of SMITHAGENTS_NO_ENGINE_LOOKUP, is exactly `1`, the flag only.
fn engine_lookup(opts: &Options, no_lookup: Option<&OsStr>) -> EngineLookup {
    let path = std::env::var_os("PATH").filter(|value| !value.is_empty());
    let home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    EngineLookup::new(
        engine_dirs(path.as_deref(), home.as_deref()),
        CommandOverride::from_flag(DOCKER_BIN_FLAG, &opts.docker_bin, DOCKER),
        no_lookup == Some(OsStr::new("1")),
    )
}

/// What a daemon under the engine guard logs once, at `info`, when it
/// starts: the variable and what follows from it, and no path.
const ENGINE_GUARD_NOTICE: &str = "SMITHAGENTS_NO_ENGINE_LOOKUP is 1: docker is found only where \
                                   --docker-bin gives it, and with no --docker-bin containers \
                                   do not run";

/// [`ENGINE_GUARD_NOTICE`] when `no_lookup`, the value of
/// SMITHAGENTS_NO_ENGINE_LOOKUP, is exactly `1`; else nothing is logged.
fn engine_guard_notice(no_lookup: Option<&OsStr>) -> Option<&'static str> {
    (no_lookup == Some(OsStr::new("1"))).then_some(ENGINE_GUARD_NOTICE)
}

/// What a daemon under the sandbox guard logs once, at `info`, when it
/// starts: the variable and what follows from it, and no path.
const SANDBOX_GUARD_NOTICE: &str = "SMITHAGENTS_NO_SANDBOX_LOOKUP is 1: box and sbx are found \
                                    only where a flag gives them, and with no flag sandboxes \
                                    do not run";

/// [`SANDBOX_GUARD_NOTICE`] when `no_lookup`, the value of
/// SMITHAGENTS_NO_SANDBOX_LOOKUP, is exactly `1`; else nothing is logged.
fn sandbox_guard_notice(no_lookup: Option<&OsStr>) -> Option<&'static str> {
    (no_lookup == Some(OsStr::new("1"))).then_some(SANDBOX_GUARD_NOTICE)
}

/// The override each sandbox tool's flag makes: `--box-bin` for Strands Box
/// and `--sbx-bin` for Docker Sandboxes, the same ones [`program_finder`]
/// makes for `box` and `sbx`. A flag left at the command's own name overrides
/// nothing.
fn sandbox_flags(opts: &Options) -> BTreeMap<SandboxKind, CommandOverride> {
    [
        (SandboxKind::StrandsBox, BOX_BIN_FLAG, &opts.box_bin, "box"),
        (
            SandboxKind::DockerSandboxes,
            SBX_BIN_FLAG,
            &opts.sbx_bin,
            "sbx",
        ),
    ]
    .into_iter()
    .filter_map(|(kind, flag, value, command)| {
        CommandOverride::from_flag(flag, value, command).map(|over| (kind, over))
    })
    .collect()
}

/// The adapter of Strands Box, over the daemon's home and the few variables
/// of its environment that box is given ([`BoxConfig::reads`]). The daemon
/// only runs the file the sandbox service's lookup finds: it never installs
/// `box`, never changes its settings and never gives it another variable.
fn strands_box(paths: &Paths) -> StrandsBox {
    StrandsBox::new(BoxConfig {
        home: paths.home.clone(),
        user_home: user_home(std::env::var_os("HOME")),
        env: std::env::vars_os()
            .filter(|(name, _)| BoxConfig::reads(name))
            .collect(),
    })
}

/// The adapter of Docker Sandboxes, over the daemon's home and the few
/// variables of its environment that sbx is given ([`SbxEnv::reads`]; on
/// Linux three more than elsewhere), with the machine's own probe for the size
/// of a sandbox and its CPU count, read now. The daemon only runs the file
/// the sandbox service's lookup finds: it never installs, updates or
/// configures `sbx`, never changes its settings and never gives it another
/// variable. `locks` are the repository coordinator's, so that a sandbox's
/// writes to a repository wait for the daemon's own.
fn docker_sandboxes(paths: &Paths, locks: RepoLocks) -> DockerSandboxes {
    let snapshot = std::env::vars_os().filter(|(name, _)| SbxEnv::reads(name));
    DockerSandboxes::new(
        SbxConfig::new(
            paths.clone(),
            SbxEnv::from_snapshot(snapshot, cfg!(target_os = "linux")),
            Arc::new(SysinfoProbe::new()),
            std::thread::available_parallelism()
                .ok()
                .map(NonZeroUsize::get),
        ),
        locks,
    )
}

/// The sandbox service over `adapters` and the plugins' honoured isolation
/// providers: the tools are looked up in the daemon's `PATH`, the usual
/// places and the home's `.local/bin`, and, when `no_lookup`, the value of
/// SMITHAGENTS_NO_SANDBOX_LOOKUP, is exactly `1`, nowhere but where a flag
/// gives the tool's file ([`sandbox_flags`]).
fn sandbox_service(
    opts: &Options,
    adapters: SandboxAdapters,
    no_lookup: Option<&OsStr>,
    plugins: &PluginManager,
    store: &Store,
) -> SandboxService {
    let path = std::env::var_os("PATH").filter(|value| !value.is_empty());
    let home = user_home(std::env::var_os("HOME"));
    SandboxService::new(
        SandboxConfig {
            adapters,
            dirs: sandbox_dirs(path.as_deref(), home.as_deref()),
            flags: sandbox_flags(opts),
            guarded: no_lookup == Some(OsStr::new("1")),
            machine: Machine::here(),
            home,
        },
        plugins.clone(),
        store.clone(),
    )
}

/// What a daemon under [`NO_MISE_INSTALL`] logs once, at `info`, when it
/// starts: the variable and what follows from it.
const MISE_NOTICE: &str =
    "SMITHAGENTS_NO_MISE_INSTALL is 1: mise is neither looked up nor installed";

/// [`MISE_NOTICE`] when `no_install`, the value of [`NO_MISE_INSTALL`], is
/// exactly `1`; else nothing is logged.
fn mise_notice(no_install: Option<&OsStr>) -> Option<&'static str> {
    mise_install_taken_away(no_install).then_some(MISE_NOTICE)
}

/// The home of the user the daemon runs as: `HOME`, when it is set, not
/// empty and absolute.
fn user_home(home: Option<OsString>) -> Option<PathBuf> {
    home.map(PathBuf::from).filter(|home| home.is_absolute())
}

/// `MiseInstaller::none()` when `no_install`, the value of
/// [`NO_MISE_INSTALL`], is exactly `1` (its finder is then guarded too:
/// [`guard_mise_lookup`]); else `MiseInstaller::published(user_home(home))`.
fn mise_installer(no_install: Option<OsString>, home: Option<OsString>) -> MiseInstaller {
    if mise_install_taken_away(no_install.as_deref()) {
        return MiseInstaller::none();
    }
    MiseInstaller::published(user_home(home))
}

/// The monitors over `plugins`, and their engine started under `tasks`.
fn start_monitors(
    store: &Store,
    bus: &EventBus,
    plugins: &PluginManager,
    tasks: &TaskScope,
) -> (MonitorService, MonitorEngine) {
    let monitors = MonitorService::new(store.clone(), bus.clone(), Arc::new(plugins.clone()));
    let engine = monitors.start(tasks.child_token());
    (monitors, engine)
}

/// Finds the plugins, builds a runtime for each and starts the manager with
/// the secrets service, made from the same plugins. The plugins compiled
/// into the daemon come first ([`embedded_first`]): discovery already
/// refuses a directory with one of their ids, and the manager and the
/// service keep the first of two equal ids anyway. A plugin that cannot load
/// stays listed with its failure; one that is rejected is only logged. Logs
/// name directories and fixed reasons, never a manifest's text or a setting.
/// `secrets.toml` is not read here. `commands` finds every plugin's commands,
/// with the flags' overrides ([`program_finder`]). `mise` is what an install
/// installs when `commands` finds no mise ([`mise_installer`]): the
/// published release for the daemon's own home, or none.
async fn start_plugins(
    paths: &Paths,
    store: &Store,
    bus: &EventBus,
    commands: CommandFinder,
    mise: MiseInstaller,
    sandbox_adapters: &SandboxAdapters,
) -> Result<(PluginManager, SecretsService), Box<dyn Error>> {
    let (found, rejected) = discover(builtin_plugins_dir().as_deref(), &paths.plugins_dir());
    for r in &rejected {
        tracing::warn!(dir = %r.dir.display(), reason = %r.reason, "plugin rejected");
    }
    let engine = start_wasm_engine(paths);
    let mut discovered = Vec::with_capacity(found.len());
    for d in &found {
        // Without an engine only wasm plugins fail (inside `load_backend`).
        let backend = load_backend(d, engine.as_deref())
            .await
            .map_err(|e| e.to_string());
        if let Err(message) = &backend {
            tracing::warn!(plugin = %d.manifest().id(), %message, "plugin failed to load");
        }
        discovered.push(LoadedPlugin {
            manifest: d.manifest().clone(),
            origin: d.origin(),
            backend,
            icons: d.icons().to_vec(),
            notes: d.notes().to_vec(),
        });
    }
    let plugins = embedded_first(discovered);
    // Of the same plugins, with the manager's own finder, so the two agree
    // on what a plugin declares and whether its command is installed. It
    // reads and runs nothing until a secret is asked for.
    let commands = commands.with_mise_home(paths.home.clone());
    let cfg = ManagerConfig {
        commands,
        home: Some(paths.home.clone()),
        mise,
        isolation_adapters: sandbox_adapters.words(),
        ..ManagerConfig::default()
    };
    let finder = cfg.commands.clone();
    let bus_for_secrets = bus.clone();
    let paths_for_secrets = paths.clone();
    tracing::info!(count = plugins.len(), "plugins found");
    let (manager, secrets) = PluginManager::start_with_secrets(
        store.clone(),
        bus.clone(),
        plugins,
        cfg,
        |view, plugins| {
            let svc = SecretsService::new(
                &paths_for_secrets,
                plugins,
                finder,
                bus_for_secrets,
                Some(view),
            );
            (Arc::new(svc.clone()), svc)
        },
    )
    .await?;
    Ok((manager, secrets))
}

/// One engine for every wasm plugin, caching compiled code in a directory
/// only this user can write (it holds native code). Without a safe cache
/// directory the engine runs uncached; `None` if it cannot start at all.
fn start_wasm_engine(paths: &Paths) -> Option<Arc<WasmEngine>> {
    let cache = paths.wasm_cache_dir();
    let cache = match ensure_private_real_dir(&cache) {
        Ok(()) => Some(cache),
        Err(e) => {
            tracing::warn!(dir = %cache.display(), "running without a compile cache: {e}");
            None
        }
    };
    match WasmEngine::new(cache.as_deref()) {
        Ok(engine) => Some(Arc::new(engine)),
        Err(e) if cache.is_some() => {
            tracing::warn!("the compile cache could not be used ({e}); running without it");
            WasmEngine::new(None).ok().map(Arc::new)
        }
        Err(e) => {
            tracing::error!(
                "the WebAssembly engine could not start ({e}); WebAssembly plugins will show LoadFailed"
            );
            None
        }
    }
}

/// Serves the API on `listener` ([`router`]) and, with `--listen`, on
/// `https` ([`https_router`], with the HTTPS listener's own limits, see
/// [`tls::serve`]), until `stop` resolves; then lets open requests on both
/// finish for at most [`SHUTDOWN_GRACE`].
async fn serve(
    listener: TcpListener,
    https: Option<TlsListener>,
    state: AppState,
    stop: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    // One stop for both: each server ends its graceful shutdown on the same
    // channel, which closes when `stop` resolves.
    let (stopping_tx, stopping_rx) = tokio::sync::watch::channel(());
    let stopped = |mut stopping: tokio::sync::watch::Receiver<()>| async move {
        let _ = stopping.changed().await;
    };
    let https = https.map(|listener| {
        let token = Arc::clone(&state.token);
        tls::serve(
            listener,
            https_router(state.clone()),
            token,
            stopped(stopping_rx.clone()),
        )
    });
    let plain = axum::serve(listener, router(state))
        .with_graceful_shutdown(stopped(stopping_rx))
        .into_future();
    let served = async move {
        match https {
            Some(https) => tokio::join!(plain, https).0,
            None => plain.await,
        }
    };
    let grace_expired = async move {
        stop.await;
        drop(stopping_tx);
        tokio::time::sleep(SHUTDOWN_GRACE).await;
    };
    tokio::select! {
        served = served => served,
        () = grace_expired => {
            tracing::warn!("requests still open {SHUTDOWN_GRACE:?} after shutdown began; closing them");
            Ok(())
        }
    }
}

/// Logs go to stderr. Never log the token, and never add request tracing:
/// `/v1/events` accepts the token in its query string.
///
/// The subscriber is set with `set_global_default`, never with `init()`:
/// `init()` also forwards the `log` crate's records whenever
/// tracing-subscriber's `tracing-log` feature is on (any dependency can turn
/// it on), and the WebSocket library logs handshakes through `log`.
fn init_logging() {
    let subscriber = tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .with_max_level(tracing::Level::INFO)
        .finish();
    tracing::subscriber::set_global_default(subscriber)
        .expect("logging is set up once, before anything else");
}

/// Resolves with the signal's name on SIGTERM, SIGINT (ctrl-c) or SIGHUP
/// (the terminal it was started from closed). An agent's claude leads a
/// process group of its own and so does not get the terminal's signals
/// itself: the daemon must stop in order, which stops its agents.
#[cfg(unix)]
fn shutdown_signal() -> io::Result<impl Future<Output = &'static str> + Send + 'static> {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut hangup = signal(SignalKind::hangup())?;
    Ok(async move {
        tokio::select! {
            _ = term.recv() => "SIGTERM",
            _ = interrupt.recv() => "SIGINT",
            _ = hangup.recv() => "SIGHUP",
        }
    })
}

/// Resolves with the signal's name on ctrl-c.
#[cfg(not(unix))]
fn shutdown_signal() -> io::Result<impl Future<Output = &'static str> + Send + 'static> {
    Ok(async {
        match tokio::signal::ctrl_c().await {
            Ok(()) => "ctrl-c",
            // Without a working handler, never resolve rather than shut down.
            Err(_) => std::future::pending().await,
        }
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn logging_does_not_forward_the_log_crate() {
        // The WebSocket library logs handshakes through `log`; whatever
        // features tracing-subscriber was built with, none of it may reach
        // the daemon's log. (That this build has the feature that would
        // carry it is checked in tests/log_bridge_canary.rs.)
        super::init_logging();
        assert_eq!(log::max_level(), log::LevelFilter::Off);
    }

    use super::*;

    fn parse(args: &[&str]) -> Result<Invocation, String> {
        parse_args(args.iter().map(OsString::from))
    }

    #[cfg(unix)]
    #[test]
    fn a_home_that_is_not_utf8_is_refused() {
        use std::os::unix::ffi::OsStringExt;

        let home = PathBuf::from(OsString::from_vec(b"/srv/home-\xff".to_vec()));
        let err = resolve_paths(Some(home)).expect_err("the path is not UTF-8");
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(err.to_string(), "the home directory must be a UTF-8 path");
    }

    #[test]
    fn defaults_without_flags() {
        assert_eq!(
            parse(&[]),
            Ok(Invocation::Run(Options {
                home: None,
                claude_bin: PathBuf::from("claude"),
                agy_bin: PathBuf::from("agy"),
                codex_bin: PathBuf::from("codex"),
                work_bin: PathBuf::from("work"),
                git_bin: PathBuf::from("git"),
                docker_bin: PathBuf::from("docker"),
                box_bin: PathBuf::from("box"),
                sbx_bin: PathBuf::from("sbx"),
                idle_timeout: Duration::from_secs(600),
                idle_exit: true,
                listen: None,
            }))
        );
    }

    #[test]
    fn all_flags() {
        assert_eq!(
            parse(&[
                "--idle-timeout-secs",
                "5",
                "--home",
                "/h",
                "--claude-bin",
                "/bin/fake",
                "--git-bin",
                "/opt/git/bin/git",
                "--agy-bin",
                "/opt/agy/bin/agy",
                "--codex-bin",
                "codex-dev",
                "--work-bin",
                "/opt/work/bin/work",
                "--docker-bin",
                "/opt/docker/bin/docker",
                "--box-bin",
                "/opt/box/bin/box",
                "--sbx-bin",
                "/opt/sbx/bin/sbx"
            ]),
            Ok(Invocation::Run(Options {
                home: Some(PathBuf::from("/h")),
                claude_bin: PathBuf::from("/bin/fake"),
                agy_bin: PathBuf::from("/opt/agy/bin/agy"),
                codex_bin: PathBuf::from("codex-dev"),
                work_bin: PathBuf::from("/opt/work/bin/work"),
                git_bin: PathBuf::from("/opt/git/bin/git"),
                docker_bin: PathBuf::from("/opt/docker/bin/docker"),
                box_bin: PathBuf::from("/opt/box/bin/box"),
                sbx_bin: PathBuf::from("/opt/sbx/bin/sbx"),
                idle_timeout: Duration::from_secs(5),
                idle_exit: true,
                listen: None,
            }))
        );
        assert_eq!(parse(&["--help"]), Ok(Invocation::Help));
    }

    #[test]
    fn version_and_no_idle_exit_are_flags() {
        assert_eq!(parse(&["--version"]), Ok(Invocation::Version));
        assert_eq!(
            parse(&["--claude-bin", "/bin/fake", "--version"]),
            Ok(Invocation::Version)
        );
        // Anywhere among the arguments, whatever else is there.
        assert_eq!(
            parse(&["--version", "--home", "/h", "--help"]),
            Ok(Invocation::Version)
        );
        assert_eq!(parse(&["--bogus", "--version"]), Ok(Invocation::Version));
        let Ok(Invocation::Run(opts)) = parse(&["--no-idle-exit"]) else {
            panic!("--no-idle-exit is a flag of its own")
        };
        assert!(!opts.idle_exit);
        let Ok(Invocation::Run(opts)) = parse(&["--idle-timeout-secs", "1", "--no-idle-exit"])
        else {
            panic!("--no-idle-exit goes with an idle timeout")
        };
        assert_eq!(
            (opts.idle_timeout, opts.idle_exit),
            (Duration::from_secs(1), false)
        );
        assert!(USAGE.contains("[--no-idle-exit]") && USAGE.contains("[--version]"));
    }

    #[test]
    fn listen_takes_an_ip_and_a_port() {
        for (value, expected) in [
            ("127.0.0.1:7443", "127.0.0.1:7443"),
            ("127.0.0.1:0", "127.0.0.1:0"),
            ("[::1]:7443", "[::1]:7443"),
        ] {
            let Ok(Invocation::Run(opts)) = parse(&["--listen", value]) else {
                panic!("{value} is an address")
            };
            assert_eq!(opts.listen, Some(expected.parse().unwrap()), "{value}");
        }
        assert!(USAGE.contains("[--listen <ip>:<port>]"));
    }

    #[test]
    fn polish_model_env_value() {
        assert_eq!(polish_model_from(None), None);
        assert_eq!(polish_model_from(Some(String::new())), None);
        assert_eq!(polish_model_from(Some("  ".into())), None);
        assert_eq!(
            polish_model_from(Some(" haiku ".into())),
            Some("haiku".into())
        );
    }

    #[test]
    fn relative_home_is_made_absolute() {
        let paths = resolve_paths(Some(PathBuf::from("rel-home"))).unwrap();
        assert!(paths.home.is_absolute(), "{}", paths.home.display());
        assert_eq!(
            paths.home,
            std::env::current_dir().unwrap().join("rel-home")
        );
        let abs = std::env::temp_dir().join("abs-home");
        assert_eq!(resolve_paths(Some(abs.clone())).unwrap().home, abs);
    }

    #[test]
    fn bad_arguments_are_rejected() {
        for (args, expected) in [
            (&["--bogus"][..], "unknown argument '--bogus'"),
            (&["extra"][..], "unknown argument 'extra'"),
            (&["--home"][..], "--home needs a value"),
            (&["--claude-bin", ""][..], "--claude-bin needs a value"),
            (&["--git-bin"][..], "--git-bin needs a value"),
            (&["--agy-bin"][..], "--agy-bin needs a value"),
            (&["--codex-bin", ""][..], "--codex-bin needs a value"),
            (&["--work-bin"][..], "--work-bin needs a value"),
            (&["--docker-bin"][..], "--docker-bin needs a value"),
            (&["--idle-timeout-secs", "-1"][..], "expects whole seconds"),
            (&["--idle-timeout-secs", "10m"][..], "expects whole seconds"),
            (&["--listen"][..], "--listen needs a value"),
            (&["--listen", "7443"][..], "--listen expects <ip>:<port>"),
            (
                &["--listen", "127.0.0.1"][..],
                "--listen expects <ip>:<port>",
            ),
            (
                &["--listen", "localhost:7443"][..],
                "--listen expects <ip>:<port>",
            ),
            (
                &["--listen", "127.0.0.1:65536"][..],
                "--listen expects <ip>:<port>",
            ),
        ] {
            let err = parse(args).unwrap_err();
            assert!(err.contains(expected), "{args:?}: {err}");
        }
    }

    #[test]
    fn the_program_flags_are_the_commands_overrides() {
        use smithagents_plugin_host::OverrideTo;

        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        let none = program_finder(&opts(&[]), None, None);
        for command in ["claude", "agy", "codex"] {
            assert_eq!(none.overridden(command), None, "{command}");
        }
        let given = program_finder(
            &opts(&["--claude-bin", "/bin/fake", "--agy-bin", "agy-dev"]),
            None,
            None,
        );
        assert_eq!(
            given.overridden("claude").map(|o| (o.flag.as_str(), &o.to)),
            Some(("--claude-bin", &OverrideTo::Path("/bin/fake".into())))
        );
        assert_eq!(
            given.overridden("agy").map(|o| (o.flag.as_str(), &o.to)),
            Some(("--agy-bin", &OverrideTo::Name("agy-dev".into())))
        );
        assert_eq!(given.overridden("codex"), None);
        assert!(USAGE.contains("[--claude-bin <path>] [--agy-bin <path>] [--codex-bin <path>]"));
    }

    #[test]
    fn the_guard_is_on_only_when_its_variable_is_1_and_never_for_a_flag_s_command() {
        use smithagents_server::plugins::AGENT_PROGRAM_COMMANDS;

        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        // Unset, `0` and empty leave it off: every command is looked up.
        for value in [None, Some("0"), Some("")] {
            let finder = program_finder(&opts(&[]), value.map(OsStr::new), None);
            for command in AGENT_PROGRAM_COMMANDS {
                assert!(finder.looks_up(command), "{value:?}: {command}");
            }
        }
        let on = program_finder(&opts(&[]), Some(OsStr::new("1")), None);
        for command in AGENT_PROGRAM_COMMANDS {
            assert!(!on.looks_up(command), "{command}");
        }
        assert!(on.looks_up("gh"), "only the three");
        // A flag's command keeps its override, and is not guarded.
        let flagged = program_finder(
            &opts(&["--claude-bin", "/bin/fake"]),
            Some(OsStr::new("1")),
            None,
        );
        assert!(flagged.overridden("claude").is_some());
        assert!(flagged.looks_up("claude"));
        assert!(!flagged.looks_up("agy"));
        assert!(!flagged.looks_up("codex"));
    }

    #[test]
    fn work_bin_is_read_and_overrides_the_command_work_only() {
        use smithagents_plugin_host::OverrideTo;

        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        assert_eq!(opts(&[]).work_bin, PathBuf::from("work"));
        assert_eq!(
            opts(&["--work-bin", "/opt/work/bin/work"]).work_bin,
            PathBuf::from("/opt/work/bin/work")
        );
        let none = program_finder(&opts(&[]), None, None);
        assert_eq!(
            none.overridden("work"),
            None,
            "the default overrides nothing"
        );
        let path = program_finder(&opts(&["--work-bin", "/opt/work/bin/work"]), None, None);
        assert_eq!(
            path.overridden("work").map(|o| (o.flag.as_str(), &o.to)),
            Some(("--work-bin", &OverrideTo::Path("/opt/work/bin/work".into())))
        );
        let name = program_finder(&opts(&["--work-bin", "work-dev"]), None, None);
        assert_eq!(
            name.overridden("work").map(|o| (o.flag.as_str(), &o.to)),
            Some(("--work-bin", &OverrideTo::Name("work-dev".into())))
        );
        for command in ["claude", "agy", "codex"] {
            assert_eq!(path.overridden(command), None, "{command}");
        }
        assert_eq!(
            parse(&["--work-bin", ""]),
            Err("--work-bin needs a value".to_owned())
        );
        assert!(USAGE.contains("[--codex-bin <path>] [--work-bin <path>] [--git-bin <path>]"));
    }

    #[test]
    fn under_the_guard_a_flag_s_work_is_found_and_no_other_is() {
        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        let one = Some(OsStr::new("1"));
        let bare = program_finder(&opts(&[]), one, None);
        assert!(!bare.looks_up("work"), "no flag: work is never looked up");
        assert!(bare.looks_up("gh"), "only the program commands");
        let flagged = program_finder(&opts(&["--work-bin", "/opt/work/bin/work"]), one, None);
        assert!(flagged.looks_up("work"));
        assert!(!flagged.looks_up("claude"));
        assert!(!flagged.looks_up("agy"));
        assert!(!flagged.looks_up("codex"));
        // Off, work is looked up as before.
        for value in [None, Some("0"), Some("")] {
            let off = program_finder(&opts(&[]), value.map(OsStr::new), None);
            assert!(off.looks_up("work"), "{value:?}");
        }
    }

    #[test]
    fn a_guarded_daemon_says_so_once_at_its_start_and_names_no_path() {
        assert_eq!(guard_notice(Some(OsStr::new("1"))), Some(GUARD_NOTICE));
        // Unset, `0` and empty leave it off: nothing is logged.
        for off in [None, Some("0"), Some("")] {
            assert_eq!(guard_notice(off.map(OsStr::new)), None, "{off:?}");
        }
        assert_eq!(
            GUARD_NOTICE,
            "SMITHAGENTS_NO_PROGRAM_LOOKUP is 1: claude, agy and codex are found only where \
             --claude-bin, --agy-bin and --codex-bin give them, and with no --claude-bin agents \
             do not run"
        );
        assert!(GUARD_NOTICE.starts_with(NO_PROGRAM_LOOKUP));
        assert!(!GUARD_NOTICE.contains('/'), "no path");
    }

    #[test]
    fn docker_bin_is_read_and_overrides_docker_only() {
        use smithagents_plugin_host::OverrideTo;
        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        assert_eq!(opts(&[]).docker_bin, PathBuf::from("docker"));
        assert_eq!(
            engine_lookup(&opts(&[]), None).flag(),
            None,
            "the default overrides nothing"
        );
        let path = engine_lookup(&opts(&["--docker-bin", "/path/to/docker"]), None);
        assert_eq!(
            path.flag().map(|o| (o.flag.as_str(), &o.to)),
            Some(("--docker-bin", &OverrideTo::Path("/path/to/docker".into())))
        );
        let name = engine_lookup(&opts(&["--docker-bin", "docker-dev"]), None);
        assert_eq!(
            name.flag().map(|o| &o.to),
            Some(&OverrideTo::Name("docker-dev".into()))
        );
        assert_eq!(
            program_finder(&opts(&["--docker-bin", "/path/to/docker"]), None, None)
                .overridden("docker"),
            None,
            "the programs' finder does not know it"
        );
        assert_eq!(
            parse(&["--docker-bin", ""]),
            Err("--docker-bin needs a value".to_owned())
        );
        assert!(USAGE.contains("[--git-bin <path>] [--docker-bin <path>]"));
    }

    #[test]
    fn box_bin_is_read_and_overrides_box_only() {
        use smithagents_core::sandbox::SandboxKind;
        use smithagents_plugin_host::OverrideTo;
        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        assert_eq!(opts(&[]).box_bin, PathBuf::from("box"));
        let given = program_finder(&opts(&["--box-bin", "/path/to/box"]), None, None);
        assert_eq!(
            given.overridden("box").map(|o| (o.flag.as_str(), &o.to)),
            Some(("--box-bin", &OverrideTo::Path("/path/to/box".into())))
        );
        let name = program_finder(&opts(&["--box-bin", "box-dev"]), None, None);
        assert_eq!(
            name.overridden("box").map(|o| &o.to),
            Some(&OverrideTo::Name("box-dev".into()))
        );
        for other in ["sbx", "claude", "agy", "codex", "work", "docker"] {
            assert!(given.overridden(other).is_none(), "{other}");
        }
        assert!(
            program_finder(&opts(&[]), None, None)
                .overridden("box")
                .is_none(),
            "the default overrides nothing"
        );
        // The sandbox service is given the same override, for Strands Box only.
        let flags = sandbox_flags(&opts(&["--box-bin", "/path/to/box"]));
        assert_eq!(
            flags.keys().copied().collect::<Vec<_>>(),
            [SandboxKind::StrandsBox]
        );
        assert_eq!(
            flags[&SandboxKind::StrandsBox].to,
            OverrideTo::Path("/path/to/box".into())
        );
        assert!(sandbox_flags(&opts(&[])).is_empty());
        assert_eq!(
            parse(&["--box-bin", ""]),
            Err("--box-bin needs a value".to_owned())
        );
        assert!(USAGE.contains("[--docker-bin <path>] [--box-bin <path>]"));
    }

    #[test]
    fn sbx_bin_is_read_and_overrides_sbx_only() {
        use smithagents_core::sandbox::SandboxKind;
        use smithagents_plugin_host::OverrideTo;
        use std::path::Path;
        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        assert_eq!(opts(&[]).sbx_bin, PathBuf::from("sbx"));
        let flags = sandbox_flags(&opts(&[
            "--sbx-bin",
            "/path/to/sbx",
            "--box-bin",
            "/path/to/box",
        ]));
        assert_eq!(
            flags.get(&SandboxKind::DockerSandboxes),
            Some(
                &CommandOverride::from_flag("--sbx-bin", Path::new("/path/to/sbx"), "sbx").unwrap()
            )
        );
        assert!(flags.contains_key(&SandboxKind::StrandsBox));
        // The finder has the same override, for `sbx` only.
        let given = program_finder(&opts(&["--sbx-bin", "/path/to/sbx"]), None, None);
        assert_eq!(
            given.overridden("sbx").map(|o| (o.flag.as_str(), &o.to)),
            Some(("--sbx-bin", &OverrideTo::Path("/path/to/sbx".into())))
        );
        for other in ["box", "claude", "agy", "codex", "work", "docker"] {
            assert!(given.overridden(other).is_none(), "{other}");
        }
        assert!(
            program_finder(&opts(&[]), None, None)
                .overridden("sbx")
                .is_none(),
            "the default overrides nothing"
        );
        assert_eq!(
            sandbox_flags(&opts(&["--sbx-bin", "/path/to/sbx"]))
                .keys()
                .copied()
                .collect::<Vec<_>>(),
            [SandboxKind::DockerSandboxes]
        );
        assert_eq!(
            parse(&["--sbx-bin", ""]),
            Err("--sbx-bin needs a value".to_owned())
        );
        assert!(USAGE.contains("[--box-bin <path>] [--sbx-bin <path>]"));
    }

    #[test]
    fn under_the_sandbox_guard_box_and_sbx_are_looked_up_only_where_their_flags_give_them() {
        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        let one = Some(OsStr::new("1"));
        let bare = program_finder(&opts(&[]), None, one);
        assert!(!bare.looks_up("box"), "no flag: never looked up");
        assert!(!bare.looks_up("sbx"), "no flag: never looked up");
        // The flags' paths are the positive controls: they still count.
        let flagged = program_finder(&opts(&["--box-bin", "/path/to/box"]), None, one);
        assert!(flagged.overridden("box").is_some());
        assert!(!flagged.looks_up("sbx"), "--box-bin names box only");
        let flagged = program_finder(&opts(&["--sbx-bin", "/path/to/sbx"]), None, one);
        assert!(flagged.overridden("sbx").is_some());
        assert!(!flagged.looks_up("box"), "--sbx-bin names sbx only");
    }

    #[test]
    fn the_engine_guard_is_on_only_when_its_variable_is_1_and_the_flag_still_counts() {
        use smithagents_server::engine::lookup::EngineFile;
        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        for value in [None, Some("0"), Some(""), Some("true"), Some("1 ")] {
            assert!(
                !engine_lookup(&opts(&[]), value.map(OsStr::new)).is_guarded(),
                "{value:?}"
            );
        }
        let on = engine_lookup(&opts(&[]), Some(OsStr::new("1")));
        assert!(on.is_guarded());
        assert!(
            on.file() == EngineFile::Guarded,
            "no flag: nothing is looked up"
        );
        // `--docker-bin docker`, the flag's own default spelled out, is the
        // same as no flag: guarded, and nothing looked up.
        let named = engine_lookup(&opts(&["--docker-bin", "docker"]), Some(OsStr::new("1")));
        assert!(
            named.file() == EngineFile::Guarded,
            "the default's name is no flag"
        );
        let flagged = engine_lookup(
            &opts(&["--docker-bin", "/path/to/missing/docker"]),
            Some(OsStr::new("1")),
        );
        assert!(
            flagged.file() == EngineFile::FlagUnusable("/path/to/missing/docker".into()),
            "the flag counts"
        );
    }

    #[test]
    fn a_daemon_under_the_engine_guard_says_so_once_at_its_start_and_names_no_path() {
        use smithagents_server::engine::NO_ENGINE_LOOKUP;
        assert_eq!(
            engine_guard_notice(Some(OsStr::new("1"))),
            Some(ENGINE_GUARD_NOTICE)
        );
        for off in [None, Some("0"), Some("")] {
            assert_eq!(engine_guard_notice(off.map(OsStr::new)), None, "{off:?}");
        }
        assert_eq!(
            ENGINE_GUARD_NOTICE,
            "SMITHAGENTS_NO_ENGINE_LOOKUP is 1: docker is found only where --docker-bin gives it, \
             and with no --docker-bin containers do not run"
        );
        assert!(ENGINE_GUARD_NOTICE.starts_with(NO_ENGINE_LOOKUP));
        assert!(!ENGINE_GUARD_NOTICE.contains('/'), "no path");
    }

    #[test]
    fn a_daemon_under_the_sandbox_guard_says_so_once_at_its_start_and_names_no_path() {
        use smithagents_server::sandbox::NO_SANDBOX_LOOKUP;
        assert_eq!(
            sandbox_guard_notice(Some(OsStr::new("1"))),
            Some(SANDBOX_GUARD_NOTICE)
        );
        for off in [None, Some("0"), Some(""), Some("true")] {
            assert_eq!(sandbox_guard_notice(off.map(OsStr::new)), None, "{off:?}");
        }
        assert_eq!(
            SANDBOX_GUARD_NOTICE,
            "SMITHAGENTS_NO_SANDBOX_LOOKUP is 1: box and sbx are found only where a flag gives \
             them, and with no flag sandboxes do not run"
        );
        assert!(SANDBOX_GUARD_NOTICE.starts_with(NO_SANDBOX_LOOKUP));
        assert!(!SANDBOX_GUARD_NOTICE.contains('/'), "no path");
    }

    #[test]
    fn the_sandbox_guard_is_on_only_when_its_variable_is_1() {
        let opts = |args: &[&str]| match parse(args) {
            Ok(Invocation::Run(o)) => o,
            other => panic!("{other:?}"),
        };
        let on = program_finder(&opts(&[]), None, Some(OsStr::new("1")));
        assert!(!on.looks_up("box") && !on.looks_up("sbx"));
        assert!(on.looks_up("claude") && on.looks_up("gh"), "only the two");
        for value in [None, Some("0"), Some("")] {
            let off = program_finder(&opts(&[]), None, value.map(OsStr::new));
            assert!(off.looks_up("box") && off.looks_up("sbx"), "{value:?}");
        }
        // The two guards are separate: the program guard alone leaves them.
        let programs = program_finder(&opts(&[]), Some(OsStr::new("1")), None);
        assert!(programs.looks_up("box") && programs.looks_up("sbx"));
        assert!(!programs.looks_up("claude"));
    }

    #[test]
    fn mise_goes_into_the_home_of_the_user_the_daemon_runs_as() {
        assert_eq!(
            user_home(Some("/path/to/home".into())),
            Some(PathBuf::from("/path/to/home"))
        );
        assert_eq!(user_home(Some("".into())), None);
        assert_eq!(user_home(Some("relative/home".into())), None);
        assert_eq!(user_home(None), None);
    }

    #[test]
    fn the_variable_takes_installing_mise_away_only_when_it_is_1() {
        let home = || Some(OsString::from("/path/to/home"));
        let published = MiseInstaller::published(Some("/path/to/home".into()));
        // Unset, `0`, empty, ` 1` and any other value leave installing on,
        // and mise is looked up.
        for value in [None, Some("0"), Some(""), Some(" 1"), Some("true")] {
            let i = mise_installer(value.map(OsString::from), home());
            assert_eq!(
                (i.release(), i.destination(), i.url()),
                (
                    published.release(),
                    Some(PathBuf::from("/path/to/home/.local/bin/mise")),
                    published.url()
                ),
                "{value:?}"
            );
            let finder = guard_mise_lookup(CommandFinder::new(Vec::new()), value.map(OsStr::new));
            assert!(finder.looks_up("mise"), "{value:?}");
        }
        let off = mise_installer(Some("1".into()), home());
        assert_eq!(
            (off.release(), off.destination(), off.url()),
            (None, None, None)
        );
        let finder = guard_mise_lookup(CommandFinder::new(Vec::new()), Some(OsStr::new("1")));
        assert!(!finder.looks_up("mise"));
        assert!(finder.looks_up("gh"), "only mise");
        assert_eq!(NO_MISE_INSTALL, "SMITHAGENTS_NO_MISE_INSTALL");
    }

    #[test]
    fn a_daemon_under_the_mise_switch_says_so_once_at_its_start() {
        assert_eq!(mise_notice(Some(OsStr::new("1"))), Some(MISE_NOTICE));
        for off in [None, Some("0"), Some(""), Some(" 1")] {
            assert_eq!(mise_notice(off.map(OsStr::new)), None, "{off:?}");
        }
        assert_eq!(
            MISE_NOTICE,
            "SMITHAGENTS_NO_MISE_INSTALL is 1: mise is neither looked up nor installed"
        );
        assert!(MISE_NOTICE.starts_with(NO_MISE_INSTALL));
    }
}
