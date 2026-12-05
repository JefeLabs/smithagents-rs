//! A command's standard output read as one checked page, and a sentence for
//! each way it fails that quotes nothing the command printed.

use smithagents_plugin_protocol::*;

const OK: &str = r#"{"upserts":[{"id":"e1","title":"checkout","url":null,"updated_at":"2026-12-01T10:00:00Z","version":"v1","fields":{"area":"checkout"}}],"deletes":["e0"],"next_cursor":"p2","done":false,"snapshot_complete":false}"#;

/// A page with these upserts (each already JSON), no deletes, done.
fn page_of(upserts: &[String]) -> Vec<u8> {
    format!(
        r#"{{"upserts":[{}],"deletes":[],"done":true,"snapshot_complete":false}}"#,
        upserts.join(",")
    )
    .into_bytes()
}

fn item(id: &str, title: &str, url: &str, fields: &str) -> String {
    format!(
        r#"{{"id":"{id}","title":"{title}","url":{url},"updated_at":null,"version":null,"fields":{fields}}}"#
    )
}

#[test]
fn a_page_is_read_as_the_contract_shapes_it() {
    let page = SyncPage::from_command_output(OK.as_bytes()).unwrap();
    assert_eq!(
        (
            page.upserts.len(),
            page.deletes.as_slice(),
            page.next_cursor.as_deref(),
            page.done
        ),
        (1, &["e0".to_string()][..], Some("p2"), false)
    );
    // `next_cursor` may be left out; `null` is none.
    let no_cursor = OK.replace(r#""next_cursor":"p2","#, "");
    assert_eq!(
        SyncPage::from_command_output(no_cursor.as_bytes())
            .unwrap()
            .next_cursor,
        None
    );
    let null_cursor = OK.replace(r#""next_cursor":"p2""#, r#""next_cursor":null"#);
    assert_eq!(
        SyncPage::from_command_output(null_cursor.as_bytes())
            .unwrap()
            .next_cursor,
        None
    );
}

#[test]
fn every_way_a_page_can_be_wrong_has_a_sentence_that_quotes_nothing_it_printed() {
    let secret = "s3cret-page-text";
    let cases: Vec<(Vec<u8>, PageError)> = vec![
        (b"".to_vec(), PageError::Empty),
        (b" \n\t".to_vec(), PageError::Empty),
        (vec![b'x'; MAX_PAGE_BYTES + 1], PageError::TooLarge),
        (vec![0xff, 0xfe], PageError::NotText),
        (
            format!("{secret} not json").into_bytes(),
            PageError::NotJson { line: 1, column: 1 },
        ),
        (b"[]".to_vec(), PageError::Shape),
        // A record that is not an object.
        (
            OK.replace(
                r#""upserts":[{"id":"e1","title":"checkout","url":null,"updated_at":"2026-12-01T10:00:00Z","version":"v1","fields":{"area":"checkout"}}]"#,
                r#""upserts":[7]"#,
            )
            .into_bytes(),
            PageError::Shape,
        ),
        // A misspelt member of a record, which would be dropped unseen.
        (
            OK.replace("\"updated_at\"", "\"updatedAt\"").into_bytes(),
            PageError::Shape,
        ),
        (
            OK.replace("\"url\"", "\"link\"").into_bytes(),
            PageError::Shape,
        ),
        (
            OK.replace("\"done\":false", "\"done\":\"no\"").into_bytes(),
            PageError::Shape,
        ),
        // A member missing.
        (
            OK.replace("\"done\":false,", "").into_bytes(),
            PageError::Shape,
        ),
        (
            OK.replace("\"done\":false", "\"done\":false,\"extra\":1")
                .into_bytes(),
            PageError::Shape,
        ),
        (
            OK.replace(
                "\"version\":\"v1\"",
                &format!("\"version\":\"{}\"", "v".repeat(5000)),
            )
            .into_bytes(),
            PageError::Contract("an item's version is longer than 4 KiB"),
        ),
        (
            OK.replace("\"p2\"", "\"-p2\"").into_bytes(),
            PageError::Cursor,
        ),
        (
            OK.replace("\"p2\"", "\"a\\nb\"").into_bytes(),
            PageError::Cursor,
        ),
        (OK.replace("\"p2\"", "\"\"").into_bytes(), PageError::Cursor),
    ];
    for (bytes, want) in cases {
        let got = SyncPage::from_command_output(&bytes).unwrap_err();
        assert_eq!(got, want);
        assert!(
            !got.to_string().contains(secret) && !got.to_string().contains("e1"),
            "{got}"
        );
    }
}

#[test]
fn each_sentence_is_the_one_the_brief_gives() {
    assert_eq!(PageError::Empty.to_string(), "the command printed no page");
    assert_eq!(
        PageError::TooLarge.to_string(),
        "the command printed more than 5 MiB"
    );
    assert_eq!(
        PageError::NotText.to_string(),
        "the command's output is not UTF-8 text"
    );
    assert_eq!(
        PageError::NotJson { line: 3, column: 9 }.to_string(),
        "the command's output is not JSON (line 3, column 9)"
    );
    assert_eq!(
        PageError::Shape.to_string(),
        "the page is not a JSON object with upserts, deletes, done and snapshot_complete, an optional next_cursor, and no other member, each member and each record of its type"
    );
    assert_eq!(
        PageError::Contract("x").to_string(),
        "the page breaks the contract: x"
    );
    assert_eq!(
        PageError::Cursor.to_string(),
        "the page's next_cursor could not be given back to the command"
    );
}

#[test]
fn a_json_error_gives_its_line_and_column_and_nothing_else() {
    let got = SyncPage::from_command_output(b"{\n  \"upserts\": [,\n}").unwrap_err();
    assert_eq!(
        got,
        PageError::NotJson {
            line: 2,
            column: 15
        }
    );
}

#[test]
fn every_contract_error_a_page_can_meet_has_a_fixed_sentence_naming_no_id_or_count() {
    let long_url = format!("\"https://example.com/{}\"", "u".repeat(5000));
    let many = |n: usize| -> Vec<String> {
        (0..n)
            .map(|i| item(&format!("zq{i}"), "t", "null", "{}"))
            .collect()
    };
    let cases: Vec<(Vec<u8>, &str)> = vec![
        (page_of(&many(501)), "the page has more than 500 upserts"),
        (
            format!(
                r#"{{"upserts":[],"deletes":[{}],"done":true,"snapshot_complete":false}}"#,
                (0..501)
                    .map(|i| format!("\"zq{i}\""))
                    .collect::<Vec<_>>()
                    .join(",")
            )
            .into_bytes(),
            "the page has more than 500 deletes",
        ),
        (
            page_of(&[item(
                "zq9",
                "t",
                "null",
                &format!("{{\"a\":\"{}\"}}", "f".repeat(70_000)),
            )]),
            "an item's fields are larger than 64 KiB",
        ),
        (
            page_of(&[item("zq9", "t", "null", "[]")]),
            "an item's fields is not an object",
        ),
        (
            page_of(&[item("zq9", &"t".repeat(513), "null", "{}")]),
            "an item's title is longer than 512 characters",
        ),
        (
            page_of(&[item("zq9", "t", &long_url, "{}")]),
            "an item's url is longer than 4 KiB",
        ),
        (
            page_of(&[item("zq9", "t", "\"ftp://example.com/x\"", "{}")]),
            "an item's url is not an absolute http or https URL with a host, without spaces or control characters",
        ),
        (
            page_of(&[
                item("zq9", "t", "null", "{}"),
                item("zq9", "t", "null", "{}"),
            ]),
            "an id is repeated in the page",
        ),
        (
            page_of(&[item("", "t", "null", "{}")]),
            "an item has an empty id",
        ),
        (
            page_of(&[item(&"i".repeat(5000), "t", "null", "{}")]),
            "an id is longer than 4 KiB",
        ),
        (
            OK.replace("\"p2\"", &format!("\"{}\"", "c".repeat(5000)))
                .into_bytes(),
            "the next_cursor is longer than 4 KiB",
        ),
    ];
    for (bytes, sentence) in cases {
        let got = SyncPage::from_command_output(&bytes).unwrap_err();
        assert_eq!(got, PageError::Contract(sentence));
        let text = got.to_string();
        assert!(!text.contains("zq") && !text.contains("501"), "{text}");
    }
}

#[test]
fn exactly_5_mib_is_read_and_one_byte_more_is_too_large() {
    let mut bytes = OK.as_bytes().to_vec();
    bytes.resize(MAX_PAGE_BYTES, b' ');
    assert!(SyncPage::from_command_output(&bytes).is_ok());
    bytes.push(b' ');
    assert_eq!(
        SyncPage::from_command_output(&bytes),
        Err(PageError::TooLarge)
    );
}

#[test]
fn a_cursor_is_usable_when_args_for_could_give_it() {
    for ok in ["p2", "a b", "p 2 $HOME", "é", "a-b"] {
        assert!(is_usable_cursor(ok), "{ok:?}");
    }
    for bad in [
        "",
        "-p2",
        "--x",
        "a\nb",
        "a\rb",
        "a\0b",
        "a\u{85}b",
        "a\u{2028}b",
        "a\u{2029}b",
    ] {
        assert!(!is_usable_cursor(bad), "{bad:?}");
    }
}

#[test]
fn a_cursor_is_usable_exactly_when_the_arguments_can_carry_it() {
    let c = Manifest::parse(
        r#"
id = "efforts"
name = "Efforts"
version = "0.1.0"
contract = 1
host = "command"

[[commands]]
name = "work"
label = "Work"

[[resources]]
kind = "effort"
label = "Efforts"
interval_secs = 60

[resources.command]
name = "work"
args = ["sync", ["--cursor", "{cursor}"]]
"#,
    )
    .unwrap()
    .resources()[0]
        .command
        .clone()
        .unwrap();
    // `""` is left out on purpose: `args_for` takes an empty cursor as none
    // and drops its group (it is `Ok`), while `is_usable_cursor("")` is false
    // because a page may not carry an empty `next_cursor` (ruled).
    for cursor in ["p2", "-p2", "a\nb", "a\0b", "a\u{2028}b", " ", "é"] {
        let given = c.args_for(Some(cursor), "{}").is_ok();
        assert_eq!(given, is_usable_cursor(cursor), "{cursor:?}");
    }
}
