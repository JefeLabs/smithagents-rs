//! Where a clone may be made, what it holds while it runs, and what a failure leaves.
mod common;

use std::path::{Path, PathBuf};

use axum::http::StatusCode;
use chrono::Utc;
use common::clone::{gits, Answer, World, ADDRESS, BAD_HOOK};
use smithagents_core::agent::{AddSourceControl, Agent, AgentProgram, AgentState, Isolation, Repo};
use smithagents_core::ids::{AgentId, RepoId};
use smithagents_core::palette::AgentColor;
use smithagents_core::sandbox::{AgentSandbox, BoxPolicy, SandboxKind};
use smithagents_server::git::{with_git_program, CloneError};
use smithagents_server::paths::Paths;
use smithagents_server::repo_coord::{CloneFailure, RepoCoordinator};
use smithagents_server::service::ServiceError;
use smithagents_server::store::Store;

/// A world with a remote on `trunk`, a store and a coordinator whose home is
/// `<root>/daemon/home`, apart from git's own `HOME` (`<root>/home`).
struct Fx {
    w: World,
    store: Store,
    coord: RepoCoordinator,
    home: PathBuf,
}

impl Fx {
    async fn new(real: &Path, version: &str) -> Fx {
        let w = World::new(real, version);
        w.remote("trunk");
        let home = w.path("daemon/home");
        let store = Store::open_in_memory()
            .await
            .unwrap_or_else(|e| panic!("no store: {e}"));
        let coord = RepoCoordinator::new(store.clone(), Paths { home: home.clone() });
        Fx {
            w,
            store,
            coord,
            home,
        }
    }

    /// The clone of the world's remote into `<root>/<name>`, through the world's stand-in.
    async fn clone(&self, name: &str) -> Result<Repo, CloneFailure> {
        let path = self.w.path(name);
        with_git_program(
            self.w.git.clone(),
            self.coord.add_clone(&path, ADDRESS, None),
        )
        .await
    }

    /// The folder `<root>/<name>` added as `choice`, through the world's stand-in.
    async fn add(&self, name: &str, choice: AddSourceControl) -> Result<Repo, ServiceError> {
        let path = self.w.path(name);
        with_git_program(self.w.git.clone(), self.coord.add_repo(&path, choice)).await
    }
}

/// Lets the stand-in's held fetch go on when dropped, so a failed assertion cannot leave it
/// waiting.
struct Release<'a>(&'a World);

impl Drop for Release<'_> {
    fn drop(&mut self) {
        self.0.release();
    }
}

/// The code of a clone refused with a service error; a panic on anything else.
fn clone_code(result: Result<Repo, CloneFailure>) -> &'static str {
    match result {
        Err(CloneFailure::Service(e)) => e.status_and_code().1,
        other => panic!("not a service refusal: {other:?}"),
    }
}

/// The code of an add refused; a panic on anything else.
fn add_code(result: Result<Repo, ServiceError>) -> &'static str {
    match result {
        Err(e) => e.status_and_code().1,
        Ok(repo) => panic!("not refused: {repo:?}"),
    }
}

#[tokio::test]
async fn a_clone_is_registered_as_an_existing_repository_is() {
    for (real, version) in gits() {
        let fx = Fx::new(&real, &version).await;
        let repo = fx
            .clone("alpha")
            .await
            .unwrap_or_else(|e| panic!("{version}: {e:?}"));
        let want = std::fs::canonicalize(fx.w.path("alpha"))
            .unwrap_or_else(|e| panic!("{version}: no folder: {e}"));
        assert_eq!(repo.path, want);
        assert_eq!(repo.default_branch(), Some("trunk"));
        let stored: Vec<RepoId> = fx
            .store
            .list_repos()
            .await
            .unwrap_or_else(|e| panic!("{version}: {e}"))
            .iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(stored, vec![repo.id]);
        let left = std::fs::read_dir(fx.home.join("clone-templates")).map_or(0, |d| d.count());
        assert_eq!(left, 0, "{version}: a template is left");
    }
}

#[tokio::test]
async fn the_folder_table_refuses_before_git_runs() {
    let (real, version) = gits().remove(0);
    let fx = Fx::new(&real, &version).await;
    std::fs::create_dir_all(fx.w.path("outer/plain")).unwrap_or_else(|e| panic!("{e}"));
    fx.add("outer/plain", AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("{e:?}"));
    let g = fx.w.repo("g");
    fx.add("g", AddSourceControl::Git)
        .await
        .unwrap_or_else(|e| panic!("{e:?}"));
    std::fs::create_dir(fx.w.path("full")).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(fx.w.path("full/x"), "x").unwrap_or_else(|e| panic!("{e}"));
    let before = fx.w.calls().len();
    for (name, want) in [
        ("g", "repo_exists"),
        ("outer/plain/x", "repo_overlaps"),
        ("outer", "repo_overlaps"),
        ("daemon/home/plugins/x", "repo_overlaps"),
        ("daemon/home/worktrees/x", "repo_overlaps"),
        ("daemon", "repo_overlaps"),
        ("full", "folder_not_empty"),
    ] {
        assert_eq!(clone_code(fx.clone(name).await), want, "{version}: {name}");
    }
    assert!(
        fx.w.calls()[before..].iter().all(|c| c.sub() != "init"),
        "{version}: git ran for a refused folder"
    );
    for name in [
        "outer/plain/x",
        "daemon/home/plugins",
        "daemon/home/worktrees",
    ] {
        assert!(!fx.w.path(name).exists(), "{version}: {name} was made");
    }
    let inside = fx
        .clone("g/sub")
        .await
        .unwrap_or_else(|e| panic!("{version}: {e:?}"));
    let want = std::fs::canonicalize(g.join("sub")).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(inside.path, want);
}

#[tokio::test]
async fn while_a_clone_runs_every_add_and_switch_around_it_is_clone_in_progress() {
    let (real, version) = gits().remove(0);
    let fx = Fx::new(&real, &version).await;
    let r = fx.w.repo("r");
    std::fs::create_dir(r.join("other")).unwrap_or_else(|e| panic!("{e}"));
    let stored = fx
        .add("r", AddSourceControl::Git)
        .await
        .unwrap_or_else(|e| panic!("{e:?}"));
    std::fs::create_dir(fx.w.path("unrelated")).unwrap_or_else(|e| panic!("{e}"));
    fx.w.answer(Answer::Held);
    let (cloned, ()) = tokio::join!(fx.clone("r/sub"), async {
        let _release = Release(&fx.w);
        fx.w.fetching().await;
        // One row for each call that checks the clones in flight: the `None` arm's, the
        // `Git` arm's on the given path (a path no repository is at, so the check on the
        // repository's root cannot answer for it), its second on the root (`r/other` is
        // free, but its root `r` holds the clone), and the `NewGit` arm's.
        for (name, choice) in [
            ("r/sub", AddSourceControl::None),
            ("r/sub/absent", AddSourceControl::Git),
            ("r/other", AddSourceControl::Git),
            ("r/sub/new", AddSourceControl::NewGit),
        ] {
            assert_eq!(
                add_code(fx.add(name, choice).await),
                "clone_in_progress",
                "{name} {choice:?}"
            );
        }
        assert_eq!(
            clone_code(fx.clone("r/sub/inner").await),
            "clone_in_progress"
        );
        let switched = with_git_program(
            fx.w.git.clone(),
            fx.coord.set_source_control(stored.id, false),
        )
        .await;
        let Err(refused) = switched else {
            panic!("the switch was not refused");
        };
        assert_eq!(
            refused.status_and_code(),
            (StatusCode::CONFLICT, "clone_in_progress")
        );
        fx.add("unrelated", AddSourceControl::None)
            .await
            .unwrap_or_else(|e| panic!("{e:?}"));
    });
    cloned.unwrap_or_else(|e| panic!("{version}: {e:?}"));
    assert_eq!(
        add_code(fx.add("r/sub", AddSourceControl::Git).await),
        "repo_exists"
    );
}

/// Whether `result` is the failure the case calls for: a refused sign-in, or a hook that
/// cannot be switched off; a panic on any other.
fn failed_as_planned(result: Result<Repo, CloneFailure>, bad_hook: bool, version: &str) -> bool {
    match result {
        Err(CloneFailure::Git(CloneError::Refused)) => !bad_hook,
        Err(CloneFailure::Git(CloneError::HooksWouldRun)) => bad_hook,
        other => panic!("{version}: {other:?}"),
    }
}

#[tokio::test]
async fn a_failed_clone_takes_back_only_what_it_made() {
    for (real, version) in gits() {
        for bad_hook in [false, true] {
            let fx = Fx::new(&real, &version).await;
            if bad_hook && !fx.w.runs_hooks_from_configuration() {
                continue;
            }
            if bad_hook {
                fx.w.config(BAD_HOOK);
            } else {
                fx.w.answer(Answer::Refused);
            }
            let failed = |r| failed_as_planned(r, bad_hook, &version);
            assert!(failed(fx.clone("a/b/c").await), "{version}");
            assert!(
                !fx.w.path("a").exists(),
                "{version}: the folders the clone made are left"
            );
            std::fs::create_dir(fx.w.path("empty")).unwrap_or_else(|e| panic!("{e}"));
            assert!(failed(fx.clone("empty").await), "{version}");
            let left = std::fs::read_dir(fx.w.path("empty")).map_or(usize::MAX, |d| d.count());
            assert_eq!(left, 0, "{version}");
            let r = fx.w.repo("r");
            fx.add("r", AddSourceControl::Git)
                .await
                .unwrap_or_else(|e| panic!("{e:?}"));
            assert!(failed(fx.clone("r/sub").await), "{version}");
            assert!(
                !r.join("sub").exists() && r.join(".git").is_dir(),
                "{version}"
            );
        }
    }
}

/// Lets the fetches the stand-in holds in the named folders go on when dropped, so a failed
/// assertion cannot leave them waiting.
struct ReleaseIn<'a>(&'a World, &'a [&'a str]);

impl Drop for ReleaseIn<'_> {
    fn drop(&mut self) {
        for name in self.1 {
            self.0.release_in(name);
        }
    }
}

/// Waits (polling every 20 ms, for 30 s at most) until `path` is gone; a panic when not.
async fn gone(path: &Path) {
    for _ in 0..1500 {
        if !path.exists() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("{} is still there after 30 seconds", path.display());
}

#[tokio::test]
async fn a_failed_clone_leaves_the_folders_another_clone_runs_in() {
    for (real, version) in gits() {
        let fx = Fx::new(&real, &version).await;
        let held = ["a/b/c", "a/x/y"];
        for name in held {
            fx.w.hold_fetch_in(name);
        }
        fx.w.fail_fetch_in("a/b/c");
        let _release = ReleaseIn(&fx.w, &held);
        // The first clone makes `a` and is held at its fetch; the second then runs inside it.
        let (first, second) = tokio::join!(fx.clone("a/b/c"), async {
            fx.w.fetching_in("a/b/c").await;
            let (second, ()) = tokio::join!(fx.clone("a/x/y"), async {
                fx.w.fetching_in("a/x/y").await;
                fx.w.release_in("a/b/c");
                gone(&fx.w.path("a/b")).await;
                assert!(
                    fx.w.path("a/x/y").is_dir(),
                    "{version}: the failed clone removed the folder of one still running"
                );
                fx.w.release_in("a/x/y");
            });
            second
        });
        assert!(failed_as_planned(first, false, &version), "{version}");
        second.unwrap_or_else(|e| panic!("{version}: the second clone failed: {e:?}"));
        assert!(fx.w.path("a/x/y/.git").is_dir(), "{version}");
        assert!(
            !fx.w.path("a/b").exists(),
            "{version}: its own folder is left"
        );
    }
}

#[tokio::test]
async fn a_failed_clone_leaves_what_someone_put_in_a_folder_it_made() {
    let (real, version) = gits().remove(0);
    let fx = Fx::new(&real, &version).await;
    fx.w.hold_fetch_in("a/b/c");
    fx.w.fail_fetch_in("a/b/c");
    let _release = ReleaseIn(&fx.w, &["a/b/c"]);
    let (failed, kept) = tokio::join!(fx.clone("a/b/c"), async {
        fx.w.fetching_in("a/b/c").await;
        let kept = fx.w.file("a/notes", "mine");
        fx.w.release_in("a/b/c");
        kept
    });
    assert!(failed_as_planned(failed, false, &version), "{version}");
    assert!(kept.is_file(), "{version}: a file put in `a` was removed");
    assert!(
        !fx.w.path("a/b").exists(),
        "{version}: the clone's own folders are left"
    );
}

#[tokio::test]
async fn a_link_put_in_place_of_a_folder_the_clone_made_is_never_followed() {
    for (real, version) in gits() {
        let fx = Fx::new(&real, &version).await;
        let keep = fx.w.path("elsewhere/c/keep");
        std::fs::create_dir_all(keep.parent().unwrap_or_else(|| panic!("no parent")))
            .unwrap_or_else(|e| panic!("{version}: {e}"));
        std::fs::write(&keep, "kept").unwrap_or_else(|e| panic!("{version}: {e}"));
        fx.w.hold_fetch_in("a/b/c");
        fx.w.fail_fetch_in("a/b/c");
        let _release = ReleaseIn(&fx.w, &["a/b/c"]);
        let (failed, ()) = tokio::join!(fx.clone("a/b/c"), async {
            fx.w.fetching_in("a/b/c").await;
            // Another program of the same user swaps a folder the clone made for a link.
            std::fs::rename(fx.w.path("a/b"), fx.w.path("a/b-moved"))
                .unwrap_or_else(|e| panic!("{version}: {e}"));
            std::os::unix::fs::symlink(fx.w.path("elsewhere"), fx.w.path("a/b"))
                .unwrap_or_else(|e| panic!("{version}: {e}"));
            fx.w.release_in("a/b/c");
        });
        assert!(failed_as_planned(failed, false, &version), "{version}");
        assert!(keep.is_file(), "{version}: the take-back followed the link");
    }
}

#[tokio::test]
async fn a_clone_whose_own_folder_is_gone_still_takes_back_the_folders_it_made() {
    for (real, version) in gits() {
        let fx = Fx::new(&real, &version).await;
        fx.w.hold_fetch_in("a/b/c");
        fx.w.fail_fetch_in("a/b/c");
        let _release = ReleaseIn(&fx.w, &["a/b/c"]);
        let (failed, ()) = tokio::join!(fx.clone("a/b/c"), async {
            fx.w.fetching_in("a/b/c").await;
            // A person (or git) removes the clone's own folder before the take-back.
            std::fs::remove_dir_all(fx.w.path("a/b/c"))
                .unwrap_or_else(|e| panic!("{version}: {e}"));
            fx.w.release_in("a/b/c");
        });
        assert!(failed_as_planned(failed, false, &version), "{version}");
        assert!(
            !fx.w.path("a").exists(),
            "{version}: the folders the clone made are left"
        );
    }
}

#[tokio::test]
async fn a_link_in_place_of_a_folder_above_a_vanished_clone_folder_is_never_followed() {
    for (real, version) in gits() {
        let fx = Fx::new(&real, &version).await;
        // The folder the link will lead to holds an empty `b`, which is not the clone's.
        let theirs = fx.w.path("elsewhere/b");
        std::fs::create_dir_all(&theirs).unwrap_or_else(|e| panic!("{version}: {e}"));
        fx.w.hold_fetch_in("a/b/c");
        fx.w.fail_fetch_in("a/b/c");
        let _release = ReleaseIn(&fx.w, &["a/b/c"]);
        let (failed, ()) = tokio::join!(fx.clone("a/b/c"), async {
            fx.w.fetching_in("a/b/c").await;
            // `a` is swapped for a link: the clone's folder now resolves to a missing one.
            std::fs::rename(fx.w.path("a"), fx.w.path("a-moved"))
                .unwrap_or_else(|e| panic!("{version}: {e}"));
            std::os::unix::fs::symlink(fx.w.path("elsewhere"), fx.w.path("a"))
                .unwrap_or_else(|e| panic!("{version}: {e}"));
            fx.w.release_in("a/b/c");
        });
        assert!(failed_as_planned(failed, false, &version), "{version}");
        assert!(
            theirs.is_dir(),
            "{version}: the take-back followed the link"
        );
    }
}

#[tokio::test]
async fn a_clone_into_a_folder_typed_in_another_letter_case_is_taken_back_normally() {
    let (real, version) = gits().remove(0);
    let fx = Fx::new(&real, &version).await;
    std::fs::create_dir(fx.w.path("parent")).unwrap_or_else(|e| panic!("{version}: {e}"));
    if !fx.w.path("PARENT").exists() {
        // A volume that tells the two letter cases apart has no such typing to take back.
        return;
    }
    fx.w.answer(Answer::Refused);
    let failed = fx.clone("PARENT/new").await;
    assert!(failed_as_planned(failed, false, &version), "{version}");
    assert!(
        !fx.w.path("parent/new").exists(),
        "{version}: the clone's folder is left"
    );
    assert!(fx.w.path("parent").is_dir(), "{version}");
}

#[tokio::test]
async fn a_link_put_in_place_of_the_clones_own_folder_is_left_where_it_is() {
    for (real, version) in gits() {
        let fx = Fx::new(&real, &version).await;
        let keep = fx.w.path("elsewhere/keep");
        std::fs::create_dir_all(fx.w.path("elsewhere"))
            .unwrap_or_else(|e| panic!("{version}: {e}"));
        std::fs::write(&keep, "kept").unwrap_or_else(|e| panic!("{version}: {e}"));
        fx.w.hold_fetch_in("a/b/c");
        fx.w.fail_fetch_in("a/b/c");
        let _release = ReleaseIn(&fx.w, &["a/b/c"]);
        let (failed, ()) = tokio::join!(fx.clone("a/b/c"), async {
            fx.w.fetching_in("a/b/c").await;
            std::fs::rename(fx.w.path("a/b/c"), fx.w.path("a/b/c-moved"))
                .unwrap_or_else(|e| panic!("{version}: {e}"));
            std::os::unix::fs::symlink(fx.w.path("elsewhere"), fx.w.path("a/b/c"))
                .unwrap_or_else(|e| panic!("{version}: {e}"));
            fx.w.release_in("a/b/c");
        });
        assert!(failed_as_planned(failed, false, &version), "{version}");
        assert!(keep.is_file(), "{version}: the take-back followed the link");
        assert!(
            fx.w.path("a/b/c").is_symlink(),
            "{version}: the link was taken back as the clone's own folder"
        );
    }
}

#[tokio::test]
async fn a_link_put_in_place_of_an_empty_folder_a_clone_was_given_is_never_emptied() {
    for (real, version) in gits() {
        let fx = Fx::new(&real, &version).await;
        let keep = fx.w.path("elsewhere/keep");
        std::fs::create_dir_all(fx.w.path("elsewhere"))
            .unwrap_or_else(|e| panic!("{version}: {e}"));
        std::fs::write(&keep, "kept").unwrap_or_else(|e| panic!("{version}: {e}"));
        std::fs::create_dir(fx.w.path("empty")).unwrap_or_else(|e| panic!("{version}: {e}"));
        fx.w.hold_fetch_in("empty");
        fx.w.fail_fetch_in("empty");
        let _release = ReleaseIn(&fx.w, &["empty"]);
        let (failed, ()) = tokio::join!(fx.clone("empty"), async {
            fx.w.fetching_in("empty").await;
            std::fs::rename(fx.w.path("empty"), fx.w.path("empty-moved"))
                .unwrap_or_else(|e| panic!("{version}: {e}"));
            std::os::unix::fs::symlink(fx.w.path("elsewhere"), fx.w.path("empty"))
                .unwrap_or_else(|e| panic!("{version}: {e}"));
            fx.w.release_in("empty");
        });
        assert!(failed_as_planned(failed, false, &version), "{version}");
        assert!(
            keep.is_file(),
            "{version}: the take-back emptied the link's folder"
        );
    }
}

#[tokio::test]
async fn a_take_back_never_removes_a_folder_a_stored_repository_names() {
    let (real, version) = gits().remove(0);
    let fx = Fx::new(&real, &version).await;
    fx.w.repo("w/inner");
    fx.add("w/inner", AddSourceControl::Git)
        .await
        .unwrap_or_else(|e| panic!("{e:?}"));
    std::fs::remove_dir_all(fx.w.path("w")).unwrap_or_else(|e| panic!("{e}"));
    fx.w.answer(Answer::Refused);
    let got = fx.clone("w").await;
    assert!(
        matches!(got, Err(CloneFailure::Git(CloneError::Refused))),
        "{version}: {got:?}"
    );
    assert!(
        fx.w.path("w").is_dir(),
        "{version}: a stored repository's folder was removed"
    );
}

#[tokio::test]
async fn clone_templates_left_behind_are_removed_and_a_link_is_not_followed() {
    let (real, version) = gits().remove(0);
    let fx = Fx::new(&real, &version).await;
    let templates = fx.home.join("clone-templates");
    let left = fx.w.file("daemon/home/clone-templates/left/hooks/x", "x");
    fx.coord.remove_clone_templates().await;
    assert!(!templates.exists() && !left.exists(), "{version}");
    let keep = fx.w.file("outside/keep", "keep");
    std::os::unix::fs::symlink(fx.w.path("outside"), &templates)
        .unwrap_or_else(|e| panic!("{version}: no link: {e}"));
    fx.coord.remove_clone_templates().await;
    assert!(
        std::fs::symlink_metadata(&templates).is_err(),
        "{version}: the link is left"
    );
    assert!(keep.is_file(), "{version}: the link was followed");
}

#[tokio::test]
async fn a_clone_that_ends_in_the_daemons_home_is_not_registered_and_is_taken_back() {
    let (real, version) = gits().remove(0);
    let fx = Fx::new(&real, &version).await;
    fx.w.answer(Answer::Held);
    // The home is a plain folder when the clone begins, so the first check passes; while the
    // fetch is held it is removed and becomes a link to the clone's own folder.
    let (cloned, ()) = tokio::join!(fx.clone("c"), async {
        let _release = Release(&fx.w);
        fx.w.fetching().await;
        std::fs::remove_dir_all(&fx.home).unwrap_or_else(|e| panic!("{version}: {e}"));
        std::os::unix::fs::symlink(fx.w.path("c"), &fx.home)
            .unwrap_or_else(|e| panic!("{version}: no link: {e}"));
    });
    assert!(
        matches!(
            cloned,
            Err(CloneFailure::Service(ServiceError::RepoOverlaps))
        ),
        "{version}: {cloned:?}"
    );
    assert!(!fx.w.path("c").exists(), "{version}: the clone is left");
}

/// A plain repository `name` registered, and an open sandboxed folder agent working in it;
/// answers the repository's folder.
async fn a_sandboxed_folder_agent_in(fx: &Fx, name: &str) -> PathBuf {
    std::fs::create_dir_all(fx.w.path(name)).unwrap_or_else(|e| panic!("no folder: {e}"));
    let repo = fx
        .add(name, AddSourceControl::None)
        .await
        .unwrap_or_else(|e| panic!("no plain repository: {e:?}"));
    let agent = Agent {
        id: AgentId::new(),
        name: "Mercury".into(),
        color: AgentColor {
            l: 0.5,
            c: 0.25,
            h: 180.0,
        },
        repo_id: repo.id,
        worktree_path: repo.path.clone(),
        branch: None,
        harness_session_id: None,
        state: AgentState::Idle,
        created_at: Utc::now(),
        closed_at: None,
        intent_id: None,
        program: AgentProgram::ClaudeCode,
        isolation: Isolation::Folder,
        delivery: None,
        sandbox: Some(AgentSandbox {
            provider: SandboxKind::StrandsBox,
            policy: Some(BoxPolicy::Scoped),
        }),
    };
    fx.store
        .insert_agent(&agent)
        .await
        .unwrap_or_else(|e| panic!("no agent: {e}"));
    repo.path
}

#[tokio::test]
async fn a_clone_whose_hooks_folder_is_in_a_sandboxed_folder_agents_folder_is_refused_and_taken_back(
) {
    let (real, version) = gits().remove(0);
    let fx = Fx::new(&real, &version).await;
    let agents_folder = a_sandboxed_folder_agent_in(&fx, "plain").await;
    fx.w.config(&format!(
        "[core]\n\thooksPath = {}\n",
        agents_folder.join("hooks").display()
    ));
    match fx.clone("alpha").await {
        Err(CloneFailure::Service(ServiceError::Sandbox(refusal))) => {
            assert_eq!(
                ServiceError::Sandbox(refusal.clone()).status_and_code().1,
                "sandbox_folder_refused",
                "{version}"
            );
            assert!(
                refusal
                    .sentence
                    .ends_with("before adding the repository with source control."),
                "{version}: {}",
                refusal.sentence
            );
        }
        other => panic!("{version}: not refused: {other:?}"),
    }
    assert!(!fx.w.path("alpha").exists(), "{version}: the clone is left");
    let stored = fx.store.list_repos().await.unwrap_or_default().len();
    assert_eq!(stored, 1, "{version}: the clone was registered");
}

#[tokio::test]
async fn a_clone_registers_while_a_sandboxed_folder_agent_holds_none_of_its_git_folders() {
    let (real, version) = gits().remove(0);
    let fx = Fx::new(&real, &version).await;
    a_sandboxed_folder_agent_in(&fx, "plain").await;
    let elsewhere = fx.w.path("elsewhere").join("hooks");
    fx.w.config(&format!("[core]\n\thooksPath = {}\n", elsewhere.display()));
    let repo = fx
        .clone("alpha")
        .await
        .unwrap_or_else(|e| panic!("{version}: {e:?}"));
    assert_eq!(repo.default_branch(), Some("trunk"), "{version}");
    assert!(fx.w.path("alpha/.git").is_dir(), "{version}: no .git");
}

#[tokio::test]
async fn the_same_clone_with_no_sandboxed_folder_agent_open_is_registered() {
    let (real, version) = gits().remove(0);
    let fx = Fx::new(&real, &version).await;
    let elsewhere = fx.w.path("plain").join("hooks");
    fx.w.config(&format!("[core]\n\thooksPath = {}\n", elsewhere.display()));
    let repo = fx
        .clone("alpha")
        .await
        .unwrap_or_else(|e| panic!("{version}: {e:?}"));
    assert_eq!(repo.default_branch(), Some("trunk"), "{version}");
}
