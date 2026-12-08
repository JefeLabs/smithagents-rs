use std::fs;
use std::path::Path;

use sha2::{Digest as _, Sha256};
use smithagents_core::agent::{Agent, ChatMessage, Isolation};
use smithagents_core::daemon::{DaemonVersion, ErrorBody, Health};
use smithagents_core::event::Event;

#[test]
fn wire_schema_hash_matches_checked_in_schema() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let schema_bytes = fs::read(manifest.join("wire-schema.json")).unwrap();
    let digest = Sha256::digest(&schema_bytes);
    let expected: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(smithagents_core::WIRE_SCHEMA_HASH, expected);
    assert_eq!(smithagents_core::WIRE_SCHEMA_HASH.len(), 16);

    let v = DaemonVersion::this_build();
    assert_eq!(
        v.schema_hash.as_deref(),
        Some(smithagents_core::WIRE_SCHEMA_HASH)
    );
    assert_eq!(DaemonVersion::parse_line(&v.line()), Some(v));
}

#[test]
fn golden_wire_fixtures_deserialize_into_core_types() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let golden_text =
        fs::read_to_string(manifest.join("../server/tests/fixtures/wire_golden.json")).unwrap();
    let doc: serde_json::Value = serde_json::from_str(&golden_text).unwrap();

    let agents: Vec<Agent> = serde_json::from_value(doc["agents"].clone()).unwrap();
    assert_eq!(agents.len(), 8);
    let containers: Vec<&Agent> = agents
        .iter()
        .filter(|a| a.isolation == Isolation::Container)
        .collect();
    assert_eq!(containers.len(), 1);
    assert!(agents
        .iter()
        .filter(|a| a.isolation != Isolation::Container)
        .all(|a| a.isolation == Isolation::Worktree));
    let delivery = containers[0].delivery.as_ref().unwrap();
    assert!(delivery.commit.len() == 40 && delivery.commit.bytes().all(|b| b.is_ascii_hexdigit()));
    assert!(agents
        .iter()
        .filter(|a| a.isolation != Isolation::Container)
        .all(|a| a.delivery.is_none()));
    for agent in doc["agents"].as_array().unwrap() {
        assert!(
            agent.get("isolation").is_some()
                && agent.get("delivery").is_some()
                && agent.get("sandbox").is_some(),
            "{agent}"
        );
    }
    // Exactly one golden agent is sandboxed, and its sandbox reads back.
    let sandboxed: Vec<&Agent> = agents.iter().filter(|a| a.sandbox.is_some()).collect();
    assert_eq!(sandboxed.len(), 1);
    assert_eq!(
        sandboxed[0].sandbox,
        Some(smithagents_core::sandbox::AgentSandbox {
            provider: smithagents_core::sandbox::SandboxKind::StrandsBox,
            policy: Some(smithagents_core::sandbox::BoxPolicy::Scoped),
        })
    );

    let messages: Vec<ChatMessage> = serde_json::from_value(doc["messages"].clone()).unwrap();
    assert_eq!(messages.len(), 3);

    let events: Vec<Event> = serde_json::from_value(doc["events"].clone()).unwrap();
    assert_eq!(events.len(), 4);

    let err: ErrorBody = serde_json::from_value(doc["error"].clone()).unwrap();
    assert_eq!(err.error, "not_found");

    let health: Health = serde_json::from_value(doc["health"].clone()).unwrap();
    assert_eq!(
        health.schema_hash.as_deref(),
        Some(smithagents_core::WIRE_SCHEMA_HASH)
    );
}
