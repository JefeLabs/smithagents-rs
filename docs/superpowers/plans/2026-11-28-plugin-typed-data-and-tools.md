# Plugin Typed Data and Tools (Daemon) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A plugin's manifest declares tools with icons, typed fields, views and a shared vocabulary; the daemon checks records against the declared types, sorts and filters them, and serves all of it over its API, with the GitHub plugin as the first user.

**Architecture:** Everything new is a declaration in `plugin.toml`, read by the host only, so the contract version stays 1 and `Item` does not change. `smithagents-plugin-protocol` parses and checks the declarations and can check an item against them. The store keeps the values of sortable and filterable fields in a side table, so no query reads an item's JSON to sort or filter. The manager applies the checks during a sync and restarts a listing when a declaration changes. The API gains sort, filter and parent on the items route, plus tools, icons, distinct values and a catalog.

**Tech Stack:** Rust 1.100 (edition 2021), tokio, axum 0.8, sqlx 0.9 with SQLite, serde, `toml`, `roxmltree` 0.21 (already in `Cargo.lock` through GPUI's SVG stack).

**Spec:** `docs/superpowers/specs/2026-11-27-plugin-tools-views-actions-design.md`, sections 4.1 to 4.5, 4.9, 4.10 and 5 (GitHub), and plan 1 of its section 7. What is built today: `docs/plugins.md`.

## Scope

In this plan: the rename of `[[tools]]` to `[[commands]]`; tools and icons; typed fields with checking; the parent rule; views; the filter grammar; roles, shapes and categories as declarations; sort and filter in the store and the API; the tools, icon, values and catalog routes; the client methods; the GitHub plugin's fields, `status`, `branch` resource, views and tools; `docs/plugins.md`.

Not in this plan (each is a later plan of the spec; nothing here may close them off): any change to the app's views or rail; actions and runs; command-bound resources and `host = "command"`; monitors and alerts; `GET /v1/records?shape=`; the Workspace's vocabulary overrides; links from records to agents and intents; prompt-based operations.

## Global Constraints

- **No app behaviour changes.** `crates/app` changes only where Task 1's rename reaches it.
- **Words.** "Tool" means an entry on the icon rail. A command-line program a plugin depends on is a "command". The grouping of runtime, repositories and agents is a "Workspace", never a "Space". The product is `smithagents`; no older product name appears anywhere.
- **The contract version stays 1.** `CONTRACT_VERSION`, `Item`, `SyncPage`, the `Plugin` trait, the envelope and `plugin.wit` do not change.
- **Strict manifests.** Every new manifest table is `#[serde(deny_unknown_fields)]` and `#[non_exhaustive]`, like the existing ones. Every new `ManifestError` variant gets a sentence in `ManifestError::rule()` that quotes nothing from the file.
- **Limits, from the spec:** 16 tools per plugin; 64 fields per resource, of which at most 8 sortable and 8 filterable; 64 values per enum; tags at most 50 per value, each at most 128 characters; an icon file at most 32 KiB.
- **`unsafe_code = "forbid"`** holds for every crate this plan touches.
- **Tests** never run a real `gh`, `mise` or other command-line program, never use the network, never launch the desktop app and never capture the screen. Use the fakes and fixture plugins already in the test suites.
- **Public repository.** No personal names, emails, tokens, home paths or private repository names in code, tests, fixtures, docs or commit messages. Test repositories are `octo/alpha`-style placeholders.
- **No system software is installed** and the Rust toolchain is not updated.
- **Commits** go on this plan's feature branch only. Nothing is pushed or merged unless the owner asks. Commit messages end with the `Co-Authored-By` trailer the session gives.
- **One implementer per worktree at a time.**
- **The migration number.** At the time of writing `main` ends at `0004_feedback.sql` and an unmerged branch (`feat/folder-mode`) holds `0005_source_control.sql`. Before Task 6, list `crates/server/migrations` on `main` and in every worktree and take the lowest number none of them uses. This plan writes it as `NNNN`.
- **The gate**, run from the worktree before the last commit of every task (the whole of it takes minutes; judge it by exit status, never by adding up pass counts):
  - `cargo test --workspace --no-fail-fast`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo fmt --all --check`
  - `cargo themegen check`
  - Known flake: `smithagents-plugin-protocol --lib` rarely aborts inside `stabby`. Re-run that binary alone before treating it as a failure.

## Decisions (where the spec leaves the choice to the builder)

- **Module split in the protocol crate.** `manifest.rs` keeps `Manifest` and `parse`. New files hold the new declarations: `vocabulary.rs`, `fields.rs`, `filter.rs`, `views.rs`, `tools.rs`.
- **Notes.** `Manifest` gains `notes: Vec<ManifestNote>` (`#[serde(skip)]`), filled by `parse`: what loaded but is not honoured. `parse` keeps its signature.
- **Roles, shapes and categories are strings in the manifest** (`Option<String>`), so an unknown one loads. The known ones are the enums in `vocabulary.rs`.
- **Implied filterable.** After `parse`, a field with the `status` or `health` role, and a parent `ref`, has `filterable = true`. They count toward the limit of 8.
- **`tags` cannot be sortable.** A manifest that says so is refused.
- **Default sort direction** in a manifest's `sort` is `desc`. In the API, `sort=field` alone means ascending and `sort=field:desc` descending.
- **Views:** at most 32 per plugin, at most 16 columns each. The default view has at most 8 columns in all.
- **Value storage.** One side table, `resource_item_values`, with a row per indexed field per item (one row per tag). Numbers, booleans and datetimes go in `num` (a datetime as Unix seconds); text, enum, link and ref values go in `text`, with a lower-cased copy in `text_fold` for ordering and `contains`.
- **The built-in fields** are not in the side table: `title` sorts on the `title` column (case-insensitive), `updated_at` sorts and filters on `source_updated_at`.
- **Page tokens** carry the query they belong to. A token used with another sort, filter, parent or `q` is `bad_cursor`. Tokens made before this change are `bad_cursor` too.
- **The icon catalog is unknown to the daemon** (spec 4.2): it checks a catalog name's form only.
- **The icon version** is 16 hex digits of `std::hash::DefaultHasher` over the file's bytes. It only has to change when the bytes do.
- **GitHub ids.** A repository's id, and the `repository` value on every record, is `github.com/<owner>/<name>` in lower case. An issue or pull request is `<that>#<number>`, a branch `<that>@<branch name>`.
- **GitHub issue `body`** is cut to 16 KiB on a character boundary.

## Review Focus

What the spec implies and a person will meet, most likely first. Each has its test in the task named.

1. **A plugin gains typed fields while thousands of untyped items are stored.** The old items must still list, sort last and match no filter, and the resource must re-list itself. (Tasks 6, 7, 8)
2. **A service adds an enum value the manifest does not list.** The record is kept, and a filter on that value finds it. (Tasks 5, 7)
3. **Many records share a sort value, or have none.** Paging neither skips nor repeats one across a page boundary. (Task 7)
4. **A page token is reused after the user changes the sort or a filter.** The answer is `bad_cursor`, never rows from the wrong order. (Tasks 7, 10)
5. **An icon file is a symbolic link, too large, or holds a script.** The plugin still loads, the icon is refused, and the status says why. (Tasks 9, 10)

## The typed test fixture

Tests from Task 3 on share one manifest, so that they agree on which field is what. Task 3 creates it at `crates/plugin-protocol/tests/fixtures/typed.toml`. Protocol tests read it with `include_str!("fixtures/typed.toml")`; server tests with `include_str!("../../plugin-protocol/tests/fixtures/typed.toml")`. In each test file a helper `typed_manifest() -> Manifest` parses it and `typed_resource() -> ResourceDecl` returns its `issue` resource. (Until Task 4 the file ends before `[[views]]`, and has no `icon` line: those parts are added by Task 4.)

```toml
id = "typed"
name = "Typed"
version = "0.1.0"
contract = 1
host = "in-process"
icon = { file = "icons/plugin.svg" }

[[resources]]
kind = "repository"
label = "Repositories"
interval_secs = 60

[[resources]]
kind = "branch"
label = "Branches"
interval_secs = 60

[[resources.fields]]
key = "repository"
label = "Repository"
type = "ref"
to = "repository"
parent = true

[[resources]]
kind = "issue"
label = "Issues"
interval_secs = 60
shape = "ticket"

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
role = "status"
values = [
  { value = "open", label = "Open", tone = "ok", category = "todo" },
  { value = "closed", label = "Closed", category = "done" },
]

[[resources.fields]]
key = "labels"
label = "Labels"
type = "tags"
filterable = true

[[resources.fields]]
key = "private"
label = "Private"
type = "bool"
filterable = true

[[resources.fields]]
key = "comments"
label = "Comments"
type = "number"
sortable = true
filterable = true

[[resources.fields]]
key = "summary"
label = "Summary"
type = "text"
filterable = true

[[resources.fields]]
key = "created_at"
label = "Created"
type = "datetime"
sortable = true
filterable = true

[[resources.fields]]
key = "home"
label = "Home page"
type = "link"

[[resources.fields]]
key = "plain"
label = "Plain"
type = "text"
role = "mood"

[[resources.fields]]
key = "repository"
label = "Repository"
type = "ref"
to = "repository"
parent = true

[[views]]
id = "issues"
resource = "issue"
columns = ["title", "status", "labels", "comments", "updated_at"]
filters = ["status", "labels"]

[[tools]]
id = "issues"
label = "Issues"
view = "issues"

[[tools]]
id = "branches"
label = "Branches"
icon = "git-branch"
resource = "branch"
```

So in `issue`: `comments` and `created_at` sort; everything but `home` and `plain` filters (`status` and `repository` by implication); `plain` carries a role the host does not know, which is the manifest's one note.

Store and API tests that need records use these four issues, none with an `updated_at`, so the default order is by id:

| id | status | labels | private | comments | summary | created_at | repository |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `a` | `open` | `["bug"]` | `true` | `0` | `Crash on save` | `2026-01-10T00:00:00Z` | `r1` |
| `b` | `closed` | `["ui", "bug"]` | `false` | `5` | `typo` | `2026-03-10T00:00:00Z` | `r2` |
| `c` | `triaged-by-robot` | `[]` | `false` | `12` | `crash at start` | `2026-03-10T00:00:00Z` | `r2` |
| `d` | `open` | `["ui"]` | absent | absent | absent | absent | `r1` |

---

### Task 1: `[[tools]]` becomes `[[commands]]`

A mechanical rename, done first so that Task 4 can give "tool" its new meaning.

**Files:** every file in which a command-line program is called a tool. Find them with:

```bash
git grep -l -i -E 'from_tool|ToolDecl|ToolSource|MissingTool|tool_not_found|tool_failed|tool_missing|run_tool|/tools/|\[\[tools\]\]|install_tool|tool_state|ToolState|ToolRunError' -- crates plugins tools docs/plugins.md docs/feedback.md
```

- Rename: `crates/plugin-host/src/tools.rs` → `commands.rs`; `crates/plugin-host/tests/tools.rs` → `commands.rs`; `crates/server/src/plugins/manager/tools.rs` → `commands.rs`.

**Interfaces:**
- Produces, on the wire:

| Was | Becomes |
| --- | --- |
| `[[tools]]` in `plugin.toml` | `[[commands]]` |
| `from_tool = { tool = "gh", args = [...] }` | `from_command = { command = "gh", args = [...] }` |
| `POST /v1/plugins/{id}/tools/{name}/install` | `POST /v1/plugins/{id}/commands/{name}/install` |
| error codes `tool_not_found`, `tool_failed`, `tool_missing` | `command_not_found`, `command_failed`, `command_missing` |
| `"tools"` inside a `needs_setup` state | `"commands"` |

- Produces, in Rust: `ToolDecl` → `CommandDecl`; `ToolSource` → `CommandSource` (its field `tool` → `command`); `Manifest::tools` → `Manifest::commands`; `SecretDecl::from_tool` → `from_command`; `MissingTool` → `MissingCommand`; `ToolState` → `CommandState`; `ToolRunError` → `CommandRunError`; `ManifestError::{BadToolName, DuplicateTool, UnknownTool}` → `{BadCommandName, DuplicateCommand, UnknownCommand}`; `ManagerError::{UnknownTool, Tool}` → `{UnknownCommand, Command}`; `Managed::unapproved_tools` → `unapproved_commands`; `PluginManager::{install_tool, tool_state, run_tool}` → `{install_command, command_state, run_command}`; the client's install method likewise. Every other identifier, message and doc comment that means a command-line program follows the same rule.
- Not renamed: the workspace's `tools/` directory and its crates; anything about an agent's tool use (`HarnessEvent::ToolUse`, `allowed_tools`, `tool_use` in the harness parser); "Feedback tool" and "Intent tool" where they name a rail entry.

- [ ] **Step 1: Write the failing test** in `crates/plugin-protocol/tests/manifest.rs`

```rust
#[test]
fn commands_are_declared_with_commands_and_the_old_key_is_refused() {
    let new = BASE.to_owned()
        + "[[commands]]\nname = \"gh\"\nlabel = \"GitHub CLI\"\n\n\
           [[secrets]]\nkey = \"token\"\nlabel = \"Sign-in\"\n\
           from_command = { command = \"gh\", args = [\"auth\", \"token\"] }\n";
    let m = Manifest::parse(&new).unwrap();
    assert_eq!(m.commands[0].name, "gh");
    assert_eq!(m.secrets[0].from_command.as_ref().unwrap().command, "gh");

    let old = BASE.to_owned() + "[[tools]]\nname = \"gh\"\nlabel = \"GitHub CLI\"\n";
    assert!(matches!(Manifest::parse(&old), Err(ManifestError::Toml { .. })));
}
```

`BASE` is the smallest valid manifest with one host; reuse the file's existing helper if it has one.

- [ ] **Step 2: Run it to see it fail**

Run: `cargo test -p smithagents-plugin-protocol --test manifest commands_are_declared`
Expected: FAIL to compile (`commands` is not a field).

- [ ] **Step 3: Rename everywhere**, by the table above, including the three manifests (`plugins/github/plugin.toml`, `crates/server/src/plugins/embedded/feedback.toml`, the fixture manifests in `tools/plugins/src/lib.rs`), every test, `docs/plugins.md` (its "Command-line tools" section already has the right title) and `docs/feedback.md`.

- [ ] **Step 4: Check nothing is left**

Run the `git grep` above again.
Expected: no output.

Run: `git grep -n -i -w -E 'tools?' -- crates/plugin-protocol crates/plugin-host crates/server/src/plugins crates/core/src/plugin.rs docs/plugins.md`
Expected: every remaining line is about the `tools/` directory or `cargo plugins`, or is a "Feedback tool" or "Intent tool" rail entry.

- [ ] **Step 5: Run the gate, then commit**

```bash
git add -A
git commit -m "refactor(plugins): a command-line program a plugin needs is a command, not a tool"
```

---

### Task 2: The vocabulary and typed fields

**Files:**
- Create: `crates/plugin-protocol/src/vocabulary.rs`, `crates/plugin-protocol/src/fields.rs`
- Modify: `crates/plugin-protocol/src/manifest.rs`, `crates/plugin-protocol/src/lib.rs`
- Test: `crates/plugin-protocol/tests/fields.rs` (new)

**Interfaces:**
- Produces, in `vocabulary.rs` (all `Copy`, `#[non_exhaustive]`, with `pub const ALL: &'static [Self]`, `pub fn parse(name: &str) -> Option<Self>` and `pub fn name(self) -> &'static str`):

```rust
pub enum Role { Status, Health, Reference, Body, Author, Assignee, Labels,
                Repository, Branch, BaseBranch, Worktree, CreatedAt, ClosedAt }
impl Role { pub fn accepts(self, ty: FieldType) -> bool; }
pub enum Shape { Ticket, Change, Repository, Branch, Monitor }
impl Shape { pub fn needs(self) -> &'static [Role]; }
pub enum Category { Todo, Doing, Done, Dropped }
/// Serialised in snake_case; an unknown one refuses the manifest.
pub enum Tone { Ok, Warn, Error, Info, Neutral }
```

Names are snake_case (`base_branch`, `created_at`). `Role::accepts`: `status`, `health` → `Enum`; `reference`, `body`, `branch`, `base_branch`, `worktree` → `Text`; `author`, `assignee` → `Text` or `Tags`; `labels` → `Tags`; `repository` → `Text` or `Ref`; `created_at`, `closed_at` → `Datetime`. `Shape::needs`: `ticket` → `[Status]`; `change` → `[Status, Repository, Branch]`; `repository` → `[Repository]`; `branch` → `[Repository, Branch]`; `monitor` → `[Health]`.

- Produces, in `fields.rs`:

```rust
/// Serialised in snake_case: text, number, bool, datetime, enum, tags, link, ref.
pub enum FieldType { Text, Number, Bool, Datetime, Enum, Tags, Link, Ref }
impl FieldType { pub fn name(self) -> &'static str; }

pub struct EnumValue {
    pub value: String,
    pub label: String,
    pub tone: Option<Tone>,        // default None
    pub category: Option<String>,  // default None
}

pub struct FieldDecl {
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub ty: FieldType,
    pub role: Option<String>,      // default None
    pub sortable: bool,            // default false
    pub filterable: bool,          // default false; see "implied filterable"
    pub values: Vec<EnumValue>,    // default empty; enum only
    pub to: Option<String>,        // ref only: the resource kind it points at
    pub parent: bool,              // default false; ref only
}
impl FieldDecl {
    /// `^[a-z][a-z0-9_]{0,63}$`
    pub fn is_valid_key(key: &str) -> bool;
    /// Sortable or filterable: its values are kept for queries.
    pub fn indexed(&self) -> bool;
}
/// Members of every item, usable in views without a declaration.
pub const BUILT_IN_FIELDS: [&str; 4] = ["id", "title", "url", "updated_at"];
```

- Produces, in `manifest.rs`: `ResourceDecl` gains `pub shape: Option<String>` and `pub fields: Vec<FieldDecl>` (both `#[serde(default)]`) and the methods `field(&self, key: &str) -> Option<&FieldDecl>`, `parent_field(&self) -> Option<&FieldDecl>`, `role_field(&self, role: Role) -> Option<&FieldDecl>`. `Manifest` gains `#[serde(skip)] pub notes: Vec<ManifestNote>` and `pub fn resource(&self, kind: &str) -> Option<&ResourceDecl>`.

```rust
/// What loaded but is not honoured. `Display` is one sentence.
#[non_exhaustive]
pub enum ManifestNote {
    UnknownRole { resource: String, field: String, role: String },
    UnknownShape { resource: String, shape: String },
    UnknownCategory { resource: String, field: String, category: String },
}
```

- Produces, new `ManifestError` variants (each names the resource and, where it has one, the field):

| Variant | Refused when |
| --- | --- |
| `BadFieldKey` | a key fails `is_valid_key` |
| `ReservedFieldKey` | a key is one of `BUILT_IN_FIELDS` |
| `DuplicateField` | a key appears twice in a resource |
| `TooManyFields` | more than 64 fields |
| `TooManySortable`, `TooManyFilterable` | more than 8, counting the implied ones |
| `TagsNotSortable` | a `tags` field is `sortable` |
| `ValuesOnlyForEnum` | `values` on a field that is not `enum` |
| `TooManyEnumValues`, `DuplicateEnumValue` | more than 64; the same `value` twice |
| `RefNeedsTo` | a `ref` without `to`, or `to` or `parent` on a field that is not `ref` |
| `UnknownRefResource` | `to` names no resource of the plugin |
| `TwoParents` | two fields of one resource with `parent = true` |
| `ParentCycle` | following parent refs from a resource returns to it |
| `RoleWrongType` | a known role on a field whose type `Role::accepts` refuses |
| `DuplicateRole` | a known role twice in one resource |
| `ShapeNeedsRole` | a known shape on a resource missing one of `Shape::needs` |

Labels (field and enum value) go through the existing `check_text` with `MAX_LABEL_CHARS`; an enum `value` is 1 to 128 characters with no control characters.

- [ ] **Step 1: Write the failing tests** in `crates/plugin-protocol/tests/fields.rs`

```rust
const ISSUE: &str = r#"
[[resources]]
kind = "repository"
label = "Repositories"
interval_secs = 3600

[[resources]]
kind = "issue"
label = "Issues"
interval_secs = 300
shape = "ticket"

[[resources.fields]]
key = "status"
label = "Status"
type = "enum"
role = "status"
values = [
  { value = "open", label = "Open", tone = "ok", category = "todo" },
  { value = "completed", label = "Completed", category = "done" },
]

[[resources.fields]]
key = "repository"
label = "Repository"
type = "ref"
to = "repository"
parent = true
"#;

#[test]
fn a_typed_resource_parses_and_implied_fields_become_filterable() {
    let m = Manifest::parse(&(base() + ISSUE)).unwrap();
    let issue = m.resource("issue").unwrap();
    assert_eq!(issue.shape.as_deref(), Some("ticket"));
    let status = issue.field("status").unwrap();
    assert_eq!(status.ty, FieldType::Enum);
    assert!(status.filterable, "the status role implies filterable");
    assert_eq!(status.values[0].category.as_deref(), Some("todo"));
    assert_eq!(status.values[1].tone, None);
    assert!(issue.parent_field().unwrap().filterable, "so does a parent ref");
    assert_eq!(issue.role_field(Role::Status).unwrap().key, "status");
    assert!(m.notes.is_empty());
}

#[test]
fn a_resource_without_fields_parses_as_before() {
    let m = Manifest::parse(&base_with_one_resource()).unwrap();
    assert!(m.resources[0].fields.is_empty() && m.resources[0].shape.is_none());
}

#[test]
fn an_unknown_role_shape_or_category_loads_and_is_noted() {
    // shape = "galaxy", role = "mood", category = "someday"
    let m = Manifest::parse(&manifest_with_unknown_vocabulary()).unwrap();
    assert_eq!(m.notes.len(), 3);
    assert!(m.notes.iter().any(|n| matches!(n, ManifestNote::UnknownShape { shape, .. } if shape == "galaxy")));
    assert!(m.notes.iter().any(|n| matches!(n, ManifestNote::UnknownRole { role, .. } if role == "mood")));
    assert!(m.notes.iter().any(|n| matches!(n, ManifestNote::UnknownCategory { category, .. } if category == "someday")));
}

#[test]
fn an_unknown_type_or_tone_or_key_refuses_the_manifest() {
    for bad in ["type = \"colour\"", "type = \"enum\"\nvalues = [{ value = \"a\", label = \"A\", tone = \"pink\" }]", "type = \"text\"\nwidth = 3"] {
        let text = base() + &resource_with_field_body(bad);
        assert!(matches!(Manifest::parse(&text), Err(ManifestError::Toml { .. })), "{bad}");
    }
}

#[test]
fn each_rule_refuses_with_its_own_error() {
    // One (manifest fragment, matcher) per row of the table in this task.
    // e.g. a field keyed "title" -> ReservedFieldKey; nine filterable fields where one is a
    // status role that never said filterable -> TooManyFilterable; a ticket with no status
    // field -> ShapeNeedsRole; role "labels" on a text field -> RoleWrongType;
    // a -> b -> a parent refs -> ParentCycle.
}

#[test]
fn every_new_error_has_a_rule_sentence_that_quotes_nothing() {
    // For each variant built with the text "SECRET-TEXT" in every field:
    // assert!(!err.rule().contains("SECRET-TEXT"));
}
```

`each_rule_refuses_with_its_own_error` holds one case per row of the table; write them all.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-plugin-protocol --test fields`
Expected: FAIL to compile.

- [ ] **Step 3: Implement** `vocabulary.rs`, `fields.rs`, the new `ResourceDecl` and `Manifest` members, the checks in `Manifest::parse` (in a helper `fn check_fields(m: &mut Manifest) -> Result<(), ManifestError>` called after the resource loop), the notes, and the `rule()` sentences. Re-export the new public types from `lib.rs`, and add them to the "can gain fields" list in its module doc.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-plugin-protocol`
Expected: PASS.

- [ ] **Step 5: Gate and commit**

```bash
git add crates/plugin-protocol
git commit -m "feat(plugin-protocol): a resource declares typed fields, roles and a shape"
```

---

### Task 3: The filter grammar

**Files:**
- Create: `crates/plugin-protocol/src/filter.rs`, `crates/plugin-protocol/tests/fixtures/typed.toml` (the typed test fixture, without its `icon`, `[[views]]` and `[[tools]]` parts)
- Modify: `crates/plugin-protocol/src/lib.rs`
- Test: `crates/plugin-protocol/tests/filter.rs` (new)

**Interfaces:**
- Consumes: `ResourceDecl::field`, `FieldDecl`, `FieldType` (Task 2).
- Produces:

```rust
/// A length of time as a filter writes it: `^[1-9][0-9]{0,3}(m|h|d|w)$`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span { pub secs: u64 }  // u64 by a ruling during the build: a u32 cannot hold `9999w`
impl Span { pub fn parse(text: &str) -> Option<Span>; }

#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Condition {
    /// enum, tags: any of these values.
    AnyOf(Vec<String>),
    /// bool.
    Is(bool),
    /// text.
    Contains(String),
    /// number: either bound may be absent, not both.
    Range { min: Option<f64>, max: Option<f64> },
    /// datetime: at least one of the four.
    Time { after: Option<DateTime<Utc>>, before: Option<DateTime<Utc>>,
           older_than: Option<Span>, newer_than: Option<Span> },
    /// ref: a record id.
    Ref(String),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Filter { /* field key -> condition, ordered by key */ }
impl Filter {
    /// `raw` is a JSON object of field key to condition, in the forms of the
    /// spec's table (section 4.4). `updated_at` is always filterable.
    pub fn parse(raw: &serde_json::Value, resource: &ResourceDecl) -> Result<Filter, FilterError>;
    pub fn conditions(&self) -> impl Iterator<Item = (&str, &Condition)>;
    pub fn is_empty(&self) -> bool;
    /// The same text for the same filter, whatever order its keys came in.
    pub fn canonical(&self) -> String;
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum FilterError {
    NotAnObject, TooManyConditions, UnknownField(String), NotFilterable(String),
    WrongCondition { field: String, expected: &'static str },
    BadSpan(String), BadTime(String), TooManyValues(String), ValueTooLong(String),
}
```

Limits: at most 8 conditions; `AnyOf` 1 to 50 values of at most 128 characters; `Contains` 1 to 256 characters; `Ref` 1 to 4096 bytes; range bounds finite. Times are RFC 3339 strings (a TOML date literal is `WrongCondition`). `link` fields take `Contains`. Each error's `Display` names the field key and no value.

- [ ] **Step 1: Write the failing tests** in `crates/plugin-protocol/tests/filter.rs`

```rust
#[test]
fn each_field_type_takes_its_own_condition() {
    let r = typed_resource(); // the typed test fixture's "issue"
    let f = Filter::parse(&json!({
        "status": ["open", "draft"], "labels": ["bug"], "private": true,
        "summary": { "contains": "crash" }, "comments": { "min": 1 },
        "created_at": { "after": "2026-01-01T00:00:00Z" }, "repository": "github.com/octo/alpha",
        "updated_at": { "older_than": "3d" }
    }), &r).unwrap();
    let got: BTreeMap<_, _> = f.conditions().collect();
    assert_eq!(got["status"], &Condition::AnyOf(vec!["open".into(), "draft".into()]));
    assert_eq!(got["private"], &Condition::Is(true));
    assert_eq!(got["comments"], &Condition::Range { min: Some(1.0), max: None });
    assert_eq!(got["repository"], &Condition::Ref("github.com/octo/alpha".into()));
    assert!(matches!(got["updated_at"], Condition::Time { older_than: Some(Span { secs: 259_200 }), .. }));
}

#[test]
fn the_refusals() {
    let r = typed_resource();
    let e = |v| Filter::parse(&v, &r).unwrap_err();
    assert_eq!(e(json!([])), FilterError::NotAnObject);
    assert_eq!(e(json!({"nope": true})), FilterError::UnknownField("nope".into()));
    assert_eq!(e(json!({"plain": ["x"]})), FilterError::NotFilterable("plain".into())); // declared, not filterable
    assert!(matches!(e(json!({"status": "open"})), FilterError::WrongCondition { .. }));
    assert!(matches!(e(json!({"comments": {}})), FilterError::WrongCondition { .. }));
    assert_eq!(e(json!({"updated_at": {"older_than": "3 days"}})), FilterError::BadSpan("updated_at".into()));
    assert_eq!(e(json!({"created_at": {"after": "yesterday"}})), FilterError::BadTime("created_at".into()));
    // 51 values -> TooManyValues; a 129-character value -> ValueTooLong; 9 conditions -> TooManyConditions
}

#[test]
fn canonical_text_ignores_key_order() {
    let r = typed_resource();
    let a = Filter::parse(&json!({"status": ["open"], "private": false}), &r).unwrap();
    let b = Filter::parse(&json!({"private": false, "status": ["open"]}), &r).unwrap();
    assert_eq!(a.canonical(), b.canonical());
    assert_ne!(a.canonical(), Filter::default().canonical());
}

#[test]
fn spans() {
    assert_eq!(Span::parse("90m"), Some(Span { secs: 5400 }));
    assert_eq!(Span::parse("2w"), Some(Span { secs: 1_209_600 }));
    for bad in ["0d", "3", "d", "1.5h", "10000d", " 3d"] { assert_eq!(Span::parse(bad), None, "{bad}"); }
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-plugin-protocol --test filter`
Expected: FAIL to compile.

- [ ] **Step 3: Implement `filter.rs`** and re-export `Filter`, `Condition`, `Span`, `FilterError`.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-plugin-protocol --test filter`
Expected: PASS.

- [ ] **Step 5: Gate and commit**

```bash
git add crates/plugin-protocol
git commit -m "feat(plugin-protocol): one filter grammar over typed fields"
```

---

### Task 4: Views, tools and icons in the manifest

**Files:**
- Create: `crates/plugin-protocol/src/views.rs`, `crates/plugin-protocol/src/tools.rs`
- Modify: `crates/plugin-protocol/src/manifest.rs`, `crates/plugin-protocol/src/lib.rs`
- Test: `crates/plugin-protocol/tests/views.rs` (new)

**Interfaces:**
- Consumes: Task 2's declarations, `Filter::parse` (Task 3).
- Produces:

```rust
// views.rs
pub enum SortDir { Asc, Desc }                       // snake_case
pub struct SortDecl { pub by: String, pub dir: SortDir }          // dir defaults to Desc
pub struct ChildrenDecl { pub resource: String, pub columns: Vec<String>, pub sort: Option<SortDecl> }
pub struct ViewDecl {
    pub id: String,
    pub resource: String,
    pub columns: Vec<String>,
    pub sort: Option<SortDecl>,
    pub filters: Vec<String>,                        // default empty
    #[serde(rename = "where")]
    pub filter: Option<serde_json::Value>,           // checked by parse with Filter::parse
    pub children: Option<ChildrenDecl>,
}

// tools.rs
pub enum Placement { Bottom, Right }                 // snake_case; Default = Bottom
#[serde(untagged)]
pub enum IconDecl { Name(String), File { file: String } }
pub struct ToolDecl {
    pub id: String,
    pub label: String,
    pub icon: Option<IconDecl>,
    pub placement: Placement,                        // default Bottom
    pub view: Option<String>,
    pub resource: Option<String>,
}

// manifest.rs
impl Manifest {
    // new fields: pub icon: Option<IconDecl>, pub tools: Vec<ToolDecl>, pub views: Vec<ViewDecl>
    /// The view a tool gets when it names a resource: id = the kind;
    /// columns `title`, then declared fields in order, then `updated_at`,
    /// 8 at most in all; sort `updated_at` desc; every filterable field offered.
    pub fn default_view(&self, kind: &str) -> Option<ViewDecl>;
    /// The view a tool opens. `Some` for every tool of a parsed manifest.
    pub fn tool_view(&self, tool: &ToolDecl) -> Option<ViewDecl>;
    /// Every icon file the manifest names: (tool id, or None for the plugin's own; path).
    pub fn icon_files(&self) -> Vec<(Option<&str>, &str)>;
}
```

Rules `parse` enforces, each a new `ManifestError` variant with its `rule()` sentence:

| Variant | Refused when |
| --- | --- |
| `BadToolId`, `BadViewId` | not `^[a-z][a-z0-9-]{0,31}$` (use `is_dashed_name`, length at most 32) |
| `DuplicateToolId`, `DuplicateView` | an id twice |
| `TooManyTools`, `TooManyViews` | more than 16; more than 32 |
| `ToolNeedsOneTarget` | a tool with both `view` and `resource`, or neither |
| `UnknownView` | a tool's `view` names no `[[views]]` id |
| `UnknownViewResource` | a tool's or view's `resource`, or `children.resource`, names no resource |
| `BadIcon` | a name not `^[a-z][a-z0-9-]{0,63}$`; a file that is not a relative path of 1 to 3 segments of `[A-Za-z0-9._-]{1,64}`, none `.` or `..` or starting with `.`, ending in `.svg`, at most 128 bytes in all |
| `NoColumns`, `TooManyColumns` | a view or its children with none; with more than 16 |
| `UnknownColumn` | a column that is neither a declared field of that resource nor `title`, `url` or `updated_at` |
| `NotSortable` | `sort.by` is not a sortable field, `title` or `updated_at` |
| `NotFilterable` | an entry of `filters` is not a filterable field or `updated_at` |
| `BadFilter` | `where` fails `Filter::parse`; carries the `FilterError` |
| `NotChildren` | `children.resource` has no parent `ref` whose `to` is the view's resource |

- [ ] **Step 1: Write the failing tests** in `crates/plugin-protocol/tests/views.rs`

```rust
#[test]
fn the_specs_github_shaped_manifest_parses() {
    // resources repository, branch (parent ref -> repository), pull_request (status enum, sortable number)
    let m = Manifest::parse(&github_like()).unwrap();
    assert_eq!(m.icon, Some(IconDecl::File { file: "icons/plugin.svg".into() }));
    assert_eq!(m.tools.len(), 3);
    let pulls = &m.tools[0];
    assert_eq!((pulls.id.as_str(), pulls.placement), ("pulls", Placement::Bottom));
    assert_eq!(pulls.icon, Some(IconDecl::Name("git-pull-request".into())));
    let view = m.tool_view(pulls).unwrap();
    assert_eq!(view.sort, Some(SortDecl { by: "updated_at".into(), dir: SortDir::Desc }));
    assert_eq!(view.filter, Some(json!({ "status": ["open"] })));
    let repos = m.views.iter().find(|v| v.id == "repos").unwrap();
    assert_eq!(repos.children.as_ref().unwrap().resource, "branch");
    assert_eq!(m.icon_files(), vec![(None, "icons/plugin.svg")]);
}

#[test]
fn a_tool_that_names_a_resource_gets_the_default_view() {
    // resource "issue" with 9 declared fields, two filterable
    let m = Manifest::parse(&nine_field_issue_with_tool_on_resource()).unwrap();
    let v = m.tool_view(&m.tools[0]).unwrap();
    assert_eq!(v.id, "issue");
    assert_eq!(v.columns.len(), 8);
    assert_eq!((v.columns[0].as_str(), v.columns[7].as_str()), ("title", "updated_at"));
    assert_eq!(v.sort, Some(SortDecl { by: "updated_at".into(), dir: SortDir::Desc }));
    assert_eq!(v.filters, vec!["status", "labels"]);
}

#[test]
fn each_rule_refuses_with_its_own_error() {
    // One case per row of the table: e.g. columns = ["nope"] -> UnknownColumn;
    // sort.by a field without sortable -> NotSortable; where = { status = "open" } ->
    // BadFilter(WrongCondition); icon = "Git Branch" -> BadIcon; icon = { file = "../x.svg" }
    // -> BadIcon; children naming a resource with no parent ref -> NotChildren;
    // 17 tools -> TooManyTools; a tool with view and resource -> ToolNeedsOneTarget.
}

#[test]
fn a_tools_table_written_for_commands_is_refused() {
    let text = base() + "[[tools]]\nname = \"gh\"\nlabel = \"GitHub CLI\"\n";
    assert!(matches!(Manifest::parse(&text), Err(ManifestError::Toml { .. })));
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-plugin-protocol --test views`
Expected: FAIL to compile.

- [ ] **Step 3: Implement** the two files, the three `Manifest` fields and methods, and the checks (a helper `fn check_views_and_tools(m: &Manifest) -> Result<(), ManifestError>` called after `check_fields`). Re-export the new types.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-plugin-protocol`
Expected: PASS.

- [ ] **Step 5: Gate and commit**

```bash
git add crates/plugin-protocol
git commit -m "feat(plugin-protocol): a plugin declares tools with icons, and views"
```

---

### Task 5: Checking an item against its declaration

**Files:**
- Modify: `crates/plugin-protocol/src/fields.rs`, `crates/plugin-protocol/src/types.rs` (make `is_web_url` `pub(crate)`), `crates/plugin-protocol/src/lib.rs`
- Test: `crates/plugin-protocol/tests/item_check.rs` (new)

**Interfaces:**
- Produces:

```rust
/// A value in `fields` that does not fit its declared type.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("item {item_id:?}: field {field:?} is not {expected}")]   // expected via FieldType::name()
pub struct FieldError { pub item_id: String, pub field: String, pub expected: FieldType }

/// One stored value of an indexed field. A `tags` value gives one per tag.
#[derive(Debug, Clone, PartialEq)]
pub struct IndexValue { pub field: String, pub ord: u32, pub num: Option<f64>, pub text: Option<String> }

impl ResourceDecl {
    /// Every declared field present in `item.fields` fits its type. An absent
    /// key and `null` are "no value". Undeclared keys are not looked at. An
    /// enum takes any string, listed or not.
    pub fn check_item(&self, item: &Item) -> Result<(), FieldError>;
    /// The values of the indexed fields. A value that does not fit its type
    /// is left out (it reads as "no value"); this never fails.
    pub fn index_values(&self, item: &Item) -> Vec<IndexValue>;
    /// Changes exactly when what is stored for queries would: each field's
    /// key, type, sortable, filterable, `to` and `parent`. Empty when the
    /// resource declares no fields. Labels, tones, roles and categories do
    /// not change it.
    pub fn fingerprint(&self) -> String;
}
```

Per type, for both functions: `text`, `enum`, `ref` → a string (`ref` non-empty, at most 4096 bytes); `number` → a finite number; `bool`; `datetime` → an RFC 3339 string; `tags` → an array of at most 50 strings of at most 128 characters; `link` → a string `is_web_url` accepts. In `index_values`: `num` holds a number, a bool as 0 or 1, a datetime as Unix seconds with its fraction; `text` holds the rest; `ord` is the tag's position, 0 otherwise.

- [ ] **Step 1: Write the failing tests** in `crates/plugin-protocol/tests/item_check.rs`

```rust
#[test]
fn values_that_fit_pass_and_no_value_is_fine() {
    let r = typed_resource();
    assert_eq!(r.check_item(&item(json!({
        "status": "open", "labels": ["bug", "ui"], "private": false, "comments": 3,
        "created_at": "2026-03-01T10:00:00Z", "home": "https://example.com/x",
        "repository": "github.com/octo/alpha", "summary": null, "undeclared": { "any": ["thing"] }
    }))), Ok(()));
    assert_eq!(r.check_item(&item(json!({}))), Ok(()));
}

#[test]
fn an_enum_value_the_manifest_does_not_list_is_kept() {   // Review Focus 2
    let r = typed_resource();
    assert_eq!(r.check_item(&item(json!({ "status": "triaged-by-robot" }))), Ok(()));
    assert_eq!(r.index_values(&item(json!({ "status": "triaged-by-robot" })))[0].text.as_deref(),
               Some("triaged-by-robot"));
}

#[test]
fn a_value_of_the_wrong_type_names_the_item_and_the_field() {
    let r = typed_resource();
    for (fields, field, expected) in [
        (json!({ "comments": "3" }), "comments", FieldType::Number),
        (json!({ "labels": "bug" }), "labels", FieldType::Tags),
        (json!({ "labels": [1] }), "labels", FieldType::Tags),
        (json!({ "created_at": "March" }), "created_at", FieldType::Datetime),
        (json!({ "home": "ftp://x" }), "home", FieldType::Link),
        (json!({ "private": "no" }), "private", FieldType::Bool),
        (json!({ "repository": "" }), "repository", FieldType::Ref),
    ] {
        assert_eq!(r.check_item(&item(fields)),
                   Err(FieldError { item_id: "i1".into(), field: field.into(), expected }));
    }
}

#[test]
fn index_values_cover_indexed_fields_only() {
    let r = typed_resource(); // "plain" and "home" are declared but neither sortable nor filterable
    let v = r.index_values(&item(json!({
        "labels": ["bug", "ui"], "private": true, "comments": 3, "plain": "x",
        "home": "https://example.com/x", "created_at": "2026-03-01T10:00:00Z"
    })));
    assert!(v.iter().all(|x| x.field != "plain" && x.field != "home"));
    let stale = r.index_values(&item(json!({ "comments": "many", "created_at": "March" })));
    assert!(stale.is_empty(), "a value that does not fit is left out");
    let tags: Vec<_> = v.iter().filter(|x| x.field == "labels").map(|x| (x.ord, x.text.clone())).collect();
    assert_eq!(tags, vec![(0, Some("bug".into())), (1, Some("ui".into()))]);
    assert_eq!(v.iter().find(|x| x.field == "private").unwrap().num, Some(1.0));
    assert_eq!(v.iter().find(|x| x.field == "created_at").unwrap().num, Some(1_772_359_200.0));
}

#[test]
fn the_fingerprint_follows_what_is_stored_and_nothing_else() {
    let a = typed_resource();
    let mut relabelled = a.clone(); // change a label, a tone, a role and a category
    assert_eq!(a.fingerprint(), relabelled_only(&mut relabelled).fingerprint());
    assert_ne!(a.fingerprint(), with_type_changed(&a).fingerprint());
    assert_ne!(a.fingerprint(), with_sortable_flipped(&a).fingerprint());
    assert_eq!(untyped_resource().fingerprint(), "");
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-plugin-protocol --test item_check`
Expected: FAIL to compile.

- [ ] **Step 3: Implement** the three methods, `FieldError` and `IndexValue`; re-export the two types.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-plugin-protocol`
Expected: PASS.

- [ ] **Step 5: Gate and commit**

```bash
git add crates/plugin-protocol
git commit -m "feat(plugin-protocol): check an item against its declared fields"
```

---

### Task 6: The store keeps indexed values and follows parents

**Files:**
- Create: `crates/server/migrations/NNNN_plugin_fields.sql` (see Global Constraints for `NNNN`)
- Modify: `crates/server/src/store.rs`, and the callers of `apply_page` and `delete_unseen` in `crates/server/src/plugins/manager/run.rs`
- Test: `crates/server/tests/plugin_store.rs`

**Interfaces:**
- Consumes: `ResourceDecl::index_values`, `parent_field`, `Manifest::resource` (Tasks 2, 5).
- Produces, the migration:

```sql
ALTER TABLE resource_sync ADD COLUMN schema TEXT;

CREATE TABLE resource_item_values (
    plugin_id TEXT NOT NULL,
    resource  TEXT NOT NULL,
    item_id   TEXT NOT NULL,
    field     TEXT NOT NULL,
    ord       INTEGER NOT NULL DEFAULT 0,
    num       REAL,
    text      TEXT,
    text_fold TEXT,
    PRIMARY KEY (plugin_id, resource, item_id, field, ord)
);
CREATE INDEX resource_item_values_num  ON resource_item_values (plugin_id, resource, field, num, item_id);
CREATE INDEX resource_item_values_text ON resource_item_values (plugin_id, resource, field, text, item_id);
CREATE INDEX resource_item_values_fold ON resource_item_values (plugin_id, resource, field, text_fold, item_id);
CREATE INDEX resource_items_title ON resource_items (plugin_id, resource, title COLLATE NOCASE, item_id);
```

`text_fold` is `text.to_lowercase()`.

- Produces, in `Store`:

```rust
// Both gain a last parameter; every caller passes the plugin's manifest.
pub async fn apply_page(&self, id: &str, resource: &str, run_id: &str, page: &SyncPage,
    at: DateTime<Utc>, listing_id: Option<&str>, listing_from_start: bool,
    manifest: &Manifest) -> Result<(u32, u32), StoreError>;
pub async fn delete_unseen(&self, id: &str, resource: &str, listing_id: &str,
    manifest: &Manifest) -> Result<u32, StoreError>;

/// Rewrites every value row of the resource from its stored items, in
/// batches of 500, each batch one transaction. Returns the items read.
pub async fn rebuild_values(&self, id: &str, decl: &ResourceDecl) -> Result<u64, StoreError>;

/// Forgets the cursor and the listing, makes the resource due at `now`, and
/// records `fingerprint` in `resource_sync.schema`. One statement.
pub async fn restart_listing(&self, id: &str, resource: &str, fingerprint: &str,
    now: DateTime<Utc>) -> Result<(), StoreError>;
```

`SyncState` gains `pub schema: Option<String>`, read by `sync_state`.

Behaviour, all inside the transaction the function already has:
- An upsert that changes the row replaces the item's value rows with `index_values`. An unchanged upsert leaves them.
- A delete removes the item's value rows, then its children: for each resource of `manifest` whose parent field's `to` is this resource, the items whose value row for that field has `text` equal to the deleted id, and theirs in turn. `Manifest::parse` refuses a parent cycle, so the walk ends.
- `delete_unseen` does the same for every item it removes. Both return counts for the named resource only, as today.
- `delete_resource` also removes the resource's value rows.

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/plugin_store.rs`

```rust
#[tokio::test]
async fn values_are_written_for_indexed_fields_and_follow_the_item() {
    let (store, m) = store_and_typed_manifest().await;   // the typed test fixture; "plain" is not indexed
    apply(&store, &m, "issue", vec![fields_item("i1", json!({"status":"open","comments":3,"plain":"s"}))], &[]).await;
    assert_eq!(value_rows(&store, "issue", "i1").await,
               vec![("comments".into(), 0, Some(3.0), None), ("status".into(), 0, None, Some("open".into()))]);
    apply(&store, &m, "issue", vec![fields_item("i1", json!({"status":"closed"}))], &[]).await;
    assert_eq!(value_rows(&store, "issue", "i1").await, vec![("status".into(), 0, None, Some("closed".into()))]);
    apply(&store, &m, "issue", vec![], &["i1"]).await;
    assert!(value_rows(&store, "issue", "i1").await.is_empty());
}

#[tokio::test]
async fn deleting_a_parent_deletes_its_children_and_theirs() {
    let (store, m) = store_and_three_level_manifest().await;   // org <- repository <- branch
    // one org, two repositories under it, two branches under the first, one branch under another org
    seed_three_levels(&store, &m).await;
    apply(&store, &m, "org", vec![], &["o1"]).await;
    assert_eq!(ids(&store, "p", "repository").await, Vec::<String>::new());
    assert_eq!(ids(&store, "p", "branch").await, vec!["other-org-branch"]);
    assert_eq!(count_value_rows(&store, "branch").await, 1);
}

#[tokio::test]
async fn a_complete_listing_removes_the_children_of_what_it_no_longer_returns() {
    // repositories r1, r2 with branches; a whole listing "L2" returns only r1
    // delete_unseen(.., "repository", "L2", &m) -> 1; r2's branches are gone, r1's stay
}

#[tokio::test]
async fn rebuild_values_follows_a_new_declaration() {          // Review Focus 1
    let (store, untyped) = store_and_untyped_manifest().await;
    apply(&store, &untyped, "issue", vec![fields_item("i1", json!({"comments": 3})), fields_item("i2", json!({"comments": "many"}))], &[]).await;
    assert_eq!(count_value_rows(&store, "issue").await, 0);
    let typed = typed_manifest();                                // comments: number, sortable
    assert_eq!(store.rebuild_values("p", typed.resource("issue").unwrap()).await.unwrap(), 2);
    assert_eq!(value_rows(&store, "issue", "i1").await, vec![("comments".into(), 0, Some(3.0), None)]);
    assert!(value_rows(&store, "issue", "i2").await.is_empty(), "a value that no longer fits reads as none");
}

#[tokio::test]
async fn restart_listing_forgets_the_cursor_and_records_the_fingerprint() {
    // after a page with next_cursor "c1": restart_listing("p", "issue", "fp", t)
    // sync_state: cursor None, listing_id None, next_due_at Some(t), schema Some("fp")
}
```

Also extend `a_failing_statement_rolls_the_whole_page_back` to assert that no value row of the page survives.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-server --test plugin_store`
Expected: FAIL to compile.

- [ ] **Step 3: Write the migration and implement** the store changes. In `run.rs`, pass `&plugin.manifest` to the two changed calls; nothing else changes there yet.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-server --test plugin_store --test plugin_manager --test plugin_e2e`
Expected: PASS.

- [ ] **Step 5: Gate and commit**

```bash
git add crates/server
git commit -m "feat(server): the store keeps the values of indexed fields and deletes a record's children with it"
```

---

### Task 7: Sorting, filtering and paging in the store

**Files:**
- Modify: `crates/server/src/store.rs`, `crates/server/src/plugins/manager.rs` (the one caller of `list_items`, adapted to compile)
- Test: `crates/server/tests/plugin_store.rs`

**Interfaces:**
- Consumes: `Filter`, `Condition`, `SortDir`, `ResourceDecl` (Tasks 2 to 4); the value rows of Task 6.
- Produces:

```rust
pub struct ItemsQuery<'a> {
    pub limit: u32,                          // clamped to 1..=MAX_ITEMS_LIMIT as today
    pub after: Option<&'a str>,
    pub q: Option<&'a str>,                  // title contains, as today
    pub sort: Option<(&'a str, SortDir)>,    // None: updated_at, Desc
    pub filter: Option<&'a Filter>,
    pub parent: Option<&'a str>,             // an id; a Ref condition on decl.parent_field()
}

impl Store {
    /// Replaces the old `list_items`. `now` is what `older_than` and
    /// `newer_than` are measured from. A token made for another query is
    /// `StoreError::BadCursor`.
    pub async fn list_items(&self, id: &str, decl: &ResourceDecl, query: &ItemsQuery<'_>,
        now: DateTime<Utc>) -> Result<ItemsPage, StoreError>;

    /// The distinct `text` values of one field, in `text_fold` order, at most
    /// `limit`; the bool says there are more.
    pub async fn distinct_values(&self, id: &str, resource: &str, field: &str,
        limit: u32) -> Result<(Vec<String>, bool), StoreError>;
}
```

Rules:
- **Order.** By the sort field, then `item_id` ascending. Items with no value for the sort field come last in both directions. `title` compares case-insensitively; a text, enum, link or ref field by `text_fold`; a number, bool or datetime field by `num`; `updated_at` by `source_updated_at`.
- **Filters** are joined with "and". Each condition is an `EXISTS` over `resource_item_values` for that field (`AnyOf`: `text IN (...)`; `Is`: `num = 0 or 1`; `Contains`: `text_fold LIKE` with the needle lower-cased and escaped; `Range` and `Time`: comparisons on `num`; `Ref`: `text =`). A condition on `updated_at` compares `source_updated_at`. `older_than = S` means before `now - S`; `newer_than = S` means at or after it.
- **Tokens.** The token holds the query's key (sort field, direction, `filter.canonical()`, parent, `q`), the last row's sort value and its id. Decoding a token whose key differs from the query's is `BadCursor`.
- The statement is built per query (`sqlx::QueryBuilder`, or a string with binds pushed in order); every value is bound, none is formatted into the text. Field names in the text come from the manifest, never from the request.

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/plugin_store.rs`

```rust
#[tokio::test]
async fn sorts_by_a_field_with_nulls_last_both_ways() {
    let (store, m) = store_with_issues(&[("a", Some(3)), ("b", None), ("c", Some(1)), ("d", Some(2))]).await; // comments
    assert_eq!(walk(&store, &m, sort("comments", SortDir::Asc), 10).await, ["c", "d", "a", "b"]);
    assert_eq!(walk(&store, &m, sort("comments", SortDir::Desc), 10).await, ["a", "d", "c", "b"]);
}

#[tokio::test]
async fn ties_and_missing_values_page_without_skipping_or_repeating() {   // Review Focus 3
    // 7 items: five with comments = 1, two with none; page size 2
    let seen = walk(&store, &m, sort("comments", SortDir::Asc), 2).await;
    assert_eq!(seen, ["i1", "i2", "i3", "i4", "i5", "n1", "n2"]);
}

#[tokio::test]
async fn each_condition_selects_what_it_says() {
    // the four issues a, b, c, d of the typed test fixture; `matching` lists with the filter
    // and the default order, and returns the ids
    assert_eq!(matching(json!({"status": ["open"]})).await, ["a", "d"]);
    assert_eq!(matching(json!({"status": ["triaged-by-robot"]})).await, ["c"]);         // Review Focus 2
    assert_eq!(matching(json!({"labels": ["bug"]})).await, ["a", "b"]);                 // any tag matches
    assert_eq!(matching(json!({"private": true})).await, ["a"]);
    assert_eq!(matching(json!({"private": false})).await, ["b", "c"]);                  // d has no value
    assert_eq!(matching(json!({"comments": {"min": 5, "max": 11}})).await, ["b"]);
    assert_eq!(matching(json!({"summary": {"contains": "CRASH"}})).await, ["a", "c"]);  // case-insensitive
    assert_eq!(matching(json!({"created_at": {"after": "2026-02-01T00:00:00Z"}})).await, ["b", "c"]);
    assert_eq!(matching(json!({"repository": "r2"})).await, ["b", "c"]);
    assert_eq!(matching(json!({"status": ["open"], "labels": ["bug"]})).await, ["a"]);  // both must hold
}

#[tokio::test]
async fn older_than_is_measured_from_now() {
    // updated_at 10 days and 1 day before `now`; {"updated_at": {"older_than": "3d"}} -> the first only;
    // {"updated_at": {"newer_than": "3d"}} -> the second only
}

#[tokio::test]
async fn parent_lists_one_records_children() {
    // branches of r1 and r2; ItemsQuery { parent: Some("r1"), .. } -> r1's branches only
}

#[tokio::test]
async fn a_token_belongs_to_its_query() {                                               // Review Focus 4
    let first = store.list_items("p", decl, &q(sort("comments", SortDir::Asc), 2, None), now).await.unwrap();
    let token = first.next.unwrap();
    let other = q(sort("comments", SortDir::Desc), 2, Some(&token));
    assert!(matches!(store.list_items("p", decl, &other, now).await, Err(StoreError::BadCursor)));
    let filtered = ItemsQuery { filter: Some(&open_only), ..q(sort("comments", SortDir::Asc), 2, Some(&token)) };
    assert!(matches!(store.list_items("p", decl, &filtered, now).await, Err(StoreError::BadCursor)));
}

#[tokio::test]
async fn items_stored_before_their_fields_were_typed_still_list() {                     // Review Focus 1
    // applied under an untyped manifest, queried under the typed one, no rebuild:
    // sort by comments -> every item, in id order (all "no value"); filter status=open -> none;
    // the default query -> as before this plan
}

#[tokio::test]
async fn distinct_values_are_ordered_and_capped() {
    // labels across items: bug, ui, Docs, bug -> (["bug", "Docs", "ui"], false); limit 2 -> (2 values, true)
}
```

The existing listing tests (`three_pages_read_back_in_order_across_two_list_pages`, `limit_is_clamped`) keep their assertions and move to the new signature with a default query.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-server --test plugin_store`
Expected: FAIL to compile.

- [ ] **Step 3: Implement** `ItemsQuery`, the new `list_items`, `distinct_values` and the token. In `manager.rs`, make `items` compile by building a default `ItemsQuery` from its existing arguments; Task 8 gives it its new arguments.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-server --test plugin_store --test plugin_api`
Expected: PASS.

- [ ] **Step 5: Gate and commit**

```bash
git add crates/server
git commit -m "feat(server): list a resource's items sorted and filtered by its declared fields"
```

---

### Task 8: The manager applies the declarations

**Files:**
- Modify: `crates/server/src/plugins/manager.rs`, `crates/server/src/plugins/manager/run.rs`
- Test: `crates/server/tests/plugin_manager.rs`

**Interfaces:**
- Consumes: `check_item`, `fingerprint` (Task 5); `rebuild_values`, `restart_listing`, `SyncState::schema` (Task 6); `ItemsQuery`, `distinct_values` (Task 7); `Filter::parse` (Task 3).
- Produces:

```rust
/// What a caller asks of a listing, as text from a request.
#[derive(Debug, Default, Clone)]
pub struct ItemsRequest {
    pub limit: u32,
    pub after: Option<String>,
    pub q: Option<String>,
    pub sort: Option<String>,              // "field" (ascending) or "field:asc" / "field:desc"
    pub filter: Option<serde_json::Value>,
    pub parent: Option<String>,
}

impl PluginManager {
    pub async fn items(&self, id: &str, resource: &str, req: ItemsRequest)
        -> Result<ItemsPage, ManagerError>;                 // replaces the five-argument one
    /// The distinct values of a filterable text, enum, tags, link or ref field: at most 200.
    pub async fn values(&self, id: &str, resource: &str, field: &str)
        -> Result<(Vec<String>, bool), ManagerError>;
}
// ManagerError gains:
//   InvalidSort(String)          "cannot sort by {0}"
//   InvalidFilter(FilterError)   transparent
```

Behaviour:
- **During a run** (`fetch` in `run.rs`): after the runtime returns a page and before `store_page`, every upsert is checked with the resource's `check_item`. A failure ends the run with a new `End::Fields(FieldError)`: nothing of that page is stored, the resource's `last_error` is the error's cleaned text, and the next run backs off as after `PluginError::Other`.
- **At start** (where the manager loads each resource's sync state): when `decl.fingerprint()` differs from the stored `schema` (an absent one counts as `""`), call `restart_listing` with the new fingerprint, then `rebuild_values`. A plugin shown as `unreadable_state` is left alone, as today.
- **`items`**: `sort` names `title`, `updated_at` or a sortable field, else `InvalidSort`. `filter` goes through `Filter::parse`. `parent` on a resource with no parent field is `InvalidFilter(FilterError::UnknownField("parent"))`.
- **`values`**: an unknown field is `InvalidFilter(UnknownField)`, one that is not filterable or is a number, bool or datetime is `InvalidFilter(NotFilterable)`.

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/plugin_manager.rs`

```rust
#[tokio::test]
async fn a_page_with_a_value_of_the_wrong_type_fails_the_run_and_stores_nothing() {
    // a linked plugin whose "issue" page holds a good item and one with comments = "many",
    // under a manifest that types comments as number
    run_due_and_wait(&fx).await;
    let status = fx.manager.get("typed").await.unwrap();
    let issue = status.resources.iter().find(|r| r.kind == "issue").unwrap();
    assert_eq!(issue.item_count, 0);
    let error = issue.last_error.as_deref().unwrap();
    assert!(error.contains("comments") && error.contains("number"), "{error}");
}

#[tokio::test]
async fn a_changed_declaration_restarts_the_listing_and_rebuilds_the_values() {   // Review Focus 1
    // start with the untyped manifest, sync two pages so a cursor is stored, shut down;
    // start again on the same store with the typed manifest:
    let state = fx.store.sync_state("typed", "issue").await.unwrap();
    assert_eq!(state.cursor, None);
    assert_eq!(state.schema.as_deref(), Some(typed.resource("issue").unwrap().fingerprint().as_str()));
    assert!(state.next_due_at.unwrap() <= fx.now());
    let page = fx.manager.items("typed", "issue", ItemsRequest { limit: 50, sort: Some("comments:desc".into()), ..Default::default() }).await.unwrap();
    assert_eq!(page.items[0].id, "the-item-with-most-comments");
}

#[tokio::test]
async fn an_unchanged_declaration_restarts_nothing() {
    // start twice with the same typed manifest: the cursor stored by the first is still there
}

#[tokio::test]
async fn items_refuses_what_the_manifest_does_not_allow() {
    let e = |req| async { fx.manager.items("typed", "issue", req).await.unwrap_err() };
    assert!(matches!(e(ItemsRequest { sort: Some("summary".into()), ..d() }).await, ManagerError::InvalidSort(f) if f == "summary"));
    assert!(matches!(e(ItemsRequest { sort: Some("comments:sideways".into()), ..d() }).await, ManagerError::InvalidSort(_)));
    assert!(matches!(e(ItemsRequest { filter: Some(json!({"plain": {"contains": "x"}})), ..d() }).await,
                     ManagerError::InvalidFilter(FilterError::NotFilterable(_))));
    assert!(matches!(fx.manager.values("typed", "issue", "comments").await, Err(ManagerError::InvalidFilter(_))));
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-server --test plugin_manager`
Expected: FAIL to compile.

- [ ] **Step 3: Implement** the behaviour above. Update `crates/server/src/api.rs` only so that it compiles (build an `ItemsRequest` from the existing query); Task 10 adds the new parameters.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-server --test plugin_manager --test plugin_api --test plugin_e2e`
Expected: PASS.

- [ ] **Step 5: Gate and commit**

```bash
git add crates/server
git commit -m "feat(server): a sync checks records against their declared types, and a changed declaration lists again"
```

---

### Task 9: Icon files

**Files:**
- Create: `crates/plugin-host/src/icon.rs`
- Modify: `Cargo.toml` (workspace dependency), `crates/plugin-host/Cargo.toml`, `crates/plugin-host/src/lib.rs`, `crates/server/src/plugins/discovery.rs`, `crates/server/src/plugins/embedded.rs`, `crates/server/src/plugins/manager.rs` (`LoadedPlugin`), `tools/plugins/src/lib.rs`
- Test: `crates/plugin-host/tests/icon.rs` (new), `crates/server/tests/plugin_discovery.rs`, the pack tool's tests

**Interfaces:**
- Consumes: `Manifest::icon_files` (Task 4).
- Produces:

```rust
// crates/plugin-host/src/icon.rs
pub const MAX_ICON_BYTES: usize = 32 * 1024;
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum IconError {
    #[error("the file is larger than 32 KiB")]            TooLarge,
    #[error("the file is not an SVG document")]            NotSvg,
    #[error("it holds a {0} element, and only plain shapes are allowed")] Element(String),
    #[error("it refers to something outside the file")]    Reference,
    #[error("it holds a script or an event handler")]      Script,
}
/// Plain shapes only. See the rules below.
pub fn check_svg(bytes: &[u8]) -> Result<(), IconError>;
/// 16 hex digits that change when the bytes do.
pub fn icon_version(bytes: &[u8]) -> String;

// crates/server/src/plugins/discovery.rs, and re-exported for the manager
#[derive(Debug, Clone)]
pub struct LoadedIcon { pub tool: Option<String>, pub bytes: Arc<[u8]>, pub version: String }
// Discovered gains:  pub fn icons(&self) -> &[LoadedIcon];  pub fn notes(&self) -> &[String];
// LoadedPlugin gains: pub icons: Vec<LoadedIcon>, pub notes: Vec<String>
```

`check_svg` rules (parse with `roxmltree`, whose default refuses a DTD):
- more than `MAX_ICON_BYTES` → `TooLarge`; not UTF-8, not XML, or a root that is not `svg` → `NotSvg`;
- any element other than `svg`, `g`, `path`, `circle`, `ellipse`, `rect`, `line`, `polyline`, `polygon`, `title`, `desc` → `Element(name)`, with the name cut to 32 characters. `script` is `Script`;
- any attribute whose local name is `href` and whose value does not start with `#`, or any attribute value containing `url(` that is not `url(#` → `Reference`;
- any attribute whose name starts with `on` → `Script`.

Loading, in discovery, for each `(tool, path)` of `icon_files()`:
- the path is joined to the plugin's directory; no part of it may be a symbolic link; the file must pass the same `trust` check as the entry file and be at most `MAX_ICON_BYTES`; then `check_svg`;
- a failure never rejects the plugin. It adds a note: `icon for <tool id, or "the plugin">: <reason>` (a file reason such as "it is a symbolic link" or the `IconError` text), and that icon is absent from `icons()`.
- An embedded plugin (`embedded.rs`) has no directory: each file icon it names becomes the note `icon for <...>: a plugin compiled into the daemon cannot ship an icon file`.

The workspace `Cargo.toml` gains, with the comment: `# Already in the lock through GPUI's SVG stack; checks plugin icon files.` `roxmltree = "0.21"`.

`cargo plugins pack` copies every file `icon_files()` names from the plugin's crate directory into the packed folder at the same relative path, with the mode the entry file gets. A named file that does not exist is a `PackError`.

- [ ] **Step 1: Write the failing tests**

`crates/plugin-host/tests/icon.rs`:

```rust
const PLAIN: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><g><path d="M4 4h16v16H4z"/><circle cx="12" cy="12" r="3"/></g></svg>"#;

#[test]
fn plain_shapes_pass() { assert_eq!(check_svg(PLAIN.as_bytes()), Ok(())); }

#[test]
fn everything_else_is_refused() {                                   // Review Focus 5
    let svg = |inner: &str| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">{inner}</svg>"#);
    assert_eq!(check_svg(svg("<script>alert(1)</script>").as_bytes()), Err(IconError::Script));
    assert_eq!(check_svg(svg(r#"<path d="M0 0" onclick="x()"/>"#).as_bytes()), Err(IconError::Script));
    assert_eq!(check_svg(svg("<foreignObject/>").as_bytes()), Err(IconError::Element("foreignObject".into())));
    assert_eq!(check_svg(svg(r#"<image href="https://example.com/a.png"/>"#).as_bytes()), Err(IconError::Element("image".into())));
    assert_eq!(check_svg(svg("<style>path{fill:red}</style>").as_bytes()), Err(IconError::Element("style".into())));
    assert_eq!(check_svg(svg(r#"<path d="M0 0" xlink:href="https://example.com"/>"#).as_bytes()), Err(IconError::Reference));
    assert_eq!(check_svg(svg(r#"<path d="M0 0" fill="url(https://example.com/x)"/>"#).as_bytes()), Err(IconError::Reference));
    assert_eq!(check_svg(svg(r##"<path d="M0 0" fill="url(#g)"/>"##).as_bytes()), Ok(()));
    assert_eq!(check_svg(br#"<!DOCTYPE svg [<!ENTITY x "y">]><svg xmlns="http://www.w3.org/2000/svg"/>"#), Err(IconError::NotSvg));
    assert_eq!(check_svg(b"<html/>"), Err(IconError::NotSvg));
    assert_eq!(check_svg(&[0xff, 0xfe]), Err(IconError::NotSvg));
    assert_eq!(check_svg(&vec![b' '; MAX_ICON_BYTES + 1]), Err(IconError::TooLarge));
}

#[test]
fn the_version_follows_the_bytes() {
    assert_eq!(icon_version(b"a"), icon_version(b"a"));
    assert_ne!(icon_version(b"a"), icon_version(b"b"));
    assert_eq!(icon_version(b"a").len(), 16);
}
```

`crates/server/tests/plugin_discovery.rs` (follow the file's existing helpers for writing a plugin directory):

```rust
#[test]
fn a_good_icon_is_loaded_and_a_bad_one_is_a_note_not_a_rejection() {   // Review Focus 5
    // a wasm plugin directory whose manifest names icon = { file = "icons/plugin.svg" } (plain shapes)
    // and three tools with file icons: one a symbolic link to a file outside the directory,
    // one writable by others, one holding <script>
    let (found, rejected) = discover(None, &installed);
    assert!(rejected.is_empty());
    let d = &found[0];
    assert_eq!(d.icons().len(), 1);
    assert_eq!(d.icons()[0].tool, None);
    assert_eq!(d.notes().len(), 3);
    assert!(d.notes().iter().any(|n| n.contains("symbolic link")));
    assert!(d.notes().iter().any(|n| n.contains("script")));
}
```

Pack tool: a test that packs a fixture plugin naming `icons/plugin.svg` and asserts the file exists in the packed folder with the same bytes, and that naming a missing file fails with a `PackError`.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-plugin-host --test icon` and `cargo test -p smithagents-server --test plugin_discovery`
Expected: FAIL to compile.

- [ ] **Step 3: Implement** `icon.rs`, the loading in discovery and for embedded plugins, the two new members of `LoadedPlugin` (the daemon's start-up code passes `icons` and `notes` through from `Discovered`; tests that build a `LoadedPlugin` by hand pass empty ones), and the pack tool's copy.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-plugin-host --test icon && cargo test -p smithagents-server --test plugin_discovery && cargo test -p smithagents-plugins-tool`
Expected: PASS.

- [ ] **Step 5: Gate and commit**

```bash
git add -A
git commit -m "feat(plugins): a plugin ships icon files, checked to be plain shapes"
```

---

### Task 10: Status, routes and client

**Files:**
- Modify: `crates/core/src/plugin.rs`, `crates/server/src/plugins/manager.rs`, `crates/server/src/plugins/manager/status.rs`, `crates/server/src/api.rs`, `crates/client/src/api.rs`
- Test: `crates/server/tests/plugin_api.rs`, the unit tests in `crates/core/src/plugin.rs`, the client's tests

**Interfaces:**
- Consumes: everything above.
- Produces, in `smithagents_core::plugin` (serde, `snake_case`; each new member of an existing struct has `#[serde(default)]`):

```rust
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IconRef { Name { name: String }, File { version: String } }

pub struct EnumValueInfo { pub value: String, pub label: String, pub tone: Option<String>, pub category: Option<String> }
pub struct FieldInfo { pub key: String, pub label: String, #[serde(rename = "type")] pub ty: String,
    pub role: Option<String>, pub sortable: bool, pub filterable: bool,
    pub values: Vec<EnumValueInfo>, pub to: Option<String>, pub parent: bool }
pub struct SortInfo { pub by: String, pub dir: String }                       // "asc" | "desc"
pub struct ChildrenInfo { pub resource: String, pub columns: Vec<String>, pub sort: Option<SortInfo> }
pub struct ViewInfo { pub id: String, pub resource: String, pub columns: Vec<String>, pub sort: SortInfo,
    pub filters: Vec<String>, #[serde(rename = "where")] pub filter: Option<serde_json::Value>,
    pub children: Option<ChildrenInfo> }
pub struct ToolInfo { pub id: String,            // "<plugin id>:<tool id>"
    pub plugin_id: String, pub tool_id: String, pub label: String,
    pub icon: Option<IconRef>,                   // the tool's, else the plugin's, else None
    pub placement: String,                       // "bottom" | "right"
    pub view: ViewInfo, pub state: PluginState } // the plugin's state

// ResourceStatus gains: pub shape: Option<String>, pub fields: Vec<FieldInfo>
// PluginStatus gains:   pub icon: Option<IconRef>, pub tools: Vec<ToolInfo>,
//                       pub views: Vec<ViewInfo>, pub not_honoured: Vec<String>

pub struct ValuesPage { pub values: Vec<String>, pub more: bool }

pub struct RoleInfo { pub name: String, pub types: Vec<String> }
pub struct ShapeInfo { pub name: String, pub needs: Vec<String> }
pub struct Vocabulary { pub roles: Vec<RoleInfo>, pub shapes: Vec<ShapeInfo>,
    pub categories: Vec<String>, pub tones: Vec<String> }
pub struct CatalogPlugin { pub id: String, pub name: String, pub state: PluginState,
    pub resources: Vec<ResourceStatus>, pub views: Vec<ViewInfo> }
pub struct Catalog { pub filter_grammar: u32,    // 1
    pub plugins: Vec<CatalogPlugin>, pub vocabulary: Vocabulary }
```

An `IconRef::File` is given only for an icon that loaded; a file icon that was refused falls back as if it had not been named. `not_honoured` is the manifest's notes followed by the load notes, each through `clean_message`. A view's `sort` is always present (the default filled in).

- Produces, in `PluginManager`: `pub async fn tools(&self) -> Vec<ToolInfo>` (enabled plugins only, ordered by plugin `name` compared case-insensitively then by id, tools in manifest order); `pub async fn catalog(&self) -> Catalog` (enabled plugins only); `pub fn icon(&self, id: &str, tool: Option<&str>) -> Result<LoadedIcon, ManagerError>` with new errors `ManagerError::UnknownTool` ("the plugin declares no such tool") and `ManagerError::NoIconFile` ("this icon is not a file").
- Produces, routes (all behind the token):

| Route | Answer |
| --- | --- |
| `GET /v1/tools` | `ToolInfo[]` |
| `GET /v1/catalog` | `Catalog` |
| `GET /v1/plugins/{id}/icon`, `GET /v1/plugins/{id}/tools/{tool}/icon` | the SVG bytes; `Content-Type: image/svg+xml`; `ETag: "<version>"`; `X-Content-Type-Options: nosniff`; `Content-Security-Policy: default-src 'none'` |
| `GET /v1/plugins/{id}/resources/{kind}/items` | gains `sort`, `filter` (a JSON object, URL-encoded, at most 4096 bytes) and `parent` |
| `GET /v1/plugins/{id}/resources/{kind}/values?field=` | `ValuesPage` |

New error codes: `invalid_sort` (400), `invalid_filter` (400; also a `filter` that is not JSON or is too long), `tool_not_found` (404, a rail tool the plugin does not declare), `icon_not_found` (404, the icon is a catalog name, absent, or was refused).

- Produces, in the client (`crates/client/src/api.rs`), following the existing methods' style: `tools()`, `catalog()`, `plugin_icon(id) -> Result<(Vec<u8>, String), ClientError>` (bytes and version), `tool_icon(id, tool)`, `plugin_values(id, kind, field) -> Result<ValuesPage, ClientError>`, and `plugin_items` taking a `&PluginItemsParams { limit, after, q, sort, filter, parent }` (all optional) in place of its positional arguments.

- [ ] **Step 1: Write the failing tests** in `crates/server/tests/plugin_api.rs`

The plugin under test is the typed test fixture, built in (so its icon loads), with the fixture's four issues and the branches `r1@main` (under `r1`) and `r2@main` (under `r2`) synced. Its `LoadedPlugin` carries one loaded icon, the plugin's own, whose version the fixture keeps as `fx.icon_version`. Use the file's `fixture` and `app` helpers. The snippets write `get(&fx, path)` for a request that must answer 200 and returns the body, `get_status` for the status and body, `raw_get` for the whole response, `enc` for URL-encoding a JSON value, `ids_of` for the ids of a page, and `resource(&body, kind)` for one entry of `resources`: add them as small helpers beside `assert_error`.

```rust
#[tokio::test]
async fn a_plugins_status_carries_what_it_declares() {
    let body = get(&fx, "/v1/plugins/typed").await;
    assert_eq!(body["icon"], json!({"kind": "file", "version": fx.icon_version}));
    assert_eq!(body["tools"][0]["id"], "typed:issues");
    assert_eq!(body["tools"][0]["view"]["sort"], json!({"by": "updated_at", "dir": "desc"}));
    assert_eq!(body["tools"][1]["icon"], json!({"kind": "name", "name": "git-branch"}));
    assert_eq!(body["tools"][1]["id"], "typed:branches");
    assert_eq!(body["tools"][1]["view"]["id"], "branch");            // the default view of a resource
    assert_eq!(body["tools"][0]["icon"], json!({"kind": "file", "version": fx.icon_version}), "the plugin's own");
    let issue = resource(&body, "issue");
    assert_eq!(issue["shape"], "ticket");
    assert_eq!(issue["fields"][0], json!({"key": "status", "label": "Status", "type": "enum", "role": "status",
        "sortable": false, "filterable": true, "to": null, "parent": false,
        "values": [{"value": "open", "label": "Open", "tone": "ok", "category": "todo"},
                   {"value": "closed", "label": "Closed", "tone": null, "category": "done"}]}));
    assert!(body["not_honoured"].as_array().unwrap().iter().any(|n| n.as_str().unwrap().contains("mood")));
}

#[tokio::test]
async fn tools_lists_enabled_plugins_in_rail_order() {
    // plugins named "Zeta" (two tools) and "alpha" (one tool), and a disabled third
    let ids: Vec<_> = get(&fx, "/v1/tools").await.as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap().to_string()).collect();
    assert_eq!(ids, ["alpha:one", "zeta:first", "zeta:second"]);
}

#[tokio::test]
async fn a_tool_without_an_icon_takes_the_plugins_and_a_refused_file_falls_back() {   // Review Focus 5
    // tool "a" names no icon -> the plugin's file icon; tool "b" names a file that was refused at load
    // -> also the plugin's icon, and GET .../tools/b/icon is 404 icon_not_found;
    // not_honoured holds the reason
}

#[tokio::test]
async fn icons_are_served_as_svg_with_a_version() {
    let r = raw_get(&fx, "/v1/plugins/typed/icon").await;
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.headers()["content-type"], "image/svg+xml");
    assert_eq!(r.headers()["etag"], format!("\"{}\"", fx.icon_version));
    assert_eq!(r.headers()["x-content-type-options"], "nosniff");
    let (status, body) = get_status(&fx, "/v1/plugins/typed/tools/branches/icon").await;   // a catalog name
    assert_error(status, &body, StatusCode::NOT_FOUND, "icon_not_found");
    let (status, body) = get_status(&fx, "/v1/plugins/typed/tools/nope/icon").await;
    assert_error(status, &body, StatusCode::NOT_FOUND, "tool_not_found");
}

#[tokio::test]
async fn items_sort_filter_and_parent() {
    let sorted = get(&fx, "/v1/plugins/typed/resources/issue/items?sort=comments:desc&limit=2").await;
    assert_eq!(ids_of(&sorted), ["c", "b"]);
    let filtered = get(&fx, &format!("/v1/plugins/typed/resources/issue/items?filter={}", enc(json!({"status": ["open"]})))).await;
    assert_eq!(ids_of(&filtered), ["a", "d"]);
    let children = get(&fx, "/v1/plugins/typed/resources/branch/items?parent=r1").await;
    assert_eq!(ids_of(&children), ["r1@main"]);
}

#[tokio::test]
async fn a_token_is_refused_when_the_query_changes_and_bad_input_says_why() {          // Review Focus 4
    let first = get(&fx, "/v1/plugins/typed/resources/issue/items?sort=comments&limit=1").await;
    let next = first["next"].as_str().unwrap();
    let (s, b) = get_status(&fx, &format!("/v1/plugins/typed/resources/issue/items?sort=comments:desc&limit=1&after={next}")).await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "bad_cursor");
    let (s, b) = get_status(&fx, "/v1/plugins/typed/resources/issue/items?sort=summary").await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "invalid_sort");
    let (s, b) = get_status(&fx, "/v1/plugins/typed/resources/issue/items?filter=%7Bnot-json").await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "invalid_filter");
    let (s, b) = get_status(&fx, &format!("/v1/plugins/typed/resources/issue/items?filter={}", enc(json!({"nope": true})))).await;
    assert_error(s, &b, StatusCode::BAD_REQUEST, "invalid_filter");
}

#[tokio::test]
async fn values_and_the_catalog() {
    assert_eq!(get(&fx, "/v1/plugins/typed/resources/issue/values?field=labels").await, json!({"values": ["bug", "ui"], "more": false}));
    let catalog = get(&fx, "/v1/catalog").await;
    assert_eq!(catalog["filter_grammar"], 1);
    assert_eq!(resource(&catalog["plugins"][0], "issue")["fields"][0]["key"], "status");
    assert_eq!(catalog["plugins"][0]["views"][0]["id"], "issues");
    assert!(catalog["vocabulary"]["roles"].as_array().unwrap().contains(&json!({"name": "status", "types": ["enum"]})));
    assert!(catalog["vocabulary"]["shapes"].as_array().unwrap().contains(&json!({"name": "change", "needs": ["status", "repository", "branch"]})));
    assert_eq!(catalog["vocabulary"]["categories"], json!(["todo", "doing", "done", "dropped"]));
}
```

Add the five new routes to the route list of `every_plugin_route_needs_the_token`. In `crates/core/src/plugin.rs`, a round-trip test that a `PluginStatus` serialised by an older daemon (without the new members) still deserialises. In the client's tests, one call per new method against the test server the crate already uses.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-server --test plugin_api`
Expected: FAIL to compile.

- [ ] **Step 3: Implement** the wire types, the status additions, the manager functions, the routes with their error mapping, and the client methods.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-core && cargo test -p smithagents-server --test plugin_api && cargo test -p smithagents-client`
Expected: PASS.

- [ ] **Step 5: Gate and commit**

```bash
git add -A
git commit -m "feat(server): tools, icons, sorted and filtered items, values and the catalog over the API"
```

---

### Task 11: The GitHub plugin declares itself

**Files:**
- Create: `plugins/github/src/branches.rs`, `plugins/github/tests/branches.rs`, `plugins/github/tests/manifest.rs`, fixtures under `plugins/github/tests/fixtures/`
- Modify: `plugins/github/plugin.toml`, `plugins/github/src/lib.rs`, `repos.rs`, `issues.rs`, `pulls.rs`, the existing tests and fixtures

**Interfaces:**
- Consumes: the manifest declarations of Tasks 2 to 4; `ResourceDecl::check_item` in tests.
- Produces, a helper in `lib.rs`: `pub(crate) fn identity(repo: &str) -> String` → `github.com/<owner>/<name>` in lower case.
- Produces, the records:

| Resource | `id` | `fields` (declared in the manifest as shown) |
| --- | --- | --- |
| `repository`, shape `repository` | `identity(repo)` | `repository` text, role `repository` (the same value as the id) · `description` text · `private` bool, filterable · `archived` bool, filterable · `default_branch` text · `open_issues` number, sortable · `stars` number, sortable · `pushed_at` datetime, sortable |
| `branch`, shape `branch`, `interval_secs = 600` | `<identity>@<branch>` | `repository` ref → `repository`, parent, role `repository` · `branch` text, role `branch` · `protected` bool, filterable · `commit` text |
| `issue`, shape `ticket` | `<identity>#<number>` | `repository` ref → `repository`, parent, role `repository` · `number` number, sortable · `reference` text, role `reference` (`#<number>`) · `status` enum, role `status` · `author` text, role `author`, filterable · `assignees` tags, role `assignee`, filterable · `labels` tags, role `labels`, filterable · `comments` number, sortable · `body` text, role `body` · `created_at` datetime, role `created_at`, sortable · `closed_at` datetime, role `closed_at` |
| `pull_request`, shape `change` | `<identity>#<number>` | `repository` ref → `repository`, parent, role `repository` · `number` number, sortable · `reference` text, role `reference` · `status` enum, role `status` · `author`, `assignees`, `labels` as for issues · `reviewers` tags, filterable · `branch` text, role `branch` (the head ref) · `base_branch` text, role `base_branch` · `created_at`, `closed_at` as for issues · `merged_at` datetime |

`status` values:

| Resource | Value | From GitHub | Label | Tone | Category |
| --- | --- | --- | --- | --- | --- |
| issue | `open` | `state` open | Open | `ok` | `todo` |
| issue | `completed` | closed, `state_reason` completed or absent | Completed | `neutral` | `done` |
| issue | `not_planned` | closed, `state_reason` `not_planned` | Not planned | `neutral` | `dropped` |
| issue | `duplicate` | closed, `state_reason` `duplicate` | Duplicate | `neutral` | `dropped` |
| pull request | `draft` | open and `draft` | Draft | `neutral` | `doing` |
| pull request | `open` | open, not draft | Open | `ok` | `doing` |
| pull request | `merged` | `merged_at` present | Merged | `info` | `done` |
| pull request | `closed` | closed, not merged | Closed | `neutral` | `dropped` |

The raw `state`, `state_reason`, `draft`, `head_ref` and `base_ref` keys are no longer written. `body` is the issue's `body` cut to 16 KiB on a character boundary.

- **Branches** (`branches.rs`, `pub fn sync(host, repos, raw_cursor) -> Result<SyncPage, PluginError>`, the `ResourceSync` shape): `GET {API_PREFIX}repos/{repo}/branches?per_page=100`, following `next` links with `Cursor::continue_repo` as `pulls.rs` does, moving to the next repository with `Cursor::finish_repo(repo, repos.len(), None)` as `repos.rs` does. `title` is the branch name; `url` is `https://github.com/<owner>/<name>/tree/<branch>` built with `url::Url::path_segments_mut` so the name is encoded; `updated_at` is `None`; `version` is the commit sha. `snapshot_complete` is the page's `done`, as in `repos.rs`. With no repositories configured the listing is complete and empty, like `repository`.
- **The manifest** gains `icon = "github"` and:

```toml
[[tools]]
id = "pulls"
label = "Pull requests"
icon = "git-pull-request"
view = "pulls"

[[tools]]
id = "issues"
label = "Issues"
icon = "circle-dot"
view = "issues"

[[tools]]
id = "repos"
label = "Repositories"
icon = "git-branch"
view = "repos"

[[views]]
id = "pulls"
resource = "pull_request"
columns = ["reference", "title", "status", "author", "branch", "updated_at"]
filters = ["status", "author", "labels", "repository"]
where = { status = ["open", "draft"] }

[[views]]
id = "issues"
resource = "issue"
columns = ["reference", "title", "status", "author", "labels", "comments", "updated_at"]
filters = ["status", "author", "assignees", "labels", "repository"]
where = { status = ["open"] }

[[views]]
id = "repos"
resource = "repository"
columns = ["title", "default_branch", "open_issues", "stars", "pushed_at"]
filters = ["private", "archived"]
children = { resource = "branch", columns = ["title", "protected", "commit"] }
```

A repository's `title` stays `owner/name` as the user wrote it.

- [ ] **Step 1: Write the failing tests**

`plugins/github/tests/manifest.rs`:

```rust
#[test]
fn the_manifest_parses_with_three_tools_and_no_notes() {
    let m = Manifest::parse(include_str!("../plugin.toml")).unwrap();
    assert_eq!(m.tools.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["pulls", "issues", "repos"]);
    assert_eq!(m.notes, vec![]);
    assert_eq!(m.resource("pull_request").unwrap().shape.as_deref(), Some("change"));
    assert_eq!(m.resource("branch").unwrap().parent_field().unwrap().to.as_deref(), Some("repository"));
}

#[test]
fn every_record_the_plugin_makes_fits_the_manifest() {
    let m = Manifest::parse(include_str!("../plugin.toml")).unwrap();
    for (kind, page) in pages_from_every_fixture() {        // repository, branch, issue, pull_request
        let decl = m.resource(kind).unwrap();
        assert!(!page.upserts.is_empty(), "{kind}");
        for item in &page.upserts {
            assert_eq!(decl.check_item(item), Ok(()), "{kind} {}", item.id);
        }
    }
}
```

`plugins/github/tests/issues.rs` and `pulls.rs` (fixtures gain entries for each state):

```rust
#[test]
fn an_issues_status_comes_from_its_state_and_reason() {
    let by_id = fields_by_number(&sync_issues_fixture());
    assert_eq!(by_id[&1]["status"], "open");
    assert_eq!(by_id[&2]["status"], "completed");      // closed, state_reason null
    assert_eq!(by_id[&3]["status"], "not_planned");
    assert_eq!(by_id[&4]["status"], "duplicate");
    assert_eq!(by_id[&1]["reference"], "#1");
    assert_eq!(by_id[&1]["repository"], "github.com/octo/alpha");
    assert!(by_id[&1].get("state").is_none());
}

#[test]
fn ids_and_repository_values_are_lower_case_identities() {
    // settings name "Octo/Alpha": issue id "github.com/octo/alpha#1", repository id "github.com/octo/alpha",
    // repository title "Octo/Alpha"
}

#[test]
fn a_long_body_is_cut_to_sixteen_kib_on_a_character_boundary() {
    // a body of 20,000 two-byte characters -> body.len() <= 16 * 1024 and it is valid UTF-8 by construction
}

#[test]
fn a_pull_requests_status_covers_draft_open_merged_and_closed() {
    // by number: 1 draft, 2 open, 3 merged, 4 closed; "branch" is the head ref, "base_branch" the base
}
```

`plugins/github/tests/branches.rs`:

```rust
#[test]
fn branches_page_through_each_repository_and_complete_the_snapshot_at_the_end() {
    // two repositories; the first answers two pages (a `next` link), the second one page
    // call 1: 2 branches, done false; call 2: 1 branch, done false; call 3: done true, snapshot_complete true
    // ids "github.com/octo/alpha@main"; fields.repository "github.com/octo/alpha"; fields.branch "main";
    // version = the commit sha; url ends "/tree/feat/x%20y" for a branch named "feat/x y"
}

#[test]
fn no_repositories_is_a_complete_empty_listing_of_branches() { /* done, snapshot_complete, no request made */ }
```

Update the existing tests where ids or field names changed.

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p smithagents-plugin-github`
Expected: FAIL.

- [ ] **Step 3: Implement** `identity`, the field changes in the three resources, `branches.rs` and its arm in `Plugin::sync` (and in the "no repositories" answer), and the manifest.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p smithagents-plugin-github && cargo test -p smithagents-server --test plugin_e2e`
Expected: PASS.

- [ ] **Step 5: Gate and commit**

```bash
git add plugins/github
git commit -m "feat(github): typed fields, a status, branches, and three tools"
```

---

### Task 12: The plugin guide

**Files:**
- Modify: `docs/plugins.md`, `docs/superpowers/plans/2026-11-24-v1-roadmap.md`

- [ ] **Step 1: Update `docs/plugins.md`** so that a plugin author can write a typed plugin from it alone:
  - "The manifest": the annotated example and the rules table gain `icon`, `[[tools]]`, `[[views]]`, `[[resources.fields]]`, `shape`; every new limit; the list of what refuses a manifest and what is only reported (spec 4.9).
  - A new section "Typed fields, roles and shapes": the type table, the role and shape tables, tones and categories, the parent rule, what happens when a declaration changes.
  - A new section "Views and filters": columns, sorts, children, the default view, the filter grammar with one example per field type.
  - A new section "Icons": the two forms, the rules a file must meet, the fallback, and that the daemon does not know the catalog.
  - "The API": the new routes, parameters and error codes.
  - "The GitHub plugin": its four resources, fields, statuses and three tools.
  - "Limits": the new rows.
  - "Not built yet": remove what this plan built; keep actions, command-bound resources, monitors, the app's views.
- [ ] **Step 2: Add a row to the roadmap's "After v1" table** for this plan, with its spec and status "Built".
- [ ] **Step 3: Check every claim against the code**: each route, parameter, limit and error code named in the guide exists under that name.

Run: `git grep -n -E 'invalid_sort|invalid_filter|icon_not_found|tool_not_found|command_not_found' -- crates/server/src/api.rs docs/plugins.md`
Expected: each code appears in both files.

- [ ] **Step 4: Run the whole gate**, then check that no test daemon is left: `pgrep -fl smithagentsd` shows none started by the tests.

- [ ] **Step 5: Commit**

```bash
git add docs
git commit -m "docs(plugins): typed fields, views, tools and icons"
```
