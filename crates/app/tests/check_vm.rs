//! What "Check the machine" says, line by line. Plain tests over values the
//! test builds: no window, no `ssh`, nothing reaches another machine. The
//! machine's check is `smithagents_test_support::machine_check` (a Linux
//! x86_64 machine that is fine), changed where a test says so.

use std::fs::{self, File};
use std::time::{Duration, Instant};

use smithagents_app::check_vm::{
    check_again_label, check_button_label, check_running_text, check_sections, check_title,
    check_warnings, elapsed_text, git_missing_text, line_label, machine_text,
    missing_programs_text, no_agent_program_text, own_connection_text, CheckLineVm, CheckSectionVm,
    Severity, CHECK_AGAIN_LABEL, CHECK_LABEL, EDIT_ON_OPEN_TEXT, MACHINE_SECTION,
    SMITHAGENTS_SECTION, SSH_SECTION, SSH_STEP, TOOLS_SECTION, UPGRADE_HINT,
};
use smithagents_app::workspace_vm::{machine_kind_text, remote_failure_text, size_text};
use smithagents_app::workspaces::{DataPathChoice, SshRuntime};
use smithagents_client::remote::{
    parse_machine, parse_tools, BinFolder, BinOthers, BundleRoots, DaemonFound, Destination,
    MachineCheck, RemoteError, Tool, ToolFound, Tools,
};
use smithagents_core::daemon::{DaemonInfo, DaemonToken, DaemonVersion, Fingerprint, TlsEndpoint};
use smithagents_core::text;
use smithagents_test_support::machine_check;

/// dev@build.example's defaults.
fn ssh() -> SshRuntime {
    SshRuntime::new(Destination::parse("dev@build.example").unwrap())
}

fn version(version: &str) -> DaemonVersion {
    DaemonVersion {
        version: version.to_owned(),
        protocol: 2,
        schema_hash: None,
    }
}

/// The version this app needs.
fn this() -> DaemonVersion {
    version("0.2.0")
}

fn older() -> DaemonVersion {
    version("0.1.0")
}

fn newer() -> DaemonVersion {
    version("0.3.0")
}

/// The lockfile of a daemon running there, its HTTPS listener on `tls`.
fn info(tls: Option<u16>) -> DaemonInfo {
    DaemonInfo {
        pid: 4242,
        port: 7000,
        token: DaemonToken::new("a-token"),
        version: "0.2.0".to_owned(),
        tls: tls.map(|port| TlsEndpoint {
            port,
            fingerprint: Fingerprint::parse(&format!("sha256:{}", "ab".repeat(32))).unwrap(),
        }),
    }
}

/// A folder of this computer's bundles: `linux-x86_64` of 48 MB when
/// `with_bundle`, else none. The folder goes when the value does.
struct Bundles {
    _scratch: tempfile::TempDir,
    roots: BundleRoots,
}

fn bundles(with_bundle: bool) -> Bundles {
    let scratch = tempfile::tempdir().unwrap();
    let daemons_dir = scratch.path().join("daemons");
    fs::create_dir_all(&daemons_dir).unwrap();
    if with_bundle {
        let folder = daemons_dir.join("linux-x86_64");
        fs::create_dir_all(folder.join("plugins")).unwrap();
        File::create(folder.join("smithagentsd"))
            .unwrap()
            .set_len(48_000_000)
            .unwrap();
    }
    Bundles {
        roots: BundleRoots {
            own: None,
            daemons_dir,
        },
        _scratch: scratch,
    }
}

fn sections_of(check: &MachineCheck, open: bool, bundles: &Bundles) -> Vec<CheckSectionVm> {
    check_sections(
        "build box",
        &ssh(),
        open,
        &Ok(check.clone()),
        &bundles.roots,
        &this(),
    )
}

fn lines<'a>(sections: &'a [CheckSectionVm], title: &str) -> &'a [CheckLineVm] {
    &sections
        .iter()
        .find(|section| section.title == title)
        .unwrap_or_else(|| panic!("no section {title}"))
        .lines
}

/// The one line of `title` that holds `needle`.
fn find_line(sections: &[CheckSectionVm], title: &str, needle: &str) -> CheckLineVm {
    let found: Vec<&CheckLineVm> = lines(sections, title)
        .iter()
        .filter(|line| line.text.contains(needle))
        .collect();
    assert_eq!(found.len(), 1, "{needle:?} in {title}: {found:?}");
    found[0].clone()
}

fn has_line(sections: &[CheckSectionVm], title: &str, needle: &str) -> bool {
    lines(sections, title)
        .iter()
        .any(|line| line.text.contains(needle))
}

fn line(severity: Severity, text: &str) -> CheckLineVm {
    CheckLineVm {
        severity,
        text: text.to_owned(),
    }
}

fn said(error: &RemoteError) -> String {
    remote_failure_text("build box", "dev@build.example", error)
}

/// No line of any section holds a hidden character or a line break.
fn assert_clean(sections: &[CheckSectionVm]) {
    for line in sections.iter().flat_map(|section| &section.lines) {
        assert!(
            !line.text.chars().any(text::hidden),
            "a hidden character in {:?}",
            line.text
        );
    }
}

fn found(version_line: Option<&str>) -> ToolFound {
    ToolFound {
        path: "/usr/bin/tool".to_owned(),
        version_line: version_line.map(str::to_owned),
    }
}

#[test]
fn a_good_machine_reads_fine() {
    let bundles = bundles(true);
    let check = machine_check(DaemonFound::Missing, None);
    let sections = sections_of(&check, false, &bundles);
    assert_eq!(
        sections.iter().map(|s| s.title).collect::<Vec<_>>(),
        [
            SSH_SECTION,
            MACHINE_SECTION,
            TOOLS_SECTION,
            SMITHAGENTS_SECTION
        ]
    );
    assert!(sections
        .iter()
        .flat_map(|s| &s.lines)
        .all(|l| l.severity == Severity::Fine));
    assert_eq!(
        sections[0].lines[0].text,
        "dev@build.example answers over SSH: its host key is known on this computer, and your key is accepted without a prompt."
    );
    assert_eq!(
        sections[0].lines[1].text,
        "A connection of its own, as the SSH port-forward makes, signs in without a prompt too."
    );
    assert_eq!(
        machine_text(&check),
        "Linux x86_64 · git 2.43.0 · Claude Code 2.1.332"
    );
    let machine = lines(&sections, MACHINE_SECTION);
    assert_eq!(
        machine.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
        [
            "Linux x86_64. This app has a daemon for it.",
            "A POSIX sh runs there; your login shell is /bin/bash.",
            "~/.smithagents can be written.",
            "50 GB free there.",
            "tar is there.",
        ]
    );
    assert_eq!(
        lines(&sections, SMITHAGENTS_SECTION),
        [line(
            Severity::Fine,
            "No SmithAgents daemon in ~/.smithagents yet; an install puts one there."
        )]
    );
}

#[test]
fn what_stops_an_install_is_a_blocker_and_nothing_else_is() {
    // No tar, no bundle, 50 MB free, no git, no mise.
    let none = bundles(false);
    let mut check = machine_check(DaemonFound::Missing, None);
    check.machine.tar = false;
    check.machine.free_bytes = Some(50_000_000);
    check.tools = Ok(Tools::default());
    let sections = sections_of(&check, false, &none);
    assert_eq!(
        find_line(&sections, MACHINE_SECTION, "tar is not installed"),
        line(Severity::Blocker, &said(&RemoteError::NoTar))
    );
    let no_bundle = RemoteError::NoBundle {
        os: "linux".into(),
        arch: "x86_64".into(),
        folder: Some(none.roots.daemons_dir.join("linux-x86_64")),
    };
    assert_eq!(
        find_line(&sections, MACHINE_SECTION, "There is no SmithAgents daemon"),
        line(Severity::Blocker, &said(&no_bundle))
    );
    assert_eq!(
        find_line(&sections, MACHINE_SECTION, "free there"),
        line(
            Severity::Warning,
            "Only 50 MB free there; agents' worktrees need room."
        )
    );
    assert_eq!(
        find_line(&sections, TOOLS_SECTION, "git is not installed"),
        line(Severity::Warning, &git_missing_text("build box"))
    );
    assert_eq!(
        find_line(&sections, TOOLS_SECTION, "mise"),
        line(Severity::Fine, "mise: not found.")
    );
    // Nothing else is a Blocker: the Blockers are what install_stops names.
    let blockers = sections
        .iter()
        .flat_map(|s| &s.lines)
        .filter(|l| l.severity == Severity::Blocker)
        .count();
    assert_eq!(blockers, 2);

    // A 48 MB bundle and 120 MB free: not enough room, by the library's own sentence.
    let with = bundles(true);
    let mut check = machine_check(DaemonFound::Missing, None);
    check.machine.free_bytes = Some(120_000_000);
    let sections = sections_of(&check, false, &with);
    let no_room = RemoteError::NoRoom {
        free: 120_000_000,
        needed: 148_000_000,
    };
    assert_eq!(
        find_line(&sections, MACHINE_SECTION, "free on"),
        line(Severity::Blocker, &said(&no_room))
    );
    assert!(!has_line(&sections, MACHINE_SECTION, "agents' worktrees"));

    // This app's daemon there: nothing is copied, so the same tar is a Warning.
    let mut check = machine_check(DaemonFound::Found(this()), None);
    check.machine.tar = false;
    let sections = sections_of(&check, false, &with);
    assert_eq!(
        find_line(&sections, MACHINE_SECTION, "tar is not installed"),
        line(Severity::Warning, &said(&RemoteError::NoTar))
    );

    // SSH answered, but the check could not run: one Blocker, then the Fine line.
    let sections = check_sections(
        "build box",
        &ssh(),
        false,
        &Err(RemoteError::NoCheck),
        &with.roots,
        &this(),
    );
    assert_eq!(
        sections,
        [CheckSectionVm {
            title: SSH_SECTION,
            lines: vec![
                line(Severity::Blocker, &said(&RemoteError::NoCheck)),
                line(Severity::Fine, "Nothing else could be checked."),
            ]
        }]
    );
}

/// What a case changes in a good check, and the error that line then says.
type Case = (&'static str, fn(&mut MachineCheck), RemoteError);

#[test]
fn a_blocker_is_a_warning_where_no_copy_is_needed() {
    let with = bundles(true);
    let mutations: Vec<Case> = vec![
        ("tar", |c| c.machine.tar = false, RemoteError::NoTar),
        (
            "writable",
            |c| c.machine.writable = Some(false),
            RemoteError::NotWritable,
        ),
        (
            "foreign",
            |c| c.machine.bin = Some(BinFolder::NotOurs),
            RemoteError::ForeignBin,
        ),
        (
            "mounts",
            |c| c.machine.mounts_known = false,
            RemoteError::CannotTellMounts,
        ),
    ];
    for (what, change, error) in mutations {
        // Missing, Unusable and an older daemon: a copy is needed, so each stops an install.
        for daemon in [
            DaemonFound::Missing,
            DaemonFound::Unusable,
            DaemonFound::Found(older()),
        ] {
            let mut check = machine_check(daemon.clone(), None);
            change(&mut check);
            let sections = sections_of(&check, false, &with);
            let blockers: Vec<&CheckLineVm> = sections
                .iter()
                .flat_map(|s| &s.lines)
                .filter(|l| l.text == said(&error))
                .collect();
            assert_eq!(blockers.len(), 1, "{what} {daemon:?}");
            assert_eq!(blockers[0].severity, Severity::Blocker, "{what} {daemon:?}");
        }
        // This app's daemon, or a newer one: nothing is copied, so a Warning.
        for daemon in [DaemonFound::Found(this()), DaemonFound::Found(newer())] {
            let mut check = machine_check(daemon.clone(), None);
            change(&mut check);
            let sections = sections_of(&check, false, &with);
            let warnings: Vec<&CheckLineVm> = sections
                .iter()
                .flat_map(|s| &s.lines)
                .filter(|l| l.text == said(&error))
                .collect();
            assert_eq!(warnings.len(), 1, "{what} {daemon:?}");
            assert_eq!(warnings[0].severity, Severity::Warning, "{what} {daemon:?}");
        }
    }
}

#[test]
fn a_folder_that_is_not_smithagents_own_is_a_blocker_and_its_strays_are_named() {
    let with = bundles(true);
    let mut check = machine_check(DaemonFound::Missing, None);
    check.machine.bin = Some(BinFolder::NotOurs);
    let foreign = "The daemon's folder on build box has a bin folder that is not SmithAgents' own, so the daemon cannot be put there. Choose another folder with Edit….";
    let sections = sections_of(&check, false, &with);
    assert_eq!(
        find_line(&sections, MACHINE_SECTION, "bin folder"),
        CheckLineVm {
            severity: Severity::Blocker,
            text: foreign.into()
        }
    );
    // The runtime the shell shows: the same text and the clause about Edit….
    let sections = sections_of(&check, true, &with);
    assert_eq!(
        find_line(&sections, MACHINE_SECTION, "bin folder").text,
        format!(
            "{foreign} To change its SSH fields, show another runtime of this Workspace first, \
             or open another Workspace."
        )
    );
    assert_eq!(
        EDIT_ON_OPEN_TEXT,
        " To change its SSH fields, show another runtime of this Workspace first, or open \
         another Workspace."
    );

    // Holding the daemon's program, with a stray beside it: StrayInBin's sentence,
    // which says nothing of Edit…, so it gains nothing.
    check.machine.bin_others = Some(BinOthers {
        has_daemon: true,
        names: vec![".DS_Store".into()],
        count: 1,
    });
    let stray = "The daemon's bin folder on build box also holds \".DS_Store\", which is not SmithAgents' own. Remove it there, then try again.";
    for open in [false, true] {
        let sections = sections_of(&check, open, &with);
        assert_eq!(
            find_line(&sections, MACHINE_SECTION, "bin folder"),
            line(Severity::Blocker, stray)
        );
    }

    // Without the daemon's program in it, the others are not named: ForeignBin's.
    check.machine.bin_others = Some(BinOthers {
        has_daemon: false,
        names: vec!["notes".into()],
        count: 1,
    });
    let sections = sections_of(&check, false, &with);
    assert_eq!(
        find_line(&sections, MACHINE_SECTION, "bin folder").text,
        foreign
    );

    // With this app's daemon there nothing is copied: the same text, a Warning.
    let mut check = machine_check(DaemonFound::Found(this()), None);
    check.machine.bin = Some(BinFolder::NotOurs);
    check.machine.bin_others = Some(BinOthers {
        has_daemon: true,
        names: vec![".DS_Store".into()],
        count: 1,
    });
    let sections = sections_of(&check, false, &with);
    assert_eq!(
        find_line(&sections, MACHINE_SECTION, "bin folder"),
        line(Severity::Warning, stray)
    );
}

#[test]
fn what_is_mounted_in_the_folder_not_being_told_replaces_the_bin_row() {
    let with = bundles(true);
    let mounts = "SmithAgents cannot tell what is mounted in the daemon's folder on build box, so it does not put a daemon there.";
    // Nothing could tell, so the machine reads `bin` as not ours: the bin row would
    // give the wrong advice twice, and is not shown.
    let mut check = machine_check(DaemonFound::Missing, None);
    check.machine.mounts_known = false;
    check.machine.bin = Some(BinFolder::NotOurs);
    let sections = sections_of(&check, false, &with);
    assert_eq!(
        find_line(&sections, MACHINE_SECTION, "mounted"),
        line(Severity::Blocker, mounts)
    );
    assert!(!has_line(&sections, MACHINE_SECTION, "bin folder"));
    assert!(!has_line(
        &sections,
        MACHINE_SECTION,
        "Choose another folder"
    ));
    // The open Workspace's runtime gains the clause.
    let sections = sections_of(&check, true, &with);
    assert_eq!(
        find_line(&sections, MACHINE_SECTION, "mounted").text,
        format!("{mounts}{EDIT_ON_OPEN_TEXT}")
    );
    // With this app's daemon there, nothing is copied: a Warning, and still no bin row.
    let mut check = machine_check(DaemonFound::Found(this()), None);
    check.machine.mounts_known = false;
    check.machine.bin = Some(BinFolder::NotOurs);
    let sections = sections_of(&check, false, &with);
    assert_eq!(
        find_line(&sections, MACHINE_SECTION, "mounted"),
        line(Severity::Warning, mounts)
    );
    assert!(!has_line(&sections, MACHINE_SECTION, "bin folder"));
    // Mounts known and the same bin: the bin row is shown.
    check.machine.mounts_known = true;
    let sections = sections_of(&check, false, &with);
    assert!(has_line(&sections, MACHINE_SECTION, "bin folder"));
    assert!(!has_line(&sections, MACHINE_SECTION, "mounted"));
}

#[test]
fn the_edit_clause_follows_only_what_says_edit() {
    let with = bundles(true);
    let mut check = machine_check(DaemonFound::Missing, None);
    check.machine.writable = Some(false);
    let not_writable = said(&RemoteError::NotWritable);
    let sections = sections_of(&check, false, &with);
    assert_eq!(
        find_line(&sections, MACHINE_SECTION, "cannot be written").text,
        not_writable
    );
    let sections = sections_of(&check, true, &with);
    assert_eq!(
        find_line(&sections, MACHINE_SECTION, "cannot be written").text,
        format!("{not_writable}{EDIT_ON_OPEN_TEXT}")
    );
}

#[test]
fn the_folder_is_said_as_typed_and_as_read() {
    let with = bundles(true);
    let mut runtime = ssh();
    runtime.home = smithagents_client::remote::RemoteHome::parse("~/agents-home").unwrap();
    let say = |check: &MachineCheck| {
        check_sections(
            "build box",
            &runtime,
            false,
            &Ok(check.clone()),
            &with.roots,
            &this(),
        )
    };
    let mut check = machine_check(DaemonFound::Missing, None);
    // The machine's own expansion of the folder is never shown.
    assert!(!say(&check)
        .iter()
        .flat_map(|s| &s.lines)
        .any(|l| l.text.contains("/path/to/home")));
    assert_eq!(
        find_line(&say(&check), MACHINE_SECTION, "~/agents-home").text,
        "~/agents-home can be written."
    );
    check.machine.home_exists = false;
    assert_eq!(
        find_line(&say(&check), MACHINE_SECTION, "~/agents-home").text,
        "~/agents-home does not exist yet, and can be made."
    );
    check.machine.writable = None;
    assert_eq!(
        find_line(&say(&check), MACHINE_SECTION, "~/agents-home"),
        line(
            Severity::Warning,
            "Whether ~/agents-home can be written could not be checked."
        )
    );
    assert_eq!(
        find_line(&say(&check), SMITHAGENTS_SECTION, "~/agents-home").text,
        "No SmithAgents daemon in ~/agents-home yet; an install puts one there."
    );
    // No login shell: the clause is left out.
    check.machine.login_shell = None;
    assert_eq!(
        find_line(&say(&check), MACHINE_SECTION, "POSIX").text,
        "A POSIX sh runs there."
    );
}

#[test]
fn free_space_is_fine_from_one_gigabyte() {
    let with = bundles(true);
    let free = |bytes: u64| {
        let mut check = machine_check(DaemonFound::Found(this()), None);
        check.machine.free_bytes = Some(bytes);
        find_line(
            &sections_of(&check, false, &with),
            MACHINE_SECTION,
            "free there",
        )
    };
    assert_eq!(
        free(1_000_000_000),
        line(
            Severity::Fine,
            &format!("{} free there.", size_text(1_000_000_000))
        )
    );
    assert_eq!(
        free(999_000_000),
        line(
            Severity::Warning,
            &format!(
                "Only {} free there; agents' worktrees need room.",
                size_text(999_000_000)
            )
        )
    );
    // Not read: no line.
    let mut check = machine_check(DaemonFound::Found(this()), None);
    check.machine.free_bytes = None;
    assert!(!has_line(
        &sections_of(&check, false, &with),
        MACHINE_SECTION,
        "free there"
    ));
}

#[test]
fn a_daemon_running_beside_a_missing_program_is_said_before_create() {
    let with = bundles(true);
    let sentence = "A SmithAgents daemon is running on build box, but its program there is missing or cannot be used. Reinstall daemon… replaces it, after asking.";
    for daemon in [DaemonFound::Missing, DaemonFound::Unusable] {
        let check = machine_check(daemon.clone(), Some(info(None)));
        let sections = sections_of(&check, false, &with);
        assert_eq!(
            lines(&sections, SMITHAGENTS_SECTION),
            [line(Severity::Blocker, sentence)],
            "{daemon:?}"
        );
        assert_eq!(sentence, said(&RemoteError::RunsWithoutProgram));
    }
    // Nothing running: missing is Fine, unusable a Warning that points at Reinstall….
    let sections = sections_of(&machine_check(DaemonFound::Unusable, None), false, &with);
    assert_eq!(
        lines(&sections, SMITHAGENTS_SECTION),
        [line(
            Severity::Warning,
            "The SmithAgents daemon on build box cannot be used by this app. Reinstall daemon… replaces it, after asking."
        )]
    );
}

#[test]
fn an_ssh_failure_says_why_and_nothing_else_is_checked() {
    let with = bundles(true);
    let failure = RemoteError::SshFailed {
        last_line: "Host key verification failed.".into(),
    };
    let sections = check_sections(
        "build box",
        &ssh(),
        false,
        &Err(failure.clone()),
        &with.roots,
        &this(),
    );
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].title, SSH_SECTION);
    assert_eq!(
        sections[0].lines,
        [
            line(
                Severity::Blocker,
                "SSH to dev@build.example failed: Host key verification failed. Run \"ssh dev@build.example\" once in a terminal to accept that machine's host key."
            ),
            line(Severity::Fine, "Nothing else could be checked until SSH gets through."),
        ]
    );
    for error in [RemoteError::SshMissing, RemoteError::SshTimedOut] {
        let sections = check_sections(
            "build box",
            &ssh(),
            false,
            &Err(error.clone()),
            &with.roots,
            &this(),
        );
        assert_eq!(
            sections[0].lines,
            [
                line(Severity::Blocker, &said(&error)),
                line(
                    Severity::Fine,
                    "Nothing else could be checked until SSH gets through."
                ),
            ]
        );
    }
    let bad = RemoteError::BadAnswer("the check printed no os".into());
    let sections = check_sections(
        "build box",
        &ssh(),
        false,
        &Err(bad.clone()),
        &with.roots,
        &this(),
    );
    assert_eq!(
        sections[0].lines,
        [
            line(Severity::Blocker, &said(&bad)),
            line(Severity::Fine, "Nothing else could be checked."),
        ]
    );
}

#[test]
fn a_last_line_that_came_dirty_is_shown_clean() {
    let with = bundles(true);
    let dirty = RemoteError::SshFailed {
        last_line: "Permission\u{202e} denied\r(publickey).\u{2028}".into(),
    };
    let sections = check_sections(
        "build box",
        &ssh(),
        false,
        &Err(dirty),
        &with.roots,
        &this(),
    );
    assert_clean(&sections);
    assert!(sections[0].lines[0]
        .text
        .contains("SSH to dev@build.example failed: Permission denied (publickey)."));
    let text = own_connection_text(
        "dev@build.example",
        &RemoteError::SshFailed {
            last_line: "a\u{202e}b\r\nc".into(),
        },
    );
    assert!(!text.chars().any(text::hidden), "{text:?}");
    assert!(text.contains("did not sign in: a b c."), "{text}");
}

#[test]
fn the_own_connection_line_blocks_only_a_runtime_that_always_forwards() {
    let with = bundles(true);
    let mut check = machine_check(DaemonFound::Missing, None);
    check.own_connection = Err(RemoteError::SshFailed {
        last_line: "dev@build.example: Permission denied (publickey).".into(),
    });
    let text = "A connection of its own to dev@build.example, as the SSH port-forward makes, did not sign in: dev@build.example: Permission denied (publickey). Check that \"ssh -o ControlMaster=no -o ControlPath=none dev@build.example true\" works in a terminal without asking anything.";
    assert_eq!(
        own_connection_text(
            "dev@build.example",
            check.own_connection.as_ref().unwrap_err()
        ),
        text
    );
    let sections = sections_of(&check, false, &with);
    assert_eq!(
        sections[0].lines[1],
        line(Severity::Warning, text),
        "HTTPS can still be used"
    );
    let mut forward = ssh();
    forward.data_path = DataPathChoice::PortForward;
    let sections = check_sections(
        "build box",
        &forward,
        false,
        &Ok(check.clone()),
        &with.roots,
        &this(),
    );
    assert_eq!(sections[0].lines[1], line(Severity::Blocker, text));
    // No last line, or none in time.
    for error in [
        RemoteError::SshTimedOut,
        RemoteError::SshFailed {
            last_line: String::new(),
        },
    ] {
        assert_eq!(
            own_connection_text("dev@build.example", &error),
            "A connection of its own to dev@build.example, as the SSH port-forward makes, did not sign in: no answer in time. Check that \"ssh -o ControlMaster=no -o ControlPath=none dev@build.example true\" works in a terminal without asking anything."
        );
    }
    // Signed in, but did not answer as expected: said so, never "did not
    // sign in", with the row's severity.
    let signed_in = "A connection of its own to dev@build.example, as the SSH port-forward makes, signed in but did not answer as expected. Check that \"ssh -o ControlMaster=no -o ControlPath=none dev@build.example true\" works in a terminal without printing or asking anything.";
    check.own_connection = Err(RemoteError::BadAnswer("no marker line".into()));
    let sections = sections_of(&check, false, &with);
    assert_eq!(sections[0].lines[1], line(Severity::Warning, signed_in));
    let sections = check_sections(
        "build box",
        &forward,
        false,
        &Ok(check.clone()),
        &with.roots,
        &this(),
    );
    assert_eq!(sections[0].lines[1], line(Severity::Blocker, signed_in));
}

#[test]
fn the_programs_lines_name_all_three() {
    let with = bundles(true);
    let mut check = machine_check(DaemonFound::Missing, None);
    // None found.
    check.tools = Ok(Tools::default().with(Tool::Git, found(Some("git version 2.43.0"))));
    let sections = sections_of(&check, false, &with);
    assert_eq!(
        find_line(&sections, TOOLS_SECTION, "No agent program"),
        line(
            Severity::Warning,
            "No agent program is installed on build box, so agents cannot run there yet. Install Claude Code, agy or Codex on that machine, and sign in there. SmithAgents never signs in for you."
        )
    );
    assert_eq!(
        no_agent_program_text("build box"),
        "No agent program is installed on build box, so agents cannot run there yet. Install Claude Code, agy or Codex on that machine, and sign in there. SmithAgents never signs in for you."
    );
    assert!(!has_line(&sections, TOOLS_SECTION, "Not found on"));
    // Claude Code only.
    let sections = sections_of(&machine_check(DaemonFound::Missing, None), false, &with);
    assert_eq!(
        find_line(&sections, TOOLS_SECTION, "Not found on"),
        line(
            Severity::Fine,
            "Not found on build box: agy, Codex. Agents there can use Claude Code only until they are installed."
        )
    );
    assert_eq!(
        find_line(&sections, TOOLS_SECTION, "Claude Code 2"),
        line(Severity::Fine, "Claude Code 2.1.332 · sign-in not checked")
    );
    assert!(!has_line(&sections, TOOLS_SECTION, "No agent program"));
    // Two found, one missing: the found joined by " and ".
    let mut check = machine_check(DaemonFound::Missing, None);
    check.tools = Ok(Tools::default()
        .with(Tool::ClaudeCode, found(Some("2.1.332 (Claude Code)")))
        .with(Tool::Codex, found(Some("codex-cli 0.151.0"))));
    let sections = sections_of(&check, false, &with);
    assert_eq!(
        find_line(&sections, TOOLS_SECTION, "Not found on").text,
        "Not found on build box: agy. Agents there can use Claude Code and Codex only until they are installed."
    );
    // All three found: no line about what is missing.
    let mut check = machine_check(DaemonFound::Missing, None);
    check.tools = Ok(Tools::default()
        .with(Tool::ClaudeCode, found(Some("2.1.332")))
        .with(Tool::Agy, found(Some("1.0.0")))
        .with(Tool::Codex, found(Some("0.151.0"))));
    let sections = sections_of(&check, false, &with);
    assert!(!has_line(&sections, TOOLS_SECTION, "Not found on"));
    assert!(!has_line(&sections, TOOLS_SECTION, "No agent program"));
}

#[test]
fn what_the_programs_lines_hold_is_functions_of_the_missing() {
    use Tool::{Agy, ClaudeCode, Codex};
    assert_eq!(missing_programs_text("build box", &[]), None);
    assert_eq!(
        missing_programs_text("build box", &[ClaudeCode, Agy, Codex]),
        None
    );
    assert_eq!(
        missing_programs_text("build box", &[Codex, Agy]).as_deref(),
        Some("Not found on build box: agy, Codex. Agents there can use Claude Code only until they are installed.")
    );
    assert_eq!(
        missing_programs_text("build box", &[Agy]).as_deref(),
        Some("Not found on build box: agy. Agents there can use Claude Code and Codex only until they are installed.")
    );
    assert_eq!(
        git_missing_text("build box"),
        "git is not installed on build box, so agents there can work only in plain folders until it is installed."
    );
}

#[test]
fn a_tool_that_said_no_version_is_a_warning() {
    let with = bundles(true);
    let mut check = machine_check(DaemonFound::Missing, None);
    check.tools = Ok(Tools::default()
        .with(Tool::Git, found(None))
        .with(Tool::Mise, found(None))
        .with(Tool::ClaudeCode, found(None))
        .with(Tool::Agy, found(Some("1.0.0")))
        .with(Tool::Codex, found(Some("codex-cli 0.151.0"))));
    let sections = sections_of(&check, false, &with);
    // Without the plan's "within 5 seconds": a shim whose pinned version is missing
    // says nothing at once.
    assert_eq!(
        find_line(&sections, TOOLS_SECTION, "git"),
        line(
            Severity::Warning,
            "git is there, but did not say its version."
        )
    );
    assert_eq!(
        find_line(&sections, TOOLS_SECTION, "mise"),
        line(
            Severity::Warning,
            "mise is there, but did not say its version."
        )
    );
    assert_eq!(
        find_line(&sections, TOOLS_SECTION, "Claude Code"),
        line(
            Severity::Warning,
            "Claude Code is there, but did not say its version. It is used anyway."
        )
    );
    assert_eq!(
        find_line(&sections, TOOLS_SECTION, "agy 1.0.0").text,
        "agy 1.0.0 · sign-in not checked"
    );
    assert_eq!(
        find_line(&sections, TOOLS_SECTION, "Codex").text,
        "Codex 0.151.0 · sign-in not checked"
    );
    // The machine's done text names only the tools that said their version.
    assert_eq!(
        machine_text(&check),
        "Linux x86_64 · agy 1.0.0 · Codex 0.151.0"
    );
}

#[test]
fn a_tools_call_that_failed_is_one_warning() {
    let with = bundles(true);
    let mut check = machine_check(DaemonFound::Missing, None);
    let failure = RemoteError::SshTimedOut;
    check.tools = Err(failure.clone());
    let sections = sections_of(&check, false, &with);
    assert_eq!(
        lines(&sections, TOOLS_SECTION),
        [line(
            Severity::Warning,
            &format!("The tools there could not be checked: {}", said(&failure))
        )]
    );
    assert_eq!(machine_text(&check), "Linux x86_64");
}

#[test]
fn the_logout_lines_say_no_more_than_was_read() {
    let with = bundles(true);
    let logout = |ends: Option<bool>,
                  lingers: Option<bool>,
                  manager: Option<bool>,
                  timeout: bool,
                  os: &str| {
        let mut check = machine_check(DaemonFound::Missing, None);
        check.check.os = os.to_owned();
        check.machine.ends_processes_at_logout = ends;
        check.machine.lingers = lingers;
        check.machine.user_manager = manager;
        check.machine.usable_timeout = timeout;
        let sections = sections_of(&check, false, &with);
        lines(&sections, MACHINE_SECTION)
            .iter()
            .filter(|l| l.text.contains("logout"))
            .cloned()
            .collect::<Vec<_>>()
    };
    // Not set to end them: Fine.
    let fine = logout(Some(false), None, None, true, "linux");
    assert_eq!(fine, [line(Severity::Fine, "This machine is not set to end users' processes at logout: the daemon started inside the SSH session keeps running after that session ends, unless that machine names your user in a list of users to end (\"KillOnlyUsers\"), which SmithAgents does not read.")]);
    // Set to, lingering, the manager answers: Fine.
    let fine = logout(Some(true), Some(true), Some(true), true, "linux");
    assert_eq!(fine, [line(Severity::Fine, "This machine is set to end users' processes at logout. Lingering is on, so SmithAgents starts the daemon outside the SSH session where \"systemd-run --user\" works there, and it keeps running after the session ends. SmithAgents does not read whether that setting leaves your user out.")]);
    // Set to, lingering, the manager does not answer: Warning.
    let warning = logout(Some(true), Some(true), Some(false), true, "linux");
    assert_eq!(warning, [line(Severity::Warning, "This machine is set to end users' processes at logout, and your user's service manager does not answer over SSH there, so the daemon is started inside the SSH session and may stop when that session closes. The next connect starts it again. SmithAgents does not read whether that setting leaves your user out.")]);
    // Set to, lingering, whether the manager answers not read: nothing is said of it.
    assert_eq!(logout(Some(true), Some(true), None, true, "linux"), []);
    // Set to, the user does not linger, or that was not read: Warning with the way out.
    for lingers in [Some(false), None] {
        let warning = logout(Some(true), lingers, None, true, "linux");
        assert_eq!(warning, [line(Severity::Warning, "This machine is set to end users' processes at logout, so the daemon may stop when the SSH session that started it closes; the next connect starts it again. To keep it running, run \"loginctl enable-linger\" there once, as that user: on most machines it needs no administrator; where it is refused, an administrator has to run it. From the next start, SmithAgents then starts the daemon outside the SSH session where \"systemd-run --user\" works there. SmithAgents never runs it and never changes that setting itself. SmithAgents does not read whether that setting leaves your user out.")]);
        for needle in [
            "loginctl enable-linger",
            "on most machines it needs no administrator",
            "SmithAgents does not read whether that setting leaves your user out.",
        ] {
            assert!(warning[0].text.contains(needle), "{needle}");
        }
        assert!(!warning[0].text.contains("needs root"));
        assert!(!warning[0].text.contains("needs an administrator"));
    }
    // Not asked, with a usable timeout: no line.
    assert_eq!(logout(None, None, None, true, "linux"), []);
    // Linux without a usable timeout: the line that says it was not checked. macOS: none.
    let not_checked = logout(None, None, None, false, "linux");
    assert_eq!(not_checked, [line(Severity::Fine, "Whether this machine ends a user's processes at logout was not checked: it has no \"timeout\" that takes \"-k\". Without one, SmithAgents starts the daemon inside the SSH session, so where the machine ends a user's processes at logout, the daemon stops when that session closes.")]);
    assert_eq!(logout(None, None, None, false, "macos"), []);
}

#[test]
fn the_port_is_this_runtimes_daemons_only_when_its_lockfile_says_so() {
    let with = bundles(true);
    let port =
        |listening: Option<bool>, running: Option<DaemonInfo>, runtime: &SshRuntime, open: bool| {
            let mut check = machine_check(DaemonFound::Found(this()), running);
            check.machine.port_listening = listening;
            let sections =
                check_sections("build box", runtime, open, &Ok(check), &with.roots, &this());
            lines(&sections, SMITHAGENTS_SECTION)
                .iter()
                .filter(|l| l.text.contains("ort 7443"))
                .cloned()
                .collect::<Vec<_>>()
        };
    let https = ssh();
    assert_eq!(
        port(Some(true), Some(info(Some(7443))), &https, false),
        [line(
            Severity::Fine,
            "Port 7443 is this runtime's daemon's."
        )]
    );
    // Listening, and no daemon of this runtime running: the port is someone else's.
    let in_use =
        "Port 7443 is already in use on build box. Choose another HTTPS port for this runtime.";
    assert_eq!(in_use, said(&RemoteError::PortInUse { port: 7443 }));
    assert_eq!(
        port(Some(true), None, &https, false),
        [line(Severity::Warning, in_use)]
    );
    // A daemon running with HTTPS on another port, or none: not this one's.
    assert_eq!(
        port(Some(true), Some(info(Some(7444))), &https, false),
        [line(Severity::Warning, in_use)]
    );
    assert_eq!(
        port(Some(true), Some(info(None)), &https, false),
        [line(Severity::Warning, in_use)]
    );
    // The open Workspace's runtime: the clause about Edit… follows.
    assert_eq!(
        port(Some(true), None, &https, true),
        [line(
            Severity::Warning,
            &format!("{in_use}{EDIT_ON_OPEN_TEXT}")
        )]
    );
    assert_eq!(
        port(Some(false), None, &https, false),
        [line(Severity::Fine, "Port 7443 is free there.")]
    );
    assert_eq!(port(None, None, &https, false), []);
    // The port-forward only: the daemon opens no port, so no port line.
    let mut forward = ssh();
    forward.data_path = DataPathChoice::PortForward;
    assert_eq!(port(Some(true), None, &forward, false), []);
    assert_eq!(port(Some(false), None, &forward, false), []);
}

#[test]
fn an_older_daemon_points_at_upgrade_on_its_row() {
    let with = bundles(true);
    let check = machine_check(DaemonFound::Found(older()), None);
    let sections = sections_of(&check, false, &with);
    let sentence = said(&RemoteError::Older {
        running: older(),
        needed: this(),
    });
    assert_eq!(
        lines(&sections, SMITHAGENTS_SECTION),
        [line(
            Severity::Blocker,
            &format!("{sentence} An install stops here; Upgrade… on this runtime's row replaces it, after asking.")
        )]
    );
    assert_eq!(
        UPGRADE_HINT,
        " Upgrade… on this runtime's row replaces it, after asking."
    );
    // Newer: the library's sentence alone.
    let sections = sections_of(
        &machine_check(DaemonFound::Found(newer()), None),
        false,
        &with,
    );
    assert_eq!(
        lines(&sections, SMITHAGENTS_SECTION),
        [line(
            Severity::Blocker,
            &said(&RemoteError::Newer {
                running: newer(),
                needed: this()
            })
        )]
    );
    // This app's: Fine, and "running" when a daemon runs.
    let sections = sections_of(
        &machine_check(DaemonFound::Found(this()), None),
        false,
        &with,
    );
    assert_eq!(
        lines(&sections, SMITHAGENTS_SECTION),
        [line(
            Severity::Fine,
            "This app's daemon (0.2.0, protocol 2) is installed there."
        )]
    );
    let running = machine_check(DaemonFound::Found(this()), Some(info(None)));
    let sections = sections_of(&running, false, &with);
    assert_eq!(
        lines(&sections, SMITHAGENTS_SECTION),
        [line(
            Severity::Fine,
            "This app's daemon (0.2.0, protocol 2) is installed there, and running."
        )]
    );
    // An unusable program, nothing running: a Warning, never a Blocker, an install replaces it.
}

#[test]
fn the_warnings_are_what_the_steps_show() {
    let with = bundles(true);
    let mut check = machine_check(DaemonFound::Found(this()), None);
    check.machine.tar = false; // no copy is needed: a Warning
    check.machine.free_bytes = Some(50_000_000);
    check.tools = Ok(Tools::default());
    let warnings = check_warnings("build box", &ssh(), false, &check, &with.roots, &this());
    assert_eq!(
        warnings,
        [
            "Only 50 MB free there; agents' worktrees need room.".to_owned(),
            said(&RemoteError::NoTar),
            git_missing_text("build box"),
            no_agent_program_text("build box"),
        ]
    );
    let good = machine_check(DaemonFound::Missing, None);
    assert!(check_warnings("build box", &ssh(), false, &good, &with.roots, &this()).is_empty());
}

#[test]
fn every_sentence_the_app_has_is_called_never_copied() {
    let with = bundles(false);
    let mut check = machine_check(DaemonFound::Missing, None);
    check.check.os = "freebsd".into();
    check.check.arch = "riscv64".into();
    check.machine.tar = false;
    check.machine.writable = Some(false);
    check.machine.free_bytes = Some(2_000_000_000);
    let sections = sections_of(&check, false, &with);
    let kind = machine_kind_text("freebsd", "riscv64");
    assert!(
        has_line(&sections, MACHINE_SECTION, &kind),
        "{kind} is in a line"
    );
    let no_bundle = RemoteError::NoBundle {
        os: "freebsd".into(),
        arch: "riscv64".into(),
        folder: Some(with.roots.daemons_dir.join("freebsd-riscv64")),
    };
    assert_eq!(
        find_line(&sections, MACHINE_SECTION, "There is no SmithAgents daemon").text,
        said(&no_bundle)
    );
    assert_eq!(
        find_line(&sections, MACHINE_SECTION, "free there").text,
        format!("{} free there.", size_text(2_000_000_000))
    );
    for error in [RemoteError::NoTar, RemoteError::NotWritable] {
        assert_eq!(
            find_line(&sections, MACHINE_SECTION, &said(&error)).text,
            said(&error)
        );
    }
}

#[test]
fn what_the_machine_said_is_shown_clean() {
    let with = bundles(true);
    let machine_answer = |login: &str, other: Option<&str>| {
        let mut text = String::from(
            "smithagents_check=1\nos=linux\narch=x86_64\nhome=/path/to/home/.smithagents\ndaemon=\nrunning=0\nsmithagents_machine=1\ntar=1\nhome_exists=1\ntimeout=1\n",
        );
        text.push_str(&format!("login_shell={login}\n"));
        if let Some(name) = other {
            text.push_str(&format!(
                "bin=other\nbin_daemon=1\nbin_others=1\nbin_other={name}\n"
            ));
        }
        text
    };
    let tools_answer = |git: &str| {
        format!("smithagents_tools=1\ngit=/usr/bin/git\ngit_version={git}\nmise=\nclaude=\nagy=\ncodex=\n")
    };
    // A hidden character and a line break in each text the other machine says.
    let dirty_shell = "/bin/ba\u{202e}sh\rrm -rf\u{2028}x";
    let dirty_version = "git version 2.43.0\u{202e}\rinjected\u{2028}words";
    let dirty_entry = "stray\u{202e}name\rhere";
    let (check, machine) = parse_machine(&machine_answer(dirty_shell, Some(dirty_entry))).unwrap();
    let tools = parse_tools(&tools_answer(dirty_version)).unwrap();
    let mut checked = machine_check(DaemonFound::Missing, None);
    checked.check = check;
    checked.machine = machine;
    checked.tools = Ok(tools);
    let sections = sections_of(&checked, false, &with);
    assert_clean(&sections);
    assert!(has_line(
        &sections,
        MACHINE_SECTION,
        "your login shell is /bin/ba sh rm -rf x."
    ));
    assert!(has_line(&sections, TOOLS_SECTION, "git 2.43.0"));
    assert!(has_line(&sections, MACHINE_SECTION, "\"stray name here\""));
    assert_clean(&[CheckSectionVm {
        title: "machine text",
        lines: vec![line(Severity::Fine, &machine_text(&checked))],
    }]);
    // A version line with no version word in it is shown whole, as it was
    // cleaned.
    let whole_line = "git from source\u{202e}\rinjected\u{2028}words";
    let mut whole = machine_check(DaemonFound::Missing, None);
    whole.tools = Ok(parse_tools(&tools_answer(whole_line)).unwrap());
    let sections = sections_of(&whole, false, &with);
    assert_clean(&sections);
    assert_eq!(
        lines(&sections, TOOLS_SECTION)[0],
        line(Severity::Fine, "git git from source injected words")
    );
    assert_eq!(
        machine_text(&whole),
        "Linux x86_64 · git git from source injected words"
    );
    // The kind: hidden characters and a line break in os and arch.
    let mut odd = machine_check(DaemonFound::Missing, None);
    odd.check.os = "free\u{202e}bsd\r".into();
    odd.check.arch = "ri\u{2028}scv".into();
    let sections = sections_of(&odd, false, &with);
    assert_clean(&sections);
    assert_clean(&[CheckSectionVm {
        title: "machine text",
        lines: vec![line(Severity::Fine, &machine_text(&odd))],
    }]);
}

#[test]
fn the_time_and_the_names_read_as_said() {
    assert_eq!(elapsed_text(Duration::from_millis(12_900)), "12 s");
    assert_eq!(elapsed_text(Duration::from_secs(0)), "0 s");
    assert_eq!(elapsed_text(Duration::from_secs(59)), "59 s");
    assert_eq!(elapsed_text(Duration::from_secs(60)), "1 min 0 s");
    assert_eq!(elapsed_text(Duration::from_secs(65)), "1 min 5 s");
    let t = Instant::now();
    assert_eq!(
        check_running_text(false, t, t + Duration::from_secs(3)),
        "Connect over SSH · 3 s"
    );
    assert_eq!(
        check_running_text(true, t, t + Duration::from_secs(9)),
        "Check the machine · 9 s"
    );
    // A clock that went back never makes a negative time.
    assert_eq!(
        check_running_text(true, t + Duration::from_secs(5), t),
        "Check the machine · 0 s"
    );
    assert_eq!(
        line_label(&CheckLineVm {
            severity: Severity::Warning,
            text: "x".into()
        }),
        "Warning: x"
    );
    for (severity, label) in [
        (Severity::Fine, "Fine: x"),
        (Severity::Blocker, "Blocker: x"),
    ] {
        assert_eq!(line_label(&line(severity, "x")), label);
    }
    assert_eq!(
        check_button_label("build box"),
        "Check the machine of build box"
    );
    assert_eq!(
        check_again_label("build box"),
        "Check the machine of build box again"
    );
    assert_eq!(check_title("build box"), "Check the machine: build box");
    assert_eq!(CHECK_LABEL, "Check the machine");
    assert_eq!(CHECK_AGAIN_LABEL, "Check again");
    assert_eq!(SSH_STEP, "Connect over SSH");
}
