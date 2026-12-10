//! The Isolation group's texts, marks and choices, as pure functions.

mod common;

use common::programs::programs_status;
use common::ui::agent;
use smithagents_app::isolation_vm::*;
use smithagents_core::agent::{Agent, Isolation};
use smithagents_core::intent::{AgentDefaults, ContainerSettings, IsolationSettings};
use smithagents_core::program::{
    ContainerEngineStatus, EngineState, ImageState, ImageStatus, ProgramsStatus,
};
use smithagents_core::sandbox::SandboxKind;

/// Defaults whose isolation is `default`, with the image named `image`.
fn defaults(default: Isolation, image: Option<&str>) -> AgentDefaults {
    AgentDefaults {
        isolation: IsolationSettings {
            default,
            container: ContainerSettings {
                image: image.map(Into::into),
                ..ContainerSettings::default()
            },
            ..IsolationSettings::default()
        },
        ..AgentDefaults::default()
    }
}

/// A programs status whose container engine is as given.
fn engine(
    state: EngineState,
    version: Option<&str>,
    sentence: Option<&str>,
    image: Option<ImageStatus>,
) -> ProgramsStatus {
    let mut status = programs_status(state);
    status.container_engine = ContainerEngineStatus {
        state,
        version: version.map(Into::into),
        sentence: sentence.map(Into::into),
        image,
        ..ContainerEngineStatus::default()
    };
    status
}

#[test]
fn an_engine_not_wanted_offers_no_check() {
    let status = engine(EngineState::Unknown, None, None, None);
    assert_eq!(
        engine_line(Some(&status), false),
        EngineLineVm {
            text: ENGINE_NOT_WANTED_TEXT.into(),
            mark: EngineMark::Unknown,
            check: false
        }
    );
    assert_eq!(
        engine_line(Some(&status), true),
        EngineLineVm {
            text: ENGINE_NOT_CHECKED_TEXT.into(),
            mark: EngineMark::Unknown,
            check: true
        }
    );
    assert_eq!(
        engine_line(None, false),
        EngineLineVm {
            text: PROGRAMS_UNREAD_TEXT.into(),
            mark: EngineMark::Unknown,
            check: true
        }
    );
}

/// The engine's sentence and an image's name are an engine's printed text and
/// the owner's own value: no `Debug` of a view model prints either.
#[test]
fn the_view_models_print_no_sentence_and_no_image_name() {
    let marker = "octo-marker/agent:9";
    let line = EngineLineVm {
        text: format!("Docker said {marker}."),
        mark: EngineMark::Warning,
        check: true,
    };
    let row = ImageRowVm {
        text: format!("{marker} is built."),
        build: false,
    };
    let group = IsolationGroupVm {
        engine: line.clone(),
        image: Some(row.clone()),
        own_image: marker.to_owned(),
        ..isolation_group(&defaults(Isolation::Container, Some(marker)), None, [])
    };
    let change = IsolationChange::Image(Some(marker.to_owned()));
    let printed = [
        format!("{line:?}"),
        format!("{row:?}"),
        format!("{group:?}"),
        format!("{change:?}"),
    ];
    for text in &printed {
        assert!(!text.contains(marker), "{text}");
    }
    assert!(printed[0].contains("Warning") && printed[0].contains("true"));
    assert!(printed[3].contains("Some"), "{}", printed[3]);
    assert_eq!(
        format!("{:?}", IsolationChange::Image(None)),
        "Image(None)",
        "none is told from some"
    );
}

/// A status held from an earlier Check is stale once nothing wants the engine:
/// whatever state it holds, the line says the engine is not in use.
#[test]
fn a_held_status_is_not_shown_while_the_engine_is_not_wanted() {
    for state in [
        EngineState::Ready,
        EngineState::NotInstalled,
        EngineState::NotRunning,
        EngineState::TooOld,
    ] {
        let status = engine(state, Some("27.3.1"), Some("A sentence."), None);
        assert_eq!(
            engine_line(Some(&status), false),
            EngineLineVm {
                text: ENGINE_NOT_WANTED_TEXT.into(),
                mark: EngineMark::Unknown,
                check: false
            },
            "{state:?}"
        );
    }
}

/// The group built for a Worktree default with no container agent open shows
/// no Check and no image row, even with a ready engine and a missing image.
#[test]
fn the_group_hides_a_stale_ready_engine_and_its_image_row() {
    let ready = engine(
        EngineState::Ready,
        Some("27.3.1"),
        None,
        Some(ImageStatus {
            name: "smithagents-agent:1".into(),
            state: ImageState::Missing,
            sentence: None,
        }),
    );
    let worktree = defaults(Isolation::Worktree, None);
    let group = isolation_group(&worktree, Some(&ready), []);
    assert_eq!(group.engine.text, ENGINE_NOT_WANTED_TEXT);
    assert!(!group.engine.check);
    assert_eq!(group.image, None);

    // An open container agent wants the engine again, so the status shows.
    let open = Agent {
        isolation: Isolation::Container,
        ..agent("Mercury")
    };
    let group = isolation_group(&worktree, Some(&ready), [&open]);
    assert_eq!(group.engine.text, "Docker 27.3.1 is ready.");
    assert!(group.engine.check);
    assert!(group.image.is_some_and(|row| row.build));
}

#[test]
fn each_state_of_the_engine_is_its_sentence_with_its_mark() {
    let ready = engine(EngineState::Ready, Some("27.3.1"), None, None);
    assert_eq!(
        engine_line(Some(&ready), true),
        EngineLineVm {
            text: "Docker 27.3.1 is ready.".into(),
            mark: EngineMark::Ready,
            check: true
        }
    );
    for (state, sentence) in [
        (
            EngineState::NotInstalled,
            "Docker is not installed. SmithAgents does not install it: get it from docker.com or your system's package manager, then press Check.",
        ),
        (
            EngineState::NotRunning,
            "Docker is installed but not running. Start it, then press Check.",
        ),
        (
            EngineState::TooOld,
            "Docker 19.3.0 is older than SmithAgents needs (20.10 or later).",
        ),
    ] {
        let status = engine(state, None, Some(sentence), None);
        assert_eq!(
            engine_line(Some(&status), true),
            EngineLineVm {
                text: sentence.into(),
                mark: EngineMark::Warning,
                check: true
            }
        );
    }
}

/// A daemon of another version can answer `ready` with no version; the line
/// then says `Docker is ready.`, with the same mark and a Check.
#[test]
fn a_ready_engine_with_no_version_says_it_is_ready() {
    let status = engine(EngineState::Ready, None, None, None);
    assert_eq!(
        engine_line(Some(&status), true),
        EngineLineVm {
            text: "Docker is ready.".into(),
            mark: EngineMark::Ready,
            check: true
        }
    );
}

#[test]
fn a_state_with_no_sentence_says_the_state_could_not_be_read() {
    let status = engine(EngineState::NotRunning, None, None, None);
    assert_eq!(
        engine_line(Some(&status), true),
        EngineLineVm {
            text: PROGRAMS_UNREAD_TEXT.into(),
            mark: EngineMark::Warning,
            check: true
        }
    );
}

#[test]
fn the_built_image_s_row_in_each_state() {
    let row = |state, sentence: Option<&str>| {
        image_row(
            &engine(
                EngineState::Ready,
                Some("27.3.1"),
                None,
                Some(ImageStatus {
                    name: "smithagents-agent:1".into(),
                    state,
                    sentence: sentence.map(Into::into),
                }),
            )
            .container_engine,
            None,
        )
    };
    assert_eq!(
        row(ImageState::Present, None),
        Some(ImageRowVm {
            text: "smithagents-agent:1 is built.".into(),
            build: false
        })
    );
    assert_eq!(
        row(
            ImageState::Missing,
            Some("The image smithagents-agent:1 is not on this runtime. Build one in Settings, or name an image that holds git and the agent program.")
        ),
        Some(ImageRowVm {
            text: "smithagents-agent:1 is not built yet.".into(),
            build: true
        })
    );
    assert_eq!(
        row(ImageState::Building, None),
        Some(ImageRowVm {
            text: "Building smithagents-agent:1…".into(),
            build: false
        })
    );
    assert_eq!(
        row(
            ImageState::Failed,
            Some("The image build failed: E: no space")
        ),
        Some(ImageRowVm {
            text: "The image build failed: E: no space".into(),
            build: true
        })
    );
}

#[test]
fn a_failed_build_with_no_sentence_says_docker_said_nothing() {
    let failed = engine(
        EngineState::Ready,
        Some("27.3.1"),
        None,
        Some(ImageStatus {
            name: "smithagents-agent:1".into(),
            state: ImageState::Failed,
            sentence: None,
        }),
    );
    assert_eq!(
        image_row(&failed.container_engine, None),
        Some(ImageRowVm {
            text: "The image build failed, and Docker said nothing about why.".into(),
            build: true
        })
    );
}

#[test]
fn an_image_of_the_owner_s_offers_no_build() {
    let status = |state, sentence: Option<&str>| {
        engine(
            EngineState::Ready,
            Some("27.3.1"),
            None,
            Some(ImageStatus {
                name: "octo/agent:2".into(),
                state,
                sentence: sentence.map(Into::into),
            }),
        )
        .container_engine
    };
    assert_eq!(
        image_row(&status(ImageState::Present, None), Some("octo/agent:2")),
        Some(ImageRowVm {
            text: "octo/agent:2 is on this runtime.".into(),
            build: false
        })
    );
    let missing = "The image octo/agent:2 is not on this runtime. Build one in Settings, or name an image that holds git and the agent program.";
    assert_eq!(
        image_row(
            &status(ImageState::Missing, Some(missing)),
            Some("octo/agent:2")
        ),
        Some(ImageRowVm {
            text: missing.into(),
            build: false
        })
    );
    assert_eq!(
        image_row(
            &engine(EngineState::NotRunning, None, Some("x"), None).container_engine,
            None
        ),
        None,
        "no row while the engine is not ready"
    );
}

#[test]
fn the_engine_is_wanted_by_the_default_or_an_open_container_agent() {
    let mercury = Agent {
        isolation: Isolation::Container,
        ..agent("Mercury")
    };
    let venus = agent("Venus"); // a worktree agent
    assert!(engine_wanted(&defaults(Isolation::Container, None), []));
    assert!(engine_wanted(
        &defaults(Isolation::Worktree, None),
        [&mercury]
    ));
    assert!(!engine_wanted(
        &defaults(Isolation::Worktree, None),
        [&venus]
    ));
}

#[test]
fn a_change_keeps_every_other_member_of_the_record() {
    let mut stored = defaults(Isolation::Worktree, None);
    stored.queue_limit = Some(3);
    stored.isolation.sandbox.default = Some(SandboxKind::StrandsBox);
    let changed = with_isolation_change(&stored, &IsolationChange::Default(Isolation::Container));
    assert_eq!(changed.isolation.default, Isolation::Container);
    assert_eq!(
        AgentDefaults {
            isolation: IsolationSettings {
                default: Isolation::Worktree,
                ..changed.isolation.clone()
            },
            ..changed
        },
        stored,
        "only the default changed"
    );
    let image = with_isolation_change(
        &stored,
        &IsolationChange::Image(own_image_input("  octo/agent:2 ")),
    );
    assert_eq!(
        image.isolation.container.image.as_deref(),
        Some("octo/agent:2")
    );
    assert_eq!(
        with_isolation_change(&image, &IsolationChange::Image(own_image_input("   ")))
            .isolation
            .container
            .image,
        None
    );
}

#[test]
fn a_change_of_memory_or_cpus_changes_only_that() {
    let stored = defaults(Isolation::Container, Some("octo/agent:2"));
    let memory = with_isolation_change(&stored, &IsolationChange::MemoryMb(8192));
    assert_eq!(memory.isolation.container.memory_mb, 8192);
    assert_eq!(
        memory.isolation.container.cpus,
        stored.isolation.container.cpus
    );
    assert_eq!(
        memory.isolation.container.image,
        stored.isolation.container.image
    );
    let cpus = with_isolation_change(&stored, &IsolationChange::Cpus(0.5));
    assert_eq!(cpus.isolation.container.cpus, 0.5);
    assert_eq!(
        cpus.isolation.container.memory_mb,
        stored.isolation.container.memory_mb
    );
}

#[test]
fn the_menus_always_hold_the_stored_value() {
    assert_eq!(memory_choices(4096), MEMORY_CHOICES_MB.to_vec());
    assert_eq!(
        memory_choices(3000),
        vec![512, 1024, 2048, 3000, 4096, 8192, 16384, 32768]
    );
    assert_eq!(cpu_choices(3.0), vec![0.5, 1.0, 2.0, 3.0, 4.0, 8.0, 16.0]);
    assert_eq!(cpu_choices(2.0), CPU_CHOICES.to_vec());
    assert_eq!(
        (
            memory_label(4096),
            cpus_label(1.0),
            cpus_label(2.0),
            cpus_label(0.5)
        ),
        (
            "4096 MB".into(),
            "1 CPU".into(),
            "2 CPUs".into(),
            "0.5 CPUs".into()
        )
    );
}

#[test]
fn the_group_puts_the_stored_choices_and_the_engine_together() {
    let stored = defaults(Isolation::Container, Some("octo/agent:2"));
    let ready = engine(
        EngineState::Ready,
        Some("27.3.1"),
        None,
        Some(ImageStatus {
            name: "octo/agent:2".into(),
            state: ImageState::Present,
            sentence: None,
        }),
    );
    let group = isolation_group(&stored, Some(&ready), []);
    assert_eq!(group.selected, Isolation::Container);
    assert_eq!(group.engine.text, "Docker 27.3.1 is ready.");
    assert_eq!(
        group.image,
        Some(ImageRowVm {
            text: "octo/agent:2 is on this runtime.".into(),
            build: false
        })
    );
    assert_eq!(group.own_image, "octo/agent:2");
    assert_eq!((group.memory_mb, group.cpus), (4096, 2.0));
    assert_eq!(group.memory_choices, MEMORY_CHOICES_MB.to_vec());
    assert_eq!(group.cpu_choices, CPU_CHOICES.to_vec());

    let worktree = isolation_group(&defaults(Isolation::Worktree, None), None, []);
    assert_eq!(worktree.selected, Isolation::Worktree);
    assert_eq!(worktree.own_image, "");
    assert_eq!(worktree.image, None);
    assert_eq!(worktree.engine.text, PROGRAMS_UNREAD_TEXT);
}

#[test]
fn the_delivery_note_names_both_sources_of_the_token() {
    assert_eq!(
        DELIVERY_NOTE,
        "Delivering needs a token for the repository's host: [container_git] in secrets.toml (its host, github.com unless the table names another, is the one host it is given to), else the sign-in of the plugin that serves that host on this runtime. The agent never holds it."
    );
}
