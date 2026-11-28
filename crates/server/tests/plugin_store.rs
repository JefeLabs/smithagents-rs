//! Plugin configuration, sync state and resource items in the store.

use std::ops::Deref;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde_json::json;
use smithagents_plugin_protocol::{Item, Manifest, SyncPage};
use smithagents_server::store::{PluginConfig, Store, StoreError, SyncState};
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection};
use sqlx::{ConnectOptions, Connection};

fn time(s: &str) -> DateTime<Utc> {
    s.parse().unwrap()
}

/// The typed test fixture: `branch` and `issue` have `repository` as their
/// parent, and `home` and `plain` are the fields of `issue` that are not
/// indexed.
fn typed_manifest() -> Manifest {
    Manifest::parse(include_str!(
        "../../plugin-protocol/tests/fixtures/typed.toml"
    ))
    .unwrap()
}

/// What every manifest of this file but the typed one says before its
/// resources, after its id.
const HEAD: &str = "name = \"Test\"\nversion = \"0.1.0\"\ncontract = 1\nhost = \"in-process\"\n";

/// A plugin whose `issue` declares no fields.
fn untyped_manifest() -> Manifest {
    Manifest::parse(&format!(
        "id = \"untyped\"\n{HEAD}\n[[resources]]\nkind = \"issue\"\nlabel = \"Issues\"\n\
         interval_secs = 60\n"
    ))
    .unwrap()
}

/// `org`, then `repository` with an `org` parent, then `branch` with a
/// `repository` parent.
fn three_level_manifest() -> Manifest {
    let mut toml = format!("id = \"levels\"\n{HEAD}");
    for (kind, parent) in [
        ("org", None),
        ("repository", Some("org")),
        ("branch", Some("repository")),
    ] {
        toml.push_str(&format!(
            "\n[[resources]]\nkind = \"{kind}\"\nlabel = \"{kind}\"\ninterval_secs = 60\n"
        ));
        if let Some(parent) = parent {
            toml.push_str(&format!(
                "\n[[resources.fields]]\nkey = \"{parent}\"\nlabel = \"{parent}\"\n\
                 type = \"ref\"\nto = \"{parent}\"\nparent = true\n"
            ));
        }
    }
    Manifest::parse(&toml).unwrap()
}

/// A store in a file, so that a test can read its tables through a
/// connection of its own.
struct FileStore {
    _dir: tempfile::TempDir,
    db: PathBuf,
    store: Store,
}

impl Deref for FileStore {
    type Target = Store;

    fn deref(&self) -> &Store {
        &self.store
    }
}

impl FileStore {
    async fn connect(&self) -> SqliteConnection {
        SqliteConnectOptions::new()
            .filename(&self.db)
            .connect()
            .await
            .unwrap()
    }
}

async fn file_store() -> FileStore {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("s.db");
    let store = Store::open(&db).await.unwrap();
    FileStore {
        _dir: dir,
        db,
        store,
    }
}

async fn store_and_typed_manifest() -> (FileStore, Manifest) {
    (file_store().await, typed_manifest())
}

async fn store_and_untyped_manifest() -> (FileStore, Manifest) {
    (file_store().await, untyped_manifest())
}

async fn store_and_three_level_manifest() -> (FileStore, Manifest) {
    (file_store().await, three_level_manifest())
}

fn fields_item(id: &str, fields: serde_json::Value) -> Item {
    Item {
        id: id.into(),
        title: id.to_uppercase(),
        url: None,
        updated_at: None,
        version: None,
        fields,
    }
}

/// Stores one page of `kind` for the plugin `p`, outside any listing.
async fn apply(
    store: &Store,
    m: &Manifest,
    kind: &str,
    upserts: Vec<Item>,
    deletes: &[&str],
) -> (u32, u32) {
    store
        .apply_page(
            "p",
            kind,
            "run",
            &page(upserts, deletes, None),
            time(AT),
            None,
            false,
            m,
        )
        .await
        .unwrap()
}

type ValueRow = (String, i64, Option<f64>, Option<String>);

/// The value rows of one item of the plugin `p`: field, position, number
/// and text, by field and position.
async fn value_rows(store: &FileStore, kind: &str, item_id: &str) -> Vec<ValueRow> {
    let mut conn = store.connect().await;
    let rows = sqlx::query_as(
        "SELECT field, ord, num, text FROM resource_item_values \
         WHERE plugin_id = 'p' AND resource = ? AND item_id = ? ORDER BY field, ord",
    )
    .bind(kind)
    .bind(item_id)
    .fetch_all(&mut conn)
    .await
    .unwrap();
    conn.close().await.unwrap();
    rows
}

/// The `text_fold` column of one item's rows for `field`, by position.
async fn folded(store: &FileStore, kind: &str, item_id: &str, field: &str) -> Vec<String> {
    let mut conn = store.connect().await;
    let rows = sqlx::query_scalar(
        "SELECT text_fold FROM resource_item_values \
         WHERE plugin_id = 'p' AND resource = ? AND item_id = ? AND field = ? ORDER BY ord",
    )
    .bind(kind)
    .bind(item_id)
    .bind(field)
    .fetch_all(&mut conn)
    .await
    .unwrap();
    conn.close().await.unwrap();
    rows
}

type StoredValue = (
    String,
    String,
    String,
    i64,
    Option<f64>,
    Option<String>,
    Option<String>,
);

/// Every value row of the plugin `p`, every column but the plugin's, in
/// key order.
async fn all_value_rows(store: &FileStore) -> Vec<StoredValue> {
    let mut conn = store.connect().await;
    let rows = sqlx::query_as(
        "SELECT resource, item_id, field, ord, num, text, text_fold FROM resource_item_values \
         WHERE plugin_id = 'p' ORDER BY resource, item_id, field, ord",
    )
    .fetch_all(&mut conn)
    .await
    .unwrap();
    conn.close().await.unwrap();
    rows
}

async fn count_value_rows(store: &FileStore, kind: &str) -> i64 {
    let mut conn = store.connect().await;
    let n = sqlx::query_scalar(
        "SELECT COUNT(*) FROM resource_item_values WHERE plugin_id = 'p' AND resource = ?",
    )
    .bind(kind)
    .fetch_one(&mut conn)
    .await
    .unwrap();
    conn.close().await.unwrap();
    n
}

/// Orgs `o1` and `o2`; repositories `r1` and `r2` under `o1`; branches `b1`
/// and `b2` under `r1`, and `other-org-branch` under a repository of `o2`
/// that is not stored.
async fn seed_three_levels(store: &Store, m: &Manifest) {
    let org = |id: &str| fields_item(id, json!({}));
    let repository = |id: &str, org: &str| fields_item(id, json!({ "org": org }));
    let branch = |id: &str, repository: &str| fields_item(id, json!({ "repository": repository }));
    apply(store, m, "org", vec![org("o1"), org("o2")], &[]).await;
    apply(
        store,
        m,
        "repository",
        vec![repository("r1", "o1"), repository("r2", "o1")],
        &[],
    )
    .await;
    apply(
        store,
        m,
        "branch",
        vec![
            branch("b1", "r1"),
            branch("b2", "r1"),
            branch("other-org-branch", "o2-repository"),
        ],
        &[],
    )
    .await;
}

fn item(id: &str, title: &str, updated: Option<&str>) -> Item {
    Item {
        id: id.into(),
        title: title.into(),
        url: Some(format!("https://example.com/{id}")),
        updated_at: updated.map(time),
        version: Some("1".into()),
        fields: json!({"n": id}),
    }
}

fn page(upserts: Vec<Item>, deletes: &[&str], cursor: Option<&str>) -> SyncPage {
    SyncPage {
        upserts,
        deletes: deletes.iter().map(|s| (*s).into()).collect(),
        next_cursor: cursor.map(Into::into),
        done: false,
        snapshot_complete: false,
    }
}

const AT: &str = "2026-11-26T10:00:00Z";

async fn ids(store: &Store, plugin: &str, resource: &str) -> Vec<String> {
    let mut out = vec![];
    let mut after: Option<String> = None;
    loop {
        let p = store
            .list_items(plugin, resource, 200, after.as_deref(), None)
            .await
            .unwrap();
        out.extend(p.items.into_iter().map(|i| i.id));
        match p.next {
            Some(n) => after = Some(n),
            None => return out,
        }
    }
}

#[tokio::test]
async fn config_round_trips_and_is_absent_by_default() {
    let store = Store::open_in_memory().await.unwrap();
    assert!(store.plugin_config("github").await.unwrap().is_none());
    let cfg = PluginConfig {
        enabled: true,
        settings: json!({"org": "acme"}),
    };
    store.set_plugin_config("github", &cfg).await.unwrap();
    let got = store.plugin_config("github").await.unwrap().unwrap();
    assert!(got.enabled);
    assert_eq!(got.settings, json!({"org": "acme"}));
    store
        .set_plugin_config(
            "github",
            &PluginConfig {
                enabled: false,
                settings: json!({}),
            },
        )
        .await
        .unwrap();
    assert!(
        !store
            .plugin_config("github")
            .await
            .unwrap()
            .unwrap()
            .enabled
    );
}

#[tokio::test]
async fn sync_state_defaults_and_round_trips() {
    let store = Store::open_in_memory().await.unwrap();
    let d = store.sync_state("p", "issues").await.unwrap();
    assert_eq!(d, SyncState::default());
    assert_eq!(d.failures, 0);
    let s = SyncState {
        cursor: Some("c".into()),
        last_run_at: Some(time(AT)),
        last_ok_at: Some(time("2026-11-26T09:00:00Z")),
        last_error: Some("boom".into()),
        next_due_at: Some(time("2026-11-26T11:00:00Z")),
        failures: 3,
        listing_id: Some("listing-1".into()),
        listing_from_start: true,
        // Only `restart_listing` records it.
        schema: None,
    };
    store.save_sync_state("p", "issues", &s).await.unwrap();
    assert_eq!(store.sync_state("p", "issues").await.unwrap(), s);
    store
        .save_sync_state("p", "issues", &SyncState::default())
        .await
        .unwrap();
    assert_eq!(
        store.sync_state("p", "issues").await.unwrap(),
        SyncState::default()
    );
}

#[tokio::test]
async fn three_pages_read_back_in_order_across_two_list_pages() {
    let store = Store::open_in_memory().await.unwrap();
    let t = |n: u32| format!("2026-11-{n:02}T00:00:00+02:00");
    let a = vec![
        item("a", "A", Some(&t(5))),
        item("b", "B", Some(&t(7))),
        item("n1", "N1", None),
    ];
    let b = vec![
        item("c", "C", Some(&t(7))),
        item("d", "D", Some(&t(2))),
        item("n0", "N0", None),
    ];
    let c = vec![item("e", "E", Some(&t(9)))];
    for (p, cur) in [(a, "1"), (b, "2"), (c, "3")] {
        store
            .apply_page(
                "p",
                "r",
                "run1",
                &page(p, &[], Some(cur)),
                time(AT),
                None,
                false,
                &untyped_manifest(),
            )
            .await
            .unwrap();
    }
    assert_eq!(
        store.sync_state("p", "r").await.unwrap().cursor.as_deref(),
        Some("3")
    );
    assert_eq!(store.count_items("p", "r").await.unwrap(), 7);

    let first = store.list_items("p", "r", 4, None, None).await.unwrap();
    assert_eq!(first.items.len(), 4);
    let next = first.next.clone().expect("more items");
    let second = store
        .list_items("p", "r", 4, Some(&next), None)
        .await
        .unwrap();
    assert_eq!(second.items.len(), 3);
    assert!(second.next.is_none());
    let got: Vec<_> = first
        .items
        .iter()
        .chain(&second.items)
        .map(|i| i.id.as_str())
        .collect();
    // Newest first (by instant, not by text offset), ties by id, nulls last.
    assert_eq!(got, ["e", "b", "c", "a", "d", "n0", "n1"]);
    assert_eq!(
        first.items[0].updated_at,
        Some(time("2026-11-09T00:00:00+02:00"))
    );

    // Paging by one never repeats or skips.
    let mut seen = vec![];
    let mut after: Option<String> = None;
    loop {
        let p = store
            .list_items("p", "r", 1, after.as_deref(), None)
            .await
            .unwrap();
        seen.extend(p.items.into_iter().map(|i| i.id));
        match p.next {
            Some(n) => after = Some(n),
            None => break,
        }
    }
    assert_eq!(seen, got);
}

#[tokio::test]
async fn a_page_stores_its_listing_with_its_cursor() {
    let store = Store::open_in_memory().await.unwrap();
    let listing = |s: SyncState| (s.cursor, s.listing_id, s.listing_from_start);
    store
        .apply_page(
            "p",
            "r",
            "l1",
            &page(vec![item("a", "A", None)], &[], Some("1")),
            time(AT),
            Some("l1"),
            true,
            &untyped_manifest(),
        )
        .await
        .unwrap();
    assert_eq!(
        listing(store.sync_state("p", "r").await.unwrap()),
        (Some("1".into()), Some("l1".into()), true)
    );
    store
        .apply_page(
            "p",
            "r",
            "l1",
            &page(vec![], &[], Some("2")),
            time(AT),
            None,
            false,
            &untyped_manifest(),
        )
        .await
        .unwrap();
    assert_eq!(
        listing(store.sync_state("p", "r").await.unwrap()),
        (Some("2".into()), None, false)
    );
    // The rest of the state is left alone.
    let saved = SyncState {
        failures: 2,
        last_error: Some("e".into()),
        ..store.sync_state("p", "r").await.unwrap()
    };
    store.save_sync_state("p", "r", &saved).await.unwrap();
    store
        .apply_page(
            "p",
            "r",
            "l2",
            &page(vec![], &[], Some("3")),
            time(AT),
            Some("l2"),
            false,
            &untyped_manifest(),
        )
        .await
        .unwrap();
    let after = store.sync_state("p", "r").await.unwrap();
    assert_eq!(
        (after.failures, after.last_error.as_deref()),
        (2, Some("e"))
    );
    assert_eq!(listing(after), (Some("3".into()), Some("l2".into()), false));
}

#[tokio::test]
async fn limit_is_clamped() {
    let store = Store::open_in_memory().await.unwrap();
    let items: Vec<_> = (0..3).map(|i| item(&format!("i{i}"), "T", None)).collect();
    store
        .apply_page(
            "p",
            "r",
            "run",
            &page(items, &[], None),
            time(AT),
            None,
            false,
            &untyped_manifest(),
        )
        .await
        .unwrap();
    let p = store.list_items("p", "r", 0, None, None).await.unwrap();
    assert_eq!(p.items.len(), 1);
    assert!(p.next.is_some());
    let p = store
        .list_items("p", "r", 100_000, None, None)
        .await
        .unwrap();
    assert_eq!(p.items.len(), 3);
}

#[tokio::test]
async fn reapplying_an_identical_page_changes_nothing_but_the_run() {
    let store = Store::open_in_memory().await.unwrap();
    let p = page(
        vec![item("a", "A", Some(AT)), item("b", "B", None)],
        &[],
        Some("c"),
    );
    assert_eq!(
        store
            .apply_page(
                "p",
                "r",
                "run1",
                &p,
                time(AT),
                None,
                false,
                &untyped_manifest()
            )
            .await
            .unwrap(),
        (2, 0)
    );
    assert_eq!(
        store
            .apply_page(
                "p",
                "r",
                "run2",
                &p,
                time(AT),
                None,
                false,
                &untyped_manifest()
            )
            .await
            .unwrap(),
        (0, 0)
    );
    // The unchanged rows carry run2 now, so run2 leaves them alone.
    assert_eq!(
        store
            .delete_unseen("p", "r", "run2", &untyped_manifest())
            .await
            .unwrap(),
        0
    );
    assert_eq!(store.count_items("p", "r").await.unwrap(), 2);
}

#[tokio::test]
async fn each_changed_column_counts_once() {
    let store = Store::open_in_memory().await.unwrap();
    let base = item("a", "A", Some(AT));
    store
        .apply_page(
            "p",
            "r",
            "r1",
            &page(vec![base.clone()], &[], None),
            time(AT),
            None,
            false,
            &untyped_manifest(),
        )
        .await
        .unwrap();
    let variants: Vec<Item> = vec![
        Item {
            title: "A2".into(),
            ..base.clone()
        },
        Item {
            url: None,
            ..base.clone()
        },
        Item {
            updated_at: None,
            ..base.clone()
        },
        Item {
            version: Some("2".into()),
            ..base.clone()
        },
        Item {
            fields: json!({"n": "other"}),
            ..base.clone()
        },
    ];
    for (i, v) in variants.into_iter().enumerate() {
        let run = format!("v{i}");
        assert_eq!(
            store
                .apply_page(
                    "p",
                    "r",
                    &run,
                    &page(vec![v], &[], None),
                    time(AT),
                    None,
                    false,
                    &untyped_manifest()
                )
                .await
                .unwrap(),
            (1, 0),
            "variant {i}"
        );
        // Put it back so each variant differs from the stored row in one column.
        store
            .apply_page(
                "p",
                "r",
                &format!("b{i}"),
                &page(vec![base.clone()], &[], None),
                time(AT),
                None,
                false,
                &untyped_manifest(),
            )
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn deletes_remove_rows_and_count_only_existing() {
    let store = Store::open_in_memory().await.unwrap();
    store
        .apply_page(
            "p",
            "r",
            "r1",
            &page(vec![item("a", "A", None), item("b", "B", None)], &[], None),
            time(AT),
            None,
            false,
            &untyped_manifest(),
        )
        .await
        .unwrap();
    let counts = store
        .apply_page(
            "p",
            "r",
            "r2",
            &page(vec![], &["a", "missing"], None),
            time(AT),
            None,
            false,
            &untyped_manifest(),
        )
        .await
        .unwrap();
    assert_eq!(counts, (0, 1));
    assert_eq!(ids(&store, "p", "r").await, ["b"]);
}

#[tokio::test]
async fn delete_unseen_removes_exactly_the_untouched_rows() {
    let store = Store::open_in_memory().await.unwrap();
    store
        .apply_page(
            "p",
            "r",
            "old",
            &page(
                vec![
                    item("a", "A", None),
                    item("b", "B", None),
                    item("c", "C", None),
                ],
                &[],
                None,
            ),
            time(AT),
            None,
            false,
            &untyped_manifest(),
        )
        .await
        .unwrap();
    // `a` is unchanged, `b` changed, `c` is not mentioned.
    store
        .apply_page(
            "p",
            "r",
            "new",
            &page(vec![item("a", "A", None), item("b", "B2", None)], &[], None),
            time(AT),
            None,
            false,
            &untyped_manifest(),
        )
        .await
        .unwrap();
    store
        .apply_page(
            "q",
            "r",
            "old",
            &page(vec![item("z", "Z", None)], &[], None),
            time(AT),
            None,
            false,
            &untyped_manifest(),
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .delete_unseen("p", "r", "new", &untyped_manifest())
            .await
            .unwrap(),
        1
    );
    assert_eq!(ids(&store, "p", "r").await, ["a", "b"]);
    assert_eq!(ids(&store, "q", "r").await, ["z"]);
}

/// The failing statement is a trigger, created through a second connection to
/// the same file, that aborts the insert of the item `boom`. It fires on the
/// second upsert of the page every time, so the rollback is deterministic.
/// The first upsert's value rows are written before it, and the delete of
/// `keep` would remove `keep`'s after it.
#[tokio::test]
async fn a_failing_statement_rolls_the_whole_page_back() {
    let (store, m) = store_and_typed_manifest().await;
    store
        .apply_page(
            "p",
            "issue",
            "r0",
            &page(
                vec![fields_item("keep", json!({"comments": 1}))],
                &[],
                Some("c0"),
            ),
            time(AT),
            None,
            false,
            &m,
        )
        .await
        .unwrap();

    let mut conn = store.connect().await;
    sqlx::query(
        "CREATE TRIGGER boom BEFORE INSERT ON resource_items WHEN NEW.item_id = 'boom' \
         BEGIN SELECT RAISE(ABORT, 'boom'); END",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    conn.close().await.unwrap();

    let bad = page(
        vec![
            fields_item("fresh", json!({"comments": 2, "status": "open"})),
            fields_item("boom", json!({"comments": 3})),
        ],
        &["keep"],
        Some("c1"),
    );
    let err = store
        .apply_page("p", "issue", "r1", &bad, time(AT), None, false, &m)
        .await;
    assert!(matches!(err, Err(StoreError::Sqlx(_))), "{err:?}");
    assert_eq!(ids(&store, "p", "issue").await, ["keep"]);
    assert_eq!(
        store
            .sync_state("p", "issue")
            .await
            .unwrap()
            .cursor
            .as_deref(),
        Some("c0")
    );
    assert!(value_rows(&store, "issue", "fresh").await.is_empty());
    assert_eq!(
        value_rows(&store, "issue", "keep").await,
        vec![("comments".into(), 0, Some(1.0), None)]
    );
    assert_eq!(count_value_rows(&store, "issue").await, 1);
}

/// The last statement of the page, the cursor write, fails: the trigger aborts
/// every insert into and update of `resource_sync`. Everything before it
/// (the upserts and the delete of `keep`) must be undone with it.
#[tokio::test]
async fn a_failing_cursor_write_rolls_back_the_upserts_and_deletes() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("s.db");
    let store = Store::open(&db).await.unwrap();
    store
        .apply_page(
            "p",
            "r",
            "r0",
            &page(vec![item("keep", "K", None)], &[], Some("c0")),
            time(AT),
            Some("r0"),
            true,
            &untyped_manifest(),
        )
        .await
        .unwrap();

    let mut conn = SqliteConnectOptions::new()
        .filename(&db)
        .connect()
        .await
        .unwrap();
    for sql in [
        "CREATE TRIGGER no_cursor_insert BEFORE INSERT ON resource_sync \
         BEGIN SELECT RAISE(ABORT, 'no cursor'); END",
        "CREATE TRIGGER no_cursor_update BEFORE UPDATE ON resource_sync \
         BEGIN SELECT RAISE(ABORT, 'no cursor'); END",
    ] {
        sqlx::query(sql).execute(&mut conn).await.unwrap();
    }
    conn.close().await.unwrap();

    let bad = page(
        vec![item("fresh", "F", None), item("keep", "K2", None)],
        &["keep"],
        Some("c1"),
    );
    let before = store.sync_state("p", "r").await.unwrap();
    let err = store
        .apply_page(
            "p",
            "r",
            "r1",
            &bad,
            time(AT),
            Some("r1"),
            false,
            &untyped_manifest(),
        )
        .await;
    assert!(matches!(err, Err(StoreError::Sqlx(_))), "{err:?}");
    assert_eq!(store.sync_state("p", "r").await.unwrap(), before);
    assert_eq!(before.listing_id.as_deref(), Some("r0"));
    let page = store.list_items("p", "r", 10, None, None).await.unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, "keep");
    assert_eq!(page.items[0].title, "K");
    assert_eq!(
        store.sync_state("p", "r").await.unwrap().cursor.as_deref(),
        Some("c0")
    );
}

/// As above, with a delete that walked from a repository to its branches
/// before the cursor write failed: the repository, its branches and every
/// value row of theirs come back.
#[tokio::test]
async fn a_failing_cursor_write_restores_a_deleted_parent_its_children_and_their_values() {
    let (store, m) = store_and_three_level_manifest().await;
    let repository = |id: &str| fields_item(id, json!({"org": "o1"}));
    let branch = |id: &str, repository: &str| fields_item(id, json!({ "repository": repository }));
    apply(
        &store,
        &m,
        "repository",
        vec![repository("r1"), repository("r2")],
        &[],
    )
    .await;
    apply(
        &store,
        &m,
        "branch",
        vec![branch("b1", "r1"), branch("b2", "r1"), branch("b3", "r2")],
        &[],
    )
    .await;
    let values = all_value_rows(&store).await;
    // r1 and r2 by their org, b1 to b3 by their repository.
    assert_eq!(values.len(), 5);

    let mut conn = store.connect().await;
    for sql in [
        "CREATE TRIGGER no_cursor_insert BEFORE INSERT ON resource_sync \
         BEGIN SELECT RAISE(ABORT, 'no cursor'); END",
        "CREATE TRIGGER no_cursor_update BEFORE UPDATE ON resource_sync \
         BEGIN SELECT RAISE(ABORT, 'no cursor'); END",
    ] {
        sqlx::query(sql).execute(&mut conn).await.unwrap();
    }
    conn.close().await.unwrap();

    let err = store
        .apply_page(
            "p",
            "repository",
            "r1",
            &page(vec![], &["r1"], Some("c1")),
            time(AT),
            None,
            false,
            &m,
        )
        .await;
    assert!(matches!(err, Err(StoreError::Sqlx(_))), "{err:?}");
    assert_eq!(ids(&store, "p", "repository").await, ["r1", "r2"]);
    assert_eq!(ids(&store, "p", "branch").await, ["b1", "b2", "b3"]);
    assert_eq!(all_value_rows(&store).await, values);
}

#[tokio::test]
async fn q_escapes_like_wildcards_and_ignores_case() {
    let store = Store::open_in_memory().await.unwrap();
    store
        .apply_page(
            "p",
            "r",
            "r1",
            &page(
                vec![
                    item("1", "Up 100% faster", None),
                    item("2", "Up 1000 faster", None),
                    item("3", "snake_case name", None),
                    item("4", "snakeXcase name", None),
                    item("5", "back\\slash", None),
                    item("6", "Hello World", None),
                ],
                &[],
                None,
            ),
            time(AT),
            None,
            false,
            &untyped_manifest(),
        )
        .await
        .unwrap();
    let q = |q: &'static str| {
        let store = store.clone();
        async move {
            store
                .list_items("p", "r", 50, None, Some(q))
                .await
                .unwrap()
                .items
                .into_iter()
                .map(|i| i.id)
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(q("100%").await, ["1"]);
    assert_eq!(q("e_c").await, ["3"]);
    assert_eq!(q("k\\s").await, ["5"]);
    assert_eq!(q("hello w").await, ["6"]);
    assert_eq!(q("%").await, ["1"]);
}

#[tokio::test]
async fn q_applies_across_pages() {
    let store = Store::open_in_memory().await.unwrap();
    let items: Vec<_> = (0..5)
        .map(|i| item(&format!("m{i}"), "match", None))
        .chain((0..3).map(|i| item(&format!("x{i}"), "other", None)))
        .collect();
    store
        .apply_page(
            "p",
            "r",
            "r",
            &page(items, &[], None),
            time(AT),
            None,
            false,
            &untyped_manifest(),
        )
        .await
        .unwrap();
    let a = store
        .list_items("p", "r", 3, None, Some("MATCH"))
        .await
        .unwrap();
    assert_eq!(a.items.len(), 3);
    let b = store
        .list_items("p", "r", 3, a.next.as_deref(), Some("MATCH"))
        .await
        .unwrap();
    assert_eq!(b.items.len(), 2);
    assert!(b.next.is_none());
}

#[tokio::test]
async fn a_malformed_cursor_is_an_error_not_a_panic() {
    let store = Store::open_in_memory().await.unwrap();
    for bad in ["", "zz", "abc", "00", "7b7d", "5b5d", "ff"] {
        let r = store.list_items("p", "r", 10, Some(bad), None).await;
        assert!(matches!(r, Err(StoreError::BadCursor)), "{bad:?}: {r:?}");
    }
}

#[tokio::test]
async fn plugins_with_the_same_resource_kind_do_not_mix() {
    let store = Store::open_in_memory().await.unwrap();
    for (plugin, id) in [("one", "a"), ("two", "b")] {
        store
            .apply_page(
                plugin,
                "issues",
                "r",
                &page(vec![item(id, "T", None)], &[], Some(id)),
                time(AT),
                None,
                false,
                &untyped_manifest(),
            )
            .await
            .unwrap();
    }
    assert_eq!(ids(&store, "one", "issues").await, ["a"]);
    assert_eq!(ids(&store, "two", "issues").await, ["b"]);
    assert_eq!(store.count_items("one", "issues").await.unwrap(), 1);
    assert_eq!(
        store
            .sync_state("two", "issues")
            .await
            .unwrap()
            .cursor
            .as_deref(),
        Some("b")
    );
    assert_eq!(
        store
            .delete_unseen("one", "issues", "other", &untyped_manifest())
            .await
            .unwrap(),
        1
    );
    assert_eq!(ids(&store, "two", "issues").await, ["b"]);
}

#[tokio::test]
async fn delete_resource_clears_items_and_state() {
    let store = Store::open_in_memory().await.unwrap();
    for res in ["issues", "prs"] {
        store
            .apply_page(
                "p",
                res,
                "r",
                &page(vec![item("a", "A", None)], &[], Some("c")),
                time(AT),
                None,
                false,
                &untyped_manifest(),
            )
            .await
            .unwrap();
    }
    assert_eq!(store.known_resources("p").await.unwrap(), ["issues", "prs"]);
    assert_eq!(store.delete_resource("p", "issues").await.unwrap(), 1);
    assert_eq!(store.count_items("p", "issues").await.unwrap(), 0);
    assert_eq!(
        store.sync_state("p", "issues").await.unwrap(),
        SyncState::default()
    );
    assert_eq!(store.known_resources("p").await.unwrap(), ["prs"]);
    assert_eq!(store.count_items("p", "prs").await.unwrap(), 1);
}

#[tokio::test]
async fn resetting_a_plugins_state_replaces_its_config_and_sync_rows_but_keeps_its_items() {
    let store = Store::open_in_memory().await.unwrap();
    for plugin in ["p", "other"] {
        let config = PluginConfig {
            enabled: false,
            settings: json!({"a": 1}),
        };
        store.set_plugin_config(plugin, &config).await.unwrap();
        for res in ["issues", "prs"] {
            store
                .apply_page(
                    plugin,
                    res,
                    "r",
                    &page(vec![item("a", "A", None)], &[], Some("c")),
                    time(AT),
                    Some("r"),
                    true,
                    &untyped_manifest(),
                )
                .await
                .unwrap();
        }
    }
    let fresh = PluginConfig {
        enabled: true,
        settings: json!({"b": 2}),
    };
    store.reset_plugin_state("p", &fresh).await.unwrap();

    assert_eq!(store.plugin_config("p").await.unwrap(), Some(fresh));
    for res in ["issues", "prs"] {
        assert_eq!(
            store.sync_state("p", res).await.unwrap(),
            SyncState::default()
        );
        assert_eq!(store.count_items("p", res).await.unwrap(), 1);
        // Another plugin's rows are untouched.
        let other = store.sync_state("other", res).await.unwrap();
        assert_eq!(other.cursor.as_deref(), Some("c"));
    }
    assert_eq!(
        store
            .plugin_config("other")
            .await
            .unwrap()
            .unwrap()
            .settings,
        json!({"a": 1})
    );
}

#[tokio::test]
async fn known_resources_includes_state_only_and_item_only_kinds_once() {
    let store = Store::open_in_memory().await.unwrap();
    store
        .save_sync_state("p", "b", &SyncState::default())
        .await
        .unwrap();
    store
        .apply_page(
            "p",
            "a",
            "r",
            &page(vec![item("x", "X", None)], &[], None),
            time(AT),
            None,
            false,
            &untyped_manifest(),
        )
        .await
        .unwrap();
    store
        .apply_page(
            "p",
            "b",
            "r",
            &page(vec![item("x", "X", None)], &[], None),
            time(AT),
            None,
            false,
            &untyped_manifest(),
        )
        .await
        .unwrap();
    assert_eq!(store.known_resources("p").await.unwrap(), ["a", "b"]);
    assert!(store.known_resources("none").await.unwrap().is_empty());
}

#[tokio::test]
async fn migrating_from_a_database_at_0002_keeps_existing_rows() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("s.db");
    {
        let store = Store::open(&db).await.unwrap();
        store
            .insert_repo(&smithagents_core::agent::Repo {
                id: "2b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c35".parse().unwrap(),
                path: "/tmp/r".into(),
                source_control: Some(smithagents_core::agent::SourceControl::Git {
                    default_branch: "main".into(),
                }),
                created_at: time(AT),
            })
            .await
            .unwrap();
    }
    // Make it look like a database that never ran 0003.
    let mut conn = SqliteConnectOptions::new()
        .filename(&db)
        .connect()
        .await
        .unwrap();
    for sql in [
        "DROP TABLE plugin_config",
        "DROP TABLE resource_sync",
        "DROP TABLE resource_items",
        "DELETE FROM _sqlx_migrations WHERE version = 3",
    ] {
        sqlx::query(sql).execute(&mut conn).await.unwrap();
    }
    conn.close().await.unwrap();

    let store = Store::open(&db).await.unwrap();
    assert_eq!(store.list_repos().await.unwrap().len(), 1);
    store
        .set_plugin_config(
            "p",
            &PluginConfig {
                enabled: true,
                settings: json!({}),
            },
        )
        .await
        .unwrap();
    assert!(store.plugin_config("p").await.unwrap().is_some());
}

#[tokio::test]
async fn values_are_written_for_indexed_fields_and_follow_the_item() {
    // The typed test fixture; "plain" is not indexed.
    let (store, m) = store_and_typed_manifest().await;
    apply(
        &store,
        &m,
        "issue",
        vec![fields_item(
            "i1",
            json!({"status": "open", "comments": 3, "plain": "s"}),
        )],
        &[],
    )
    .await;
    assert_eq!(
        value_rows(&store, "issue", "i1").await,
        vec![
            ("comments".into(), 0, Some(3.0), None),
            ("status".into(), 0, None, Some("open".into()))
        ]
    );
    apply(
        &store,
        &m,
        "issue",
        vec![fields_item("i1", json!({"status": "closed"}))],
        &[],
    )
    .await;
    assert_eq!(
        value_rows(&store, "issue", "i1").await,
        vec![("status".into(), 0, None, Some("closed".into()))]
    );
    apply(&store, &m, "issue", vec![], &["i1"]).await;
    assert!(value_rows(&store, "issue", "i1").await.is_empty());
}

#[tokio::test]
async fn a_tag_is_a_row_of_its_own_with_a_folded_copy() {
    let (store, m) = store_and_typed_manifest().await;
    apply(
        &store,
        &m,
        "issue",
        vec![fields_item(
            "i1",
            json!({"labels": ["UI", "bug"], "summary": "Crash on Save"}),
        )],
        &[],
    )
    .await;
    assert_eq!(
        value_rows(&store, "issue", "i1").await,
        vec![
            ("labels".into(), 0, None, Some("UI".into())),
            ("labels".into(), 1, None, Some("bug".into())),
            ("summary".into(), 0, None, Some("Crash on Save".into())),
        ]
    );
    assert_eq!(folded(&store, "issue", "i1", "labels").await, ["ui", "bug"]);
    assert_eq!(
        folded(&store, "issue", "i1", "summary").await,
        ["crash on save"]
    );
}

#[tokio::test]
async fn an_unchanged_upsert_leaves_its_value_rows() {
    let (store, typed) = store_and_typed_manifest().await;
    let i1 = fields_item("i1", json!({"comments": 3}));
    apply(&store, &typed, "issue", vec![i1.clone()], &[]).await;
    // Under a manifest that indexes nothing, the same item is unchanged, so
    // its rows are not rewritten.
    assert_eq!(
        apply(&store, &untyped_manifest(), "issue", vec![i1], &[]).await,
        (0, 0)
    );
    assert_eq!(
        value_rows(&store, "issue", "i1").await,
        vec![("comments".into(), 0, Some(3.0), None)]
    );
}

#[tokio::test]
async fn deleting_a_parent_deletes_its_children_and_theirs() {
    // org <- repository <- branch
    let (store, m) = store_and_three_level_manifest().await;
    seed_three_levels(&store, &m).await;
    // Only the org itself counts.
    assert_eq!(apply(&store, &m, "org", vec![], &["o1"]).await, (0, 1));
    assert_eq!(ids(&store, "p", "org").await, ["o2"]);
    assert_eq!(ids(&store, "p", "repository").await, Vec::<String>::new());
    assert_eq!(ids(&store, "p", "branch").await, vec!["other-org-branch"]);
    assert_eq!(count_value_rows(&store, "repository").await, 0);
    assert_eq!(count_value_rows(&store, "branch").await, 1);
}

#[tokio::test]
async fn a_complete_listing_removes_the_children_of_what_it_no_longer_returns() {
    let (store, m) = store_and_three_level_manifest().await;
    let repository = |id: &str| fields_item(id, json!({"org": "o1"}));
    let branch = |id: &str, repository: &str| fields_item(id, json!({ "repository": repository }));
    apply(
        &store,
        &m,
        "repository",
        vec![repository("r1"), repository("r2")],
        &[],
    )
    .await;
    apply(
        &store,
        &m,
        "branch",
        vec![branch("b1", "r1"), branch("b2", "r2"), branch("b3", "r2")],
        &[],
    )
    .await;
    // A whole listing "L2" returns only r1.
    store
        .apply_page(
            "p",
            "repository",
            "L2",
            &page(vec![repository("r1")], &[], None),
            time(AT),
            None,
            false,
            &m,
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .delete_unseen("p", "repository", "L2", &m)
            .await
            .unwrap(),
        1
    );
    assert_eq!(ids(&store, "p", "repository").await, ["r1"]);
    assert_eq!(ids(&store, "p", "branch").await, ["b1"]);
    assert_eq!(count_value_rows(&store, "repository").await, 1);
    assert_eq!(count_value_rows(&store, "branch").await, 1);
}

#[tokio::test]
async fn rebuild_values_follows_a_new_declaration() {
    // Review Focus 1
    let (store, untyped) = store_and_untyped_manifest().await;
    apply(
        &store,
        &untyped,
        "issue",
        vec![
            fields_item("i1", json!({"comments": 3})),
            fields_item("i2", json!({"comments": "many"})),
        ],
        &[],
    )
    .await;
    assert_eq!(count_value_rows(&store, "issue").await, 0);
    // comments: number, sortable
    let typed = typed_manifest();
    assert_eq!(
        store
            .rebuild_values("p", typed.resource("issue").unwrap())
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        value_rows(&store, "issue", "i1").await,
        vec![("comments".into(), 0, Some(3.0), None)]
    );
    assert!(
        value_rows(&store, "issue", "i2").await.is_empty(),
        "a value that no longer fits reads as none"
    );
}

#[tokio::test]
async fn rebuild_values_rewrites_every_batch_and_only_its_resource() {
    let (store, typed) = store_and_typed_manifest().await;
    // Three batches: 500, 500 and 1.
    let issues = (0..1001)
        .map(|n| fields_item(&format!("i{n:04}"), json!({ "comments": n })))
        .collect();
    apply(&store, &typed, "issue", issues, &[]).await;
    apply(
        &store,
        &typed,
        "branch",
        vec![fields_item("b1", json!({"repository": "r1"}))],
        &[],
    )
    .await;
    assert_eq!(count_value_rows(&store, "issue").await, 1001);

    let untyped = untyped_manifest();
    let rebuilt = store
        .rebuild_values("p", untyped.resource("issue").unwrap())
        .await
        .unwrap();
    assert_eq!(rebuilt, 1001);
    assert_eq!(count_value_rows(&store, "issue").await, 0);
    assert_eq!(count_value_rows(&store, "branch").await, 1);

    let rebuilt = store
        .rebuild_values("p", typed.resource("issue").unwrap())
        .await
        .unwrap();
    assert_eq!(rebuilt, 1001);
    assert_eq!(count_value_rows(&store, "issue").await, 1001);
    assert_eq!(
        value_rows(&store, "issue", "i1000").await,
        vec![("comments".into(), 0, Some(1000.0), None)]
    );
}

#[tokio::test]
async fn restart_listing_forgets_the_cursor_and_records_the_fingerprint() {
    let store = Store::open_in_memory().await.unwrap();
    store
        .apply_page(
            "p",
            "issue",
            "l1",
            &page(vec![], &[], Some("c1")),
            time(AT),
            Some("l1"),
            true,
            &typed_manifest(),
        )
        .await
        .unwrap();
    let t = time("2026-11-26T12:00:00Z");
    store.restart_listing("p", "issue", "fp", t).await.unwrap();
    let state = store.sync_state("p", "issue").await.unwrap();
    assert_eq!(state.cursor, None);
    assert_eq!(state.listing_id, None);
    assert_eq!(state.next_due_at, Some(t));
    assert_eq!(state.schema.as_deref(), Some("fp"));

    // The manager saves the state it holds, which may predate the restart:
    // the fingerprint stays as recorded.
    let held = SyncState {
        failures: 1,
        ..SyncState::default()
    };
    store.save_sync_state("p", "issue", &held).await.unwrap();
    let state = store.sync_state("p", "issue").await.unwrap();
    assert_eq!(state.failures, 1);
    assert_eq!(state.schema.as_deref(), Some("fp"));

    // A resource with no state yet gets a row.
    store.restart_listing("p", "branch", "", t).await.unwrap();
    let state = store.sync_state("p", "branch").await.unwrap();
    assert_eq!(state.next_due_at, Some(t));
    assert_eq!(state.schema.as_deref(), Some(""));
}

#[tokio::test]
async fn delete_resource_removes_its_value_rows() {
    let (store, m) = store_and_typed_manifest().await;
    apply(
        &store,
        &m,
        "issue",
        vec![fields_item("i1", json!({"comments": 1}))],
        &[],
    )
    .await;
    apply(
        &store,
        &m,
        "branch",
        vec![fields_item("b1", json!({"repository": "r1"}))],
        &[],
    )
    .await;
    assert_eq!(store.delete_resource("p", "issue").await.unwrap(), 1);
    assert_eq!(count_value_rows(&store, "issue").await, 0);
    assert_eq!(count_value_rows(&store, "branch").await, 1);
}

#[tokio::test]
async fn one_complete_listing_removes_thousands_of_parents_with_their_descendants() {
    const ORGS: u32 = 2500;
    let (store, m) = store_and_three_level_manifest().await;
    // Each org has two repositories, and each repository one branch; "kept"
    // has one of each.
    let orgs = (0..ORGS)
        .map(|o| format!("o{o}"))
        .chain(["kept".to_string()])
        .map(|o| fields_item(&o, json!({})))
        .collect();
    let repositories = (0..ORGS)
        .flat_map(|o| (0..2).map(move |r| (format!("o{o}-r{r}"), format!("o{o}"))))
        .chain([("kept-r".to_string(), "kept".to_string())])
        .map(|(r, o)| fields_item(&r, json!({ "org": o })))
        .collect();
    let branches = (0..ORGS)
        .flat_map(|o| (0..2).map(move |r| (format!("o{o}-r{r}-b"), format!("o{o}-r{r}"))))
        .chain([("kept-b".to_string(), "kept-r".to_string())])
        .map(|(b, r)| fields_item(&b, json!({ "repository": r })))
        .collect();
    apply(&store, &m, "org", orgs, &[]).await;
    apply(&store, &m, "repository", repositories, &[]).await;
    apply(&store, &m, "branch", branches, &[]).await;
    assert_eq!(store.count_items("p", "branch").await.unwrap(), 5001);

    // A whole listing "L2" returns only "kept".
    store
        .apply_page(
            "p",
            "org",
            "L2",
            &page(vec![fields_item("kept", json!({}))], &[], None),
            time(AT),
            None,
            false,
            &m,
        )
        .await
        .unwrap();
    assert_eq!(
        store.delete_unseen("p", "org", "L2", &m).await.unwrap(),
        ORGS
    );
    assert_eq!(ids(&store, "p", "org").await, ["kept"]);
    assert_eq!(ids(&store, "p", "repository").await, ["kept-r"]);
    assert_eq!(ids(&store, "p", "branch").await, ["kept-b"]);
    let value = |resource: &str, item: &str, field: &str, parent: &str| {
        let parent = Some(parent.to_string());
        (
            resource.to_string(),
            item.to_string(),
            field.to_string(),
            0,
            None,
            parent.clone(),
            parent,
        )
    };
    assert_eq!(
        all_value_rows(&store).await,
        vec![
            value("branch", "kept-b", "repository", "kept-r"),
            value("repository", "kept-r", "org", "kept"),
        ]
    );
}

#[tokio::test]
async fn a_changed_upsert_into_an_undeclared_resource_clears_its_value_rows() {
    let (store, typed) = store_and_typed_manifest().await;
    apply(
        &store,
        &typed,
        "issue",
        vec![fields_item("i1", json!({"comments": 3}))],
        &[],
    )
    .await;
    // This manifest has no `issue`: nothing of the item is indexed.
    let other = three_level_manifest();
    assert_eq!(
        apply(
            &store,
            &other,
            "issue",
            vec![fields_item("i1", json!({"comments": 4}))],
            &[]
        )
        .await,
        (1, 0)
    );
    assert!(value_rows(&store, "issue", "i1").await.is_empty());
}
