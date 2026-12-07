//! Plugin configuration, sync state and resource items in the store.

use std::ops::Deref;
use std::path::PathBuf;

use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{json, Value};
use smithagents_core::plugin::ItemsPage;
use smithagents_plugin_protocol::{
    Filter, Item, Manifest, ResourceDecl, SortDecl, SortDir, SyncPage,
};
use smithagents_server::store::{Applied, ItemsQuery, PluginConfig, Store, StoreError, SyncState};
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

/// The typed test fixture's `issue`: `comments` and `created_at` sort;
/// every field but `home` and `plain` filters.
fn typed_resource() -> ResourceDecl {
    typed_manifest().resource("issue").unwrap().clone()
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

/// A resource of kind `kind` that declares no fields.
fn untyped_resource(kind: &str) -> ResourceDecl {
    Manifest::parse(&format!(
        "id = \"untyped\"\n{HEAD}\n[[resources]]\nkind = \"{kind}\"\nlabel = \"{kind}\"\n\
         interval_secs = 60\n"
    ))
    .unwrap()
    .resource(kind)
    .unwrap()
    .clone()
}

/// A plugin with one resource, `kind`, that declares the one field `field`
/// (the body of its TOML table).
fn one_field_manifest(kind: &str, field: &str) -> Manifest {
    Manifest::parse(&format!(
        "id = \"one\"\n{HEAD}\n[[resources]]\nkind = \"{kind}\"\nlabel = \"{kind}\"\n\
         interval_secs = 60\n\n[[resources.fields]]\n{field}"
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
            .filename(Store::cache_db_path(&self.db))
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
    Item::new(id, id.to_uppercase()).with_fields(fields)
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
        .map(counts)
        .unwrap()
}

/// What a page or a sweep changed of its own resource: `(upserted, deleted)`.
fn counts(applied: Applied) -> (u32, u32) {
    (applied.upserted, applied.deleted)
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
    Item::new(id, title)
        .with_url(Some(format!("https://example.com/{id}")))
        .with_updated_at(updated.map(time))
        .with_version(Some("1".into()))
        .with_fields(json!({"n": id}))
}

fn page(upserts: Vec<Item>, deletes: &[&str], cursor: Option<&str>) -> SyncPage {
    SyncPage::new(upserts)
        .with_deletes(deletes.iter().map(|s| (*s).into()).collect())
        .with_next_cursor(cursor.map(Into::into))
}

const AT: &str = "2026-11-26T10:00:00Z";

/// The sort the daemon gives a listing that names none
/// ([`SortDecl::default`]): the store itself has no default.
const NEWEST_FIRST: (&str, SortDir) = ("updated_at", SortDir::Desc);

/// A listing newest first, one item a page, with nothing else.
fn listing<'a>() -> ItemsQuery<'a> {
    ItemsQuery {
        limit: 1,
        after: None,
        q: None,
        sort: NEWEST_FIRST,
        filter: None,
        parent: None,
    }
}

#[test]
fn newest_first_is_the_one_default_sort() {
    let default = SortDecl::default();
    assert_eq!((default.by.as_str(), default.dir), NEWEST_FIRST);
}

/// Every id of `resource` in the order of a listing that names no sort.
async fn ids(store: &Store, plugin: &str, resource: &str) -> Vec<String> {
    let decl = untyped_resource(resource);
    let mut out = vec![];
    let mut after: Option<String> = None;
    loop {
        let query = ItemsQuery {
            limit: 200,
            after: after.as_deref(),
            ..listing()
        };
        let p = store
            .list_items(plugin, &decl, &query, time(AT))
            .await
            .unwrap();
        out.extend(p.items.into_iter().map(|i| i.id));
        match p.next {
            Some(n) => after = Some(n),
            None => return out,
        }
    }
}

/// One page of the plugin `p`'s `kind`, as a listing that names no sort,
/// filter or parent gives it: newest first.
async fn list(
    store: &Store,
    kind: &str,
    limit: u32,
    after: Option<&str>,
    q: Option<&str>,
) -> Result<ItemsPage, StoreError> {
    let query = ItemsQuery {
        limit,
        after,
        q,
        ..listing()
    };
    store
        .list_items("p", &untyped_resource(kind), &query, time(AT))
        .await
}

fn sort(key: &str, dir: SortDir) -> (&str, SortDir) {
    (key, dir)
}

/// A query with this sort, page size and token, and nothing else.
fn q<'a>(sort: (&'a str, SortDir), limit: u32, after: Option<&'a str>) -> ItemsQuery<'a> {
    ItemsQuery {
        limit,
        after,
        sort,
        ..listing()
    }
}

/// Every id `query` lists for the plugin `p`, page after page from the
/// first, measured from `now`.
async fn walk_query(
    store: &Store,
    decl: &ResourceDecl,
    query: ItemsQuery<'_>,
    now: DateTime<Utc>,
) -> Vec<String> {
    let mut seen = vec![];
    let mut after: Option<String> = None;
    for _ in 0..100 {
        let page = store
            .list_items(
                "p",
                decl,
                &ItemsQuery {
                    after: after.as_deref(),
                    ..query
                },
                now,
            )
            .await
            .unwrap();
        seen.extend(page.items.into_iter().map(|i| i.id));
        match page.next {
            Some(n) => after = Some(n),
            None => return seen,
        }
    }
    panic!("the listing did not end; it gave {seen:?}");
}

/// Every id a listing sorted by `sort` gives, `limit` at a time.
async fn walk(
    store: &Store,
    decl: &ResourceDecl,
    sort: (&str, SortDir),
    limit: u32,
) -> Vec<String> {
    walk_query(store, decl, q(sort, limit, None), time(AT)).await
}

/// The ids, in the default order, of the records of `decl` that `raw`
/// selects, measured from `now`.
async fn matching_at(
    store: &Store,
    decl: &ResourceDecl,
    raw: Value,
    now: DateTime<Utc>,
) -> Vec<String> {
    let filter = Filter::parse(&raw, decl).unwrap();
    let query = ItemsQuery {
        limit: 50,
        filter: Some(&filter),
        ..listing()
    };
    walk_query(store, decl, query, now).await
}

/// A store holding `issue` records with these `comments` (`None`: no
/// value), and the typed `issue`.
async fn store_with_issues(comments: &[(&str, Option<i64>)]) -> (Store, ResourceDecl) {
    let store = Store::open_in_memory().await.unwrap();
    let issues = comments
        .iter()
        .map(|(id, n)| fields_item(id, json!({ "comments": n })))
        .collect();
    apply(&store, &typed_manifest(), "issue", issues, &[]).await;
    (store, typed_resource())
}

/// The four issues of the typed test fixture's table, none with an
/// `updated_at`.
async fn store_with_fixture_issues() -> (Store, ResourceDecl) {
    let store = Store::open_in_memory().await.unwrap();
    let issues = vec![
        fields_item(
            "a",
            json!({"status": "open", "labels": ["bug"], "private": true, "comments": 0,
                   "summary": "Crash on save", "created_at": "2026-01-10T00:00:00Z",
                   "repository": "r1"}),
        ),
        fields_item(
            "b",
            json!({"status": "closed", "labels": ["ui", "bug"], "private": false, "comments": 5,
                   "summary": "typo", "created_at": "2026-03-10T00:00:00Z", "repository": "r2"}),
        ),
        fields_item(
            "c",
            json!({"status": "triaged-by-robot", "labels": [], "private": false, "comments": 12,
                   "summary": "crash at start", "created_at": "2026-03-10T00:00:00Z",
                   "repository": "r2"}),
        ),
        fields_item(
            "d",
            json!({"status": "open", "labels": ["ui"], "repository": "r1"}),
        ),
    ];
    apply(&store, &typed_manifest(), "issue", issues, &[]).await;
    (store, typed_resource())
}

fn hex(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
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

    let first = list(&store, "r", 4, None, None).await.unwrap();
    assert_eq!(first.items.len(), 4);
    let next = first.next.clone().expect("more items");
    let second = list(&store, "r", 4, Some(&next), None).await.unwrap();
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
        let p = list(&store, "r", 1, after.as_deref(), None).await.unwrap();
        seen.extend(p.items.into_iter().map(|i| i.id));
        match p.next {
            Some(n) => after = Some(n),
            None => break,
        }
    }
    assert_eq!(seen, got);
}

#[tokio::test]
async fn a_record_is_read_by_its_exact_address_only() {
    let store = Store::open_in_memory().await.unwrap();
    for (plugin, resource, id) in [
        ("p", "issue", "a/b"),
        ("q", "issue", "a/b"),
        ("p", "other", "c"),
    ] {
        let title = format!("{plugin} {resource} {id}");
        store
            .apply_page(
                plugin,
                resource,
                "run1",
                &page(vec![item(id, &title, Some(AT))], &[], None),
                time(AT),
                None,
                false,
                &untyped_manifest(),
            )
            .await
            .unwrap();
    }

    let got = store.get_item("p", "issue", "a/b").await.unwrap().unwrap();
    assert_eq!(
        (got.id.as_str(), got.title.as_str(), got.url.as_deref()),
        ("a/b", "p issue a/b", Some("https://example.com/a/b"))
    );
    assert_eq!(got.fields, json!({"n": "a/b"}));
    assert_eq!((got.updated_at, got.synced_at), (Some(time(AT)), time(AT)));
    // Another plugin's record of the same id is its own.
    let theirs = store.get_item("q", "issue", "a/b").await.unwrap().unwrap();
    assert_eq!(theirs.title, "q issue a/b");

    // Nothing else is ever read: the three are compared whole, byte for
    // byte, never as a pattern or a path.
    for (plugin, resource, id) in [
        ("p", "other", "a/b"),
        ("p", "issue", "c"),
        ("p", "issue", "A/B"),
        ("p", "issue", "a%2Fb"),
        ("p", "issue", "a/b\0"),
        ("p", "issue", "a/b "),
        ("p", "issue", "%"),
        ("p", "issue", "_/b"),
        ("p", "issue", "a/%"),
        ("p", "issue", "../q/issue/a/b"),
        ("p", "issue", "a/b' OR '1'='1"),
        ("p", "%", "a/b"),
        ("%", "issue", "a/b"),
        ("p", "issue", ""),
    ] {
        assert_eq!(
            store.get_item(plugin, resource, id).await.unwrap(),
            None,
            "{plugin} {resource} {id:?}"
        );
    }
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
    let p = list(&store, "r", 0, None, None).await.unwrap();
    assert_eq!(p.items.len(), 1);
    assert!(p.next.is_some());
    let p = list(&store, "r", 100_000, None, None).await.unwrap();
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
            .map(counts)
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
            .map(counts)
            .unwrap(),
        (0, 0)
    );
    // The unchanged rows carry run2 now, so run2 leaves them alone.
    assert_eq!(
        store
            .delete_unseen("p", "r", "run2", time(AT), &untyped_manifest())
            .await
            .unwrap()
            .deleted,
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
        {
            let mut it = base.clone();
            it.title = "A2".into();
            it
        },
        {
            let mut it = base.clone();
            it.url = None;
            it
        },
        {
            let mut it = base.clone();
            it.updated_at = None;
            it
        },
        {
            let mut it = base.clone();
            it.version = Some("2".into());
            it
        },
        {
            let mut it = base.clone();
            it.fields = json!({"n": "other"});
            it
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
                .map(counts)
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
    let applied = store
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
    assert_eq!(counts(applied), (0, 1));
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
            .delete_unseen("p", "r", "new", time(AT), &untyped_manifest())
            .await
            .unwrap()
            .deleted,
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
        .filename(Store::cache_db_path(&db))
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
    let page = list(&store, "r", 10, None, None).await.unwrap();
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
            list(&store, "r", 50, None, Some(q))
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
    let a = list(&store, "r", 3, None, Some("MATCH")).await.unwrap();
    assert_eq!(a.items.len(), 3);
    let b = list(&store, "r", 3, a.next.as_deref(), Some("MATCH"))
        .await
        .unwrap();
    assert_eq!(b.items.len(), 2);
    assert!(b.next.is_none());
}

#[tokio::test]
async fn a_malformed_cursor_is_an_error_not_a_panic() {
    let store = Store::open_in_memory().await.unwrap();
    for bad in ["", "zz", "abc", "00", "7b7d", "5b5d", "ff"] {
        let r = list(&store, "r", 10, Some(bad), None).await;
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
            .delete_unseen("one", "issues", "other", time(AT), &untyped_manifest())
            .await
            .unwrap()
            .deleted,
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
        let opts = SqliteConnectOptions::new()
            .filename(&db)
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = sqlx::SqlitePool::connect_with(opts).await.unwrap();
        let mut m = sqlx::migrate!("./migrations");
        m.migrations = m
            .migrations
            .iter()
            .filter(|x| x.version < 3)
            .cloned()
            .collect::<Vec<_>>()
            .into();
        m.run(&pool).await.unwrap();
        sqlx::query("INSERT INTO repos (id, path, default_branch, created_at) VALUES (?, ?, ?, ?)")
            .bind("2b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c35")
            .bind("/tmp/r")
            .bind("main")
            .bind(AT)
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
    }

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
async fn a_cascade_restarts_the_listing_of_every_resource_it_removed_rows_from() {
    // org <- repository <- branch, as seed_three_levels makes them.
    let (store, m) = store_and_three_level_manifest().await;
    seed_three_levels(&store, &m).await;
    store
        .restart_listing("p", "branch", "fp-branch", time(AT))
        .await
        .unwrap();
    let midway = |cursor: &str| SyncState {
        cursor: Some(cursor.into()),
        listing_id: Some("L1".into()),
        listing_from_start: false,
        next_due_at: Some(time("2026-12-01T00:00:00Z")),
        last_run_at: Some(time("2026-11-26T09:00:00Z")),
        last_error: Some("timed out".into()),
        failures: 2,
        ..SyncState::default()
    };
    store
        .save_sync_state("p", "repository", &midway("r-cur"))
        .await
        .unwrap();
    store
        .save_sync_state("p", "branch", &midway("b-cur"))
        .await
        .unwrap();

    // o2 has no stored repository: nothing below it goes, nothing restarts.
    let quiet = store
        .apply_page(
            "p",
            "org",
            "run",
            &page(vec![], &["o2"], None),
            time(AT),
            None,
            false,
            &m,
        )
        .await
        .unwrap();
    assert_eq!(
        (quiet.deleted, quiet.restarted.as_slice()),
        (1, &[] as &[String])
    );
    assert_eq!(
        store
            .sync_state("p", "branch")
            .await
            .unwrap()
            .cursor
            .as_deref(),
        Some("b-cur")
    );

    // o1 takes r1 and r2, and b1 and b2 with them.
    let applied = store
        .apply_page(
            "p",
            "org",
            "run",
            &page(vec![], &["o1"], Some("o-cur")),
            time(AT),
            None,
            false,
            &m,
        )
        .await
        .unwrap();
    assert_eq!(applied.restarted, ["branch", "repository"]);
    for kind in ["repository", "branch"] {
        let s = store.sync_state("p", kind).await.unwrap();
        assert_eq!(
            (s.cursor, s.listing_id, s.listing_from_start, s.next_due_at),
            (None, None, true, Some(time(AT))),
            "{kind}"
        );
        // The rest of the row stays.
        let before = midway("");
        assert_eq!(
            (s.last_run_at, s.last_error, s.failures),
            (before.last_run_at, before.last_error, before.failures),
            "{kind}"
        );
    }
    assert_eq!(
        store
            .sync_state("p", "branch")
            .await
            .unwrap()
            .schema
            .as_deref(),
        Some("fp-branch")
    );
    assert_eq!(
        store
            .sync_state("p", "org")
            .await
            .unwrap()
            .cursor
            .as_deref(),
        Some("o-cur")
    );
    // No value row of a removed item stays behind.
    assert_eq!(count_value_rows(&store, "repository").await, 0);
    assert_eq!(count_value_rows(&store, "branch").await, 1);
}

/// Repositories `r1` and `r2` under `o1`, which is not stored; branch `b1`
/// under `r1`, and `b2` and `b3` under `r2`.
async fn seed_repositories_and_branches(store: &Store, m: &Manifest) {
    let branch = |id: &str, repository: &str| fields_item(id, json!({ "repository": repository }));
    apply(
        store,
        m,
        "repository",
        vec![repository_of_o1("r1"), repository_of_o1("r2")],
        &[],
    )
    .await;
    apply(
        store,
        m,
        "branch",
        vec![branch("b1", "r1"), branch("b2", "r2"), branch("b3", "r2")],
        &[],
    )
    .await;
}

fn repository_of_o1(id: &str) -> Item {
    fields_item(id, json!({"org": "o1"}))
}

/// The whole listing `listing` of `repository`, which returns only `r1`:
/// its one page, then the sweep after it.
async fn list_only_r1(store: &Store, m: &Manifest, listing: &str) -> Applied {
    store
        .apply_page(
            "p",
            "repository",
            listing,
            &page(vec![repository_of_o1("r1")], &[], None),
            time(AT),
            None,
            false,
            m,
        )
        .await
        .unwrap();
    store
        .delete_unseen("p", "repository", listing, time(AT), m)
        .await
        .unwrap()
}

#[tokio::test]
async fn a_complete_listing_removes_the_children_of_what_it_no_longer_returns() {
    let (store, m) = store_and_three_level_manifest().await;
    seed_repositories_and_branches(&store, &m).await;
    assert_eq!(list_only_r1(&store, &m, "L2").await.deleted, 1);
    assert_eq!(ids(&store, "p", "repository").await, ["r1"]);
    assert_eq!(ids(&store, "p", "branch").await, ["b1"]);
    assert_eq!(count_value_rows(&store, "repository").await, 1);
    assert_eq!(count_value_rows(&store, "branch").await, 1);
}

#[tokio::test]
async fn the_sweep_of_a_complete_listing_restarts_the_children_it_removed() {
    let (store, m) = store_and_three_level_manifest().await;
    seed_repositories_and_branches(&store, &m).await;
    let midway = SyncState {
        cursor: Some("b-cur".into()),
        listing_id: Some("B1".into()),
        next_due_at: Some(time("2026-12-01T00:00:00Z")),
        ..SyncState::default()
    };
    store.save_sync_state("p", "branch", &midway).await.unwrap();

    // r2 goes, and b2 and b3 with it.
    let swept = list_only_r1(&store, &m, "L2").await;
    assert_eq!(
        (swept.deleted, swept.restarted.as_slice()),
        (1, ["branch".to_string()].as_slice())
    );
    let s = store.sync_state("p", "branch").await.unwrap();
    assert_eq!(
        (s.cursor, s.listing_id, s.listing_from_start, s.next_due_at),
        (None, None, true, Some(time(AT)))
    );

    // r3 has no branch: the sweep that removes it restarts nothing.
    store.save_sync_state("p", "branch", &midway).await.unwrap();
    apply(&store, &m, "repository", vec![repository_of_o1("r3")], &[]).await;
    let swept = list_only_r1(&store, &m, "L3").await;
    assert_eq!(
        (swept.deleted, swept.restarted.as_slice()),
        (1, &[] as &[String])
    );
    assert_eq!(store.sync_state("p", "branch").await.unwrap(), midway);
    assert_eq!(ids(&store, "p", "branch").await, ["b1"]);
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
async fn a_rebuild_leaves_the_rows_that_storing_the_same_items_leaves() {
    // Three batches (500, 500 and 201) of issues with a value for every
    // indexed field, three tags, text in mixed case, a time with a
    // fraction; every hundredth one has a `comments` that does not fit.
    let issues: Vec<Item> = (0..1201usize)
        .map(|n| {
            let comments = if n % 100 == 0 {
                json!("many")
            } else {
                json!(n)
            };
            let status = ["open", "Closed", "Triaged"][n % 3];
            fields_item(
                &format!("i{n:04}"),
                json!({"status": status, "private": n % 2 == 0,
                       "labels": [format!("Bug{}", n % 7), format!("ui{}", n % 5), "Été"],
                       "comments": comments, "summary": format!("Crash N°{n} ÉCRAN"),
                       "created_at": format!("2026-01-{:02}T10:00:00.{n:09}Z", n % 28 + 1),
                       "repository": format!("r{}", n % 9), "home": "https://example.com/a"}),
            )
        })
        .collect();
    let typed = typed_manifest();

    // As storing them under the typed declaration leaves them.
    let stored = file_store().await;
    for chunk in issues.chunks(500) {
        apply(&stored, &typed, "issue", chunk.to_vec(), &[]).await;
    }
    let expected = all_value_rows(&stored).await;
    assert_eq!(expected.len(), 1201 * 9 - 13);

    // Stored under a declaration that indexes only `home`, then rebuilt.
    let rebuilt = file_store().await;
    let older = one_field_manifest(
        "issue",
        "key = \"home\"\nlabel = \"Home\"\ntype = \"link\"\nfilterable = true\n",
    );
    for chunk in issues.chunks(500) {
        apply(&rebuilt, &older, "issue", chunk.to_vec(), &[]).await;
    }
    assert_eq!(count_value_rows(&rebuilt, "issue").await, 1201);
    assert_eq!(
        rebuilt
            .rebuild_values("p", typed.resource("issue").unwrap())
            .await
            .unwrap(),
        1201
    );
    assert_eq!(all_value_rows(&rebuilt).await, expected);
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
        store
            .delete_unseen("p", "org", "L2", time(AT), &m)
            .await
            .unwrap()
            .deleted,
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
    assert_eq!(
        value_rows(&store, "issue", "i1").await,
        [("comments".to_string(), 0, Some(3.0), None)]
    );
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

#[tokio::test]
async fn sorts_by_a_field_with_nulls_last_both_ways() {
    let (store, decl) =
        store_with_issues(&[("a", Some(3)), ("b", None), ("c", Some(1)), ("d", Some(2))]).await;
    assert_eq!(
        walk(&store, &decl, sort("comments", SortDir::Asc), 10).await,
        ["c", "d", "a", "b"]
    );
    assert_eq!(
        walk(&store, &decl, sort("comments", SortDir::Desc), 10).await,
        ["a", "d", "c", "b"]
    );
}

#[tokio::test]
async fn title_text_and_datetime_fields_sort_by_their_values() {
    // The title ignores case; "Alpha" and "alpha" tie, so their ids decide.
    let store = Store::open_in_memory().await.unwrap();
    let titled = |id: &str, title: &str| {
        let mut it = fields_item(id, json!({}));
        it.title = title.into();
        it
    };
    apply(
        &store,
        &typed_manifest(),
        "issue",
        vec![
            titled("1", "beta"),
            titled("2", "Alpha"),
            titled("3", "alpha"),
            titled("4", "Gamma"),
        ],
        &[],
    )
    .await;
    let issue = typed_resource();
    assert_eq!(
        walk(&store, &issue, sort("title", SortDir::Asc), 1).await,
        ["2", "3", "1", "4"]
    );
    assert_eq!(
        walk(&store, &issue, sort("title", SortDir::Desc), 1).await,
        ["4", "1", "2", "3"]
    );

    // A datetime by its instant: b and c share one.
    let (store, issue) = store_with_fixture_issues().await;
    assert_eq!(
        walk(&store, &issue, sort("created_at", SortDir::Desc), 1).await,
        ["b", "c", "a", "d"]
    );
    assert_eq!(
        walk(&store, &issue, sort("created_at", SortDir::Asc), 1).await,
        ["a", "b", "c", "d"]
    );

    // A text field by its lower-cased copy: by its own text, "Beta" would
    // come first.
    let manifest = one_field_manifest(
        "note",
        "key = \"name\"\nlabel = \"Name\"\ntype = \"text\"\nsortable = true\n",
    );
    let note = manifest.resource("note").unwrap();
    let store = Store::open_in_memory().await.unwrap();
    apply(
        &store,
        &manifest,
        "note",
        vec![
            fields_item("n1", json!({"name": "Beta"})),
            fields_item("n2", json!({"name": "alpha"})),
            fields_item("n3", json!({"name": "gamma"})),
            fields_item("n4", json!({})),
        ],
        &[],
    )
    .await;
    assert_eq!(
        walk(&store, note, sort("name", SortDir::Asc), 1).await,
        ["n2", "n1", "n3", "n4"]
    );
    assert_eq!(
        walk(&store, note, sort("name", SortDir::Desc), 1).await,
        ["n3", "n1", "n2", "n4"]
    );
}

#[tokio::test]
async fn ties_and_missing_values_page_without_skipping_or_repeating() {
    // Review Focus 3: five with comments = 1, two with none; page size 2.
    let (store, decl) = store_with_issues(&[
        ("n2", None),
        ("i3", Some(1)),
        ("i1", Some(1)),
        ("n1", None),
        ("i5", Some(1)),
        ("i2", Some(1)),
        ("i4", Some(1)),
    ])
    .await;
    let all = ["i1", "i2", "i3", "i4", "i5", "n1", "n2"];
    assert_eq!(
        walk(&store, &decl, sort("comments", SortDir::Asc), 2).await,
        all
    );
    assert_eq!(
        walk(&store, &decl, sort("comments", SortDir::Desc), 2).await,
        all
    );
}

#[tokio::test]
async fn a_page_among_the_valueless_does_not_bring_back_a_later_id_with_a_value() {
    // Review Focus 3: the valueless ids sort before the one with a value,
    // and the second page starts among them.
    let (store, decl) = store_with_issues(&[("a", None), ("b", None), ("c", Some(1))]).await;
    for dir in [SortDir::Asc, SortDir::Desc] {
        assert_eq!(
            walk(&store, &decl, sort("comments", dir), 1).await,
            ["c", "a", "b"],
            "{dir:?}"
        );
    }
}

#[tokio::test]
async fn each_condition_selects_what_it_says() {
    let (store, decl) = store_with_fixture_issues().await;
    let matching = |raw: Value| matching_at(&store, &decl, raw, time(AT));
    assert_eq!(matching(json!({"status": ["open"]})).await, ["a", "d"]);
    // Review Focus 2: a value the manifest does not list.
    assert_eq!(
        matching(json!({"status": ["triaged-by-robot"]})).await,
        ["c"]
    );
    // Any tag matches.
    assert_eq!(matching(json!({"labels": ["bug"]})).await, ["a", "b"]);
    assert_eq!(matching(json!({"private": true})).await, ["a"]);
    // d has no value.
    assert_eq!(matching(json!({"private": false})).await, ["b", "c"]);
    assert_eq!(
        matching(json!({"comments": {"min": 5, "max": 11}})).await,
        ["b"]
    );
    assert_eq!(matching(json!({"comments": {"max": 0}})).await, ["a"]);
    // Ignoring case.
    assert_eq!(
        matching(json!({"summary": {"contains": "CRASH"}})).await,
        ["a", "c"]
    );
    // A wildcard of LIKE is a plain character.
    assert_eq!(
        matching(json!({"summary": {"contains": "_"}})).await,
        Vec::<String>::new()
    );
    assert_eq!(
        matching(json!({"created_at": {"after": "2026-02-01T00:00:00Z"}})).await,
        ["b", "c"]
    );
    assert_eq!(matching(json!({"repository": "r2"})).await, ["b", "c"]);
    // Both must hold.
    assert_eq!(
        matching(json!({"status": ["open"], "labels": ["bug"]})).await,
        ["a"]
    );
}

#[tokio::test]
async fn older_than_is_measured_from_now() {
    // `now` has a fraction of a second, and "edge" is exactly three days
    // before it: not older than three days, so newer.
    let now = time("2026-11-26T10:00:00.123456789Z");
    let store = Store::open_in_memory().await.unwrap();
    let issue = |id: &str, ago: Option<TimeDelta>| {
        let at = ago.map(|ago| now - ago);
        fields_item(id, json!({ "created_at": at.map(|t| t.to_rfc3339()) })).with_updated_at(at)
    };
    apply(
        &store,
        &typed_manifest(),
        "issue",
        vec![
            issue("old", Some(TimeDelta::days(10))),
            issue("recent", Some(TimeDelta::days(1))),
            issue("edge", Some(TimeDelta::days(3))),
            issue("none", None),
        ],
        &[],
    )
    .await;
    let decl = typed_resource();
    for field in ["updated_at", "created_at"] {
        assert_eq!(
            matching_at(&store, &decl, json!({ field: {"older_than": "3d"} }), now).await,
            ["old"],
            "{field}"
        );
        // Newest first.
        assert_eq!(
            matching_at(&store, &decl, json!({ field: {"newer_than": "3d"} }), now).await,
            ["recent", "edge"],
            "{field}"
        );
    }
}

#[tokio::test]
async fn a_time_bound_holds_its_own_instant_after_and_not_before() {
    let (t1, t2) = ("2026-05-01T12:00:00.25Z", "2026-05-01T12:00:00.5Z");
    let store = Store::open_in_memory().await.unwrap();
    let issue = |id: &str, at: &str| {
        fields_item(id, json!({ "created_at": at })).with_updated_at(Some(time(at)))
    };
    apply(
        &store,
        &typed_manifest(),
        "issue",
        vec![issue("x", t1), issue("y", t2)],
        &[],
    )
    .await;
    let decl = typed_resource();
    let matching = |raw: Value| matching_at(&store, &decl, raw, time(AT));
    for field in ["updated_at", "created_at"] {
        // Newest first.
        assert_eq!(
            matching(json!({ field: {"after": t1} })).await,
            ["y", "x"],
            "{field}"
        );
        assert_eq!(
            matching(json!({ field: {"before": t2} })).await,
            ["x"],
            "{field}"
        );
        // The same instant written with an offset.
        assert_eq!(
            matching(json!({ field: {"after": "2026-05-01T14:00:00.5+02:00"} })).await,
            ["y"],
            "{field}"
        );
    }
}

#[tokio::test]
async fn a_span_reaching_before_the_calendar_begins_leaves_nothing_older() {
    // 9999 weeks before `now` is before the first instant chrono holds.
    let now = DateTime::<Utc>::MIN_UTC + TimeDelta::days(1);
    let store = Store::open_in_memory().await.unwrap();
    apply(
        &store,
        &typed_manifest(),
        "issue",
        vec![
            fields_item("dated", json!({ "created_at": AT })).with_updated_at(Some(time(AT))),
            fields_item("undated", json!({})),
        ],
        &[],
    )
    .await;
    let decl = typed_resource();
    for field in ["updated_at", "created_at"] {
        assert_eq!(
            matching_at(
                &store,
                &decl,
                json!({ field: {"newer_than": "9999w"} }),
                now
            )
            .await,
            ["dated"],
            "{field}"
        );
        assert_eq!(
            matching_at(
                &store,
                &decl,
                json!({ field: {"older_than": "9999w"} }),
                now
            )
            .await,
            Vec::<String>::new(),
            "{field}"
        );
    }
}

#[tokio::test]
async fn parent_lists_one_records_children() {
    let store = Store::open_in_memory().await.unwrap();
    let m = typed_manifest();
    let branch = |id: &str, repository: &str| fields_item(id, json!({ "repository": repository }));
    apply(
        &store,
        &m,
        "branch",
        vec![
            branch("r1@main", "r1"),
            branch("r2@main", "r2"),
            branch("r1@dev", "r1"),
        ],
        &[],
    )
    .await;
    let query = ItemsQuery {
        limit: 1,
        parent: Some("r1"),
        ..listing()
    };
    assert_eq!(
        walk_query(&store, m.resource("branch").unwrap(), query, time(AT)).await,
        ["r1@dev", "r1@main"]
    );
}

#[tokio::test]
async fn a_token_belongs_to_its_query() {
    // Review Focus 4
    let (store, decl) = store_with_fixture_issues().await;
    let (decl, now) = (&decl, time(AT));
    let open_only = Filter::parse(&json!({"status": ["open"]}), decl).unwrap();
    let first = store
        .list_items("p", decl, &q(sort("comments", SortDir::Asc), 2, None), now)
        .await
        .unwrap();
    let token = first.next.unwrap();
    let same = q(sort("comments", SortDir::Asc), 2, Some(&token));
    assert!(store.list_items("p", decl, &same, now).await.is_ok());

    let refused = [
        q(sort("comments", SortDir::Desc), 2, Some(&token)),
        q(sort("created_at", SortDir::Asc), 2, Some(&token)),
        ItemsQuery {
            filter: Some(&open_only),
            ..same
        },
        ItemsQuery {
            parent: Some("r1"),
            ..same
        },
        ItemsQuery {
            q: Some("crash"),
            ..same
        },
    ];
    for other in &refused {
        let r = store.list_items("p", decl, other, now).await;
        assert!(matches!(r, Err(StoreError::BadCursor)), "{other:?}: {r:?}");
    }

    // A token from before sorts and filters: `[updated_at, id]`.
    let old = hex(r#"["2026-11-26T10:00:00.000000000Z","a"]"#);
    let r = store
        .list_items("p", decl, &q(NEWEST_FIRST, 2, Some(&old)), now)
        .await;
    assert!(matches!(r, Err(StoreError::BadCursor)), "{r:?}");

    // The same filter written in another order is the same query.
    let both = Filter::parse(&json!({"status": ["open"], "labels": ["ui", "bug"]}), decl).unwrap();
    let reordered = Filter::parse(
        &json!({"labels": ["bug", "ui", "bug"], "status": ["open"]}),
        decl,
    )
    .unwrap();
    let first = ItemsQuery {
        limit: 1,
        filter: Some(&both),
        ..listing()
    };
    let first = store.list_items("p", decl, &first, now).await.unwrap();
    assert_eq!(first.items[0].id, "a");
    let token = first.next.unwrap();
    let rest = ItemsQuery {
        limit: 1,
        after: Some(&token),
        filter: Some(&reordered),
        ..listing()
    };
    let rest = store.list_items("p", decl, &rest, now).await.unwrap();
    assert_eq!(rest.items[0].id, "d");
}

#[tokio::test]
async fn a_token_belongs_to_its_plugin_and_resource() {
    // The default sort: the same query on any resource of any plugin.
    let (store, issue) = store_with_fixture_issues().await;
    let now = time(AT);
    let first = store
        .list_items("p", &issue, &q(NEWEST_FIRST, 1, None), now)
        .await
        .unwrap();
    let token = first.next.unwrap();
    let same = q(NEWEST_FIRST, 1, Some(&token));
    assert!(store.list_items("p", &issue, &same, now).await.is_ok());
    let m = typed_manifest();
    let r = store
        .list_items("p", m.resource("branch").unwrap(), &same, now)
        .await;
    assert!(matches!(r, Err(StoreError::BadCursor)), "{r:?}");
    let r = store.list_items("q", &issue, &same, now).await;
    assert!(matches!(r, Err(StoreError::BadCursor)), "{r:?}");
}

#[tokio::test]
async fn a_token_stays_small_whatever_its_query_holds() {
    // A filter of 50 values of 75 characters, near the 4096 bytes the API
    // takes, and a parent.
    let (store, decl) = store_with_fixture_issues().await;
    let values: Vec<String> = (0..49)
        .map(|n| format!("{n:02}{}", "x".repeat(73)))
        .chain(["open".to_string()])
        .collect();
    let raw = json!({ "status": values });
    assert!(raw.to_string().len() > 3_800, "{}", raw.to_string().len());
    let filter = Filter::parse(&raw, &decl).unwrap();
    let query = ItemsQuery {
        filter: Some(&filter),
        parent: Some("r1"),
        ..q(sort("comments", SortDir::Asc), 1, None)
    };
    let first = store
        .list_items("p", &decl, &query, time(AT))
        .await
        .unwrap();
    assert_eq!(first.items[0].id, "a");
    let token = first.next.unwrap();
    assert!(token.len() < 300, "{} bytes", token.len());
    // The same query goes on from it.
    let rest = ItemsQuery {
        after: Some(&token),
        ..query
    };
    let rest = store.list_items("p", &decl, &rest, time(AT)).await.unwrap();
    let ids: Vec<_> = rest.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!((ids, rest.next), (vec!["d"], None));
}

#[tokio::test]
async fn a_forged_token_is_refused() {
    let (store, decl) = store_with_fixture_issues().await;
    let first = store
        .list_items(
            "p",
            &decl,
            &q(sort("comments", SortDir::Asc), 1, None),
            time(AT),
        )
        .await
        .unwrap();
    let token = first.next.unwrap();
    // The token's text, with its last value replaced by one of another kind.
    let text = String::from_utf8(
        (0..token.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&token[i..i + 2], 16).unwrap())
            .collect(),
    )
    .unwrap();
    let mut json: Value = serde_json::from_str(&text).unwrap();
    let last = json
        .as_object_mut()
        .unwrap()
        .values_mut()
        .find(|v| v.get("num").is_some())
        .expect("a number's last value");
    *last = json!({"text": "0"});
    let forged = hex(&json.to_string());
    let r = store
        .list_items(
            "p",
            &decl,
            &q(sort("comments", SortDir::Asc), 1, Some(&forged)),
            time(AT),
        )
        .await;
    assert!(matches!(r, Err(StoreError::BadCursor)), "{r:?}");

    // The same token with only its digest changed, as if made for another
    // query: nothing else in it is wrong.
    let mut json: Value = serde_json::from_str(&text).unwrap();
    let key = json
        .as_object_mut()
        .unwrap()
        .values_mut()
        .find(|v| v.as_str().is_some_and(|s| s.len() == 64))
        .expect("the digest of the token's query");
    let digest = key.as_str().unwrap();
    let flipped = if digest.starts_with('0') { "1" } else { "0" };
    *key = json!(format!("{flipped}{}", &digest[1..]));
    let forged = hex(&json.to_string());
    let r = store
        .list_items(
            "p",
            &decl,
            &q(sort("comments", SortDir::Asc), 1, Some(&forged)),
            time(AT),
        )
        .await;
    assert!(matches!(r, Err(StoreError::BadCursor)), "{r:?}");
}

#[tokio::test]
async fn updated_at_ascending_lists_oldest_first_and_the_undated_last() {
    let store = Store::open_in_memory().await.unwrap();
    let dated = |id: &str, updated: Option<&str>| {
        fields_item(id, json!({})).with_updated_at(updated.map(time))
    };
    apply(
        &store,
        &typed_manifest(),
        "issue",
        vec![
            dated("u1", Some("2026-11-03T00:00:00Z")),
            dated("u2", None),
            dated("u3", Some("2026-11-01T00:00:00Z")),
            dated("u4", Some("2026-11-03T00:00:00Z")),
            dated("u5", None),
        ],
        &[],
    )
    .await;
    let issue = typed_resource();
    // u1 and u4 share an instant, and u2 and u5 have none: ids decide, so
    // no page boundary skips or repeats one.
    for limit in [1, 2, 3] {
        assert_eq!(
            walk(&store, &issue, sort("updated_at", SortDir::Asc), limit).await,
            ["u3", "u1", "u4", "u2", "u5"],
            "{limit}"
        );
        assert_eq!(
            walk(&store, &issue, NEWEST_FIRST, limit).await,
            ["u1", "u4", "u3", "u2", "u5"],
            "{limit}"
        );
    }
}

#[tokio::test]
async fn items_stored_before_their_fields_were_typed_still_list() {
    // Review Focus 1: applied under an untyped manifest, queried under the
    // typed one, with no rebuild in between.
    let store = Store::open_in_memory().await.unwrap();
    let issue = |id: &str, updated: Option<&str>| {
        fields_item(id, json!({"status": "open", "comments": 3})).with_updated_at(updated.map(time))
    };
    apply(
        &store,
        &untyped_manifest(),
        "issue",
        vec![
            issue("i1", Some("2026-11-01T00:00:00Z")),
            issue("i2", None),
            issue("i3", Some("2026-11-05T00:00:00Z")),
        ],
        &[],
    )
    .await;
    let decl = typed_resource();
    for dir in [SortDir::Asc, SortDir::Desc] {
        assert_eq!(
            walk(&store, &decl, sort("comments", dir), 2).await,
            ["i1", "i2", "i3"]
        );
    }
    assert_eq!(
        matching_at(&store, &decl, json!({"status": ["open"]}), time(AT)).await,
        Vec::<String>::new()
    );
    assert_eq!(
        walk(&store, &decl, NEWEST_FIRST, 2).await,
        ["i3", "i1", "i2"]
    );
}

#[tokio::test]
async fn distinct_values_are_ordered_and_capped() {
    let store = Store::open_in_memory().await.unwrap();
    apply(
        &store,
        &typed_manifest(),
        "issue",
        vec![
            fields_item("x1", json!({"labels": ["bug", "ui"], "status": "open"})),
            fields_item("x2", json!({"labels": ["Docs", "bug"]})),
        ],
        &[],
    )
    .await;
    let values = |limit| store.distinct_values("p", "issue", "labels", limit);
    let (all, more) = values(10).await.unwrap();
    assert_eq!(all, ["bug", "Docs", "ui"]);
    assert!(!more);
    let (first, more) = values(2).await.unwrap();
    assert_eq!(first, ["bug", "Docs"]);
    assert!(more);
    let (exact, more) = values(3).await.unwrap();
    assert_eq!(exact.len(), 3);
    assert!(!more);
    // Another field's values are its own.
    let (status, _) = store
        .distinct_values("p", "issue", "status", 10)
        .await
        .unwrap();
    assert_eq!(status, ["open"]);
}

#[tokio::test]
async fn a_query_its_declaration_does_not_allow_is_refused() {
    let (store, issue) = store_with_fixture_issues().await;
    let m = typed_manifest();
    let refused = |r: Result<ItemsPage, StoreError>| matches!(r, Err(StoreError::BadQuery(_)));

    // `summary` and `labels` filter but do not sort; `home` does neither;
    // `nope` is not a field.
    for key in ["summary", "labels", "home", "nope"] {
        let r = store
            .list_items("p", &issue, &q(sort(key, SortDir::Asc), 10, None), time(AT))
            .await;
        assert!(refused(r), "{key}");
    }

    // A filter checked against `issue` does not fit `branch`.
    let open = Filter::parse(&json!({"status": ["open"]}), &issue).unwrap();
    let query = ItemsQuery {
        limit: 10,
        filter: Some(&open),
        ..listing()
    };
    let r = store
        .list_items("p", m.resource("branch").unwrap(), &query, time(AT))
        .await;
    assert!(refused(r));

    // Nor one whose field has another type there.
    let text_comments = one_field_manifest(
        "issue",
        "key = \"comments\"\nlabel = \"Comments\"\ntype = \"text\"\nfilterable = true\n",
    );
    let contains = Filter::parse(
        &json!({"comments": {"contains": "1"}}),
        text_comments.resource("issue").unwrap(),
    )
    .unwrap();
    let query = ItemsQuery {
        limit: 10,
        filter: Some(&contains),
        ..listing()
    };
    assert!(refused(
        store.list_items("p", &issue, &query, time(AT)).await
    ));

    // `repository` has no parent field.
    let query = ItemsQuery {
        limit: 10,
        parent: Some("o1"),
        ..listing()
    };
    let r = store
        .list_items("p", m.resource("repository").unwrap(), &query, time(AT))
        .await;
    assert!(refused(r));
}

#[tokio::test]
async fn the_same_ids_in_other_resources_and_plugins_stay_out_of_a_sort_and_a_filter() {
    // `issue` and `task` both declare `comments`; `x` is an issue and a
    // task of `p`, and an issue of `q`, with other counts in each.
    let comments = "\n[[resources.fields]]\nkey = \"comments\"\nlabel = \"Comments\"\n\
                    type = \"number\"\nsortable = true\nfilterable = true\n";
    let manifest = Manifest::parse(&format!(
        "id = \"two\"\n{HEAD}\n[[resources]]\nkind = \"issue\"\nlabel = \"Issues\"\n\
         interval_secs = 60\n{comments}\n[[resources]]\nkind = \"task\"\nlabel = \"Tasks\"\n\
         interval_secs = 60\n{comments}"
    ))
    .unwrap();
    let store = Store::open_in_memory().await.unwrap();
    let counted = |id: &str, n: i64| fields_item(id, json!({ "comments": n }));
    apply(
        &store,
        &manifest,
        "issue",
        vec![counted("x", 5), counted("y", 1)],
        &[],
    )
    .await;
    apply(
        &store,
        &manifest,
        "task",
        vec![counted("x", 100), counted("z", 3)],
        &[],
    )
    .await;
    store
        .apply_page(
            "q",
            "issue",
            "run",
            &page(vec![counted("x", 50), counted("w", 2)], &[], None),
            time(AT),
            None,
            false,
            &manifest,
        )
        .await
        .unwrap();

    let issue = manifest.resource("issue").unwrap();
    for (dir, order) in [(SortDir::Asc, ["y", "x"]), (SortDir::Desc, ["x", "y"])] {
        assert_eq!(walk(&store, issue, sort("comments", dir), 1).await, order);
    }
    // Each row carries its own count.
    let page = store
        .list_items(
            "p",
            issue,
            &q(sort("comments", SortDir::Asc), 10, None),
            time(AT),
        )
        .await
        .unwrap();
    let counts: Vec<_> = page
        .items
        .iter()
        .map(|i| i.fields["comments"].clone())
        .collect();
    assert_eq!(counts, [json!(1), json!(5)]);
    let matching = |raw: Value| matching_at(&store, issue, raw, time(AT));
    assert_eq!(
        matching(json!({"comments": {"min": 10}})).await,
        Vec::<String>::new()
    );
    assert_eq!(matching(json!({"comments": {"min": 4}})).await, ["x"]);
}

#[tokio::test]
async fn a_condition_holding_quotes_and_percent_signs_matches_them_literally() {
    let store = Store::open_in_memory().await.unwrap();
    apply(
        &store,
        &typed_manifest(),
        "issue",
        vec![
            fields_item(
                "s1",
                json!({"summary": "Save 50% 'now'", "status": "won't fix",
                       "repository": "o'brien/50%"}),
            ),
            fields_item(
                "s2",
                json!({"summary": "Save 50x 'now'", "status": "won%t fix",
                       "repository": "o'brien/50x"}),
            ),
            fields_item(
                "s3",
                json!({"summary": "Save 50% now", "status": "won't fix'",
                       "repository": "obrien/50%"}),
            ),
        ],
        &[],
    )
    .await;
    let decl = typed_resource();
    let matching = |raw: Value| matching_at(&store, &decl, raw, time(AT));
    assert_eq!(
        matching(json!({"summary": {"contains": "50% 'now"}})).await,
        ["s1"]
    );
    assert_eq!(matching(json!({"status": ["won't fix"]})).await, ["s1"]);
    assert_eq!(matching(json!({"status": ["won%t fix"]})).await, ["s2"]);
    assert_eq!(matching(json!({"repository": "o'brien/50%"})).await, ["s1"]);
}

#[tokio::test]
async fn config_epoch_ignores_stale_sync_rows_after_simulated_crash_during_reset() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("s.db");
    let cache = Store::cache_db_path(&db);
    let store = Store::open(&db).await.unwrap();

    store
        .set_plugin_config(
            "p",
            &PluginConfig {
                enabled: true,
                settings: json!({"v": 1}),
            },
        )
        .await
        .unwrap();
    store
        .apply_page(
            "p",
            "issue",
            "run1",
            &page(vec![fields_item("i1", json!({}))], &[], Some("cur-1")),
            time(AT),
            Some("run1"),
            true,
            &typed_manifest(),
        )
        .await
        .unwrap();
    store
        .save_sync_state(
            "p",
            "issue",
            &SyncState {
                cursor: Some("cur-1".into()),
                failures: 4,
                last_error: Some("old error".into()),
                listing_id: Some("run1".into()),
                listing_from_start: true,
                ..SyncState::default()
            },
        )
        .await
        .unwrap();
    store
        .restart_listing("p", "issue", "fp-old", time(AT))
        .await
        .unwrap();

    // Normal reset bumps config_epoch to 1 and deletes resource_sync.
    store
        .reset_plugin_state(
            "p",
            &PluginConfig {
                enabled: true,
                settings: json!({"v": 2}),
            },
        )
        .await
        .unwrap();

    let state_epoch: i64 = {
        let mut conn = SqliteConnectOptions::new()
            .filename(&db)
            .connect()
            .await
            .unwrap();
        let e: i64 =
            sqlx::query_scalar("SELECT config_epoch FROM plugin_config WHERE plugin_id = 'p'")
                .fetch_one(&mut conn)
                .await
                .unwrap();
        conn.close().await.unwrap();
        e
    };
    assert_eq!(state_epoch, 1);

    // Simulate a crash between Step 1 (state DB config_epoch bumped) and Step 2
    // (cache DB DELETE FROM resource_sync): insert a stale resource_sync row
    // carrying an older config_epoch (0) with a stale cursor, failures, and schema.
    {
        let mut conn = SqliteConnectOptions::new()
            .filename(&cache)
            .connect()
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO resource_sync (plugin_id, resource, cursor, failures, last_error, \
             listing_id, listing_from_start, schema, config_epoch) \
             VALUES ('p', 'issue', 'stale-cur', 9, 'stale-err', 'old-run', 1, 'stale-fp', 0)",
        )
        .execute(&mut conn)
        .await
        .unwrap();
        conn.close().await.unwrap();
    }

    // `sync_state` ignores the stale row and returns default.
    assert_eq!(
        store.sync_state("p", "issue").await.unwrap(),
        SyncState::default()
    );
    // `known_resources` includes items but does not count stale-epoch sync-only rows.
    {
        let mut conn = SqliteConnectOptions::new()
            .filename(&cache)
            .connect()
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO resource_sync (plugin_id, resource, cursor, config_epoch) \
             VALUES ('p', 'ghost', 'c', 0)",
        )
        .execute(&mut conn)
        .await
        .unwrap();
        conn.close().await.unwrap();
    }
    assert_eq!(store.known_resources("p").await.unwrap(), ["issue"]);

    // Subsequent `apply_page` stamps the new config_epoch (1) and clears stale
    // failures / last_error / schema from the overwritten stale row.
    store
        .apply_page(
            "p",
            "issue",
            "run2",
            &page(vec![], &[], Some("new-cur")),
            time(AT),
            Some("run2"),
            true,
            &typed_manifest(),
        )
        .await
        .unwrap();
    let recovered = store.sync_state("p", "issue").await.unwrap();
    assert_eq!(recovered.cursor.as_deref(), Some("new-cur"));
    assert_eq!(recovered.failures, 0);
    assert_eq!(recovered.last_error, None);
    assert_eq!(recovered.schema, None);

    store.close().await;
}

#[tokio::test]
async fn upgrading_pre_split_database_drops_legacy_cache_tables_and_keeps_durable_state() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("smithagents.db");
    let repo_id = "2b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c35";
    let intent_id = "3b7e9c41-5d3a-4f68-8a1c-7e4b0d9f2c36";

    // Seed a pre-split DB at migration 0011 containing both durable state and
    // legacy plugin cache rows inside `smithagents.db`.
    {
        let opts = SqliteConnectOptions::new()
            .filename(&db)
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = sqlx::SqlitePool::connect_with(opts).await.unwrap();
        let mut m = sqlx::migrate!("./migrations");
        m.migrations = m
            .migrations
            .iter()
            .filter(|x| x.version < 12)
            .cloned()
            .collect::<Vec<_>>()
            .into();
        m.run(&pool).await.unwrap();

        sqlx::query("INSERT INTO repos (id, path, source_control, created_at) VALUES (?, ?, ?, ?)")
            .bind(repo_id)
            .bind("/repos/legacy")
            .bind(
                serde_json::to_string(&smithagents_core::agent::SourceControl::Git {
                    default_branch: "main".into(),
                })
                .unwrap(),
            )
            .bind(AT)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO intents (id, repo_id, slug, state, phase_json, seed_json, \
             content_json, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(intent_id)
        .bind(repo_id)
        .bind("keep-me")
        .bind("draft")
        .bind(r#"{"kind":"review"}"#)
        .bind(r#"{"source":"text","text":"seed"}"#)
        .bind(
            serde_json::to_string(&smithagents_core::intent::Content {
                title: "Keep".into(),
                kind: smithagents_core::intent::IntentKind::Bug,
                current_behavior: "b".into(),
                questions: vec![],
                preconditions: vec![],
                criteria: vec![],
                stories: vec![],
                depends_on: vec![],
            })
            .unwrap(),
        )
        .bind(AT)
        .bind(AT)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO plugin_config (plugin_id, enabled, settings_json) VALUES (?, ?, ?)",
        )
        .bind("p")
        .bind(1_i64)
        .bind(r#"{"org":"acme"}"#)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO resource_sync (plugin_id, resource, cursor) VALUES ('p', 'issue', 'old')",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO resource_items (plugin_id, resource, item_id, title, fields_json, synced_at, run_id) \
             VALUES ('p', 'issue', 'old-1', 'Old Item', '{}', ?, 'r0')",
        )
        .bind(AT)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO resource_item_values (plugin_id, resource, item_id, field, ord, text, text_fold) \
             VALUES ('p', 'issue', 'old-1', 'status', 0, 'open', 'open')",
        )
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;
    }

    let store = Store::open(&db).await.unwrap();

    // Durable state survived untouched.
    assert_eq!(store.list_repos().await.unwrap().len(), 1);
    assert!(store
        .get_intent(intent_id.parse().unwrap())
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        store.plugin_config("p").await.unwrap(),
        Some(PluginConfig {
            enabled: true,
            settings: json!({"org": "acme"}),
        })
    );

    // Legacy cache tables were dropped from `smithagents.db`.
    let mut state_conn = SqliteConnectOptions::new()
        .filename(&db)
        .connect()
        .await
        .unwrap();
    for legacy in ["resource_items", "resource_item_values", "resource_sync"] {
        let present: Option<String> =
            sqlx::query_scalar("SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?")
                .bind(legacy)
                .fetch_optional(&mut state_conn)
                .await
                .unwrap();
        assert!(present.is_none(), "legacy table {legacy} still present");
    }
    state_conn.close().await.unwrap();

    // Cache DB starts clean and accepts fresh syncs.
    assert_eq!(store.count_items("p", "issue").await.unwrap(), 0);
    assert_eq!(
        store.sync_state("p", "issue").await.unwrap(),
        SyncState::default()
    );
    apply(
        &store,
        &typed_manifest(),
        "issue",
        vec![fields_item("fresh-1", json!({"status": "open"}))],
        &[],
    )
    .await;
    assert_eq!(store.count_items("p", "issue").await.unwrap(), 1);
    assert!(Store::cache_db_path(&db).exists());

    store.close().await;
}

#[tokio::test]
async fn fts5_trigram_query_plan_and_equivalence_across_edge_cases() {
    use sqlx::Row;

    let fs = file_store().await;
    let m = typed_manifest();

    let titles = [
        ("i1", "Fix \"quoted\" parser bug"),
        ("i2", "Glob * wildcard * match"),
        ("i3", "Hyphen-separated-value"),
        ("i4", "Colon:delimited:field"),
        ("i5", "Boolean AND OR NOT operators"),
        ("i6", "100% pass_rate\\slash"),
        ("i7", "CaseInsensitiveTitle"),
        ("i8", "ab"),
        ("i9", "x\0y nul middle"),
    ];
    let items: Vec<Item> = titles
        .iter()
        .map(|(id, title)| {
            Item::new(*id, *title)
                .with_updated_at(Some(time(AT)))
                .with_version(Some("1".into()))
        })
        .collect();
    apply(&fs, &m, "issue", items, &[]).await;

    // 1. Verify EXPLAIN QUERY PLAN uses resource_items_fts virtual table index
    //    for the full `Store::list_items` query shape.
    let mut conn = fs.connect().await;
    let plan: Vec<String> = sqlx::query(
        "EXPLAIN QUERY PLAN \
         SELECT o.item_id, o.title, o.url, o.source_updated_at, o.version, o.fields_json, \
                o.synced_at, p.sort_value \
         FROM ( \
             SELECT i.item_id AS item_id, i.source_updated_at AS sort_value \
             FROM resource_items_fts fts \
             CROSS JOIN resource_items i \
             WHERE fts.resource_items_fts MATCH '\"parser\"' \
               AND i.rowid = fts.rowid \
               AND i.plugin_id = 'p' AND i.resource = 'issue' \
               AND i.title LIKE '%parser%' ESCAPE '\\' \
             ORDER BY i.source_updated_at DESC NULLS LAST, i.item_id LIMIT 51 \
         ) p \
         JOIN resource_items o ON o.plugin_id = 'p' AND o.resource = 'issue' AND o.item_id = p.item_id \
         ORDER BY p.sort_value DESC NULLS LAST, p.item_id",
    )
    .fetch_all(&mut conn)
    .await
    .unwrap()
    .into_iter()
    .map(|r| r.get::<String, _>("detail"))
    .collect();
    assert!(
        plan.iter()
            .any(|d| d.contains("SCAN fts VIRTUAL TABLE INDEX")),
        "expected FTS5 virtual table index in query plan: {plan:?}"
    );
    assert!(
        !plan
            .iter()
            .any(|d| d.contains("SCAN i") || d.contains("SEARCH i USING INDEX resource_items_list")),
        "unexpected full scan of resource_items: {plan:?}"
    );
    conn.close().await.unwrap();

    let search = |q_str: &str| {
        let store = &fs.store;
        let q_owned = q_str.to_owned();
        async move {
            let mut ids: Vec<String> = list(store, "issue", 50, None, Some(&q_owned))
                .await
                .unwrap()
                .items
                .into_iter()
                .map(|i| i.id)
                .collect();
            ids.sort();
            ids
        }
    };

    // 1- and 2-char fallback to LIKE.
    assert_eq!(search("ab").await, ["i8"]);
    assert_eq!(search("10").await, ["i6"]);

    // >= 3-char ASCII case-insensitive substring matches.
    assert_eq!(search("insensitiv").await, ["i7"]);
    assert_eq!(search("CASEINSENSITIVE").await, ["i7"]);

    // FTS5 metacharacters & LIKE wildcards & NUL.
    assert_eq!(search("\"quoted\"").await, ["i1"]);
    assert_eq!(search("* wildcard *").await, ["i2"]);
    assert_eq!(search("-separated-").await, ["i3"]);
    assert_eq!(search(":delimited:").await, ["i4"]);
    assert_eq!(search("AND OR NOT").await, ["i5"]);
    assert_eq!(search("AND").await, ["i5"]);
    assert_eq!(search("100%").await, ["i6"]);
    assert_eq!(search("pass_rate").await, ["i6"]);
    assert_eq!(search("rate\\slash").await, ["i6"]);
    assert_eq!(search("x\0y").await, ["i9"]);
}

#[tokio::test]
async fn fts5_triggers_stay_in_sync_across_updates_deletes_and_rollbacks() {
    let fs = file_store().await;
    let m = three_level_manifest();

    // Seed parent -> child -> grandchild + extra items.
    let org = |id: &str, title: &str| {
        let mut it = fields_item(id, json!({}));
        it.title = title.into();
        it
    };
    let repo_item = |id: &str, title: &str, org_id: &str| {
        let mut it = fields_item(id, json!({ "org": org_id }));
        it.title = title.into();
        it
    };
    let branch = |id: &str, title: &str, repo_id: &str| {
        let mut it = fields_item(id, json!({ "repository": repo_id }));
        it.title = title.into();
        it
    };

    fs.store
        .apply_page(
            "p",
            "org",
            "r1",
            &page(
                vec![org("o1", "Alpha Org"), org("o2", "Beta Org")],
                &[],
                None,
            ),
            time(AT),
            None,
            false,
            &m,
        )
        .await
        .unwrap();
    fs.store
        .apply_page(
            "p",
            "repository",
            "r1",
            &page(
                vec![
                    repo_item("repo1", "CascadeRepoOne", "o1"),
                    repo_item("repo2", "KeepRepoTwo", "o2"),
                ],
                &[],
                None,
            ),
            time(AT),
            None,
            false,
            &m,
        )
        .await
        .unwrap();
    fs.store
        .apply_page(
            "p",
            "branch",
            "r1",
            &page(
                vec![
                    branch("b1", "CascadeBranchOne", "repo1"),
                    branch("b2", "KeepBranchTwo", "repo2"),
                ],
                &[],
                None,
            ),
            time(AT),
            None,
            false,
            &m,
        )
        .await
        .unwrap();

    // Update title via apply_page (AFTER UPDATE OF title trigger).
    fs.store
        .apply_page(
            "p",
            "org",
            "r2",
            &page(
                vec![
                    org("o1", "Alpha Org"),         // unchanged -> bumps run_id only
                    org("o2", "Gamma Renamed Org"), // title updated
                ],
                &[],
                None,
            ),
            time(AT),
            None,
            false,
            &m,
        )
        .await
        .unwrap();
    assert_eq!(
        list(&fs.store, "org", 10, None, Some("Alpha"))
            .await
            .unwrap()
            .items
            .iter()
            .map(|i| i.id.as_str())
            .collect::<Vec<_>>(),
        ["o1"]
    );
    assert!(list(&fs.store, "org", 10, None, Some("Beta"))
        .await
        .unwrap()
        .items
        .is_empty());
    assert_eq!(
        list(&fs.store, "org", 10, None, Some("Gamma"))
            .await
            .unwrap()
            .items
            .iter()
            .map(|i| i.id.as_str())
            .collect::<Vec<_>>(),
        ["o2"]
    );

    // Rolled-back apply_page must not leave ghost FTS entries.
    {
        let mut conn = fs.connect().await;
        sqlx::query(
            "CREATE TRIGGER boom_fts BEFORE INSERT ON resource_items WHEN NEW.item_id = 'boom' \
             BEGIN SELECT RAISE(ABORT, 'boom'); END",
        )
        .execute(&mut conn)
        .await
        .unwrap();
        conn.close().await.unwrap();
    }
    let err = fs
        .store
        .apply_page(
            "p",
            "org",
            "r3",
            &page(
                vec![org("o3", "PhantomRolledBack"), org("boom", "BoomItem")],
                &[],
                None,
            ),
            time(AT),
            None,
            false,
            &m,
        )
        .await;
    assert!(err.is_err());
    assert!(list(&fs.store, "org", 10, None, Some("Phantom"))
        .await
        .unwrap()
        .items
        .is_empty());

    // Cascade delete (delete_with_children) removes parent + children from FTS.
    fs.store
        .apply_page(
            "p",
            "org",
            "r4",
            &page(vec![], &["o1"], None),
            time(AT),
            None,
            false,
            &m,
        )
        .await
        .unwrap();
    assert!(list(&fs.store, "repository", 10, None, Some("CascadeRepo"))
        .await
        .unwrap()
        .items
        .is_empty());
    assert!(list(&fs.store, "branch", 10, None, Some("CascadeBranch"))
        .await
        .unwrap()
        .items
        .is_empty());

    // delete_unseen removes unseen items from FTS.
    fs.store
        .delete_unseen("p", "org", "r_missing", time(AT), &m)
        .await
        .unwrap();
    assert!(list(&fs.store, "org", 10, None, Some("Gamma"))
        .await
        .unwrap()
        .items
        .is_empty());
    assert!(list(&fs.store, "branch", 10, None, Some("KeepBranch"))
        .await
        .unwrap()
        .items
        .is_empty());

    // delete_resource removes remaining items from FTS.
    fs.store
        .apply_page(
            "p",
            "org",
            "r5",
            &page(vec![org("o4", "WipeMeOut")], &[], None),
            time(AT),
            None,
            false,
            &m,
        )
        .await
        .unwrap();
    assert_eq!(
        list(&fs.store, "org", 10, None, Some("WipeMe"))
            .await
            .unwrap()
            .items
            .len(),
        1
    );
    fs.store.delete_resource("p", "org").await.unwrap();
    assert!(list(&fs.store, "org", 10, None, Some("WipeMe"))
        .await
        .unwrap()
        .items
        .is_empty());
}

#[tokio::test]
async fn fts5_trigram_search_over_20k_items_completes_under_5ms() {
    use std::time::{Duration, Instant};

    let fs = file_store().await;
    let m = untyped_manifest();
    let decl = untyped_resource("r");

    // Insert 20,000 items across 20 pages of 1,000 items each; 5 items contain "needle-xyz".
    for batch in 0..20usize {
        let upserts: Vec<Item> = (0..1000usize)
            .map(|i| {
                let idx = batch * 1000 + i;
                let title = if idx % 4000 == 123 {
                    format!("Important needle-xyz issue number {idx}")
                } else {
                    format!("Routine background maintenance task #{idx}")
                };
                Item::new(format!("id-{idx:05}"), title)
                    .with_updated_at(Some(time(AT) + TimeDelta::seconds(idx as i64)))
                    .with_version(Some("1".into()))
            })
            .collect();
        fs.store
            .apply_page(
                "p",
                "r",
                "run1",
                &page(upserts, &[], None),
                time(AT),
                None,
                false,
                &m,
            )
            .await
            .unwrap();
    }

    assert_eq!(fs.store.count_items("p", "r").await.unwrap(), 20_000);

    {
        use sqlx::Row;
        let mut conn = fs.connect().await;
        let plan: Vec<String> = sqlx::query(
            "EXPLAIN QUERY PLAN \
             SELECT o.item_id, o.title, o.url, o.source_updated_at, o.version, o.fields_json, \
                    o.synced_at, p.sort_value \
             FROM ( \
                 SELECT i.item_id AS item_id, i.source_updated_at AS sort_value \
                 FROM resource_items_fts fts \
                 CROSS JOIN resource_items i \
                 WHERE fts.resource_items_fts MATCH '\"needle-xyz\"' \
                   AND i.rowid = fts.rowid \
                   AND i.plugin_id = 'p' AND i.resource = 'r' \
                   AND i.title LIKE '%needle-xyz%' ESCAPE '\\' \
                 ORDER BY i.source_updated_at DESC NULLS LAST, i.item_id LIMIT 51 \
             ) p \
             JOIN resource_items o ON o.plugin_id = 'p' AND o.resource = 'r' AND o.item_id = p.item_id \
             ORDER BY p.sort_value DESC NULLS LAST, p.item_id",
        )
        .fetch_all(&mut conn)
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.get::<String, _>("detail"))
        .collect();
        assert!(
            plan.iter()
                .any(|d| d.contains("fts") && d.contains("VIRTUAL TABLE INDEX")),
            "expected FTS5 virtual table index in 20k plan: {plan:?}"
        );
        assert!(
            !plan
                .iter()
                .any(|d| d.contains("resource_items_list") || d.contains("SCAN i")),
            "unexpected scan of resource_items in 20k plan: {plan:?}"
        );
        conn.close().await.unwrap();
    }

    // Warm reader page cache, then measure search latency.
    let query = ItemsQuery {
        limit: 50,
        after: None,
        q: Some("needle-xyz"),
        sort: ("updated_at", SortDir::Desc),
        filter: None,
        parent: None,
    };
    for _ in 0..4 {
        let warmup = fs
            .store
            .list_items("p", &decl, &query, time(AT))
            .await
            .unwrap();
        assert_eq!(warmup.items.len(), 5);
    }

    let started = Instant::now();
    let res = fs
        .store
        .list_items("p", &decl, &query, time(AT))
        .await
        .unwrap();
    let elapsed = started.elapsed();
    assert_eq!(res.items.len(), 5);
    assert!(
        elapsed < Duration::from_millis(5),
        "20k-item FTS5 search took {elapsed:?} (budget 5ms)"
    );
}

#[tokio::test]
async fn a_plugin_s_overrides_are_kept_replaced_and_removed() {
    let store = Store::open_in_memory().await.unwrap();
    let at = time(AT);
    assert_eq!(store.plugin_vocabulary("p").await.unwrap(), None);
    store
        .set_plugin_vocabulary("p", Some(r#"{"resources":[]}"#), at)
        .await
        .unwrap();
    store
        .set_plugin_vocabulary("q", Some("{}"), at)
        .await
        .unwrap();
    store
        .set_plugin_vocabulary("p", Some("{not json"), at)
        .await
        .unwrap();
    assert_eq!(
        store.plugin_vocabulary("p").await.unwrap().as_deref(),
        Some("{not json")
    );
    store.set_plugin_vocabulary("p", None, at).await.unwrap();
    assert_eq!(store.plugin_vocabulary("p").await.unwrap(), None);
    assert_eq!(
        store.plugin_vocabulary("q").await.unwrap().as_deref(),
        Some("{}")
    );
}

#[tokio::test]
async fn the_overrides_outlive_a_reset_of_the_plugin_s_state() {
    // `reset_plugin_state` (a repair) drops the sync rows; a person's overrides are not sync state.
    let store = Store::open_in_memory().await.unwrap();
    store
        .set_plugin_vocabulary("p", Some("{}"), time(AT))
        .await
        .unwrap();
    store
        .reset_plugin_state(
            "p",
            &PluginConfig {
                enabled: true,
                settings: json!({}),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        store.plugin_vocabulary("p").await.unwrap().as_deref(),
        Some("{}")
    );
}

#[tokio::test]
async fn record_schema_keeps_the_cursor_and_the_listing() {
    let (store, m) = store_and_untyped_manifest().await;
    store
        .apply_page(
            "p",
            "issue",
            "run",
            &page(vec![item("a", "A", None)], &[], Some("c1")),
            time(AT),
            Some("run"),
            true,
            &m,
        )
        .await
        .unwrap();
    let before = store.sync_state("p", "issue").await.unwrap();
    assert!(before.cursor.is_some() && before.listing_id.is_some());
    let overlay = "[]\n[{\"key\":\"x\",\"type\":\"enum\",\"filterable\":true}]";
    store.record_schema("p", "issue", overlay).await.unwrap();
    let after = store.sync_state("p", "issue").await.unwrap();
    assert_eq!(after.schema.as_deref(), Some(overlay));
    assert_eq!(
        SyncState {
            schema: before.schema.clone(),
            ..after
        },
        before
    );
}

#[tokio::test]
async fn record_schema_on_a_resource_never_run_makes_its_row() {
    let store = Store::open_in_memory().await.unwrap();
    store.record_schema("p", "fresh", "[]").await.unwrap();
    let s = store.sync_state("p", "fresh").await.unwrap();
    assert_eq!(
        (s.schema.as_deref(), s.cursor, s.listing_id),
        (Some("[]"), None, None)
    );
}

#[tokio::test]
async fn a_schema_written_before_a_reset_reads_as_none_and_record_schema_leaves_it_so() {
    // A row of an older epoch (a crash between a reset's two steps) holds a schema: the plugin's
    // state was reset, so it reads as no schema, and `record_schema` over it keeps its epoch.
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("s.db");
    let cache = Store::cache_db_path(&db);
    let store = Store::open(&db).await.unwrap();
    let config = PluginConfig {
        enabled: true,
        settings: json!({}),
    };
    store.set_plugin_config("p", &config).await.unwrap();
    store.reset_plugin_state("p", &config).await.unwrap();
    {
        let mut conn = SqliteConnectOptions::new()
            .filename(&cache)
            .connect()
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO resource_sync (plugin_id, resource, cursor, schema, config_epoch) \
             VALUES ('p', 'issue', 'old-cursor', 'old-schema', 0)",
        )
        .execute(&mut conn)
        .await
        .unwrap();
        conn.close().await.unwrap();
    }
    assert_eq!(store.sync_state("p", "issue").await.unwrap().schema, None);
    store
        .record_schema("p", "issue", "new-schema")
        .await
        .unwrap();
    assert_eq!(
        store.sync_state("p", "issue").await.unwrap(),
        SyncState::default()
    );
    store.close().await;
}
