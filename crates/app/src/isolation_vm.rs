//! The texts, marks and choices of the Isolation group in Settings, derived
//! without GPUI so they can be unit-tested.
//!
//! The group is drawn from [`isolation_group`]; a choice becomes the record
//! the daemon stores through [`with_isolation_change`], which changes the one
//! member and keeps the rest. A sentence the daemon wrote is shown as it
//! came.

use smithagents_core::agent::{Agent, Isolation};
use smithagents_core::intent::AgentDefaults;
use smithagents_core::program::{ContainerEngineStatus, EngineState, ImageState, ProgramsStatus};

/// The caption of the group.
pub const ISOLATION_CAPTION: &str = "Isolation";
/// The radio's first choice.
pub const WORKTREE_LABEL: &str = "Worktree";
/// The radio's second choice.
pub const CONTAINER_LABEL: &str = "Container";
/// The help line under the radio.
pub const ISOLATION_HELP: &str = "A worktree is a folder of its own under this runtime's home. A container runs the agent in Docker on a clone of the repository: it can touch nothing on this computer, starts from what the remote has (not from work here that is not pushed), and delivers a branch for a pull request. Repositories without source control always work in their folder.";
/// The engine line's button.
pub const CHECK_LABEL: &str = "Check";
/// The engine line while nothing wants the engine.
pub const ENGINE_NOT_WANTED_TEXT: &str =
    "Docker is checked only once Container is chosen or an agent runs in a container.";
/// The engine line while the engine is wanted and has not been checked.
pub const ENGINE_NOT_CHECKED_TEXT: &str = "Docker has not been checked yet. Press Check.";
/// The engine line when the status could not be read.
pub const PROGRAMS_UNREAD_TEXT: &str = "Docker's state could not be read from this runtime.";
/// The image row when a build failed and the engine said nothing about why.
const BUILD_FAILED_SILENT_TEXT: &str = "The image build failed, and Docker said nothing about why.";
/// The image row's button.
pub const BUILD_IMAGE_LABEL: &str = "Build image";
/// What asking for the build confirms.
pub const BUILD_CONFIRM_TEXT: &str = "Build the agent image? It downloads about a gigabyte and takes a few minutes. Nothing is installed on this computer.";
/// The caption of the image field.
pub const OWN_IMAGE_LABEL: &str = "Use my own image";
/// The help line under the image field.
pub const OWN_IMAGE_HELP: &str =
    "It must hold git and claude, a user named agent (uid 1000) and the folders /work and /home/agent.";
/// The image field's button.
pub const SAVE_LABEL: &str = "Save";
/// The caption of the memory menu.
pub const MEMORY_LABEL: &str = "Memory (MB)";
/// The caption of the CPUs menu.
pub const CPUS_LABEL: &str = "CPUs";
/// The help line under the container's limits.
pub const CONTAINER_LIMITS_HELP: &str = "Each container gets at most this much.";
/// The note under the group about delivering.
pub const DELIVERY_NOTE: &str = "Delivering needs a token for the repository's host: [container_git] in secrets.toml (its host, github.com unless the table names another, is the one host it is given to), else the sign-in of the plugin that serves that host on this runtime. The agent never holds it.";
/// What the memory menu offers, in MB.
pub const MEMORY_CHOICES_MB: [u32; 7] = [512, 1024, 2048, 4096, 8192, 16384, 32768];
/// What the CPUs menu offers.
pub const CPU_CHOICES: [f32; 6] = [0.5, 1.0, 2.0, 4.0, 8.0, 16.0];

/// The mark before the engine line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineMark {
    /// The engine runs.
    Ready,
    /// It cannot be used; the line says why.
    Warning,
    /// Nothing is known of it.
    Unknown,
}

/// The engine line: its sentence, its mark and whether Check is offered.
#[derive(Clone, PartialEq, Eq)]
pub struct EngineLineVm {
    /// The sentence.
    pub text: String,
    /// The mark.
    pub mark: EngineMark,
    /// Whether the line has a Check button.
    pub check: bool,
}

/// The sentence is what the container engine printed: it is not printed here.
impl std::fmt::Debug for EngineLineVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineLineVm")
            .field("mark", &self.mark)
            .field("check", &self.check)
            .finish_non_exhaustive()
    }
}

/// The image row: its sentence and whether Build image is offered.
#[derive(Clone, PartialEq, Eq)]
pub struct ImageRowVm {
    /// The sentence.
    pub text: String,
    /// Whether the row has a Build image button.
    pub build: bool,
}

/// The sentence holds an image's name or a line the build printed: it is not printed here.
impl std::fmt::Debug for ImageRowVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImageRowVm")
            .field("build", &self.build)
            .finish_non_exhaustive()
    }
}

/// Everything the group shows.
#[derive(Clone, PartialEq)]
pub struct IsolationGroupVm {
    /// The radio's choice: the stored default.
    pub selected: Isolation,
    /// The engine line.
    pub engine: EngineLineVm,
    /// The image row; none while the engine is not ready or not wanted.
    pub image: Option<ImageRowVm>,
    /// The stored image's name, or the empty text.
    pub own_image: String,
    /// The stored memory, in MB.
    pub memory_mb: u32,
    /// What the memory menu offers.
    pub memory_choices: Vec<u32>,
    /// The stored CPUs.
    pub cpus: f32,
    /// What the CPUs menu offers.
    pub cpu_choices: Vec<f32>,
}

/// The image's name is the owner's own value: only whether there is one is printed.
impl std::fmt::Debug for IsolationGroupVm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IsolationGroupVm")
            .field("selected", &self.selected)
            .field("engine", &self.engine)
            .field("image", &self.image)
            .field("has_own_image", &!self.own_image.is_empty())
            .field("memory_mb", &self.memory_mb)
            .field("cpus", &self.cpus)
            .finish_non_exhaustive()
    }
}

/// One choice made in the group.
#[derive(Clone, PartialEq)]
pub enum IsolationChange {
    /// The radio.
    Default(Isolation),
    /// The image field: `None` is the built image.
    Image(Option<String>),
    /// The memory menu, in MB.
    MemoryMb(u32),
    /// The CPUs menu.
    Cpus(f32),
}

/// An image's name is the owner's own value: only whether there is one is printed.
impl std::fmt::Debug for IsolationChange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Default(isolation) => f.debug_tuple("Default").field(isolation).finish(),
            Self::Image(None) => f.write_str("Image(None)"),
            Self::Image(Some(_)) => f.write_str("Image(Some(..))"),
            Self::MemoryMb(mb) => f.debug_tuple("MemoryMb").field(mb).finish(),
            Self::Cpus(cpus) => f.debug_tuple("Cpus").field(cpus).finish(),
        }
    }
}

/// Whether anything wants the container engine: the default is Container, or
/// an agent runs in a container.
pub fn engine_wanted<'a>(
    defaults: &AgentDefaults,
    agents: impl IntoIterator<Item = &'a Agent>,
) -> bool {
    defaults.isolation.default == Isolation::Container
        || agents
            .into_iter()
            .any(|agent| agent.isolation == Isolation::Container)
}

/// The engine line for the status the app holds (`None`: it could not be read)
/// and whether the engine is wanted. A status held while nothing wants the engine is stale
/// whatever state it holds, so the line says the engine is not in use and offers no Check.
pub fn engine_line(status: Option<&ProgramsStatus>, wanted: bool) -> EngineLineVm {
    let line = |text: &str, mark, check| EngineLineVm {
        text: text.to_owned(),
        mark,
        check,
    };
    let Some(status) = status else {
        return line(PROGRAMS_UNREAD_TEXT, EngineMark::Unknown, true);
    };
    if !wanted {
        return line(ENGINE_NOT_WANTED_TEXT, EngineMark::Unknown, false);
    }
    let engine = &status.container_engine;
    match engine.state {
        EngineState::Unknown => line(ENGINE_NOT_CHECKED_TEXT, EngineMark::Unknown, true),
        EngineState::Ready => {
            let text = match &engine.version {
                Some(version) => format!("Docker {version} is ready."),
                // This daemon always sends the version with `ready`; a daemon
                // of another version may not, and the line must still say so.
                None => "Docker is ready.".to_owned(),
            };
            line(&text, EngineMark::Ready, true)
        }
        _ => line(
            engine.sentence.as_deref().unwrap_or(PROGRAMS_UNREAD_TEXT),
            EngineMark::Warning,
            true,
        ),
    }
}

/// The image row for the engine's status; `own_image` is the stored image's
/// name when the owner named one.
pub fn image_row(engine: &ContainerEngineStatus, own_image: Option<&str>) -> Option<ImageRowVm> {
    if engine.state != EngineState::Ready {
        return None;
    }
    let image = engine.image.as_ref()?;
    let row = |text: String, build| Some(ImageRowVm { text, build });
    let name = &image.name;
    if own_image.is_some() {
        // An image of the owner's is never built here.
        return match (image.state, &image.sentence) {
            (ImageState::Present, _) => row(format!("{name} is on this runtime."), false),
            (_, Some(sentence)) => row(sentence.clone(), false),
            (_, None) => row(format!("The image {name} is not on this runtime."), false),
        };
    }
    match image.state {
        ImageState::Present => row(format!("{name} is built."), false),
        ImageState::Missing => row(format!("{name} is not built yet."), true),
        ImageState::Building => row(format!("Building {name}…"), false),
        ImageState::Failed => row(
            image
                .sentence
                .clone()
                .unwrap_or_else(|| BUILD_FAILED_SILENT_TEXT.to_owned()),
            true,
        ),
    }
}

/// The memory menu's choices with `current` among them, once, in order.
pub fn memory_choices(current: u32) -> Vec<u32> {
    let mut choices = MEMORY_CHOICES_MB.to_vec();
    if !choices.contains(&current) {
        choices.push(current);
        choices.sort_unstable();
    }
    choices
}

/// The CPUs menu's choices with `current` among them, once, in order.
pub fn cpu_choices(current: f32) -> Vec<f32> {
    let mut choices = CPU_CHOICES.to_vec();
    if !choices.contains(&current) {
        choices.push(current);
        choices.sort_by(f32::total_cmp);
    }
    choices
}

/// A memory choice as the menu says it: `4096 MB`.
pub fn memory_label(mb: u32) -> String {
    format!("{mb} MB")
}

/// A CPUs choice as the menu says it: `1 CPU`, `2 CPUs`, `0.5 CPUs`.
pub fn cpus_label(cpus: f32) -> String {
    if cpus == 1.0 {
        "1 CPU".to_owned()
    } else {
        format!("{cpus} CPUs")
    }
}

/// The image field's text as the record keeps it: trimmed, and the empty
/// text is none.
pub fn own_image_input(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// `stored` with the one member `change` names replaced.
pub fn with_isolation_change(stored: &AgentDefaults, change: &IsolationChange) -> AgentDefaults {
    let mut changed = stored.clone();
    match change {
        IsolationChange::Default(isolation) => changed.isolation.default = *isolation,
        IsolationChange::Image(image) => changed.isolation.container.image.clone_from(image),
        IsolationChange::MemoryMb(mb) => changed.isolation.container.memory_mb = *mb,
        IsolationChange::Cpus(cpus) => changed.isolation.container.cpus = *cpus,
    }
    changed
}

/// The whole group for the stored defaults, the status the app holds and the
/// agents it lists.
pub fn isolation_group<'a>(
    defaults: &AgentDefaults,
    status: Option<&ProgramsStatus>,
    agents: impl IntoIterator<Item = &'a Agent>,
) -> IsolationGroupVm {
    let container = &defaults.isolation.container;
    let own_image = container.image.as_deref();
    let wanted = engine_wanted(defaults, agents);
    IsolationGroupVm {
        selected: defaults.isolation.default,
        engine: engine_line(status, wanted),
        image: status
            .filter(|_| wanted)
            .and_then(|status| image_row(&status.container_engine, own_image)),
        own_image: own_image.unwrap_or_default().to_owned(),
        memory_mb: container.memory_mb,
        memory_choices: memory_choices(container.memory_mb),
        cpus: container.cpus,
        cpu_choices: cpu_choices(container.cpus),
    }
}
