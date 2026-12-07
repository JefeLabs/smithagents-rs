use smithagents_core::ids::AgentId;
use smithagents_core::overrides::VocabularyOverrides;
use smithagents_core::plugin::{RecordLinks, RecordLinksQuery};
use smithagents_plugin_protocol as protocol;

const BODY: &str = r#"{"resources":[{"kind":"issue","fields":[{"key":"team","label":"Team","type":"text","role":"assignee"},{"key":"summary","role":"body"}],"values":[{"field":"status","value":"triaged-by-robot","category":"doing","label":"Triaged"}]}]}"#;

#[test]
fn the_overrides_read_and_write_as_the_guide_shows() {
    let o: VocabularyOverrides = serde_json::from_str(BODY).unwrap();
    assert_eq!(o.resources[0].fields[0].ty.as_deref(), Some("text"));
    assert_eq!(o.resources[0].fields[1].label, None);
    assert_eq!(serde_json::to_string(&o).unwrap(), BODY);
    assert!(!o.is_empty());
}

#[test]
fn a_misspelt_member_is_refused() {
    for body in [
        r#"{"resources":[{"kind":"issue","feilds":[]}]}"#,
        r#"{"resources":[{"kind":"issue","fields":[{"key":"a","lable":"A"}]}]}"#,
        r#"{"resource":[]}"#,
        r#"{"resources":[{"kind":"issue","values":[{"field":"s","value":"v","category":"c","labl":"L"}]}]}"#,
    ] {
        assert!(
            serde_json::from_str::<VocabularyOverrides>(body).is_err(),
            "{body}"
        );
    }
}

#[test]
fn an_empty_body_is_no_overrides() {
    for body in [
        r#"{}"#,
        r#"{"resources":[]}"#,
        r#"{"resources":[{"kind":"issue"}]}"#,
    ] {
        assert!(
            serde_json::from_str::<VocabularyOverrides>(body)
                .unwrap()
                .is_empty(),
            "{body}"
        );
    }
}

#[test]
fn the_protocol_reads_every_member() {
    let o: VocabularyOverrides = serde_json::from_str(BODY).unwrap();
    let p = protocol::Overrides::from(&o);
    assert_eq!(p.resources[0].kind, "issue");
    assert_eq!(
        p.resources[0].fields[0],
        protocol::FieldOverride {
            key: "team".into(),
            label: Some("Team".into()),
            ty: Some("text".into()),
            role: Some("assignee".into()),
        }
    );
    assert_eq!(p.resources[0].values[0].field, "status");
    assert_eq!(p.resources[0].values[0].value, "triaged-by-robot");
    assert_eq!(p.resources[0].values[0].category, "doing");
    assert_eq!(p.resources[0].values[0].label.as_deref(), Some("Triaged"));
}

#[test]
fn links_are_ids() {
    let links = RecordLinks {
        agents: vec![AgentId::new()],
        intents: vec![],
    };
    let back: RecordLinks = serde_json::from_value(serde_json::to_value(&links).unwrap()).unwrap();
    assert_eq!(back, links);
    assert_eq!(
        serde_json::to_value(RecordLinksQuery { item: None }).unwrap(),
        serde_json::json!({})
    );
}
