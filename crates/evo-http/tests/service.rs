//! Real loopback HTTP process tests.
use evo_core::contract::{CapabilityLevel, HostCapabilities, SurfaceCoverage, SystemSnapshot};
use evo_core::evidence::Purpose;
use evo_core::replay::*;
use evo_core::strategy::{ActionKindV1, ElasticPolicyV1, ExplorationCapsV1, ObservedStatus};
use evo_core::{Context, Role, hash};
use evo_engine::service::{CompleteHostPrepareConfig, HostPrepareConfig, HostService};
use evo_http::{
    AuthIdentity, AuthRegistry, HttpState, TOOL_ROUTE_PATHS, router, typed_route_tool_source,
};
use evo_storage::Store;
use evo_storage::budget::{
    BudgetCallFence, BudgetCallReservation, BudgetStage, RootBudgetAuthorization,
};
use evo_storage::replay::{register_replay_pool, seal_replay_world};
use reqwest::StatusCode;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const AGENT_A_TOKEN: &str = "agent-a-token-0123456789";
const AGENT_B_TOKEN: &str = "agent-b-token-0123456789";
const ADMIN_TOKEN: &str = "admin-token-01234567890";
const HOST_TOKEN: &str = "host-token-0123456789";
const EVALUATOR_TOKEN: &str = "evaluator-token-0123456789";

fn d(label: &str) -> String {
    hash(label.as_bytes())
}

async fn state(auth: AuthRegistry) -> (tempfile::TempDir, HttpState) {
    let dir = tempfile::Builder::new()
        .permissions(<std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o700))
        .tempdir()
        .unwrap();
    {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dir.path().join("http.sqlite3"))
            .unwrap();
    }
    let store = Store::open(&dir.path().canonicalize().unwrap().join("http.sqlite3"))
        .await
        .unwrap();
    let host = Context::new("tenant-a", "gateway-host", Role::Host).unwrap();
    let admin = Context::new("tenant-a", "admin", Role::Admin).unwrap();
    let source = evo_core::contract::ReviewedHostSourceEnvelopeV1 {
        schema_version: "rsia.host_source_envelope.v1".into(),
        source_kind: "reviewed_fixture".into(),
        source_schema: "rsia.host_reviewed_declarations.v1".into(),
        extractor_version: "rsia.host_reviewed_declarations.extractor.v1".into(),
        original_utf8: r#"{"schema_version":"rsia.host_reviewed_declarations.v1","host":"reference-host","host_version":"1.0.0","declarations":[{"name":"model","value_type":"string","enum_values":[],"default":{"kind":"value","value":"disabled"}}]}"#.into(),
    };
    let raw = serde_json::to_string(&source).unwrap();
    evo_engine::hosts::register_reviewed_host_surface_json(
        &admin,
        &store,
        "reference-surface",
        &raw,
        evo_core::contract::HostSurfaceRegistrationV2 {
            adapter_version: "1.0.0".into(),
            retired: vec![],
            classifications: vec![evo_core::contract::HostSurfaceClassificationV2 {
                name: "model".into(),
                coverage: SurfaceCoverage::RuntimeOwned,
                mapped_field: None,
                consumer: None,
                reason: "ToolOnly protocol fixture has no native model slot".into(),
                renamed_from: None,
                test_ref: None,
                capability: None,
            }],
        },
        None,
    )
    .await
    .unwrap();
    let prepare_config = HostPrepareConfig {
        profile_id: "profile-a".into(),
        system_snapshot: SystemSnapshot {
            schema_version: "rsia.system_snapshot.v2".into(),
            profile_id: "profile-a".into(),
            host_id: "reference-host".into(),
            host_version: "1.0.0".into(),
            model_id: "disabled".into(),
            tools: vec![],
            mandatory_context_digest: d("mandatory"),
        },
        host_surface_id: "reference-surface".into(),
        host_capabilities: HostCapabilities {
            available: BTreeSet::new(),
            granted: BTreeSet::new(),
        },
        evolution_enabled: true,
        capability_level: CapabilityLevel::ToolOnly,
    };
    let prepare_config = CompleteHostPrepareConfig::from_producer(
        &prepare_config,
        typed_route_tool_source().unwrap(),
    )
    .unwrap();
    let service = HostService::new(store, host).unwrap();
    let management = evo_engine::dispatch::ManagementDispatcher::new(
        service.store().clone(),
        auth.management_contexts().unwrap(),
    )
    .unwrap();
    (
        dir,
        HttpState {
            service,
            prepare_config,
            auth,
            management,
        },
    )
}

fn registry() -> AuthRegistry {
    AuthRegistry::from_plaintext(vec![
        (
            AGENT_A_TOKEN.into(),
            AuthIdentity::new("tenant-a", "agent-a", Role::Agent).unwrap(),
        ),
        (
            AGENT_B_TOKEN.into(),
            AuthIdentity::new("tenant-a", "agent-b", Role::Agent).unwrap(),
        ),
        (
            ADMIN_TOKEN.into(),
            AuthIdentity::new("tenant-a", "admin", Role::Admin).unwrap(),
        ),
        (
            HOST_TOKEN.into(),
            AuthIdentity::new("tenant-a", "gateway-host", Role::Host).unwrap(),
        ),
        (
            EVALUATOR_TOKEN.into(),
            AuthIdentity::new("tenant-a", "evaluator", Role::Evaluator).unwrap(),
        ),
    ])
    .unwrap()
}

async fn spawn(state: HttpState) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        axum::serve(listener, router(state)).await.unwrap();
    });
    (format!("http://{address}"), task)
}

async fn post(
    client: &reqwest::Client,
    base: &str,
    path: &str,
    token: Option<&str>,
    body: Value,
) -> reqwest::Response {
    let mut request = client.post(format!("{base}{path}")).json(&body);
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    request.send().await.unwrap()
}

async fn raw_post(
    client: &reqwest::Client,
    base: &str,
    path: &str,
    token: &str,
    body: &str,
) -> reqwest::Response {
    client
        .post(format!("{base}{path}"))
        .bearer_auth(token)
        .header("content-type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .unwrap()
}

async fn wait_job(client: &reqwest::Client, base: &str, token: &str, job_id: &str) -> Value {
    for _ in 0..100 {
        let response = client
            .get(format!("{base}/v1/manage/jobs/{job_id}"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        let job: Value = response.json().await.unwrap();
        if matches!(
            job["state"].as_str(),
            Some("succeeded" | "failed" | "cancelled" | "blocked")
        ) {
            return job;
        }
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    panic!("management job did not finish");
}

async fn backup_state() -> (tempfile::TempDir, HttpState) {
    let (directory, state) = state(registry()).await;
    let admin = Context::new("tenant-a", "admin", Role::Admin).unwrap();
    let mut session = state.service.store().session().await.unwrap();
    session
        .bump_watermark(&admin, &d("backup-initial-watermark"))
        .await
        .unwrap();
    session.commit().await.unwrap();
    (directory, state)
}

#[tokio::test]
async fn backup_create_admin_auth_and_strict_relative_name() {
    let (directory, state) = backup_state().await;
    let (base, task) = spawn(state).await;
    let client = reqwest::Client::new();
    let valid = json!({"schema_version":"rsia.management.backup_create.v1","request_key":"backup-http","relative_name":"authorized"});
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/backup.create",
            None,
            valid.clone()
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );
    for name in ["../escape", "/absolute", "a/b", "a.b", "", "é"] {
        let mut invalid = valid.clone();
        invalid["relative_name"] = json!(name);
        assert_eq!(
            post(
                &client,
                &base,
                "/v1/manage/backup.create",
                Some(ADMIN_TOKEN),
                invalid
            )
            .await
            .status(),
            StatusCode::BAD_REQUEST,
            "name={name}"
        );
    }
    let mut extra = valid.clone();
    extra["destination"] = json!("/arbitrary");
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/backup.create",
            Some(ADMIN_TOKEN),
            extra
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let duplicate = r#"{"schema_version":"rsia.management.backup_create.v1","request_key":"duplicate","relative_name":"first","relative_name":"last"}"#;
    assert_eq!(
        raw_post(
            &client,
            &base,
            "/v1/manage/backup.create",
            ADMIN_TOKEN,
            duplicate
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert!(!directory.path().join("backups").exists());
    let response = post(
        &client,
        &base,
        "/v1/manage/backup.create",
        Some(ADMIN_TOKEN),
        valid,
    )
    .await;
    assert!(response.status().is_success());
    let accepted: Value = response.json().await.unwrap();
    let completed = wait_job(
        &client,
        &base,
        ADMIN_TOKEN,
        accepted["id"].as_str().unwrap(),
    )
    .await;
    assert_eq!(completed["state"], "succeeded", "{completed}");
    assert_eq!(completed["job_schema_version"], "rsia.management_job.v2");
    assert_eq!(completed["backup"]["phase"], "published");
    assert!(
        directory
            .path()
            .join("backups/authorized/rsia.sqlite3")
            .is_file()
    );
    task.abort();
}

#[tokio::test]
async fn backup_evaluator_is_refused_before_payload_or_path_observation() {
    let (directory, state) = backup_state().await;
    let store = state.service.store().clone();
    let admin = Context::new("tenant-a", "admin", Role::Admin).unwrap();
    let before = store.verify_audit(&admin).await.unwrap();
    let (base, task) = spawn(state).await;
    let client = reqwest::Client::new();
    for body in [
        "not JSON",
        r#"{"schema_version":0,"role":"admin","relative_name":"../escape"}"#,
        r#"{"schema_version":"rsia.management.backup_create.v1","request_key":"refused","relative_name":"exists"}"#,
        r#"{"relative_name":"first","relative_name":"last"}"#,
    ] {
        let response = raw_post(
            &client,
            &base,
            "/v1/manage/backup.create",
            EVALUATOR_TOKEN,
            body,
        )
        .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "body={body}");
        let value: Value = response.json().await.unwrap();
        assert_eq!(value["error"]["code"], "forbidden");
    }
    assert!(!directory.path().join("backups").exists());
    assert_eq!(store.verify_audit(&admin).await.unwrap(), before);
    let mut session = store.session().await.unwrap();
    assert!(
        session
            .object_rows_page(&admin, "job", None)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        session
            .object_rows_page(&admin, "artifact", None)
            .await
            .unwrap()
            .iter()
            .all(|row| !row.id.starts_with("management-input-"))
    );
    session.commit().await.unwrap();
    task.abort();
    store.close().await;
}

#[tokio::test]
async fn backup_status_cancel_preserve_committed_backup_refs() {
    let (directory, state) = backup_state().await;
    let (base, task) = spawn(state).await;
    let client = reqwest::Client::new();
    let request = json!({"schema_version":"rsia.management.backup_create.v1","request_key":"cancel-backup","relative_name":"committed"});
    let accepted: Value = post(
        &client,
        &base,
        "/v1/manage/backup.create",
        Some(ADMIN_TOKEN),
        request.clone(),
    )
    .await
    .json()
    .await
    .unwrap();
    let id = accepted["id"].as_str().unwrap();
    let completed = wait_job(&client, &base, ADMIN_TOKEN, id).await;
    assert_eq!(completed["state"], "succeeded", "{completed}");
    let manifest = std::fs::read(
        directory
            .path()
            .join("backups/committed/backup-manifest.json"),
    )
    .unwrap();
    let cancelled: Value = post(
        &client,
        &base,
        &format!("/v1/manage/jobs/{id}/cancel"),
        Some(ADMIN_TOKEN),
        json!({}),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(cancelled["state"], "succeeded");
    assert_eq!(cancelled["result"], completed["result"]);
    assert_eq!(cancelled["cancel_arrival"], "after_side_effect");
    assert_eq!(cancelled["fee_knowledge"]["state"], "known_none");
    assert_eq!(cancelled["pending_fees"], json!([]));
    let repeated: Value = post(
        &client,
        &base,
        "/v1/manage/backup.create",
        Some(ADMIN_TOKEN),
        request,
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(repeated["id"], completed["id"]);
    assert_eq!(repeated["result"], completed["result"]);
    assert_eq!(
        std::fs::read_dir(directory.path().join("backups"))
            .unwrap()
            .count(),
        1
    );
    assert_eq!(
        std::fs::read(
            directory
                .path()
                .join("backups/committed/backup-manifest.json")
        )
        .unwrap(),
        manifest
    );
    let public = serde_json::to_string(&cancelled).unwrap();
    assert!(
        !public.contains("snapshot_lease_token")
            && !public.contains("temporary_name")
            && !public.contains(directory.path().to_str().unwrap())
    );
    task.abort();
}

#[tokio::test]
async fn real_http_process_enforces_auth_identity_and_idempotency() {
    let (_dir, state) = state(registry()).await;
    let (base, task) = spawn(state).await;
    let client = reqwest::Client::new();
    let prepare = json!({"request_key":"prepare-1","goal":"locate config","capabilities":[]});

    assert_eq!(
        post(&client, &base, "/v1/tools/prepare", None, prepare.clone())
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/tools/prepare",
            Some("wrong-token-0123456789"),
            prepare.clone()
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );
    let injected_header = client
        .post(format!("{base}/v1/tools/prepare"))
        .bearer_auth(AGENT_A_TOKEN)
        .header("x-role", "admin")
        .json(&prepare)
        .send()
        .await
        .unwrap();
    assert_eq!(injected_header.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/tools/prepare",
            Some(AGENT_A_TOKEN),
            json!({"request_key":"p-role","goal":"x","capabilities":[],"role":"admin"})
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let missing_status = post(
        &client,
        &base,
        "/v1/manage/evaluation.status",
        Some(EVALUATOR_TOKEN),
        json!({"schema_version":"rsia.management.evaluation_status.v1","request_key":"status-missing","ticket_id":"missing-ticket"}),
    )
    .await;
    assert_eq!(missing_status.status(), StatusCode::OK);
    let missing_status: Value = missing_status.json().await.unwrap();
    let missing_job_id = missing_status["id"].as_str().unwrap();
    let failed = wait_job(&client, &base, EVALUATOR_TOKEN, missing_job_id).await;
    assert_eq!(failed["state"], "failed");
    assert_eq!(failed["error_code"], "not_found");
    let failed_text = serde_json::to_string(&failed).unwrap();
    assert!(!failed_text.contains("missing-ticket"));
    assert!(!failed_text.contains("rsia.management.evaluation_status.v1"));
    let live_missing = client
        .get(format!("{base}/v1/manage/jobs/{missing_job_id}"))
        .bearer_auth(EVALUATOR_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(live_missing.status(), StatusCode::OK);
    let live_missing: Value = live_missing.json().await.unwrap();
    assert_eq!(live_missing["state"], "failed");
    assert_eq!(live_missing["error_code"], "not_found");
    assert_eq!(live_missing["step"], failed["step"]);
    let absent_job = client
        .get(format!("{base}/v1/manage/jobs/job-does-not-exist"))
        .bearer_auth(EVALUATOR_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(absent_job.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/tools/prepare",
            Some(AGENT_A_TOKEN),
            json!({"request_key":"p-extra","goal":"x","capabilities":[],"extra":true})
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );

    assert_eq!(
        raw_post(
            &client,
            &base,
            "/v1/tools/prepare",
            AGENT_A_TOKEN,
            r#"{"request_key":"prepare-1","request_key":"prepare-1","goal":"poison","capabilities":[]}"#,
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        raw_post(
            &client,
            &base,
            "/v1/tools/prepare",
            AGENT_A_TOKEN,
            r#"{"request_key":"identity-dup","goal":"x","capabilities":[],"role":"agent","role":"admin"}"#,
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        raw_post(
            &client,
            &base,
            "/v1/tools/prepare",
            AGENT_A_TOKEN,
            r#"{"request_key":"identity-dup","goal":"x","capabilities":[],"namespace":"a","namespace":"b"}"#,
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        raw_post(
            &client,
            &base,
            "/v1/host/trace",
            HOST_TOKEN,
            r#"{"schema_version":"rsia.optimization.source.v1","record":{"id":"trace-a","id":"trace-b"}}"#,
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );

    let identity_after_rejections = post(
        &client,
        &base,
        "/v1/tools/prepare",
        Some(AGENT_A_TOKEN),
        json!({"request_key":"identity-dup","goal":"x","capabilities":[]}),
    )
    .await;
    assert_eq!(identity_after_rejections.status(), StatusCode::OK);

    let response = post(
        &client,
        &base,
        "/v1/tools/prepare",
        Some(AGENT_A_TOKEN),
        prepare.clone(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let prepared: Value = response.json().await.unwrap();
    assert_eq!(prepared["skills"], json!([]));
    let run_id = prepared["run"]["id"].as_str().unwrap();

    assert_eq!(
        post(
            &client,
            &base,
            "/v1/tools/prepare",
            Some(AGENT_A_TOKEN),
            json!({"request_key":"prepare-1","goal":"different","capabilities":[]})
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/tools/inspect",
            Some(AGENT_B_TOKEN),
            json!({"kind":"run","id":run_id})
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    for trace_id in ["trace-a", "trace-b"] {
        assert_eq!(
            post(
                &client,
                &base,
                "/v1/tools/inspect",
                Some(HOST_TOKEN),
                json!({"kind":"run","id":trace_id})
            )
            .await
            .status(),
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/evaluation.start",
            Some(ADMIN_TOKEN),
            json!({})
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let blocked = post(
        &client,
        &base,
        "/v1/manage/meta.start",
        Some(ADMIN_TOKEN),
        json!({"schema_version":"rsia.management.meta_start.v1","request_key":"blocked-1"}),
    )
    .await;
    assert_eq!(blocked.status(), StatusCode::OK);
    let blocked: Value = blocked.json().await.unwrap();
    let blocked = wait_job(&client, &base, ADMIN_TOKEN, blocked["id"].as_str().unwrap()).await;
    assert_eq!(blocked["state"], "blocked");
    let job_id = blocked["id"].as_str().unwrap();
    let status = client
        .get(format!("{base}/v1/manage/jobs/{job_id}"))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(status.status(), StatusCode::OK);
    let cancel = post(
        &client,
        &base,
        &format!("/v1/manage/jobs/{job_id}/cancel"),
        Some(ADMIN_TOKEN),
        json!({}),
    )
    .await;
    assert_eq!(cancel.status(), StatusCode::OK);
    assert_eq!(cancel.json::<Value>().await.unwrap()["state"], "blocked");
    task.abort();
}

#[tokio::test]
async fn no_auth_registry_refuses_sensitive_routes() {
    let (_dir, state) = state(AuthRegistry::default()).await;
    let (base, task) = spawn(state).await;
    let response = post(
        &reqwest::Client::new(),
        &base,
        "/v1/tools/prepare",
        Some(AGENT_A_TOKEN),
        json!({"request_key":"prepare-1","goal":"x","capabilities":[]}),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    task.abort();
}

fn action(seq: u32, parent: &str, branch: u32, kind: ActionKindV1) -> ReplayActionSpecV1 {
    ReplayActionSpecV1 {
        record_seq: seq,
        generation_signature: d("generation-v1"),
        parent_context_signature: parent.into(),
        branch_seq: branch,
        target_depth: if matches!(kind, ActionKindV1::Widen { .. }) {
            1
        } else {
            2
        },
        action_kind: kind,
        estimated_cost_upper_micros: Some(10),
        writes_shared_workspace: false,
    }
}

fn transition(
    seq: u32,
    id: &str,
    parent: &str,
    next: &str,
    kind: ActionKindV1,
    outcome: ReplayTransitionOutcome,
) -> ReplayTransitionV2 {
    ReplayTransitionV2 {
        record_id: id.into(),
        record_seq: seq,
        generation_signature: d("generation-v1"),
        parent_context_signature: parent.into(),
        action_kind: kind,
        next_context_signature: next.into(),
        outcome,
        actual_usage: HistoricalUsage {
            input_tokens: 1,
            output_tokens: 1,
            cost_micros: Some(1),
            latency_millis: Some(1),
        },
        source_ids: vec![format!("source-{seq}")],
        observation_source_id: format!("source-{seq}"),
    }
}

fn valid(q: u32) -> ReplayTransitionOutcome {
    ReplayTransitionOutcome::Observed {
        status: ObservedStatus::Valid { quality_micros: q },
    }
}

fn refresh_evidence_digests(world: &mut ReplayWorldV2) {
    let digest = replay_baseline_observation_digest(&world.manifest).unwrap();
    let source_id = world.manifest.baseline_observation_source_id.clone();
    world
        .manifest
        .source_closure
        .iter_mut()
        .find(|source| source.source_id == source_id)
        .unwrap()
        .content_digest = digest;
    let observation_digests: Vec<_> = world
        .transitions
        .iter()
        .map(|transition| {
            (
                transition.observation_source_id.clone(),
                replay_observation_digest(&world.manifest, transition).unwrap(),
            )
        })
        .collect();
    for (source_id, digest) in observation_digests {
        world
            .manifest
            .source_closure
            .iter_mut()
            .find(|source| source.source_id == source_id)
            .unwrap()
            .content_digest = digest;
    }
}

fn sample_world() -> ReplayWorldV2 {
    let actions = vec![
        action(1, &d("baseline"), 1, ActionKindV1::Widen { root_slot: 1 }),
        action(
            2,
            &d("ctx-1"),
            1,
            ActionKindV1::Deepen { parent_node_seq: 1 },
        ),
    ];
    let transitions = vec![
        transition(
            1,
            "opaque-root",
            &d("baseline"),
            &d("ctx-1"),
            ActionKindV1::Widen { root_slot: 1 },
            valid(400_000),
        ),
        transition(
            2,
            "opaque-child",
            &d("ctx-1"),
            &d("ctx-2"),
            ActionKindV1::Deepen { parent_node_seq: 1 },
            valid(800_000),
        ),
    ];
    let mut world = ReplayWorldV2 {
        schema_version: REPLAY_WORLD_SCHEMA.into(),
        manifest: ReplayWorldManifestV2 {
            schema_version: REPLAY_MANIFEST_SCHEMA.into(),
            world_id: "world-1".into(),
            cluster_id: "cluster-1".into(),
            partition: WorldPartition::Select,
            purpose: Purpose::Development,
            generation_signature: d("generation-v1"),
            world_context_signature: d("world-context"),
            baseline_context_signature: d("baseline"),
            approved_parent_digest: d("approved-parent"),
            model_digest: d("model"),
            tools_digest: d("tools"),
            scorer_digest: d("scorer"),
            guidance_digest: d("guidance"),
            repair_template_digest: d("repair"),
            input_order_digest: d("order"),
            initial_baseline_quality_micros: 100_000,
            baseline_observation_source_id: "baseline-source-1".into(),
            source_closure: vec![
                ReplaySourceRef {
                    source_id: "source-1".into(),
                    content_digest: String::new(),
                },
                ReplaySourceRef {
                    source_id: "source-2".into(),
                    content_digest: String::new(),
                },
                ReplaySourceRef {
                    source_id: "baseline-source-1".into(),
                    content_digest: d("pending-baseline"),
                },
            ],
            revoke_watermark: 1,
            prefix_coverage: vec![
                PrefixCoverageV1 {
                    context_signature: d("baseline"),
                    exhausted: false,
                },
                PrefixCoverageV1 {
                    context_signature: d("ctx-1"),
                    exhausted: false,
                },
                PrefixCoverageV1 {
                    context_signature: d("ctx-2"),
                    exhausted: true,
                },
            ],
            action_catalog: actions,
        },
        transitions,
        sealed_digest: None,
    };
    refresh_evidence_digests(&mut world);
    world.seal().unwrap();
    world
}

fn sample_profile(pool_digest: String) -> ReplaySimulationProfile {
    ReplaySimulationProfile {
        simulation_version: SIMULATION_VERSION.into(),
        objective: ReplayObjective::ParetoAttainmentV2,
        w_sim: 1,
        probe_budget: 2,
        horizon: 2,
        lambda_work_micros: DEFAULT_LAMBDA_MICROS,
        lambda_round_micros: DEFAULT_LAMBDA_MICROS,
        fixed_seed: 9,
        global_recovery_dispatch_limit: 1,
        pool_digest,
        purpose: Purpose::Development,
        target_runtime_profile: "simulation-only".into(),
    }
}

async fn setup_sealed_pool(ctx: &Context, store: &Store) -> ReplayPoolManifestV1 {
    let mut persisted = sample_world();
    persisted.sealed_digest = None;
    persisted.manifest.revoke_watermark = 1;
    persisted.seal().unwrap();

    let mut train = persisted.clone();
    train.sealed_digest = None;
    train.manifest.world_id = "world-train".into();
    train.manifest.cluster_id = "cluster-train".into();
    train.manifest.partition = WorldPartition::Train;
    train.manifest.baseline_observation_source_id = "baseline-source-train".into();
    train.manifest.source_closure[2].source_id = "baseline-source-train".into();
    for (index, transition) in train.transitions.iter_mut().enumerate() {
        let source_id = format!("train-source-{}", index + 1);
        transition.source_ids = vec![source_id.clone()];
        transition.observation_source_id = source_id.clone();
        train.manifest.source_closure[index].source_id = source_id;
    }
    refresh_evidence_digests(&mut train);
    train.seal().unwrap();

    let mut session = store.session().await.unwrap();
    for replay_world in [&persisted, &train] {
        for source in &replay_world.manifest.source_closure {
            let body = if source.source_id == replay_world.manifest.baseline_observation_source_id {
                replay_baseline_observation_bytes(&replay_world.manifest).unwrap()
            } else {
                let transition = replay_world
                    .transitions
                    .iter()
                    .find(|transition| transition.observation_source_id == source.source_id)
                    .unwrap();
                replay_observation_bytes(&replay_world.manifest, transition).unwrap()
            };
            let excerpt = String::from_utf8(body.clone()).unwrap();
            session
                .put(
                    ctx,
                    "run",
                    &source.source_id,
                    "host",
                    &json!({
                        "schema_version":"rsia.optimization.source.v1",
                        "record":{"id":source.source_id,"body":body.clone(),"parent_family":format!("family-{}",source.source_id),"task_origin":"trusted_run","execution_attestation":"trusted_host","purpose":"development"},
                        "trace":{"run_id":source.source_id,"parent_family":format!("family-{}",source.source_id),"source_digest":source.content_digest,"purpose":"development","outcome":"success","diagnosis":null,"excerpt":excerpt,"seed":1},
                        "excerpt_start":0,"excerpt_end":body.len()
                    }),
                )
                .await
                .unwrap();
        }
    }
    session.bump_watermark(ctx, &d("watermark")).await.unwrap();
    session.commit().await.unwrap();

    seal_replay_world(ctx, store, &persisted).await.unwrap();
    seal_replay_world(ctx, store, &train).await.unwrap();
    register_replay_pool(
        ctx,
        store,
        &[
            persisted.manifest.world_id.clone(),
            train.manifest.world_id.clone(),
        ],
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn authenticated_async_replay_flow_and_role_rejection() {
    let (_dir, state) = state(registry()).await;
    let store = state.service.store().clone();
    let admin = Context::new("tenant-a", "admin", Role::Admin).unwrap();
    let pool = setup_sealed_pool(&admin, &store).await;
    let (base, task) = spawn(state).await;
    let client = reqwest::Client::new();

    let profile = sample_profile(pool.pool_digest.clone());
    let payload = json!({
        "schema_version": "rsia.management.replay_run.v1",
        "request_key": "http-replay-k1",
        "pool_digest": pool.pool_digest,
        "partition": "select",
        "policy": ElasticPolicyV1::default(),
        "profile": profile,
        "caps": ExplorationCapsV1::online(),
    });

    // 1. Unauthenticated -> 401 Unauthorized
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/replay.run",
            None,
            payload.clone()
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );

    // 2. Role rejection: Agent -> 403 Forbidden
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/replay.run",
            Some(AGENT_A_TOKEN),
            payload.clone()
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );

    // 3. Role rejection: Evaluator -> 403 Forbidden
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/replay.run",
            Some(EVALUATOR_TOKEN),
            payload.clone()
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );

    // 4. Authenticated Admin -> 200 OK, queued job
    let response = post(
        &client,
        &base,
        "/v1/manage/replay.run",
        Some(ADMIN_TOKEN),
        payload.clone(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let queued: Value = response.json().await.unwrap();
    assert_eq!(queued["state"], "queued");
    let job_id = queued["id"].as_str().unwrap();

    // 5. Wait for terminal state -> succeeded with ReplayStored
    let terminal = wait_job(&client, &base, ADMIN_TOKEN, job_id).await;
    assert_eq!(terminal["state"], "succeeded");
    assert_eq!(terminal["step"], "replay_stored");

    // 6. GET job status via HTTP returns verified result
    let status_res = client
        .get(format!("{base}/v1/manage/jobs/{job_id}"))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(status_res.status(), StatusCode::OK);
    let status: Value = status_res.json().await.unwrap();
    assert_eq!(status["state"], "succeeded");
    assert_eq!(status["result"]["result"], "replay_stored");
    assert_eq!(status["result"]["pool_digest"], pool.pool_digest);
    assert!(status["result"]["report_id"].as_str().is_some());
    assert_eq!(
        status["replay_read_view"]["record"]["state"],
        "current_verified"
    );
    assert_eq!(status["replay_read_view"]["source_legacy"], false);
    assert_eq!(
        status["replay_read_view"]["raw_payload"]["report_id"],
        status["result"]["report_id"]
    );
    assert_eq!(
        status["replay_read_view"]["raw_payload"]["replay_engine_version"],
        NEXT_REPLAY_ENGINE_VERSION_V3
    );
    assert_eq!(
        status["replay_read_view"]["raw_payload"]["schema_version"],
        STORED_REPLAY_REPORT_SCHEMA_V2
    );

    // 7. Non-management role cannot access management job endpoint (403 Forbidden)
    assert_eq!(
        client
            .get(format!("{base}/v1/manage/jobs/{job_id}"))
            .bearer_auth(AGENT_A_TOKEN)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );

    // 8. Management role that does not own the job gets 404 NotFound
    assert_eq!(
        client
            .get(format!("{base}/v1/manage/jobs/{job_id}"))
            .bearer_auth(EVALUATOR_TOKEN)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );

    task.abort();
}

// ---------------------------------------------------------------------------
// curriculum.step through the real listener (E07 management adapter).
// Fixtures replicate crates/evo-engine/tests/curriculum_v41.rs inline.
// ---------------------------------------------------------------------------

const CURRICULUM_PROFILE_ID: &str = "pure_function_test_proposal.v1";
const CURRICULUM_STATE_ID: &str = "learner-state";

async fn setup_curriculum(admin: &Context, store: &Store) {
    use evo_core::curriculum::{CurriculumControlProfileV1, LearnerStateV2};
    use evo_core::evaluation::DataUse;
    use evo_engine::curriculum::{
        CurriculumSourceArtifactV1, CurriculumSourceKindV1, PersistentCurriculumCoordinator,
    };
    use evo_engine::curriculum_profiles::{
        RegisteredPureFunctionProfileV1, registered_profile_source_bodies,
    };
    let source =
        |id: &str, source_kind, subject_digest: String, body: Value| CurriculumSourceArtifactV1 {
            schema_version: CurriculumSourceArtifactV1::SCHEMA.into(),
            id: id.into(),
            source_kind,
            data_use: DataUse::Development,
            subject_digest,
            body_digest: evo_core::fingerprint(&body).unwrap(),
            body,
            dependency_ids: vec![],
        };
    let registered = RegisteredPureFunctionProfileV1::clamp_i64();
    let profile = CurriculumControlProfileV1::offline_default(
        CURRICULUM_PROFILE_ID,
        d("task-space"),
        registered.oracle_digest.clone(),
        registered.runner_digest.clone(),
    )
    .unwrap();
    let state = LearnerStateV2 {
        schema_version: LearnerStateV2::SCHEMA.into(),
        id: CURRICULUM_STATE_ID.into(),
        profile_id: CURRICULUM_PROFILE_ID.into(),
        skill_snapshot_digest: d("skill"),
        improver_snapshot_digest: d("improver"),
        environment_digest: d("environment"),
        grader_digest: d("grader"),
        model_tools_digest: d("model-tools"),
        runner_digest: registered.runner_digest.clone(),
        rules_digest: d("rules"),
        source_watermark: 1,
        source_artifact_ids: vec![
            registered.oracle_source_id.clone(),
            registered.runner_source_id.clone(),
            registered.target_source_id.clone(),
            "task-space-source".into(),
        ],
        development_fact_ids: vec![],
        completed_cycles: vec![],
        failure_clusters: vec![],
        coverage_buckets: vec![],
        applied_assets: vec![],
        active_probe_job_id: None,
        last_trigger_window_digest: None,
        cooldown_remaining_cycles: 0,
    };
    let coordinator =
        PersistentCurriculumCoordinator::new(store.clone(), admin.clone(), admin.actor()).unwrap();
    coordinator
        .register_source(source(
            "task-space-source",
            CurriculumSourceKindV1::TaskSpace,
            d("task-space"),
            json!({"buckets":["clamp-boundary"]}),
        ))
        .await
        .unwrap();
    for (id, body) in registered_profile_source_bodies() {
        let kind = if id.contains("target") || id.contains("source") {
            CurriculumSourceKindV1::TargetSpec
        } else if id.contains("oracle") {
            CurriculumSourceKindV1::OracleSpec
        } else {
            CurriculumSourceKindV1::RunnerSpec
        };
        coordinator
            .register_source(source(
                &id,
                kind,
                evo_core::fingerprint(&body).unwrap(),
                body,
            ))
            .await
            .unwrap();
    }
    let mut session = store.session().await.unwrap();
    session
        .bump_watermark(admin, "curriculum-initial-watermark")
        .await
        .unwrap();
    session.commit().await.unwrap();
    coordinator
        .register_profile_and_state(profile, state)
        .await
        .unwrap();
}

#[tokio::test]
async fn authenticated_async_curriculum_step_flow_and_role_rejection() {
    let (_dir, state) = state(registry()).await;
    let store = state.service.store().clone();
    let admin = Context::new("tenant-a", "admin", Role::Admin).unwrap();
    setup_curriculum(&admin, &store).await;
    let (base, task) = spawn(state).await;
    let client = reqwest::Client::new();

    let payload = json!({
        "schema_version": "rsia.management.curriculum_step.v1",
        "request_key": "http-curriculum-k1",
        "profile_id": CURRICULUM_PROFILE_ID,
        "state_id": CURRICULUM_STATE_ID,
        "root_budget_limit_micros": 1_000_000u64,
    });

    // 1. Unauthenticated -> 401 Unauthorized
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/curriculum.step",
            None,
            payload.clone()
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );

    // 2. Role rejection: Agent -> 403 Forbidden
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/curriculum.step",
            Some(AGENT_A_TOKEN),
            payload.clone()
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );

    // 3. Role rejection: Evaluator -> 403 Forbidden
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/curriculum.step",
            Some(EVALUATOR_TOKEN),
            payload.clone()
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );

    // 4. Identity injection in the body is refused by the HTTP layer (403);
    // any other unknown field is refused by the typed request (400).
    let mut injected = payload.clone();
    injected["role"] = json!("admin");
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/curriculum.step",
            Some(ADMIN_TOKEN),
            injected
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let mut unknown = payload.clone();
    unknown["extra_field"] = json!("unexpected");
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/curriculum.step",
            Some(ADMIN_TOKEN),
            unknown
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );

    // 5. Authenticated Admin -> 200 OK, queued job with an immediate id
    let response = post(
        &client,
        &base,
        "/v1/manage/curriculum.step",
        Some(ADMIN_TOKEN),
        payload.clone(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let queued: Value = response.json().await.unwrap();
    assert_eq!(queued["state"], "queued");
    let job_id = queued["id"].as_str().unwrap().to_string();

    // 6. Wait for terminal state -> succeeded with ProbeScheduled
    let terminal = wait_job(&client, &base, ADMIN_TOKEN, &job_id).await;
    assert_eq!(terminal["state"], "succeeded");
    assert_eq!(terminal["step"], "probe_scheduled");
    assert_eq!(terminal["result"]["result"], "probe_scheduled");
    assert_eq!(terminal["result"]["terminal"], "budget_exhausted");
    let probe_job_id = terminal["result"]["probe_job_id"].as_str().unwrap();
    assert!(probe_job_id.starts_with("probe-"));
    assert_eq!(
        terminal["result"]["trigger_digest"].as_str().unwrap().len(),
        64
    );

    // 7. GET job status via HTTP returns the re-verified result
    let status_res = client
        .get(format!("{base}/v1/manage/jobs/{job_id}"))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(status_res.status(), StatusCode::OK);
    let status: Value = status_res.json().await.unwrap();
    assert_eq!(status["state"], "succeeded");
    assert_eq!(status["result"], terminal["result"]);

    // 8. Same request reconnects to the same job (reconnect never re-charges)
    let same = post(
        &client,
        &base,
        "/v1/manage/curriculum.step",
        Some(ADMIN_TOKEN),
        payload.clone(),
    )
    .await;
    assert_eq!(same.status(), StatusCode::OK);
    let same: Value = same.json().await.unwrap();
    assert_eq!(same["id"], job_id);
    assert_eq!(same["state"], "succeeded");

    // 9. Same key, different payload -> 409 Conflict
    let mut different = payload.clone();
    different["root_budget_limit_micros"] = json!(2_000_000u64);
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/curriculum.step",
            Some(ADMIN_TOKEN),
            different
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );

    // 10. Non-management role cannot read the job (403); a management role
    // that does not own it gets 404.
    assert_eq!(
        client
            .get(format!("{base}/v1/manage/jobs/{job_id}"))
            .bearer_auth(AGENT_A_TOKEN)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .get(format!("{base}/v1/manage/jobs/{job_id}"))
            .bearer_auth(EVALUATOR_TOKEN)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );

    // 11. Revocation gate (plan §11.4): bumping the source watermark makes the
    // read side refuse with 409 while the persisted terminal stays succeeded.
    let mut session = store.session().await.unwrap();
    session
        .bump_watermark(&admin, "curriculum-source-revoked")
        .await
        .unwrap();
    session.commit().await.unwrap();
    assert_eq!(
        client
            .get(format!("{base}/v1/manage/jobs/{job_id}"))
            .bearer_auth(ADMIN_TOKEN)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    let mut session = store.session().await.unwrap();
    let persisted: Value = session.need(&admin, "job", &job_id).await.unwrap();
    session.commit().await.unwrap();
    assert_eq!(persisted["state"], "succeeded");
    assert_eq!(persisted["result"], terminal["result"]);

    task.abort();
}

const EXPLORATION_WORLD_ID: &str = "world-http-1";

/// Same world as `exploration_v41::world()`, signed for `source_watermark == 1`.
fn exploration_world() -> evo_engine::exploration::ExplorationWorldV1 {
    use evo_core::strategy::SimulationContext;
    use evo_engine::exploration::{
        ExplorationDependency, ExplorationWorldV1, RootOpportunity, WorldState,
    };
    let parent_skill = d("parent-skill");
    let parent_bundle = d("parent-bundle");
    let environment = d("environment");
    let model = d("model");
    let tools = d("tools");
    let grader = d("grader");
    let rules = d("rules");
    let context_signature = evo_core::fingerprint(&(
        &parent_skill,
        &parent_bundle,
        &environment,
        &model,
        &tools,
        &grader,
        &rules,
        1u64,
    ))
    .unwrap();
    ExplorationWorldV1 {
        schema_version: ExplorationWorldV1::SCHEMA.into(),
        id: EXPLORATION_WORLD_ID.into(),
        approved_parent_digest: d("approved-parent"),
        context_signature,
        parent_skill_digest: parent_skill,
        parent_bundle_digest: parent_bundle,
        environment_digest: environment,
        model_digest: model,
        tools_digest: tools,
        grader_digest: grader,
        rules_digest: rules,
        source_watermark: 1,
        caps: ExplorationCapsV1::online(),
        policy: ElasticPolicyV1::default(),
        simulation: SimulationContext::Online { fixed_seed: 7 },
        root_opportunities: vec![
            RootOpportunity {
                root_slot: 2,
                branch_seq: 2,
                action_seq: 2,
                estimated_cost_upper_micros: 10,
            },
            RootOpportunity {
                root_slot: 1,
                branch_seq: 1,
                action_seq: 1,
                estimated_cost_upper_micros: 10,
            },
        ],
        dependencies: vec![
            ExplorationDependency {
                kind: "run".into(),
                id: "run-failure".into(),
            },
            ExplorationDependency {
                kind: "run".into(),
                id: "run-success".into(),
            },
        ],
        successor_cost_upper_micros: 10,
        initial_baseline_quality_micros: 500_000,
        remaining_root_micros: 1_000,
        remaining_recovery_dispatches: 2,
        state: WorldState::Collecting,
        node_ids: vec![],
        dispatch_ids: vec![],
        history_ids: vec![],
        current_branch_seq: None,
        current_branch_focus_actions: 0,
        decision_round: 0,
        waits: vec![],
    }
}

/// Seeds the trusted source closure like `exploration_v41`: two Host-issued
/// trace authorities, a source selection grant and one watermark bump.
async fn setup_exploration(host: &Context, store: &Store) {
    use evo_core::evidence::{ExecutionAttestation, SourceSelection, TaskOrigin};
    use evo_core::optimization::{
        OptimizationTrace, SkillFailureDiagnosis, SkillFailureKind, TraceOutcome,
    };
    use evo_core::skill_edit::EvidenceRef;
    use evo_engine::evidence::{
        StoredRunRecord, StoredTraceAuthority, store_source_selection, store_trace_authority,
    };
    for (id, family, outcome) in [
        ("run-failure", "family-a", TraceOutcome::TaskFailure),
        ("run-success", "family-b", TraceOutcome::Success),
    ] {
        let trace = OptimizationTrace {
            run_id: id.into(),
            parent_family: family.into(),
            source_digest: d(id),
            purpose: Purpose::Development,
            outcome,
            diagnosis: (outcome == TraceOutcome::TaskFailure).then(|| SkillFailureDiagnosis {
                kind: SkillFailureKind::SkillDefect,
                skill_id: "skill".into(),
                bundle_digest: d("bundle"),
                request_digest: d("request"),
                rule_id: Some("rule".into()),
                support: vec![EvidenceRef {
                    id: id.into(),
                    digest: d(id),
                }],
                counterexamples: vec![],
                reason: "fixture".into(),
            }),
            excerpt: id.into(),
            seed: 1,
        };
        let authority = StoredTraceAuthority {
            schema_version: "rsia.optimization.source.v1".into(),
            record: StoredRunRecord {
                id: id.into(),
                body: id.as_bytes().to_vec(),
                parent_family: family.into(),
                task_origin: TaskOrigin::TrustedRun,
                execution_attestation: ExecutionAttestation::TrustedHost,
                purpose: Purpose::Development,
            },
            trace,
            excerpt_start: 0,
            excerpt_end: id.len(),
        };
        store_trace_authority(store, host, &authority)
            .await
            .unwrap();
    }
    store_source_selection(
        store,
        host,
        &SourceSelection {
            roots: vec![],
            run_ids: vec!["run-failure".into(), "run-success".into()],
            purpose: Purpose::Development,
            allow_model_excerpts: true,
        },
    )
    .await
    .unwrap();
    let mut session = store.session().await.unwrap();
    session.bump_watermark(host, "e09-initial").await.unwrap();
    session.commit().await.unwrap();
}

#[tokio::test]
async fn authenticated_async_exploration_start_flow_and_role_rejection() {
    let (_dir, state) = state(registry()).await;
    let store = state.service.store().clone();
    let host = Context::new("tenant-a", "gateway-host", Role::Host).unwrap();
    let admin = Context::new("tenant-a", "admin", Role::Admin).unwrap();
    setup_exploration(&host, &store).await;
    let (base, task) = spawn(state).await;
    let client = reqwest::Client::new();

    let payload = json!({
        "schema_version": "rsia.management.exploration_start.v1",
        "request_key": "http-exploration-k1",
        "world": serde_json::to_value(exploration_world()).unwrap(),
    });

    // 1. Unauthenticated -> 401 Unauthorized
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/exploration.start",
            None,
            payload.clone()
        )
        .await
        .status(),
        StatusCode::UNAUTHORIZED
    );

    // 2. Role rejection: Agent -> 403 Forbidden
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/exploration.start",
            Some(AGENT_A_TOKEN),
            payload.clone()
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );

    // 3. Role rejection: Evaluator -> 403 Forbidden
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/exploration.start",
            Some(EVALUATOR_TOKEN),
            payload.clone()
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );

    // 4. Identity injection in the body is refused by the HTTP layer (403);
    // any other unknown field, at any nesting level, is refused by the typed
    // request (400).
    let mut injected = payload.clone();
    injected["role"] = json!("admin");
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/exploration.start",
            Some(ADMIN_TOKEN),
            injected
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let mut unknown = payload.clone();
    unknown["extra_field"] = json!("unexpected");
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/exploration.start",
            Some(ADMIN_TOKEN),
            unknown
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let mut unknown_world = payload.clone();
    unknown_world["world"]["extra_field"] = json!("unexpected");
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/exploration.start",
            Some(ADMIN_TOKEN),
            unknown_world
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );

    // 5. Authenticated Admin -> 200 OK, queued job with an immediate id
    let response = post(
        &client,
        &base,
        "/v1/manage/exploration.start",
        Some(ADMIN_TOKEN),
        payload.clone(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let queued: Value = response.json().await.unwrap();
    assert_eq!(queued["state"], "queued");
    let job_id = queued["id"].as_str().unwrap().to_string();

    // 6. Wait for terminal state -> succeeded with ExplorationStarted
    let terminal = wait_job(&client, &base, ADMIN_TOKEN, &job_id).await;
    assert_eq!(terminal["state"], "succeeded");
    assert_eq!(terminal["step"], "exploration_started");
    assert_eq!(terminal["result"]["result"], "exploration_started");
    assert_eq!(terminal["result"]["world_id"], EXPLORATION_WORLD_ID);
    assert_eq!(
        terminal["result"]["context_signature"],
        exploration_world().context_signature
    );
    assert_eq!(
        terminal["result"]["prefix_digest"].as_str().unwrap().len(),
        64
    );
    assert_eq!(
        terminal["result"]["legal_actions_digest"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
    // E14: the wire result carries the digests of the policy and caps the
    // first decision was taken with.
    assert_eq!(
        terminal["result"]["policy_digest"],
        json!(ElasticPolicyV1::default().digest().unwrap())
    );
    assert_eq!(
        terminal["result"]["caps_digest"],
        json!(ExplorationCapsV1::online().digest().unwrap())
    );
    assert_eq!(terminal["result"]["action"]["decision"], "dispatch");
    assert_eq!(terminal["result"]["action"]["action_seqs"], json!([1]));

    // 7. GET job status via HTTP returns the re-verified result
    let status_res = client
        .get(format!("{base}/v1/manage/jobs/{job_id}"))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(status_res.status(), StatusCode::OK);
    let status: Value = status_res.json().await.unwrap();
    assert_eq!(status["state"], "succeeded");
    assert_eq!(status["result"], terminal["result"]);

    // 8. Same request reconnects to the same job (reconnect never re-charges)
    let same = post(
        &client,
        &base,
        "/v1/manage/exploration.start",
        Some(ADMIN_TOKEN),
        payload.clone(),
    )
    .await;
    assert_eq!(same.status(), StatusCode::OK);
    let same: Value = same.json().await.unwrap();
    assert_eq!(same["id"], job_id);
    assert_eq!(same["state"], "succeeded");

    // 9. Same key, different world -> 409 Conflict
    let mut different = payload.clone();
    different["world"]["remaining_root_micros"] = json!(2_000u64);
    assert_eq!(
        post(
            &client,
            &base,
            "/v1/manage/exploration.start",
            Some(ADMIN_TOKEN),
            different
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );

    // 10. Non-management role cannot read the job (403); a management role
    // that does not own it gets 404.
    assert_eq!(
        client
            .get(format!("{base}/v1/manage/jobs/{job_id}"))
            .bearer_auth(AGENT_A_TOKEN)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        client
            .get(format!("{base}/v1/manage/jobs/{job_id}"))
            .bearer_auth(EVALUATOR_TOKEN)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );

    // 11. Revocation gate (V017/V056): bumping the source watermark makes the
    // read side refuse with 409 while the persisted terminal stays succeeded.
    let mut session = store.session().await.unwrap();
    session
        .bump_watermark(&admin, "e09-source-revoked")
        .await
        .unwrap();
    session.commit().await.unwrap();
    assert_eq!(
        client
            .get(format!("{base}/v1/manage/jobs/{job_id}"))
            .bearer_auth(ADMIN_TOKEN)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    let mut session = store.session().await.unwrap();
    let persisted: Value = session.need(&admin, "job", &job_id).await.unwrap();
    session.commit().await.unwrap();
    assert_eq!(persisted["state"], "succeeded");
    assert_eq!(persisted["result"], terminal["result"]);

    task.abort();
}

// These fixed R6 inputs are actual Parent bytes. Each case opens only its own copy.
const AG147_HISTORY_WORKER_TOKEN: &str = "history-worker-token-0123456789";

async fn ag147_parent_history_http_state() -> (tempfile::TempDir, Store, Value, HttpState) {
    let metadata_bytes =
        include_bytes!("../../evo-engine/tests/fixtures/ag147_m33_legacy_history.json");
    let database_bytes =
        include_bytes!("../../evo-engine/tests/fixtures/ag147_m33_legacy_history.sqlite3");
    assert_eq!(
        hash(metadata_bytes),
        "a0f9227027e927ec5cd6f7c8422b93b2893cb2dbfe0055e87efe3ebb3eaccb71"
    );
    assert_eq!(
        hash(database_bytes),
        "0d22863a74877098e16d2b2ce651a9af7eb48b517930db6ef021cfa68a013c38"
    );
    let metadata: Value = serde_json::from_slice(metadata_bytes).unwrap();
    assert_eq!(
        metadata["schema_version"],
        "ag147.parent-retained-history.v1"
    );
    assert_eq!(metadata["namespace"], "n");
    assert_eq!(metadata["scope"]["external_provider_calls"], 0);
    assert_eq!(metadata["scope"]["real_paid_effect_claimed"], false);
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("history-copy.sqlite3");
    std::fs::write(&database, database_bytes).unwrap();
    let store = Store::open(&database).await.unwrap();
    let auth = AuthRegistry::from_plaintext(vec![
        (
            ADMIN_TOKEN.into(),
            AuthIdentity::new("n", "admin", Role::Admin).unwrap(),
        ),
        (
            EVALUATOR_TOKEN.into(),
            AuthIdentity::new("n", "evaluator", Role::Evaluator).unwrap(),
        ),
        (
            AGENT_A_TOKEN.into(),
            AuthIdentity::new("n", "agent-a", Role::Agent).unwrap(),
        ),
        (
            AG147_HISTORY_WORKER_TOKEN.into(),
            AuthIdentity::new("n", "worker", Role::Worker).unwrap(),
        ),
        (
            "history-other-owner-0123456789".into(),
            AuthIdentity::new("n", "other-admin", Role::Admin).unwrap(),
        ),
        (
            HOST_TOKEN.into(),
            AuthIdentity::new("n", "fixture-host", Role::Host).unwrap(),
        ),
        (
            "history-other-eval-0123456789".into(),
            AuthIdentity::new("n", "other-evaluator", Role::Evaluator).unwrap(),
        ),
        (
            "history-other-admin-0123456789".into(),
            AuthIdentity::new("other", "admin", Role::Admin).unwrap(),
        ),
    ])
    .unwrap();
    let management = evo_engine::dispatch::ManagementDispatcher::new(
        store.clone(),
        auth.management_contexts().unwrap(),
    )
    .unwrap();
    // This HTTP state only exercises existing authenticated GET readers.
    // It never prepares a host, executes a model, or authorizes a paid source.
    let state = HttpState {
        service: HostService::new(
            store.clone(),
            Context::new("n", "fixture-host", Role::Host).unwrap(),
        )
        .unwrap(),
        prepare_config: CompleteHostPrepareConfig::from_producer(
            &HostPrepareConfig {
                profile_id: "unused-read-only-profile".into(),
                system_snapshot: SystemSnapshot {
                    schema_version: "rsia.system_snapshot.v2".into(),
                    profile_id: "unused-read-only-profile".into(),
                    host_id: "fixture-host".into(),
                    host_version: "1".into(),
                    model_id: "disabled".into(),
                    tools: vec![],
                    mandatory_context_digest: d("unused-read-only-context"),
                },
                host_surface_id: "unused-read-only-surface".into(),
                host_capabilities: HostCapabilities {
                    available: BTreeSet::new(),
                    granted: BTreeSet::new(),
                },
                evolution_enabled: false,
                capability_level: CapabilityLevel::ToolOnly,
            },
            typed_route_tool_source().unwrap(),
        )
        .unwrap(),
        auth,
        management,
    };
    (directory, store, metadata, state)
}

async fn ag147_history_get_error(
    client: &reqwest::Client,
    url: &str,
    token: &str,
    status: StatusCode,
    code: &str,
) {
    let response = client.get(url).bearer_auth(token).send().await.unwrap();
    assert_eq!(response.status(), status);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":{"code":code}})
    );
}

#[tokio::test]
async fn actual_parent_http_reads_preserve_old_job_and_economic_payloads_and_roles() {
    use evo_engine::replay_experiment::PersistentReplayEconomicCoordinator;
    /// AG-178 (plan §6.1.2, Q-53): the economic report GET was a read-only HTTP
    /// entry outside the registered operation table, so it is closed. Every caller,
    /// with or without a token, gets the router's 404 and no report.
    async fn assert_economic_report_route_closed(
        client: &reqwest::Client,
        url: &str,
        token: Option<&str>,
    ) {
        let request = client.get(url);
        let request = match token {
            Some(token) => request.bearer_auth(token),
            None => request,
        };
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{url} {token:?}");
        let body = response.text().await.unwrap();
        assert!(
            !body.contains("raw_payload") && !body.contains("replay-economic-report"),
            "{body}"
        );
    }
    let (_directory, store, metadata, state) = ag147_parent_history_http_state().await;
    let admin = Context::new("n", "admin", Role::Admin).unwrap();
    let audit_before = store.verify_audit(&admin).await.unwrap();
    let (base, task) = spawn(state).await;
    let client = reqwest::Client::new();
    let management_id = metadata["management_job"]["id"].as_str().unwrap();
    let job_url = format!("{base}/v1/manage/jobs/{management_id}");
    assert_eq!(
        client.get(&job_url).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let job_response = client
        .get(&job_url)
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(job_response.status(), StatusCode::OK);
    let mut job_body: Value = job_response.json().await.unwrap();
    let replay_view = job_body
        .as_object_mut()
        .unwrap()
        .remove("replay_read_view")
        .unwrap();
    let mut expected_status = metadata["management_job"].clone();
    let expected = expected_status.as_object_mut().unwrap();
    assert_eq!(expected.remove("lease_token").unwrap(), Value::Null);
    expected.insert(
        "job_schema_version".into(),
        metadata["management_job"]["schema_version"].clone(),
    );
    expected.insert(
        "schema_version".into(),
        json!("rsia.management_job_status.v1"),
    );
    expected.insert("committed_side_effects".into(), json!([{
        "kind": "replay_report",
        "report_id": metadata["management_job"]["result"]["report_id"],
        "pool_digest": metadata["management_job"]["result"]["pool_digest"],
        "semantic_reports_digest": metadata["management_job"]["result"]["semantic_reports_digest"],
    }]));
    expected.insert("fee_knowledge".into(), json!({"state":"known_none"}));
    expected.insert("pending_fees".into(), json!([]));
    assert_eq!(job_body, expected_status);
    assert_eq!(replay_view["record"]["state"], "legacy");
    assert_eq!(replay_view["source_legacy"], true);
    assert_eq!(replay_view["raw_payload"], metadata["selection"]);
    for token in [AGENT_A_TOKEN, HOST_TOKEN, AG147_HISTORY_WORKER_TOKEN] {
        assert_eq!(
            client
                .get(&job_url)
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
    }
    for token in [
        EVALUATOR_TOKEN,
        "history-other-eval-0123456789",
        "history-other-owner-0123456789",
    ] {
        ag147_history_get_error(&client, &job_url, token, StatusCode::NOT_FOUND, "not_found").await;
    }
    let other_namespace = client
        .get(&job_url)
        .bearer_auth("history-other-admin-0123456789")
        .send()
        .await
        .unwrap();
    assert_eq!(other_namespace.status(), StatusCode::NOT_FOUND);
    let forged = client
        .get(&job_url)
        .bearer_auth(ADMIN_TOKEN)
        .header("x-namespace", "other")
        .send()
        .await
        .unwrap();
    assert_eq!(forged.status(), StatusCode::FORBIDDEN);

    // The facts the closed route served are read in the library, through
    // `query_report`, with the same roles.
    for name in ["blocked_report", "cancelled_report"] {
        let report_id = metadata[name]["id"].as_str().unwrap();
        let url = format!("{base}/v1/manage/replay/economic-reports/{report_id}");
        assert_economic_report_route_closed(&client, &url, None).await;
        for token in [
            ADMIN_TOKEN,
            EVALUATOR_TOKEN,
            AGENT_A_TOKEN,
            HOST_TOKEN,
            AG147_HISTORY_WORKER_TOKEN,
            "history-other-eval-0123456789",
            "history-other-admin-0123456789",
        ] {
            assert_economic_report_route_closed(&client, &url, Some(token)).await;
        }
        for caller in [
            Context::new("n", "admin", Role::Admin).unwrap(),
            Context::new("n", "evaluator", Role::Evaluator).unwrap(),
        ] {
            let view =
                PersistentReplayEconomicCoordinator::query_report(&caller, &store, report_id)
                    .await
                    .unwrap();
            let body = serde_json::to_value(&view).unwrap();
            assert_eq!(body["raw_payload"], metadata[name]);
            assert_eq!(body["source_legacy"], true);
            assert_eq!(body["replay_read_view"]["record"]["state"], "legacy");
            assert_eq!(
                body["replay_read_view"]["raw_payload"],
                metadata["selection"]
            );
        }
        for caller in [
            Context::new("n", "agent-a", Role::Agent).unwrap(),
            Context::new("n", "fixture-host", Role::Host).unwrap(),
            Context::new("n", "worker", Role::Worker).unwrap(),
            Context::new("n", "other-evaluator", Role::Evaluator).unwrap(),
        ] {
            assert!(matches!(
                PersistentReplayEconomicCoordinator::query_report(&caller, &store, report_id).await,
                Err(evo_core::Error::Forbidden)
            ));
        }
        assert!(matches!(
            PersistentReplayEconomicCoordinator::query_report(
                &Context::new("other", "admin", Role::Admin).unwrap(),
                &store,
                report_id,
            )
            .await,
            Err(evo_core::Error::NotFound)
        ));
    }
    assert_eq!(metadata["cancelled_job"]["state"], "cancelled");
    assert_eq!(metadata["cancelled_report"]["terminal"], "usage_uncertain");
    assert_eq!(
        metadata["cost_receipts"][0]["measurement_state"],
        "not_incurred"
    );
    assert_eq!(
        metadata["cost_receipts"][1]["measurement_state"],
        "usage_uncertain"
    );
    assert_eq!(metadata["cost_receipts"][1]["amount_micros"], Value::Null);
    // GET projections must not replace any persisted original job, input,
    // selection, economic report, cost receipt or cancellation bytes.
    let admin = Context::new("n", "admin", Role::Admin).unwrap();
    let mut session = store.session().await.unwrap();
    for row in metadata["artifact_rows"].as_array().unwrap().iter().chain([
        &metadata["management_job_raw"],
        &metadata["management_private_input_raw"],
    ]) {
        let kind = row["kind"].as_str().unwrap();
        let actual = session
            .object_row(&admin, kind, row["physical_id"].as_str().unwrap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(actual.owner, row["owner"].as_str().unwrap());
        assert_eq!(actual.body, row["body_utf8"].as_str().unwrap());
    }
    assert_eq!(
        session
            .namespace_object_count(&admin, "artifact")
            .await
            .unwrap(),
        u64::try_from(metadata["artifact_rows"].as_array().unwrap().len()).unwrap()
    );
    assert_eq!(
        session.namespace_object_count(&admin, "job").await.unwrap(),
        1
    );
    session.commit().await.unwrap();
    assert_eq!(store.verify_audit(&admin).await.unwrap(), audit_before);
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    store.close().await;
}

#[tokio::test]
async fn actual_parent_http_source_cleanup_refuses_private_input_and_economic_reads_keeps_facts() {
    use evo_engine::replay_experiment::PersistentReplayEconomicCoordinator;
    use evo_storage::lifecycle::{CleanupState, LifecycleStore, RevokeTombstone, TypedObjectRef};
    /// AG-178 (plan §6.1.2, Q-53): the economic report GET is closed; the router
    /// answers 404 with no report, before and after the cleanup.
    async fn assert_economic_report_route_closed(client: &reqwest::Client, url: &str, token: &str) {
        let response = client.get(url).bearer_auth(token).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND, "{url}");
        let body = response.text().await.unwrap();
        assert!(
            !body.contains("raw_payload") && !body.contains("replay-economic-report"),
            "{body}"
        );
    }

    let (_directory, store, metadata, state) = ag147_parent_history_http_state().await;
    let admin = Context::new("n", "admin", Role::Admin).unwrap();
    let world_id = metadata["selection"]["member_reports"][0]["world_id"]
        .as_str()
        .unwrap();
    let world =
        evo_storage::replay::load_live_replay_world(&admin, &store, world_id, Purpose::Development)
            .await
            .unwrap();
    // Choose a real original run of the sealed selection; never invent a
    // revocable artifact or hand-write a redacted input/tombstone.
    let source_id = world.manifest.source_closure[0].source_id.clone();
    let mut session = store.session().await.unwrap();
    let original_source = session
        .object_row(&admin, "run", &source_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(original_source.id, source_id);
    let authority: Value = serde_json::from_str(&original_source.body).unwrap();
    assert_eq!(authority["record"]["id"], source_id);
    assert_eq!(authority["schema_version"], "rsia.optimization.source.v1");
    session.commit().await.unwrap();

    let (base, task) = spawn(state).await;
    let client = reqwest::Client::new();
    let job_id = metadata["management_job"]["id"].as_str().unwrap();
    let input_id = metadata["management_job"]["private_input_ref"]
        .as_str()
        .unwrap();
    let job_url = format!("{base}/v1/manage/jobs/{job_id}");
    let report_ids: Vec<&str> = ["blocked_report", "cancelled_report"]
        .into_iter()
        .map(|key| metadata[key]["id"].as_str().unwrap())
        .collect();
    let report_urls: Vec<_> = report_ids
        .iter()
        .map(|id| format!("{base}/v1/manage/replay/economic-reports/{id}"))
        .collect();
    let readers = [
        Context::new("n", "admin", Role::Admin).unwrap(),
        Context::new("n", "evaluator", Role::Evaluator).unwrap(),
    ];
    assert_eq!(
        client
            .get(&job_url)
            .bearer_auth(ADMIN_TOKEN)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    for (id, url) in report_ids.iter().zip(&report_urls) {
        for token in [ADMIN_TOKEN, EVALUATOR_TOKEN] {
            assert_economic_report_route_closed(&client, url, token).await;
        }
        for reader in &readers {
            assert!(
                PersistentReplayEconomicCoordinator::query_report(reader, &store, id)
                    .await
                    .unwrap()
                    .source_legacy
            );
        }
    }

    let mut cleanup = LifecycleStore::begin_revoke(
        &admin,
        &store,
        TypedObjectRef {
            kind: "run".into(),
            id: source_id.clone(),
        },
        "controlled Parent fixture source revoked",
        evo_core::now().unwrap(),
    )
    .await
    .unwrap();
    for _ in 0..256 {
        if cleanup.state == CleanupState::Complete {
            break;
        }
        assert_ne!(cleanup.state, CleanupState::Failed, "{cleanup:?}");
        cleanup = LifecycleStore::cleanup_step(
            &admin,
            &store,
            &cleanup.job_id,
            32,
            evo_core::now().unwrap(),
        )
        .await
        .unwrap();
    }
    assert_eq!(cleanup.state, CleanupState::Complete, "{cleanup:?}");
    assert_eq!(cleanup.pending_nodes, 0);
    assert_eq!(cleanup.last_error, None);

    let audit_after_cleanup = store.verify_audit(&admin).await.unwrap();
    // Existing routing maps the private-input and moved source watermark
    // Conflicts to 409/conflict. An arbitrary error/500 is not acceptable.
    ag147_history_get_error(
        &client,
        &job_url,
        ADMIN_TOKEN,
        StatusCode::CONFLICT,
        "conflict",
    )
    .await;
    // The library read names the moved source watermark as a Conflict, as the
    // closed route did with 409/conflict; the route stays closed.
    for (id, url) in report_ids.iter().zip(&report_urls) {
        for token in [ADMIN_TOKEN, EVALUATOR_TOKEN] {
            assert_economic_report_route_closed(&client, url, token).await;
        }
        for reader in &readers {
            assert!(matches!(
                PersistentReplayEconomicCoordinator::query_report(reader, &store, id).await,
                Err(evo_core::Error::Conflict(_))
            ));
        }
    }
    let mut session = store.session().await.unwrap();
    let tombstone: RevokeTombstone = session.need(&admin, "tombstone", &source_id).await.unwrap();
    assert_eq!(tombstone.id, source_id);
    assert_eq!(tombstone.source_kind, "run");
    let redacted: Value = session.need(&admin, "artifact", input_id).await.unwrap();
    assert_eq!(redacted["schema_version"], "rsia.redacted.v1");
    let old_job = session
        .object_row(&admin, "job", job_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        old_job.body,
        metadata["management_job_raw"]["body_utf8"]
            .as_str()
            .unwrap()
    );
    assert_eq!(
        old_job.owner,
        metadata["management_job_raw"]["owner"].as_str().unwrap()
    );
    // Cancellation, cost/uncertainty and original economic reports are durable
    // facts even when a selected source and the job's private input are revoked.
    for row in metadata["economic_record_rows"]
        .as_object()
        .unwrap()
        .values()
    {
        let actual = session
            .object_row(&admin, "artifact", row["physical_id"].as_str().unwrap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(actual.owner, row["owner"].as_str().unwrap());
        assert_eq!(actual.body, row["body_utf8"].as_str().unwrap());
    }
    let cost_rows: Vec<_> = metadata["artifact_rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| {
            let body: Value = serde_json::from_str(row["body_utf8"].as_str().unwrap()).unwrap();
            body["record_kind"] == "replay_economic_cost_receipt_v1"
        })
        .collect();
    assert_eq!(cost_rows.len(), 2);
    for row in cost_rows {
        let actual = session
            .object_row(&admin, "artifact", row["physical_id"].as_str().unwrap())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(actual.owner, row["owner"].as_str().unwrap());
        assert_eq!(actual.body, row["body_utf8"].as_str().unwrap());
    }
    session.commit().await.unwrap();
    assert_eq!(
        store.verify_audit(&admin).await.unwrap(),
        audit_after_cleanup
    );
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    store.close().await;
}

// A read-only SQLite snapshot retains every table, row identity and cell type.
// Python's sqlite3 is already part of the repository's required test runtime.
fn management_sql_snapshot(path: &std::path::Path) -> Vec<u8> {
    let result = std::process::Command::new("python3")
        .args(["-B", "-c", r#"
import json, pathlib, sqlite3, struct, sys
con = sqlite3.connect(pathlib.Path(sys.argv[1]).resolve().as_uri() + '?mode=ro', uri=True)
con.execute('BEGIN')
def cell(v):
    if v is None: return ['null']
    if isinstance(v, int): return ['integer', str(v)]
    if isinstance(v, float): return ['real', struct.pack('>d', v).hex()]
    if isinstance(v, bytes): return ['blob', v.hex()]
    return ['text', v.encode('utf-8').hex()]
facts = []
for name, ddl in con.execute("SELECT name, sql FROM sqlite_master WHERE type='table' ORDER BY name").fetchall():
    table = '"' + name.replace('"', '""') + '"'
    columns = '*' if 'WITHOUT ROWID' in (ddl or '').upper() else 'rowid,*'
    rows = [[cell(v) for v in row] for row in con.execute('SELECT ' + columns + ' FROM ' + table)]
    rows.sort(key=lambda row: json.dumps(row, separators=(',', ':')))
    facts.append([name, ddl, rows])
print(json.dumps(facts, separators=(',', ':')))
con.close()
"#])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!result.stdout.is_empty());
    result.stdout
}

#[tokio::test]
async fn authenticated_management_submit_preserves_three_exact_fixed_codes() {
    let (dir, state) = state(registry()).await;
    let path = dir.path().join("http.sqlite3");
    let before = management_sql_snapshot(&path);
    let (base, server) = spawn(state).await;
    let client = reqwest::Client::new();
    for (name, code) in [
        ("unknown.management", "unknown_management_operation"),
        ("evo_prepare", "unknown_management_operation"),
        ("release.rollback", "management_operation_plane_mismatch"),
        ("restore", "management_operation_plane_mismatch"),
        ("consolidation.run", "management_operation_not_wired"),
        (
            "development.control.register",
            "management_operation_not_wired",
        ),
        ("repair_template.register", "management_operation_not_wired"),
    ] {
        let response = post(
            &client,
            &base,
            &format!("/v1/manage/{name}"),
            Some(ADMIN_TOKEN),
            json!({}),
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{name}");
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":{"code":code}})
        );
    }
    // Wired development.probe_compose.{enable,disable} reject empty/malformed
    // payloads at the strict DTO boundary with 400 and zero database writes.
    for name in [
        "development.probe_compose.enable",
        "development.probe_compose.disable",
    ] {
        let response = post(
            &client,
            &base,
            &format!("/v1/manage/{name}"),
            Some(ADMIN_TOKEN),
            json!({}),
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{name}");
    }
    assert_eq!(management_sql_snapshot(&path), before);
    server.abort();
}

#[tokio::test]
async fn management_code_mapping_preserves_auth_identity_and_strict_json_precedence() {
    let (dir, state) = state(registry()).await;
    let path = dir.path().join("http.sqlite3");
    let before = management_sql_snapshot(&path);
    let (base, server) = spawn(state).await;
    let client = reqwest::Client::new();
    for name in ["unknown.management", "release.rollback", "source.revoke"] {
        let route = format!("/v1/manage/{name}");
        let response = post(&client, &base, &route, None, json!({"actor":"forged"})).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":{"code":"bearer_token_required"}})
        );
        let response = raw_post(&client, &base, &route, "invalid-token-0123456789", "{").await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":{"code":"invalid_bearer_token"}})
        );
        let response = client
            .post(format!("{base}{route}"))
            .bearer_auth(ADMIN_TOKEN)
            .header("x-role", "Admin")
            .body("{")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":{"code":"identity_headers_forbidden"}})
        );
        for body in ["{", r#"{"x":{"a":1,"a":2}}"#] {
            let response = raw_post(&client, &base, &route, ADMIN_TOKEN, body).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                json!({"error":{"code":"invalid_management_payload"}})
            );
        }
        let response = post(
            &client,
            &base,
            &route,
            Some(ADMIN_TOKEN),
            json!({"role":"Admin"}),
        )
        .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":{"code":"body_identity_forbidden"}})
        );
    }
    // Ordinary Invalid remains private; only the three submit codes are exposed.
    let response = post(&client, &base, "/v1/manage/meta.start", Some(ADMIN_TOKEN), json!({"schema_version":"rsia.management.meta_start.v1","request_key":"bad-shape","extra":true})).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":{"code":"invalid_input"}})
    );
    let response = post(
        &client,
        &base,
        "/v1/manage/evaluation.status",
        Some(ADMIN_TOKEN),
        json!({}),
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":{"code":"forbidden"}})
    );
    assert_eq!(management_sql_snapshot(&path), before);
    server.abort();
}

#[tokio::test]
async fn registered_review_route_keeps_authorization_and_zero_write_boundary() {
    let (dir, state) = state(registry()).await;
    let path = dir.path().join("http.sqlite3");
    let before = management_sql_snapshot(&path);
    let (base, server) = spawn(state).await;
    let client = reqwest::Client::new();
    let route = evo_core::management_registry::REVIEW_ROUTE;
    let request =
        json!({"kind":"typed_candidate","id":"missing-review-record","detail":"metadata"});
    for token in [ADMIN_TOKEN, AGENT_A_TOKEN, HOST_TOKEN, EVALUATOR_TOKEN] {
        let response = post(&client, &base, route, Some(token), request.clone()).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":{"code":"review_unavailable"}})
        );
    }
    let response = post(&client, &base, route, Some(ADMIN_TOKEN), json!({})).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":{"code":"invalid_review_payload"}})
    );
    // Auth precedes review parsing, and the generic submit gate is not called.
    let response = raw_post(&client, &base, route, AGENT_A_TOKEN, "{").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":{"code":"review_unavailable"}})
    );
    assert_eq!(management_sql_snapshot(&path), before);
    server.abort();
}

#[tokio::test]
async fn dedicated_job_status_and_cancel_remain_live_without_new_jobs() {
    let (dir, state) = state(registry()).await;
    let (base, server) = spawn(state).await;
    let client = reqwest::Client::new();
    let request = json!({"schema_version":"rsia.management.meta_start.v1","request_key":"dedicated-http-health"});
    let response = post(
        &client,
        &base,
        "/v1/manage/meta.start",
        Some(ADMIN_TOKEN),
        request.clone(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let queued: Value = response.json().await.unwrap();
    let id = queued["id"].as_str().unwrap();
    let done = wait_job(&client, &base, ADMIN_TOKEN, id).await;
    assert_eq!(done["state"], "blocked");
    assert_eq!(done["step"], "blocked_feature");
    assert_eq!(done["error_code"], "meta.start_consumer_unavailable");
    let path = dir.path().join("http.sqlite3");
    let before = management_sql_snapshot(&path);
    let response = post(
        &client,
        &base,
        "/v1/manage/meta.start",
        Some(ADMIN_TOKEN),
        request,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.json::<Value>().await.unwrap(), done);
    let response = client
        .get(format!("{base}/v1/manage/jobs/{id}"))
        .bearer_auth(ADMIN_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.json::<Value>().await.unwrap(), done);
    let response = post(
        &client,
        &base,
        &format!("/v1/manage/jobs/{id}/cancel"),
        Some(ADMIN_TOKEN),
        json!({}),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.json::<Value>().await.unwrap(), done);
    for name in ["job.status", "job.cancel"] {
        let response = post(
            &client,
            &base,
            &format!("/v1/manage/{name}"),
            Some(ADMIN_TOKEN),
            json!({}),
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":{"code":"invalid_input"}})
        );
    }
    let response = client
        .get(format!("{base}/v1/manage/jobs/{id}"))
        .bearer_auth(EVALUATOR_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(management_sql_snapshot(&path), before);
    server.abort();
}

#[tokio::test]
async fn http_typed_route_source_is_server_owned_and_keeps_authentication_order() {
    let source = typed_route_tool_source().unwrap();
    assert_eq!(source.domain, "http_protocol");
    assert_eq!(source.producer_id, "evo-http.typed_routes");
    assert_eq!(source.producer_version, "rsia.http_typed_routes.v1");
    let expected_paths = [
        "/v1/tools/prepare",
        "/v1/tools/feedback",
        "/v1/tools/propose",
        "/v1/tools/inspect",
    ];
    assert_eq!(TOOL_ROUTE_PATHS, expected_paths);
    let schemas = [
        serde_json::to_value(rmcp::schemars::schema_for!(evo_core::Prepare)).unwrap(),
        serde_json::to_value(rmcp::schemars::schema_for!(evo_core::Feedback)).unwrap(),
        serde_json::to_value(rmcp::schemars::schema_for!(evo_core::Proposal)).unwrap(),
        serde_json::to_value(rmcp::schemars::schema_for!(evo_core::Inspect)).unwrap(),
    ];
    for (index, name) in ["evo_prepare", "evo_feedback", "evo_propose", "evo_inspect"]
        .into_iter()
        .enumerate()
    {
        let definition = &source.definitions[index];
        assert_eq!(definition["name"], name);
        assert_eq!(definition["path"], expected_paths[index]);
        assert_eq!(definition["method"], "POST");
        assert_eq!(definition["input_schema"], schemas[index]);
        assert!(
            serde_json::to_vec(definition).unwrap().len()
                <= evo_core::contract::V1_TOOL_DESCRIPTOR_MAX
        );
    }
    let (_dir, healthy) = state(registry()).await;
    let store = healthy.service.store().clone();
    let (base, server) = spawn(healthy).await;
    let client = reqwest::Client::new();
    let response = post(&client, &base, TOOL_ROUTE_PATHS[0], Some(AGENT_A_TOKEN), json!({"request_key":"typed-route-health","goal":"same complete HTTP source","capabilities":[]})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let prepared: Value = response.json().await.unwrap();
    let run_id = prepared["run"]["id"].as_str().unwrap();
    let response = post(
        &client,
        &base,
        "/v1/host/snapshot",
        Some(HOST_TOKEN),
        json!({"run_id":run_id}),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let snapshot: Value = response.json().await.unwrap();
    assert_eq!(snapshot["schema_version"], "rsia.run_application.v3");
    assert_eq!(
        snapshot["system_snapshot"]["tool_source"],
        serde_json::to_value(&source).unwrap()
    );
    let full: evo_core::contract::SystemSnapshotV3 =
        serde_json::from_value(snapshot["system_snapshot"].clone()).unwrap();
    let caps: HostCapabilities =
        serde_json::from_value(snapshot["host_capabilities"].clone()).unwrap();
    let material: evo_engine::release_store::AppliedRequestMaterial =
        serde_json::from_value(snapshot["request_material"].clone()).unwrap();
    let environment = snapshot["environment_digest"].as_str().unwrap();
    let surface = snapshot["host_surface_digest"].as_str().unwrap();
    assert_eq!(
        environment,
        evo_core::canonical_fingerprint(&("rsia.tool_capability_environment.v3", &full, &caps))
            .unwrap()
    );
    assert_eq!(
        snapshot["request_digest"],
        evo_core::canonical_fingerprint(&(
            "rsia.applied_request.v3",
            &material,
            environment,
            surface,
            evo_core::fingerprint(&caps).unwrap()
        ))
        .unwrap()
    );
    let response = post(&client, &base, TOOL_ROUTE_PATHS[1], Some(AGENT_A_TOKEN), json!({"request_key":"typed-route-feedback","run_id":run_id,"outcome":"failure","details":"software HTTP source control","failure_class":"reasoning"})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let feedback: Value = response.json().await.unwrap();
    let response = post(&client, &base, TOOL_ROUTE_PATHS[2], Some(AGENT_A_TOKEN), json!({"request_key":"typed-route-proposal","run_id":run_id,"kind":"skill","parent_snapshot":prepared["run"]["snapshot_id"],"hypothesis":"software fixture hypothesis","applicability":"software HTTP fixture","counterexample":"different source","content":"offered fixture content","evidence_refs":[feedback["id"]],"required_capabilities":[],"dependencies":[]})).await;
    assert_eq!(response.status(), StatusCode::OK);
    let proposal: Value = response.json().await.unwrap();
    let response = post(
        &client,
        &base,
        TOOL_ROUTE_PATHS[3],
        Some(AGENT_A_TOKEN),
        json!({"kind":"candidate","id":proposal["id"]}),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.json::<Value>().await.unwrap()["state"], "proposed");
    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());
    store.close().await;

    let (dir, mut mismatched) = state(registry()).await;
    mismatched
        .prepare_config
        .system_snapshot
        .tool_source
        .definitions[0]["input_schema"]["description"] =
        json!("same name, changed typed definition");
    mismatched.prepare_config.validate().unwrap();
    let store = mismatched.service.store().clone();
    let before = management_sql_snapshot(&dir.path().join("http.sqlite3"));
    let (base, server) = spawn(mismatched).await;
    let response = client
        .post(format!("{base}{}", TOOL_ROUTE_PATHS[0]))
        .header("content-type", "application/json")
        .body("{")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":{"code":"bearer_token_required"}})
    );
    let response = raw_post(
        &client,
        &base,
        TOOL_ROUTE_PATHS[0],
        "wrong-token-0123456789",
        "{",
    )
    .await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":{"code":"invalid_bearer_token"}})
    );
    let response = client
        .post(format!("{base}{}", TOOL_ROUTE_PATHS[0]))
        .bearer_auth(AGENT_A_TOKEN)
        .header("x-role", "admin")
        .body("{")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":{"code":"identity_headers_forbidden"}})
    );
    let response = raw_post(&client, &base, TOOL_ROUTE_PATHS[0], AGENT_A_TOKEN, "{").await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":{"code":"invalid_prepare_payload"}})
    );
    let response = post(
        &client,
        &base,
        TOOL_ROUTE_PATHS[0],
        Some(AGENT_A_TOKEN),
        json!({"role":"admin"}),
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":{"code":"body_identity_forbidden"}})
    );
    let request = json!({"request_key":"mismatched-source","goal":"refuse before any prepare writes","capabilities":[]});
    let response = post(
        &client,
        &base,
        TOOL_ROUTE_PATHS[0],
        Some(ADMIN_TOKEN),
        request.clone(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":{"code":"forbidden"}})
    );
    let response = post(
        &client,
        &base,
        TOOL_ROUTE_PATHS[0],
        Some(AGENT_A_TOKEN),
        request,
    )
    .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"error":{"code":"conflict"}})
    );
    assert_eq!(
        management_sql_snapshot(&dir.path().join("http.sqlite3")),
        before
    );
    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());
    store.close().await;
}

const WORKER_TOKEN: &str = "worker-token-0123456789";
const OTHER_ADMIN_TOKEN: &str = "other-admin-token-0123456789";
const BUDGET_SCOPE: &str = "scope-http";

fn registry_with_worker() -> AuthRegistry {
    AuthRegistry::from_plaintext(vec![
        (
            AGENT_A_TOKEN.into(),
            AuthIdentity::new("tenant-a", "agent-a", Role::Agent).unwrap(),
        ),
        (
            ADMIN_TOKEN.into(),
            AuthIdentity::new("tenant-a", "admin", Role::Admin).unwrap(),
        ),
        (
            HOST_TOKEN.into(),
            AuthIdentity::new("tenant-a", "gateway-host", Role::Host).unwrap(),
        ),
        (
            EVALUATOR_TOKEN.into(),
            AuthIdentity::new("tenant-a", "evaluator", Role::Evaluator).unwrap(),
        ),
        (
            WORKER_TOKEN.into(),
            AuthIdentity::new("tenant-a", "worker", Role::Worker).unwrap(),
        ),
    ])
    .unwrap()
}

fn registry_with_other_admin() -> AuthRegistry {
    AuthRegistry::from_plaintext(vec![
        (
            ADMIN_TOKEN.into(),
            AuthIdentity::new("tenant-a", "admin", Role::Admin).unwrap(),
        ),
        (
            EVALUATOR_TOKEN.into(),
            AuthIdentity::new("tenant-a", "evaluator", Role::Evaluator).unwrap(),
        ),
        (
            OTHER_ADMIN_TOKEN.into(),
            AuthIdentity::new("tenant-b", "other-admin", Role::Admin).unwrap(),
        ),
    ])
    .unwrap()
}

fn budget_authorize_body() -> Value {
    json!({
        "schema_version":"rsia.management.budget_root_authorize.v1",
        "request_key":"http-root-authorize",
        "root_budget_id":"root-http",
        "billing_scope":BUDGET_SCOPE,
        "allowed_namespaces":["tenant-a"],
        "currency":"USD",
        "pricing_version":"price-v1",
        "payment_subject":"payer-1",
        "authorization_receipt_digest":d("receipt"),
        "per_call_cap_micros":1000,
        "total_limit_micros":1000
    })
}

fn budget_plan_body() -> Value {
    use evo_core::evaluation::{Money, OptimizationBudgetPlan, RootStageBudgetPlanV1};
    let mut budget = OptimizationBudgetPlan::unfunded(BUDGET_SCOPE, "payer-1", "USD").unwrap();
    budget.root_total = Money {
        currency: "USD".into(),
        pricing_version: "price-v1".into(),
        amount: "0.001".into(),
    };
    budget.admin_authorization_receipt_digest = Some(d("receipt"));
    for stage in &mut budget.stages {
        stage.per_call_limit = Money {
            currency: "USD".into(),
            pricing_version: "price-v1".into(),
            amount: "0".into(),
        };
        stage.experiment_total = Money {
            currency: "USD".into(),
            pricing_version: "price-v1".into(),
            amount: "0".into(),
        };
    }
    serde_json::to_value(RootStageBudgetPlanV1::from_optimization_budget(budget)).unwrap()
}

#[tokio::test]
async fn budget_operations_require_admin_before_payload_identity_and_json() {
    let (dir, state) = state(registry_with_worker()).await;
    let path = dir.path().join("http.sqlite3");
    let before = management_sql_snapshot(&path);
    let (base, server) = spawn(state).await;
    let client = reqwest::Client::new();
    let operations = [
        "budget.root.authorize",
        "budget.stage_plan.bind",
        "budget.calls.list_open",
        "budget.call.reconcile",
    ];
    for operation in operations {
        let route = format!("/v1/manage/{operation}");
        for token in [None, Some("invalid-token-0123456789")] {
            let response = post(&client, &base, &route, token, json!({"actor":"forged"})).await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{operation}");
        }
        // Every non-Admin role is refused before the body is parsed, even a
        // body that is not JSON or repeats a key.
        for token in [AGENT_A_TOKEN, HOST_TOKEN, EVALUATOR_TOKEN, WORKER_TOKEN] {
            let response = raw_post(&client, &base, &route, token, "{").await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{operation}");
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                json!({"error":{"code":"forbidden"}}),
                "{operation}"
            );
            let duplicate = r#"{"schema_version":"first","schema_version":"second"}"#;
            let response = raw_post(&client, &base, &route, token, duplicate).await;
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{operation}");
        }
        // Identity headers are refused by authentication before the Admin gate.
        let response = client
            .post(format!("{base}{route}"))
            .bearer_auth(ADMIN_TOKEN)
            .header("x-role", "Admin")
            .body("{")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{operation}");
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":{"code":"identity_headers_forbidden"}})
        );
        // Admin reaches the strict JSON and body-identity gates.
        let response = raw_post(&client, &base, &route, ADMIN_TOKEN, "{").await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{operation}");
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":{"code":"invalid_management_payload"}})
        );
        let duplicate = r#"{"schema_version":"first","schema_version":"second"}"#;
        let response = raw_post(&client, &base, &route, ADMIN_TOKEN, duplicate).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{operation}");
        let response = post(
            &client,
            &base,
            &route,
            Some(ADMIN_TOKEN),
            json!({"role":"Admin"}),
        )
        .await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{operation}");
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":{"code":"body_identity_forbidden"}})
        );
        // The route's 64 KiB body limit still applies before the handler.
        let huge = format!(r#"{{"schema_version":"{}"}}"#, "x".repeat(70_000));
        let response = raw_post(&client, &base, &route, ADMIN_TOKEN, &huge).await;
        assert_eq!(
            response.status(),
            StatusCode::PAYLOAD_TOO_LARGE,
            "{operation}"
        );
    }
    assert_eq!(management_sql_snapshot(&path), before);
    server.abort();
}

#[tokio::test]
async fn budget_authorize_bind_and_list_pass_real_results_through_http() {
    let (_dir, state) = state(registry()).await;
    let (base, server) = spawn(state).await;
    let client = reqwest::Client::new();

    let authorize = budget_authorize_body();
    let accepted: Value = post(
        &client,
        &base,
        "/v1/manage/budget.root.authorize",
        Some(ADMIN_TOKEN),
        authorize.clone(),
    )
    .await
    .json()
    .await
    .unwrap();
    let id = accepted["id"].as_str().unwrap();
    let completed = wait_job(&client, &base, ADMIN_TOKEN, id).await;
    assert_eq!(completed["state"], "succeeded", "{completed}");
    assert_eq!(completed["result"]["result"], "root_authorized");
    assert_eq!(completed["result"]["root"]["root_budget_id"], "root-http");
    assert_eq!(completed["result"]["root"]["spent_micros"], 0);
    assert_eq!(completed["fee_knowledge"]["state"], "known_none");
    // The same request key and payload is the same job, not a second root.
    let repeated: Value = post(
        &client,
        &base,
        "/v1/manage/budget.root.authorize",
        Some(ADMIN_TOKEN),
        authorize,
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(repeated["id"], id);

    let bind = json!({
        "schema_version":"rsia.management.budget_stage_plan_bind.v1",
        "request_key":"http-stage-bind",
        "billing_scope":BUDGET_SCOPE,
        "expected_seq":0,
        "plan":budget_plan_body()
    });
    let accepted: Value = post(
        &client,
        &base,
        "/v1/manage/budget.stage_plan.bind",
        Some(ADMIN_TOKEN),
        bind,
    )
    .await
    .json()
    .await
    .unwrap();
    let completed = wait_job(
        &client,
        &base,
        ADMIN_TOKEN,
        accepted["id"].as_str().unwrap(),
    )
    .await;
    assert_eq!(completed["state"], "succeeded", "{completed}");
    assert_eq!(completed["result"]["result"], "stage_plan_bound");
    assert_eq!(completed["result"]["binding"]["seq"], 1);

    let accepted: Value = post(
        &client,
        &base,
        "/v1/manage/budget.calls.list_open",
        Some(ADMIN_TOKEN),
        json!({
            "schema_version":"rsia.management.budget_calls_list_open.v1",
            "request_key":"http-list-open",
            "billing_scope":BUDGET_SCOPE,
            "page_size":10
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    let completed = wait_job(
        &client,
        &base,
        ADMIN_TOKEN,
        accepted["id"].as_str().unwrap(),
    )
    .await;
    assert_eq!(completed["state"], "succeeded", "{completed}");
    assert_eq!(completed["result"]["result"], "open_calls_listed");
    assert_eq!(completed["result"]["page"]["complete"], true);
    assert_eq!(completed["result"]["page"]["entries"], json!([]));
    assert_eq!(completed["result"]["page"]["next_cursor"], Value::Null);
    assert_eq!(completed["fee_knowledge"]["state"], "known_none");
    server.abort();
}

#[tokio::test]
async fn budget_reconcile_http_and_non_root_admin_list_denial() {
    let (_dir, state) = state(registry_with_other_admin()).await;
    let store = state.service.store().clone();
    let admin = Context::new("tenant-a", "admin", Role::Admin).unwrap();
    let worker = Context::new("tenant-a", "worker", Role::Worker).unwrap();
    store
        .authorize_root_budget(
            &admin,
            &RootBudgetAuthorization {
                root_budget_id: "root-http".into(),
                billing_scope: BUDGET_SCOPE.into(),
                allowed_namespaces: vec!["tenant-a".into()],
                currency: "USD".into(),
                pricing_version: "price-v1".into(),
                payment_subject: "payer-1".into(),
                authorization_receipt_digest: d("receipt"),
                per_call_cap_micros: 1000,
                total_limit_micros: 1000,
                created_at: 1,
            },
        )
        .await
        .unwrap();
    let call = store
        .reserve_budget_call(
            &worker,
            &BudgetCallReservation {
                billing_scope: BUDGET_SCOPE.into(),
                call_id: "call-http".into(),
                dispatch_group_id: "group-http".into(),
                stage: BudgetStage::Reflection,
                actual_input_digest: d("input"),
                request_artifact: None,
                max_cost_micros: 30,
                lease_token: "lease-http".into(),
                lease_until: 102,
                now: 2,
            },
        )
        .await
        .unwrap();
    store
        .begin_budget_dispatch(
            &worker,
            &BudgetCallFence {
                billing_scope: call.billing_scope.clone(),
                call_id: call.call_id.clone(),
                actual_input_digest: call.actual_input_digest.clone(),
                lease_token: call.lease_token.clone(),
                lease_epoch: call.lease_epoch,
                now: 3,
            },
        )
        .await
        .unwrap();

    let (base, server) = spawn(state).await;
    let client = reqwest::Client::new();
    let accepted: Value = post(
        &client,
        &base,
        "/v1/manage/budget.call.reconcile",
        Some(ADMIN_TOKEN),
        json!({
            "schema_version":"rsia.management.budget_call_reconcile.v1",
            "request_key":"http-reconcile",
            "billing_scope":BUDGET_SCOPE,
            "call_id":"call-http",
            "provider_request_id":"provider-http",
            "usage_record_id":"usage-http",
            "output_digest":d("output-http"),
            "amount_micros":12,
            "currency":"USD",
            "pricing_version":"price-v1"
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    let completed = wait_job(
        &client,
        &base,
        ADMIN_TOKEN,
        accepted["id"].as_str().unwrap(),
    )
    .await;
    assert_eq!(completed["state"], "succeeded", "{completed}");
    assert_eq!(completed["result"]["result"], "call_reconciled");
    assert_eq!(completed["result"]["call"]["state"], "finalized");
    assert_eq!(completed["result"]["call"]["actual_cost_micros"], 12);
    assert_eq!(completed["result"]["accounting_overflow"], false);
    // No provider carrier exists, so the result never asserts a verified
    // supplier reconciliation.
    assert_eq!(completed["result"]["provider_source_verified"], false);
    assert_eq!(
        store
            .root_budget(&admin, BUDGET_SCOPE)
            .await
            .unwrap()
            .unwrap()
            .spent_micros,
        12
    );

    // The finalized call keeps its execution open and appears in the Admin's
    // own list; a non-member Admin gets a failed job with no page.
    let accepted: Value = post(
        &client,
        &base,
        "/v1/manage/budget.calls.list_open",
        Some(ADMIN_TOKEN),
        json!({
            "schema_version":"rsia.management.budget_calls_list_open.v1",
            "request_key":"http-list-own",
            "billing_scope":BUDGET_SCOPE,
            "page_size":10
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    let own = wait_job(
        &client,
        &base,
        ADMIN_TOKEN,
        accepted["id"].as_str().unwrap(),
    )
    .await;
    assert_eq!(own["result"]["page"]["entries"][0]["call_id"], "call-http");
    assert_eq!(own["result"]["page"]["entries"][0]["execution_open"], true);

    let accepted: Value = post(
        &client,
        &base,
        "/v1/manage/budget.calls.list_open",
        Some(OTHER_ADMIN_TOKEN),
        json!({
            "schema_version":"rsia.management.budget_calls_list_open.v1",
            "request_key":"http-list-denied",
            "billing_scope":BUDGET_SCOPE,
            "page_size":10
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    let denied = wait_job(
        &client,
        &base,
        OTHER_ADMIN_TOKEN,
        accepted["id"].as_str().unwrap(),
    )
    .await;
    assert_eq!(denied["state"], "failed", "{denied}");
    assert_eq!(denied["error_code"], "not_found");
    assert_eq!(denied["result"], Value::Null);
    server.abort();
}
