//! Synthetic, declarative environment material. This fixture writes no Host records.
use evo_core::contract::{HostCapabilities, SystemSnapshotV3, ToolSourceV1};
use evo_core::hash;
use serde_json::{Value, json};

pub fn material() -> (SystemSnapshotV3, HostCapabilities) {
    let source = ToolSourceV1 {
        schema_version: evo_core::contract::TOOL_SOURCE_SCHEMA.into(),
        domain: "mcp_protocol".into(),
        producer_id: "rmcp.ToolRouter.list_all".into(),
        producer_version: "rmcp-3.3.0".into(),
        definitions: serde_json::from_str(include_str!(
            "../fixtures/ag168-actual-mcp-descriptors.json"
        ))
        .unwrap(),
    };
    let snapshot = SystemSnapshotV3 {
        schema_version: evo_core::contract::SYSTEM_SNAPSHOT_SCHEMA_V3.into(),
        profile_id: "profile".into(),
        host_id: "seed-install-host".into(),
        host_version: "1.0.0".into(),
        model_id: "model-v1".into(),
        tools: source.names().unwrap(),
        tool_source: source,
        mandatory_context_digest: hash(b"seed-install-mandatory"),
    };
    let capabilities = HostCapabilities {
        available: Default::default(),
        granted: Default::default(),
    };
    (snapshot, capabilities)
}

pub fn environment() -> Value {
    let (snapshot, capabilities) = material();
    json!({"system_snapshot": snapshot, "host_capabilities": capabilities})
}
