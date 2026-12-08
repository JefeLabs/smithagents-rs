//! The clone's git steps, with the real git against a bare repository on disk.
mod common;

use std::time::Duration;

use common::clone::{Answer, Call, World, ADDRESS, BAD_HOOK};
use smithagents_server::git::{
    prepare_clone, with_git_program, CloneError, CloneFolder, GitError, HooksOff,
};
use smithagents_test_support::shell_script;

/// The folder `name` of the world made, then steps 1 to 3 of its clone, through the world's
/// stand-in.
async fn run_prepare(w: &World, name: &str) -> Result<HooksOff, CloneError> {
    let folder = CloneFolder::make(&w.path(name))
        .await
        .unwrap_or_else(|e| panic!("the folder was not made: {e:?}"));
    with_git_program(
        w.git.clone(),
        prepare_clone(&folder, &w.templates(), ADDRESS, Duration::from_secs(60)),
    )
    .await
}

#[tokio::test]
async fn the_check_runs_inside_the_new_repository_before_anything_is_fetched() {
    for (real, version) in common::clone::gits() {
        let w = World::new(&real, &version);
        w.remote("trunk");
        let got = run_prepare(&w, "alpha").await;
        assert!(got.is_ok(), "{version}: {got:?}");
        let dir = w.path("alpha");
        assert_eq!(
            w.git_out(&dir, &["config", "--get", "remote.origin.url"]),
            ADDRESS
        );
        assert_eq!(
            w.git_out(&dir, &["config", "--get", "remote.origin.fetch"]),
            "+refs/heads/*:refs/remotes/origin/*"
        );
        let left = std::fs::read_dir(w.templates()).map(Iterator::count);
        assert_eq!(left.ok(), Some(0), "{version}: the template is left");
        let calls = w.calls();
        let subs: Vec<&str> = calls.iter().map(Call::sub).collect();
        assert!(
            !subs.contains(&"ls-remote") && !subs.contains(&"fetch"),
            "{version}: {subs:?}"
        );
        assert!(
            calls
                .iter()
                .all(|c| c.token == "none" && !c.args.iter().any(|a| a.starts_with("credential."))),
            "{version}: a call held a credential"
        );
        let init = calls
            .iter()
            .find(|c| c.sub() == "init")
            .unwrap_or_else(|| panic!("{version}: no init: {subs:?}"));
        let template = format!("--template={}", w.templates().display());
        assert!(
            init.args.iter().any(|a| a.starts_with(&template)),
            "{version}: {:?}",
            init.args
        );
        assert_eq!(init.pwd, dir, "{version}: init ran elsewhere");
        if w.runs_hooks_from_configuration() {
            let origin_set = calls
                .iter()
                .position(|c| c.holds("remote.origin.fetch"))
                .unwrap_or_else(|| panic!("{version}: origin was not set: {subs:?}"));
            let asked = subs
                .iter()
                .position(|s| *s == "hook")
                .unwrap_or_else(|| panic!("{version}: no hook was asked about: {subs:?}"));
            assert!(
                asked > origin_set,
                "{version}: the question came before origin was set"
            );
            // Only the read before `init` runs elsewhere: in the empty template folder.
            let inside = calls
                .iter()
                .filter(|c| matches!(c.sub(), "hook" | "config"))
                .all(|c| c.pwd == dir || c.pwd.starts_with(w.templates()));
            assert!(inside, "{version}: a check ran outside the new repository");
            let hook = calls.iter().find(|c| c.sub() == "hook");
            assert!(
                hook.is_some_and(|c| c.pwd == dir),
                "{version}: the question was not asked inside the new repository"
            );
        }
    }
}

#[tokio::test]
async fn the_owners_template_is_not_copied() {
    for (real, version) in common::clone::gits() {
        let w = World::new(&real, &version);
        w.remote("trunk");
        let mark = w.path("ran");
        let owners = w.path("owners-template");
        std::fs::create_dir_all(owners.join("hooks"))
            .unwrap_or_else(|e| panic!("no template folder: {e}"));
        shell_script(
            &owners.join("hooks/reference-transaction"),
            &format!(": > '{}'", mark.display()),
        );
        w.file("owners-template/info/exclude", "owner\n");
        w.config(&format!("[init]\n\ttemplateDir = {}\n", owners.display()));
        if let Err(e) = run_prepare(&w, "alpha").await {
            panic!("{version}: {e:?}");
        }
        let dir = w.path("alpha");
        assert!(
            !dir.join(".git/hooks/reference-transaction").exists(),
            "{version}: the owner's template was copied"
        );
        let exclude = std::fs::read_to_string(dir.join(".git/info/exclude")).unwrap_or_default();
        assert!(!exclude.contains("owner"), "{version}: {exclude}");
        assert!(!mark.exists(), "{version}: the owner's hook ran");
    }
}

#[tokio::test]
async fn a_hook_the_check_cannot_switch_off_refuses_before_the_host_is_reached() {
    for (real, version) in common::clone::gits() {
        for case in [
            "a name no argument can hold",
            "git says it would run",
            "none",
        ] {
            let w = World::new(&real, &version);
            w.remote("trunk");
            match case {
                "a name no argument can hold" => w.config(BAD_HOOK),
                "git says it would run" => w.answer(Answer::HookListEnabled),
                _ => {}
            }
            let got = run_prepare(&w, "alpha").await;
            if w.runs_hooks_from_configuration() && case != "none" {
                assert!(
                    matches!(got, Err(CloneError::HooksWouldRun)),
                    "{version}, {case}: {got:?}"
                );
            } else {
                assert!(got.is_ok(), "{version}, {case}: {got:?}");
            }
            if w.runs_hooks_from_configuration() && case == "a name no argument can hold" {
                // The name is in the global file, which the read before `init` sees.
                let calls = w.calls();
                assert!(
                    calls
                        .iter()
                        .any(|c| c.sub() == "config" && c.pwd.starts_with(w.templates())),
                    "{version}: the read before init was not recorded"
                );
                assert!(
                    calls.iter().all(|c| c.sub() != "init"),
                    "{version}: init ran before the refusal"
                );
            }
            for call in w.calls() {
                assert!(
                    !["ls-remote", "fetch"].contains(&call.sub()),
                    "{version}, {case}: {:?}",
                    call.args
                );
                assert_eq!(call.token, "none", "{version}, {case}");
                assert!(
                    !call.args.iter().any(|a| a.starts_with("credential.")),
                    "{version}, {case}: {:?}",
                    call.args
                );
            }
        }
    }
}

#[tokio::test]
async fn a_hook_defined_only_for_the_new_folder_is_seen() {
    const ONLY_HERE: &str =
        "[hook \"only-here\"]\n\tevent = reference-transaction\n\tcommand = true\n";
    for (real, version) in common::clone::gits() {
        for included in [BAD_HOOK, ONLY_HERE] {
            let w = World::new(&real, &version);
            w.remote("trunk");
            let include = w.file("only-here.inc", included);
            w.config(&format!(
                "[includeIf \"gitdir:{}/\"]\n\tpath = {}\n",
                w.path("alpha").display(),
                include.display()
            ));
            let got = run_prepare(&w, "alpha").await;
            if !w.runs_hooks_from_configuration() {
                assert!(got.is_ok(), "{version}: {got:?}");
            } else if included == BAD_HOOK {
                assert!(
                    matches!(got, Err(CloneError::HooksWouldRun)),
                    "{version}: {got:?}"
                );
            } else {
                let hooks = got.unwrap_or_else(|e| panic!("{version}: {e:?}"));
                assert!(
                    format!("{hooks:?}").contains("hook.only-here.enabled=false"),
                    "{version}: {hooks:?}"
                );
                let beta = run_prepare(&w, "beta")
                    .await
                    .unwrap_or_else(|e| panic!("{version}: {e:?}"));
                assert!(
                    !format!("{beta:?}").contains("only-here"),
                    "{version}: {beta:?}"
                );
            }
        }
    }
}

#[tokio::test]
async fn a_validly_named_hook_is_switched_off_in_the_calls_that_set_origin() {
    for (real, version) in common::clone::gits() {
        let w = World::new(&real, &version);
        w.remote("trunk");
        w.config("[hook \"global-one\"]\n\tevent = reference-transaction\n\tcommand = true\n");
        let got = run_prepare(&w, "alpha").await;
        assert!(got.is_ok(), "{version}: {got:?}");
        if w.runs_hooks_from_configuration() {
            let calls = w.calls();
            let sets: Vec<&Call> = calls
                .iter()
                .filter(|c| c.holds("remote.origin.url") || c.holds("remote.origin.fetch"))
                .collect();
            assert_eq!(sets.len(), 2, "{version}: the calls that set origin");
            for call in sets {
                assert!(
                    call.holds("hook.global-one.enabled=false"),
                    "{version}: {:?}",
                    call.args
                );
            }
        }
    }
}

#[tokio::test]
async fn what_a_refused_clone_made_is_taken_back() {
    for (real, version) in common::clone::gits() {
        let w = World::new(&real, &version);
        w.remote("trunk");
        w.config(BAD_HOOK);
        let folder = CloneFolder::make(&w.path("a/b/c"))
            .await
            .unwrap_or_else(|e| panic!("{version}: {e:?}"));
        assert!(w.path("a/b/c").is_dir());
        let got = with_git_program(
            w.git.clone(),
            prepare_clone(&folder, &w.templates(), ADDRESS, Duration::from_secs(60)),
        )
        .await;
        assert_eq!(
            matches!(got, Err(CloneError::HooksWouldRun)),
            w.runs_hooks_from_configuration(),
            "{version}: {got:?}"
        );
        folder.take_back().await;
        assert!(
            !w.path("a").exists(),
            "{version}: the folders the clone made are left"
        );

        std::fs::create_dir(w.path("empty")).unwrap_or_else(|e| panic!("no folder: {e}"));
        let folder = CloneFolder::make(&w.path("empty"))
            .await
            .unwrap_or_else(|e| panic!("{version}: {e:?}"));
        let keep = w.file("outside/keep", "keep");
        std::os::unix::fs::symlink(w.path("outside"), w.path("empty/out"))
            .unwrap_or_else(|e| panic!("no link: {e}"));
        folder.take_back().await;
        let left = std::fs::read_dir(w.path("empty")).map(Iterator::count);
        assert_eq!(left.ok(), Some(0), "{version}");
        assert!(keep.is_file(), "{version}: the take-back followed a link");
    }
}

#[tokio::test]
async fn a_folder_that_holds_something_or_climbs_is_refused_and_nothing_is_made() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("no scratch folder: {e}"));
    let root = tmp
        .path()
        .canonicalize()
        .unwrap_or_else(|e| panic!("no canonical path: {e}"));
    std::fs::create_dir(root.join("full")).unwrap_or_else(|e| panic!("no folder: {e}"));
    std::fs::write(root.join("full/x"), "x").unwrap_or_else(|e| panic!("no file: {e}"));
    std::fs::write(root.join("file"), "x").unwrap_or_else(|e| panic!("no file: {e}"));
    for name in ["full", "file"] {
        assert!(
            matches!(
                CloneFolder::make(&root.join(name)).await,
                Err(GitError::FolderNotEmpty(_))
            ),
            "{name}"
        );
    }
    let Err(GitError::Io(e)) = CloneFolder::make(&root.join("missing/../x")).await else {
        panic!("a path with `..` was taken");
    };
    assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput);
    assert!(!root.join("missing").exists() && !root.join("x").exists());
}
