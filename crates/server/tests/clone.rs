//! The clone's git steps, with the real git against a bare repository on disk.
mod common;

use std::path::PathBuf;
use std::time::Duration;

use common::clone::{
    credential, files_holding_token, Answer, Call, World, ADDRESS, BAD_HOOK, TOKEN, USER,
};
use smithagents_server::git::{
    clone_into, helper_config, prepare_clone, validate_repo, with_git_program, CloneError,
    CloneFolder, GitError, HooksOff,
};
use smithagents_server::secrets::GitCredential;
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

/// The folder `name` of the world made, then the whole clone (steps 1 to 6), through the
/// world's stand-in.
async fn run_clone(
    w: &World,
    name: &str,
    credential: Option<&GitCredential>,
    within: Duration,
) -> Result<(), CloneError> {
    run_clone_to(w, name, ADDRESS, credential, within).await
}

/// [`run_clone`] for `address`.
async fn run_clone_to(
    w: &World,
    name: &str,
    address: &str,
    credential: Option<&GitCredential>,
    within: Duration,
) -> Result<(), CloneError> {
    let folder = CloneFolder::make(&w.path(name))
        .await
        .unwrap_or_else(|e| panic!("the folder was not made: {e:?}"));
    with_git_program(
        w.git.clone(),
        clone_into(&folder, &w.templates(), address, credential, within),
    )
    .await
}

#[tokio::test]
async fn a_credentialed_clone_goes_on_only_when_git_names_the_address_itself() {
    // The form git takes silently: its `-c` key is split at the `=` and a different key is set.
    let with_equals = ADDRESS.replace("alpha.git", "alpha.v=2.git");
    assert_ne!(with_equals, ADDRESS);
    // What git is made to print for `ls-remote --get-url` (`None`: git's own answer, from a
    // home with no rewrite), and the address the clone is for.
    let cases: [(&str, Option<Answer>, &str); 7] = [
        (
            "another URL",
            Some(Answer::GetUrl(
                "https://git.example.com/other/alpha.git\n".into(),
            )),
            ADDRESS,
        ),
        (
            "user info",
            Some(Answer::GetUrl(
                "https://u:t@git.example.com/octo/alpha.git\n".into(),
            )),
            ADDRESS,
        ),
        ("nothing", Some(Answer::GetUrl(String::new())), ADDRESS),
        (
            "two lines",
            Some(Answer::GetUrl(format!("{ADDRESS}\n{ADDRESS}\n"))),
            ADDRESS,
        ),
        (
            "a name holding `=`",
            Some(Answer::GetUrl(format!("{with_equals}\n"))),
            ADDRESS,
        ),
        ("an address holding `=`", None, &with_equals),
        // The address, one line, as the control gets it, but the question exits 1.
        (
            "a question that fails",
            Some(Answer::GetUrlFailing(format!("{ADDRESS}\n"))),
            ADDRESS,
        ),
    ];
    for (real, version) in common::clone::gits() {
        // The control: a real git is asked, from a home with no rewrite, and names the address
        // back; the clone goes through and fetches.
        let w = World::new(&real, &version);
        w.remote("trunk");
        let got = run_clone(&w, "alpha", Some(&credential()), Duration::from_secs(60)).await;
        assert!(got.is_ok(), "{version}: control: {got:?}");
        let calls = w.calls();
        assert!(
            calls.iter().any(|c| c.sub() == "get-url") && calls.iter().any(|c| c.sub() == "fetch"),
            "{version}: the control did not ask and fetch"
        );
        for (what, answer, address) in &cases {
            let w = World::new(&real, &version);
            w.remote("trunk");
            if let Some(answer) = answer {
                w.answer(answer.clone());
            }
            let got = run_clone_to(
                &w,
                "alpha",
                address,
                Some(&credential()),
                Duration::from_secs(60),
            )
            .await;
            // A question that fails has its own error: nothing was changed that git named.
            let as_planned = if *what == "a question that fails" {
                matches!(got, Err(CloneError::AddressNotRead))
            } else {
                matches!(got, Err(CloneError::AddressNotUsable))
            };
            assert!(as_planned, "{version}, {what}: {got:?}");
            let calls = w.calls();
            assert!(
                calls.iter().any(|c| c.sub() == "get-url"),
                "{version}, {what}: git was not asked"
            );
            // Nothing reached the host, and no call held the credential, so no helper was asked.
            assert!(
                !calls
                    .iter()
                    .any(|c| ["ls-remote", "fetch"].contains(&c.sub())),
                "{version}, {what}: a call reached for the host"
            );
            assert!(
                calls.iter().all(|c| c.token == "none"),
                "{version}, {what}: a call held the credential"
            );
        }
    }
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
                    "{version}, {case}: the {} call reached the host",
                    call.sub()
                );
                assert_eq!(call.token, "none", "{version}, {case}");
                assert!(
                    !call.args.iter().any(|a| a.starts_with("credential.")),
                    "{version}, {case}: the {} call holds a credential setting",
                    call.sub()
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

#[tokio::test]
async fn a_clone_leaves_the_repository_as_git_clone_does() {
    // `trunk` is not the world's `init.defaultBranch` (`main`); `main` is, as on most machines.
    for (real, version) in common::clone::gits() {
        for (branch, credential) in [
            ("trunk", None),
            ("trunk", Some(credential())),
            ("main", None),
        ] {
            let w = World::new(&real, &version);
            w.remote(branch);
            let dir = w.path("alpha");
            run_clone(&w, "alpha", credential.as_ref(), Duration::from_secs(60))
                .await
                .unwrap_or_else(|e| panic!("{version}, {branch}: {e:?}"));
            let info = with_git_program(w.git.clone(), validate_repo(&dir))
                .await
                .unwrap_or_else(|e| panic!("{e:?}"));
            assert_eq!(info.default_branch, branch, "{version}");
            assert_eq!(
                w.git_out(&dir, &["symbolic-ref", "HEAD"]),
                format!("refs/heads/{branch}")
            );
            assert_eq!(
                w.git_out(
                    &dir,
                    &["config", "--get", &format!("branch.{branch}.remote")]
                ),
                "origin"
            );
            assert_eq!(
                w.git_out(
                    &dir,
                    &["config", "--get", &format!("branch.{branch}.merge")]
                ),
                format!("refs/heads/{branch}")
            );
            assert_eq!(
                w.git_out(&dir, &["symbolic-ref", "refs/remotes/origin/HEAD"]),
                format!("refs/remotes/origin/{branch}")
            );
            let other = w.git_out(
                &dir,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    "refs/remotes/origin/other",
                ],
            );
            assert_eq!(other.len(), 40, "{version}");
            assert_eq!(
                w.git_out(&dir, &["rev-parse", "v1^{commit}"]),
                w.git_out(&dir, &["rev-parse", branch])
            );
            assert_eq!(w.git_out(&dir, &["status", "--porcelain"]), "");
            assert!(dir.join("README").is_file(), "{version}");
            let config = std::fs::read_to_string(dir.join(".git/config"))
                .unwrap_or_else(|e| panic!("no repository configuration: {e}"));
            assert!(
                !config.contains("credential") && !config.contains(TOKEN),
                "{version}: the repository's configuration holds a credential"
            );
            let url = w.git_out(&dir, &["config", "--get", "remote.origin.url"]);
            assert!(
                url == ADDRESS,
                "{version}: remote.origin.url is not the address"
            );
            // The stand-in's own script holds the token to compare with: only the clone's
            // folder and the templates are scanned. Controls: the scan finds the script
            // under the world's root, and the templates folder is there to be scanned.
            assert!(
                !files_holding_token(&w.root).is_empty(),
                "{version}: the scan finds nothing where the token is"
            );
            assert!(w.templates().is_dir(), "{version}: no templates folder");
            assert_eq!(
                files_holding_token(&dir),
                Vec::<PathBuf>::new(),
                "{version}"
            );
            assert_eq!(
                files_holding_token(&w.templates()),
                Vec::<PathBuf>::new(),
                "{version}"
            );
        }
    }
}

/// What a call that reaches the host holds: the credential by name, no prompt, the helper's
/// pair, and the settings that verify the host's certificate.
fn check_carried(version: &str, call: &Call) {
    let (token, user, prompt, askpass) = (
        call.token.as_str(),
        call.user.as_str(),
        call.prompt.as_str(),
        call.askpass.as_str(),
    );
    assert!(
        token == "given",
        "{version}: the {} call lacks the token variable",
        call.sub()
    );
    assert!(
        user == USER,
        "{version}: the {} call's user variable is not the credential's",
        call.sub()
    );
    assert!(
        prompt == "0" && askpass.is_empty(),
        "{version}: the {} call may prompt",
        call.sub()
    );
    let sub_at = call
        .args
        .iter()
        .position(|a| a == call.sub())
        .unwrap_or_else(|| panic!("{version}: no subcommand"));
    assert!(
        call.args[sub_at - 4..sub_at] == helper_config("git.example.com"),
        "{version}: the {} call's helper pair is not the product's",
        call.sub()
    );
    // The host's certificate is checked, for the address itself too.
    assert!(
        call.holds("http.sslVerify=true") && call.holds(&format!("http.{ADDRESS}.sslVerify=true")),
        "{version}: the {} call does not verify the host's certificate",
        call.sub()
    );
}

/// The checks of the calls of a clone made with `given`: the credential is in the two calls
/// that reach the host, by name, and in no other; every call of steps 2 to 5 went through
/// the one builder.
fn check_credential_calls(version: &str, calls: &[Call], given: bool) {
    let subs: Vec<&str> = calls.iter().map(Call::sub).collect();
    let position = |name: &str| {
        subs.iter()
            .position(|s| *s == name)
            .unwrap_or_else(|| panic!("{version}: no {name}: {subs:?}"))
    };
    let (reach, fetch) = (position("ls-remote"), position("fetch"));
    // With a credential, git is first asked for the URL it uses (no host reached); with
    // none, it is not asked.
    assert_eq!(
        subs.contains(&"get-url"),
        given,
        "{version}: the question about origin's URL: {subs:?}"
    );
    if given {
        assert!(
            position("get-url") < reach,
            "{version}: the URL was asked after the host was reached"
        );
    }
    assert_eq!(
        &subs[reach + 1..fetch],
        ["check-ref-format"],
        "{version}: {subs:?}"
    );
    for (at, call) in calls.iter().enumerate() {
        assert!(
            call.args.iter().all(|a| !a.contains(TOKEN)),
            "{version}: the {} call holds the token in its arguments",
            call.sub()
        );
        // Every call that holds the token variable may use https and nothing else; a call
        // `clone_command` builds that holds none (it holds `protocol.http.allow=never`) runs
        // without the variable. The strict reads and the fill keep an inherited value, so
        // they are not asserted.
        if call.token != "none" {
            assert!(
                call.allow == "https",
                "{version}: the {} call's GIT_ALLOW_PROTOCOL is not https",
                call.sub()
            );
        } else if call.args.iter().any(|a| a == "protocol.http.allow=never") {
            assert!(
                call.allow == "<unset>",
                "{version}: the {} call's GIT_ALLOW_PROTOCOL is not unset",
                call.sub()
            );
        }
        if given && (at == reach || at == fetch) {
            check_carried(version, call);
        } else {
            assert!(
                !call.args.iter().any(|a| a.contains("sslVerify")),
                "{version}: the {} call holds a verification setting",
                call.sub()
            );
            assert!(
                call.token == "none",
                "{version}: the {} call holds a token variable",
                call.sub()
            );
            assert!(
                !call.args.iter().any(|a| a.starts_with("credential.")),
                "{version}: the {} call holds a credential setting",
                call.sub()
            );
        }
    }
    let init = position("init");
    let set_head = subs
        .iter()
        .rposition(|s| *s == "symbolic-ref")
        .unwrap_or_else(|| panic!("{version}: no symbolic-ref"));
    for call in &calls[init..=set_head] {
        assert!(
            call.global == "<unset>",
            "{version}: the {} call could read GIT_CONFIG_GLOBAL",
            call.sub()
        );
        // Only the one builder adds this: every call of steps 2 to 5 went through it.
        assert!(
            call.holds("core.hooksPath=/dev/null"),
            "{version}: the {} call lacks the isolated settings",
            call.sub()
        );
        // Every call but the strict read (local files only) went through `clone_command`.
        if !call.holds("--name-only") {
            assert!(
                call.holds("protocol.http.allow=never"),
                "{version}: the {} call allows plain http",
                call.sub()
            );
        }
    }
}

#[tokio::test]
async fn the_credential_is_only_in_the_two_calls_that_reach_the_host() {
    for (real, version) in common::clone::gits() {
        for given in [true, false] {
            let w = World::new(&real, &version);
            w.remote("trunk");
            let credential = given.then(credential);
            run_clone(&w, "alpha", credential.as_ref(), Duration::from_secs(60))
                .await
                .unwrap_or_else(|e| panic!("{version}: {e:?}"));
            check_credential_calls(&version, &w.calls(), given);
        }
    }
}

#[tokio::test]
async fn a_head_the_daemon_cannot_take_is_no_default_branch() {
    let oid = "0123456789abcdef0123456789abcdef01234567";
    for (real, version) in common::clone::gits() {
        for answer in [
            String::new(),
            format!("ref: refs/tags/v1\tHEAD\n{oid}\tHEAD\n"),
            format!("ref: refs/heads/-x\tHEAD\n{oid}\tHEAD\n"),
            format!("ref: refs/heads/+x\tHEAD\n{oid}\tHEAD\n"),
            format!("ref: refs/heads/a..b\tHEAD\n{oid}\tHEAD\n"),
            format!("ref: refs/heads/a~b\tHEAD\n{oid}\tHEAD\n"),
            format!("ref: refs/heads/a:b\tHEAD\n{oid}\tHEAD\n"),
            format!("ref: refs/heads/{}\tHEAD\n{oid}\tHEAD\n", "b".repeat(1025)),
            "ref: refs/heads/trunk\tHEAD\n".to_owned(),
        ] {
            let w = World::new(&real, &version);
            w.remote("trunk");
            w.answer(Answer::Head(answer.clone()));
            let got = run_clone(&w, "alpha", None, Duration::from_secs(60)).await;
            assert!(
                matches!(got, Err(CloneError::NoDefaultBranch)),
                "{version}, {answer:?}: {got:?}"
            );
            assert!(
                w.calls().iter().all(|c| c.sub() != "fetch"),
                "{version}, {answer:?}: fetched"
            );
            // A name the text checks let through is refused by git's own check, which ran.
            if answer.contains("a~b") || answer.contains("a:b") {
                assert!(
                    w.calls().iter().any(|c| c.sub() == "check-ref-format"),
                    "{version}, {answer:?}: git's check did not run"
                );
            }
        }
        // Control: a whole answer for the branch the host has does fetch.
        let w = World::new(&real, &version);
        w.remote("trunk");
        w.answer(Answer::Head(format!(
            "ref: refs/heads/trunk\tHEAD\n{oid}\tHEAD\n"
        )));
        let got = run_clone(&w, "alpha", None, Duration::from_secs(60)).await;
        assert!(got.is_ok(), "{version}: {got:?}");
        assert!(
            w.calls().iter().any(|c| c.sub() == "fetch"),
            "{version}: the control did not fetch"
        );
    }
}

#[tokio::test]
async fn a_head_the_fetch_did_not_bring_is_not_fetched_and_a_broken_repository_is_not() {
    let oid = "0123456789abcdef0123456789abcdef01234567";
    for (real, version) in common::clone::gits() {
        let w = World::new(&real, &version);
        w.remote("trunk");
        w.answer(Answer::Head(format!(
            "ref: refs/heads/gone\tHEAD\n{oid}\tHEAD\n"
        )));
        let got = run_clone(&w, "gone", None, Duration::from_secs(60)).await;
        match &got {
            Err(CloneError::Failed { line, not_found }) => {
                assert_eq!(line, "the host's default branch was not fetched");
                assert!(!not_found, "{version}");
            }
            _ => panic!("{version}: {got:?}"),
        }
        // Any other failure of `show-ref` is git's, not a branch that was not brought.
        w.answer(Answer::ShowRefBroken);
        let got = run_clone(&w, "broken", None, Duration::from_secs(60)).await;
        match &got {
            Err(CloneError::Failed { line, .. }) => {
                assert!(
                    line.contains("bad object"),
                    "{version}: the line is not git's"
                );
            }
            _ => panic!("{version}: {got:?}"),
        }
    }
}

#[tokio::test]
async fn a_refused_sign_in_and_a_missing_repository_are_told_apart() {
    for (real, version) in common::clone::gits() {
        let w = World::new(&real, &version);
        w.remote("trunk");
        // Control: a clone with no answer fetches once; the refusals below add no fetch.
        run_clone(&w, "fine", None, Duration::from_secs(60))
            .await
            .unwrap_or_else(|e| panic!("{version}: {e:?}"));
        let fetches = |w: &World| w.calls().iter().filter(|c| c.sub() == "fetch").count();
        assert_eq!(fetches(&w), 1, "{version}: the control did not fetch");
        w.answer(Answer::Refused);
        let got = run_clone(&w, "refused", Some(&credential()), Duration::from_secs(60)).await;
        assert!(
            matches!(got, Err(CloneError::Refused)),
            "{version}: {got:?}"
        );
        w.answer(Answer::Missing);
        let got = run_clone(&w, "missing", None, Duration::from_secs(60)).await;
        match &got {
            Err(CloneError::Failed {
                line,
                not_found: true,
            }) => {
                assert_eq!(
                    line,
                    "fatal: repository 'https://git.example.com/octo/alpha.git/' not found"
                );
            }
            _ => panic!("{version}: {got:?}"),
        }
        assert_eq!(fetches(&w), 1, "{version}: a refused call fetched");
    }
}

#[tokio::test]
async fn the_token_is_masked_in_what_is_kept() {
    for (real, version) in common::clone::gits() {
        for answer in [Answer::Leaky, Answer::FetchLeaky] {
            let w = World::new(&real, &version);
            w.remote("trunk");
            w.answer(answer);
            let got = run_clone(&w, "alpha", Some(&credential()), Duration::from_secs(60)).await;
            match &got {
                Err(CloneError::Failed { line, .. }) => {
                    assert!(!line.contains(TOKEN), "{version}: the token was kept");
                    assert!(
                        line.contains("[SMITHAGENTS_GIT_TOKEN]"),
                        "{version}: the mark is missing"
                    );
                }
                _ => panic!("{version}: {got:?}"),
            }
        }
    }
}

#[tokio::test]
async fn a_fetch_the_host_refuses_is_a_refused_sign_in() {
    for (real, version) in common::clone::gits() {
        let w = World::new(&real, &version);
        w.remote("trunk");
        w.answer(Answer::FetchRefused);
        let got = run_clone(&w, "alpha", Some(&credential()), Duration::from_secs(60)).await;
        assert!(
            matches!(got, Err(CloneError::Refused)),
            "{version}: {got:?}"
        );
        assert!(
            w.calls().iter().any(|c| c.sub() == "fetch"),
            "{version}: the fetch did not run"
        );
    }
}

/// Whether the process `pid` is still there (`kill -0`).
fn process_is_there(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[tokio::test]
async fn a_clone_that_does_not_finish_in_its_time_is_stopped() {
    let (real, version) = common::clone::gits().remove(0);
    let w = World::new(&real, &version);
    w.remote("trunk");
    w.answer(Answer::Slow);
    let started = std::time::Instant::now();
    // Long enough that a loaded machine's dozen git starts before the fetch do not spend it.
    let got = run_clone(&w, "alpha", None, Duration::from_secs(20)).await;
    assert!(
        matches!(got, Err(CloneError::TimedOut)),
        "{version}: {got:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "{:?}",
        started.elapsed()
    );
    // The fetch that was waiting is killed (it would otherwise run for a minute): the poll
    // sleeps on the runtime, which reaps it.
    let pid = w
        .waiting_pid()
        .unwrap_or_else(|| panic!("{version}: no call waited"));
    let mut waited = 0;
    while process_is_there(pid) && waited < 50 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        waited += 1;
    }
    assert!(
        !process_is_there(pid),
        "{version}: the slow call is still running"
    );
}

#[tokio::test]
async fn the_whole_clone_is_bound_by_its_time_not_only_each_call() {
    let (real, version) = common::clone::gits().remove(0);
    let w = World::new(&real, &version);
    w.remote("trunk");
    // `ls-remote` and the fetch each take about 3 s: each is inside 5 s, the two are not. A
    // bound on each call alone lets the clone end well; only the whole's gives `TimedOut`.
    w.answer(Answer::Delayed);
    let got = run_clone(&w, "alpha", None, Duration::from_secs(5)).await;
    assert!(
        matches!(got, Err(CloneError::TimedOut)),
        "{version}: {got:?}"
    );
}

#[tokio::test]
async fn a_validly_named_hook_never_runs_in_a_clone_with_a_credential() {
    for (real, version) in common::clone::gits() {
        let w = World::new(&real, &version);
        w.remote("trunk");
        let marks = w.path("marks");
        w.config(&format!(
            "[hook \"global-one\"]\n\tevent = reference-transaction\n\tcommand = echo ran >> '{}'\n",
            marks.display()
        ));
        let dir = w.path("alpha");
        run_clone(&w, "alpha", Some(&credential()), Duration::from_secs(60))
            .await
            .unwrap_or_else(|e| panic!("{version}: {e:?}"));
        assert!(!marks.exists(), "{version}: a hook ran during the clone");
        let calls = w.calls();
        let first = calls
            .iter()
            .position(|c| c.sub() == "get-url")
            .unwrap_or_else(|| panic!("{version}: no get-url"));
        let last = calls
            .iter()
            .rposition(|c| c.sub() == "symbolic-ref")
            .unwrap_or_else(|| panic!("{version}: no symbolic-ref"));
        if w.runs_hooks_from_configuration() {
            // The `get-url` question is covered by its arguments only: the stand-in answers it
            // from a home with no configuration, and `ls-remote --get-url` makes no reference
            // transaction, so it can run no hook. Every later call also runs under the world's
            // home, so the marks above cover them.
            for call in &calls[first..=last] {
                assert!(
                    call.holds("hook.global-one.enabled=false"),
                    "{version}: the {} call does not switch the hook off by name",
                    call.sub()
                );
            }
            // Control: the same hook, with no switches, runs.
            w.git_out(&dir, &["update-ref", "refs/heads/probe", "HEAD"]);
            assert!(marks.exists(), "{version}: the hook is not live");
        }
    }
}

#[tokio::test]
async fn a_hook_for_the_new_branch_runs_neither_in_step_five_nor_in_the_fill() {
    for (real, version) in common::clone::gits() {
        for bad in [false, true] {
            let w = World::new(&real, &version);
            w.remote("trunk");
            let marks = w.path("marks");
            let hooks = if bad {
                // A hook no argument can name, which would write the marks were it to run.
                format!(
                    "[hook \"bad name\"]\n\tevent = reference-transaction\n\tcommand = pwd >> '{}'\n",
                    marks.display()
                )
            } else {
                format!(
                    "[hook \"on-trunk\"]\n\tevent = reference-transaction\n\tcommand = pwd >> '{0}'\n[hook \"on-trunk-index\"]\n\tevent = post-index-change\n\tcommand = pwd >> '{0}'\n",
                    marks.display()
                )
            };
            let include = w.file("on-trunk.inc", &hooks);
            w.config(&format!(
                "[includeIf \"onbranch:trunk\"]\n\tpath = {}\n",
                include.display()
            ));
            let got = run_clone(&w, "alpha", None, Duration::from_secs(60)).await;
            let calls = w.calls();
            let reset = calls.iter().position(|c| c.sub() == "reset");
            let set_head = calls
                .iter()
                .rposition(|c| c.sub() == "symbolic-ref")
                .unwrap_or_else(|| panic!("{version}: no symbolic-ref"));
            assert!(
                calls[..=set_head]
                    .iter()
                    .all(|c| !c.args.iter().any(|a| a.contains("on-trunk"))),
                "{version}: step 5 read the new branch's configuration"
            );
            if !w.runs_hooks_from_configuration() {
                assert!(got.is_ok(), "{version}: {got:?}");
            } else if bad {
                assert!(
                    matches!(got, Err(CloneError::HooksWouldRun)),
                    "{version}: {got:?}"
                );
                assert!(
                    calls.iter().any(|c| c.sub() == "fetch"),
                    "{version}: refused before the fetch"
                );
                assert_eq!(reset, None, "{version}: the fill ran");
            } else {
                assert!(got.is_ok(), "{version}: {got:?}");
                let reset = &calls[reset.unwrap_or_else(|| panic!("{version}: no fill"))];
                assert!(
                    reset.holds("hook.on-trunk.enabled=false")
                        && reset.holds("hook.on-trunk-index.enabled=false"),
                    "{version}: the fill does not switch the new branch's hooks off by name"
                );
            }
            assert!(!marks.exists(), "{version}: a hook ran during the clone");
            if w.runs_hooks_from_configuration() {
                // Control: HEAD is on `trunk` now, so with no switches the include's hook runs.
                w.git_out(
                    &w.path("alpha"),
                    &["update-ref", "refs/heads/probe", "HEAD"],
                );
                assert!(marks.exists(), "{version}: the include's hook is not live");
            }
        }
    }
}
