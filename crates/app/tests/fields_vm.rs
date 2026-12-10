//! The fields sheet's model: which roles and categories a field or a value
//! may be given, the entries a plugin's overrides hold (every one of them,
//! whatever its resource), and what a Save sends. Over the GitHub plugin's
//! `issue` resource and the words a daemon of this build serves. No window,
//! no daemon.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use common::tools::github_status;
use common::vocabulary::host_vocabulary;
use serde_json::json;
use smithagents_app::fields_vm::{
    add_field_form, entry_rows, field_rows, fields_context, fields_title, not_rebuilt_text,
    replaces_text, saved_text, status_field, value_rows, values_caption, CategoryCell, EntryId,
    FieldRowVm, FieldsDraft, RoleCell, ADDED_MARK, ADD_BUTTON_LABEL, ADD_CAPTION, ADD_KEY,
    ADD_LABEL, ADD_ROLE, ADD_TYPE, EDIT_FIELDS_LABEL, KEY_BUILT_IN_TEXT, KEY_FORM_TEXT,
    KEY_TAKEN_TEXT, LABEL_LONG_TEXT, LABEL_REQUIRED_TEXT, ROLE_TAKEN_TEXT, ROLE_TYPE_TEXT,
    TYPE_REQUIRED_TEXT,
};
use smithagents_app::form_vm::{FieldKind, FormField};
use smithagents_app::tools_vm::MAX_SHOWN_LABEL_CHARS;
use smithagents_core::overrides::VocabularyOverrides;
use smithagents_core::plugin::FieldInfo;

/// The fields of the GitHub plugin's `issue` resource, as its status gives them.
fn issue_fields() -> Vec<FieldInfo> {
    github_status()
        .resources
        .into_iter()
        .find(|resource| resource.kind == "issue")
        .unwrap_or_else(|| panic!("the issue resource"))
        .fields
}

/// The row of the field `key`.
fn row<'a>(rows: &'a [FieldRowVm], key: &str) -> &'a FieldRowVm {
    rows.iter()
        .find(|row| row.key == key)
        .unwrap_or_else(|| panic!("a row for {key}"))
}

fn strings(words: &[&str]) -> Vec<String> {
    words.iter().map(|&w| w.to_owned()).collect()
}

/// A set of overrides read from JSON.
fn overrides(json: serde_json::Value) -> VocabularyOverrides {
    serde_json::from_value(json).unwrap_or_else(|e| panic!("overrides: {e}"))
}

#[test]
fn a_field_with_no_role_offers_the_roles_that_fit_and_are_free() {
    let issue = issue_fields();
    let draft = FieldsDraft::new(VocabularyOverrides::default());
    let rows = field_rows(&issue, "issue", &draft, &host_vocabulary());
    let cell = |key: &str| row(&rows, key).role.clone();
    assert_eq!(cell("status"), RoleCell::Plugin("status".into()));
    assert_eq!(
        cell("author"),
        RoleCell::Choose(strings(&[
            "author",
            "assignee",
            "branch",
            "base_branch",
            "worktree",
            "clone_url"
        ]))
    );
    assert_eq!(
        cell("labels"),
        RoleCell::Choose(strings(&["author", "assignee", "labels"]))
    );
    assert_eq!(cell("comments"), RoleCell::NoneFits);
}

#[test]
fn a_role_given_is_shown_as_given_and_taken_from_the_other_fields() {
    let mut draft = FieldsDraft::new(VocabularyOverrides::default());
    draft.give_role("issue", "author", "assignee");
    let rows = field_rows(&issue_fields(), "issue", &draft, &host_vocabulary());
    assert_eq!(
        row(&rows, "author").role,
        RoleCell::Given("assignee".into())
    );
    assert_eq!(
        row(&rows, "labels").role,
        RoleCell::Choose(strings(&["author", "labels"]))
    );
    assert_eq!(
        draft.to_send(),
        overrides(
            json!({"resources": [{"kind": "issue", "fields": [{"key": "author", "role": "assignee"}]}]})
        )
    );
    assert!(draft.changed());
}

#[test]
fn a_role_the_read_set_gave_is_not_the_plugin_s_own() {
    // The status says author has `assignee` because the read set gave it.
    let mut fields = issue_fields();
    fields
        .iter_mut()
        .find(|f| f.key == "author")
        .unwrap_or_else(|| panic!("the author field"))
        .role = Some("assignee".into());
    let read = overrides(
        json!({"resources": [{"kind": "issue", "fields": [{"key": "author", "role": "assignee"}]}]}),
    );
    let mut draft = FieldsDraft::new(read);
    assert_eq!(
        row(
            &field_rows(&fields, "issue", &draft, &host_vocabulary()),
            "author"
        )
        .role,
        RoleCell::Given("assignee".into())
    );
    draft.remove(&EntryId::Field {
        kind: "issue".into(),
        key: "author".into(),
    });
    assert!(matches!(
        row(
            &field_rows(&fields, "issue", &draft, &host_vocabulary()),
            "author"
        )
        .role,
        RoleCell::Choose(_)
    ));
    assert_eq!(
        draft.to_send(),
        VocabularyOverrides::default(),
        "an emptied resource entry is dropped"
    );
}

#[test]
fn a_role_entry_the_daemon_does_not_apply_leaves_the_plugin_s_own_role_shown() {
    // The plugin gives `author` the role `author` itself; the stored entry's
    // role `assignee` is refused by the daemon, so the status keeps the
    // plugin's.
    let mut fields = issue_fields();
    fields
        .iter_mut()
        .find(|f| f.key == "author")
        .unwrap_or_else(|| panic!("the author field"))
        .role = Some("author".into());
    let read = overrides(
        json!({"resources": [{"kind": "issue", "fields": [{"key": "author", "role": "assignee"}]}]}),
    );
    let mut draft = FieldsDraft::new(read);
    let author = |draft: &FieldsDraft| {
        let rows = field_rows(&fields, "issue", draft, &host_vocabulary());
        (
            row(&rows, "author").role.clone(),
            row(&rows, "labels").role.clone(),
        )
    };
    let (role, labels) = author(&draft);
    assert_eq!(role, RoleCell::Plugin("author".into()));
    assert_eq!(
        labels,
        RoleCell::Choose(strings(&["labels"])),
        "neither the plugin's role nor the entry's is offered to another field"
    );
    draft.remove(&EntryId::Field {
        kind: "issue".into(),
        key: "author".into(),
    });
    let (role, labels) = author(&draft);
    assert_eq!(role, RoleCell::Plugin("author".into()), "after its removal");
    assert_eq!(labels, RoleCell::Choose(strings(&["assignee", "labels"])));
}

#[test]
fn values_listed_and_seen_offer_a_category_where_none_is_given() {
    let status = status_field(&issue_fields())
        .unwrap_or_else(|| panic!("the status field"))
        .clone();
    let mut draft = FieldsDraft::new(VocabularyOverrides::default());
    let seen = strings(&["open", "triaged"]);
    let rows = value_rows(&status, "issue", &seen, &draft, &host_vocabulary());
    assert_eq!(
        rows.iter().map(|r| r.value.as_str()).collect::<Vec<_>>(),
        ["open", "completed", "not_planned", "triaged"]
    );
    assert_eq!(rows[0].category, CategoryCell::Plugin("todo".into()));
    assert_eq!(
        rows[3].category,
        CategoryCell::Choose(strings(&["todo", "doing", "done", "dropped"]))
    );
    draft.give_category("issue", "status", "triaged", "doing");
    assert_eq!(
        value_rows(&status, "issue", &seen, &draft, &host_vocabulary())[3].category,
        CategoryCell::Given("doing".into())
    );
}

#[test]
fn every_stored_entry_is_listed_and_removable_whatever_its_resource() {
    // The read set holds an entry for `gone`, a resource the plugin no longer declares.
    let read = overrides(json!({"resources": [
        {"kind": "gone", "fields": [{"key": "team", "label": "Team", "type": "text", "role": "assignee"}]},
        {"kind": "issue", "values": [{"field": "status", "value": "triaged", "category": "doing", "label": "Triaged"}]}]}));
    let mut draft = FieldsDraft::new(read);
    assert_eq!(
        entry_rows(&draft)
            .iter()
            .map(|e| e.text.as_str())
            .collect::<Vec<_>>(),
        [
            "Field team of gone: Team, text, role assignee",
            "Value triaged of status in issue: doing, label Triaged",
        ]
    );
    draft.remove(&entry_rows(&draft)[0].id);
    assert_eq!(
        draft.to_send(),
        overrides(json!({"resources": [{"kind": "issue", "values": [
            {"field": "status", "value": "triaged", "category": "doing", "label": "Triaged"}]}]}))
    );
}

#[test]
fn an_empty_resource_entry_read_is_no_change() {
    let read = overrides(json!({"resources": [{"kind": "issue"},
        {"kind": "pull_request", "fields": [{"key": "author", "role": "assignee"}]}]}));
    let mut draft = FieldsDraft::new(read);
    assert!(!draft.changed(), "Save is off at open");
    draft.give_role("issue", "labels", "labels");
    assert!(draft.changed());
}

#[test]
fn what_save_sends_keeps_the_entries_it_did_not_touch() {
    let read = overrides(
        json!({"resources": [{"kind": "pull_request", "fields": [{"key": "author", "role": "assignee"}]}]}),
    );
    let mut draft = FieldsDraft::new(read.clone());
    assert!(!draft.changed());
    draft.give_role("issue", "labels", "labels");
    let sent = draft.to_send();
    assert_eq!(sent.resources[0], read.resources[0]);
    assert_eq!(sent.resources.len(), 2);
}

#[test]
fn an_entry_s_parts_are_one_clean_line() {
    let label = format!("Te\u{202e}am\n{}", "y".repeat(300));
    let read = overrides(
        json!({"resources": [{"kind": "issue", "fields": [{"key": "team", "label": label, "type": "text"}]}]}),
    );
    let text = entry_rows(&FieldsDraft::new(read))[0].text.clone();
    let shown_label = format!("Te am {}…", "y".repeat(MAX_SHOWN_LABEL_CHARS - 7));
    assert_eq!(text, format!("Field team of issue: {shown_label}, text"));
}

#[test]
fn removing_an_entry_of_a_resource_the_set_does_not_hold_changes_nothing() {
    let read = overrides(json!({"resources": [
        {"kind": "issue", "fields": [{"key": "author", "role": "assignee"}]}]}));
    let mut draft = FieldsDraft::new(read.clone());
    draft.remove(&EntryId::Field {
        kind: "pull_request".into(),
        key: "author".into(),
    });
    draft.remove(&EntryId::Value {
        kind: "pull_request".into(),
        field: "status".into(),
        value: "open".into(),
    });
    assert_eq!(draft.draft(), &read, "no empty resource entry is made");
    assert!(!draft.changed());
}

#[test]
fn a_field_is_added_with_its_role_or_every_problem_is_said() {
    let vocabulary = host_vocabulary();
    let mut draft = FieldsDraft::new(VocabularyOverrides::default());
    let shown = field_rows(&issue_fields(), "issue", &draft, &vocabulary);
    let refused = draft
        .add_field(
            "issue",
            &shown,
            &vocabulary,
            &json!({"key": "Team", "label": "x".repeat(129), "type": "number", "role": "assignee"}),
        )
        .unwrap_err();
    assert_eq!(
        refused
            .iter()
            .map(|p| (p.key.as_str(), p.text.as_str()))
            .collect::<Vec<_>>(),
        [
            (
                "key",
                "Use lower-case letters, digits and _, starting with a letter: at most 64."
            ),
            ("label", "At most 128 characters."),
            ("role", "A field of this type cannot have this role."),
        ]
    );
    for (key, text) in [
        ("title", "Every record has this field already."),
        ("author", "The resource has a field with this key."),
    ] {
        let p = draft
            .add_field(
                "issue",
                &shown,
                &vocabulary,
                &json!({"key": key, "label": "L", "type": "text"}),
            )
            .unwrap_err();
        assert_eq!(p[0].text, text);
    }
    let p = draft
        .add_field(
            "issue",
            &shown,
            &vocabulary,
            &json!({"key": "team", "label": "Team", "type": "text", "role": "body"}),
        )
        .unwrap_err();
    assert_eq!(p[0].text, "Another field has this role.");
    draft
        .add_field(
            "issue",
            &shown,
            &vocabulary,
            &json!({"key": "team", "label": "Team", "type": "text", "role": "assignee"}),
        )
        .unwrap();
    assert_eq!(
        draft.to_send(),
        overrides(json!({"resources": [{"kind": "issue",
        "fields": [{"key": "team", "label": "Team", "type": "text", "role": "assignee"}]}]}))
    );
    let rows = field_rows(&issue_fields(), "issue", &draft, &vocabulary);
    assert_eq!(
        rows.last()
            .map(|r| (r.key.as_str(), r.added, r.role.clone())),
        Some(("team", true, RoleCell::Given("assignee".into())))
    );
    draft.remove(&EntryId::Field {
        kind: "issue".into(),
        key: "team".into(),
    });
    assert!(!draft.changed());
}

#[test]
fn a_field_just_added_is_a_field_shown_and_the_next_add_sees_it() {
    let vocabulary = host_vocabulary();
    let mut draft = FieldsDraft::new(VocabularyOverrides::default());
    let shown = field_rows(&issue_fields(), "issue", &draft, &vocabulary);
    let team = json!({"key": "team", "label": "Team", "type": "tags", "role": "labels"});
    draft
        .add_field("issue", &shown, &vocabulary, &team)
        .unwrap();
    let shown = field_rows(&issue_fields(), "issue", &draft, &vocabulary);
    let again = draft
        .add_field("issue", &shown, &vocabulary, &team)
        .unwrap_err();
    assert_eq!(again[0].key, "key");
    assert_eq!(again[0].text, "The resource has a field with this key.");
    let other = draft
        .add_field(
            "issue",
            &shown,
            &vocabulary,
            &json!({"key": "squad", "label": "Squad", "type": "tags", "role": "labels"}),
        )
        .unwrap_err();
    assert_eq!(other[0].key, "role");
    assert_eq!(
        other[0].text, "Another field has this role.",
        "an added field's role is held too"
    );
    assert_eq!(draft.to_send().resources[0].fields.len(), 1);
}

#[test]
fn an_add_with_no_label_or_no_type_is_refused_by_the_draft_itself() {
    let vocabulary = host_vocabulary();
    let mut draft = FieldsDraft::new(VocabularyOverrides::default());
    let shown = field_rows(&issue_fields(), "issue", &draft, &vocabulary);
    let said = |p: &[smithagents_app::form_vm::Problem]| {
        p.iter()
            .map(|p| (p.key.clone(), p.text.clone()))
            .collect::<Vec<_>>()
    };
    let nothing = draft
        .add_field("issue", &shown, &vocabulary, &json!({"key": "team"}))
        .unwrap_err();
    assert_eq!(
        said(&nothing),
        [
            ("label".to_owned(), "Label is required.".to_owned()),
            ("type".to_owned(), "Type is required.".to_owned()),
        ]
    );
    // A label of blanks is no label: the daemon refuses it too.
    let blank = draft
        .add_field(
            "issue",
            &shown,
            &vocabulary,
            &json!({"key": "team", "label": "  ", "type": "text"}),
        )
        .unwrap_err();
    assert_eq!(
        said(&blank),
        [("label".to_owned(), "Label is required.".to_owned())]
    );
    assert!(!draft.changed(), "nothing was added");
    assert!(draft.to_send().resources.is_empty());
}

#[test]
fn a_key_a_stored_entry_holds_for_a_dropped_field_is_taken_too() {
    // The plugin no longer declares `gone`, so no row shows it, but the stored
    // set still holds an entry for it: adding it again would send two.
    let vocabulary = host_vocabulary();
    let mut draft = FieldsDraft::new(overrides(
        json!({"resources": [{"kind": "issue", "fields": [{"key": "gone", "role": "body"}]}]}),
    ));
    let shown = field_rows(&issue_fields(), "issue", &draft, &vocabulary);
    assert!(
        shown.iter().all(|row| row.key != "gone"),
        "no row shows the dropped field"
    );
    let refused = draft
        .add_field(
            "issue",
            &shown,
            &vocabulary,
            &json!({"key": "gone", "label": "Gone", "type": "text"}),
        )
        .unwrap_err();
    assert_eq!(refused[0].key, "key");
    assert_eq!(refused[0].text, "The resource has a field with this key.");
    assert_eq!(draft.draft(), draft.read(), "nothing was added");
}

#[test]
fn the_texts_are_the_plan_s() {
    assert_eq!(fields_title("Issues"), "Fields of Issues");
    assert_eq!(
        fields_context("GitHub"),
        "What you change here is kept by this runtime's daemon for GitHub. Another runtime keeps its own."
    );
    assert_eq!(
        replaces_text("GitHub"),
        "Save replaces every override this runtime's daemon keeps for GitHub with the list above."
    );
    assert_eq!(saved_text("Issues"), "Saved the fields of Issues.");
    assert_eq!(
        not_rebuilt_text(
            "Issues",
            "the overrides are saved, but the stored values could not be rebuilt; the next start rebuilds them"
        ),
        "Saved the fields of Issues. The overrides are saved, but the stored values could not be rebuilt; the next start rebuilds them"
    );
    assert_eq!(values_caption("Status"), "Values of Status");
    assert_eq!(EDIT_FIELDS_LABEL, "Edit fields…");
    assert_eq!(ADD_CAPTION, "Add a field");
    assert_eq!(ADD_BUTTON_LABEL, "Add field");
    assert_eq!(ADDED_MARK, "Added");
    assert_eq!(
        KEY_FORM_TEXT,
        "Use lower-case letters, digits and _, starting with a letter: at most 64."
    );
    assert_eq!(KEY_BUILT_IN_TEXT, "Every record has this field already.");
    assert_eq!(KEY_TAKEN_TEXT, "The resource has a field with this key.");
    assert_eq!(LABEL_LONG_TEXT, "At most 128 characters.");
    assert_eq!(LABEL_REQUIRED_TEXT, "Label is required.");
    assert_eq!(TYPE_REQUIRED_TEXT, "Type is required.");
    assert_eq!(
        ROLE_TYPE_TEXT,
        "A field of this type cannot have this role."
    );
    assert_eq!(ROLE_TAKEN_TEXT, "Another field has this role.");
}

#[test]
fn the_add_form_asks_key_label_type_and_role() {
    let form = add_field_form(&host_vocabulary());
    assert_eq!(
        form.iter()
            .map(|field| (field.key.as_str(), field.label.as_str(), field.required))
            .collect::<Vec<_>>(),
        [
            (ADD_KEY, "Key", true),
            (ADD_LABEL, "Label", true),
            (ADD_TYPE, "Type", true),
            (ADD_ROLE, "Role", false)
        ]
    );
    assert_eq!(
        (ADD_KEY, ADD_LABEL, ADD_TYPE, ADD_ROLE),
        ("key", "label", "type", "role")
    );
    assert_eq!(form[0].kind, FieldKind::Text);
    assert_eq!(form[1].kind, FieldKind::Text);
    let values = |field: &FormField| -> Vec<String> {
        match &field.kind {
            FieldKind::Choice(choices) => choices.iter().map(|c| c.value.clone()).collect(),
            other => panic!("a choice, not {other:?}"),
        }
    };
    assert_eq!(
        values(&form[2]),
        strings(&["text", "number", "bool", "datetime", "enum", "tags", "link"])
    );
    assert_eq!(
        values(&form[3]),
        strings(&[
            "status",
            "health",
            "reference",
            "body",
            "author",
            "assignee",
            "labels",
            "repository",
            "branch",
            "base_branch",
            "worktree",
            "created_at",
            "closed_at",
            "clone_url"
        ]),
        "the daemon's role words, in its order"
    );
}
