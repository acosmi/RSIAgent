//! Test-only controlled repair fixture helper (plan §7.2.3, V106.b/c).
//!
//! No production writer exists for `RepairTemplateV1`, `ResetReceiptV1`, or
//! `ObservedStatus::RepairableFailure` in v1.0 (`no_wired_producer`). Tests that
//! exercise downstream recovery counting, legal action derivation, or projection
//! content consumption seed the read-only §7.2.3 prerequisites explicitly here.
#![allow(dead_code)]

use evo_core::strategy::{
    FailureKind, REPAIR_TEMPLATE_ACTION_KIND, REPAIR_TEMPLATE_SCHEMA, REPAIRABLE_PROVENANCE_SCHEMA,
    RESET_RECEIPT_KIND_REBUILD, RESET_RECEIPT_SCHEMA, RepairTemplateV1,
    RepairableFailureProvenanceV1, ResetReceiptV1, derive_repair_episode_id,
};
use evo_core::{Context, fingerprint, hash};
use evo_storage::Store;
use serde_json::{Value, json};

const WORLD_KIND: &str = "exploration_world_v1";
const NODE_KIND: &str = "exploration_node_v1";
const DISPATCH_KIND: &str = "exploration_dispatch_v1";

pub const FIXTURE_TEMPLATE_ID: &str = "fixture-repair-template-v1";

pub fn storage_id(record_kind: &str, id: &str) -> String {
    format!("e09-{}", fingerprint(&(record_kind, id)).unwrap())
}

pub fn reset_receipt_id(node_id: &str) -> String {
    format!("fixture-reset-receipt-{node_id}")
}

pub fn fixture_repair_template() -> RepairTemplateV1 {
    RepairTemplateV1 {
        schema_version: REPAIR_TEMPLATE_SCHEMA.into(),
        id: FIXTURE_TEMPLATE_ID.into(),
        action_kind: REPAIR_TEMPLATE_ACTION_KIND.into(),
        applicable_failure_kinds: vec![
            FailureKind::Compile,
            FailureKind::Implementation,
            FailureKind::Type,
            FailureKind::OutputShape,
        ],
        instructions: "Controlled test fixture template for recompile_with_diagnostic".into(),
    }
}

pub fn fixture_repair_template_digest() -> String {
    fixture_repair_template().digest().unwrap()
}

pub fn fixture_provenance(locator_label: &str) -> RepairableFailureProvenanceV1 {
    RepairableFailureProvenanceV1 {
        schema_version: REPAIRABLE_PROVENANCE_SCHEMA.into(),
        terminal_class_code: "edit_compile_failed".into(),
        failure_locator_digest: hash(locator_label.as_bytes()),
    }
}

pub fn fixture_episode_id(world_id: &str, context_signature: &str, locator_label: &str) -> String {
    let prov = fixture_provenance(locator_label);
    derive_repair_episode_id(
        world_id,
        context_signature,
        &prov.terminal_class_code,
        &prov.failure_locator_digest,
    )
    .unwrap()
}

pub struct ControlledRepairOptions<'a> {
    pub world_id: &'a str,
    pub node_id: &'a str,
    pub failure_kind: &'a str,
    pub locator_label: &'a str,
    pub environment_reset_flag: bool,
    pub dispatched_repairs: u8,
    pub write_provenance: bool,
    pub write_template: bool,
    pub write_receipt: bool,
}

impl<'a> ControlledRepairOptions<'a> {
    pub fn ready(
        world_id: &'a str,
        node_id: &'a str,
        failure_kind: &'a str,
        locator_label: &'a str,
    ) -> Self {
        Self {
            world_id,
            node_id,
            failure_kind,
            locator_label,
            environment_reset_flag: true,
            dispatched_repairs: 0,
            write_provenance: true,
            write_template: true,
            write_receipt: true,
        }
    }
}

/// Seeds a controlled §7.2.3 repairable failure fixture for `options.node_id`,
/// returning the coordinator-derived `episode_id`.
pub async fn seed_controlled_repair_fixture(
    store: &Store,
    ctx: &Context,
    options: ControlledRepairOptions<'_>,
) -> String {
    let mut session = store.session().await.unwrap();
    let world_env: Value = session
        .need(ctx, "artifact", &storage_id(WORLD_KIND, options.world_id))
        .await
        .unwrap();
    let context_signature = world_env["payload"]["context_signature"]
        .as_str()
        .unwrap()
        .to_owned();
    let environment_digest = world_env["payload"]["environment_digest"]
        .as_str()
        .unwrap()
        .to_owned();
    let dispatch_ids: Vec<String> = world_env["payload"]["dispatch_ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();

    let prov = fixture_provenance(options.locator_label);
    let episode_id = derive_repair_episode_id(
        options.world_id,
        &context_signature,
        &prov.terminal_class_code,
        &prov.failure_locator_digest,
    )
    .unwrap();
    let template = fixture_repair_template();
    let template_digest = template.digest().unwrap();

    if options.write_template {
        session
            .put(ctx, "artifact", &template.id, ctx.actor(), &template)
            .await
            .unwrap();
    }
    if options.write_receipt {
        let receipt = ResetReceiptV1 {
            schema_version: RESET_RECEIPT_SCHEMA.into(),
            id: reset_receipt_id(options.node_id),
            world_id: options.world_id.into(),
            failed_node_id: options.node_id.into(),
            episode_id: episode_id.clone(),
            reset_kind: RESET_RECEIPT_KIND_REBUILD.into(),
            pre_environment_digest: environment_digest.clone(),
            post_environment_digest: environment_digest,
        };
        receipt.validate().unwrap();
        session
            .put(ctx, "artifact", &receipt.id, ctx.actor(), &receipt)
            .await
            .unwrap();
    }

    let node_key = storage_id(NODE_KIND, options.node_id);
    let mut node_env: Value = session.need(ctx, "artifact", &node_key).await.unwrap();
    node_env["payload"]["node"]["status"] = json!({
        "status": "repairable_failure",
        "episode_id": episode_id,
        "failure_kind": options.failure_kind,
        "repair_template_digest": template_digest,
        "environment_reset": options.environment_reset_flag,
        "dispatched_repairs": options.dispatched_repairs,
    });
    if options.write_provenance {
        node_env["payload"]["terminal_class"] = json!({"class": "edit_compile_failed"});
        node_env["payload"]["repair_provenance"] = serde_json::to_value(&prov).unwrap();
    }
    session
        .put(ctx, "artifact", &node_key, ctx.actor(), &node_env)
        .await
        .unwrap();

    if options.write_provenance {
        for dispatch_id in dispatch_ids {
            let dispatch_key = storage_id(DISPATCH_KIND, &dispatch_id);
            let mut fact_env: Value = session.need(ctx, "artifact", &dispatch_key).await.unwrap();
            if fact_env["payload"]["node_id"].as_str() == Some(options.node_id) {
                fact_env["payload"]["terminal_class"] = json!({"class": "edit_compile_failed"});
                fact_env["payload"]["repair_provenance"] = serde_json::to_value(&prov).unwrap();
                session
                    .put(ctx, "artifact", &dispatch_key, ctx.actor(), &fact_env)
                    .await
                    .unwrap();
                break;
            }
        }
    }

    session.commit().await.unwrap();
    episode_id
}
