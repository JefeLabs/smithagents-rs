//! Which of this daemon's open agents and which intents a stored record links
//! to (the plan's Decision 9). Repositories are made with `git init` and a
//! made-up `origin` in a temporary folder; nothing is fetched.

use std::path::Path;
use std::process::Command;

use chrono::{DateTime, TimeDelta, Utc};
use smithagents_core::agent::{
    Agent, AgentProgram, AgentState, Isolation, Repo, SourceControl, MAX_BRANCH_BYTES,
};
use smithagents_core::ids::{AgentId, IntentId, ItemId, RepoId};
use smithagents_core::intent::{
    Content, Intent, IntentKind, IntentOrigin, IntentState, IntentVersion, Item, ItemStatus, Phase,
    Seed, SeedSource, VersionAuthor,
};
use smithagents_core::palette::palette;
use smithagents_core::plugin::{RecordLinks, RecordRef};
use smithagents_server::record_links::{links, LinkKeys, MAX_LINKS};
use smithagents_server::store::Store;
use tempfile::TempDir;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .env("LC_ALL", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap_or_else(|e| panic!("git {args:?}: {e}"));
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A git repository at `<tmp>/<name>` with one commit and `origin` at
/// `remote` (a made-up address, never fetched from), added to `store`.
async fn add_repo(store: &Store, tmp: &TempDir, name: &str, remote: &str) -> Repo {
    let dir = tmp.path().join(name);
    std::fs::create_dir(&dir).unwrap_or_else(|e| panic!("{name}: {e}"));
    git(&dir, &["init", "-q", "-b", "main"]);
    git(&dir, &["commit", "-q", "--allow-empty", "-m", "init"]);
    git(&dir, &["remote", "add", "origin", remote]);
    let repo = Repo {
        id: RepoId::new(),
        path: dir,
        source_control: Some(SourceControl::Git {
            default_branch: "main".into(),
        }),
        created_at: Utc::now(),
    };
    store
        .insert_repo(&repo)
        .await
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    repo
}

/// The one `Agent` literal of this file: open, working, made now.
fn agent_at(repo_id: RepoId, worktree: &Path, branch: Option<&str>) -> Agent {
    Agent {
        id: AgentId::new(),
        name: "agent".into(),
        color: palette()[0],
        repo_id,
        worktree_path: worktree.to_path_buf(),
        branch: branch.map(Into::into),
        harness_session_id: None,
        state: AgentState::Working,
        created_at: Utc::now(),
        closed_at: None,
        intent_id: None,
        program: AgentProgram::ClaudeCode,
        isolation: if branch.is_none() {
            Isolation::Folder
        } else {
            Isolation::Worktree
        },
        delivery: None,
        sandbox: None,
    }
}

async fn save(store: &Store, agent: &Agent) {
    store
        .insert_agent(agent)
        .await
        .unwrap_or_else(|e| panic!("insert agent: {e}"));
}

fn keys(worktree: Option<&str>, repository: Option<&str>, branch: Option<&str>) -> LinkKeys {
    LinkKeys {
        worktree: worktree.map(Into::into),
        repository: repository.map(Into::into),
        branch: branch.map(Into::into),
    }
}

fn pull_request(id: &str) -> RecordRef {
    RecordRef {
        plugin_id: "github".into(),
        resource: "pull_request".into(),
        id: id.into(),
    }
}

fn intent_from(
    repo_id: RepoId,
    slug: &str,
    record: Option<&RecordRef>,
    at: DateTime<Utc>,
) -> Intent {
    Intent {
        id: IntentId::new(),
        repo_id,
        slug: slug.into(),
        state: IntentState::Draft,
        phase: Phase::Polishing { pass: 1 },
        seed: Seed {
            kind: None,
            source: SeedSource::Text,
            text: "seed".into(),
        },
        content: Content {
            title: slug.into(),
            kind: IntentKind::Bug,
            current_behavior: "broken".into(),
            questions: vec![],
            preconditions: vec![],
            criteria: vec![Item {
                id: ItemId::new(),
                text: "works".into(),
                status: ItemStatus::Accepted,
                edited: true,
                intent_ref: None,
                fixed: false,
            }],
            stories: vec![],
            depends_on: vec![],
        },
        agent_id: None,
        created_at: at,
        updated_at: at,
        queued_at: None,
        sent_at: None,
        resolved_at: None,
        last_start_error: None,
        base_branch: None,
        origin: record.map(|r| IntentOrigin::Record(r.clone())),
        program: None,
    }
}

async fn save_intent(store: &Store, intent: &Intent) {
    let version = IntentVersion {
        intent_id: intent.id,
        version: 1,
        author: VersionAuthor::Seed,
        content: intent.content.clone(),
        at: intent.created_at,
    };
    store
        .insert_intent(intent, &version)
        .await
        .unwrap_or_else(|e| panic!("insert intent: {e}"));
}

/// Two repositories and five agents: `on_knob` (widgets, branch "knob"),
/// `elsewhere` (other, "knob"), `closed` (widgets, "knob", closed), `in_place`
/// (widgets, no branch, working in the repository's own folder) and `by_path`
/// (other, "x", worktree `<tmp>/wt/by-path`).
struct World {
    _tmp: TempDir,
    store: Store,
    widgets: Repo,
    on_knob: Agent,
    in_place: Agent,
    by_path: Agent,
}

async fn world() -> World {
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let widgets = add_repo(
        &store,
        &tmp,
        "widgets",
        "https://github.com/octo-org/widgets.git",
    )
    .await;
    let other = add_repo(&store, &tmp, "other", "https://example.com/octo/alpha").await;
    let wt = tmp.path().join("wt");
    let on_knob = agent_at(widgets.id, &wt.join("on-knob"), Some("knob"));
    let elsewhere = agent_at(other.id, &wt.join("elsewhere"), Some("knob"));
    let mut closed = agent_at(widgets.id, &wt.join("closed"), Some("knob"));
    closed.closed_at = Some(Utc::now());
    let in_place = agent_at(widgets.id, &widgets.path, None);
    let by_path = agent_at(other.id, &wt.join("by-path"), Some("x"));
    for a in [&on_knob, &elsewhere, &closed, &in_place, &by_path] {
        save(&store, a).await;
    }
    World {
        _tmp: tmp,
        store,
        widgets,
        on_knob,
        in_place,
        by_path,
    }
}

/// The agents `keys` link the pull request `#8` to.
async fn agents_of(store: &Store, keys: LinkKeys) -> Vec<AgentId> {
    links(store, &pull_request("#8"), &keys)
        .await
        .unwrap_or_else(|e| panic!("links: {e}"))
        .agents
}

fn text_of(path: &Path) -> String {
    path.to_str()
        .unwrap_or_else(|| panic!("not text"))
        .to_owned()
}

#[tokio::test]
async fn a_record_links_only_to_the_open_agents_it_names() {
    // Only open agents on the record's repository and branch, or in its folder.
    // The folder lives as long as `world`.
    let world = world().await;
    let (store, on_knob) = (&world.store, &world.on_knob);
    let agents = |k: LinkKeys| agents_of(store, k);
    let none = Vec::<AgentId>::new();

    assert_eq!(
        agents(keys(
            None,
            Some("GitHub.com/Octo-Org/Widgets"),
            Some("knob")
        ))
        .await,
        [on_knob.id]
    );
    // The branch is compared byte for byte.
    assert_eq!(
        agents(keys(
            None,
            Some("github.com/octo-org/widgets"),
            Some("Knob")
        ))
        .await,
        none
    );
    // Decision 17: the record's side is only lower-cased; the remote's side
    // drops `.git`, the scheme and the user.
    for spelt in [
        "github.com/octo-org/widgets.git",
        "https://github.com/octo-org/widgets",
        "github.com/octo-org/widgets/",
        "www.github.com/octo-org/widgets",
    ] {
        assert_eq!(
            agents(keys(None, Some(spelt), Some("knob"))).await,
            none,
            "{spelt}"
        );
    }
    // A repository without a branch, and a branch without a repository, name
    // nothing.
    assert_eq!(
        agents(keys(None, Some("github.com/octo-org/widgets"), None)).await,
        none
    );
    assert_eq!(agents(keys(None, None, Some("knob"))).await, none);
    // A branch over the bound names nothing, even an agent on that very
    // branch (the guide's 1,024 bytes).
    let too_long = "k".repeat(MAX_BRANCH_BYTES + 1);
    let on_long = agent_at(
        world.widgets.id,
        &world.widgets.path.join("on-long"),
        Some(&too_long),
    );
    save(store, &on_long).await;
    assert_eq!(
        agents(keys(
            None,
            Some("github.com/octo-org/widgets"),
            Some(&too_long)
        ))
        .await,
        none
    );
}

#[tokio::test]
async fn a_record_links_to_the_agent_in_its_folder_and_to_no_other_spelling() {
    let world = world().await;
    let (store, widgets) = (&world.store, &world.widgets);
    let (in_place, by_path) = (&world.in_place, &world.by_path);
    let agents = |k: LinkKeys| agents_of(store, k);
    let none = Vec::<AgentId>::new();

    let wt_text = text_of(&by_path.worktree_path);
    assert_eq!(agents(keys(Some(&wt_text), None, None)).await, [by_path.id]);
    assert_eq!(
        agents(keys(Some(&format!("{wt_text}/")), None, None)).await,
        [by_path.id]
    );
    for not_it in [
        &wt_text[..wt_text.len() - 1],
        &wt_text.to_uppercase(),
        "wt/by-path",
        &format!("{wt_text}/.."),
        "",
        "/",
    ] {
        assert_eq!(
            agents(keys(Some(not_it), None, None)).await,
            none,
            "{not_it}"
        );
    }
    // A path over 4,096 bytes names nothing.
    let long = format!("/{}", "a".repeat(4096));
    assert_eq!(agents(keys(Some(&long), None, None)).await, none);
    // The agent working in place links by its folder only.
    let widgets_dir = text_of(&widgets.path);
    assert_eq!(
        agents(keys(Some(&widgets_dir), None, None)).await,
        [in_place.id]
    );
    assert_eq!(
        links(store, &pull_request("#8"), &LinkKeys::default())
            .await
            .unwrap_or_else(|e| panic!("links: {e}")),
        RecordLinks {
            agents: vec![],
            intents: vec![]
        }
    );
}

#[tokio::test]
async fn a_record_links_to_a_container_agent_by_repository_and_branch_never_by_folder() {
    let world = world().await;
    let (store, widgets) = (&world.store, &world.widgets);
    let agents = |k: LinkKeys| agents_of(store, k);

    // A container agent's folder is the one the daemon made for it under its
    // home, `<home>/containers/<id>/`.
    let mut container = agent_at(widgets.id, Path::new("/unused"), Some("box"));
    container.worktree_path = world
        ._tmp
        .path()
        .join("containers")
        .join(container.id.to_string());
    container.isolation = Isolation::Container;
    save(store, &container).await;

    let folder = format!("{}/", text_of(&container.worktree_path));
    assert_eq!(
        agents(keys(Some(&folder), None, None)).await,
        Vec::<AgentId>::new(),
        "a folder"
    );
    assert_eq!(
        agents(keys(Some(&text_of(&container.worktree_path)), None, None)).await,
        Vec::<AgentId>::new(),
        "a folder without its last slash"
    );
    assert_eq!(
        agents(keys(None, Some("github.com/octo-org/widgets"), Some("box"))).await,
        [container.id]
    );
}

#[tokio::test]
async fn a_record_links_to_the_intents_made_from_it() {
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let repo = add_repo(&store, &tmp, "widgets", "https://example.com/octo/widgets").await;
    let record = pull_request("#8");
    let other = pull_request("#9");
    let base = Utc::now();
    let first = intent_from(repo.id, "first", Some(&record), base);
    let second = intent_from(
        repo.id,
        "second",
        Some(&record),
        base + TimeDelta::seconds(5),
    );
    let elsewhere = intent_from(
        repo.id,
        "elsewhere",
        Some(&other),
        base + TimeDelta::seconds(9),
    );
    let no_origin = intent_from(repo.id, "no-origin", None, base + TimeDelta::seconds(10));
    for i in [&first, &second, &elsewhere, &no_origin] {
        save_intent(&store, i).await;
    }

    let found = links(&store, &record, &LinkKeys::default())
        .await
        .unwrap_or_else(|e| panic!("links: {e}"));
    assert_eq!(found.intents, [second.id, first.id]);
    assert!(found.agents.is_empty());
    let found = links(&store, &other, &LinkKeys::default())
        .await
        .unwrap_or_else(|e| panic!("links: {e}"));
    assert_eq!(found.intents, [elsewhere.id]);
}

#[tokio::test]
async fn links_are_capped_newest_first() {
    let tmp = TempDir::new().unwrap_or_else(|e| panic!("tempdir: {e}"));
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let widgets = add_repo(
        &store,
        &tmp,
        "widgets",
        "https://github.com/octo-org/widgets",
    )
    .await;
    let base = Utc::now();
    let mut made = Vec::new();
    for n in 0..MAX_LINKS + 5 {
        let mut a = agent_at(
            widgets.id,
            &tmp.path().join(format!("wt-{n}")),
            Some("knob"),
        );
        // The last two agents share a moment: the id breaks the tie.
        let second = i64::try_from(n.min(MAX_LINKS + 3)).unwrap_or(0);
        a.created_at = base + TimeDelta::seconds(second);
        save(&store, &a).await;
        made.push(a);
    }
    let found = links(
        &store,
        &pull_request("#8"),
        &keys(None, Some("github.com/octo-org/widgets"), Some("knob")),
    )
    .await
    .unwrap_or_else(|e| panic!("links: {e}"));
    // Newest first, and on one moment the greater id first.
    let mut order: Vec<_> = made.iter().map(|a| (a.created_at, a.id)).collect();
    order.sort_by(|a, b| b.cmp(a));
    let newest: Vec<AgentId> = order.iter().take(MAX_LINKS).map(|(_, id)| *id).collect();
    assert_eq!(found.agents.len(), MAX_LINKS);
    assert_eq!(found.agents, newest);

    // The intents are capped the same way.
    let record = pull_request("#9");
    let mut intents = Vec::new();
    for n in 0..MAX_LINKS + 5 {
        let at = base + TimeDelta::seconds(i64::try_from(n).unwrap_or(0));
        let i = intent_from(widgets.id, &format!("i{n}"), Some(&record), at);
        save_intent(&store, &i).await;
        intents.push(i);
    }
    let found = links(&store, &record, &LinkKeys::default())
        .await
        .unwrap_or_else(|e| panic!("links: {e}"));
    let newest: Vec<IntentId> = intents.iter().rev().take(MAX_LINKS).map(|i| i.id).collect();
    assert_eq!(found.intents, newest);
}
