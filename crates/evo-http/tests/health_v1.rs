//! PR-5 end-to-end verification for zero-side-effect `GET /healthz` and
//! authenticated `GET /v1/health` (01 §1.2, §1.3, §3.4).

use axum::{
    body::Body,
    extract::ConnectInfo,
    http::{Request, StatusCode},
};
use evo_core::contract::{
    CapabilityLevel, HostCapabilities, HostSurfaceClassificationV2, HostSurfaceRegistrationV2,
    ReviewedHostSourceEnvelopeV1, SurfaceCoverage, SystemSnapshot,
};
use evo_core::evidence::{ExecutionAttestation, Purpose, TaskOrigin};
use evo_core::optimization::{OptimizationTrace, TraceOutcome};
use evo_core::{Context, Role, hash};
use evo_engine::development::projection::{
    ConfigProjectionControlV1, ConfigProjectionTaskV1, config_projection_runner_digest,
    register_config_projection_control,
};
use evo_engine::dispatch::{
    DEVELOPMENT_PROBE_COMPOSE_DISABLE_SCHEMA, DEVELOPMENT_PROBE_COMPOSE_ENABLE_SCHEMA,
    DevelopmentProbeComposeDisableRequest, DevelopmentProbeComposeEnableRequest,
    ManagementDispatcher, ManagementJobState,
};
use evo_engine::evidence::{StoredRunRecord, StoredTraceAuthority, store_trace_authority};
use evo_engine::service::{CompleteHostPrepareConfig, HostPrepareConfig, HostService};
use evo_http::{
    AuthIdentity, AuthRegistry, GUARANTEE_TIER, HOST_CLAIMS, HealthControl, HttpState,
    MAX_HTTP_BODY_BYTES, TOOL_ROUTE_PATHS, router, router_with_health, typed_route_tool_source,
};
use evo_storage::{Store, sqlx};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use tower::ServiceExt;

const NS: &str = "health-tenant";
const AGENT_TOKEN: &str = "health-agent-token-0123456789";
const HOST_TOKEN: &str = "health-host-token-0123456789";
const ADMIN_TOKEN: &str = "health-admin-token-0123456789";
const EVALUATOR_TOKEN: &str = "health-eval-token-0123456789";
const WORKER_TOKEN: &str = "health-worker-token-0123456789";
const PLAN_SHA256: &str = "6e0ef9e3a769fb2881611fa59393a31c33c3fb5c6ed304fc896c1035f9ce71df";

async fn build_state(
    auth: AuthRegistry,
    evolution_enabled: bool,
) -> (tempfile::TempDir, Store, HttpState) {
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
            .open(dir.path().join("health.sqlite3"))
            .unwrap();
    }
    let store = Store::open(&dir.path().canonicalize().unwrap().join("health.sqlite3"))
        .await
        .unwrap();
    let host = Context::new(NS, "gateway-host", Role::Host).unwrap();
    let admin = Context::new(NS, "admin", Role::Admin).unwrap();
    let source = ReviewedHostSourceEnvelopeV1 {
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
        HostSurfaceRegistrationV2 {
            adapter_version: "1.0.0".into(),
            retired: vec![],
            classifications: vec![HostSurfaceClassificationV2 {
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
    let legacy_config = HostPrepareConfig {
        profile_id: "default".into(),
        system_snapshot: SystemSnapshot {
            schema_version: "rsia.system_snapshot.v2".into(),
            profile_id: "default".into(),
            host_id: "reference-host".into(),
            host_version: "1.0.0".into(),
            model_id: "disabled".into(),
            mandatory_context_digest: hash(b"mandatory"),
            tools: vec![],
        },
        host_surface_id: "reference-surface".into(),
        host_capabilities: HostCapabilities {
            available: BTreeSet::new(),
            granted: BTreeSet::new(),
        },
        evolution_enabled,
        capability_level: CapabilityLevel::ToolOnly,
    };
    let prepare_config = CompleteHostPrepareConfig::from_producer(
        &legacy_config,
        typed_route_tool_source().unwrap(),
    )
    .unwrap();
    let service = HostService::new(store.clone(), host).unwrap();
    let management =
        ManagementDispatcher::new(store.clone(), auth.management_contexts().unwrap()).unwrap();
    let state = HttpState {
        service,
        prepare_config,
        auth,
        management,
    };
    (dir, store, state)
}

fn full_auth() -> AuthRegistry {
    AuthRegistry::from_plaintext(vec![
        (
            AGENT_TOKEN.into(),
            AuthIdentity::new(NS, "agent-1", Role::Agent).unwrap(),
        ),
        (
            HOST_TOKEN.into(),
            AuthIdentity::new(NS, "gateway-host", Role::Host).unwrap(),
        ),
        (
            ADMIN_TOKEN.into(),
            AuthIdentity::new(NS, "admin", Role::Admin).unwrap(),
        ),
        (
            EVALUATOR_TOKEN.into(),
            AuthIdentity::new(NS, "evaluator", Role::Evaluator).unwrap(),
        ),
        (
            WORKER_TOKEN.into(),
            AuthIdentity::new(NS, "worker-1", Role::Worker).unwrap(),
        ),
    ])
    .unwrap()
}

async fn db_counts(db_path: &std::path::Path) -> (i64, i64, i64, i64) {
    let conn_opts = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(db_path)
        .read_only(true);
    let mut conn = sqlx::Connection::connect_with(&conn_opts).await.unwrap();
    let objects: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM objects")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    let audit: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    let idempotency: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM idempotency")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    let budget: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM root_budget_calls")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    sqlx::Connection::close(conn).await.unwrap();
    (objects, audit, idempotency, budget)
}

async fn read_json(resp: axum::response::Response) -> (StatusCode, Value) {
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    (status, value)
}

async fn wait_job_terminal(
    dispatcher: &ManagementDispatcher,
    admin: &Context,
    job_id: &str,
) -> ManagementJobState {
    for _ in 0..200 {
        let job = dispatcher.status(admin, job_id).await.unwrap();
        let state = job.identity().state;
        if matches!(
            state,
            ManagementJobState::Succeeded
                | ManagementJobState::Failed
                | ManagementJobState::Cancelled
                | ManagementJobState::Blocked
        ) {
            return state;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("management job {job_id} did not reach terminal state");
}

#[tokio::test]
async fn healthz_enforces_loopback_fail_closed_body_limit_identity_headers_and_shutdown() {
    // 1. Unconfigured auth STILL serves 200 {"status":"ok"} over real loopback TCP with ConnectInfo.
    let (dir, _store, state) = build_state(AuthRegistry::default(), false).await;
    let db_path = dir.path().join("health.sqlite3");
    let before = db_counts(&db_path).await;
    let health = HealthControl::new();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn({
        let app = router_with_health(state.clone(), health.clone())
            .into_make_service_with_connect_info::<SocketAddr>();
        async move {
            axum::serve(listener, app).await.unwrap();
        }
    });

    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let resp = client
        .get(format!("http://{addr}/healthz"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(resp.json::<Value>().await.unwrap(), json!({"status": "ok"}));

    // Flip shutdown -> 503 {"error":{"code":"shutting_down"}} over loopback.
    health.start_shutdown();
    let resp = client
        .get(format!("http://{addr}/healthz"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        resp.json::<Value>().await.unwrap(),
        json!({"error": {"code": "shutting_down"}})
    );
    server.abort();

    // 2. Missing ConnectInfo extension (raw router without into_make_service_with_connect_info) MUST fail closed 403.
    let app = router(state.clone());
    let (status, body) = read_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/healthz")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body, json!({"error": {"code": "forbidden"}}));

    // 3. Non-loopback peer MUST fail closed 403, even with spoofed X-Forwarded-For / X-Real-IP / Host,
    //    AND even while shutting down (must not leak shutdown state to non-loopback).
    let non_loopback = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(198, 51, 100, 10)), 12345);
    let mut req = Request::builder()
        .uri("/healthz")
        .header("x-forwarded-for", "127.0.0.1")
        .header("x-real-ip", "127.0.0.1")
        .header("host", "127.0.0.1:7788")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(ConnectInfo(non_loopback));
    let (status, body) = read_json(
        router_with_health(state.clone(), health.clone())
            .oneshot(req)
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body, json!({"error": {"code": "forbidden"}}));

    // 4. IPv6-mapped IPv4 loopback [::ffff:127.0.0.1] is admitted on dual-stack listeners.
    let v4_mapped_loopback =
        SocketAddr::new(IpAddr::V6(Ipv4Addr::LOCALHOST.to_ipv6_mapped()), 54321);
    let mut req = Request::builder()
        .uri("/healthz")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(ConnectInfo(v4_mapped_loopback));
    let (status, body) = read_json(app.clone().oneshot(req).await.unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({"status": "ok"}));

    // 5. Loopback + forbidden identity header -> 403 identity_headers_forbidden.
    let v6_loopback = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 54322);
    for header in ["x-role", "x-namespace", "x-actor"] {
        let mut req = Request::builder()
            .uri("/healthz")
            .header(header, "admin")
            .body(Body::empty())
            .unwrap();
        req.extensions_mut().insert(ConnectInfo(v6_loopback));
        let (status, body) = read_json(app.clone().oneshot(req).await.unwrap()).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(
            body,
            json!({"error": {"code": "identity_headers_forbidden"}})
        );
    }

    // 6. Loopback + non-empty body -> 413 payload_too_large.
    let mut req = Request::builder()
        .uri("/healthz")
        .body(Body::from("x"))
        .unwrap();
    req.extensions_mut().insert(ConnectInfo(v6_loopback));
    let (status, body) = read_json(app.oneshot(req).await.unwrap()).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body, json!({"error": {"code": "payload_too_large"}}));

    // Zero side effects in SQLite.
    let after = db_counts(&db_path).await;
    assert_eq!(before, after, "/healthz must write zero SQLite rows");
}

#[tokio::test]
async fn v1_health_enforces_auth_roles_zero_side_effects_and_exact_schema_fields() {
    // 1. Unconfigured auth -> 503 authentication_not_configured.
    let (_dir0, _store0, unauth_state) = build_state(AuthRegistry::default(), true).await;
    let (status, body) = read_json(
        router(unauth_state)
            .oneshot(
                Request::builder()
                    .uri("/v1/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        body,
        json!({"error": {"code": "authentication_not_configured"}})
    );

    // 2. Configured auth tests.
    let (dir, store, state) = build_state(full_auth(), true).await;
    let db_path = dir.path().join("health.sqlite3");
    let app = router(state.clone());

    let before = db_counts(&db_path).await;

    // Missing bearer -> 401 bearer_token_required.
    let (status, body) = read_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/v1/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body, json!({"error": {"code": "bearer_token_required"}}));

    // Invalid bearer -> 401 invalid_bearer_token.
    let (status, body) = read_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/v1/health")
                    .header("authorization", "Bearer wrong-token-0123456789")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body, json!({"error": {"code": "invalid_bearer_token"}}));

    // Identity header -> 403 identity_headers_forbidden.
    let (status, body) = read_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/v1/health")
                    .header("authorization", format!("Bearer {ADMIN_TOKEN}"))
                    .header("x-role", "admin")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        body,
        json!({"error": {"code": "identity_headers_forbidden"}})
    );

    // Role::Worker -> 403 forbidden.
    let (status, body) = read_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/v1/health")
                    .header("authorization", format!("Bearer {WORKER_TOKEN}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body, json!({"error": {"code": "forbidden"}}));

    // Non-empty body -> 413 payload_too_large.
    let (status, body) = read_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/v1/health")
                    .header("authorization", format!("Bearer {ADMIN_TOKEN}"))
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body, json!({"error": {"code": "payload_too_large"}}));

    // All 4 authorized roles (Agent, Host, Admin, Evaluator) succeed with exact 8 fields.
    let expected_migrations = evo_storage::schema_digests();
    assert_eq!(expected_migrations.len(), 7);
    assert!(!expected_migrations.contains_key("0003"));
    assert!(
        expected_migrations
            .keys()
            .all(|k| !k.starts_with("0003") && !k.starts_with("0009"))
    );

    for token in [AGENT_TOKEN, HOST_TOKEN, ADMIN_TOKEN, EVALUATOR_TOKEN] {
        let (status, body) = read_json(
            app.clone()
                .oneshot(
                    Request::builder()
                        .uri("/v1/health")
                        .header("authorization", format!("Bearer {token}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let obj = body.as_object().unwrap();
        assert_eq!(obj.len(), 8, "exact 8 keys per 01 §3.4: {obj:?}");
        assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
        let git_sha = body["git_sha"].as_str().unwrap();
        assert!(
            git_sha == "unknown"
                || (git_sha.len() == 40
                    && git_sha
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))),
            "unexpected git_sha: {git_sha}"
        );
        assert_eq!(body["schema_digests"], json!(expected_migrations));
        assert_eq!(body["guarantee_tier"], GUARANTEE_TIER);
        assert_eq!(body["guarantee_tier"], "default_local_single_tenant");
        assert_eq!(body["capability_level"], "tool_only");
        assert_eq!(body["host_claims"], HOST_CLAIMS);
        assert_eq!(body["host_claims"], "none (reference_host_structural_only)");
        assert!(obj.contains_key("bank_epoch_id"));
        assert!(body["bank_epoch_id"].is_null());
        assert_eq!(
            body["enabled_capabilities"],
            json!([
                "evolution",
                "host_surface_v3",
                "management_dispatch",
                "v1_tools"
            ])
        );
    }

    // Zero side effects in SQLite across all denied and successful /v1/health calls.
    let after = db_counts(&db_path).await;
    assert_eq!(before, after, "/v1/health must write zero SQLite rows");

    // 3. Frozen Phase-1 boundaries remain untouched.
    assert_eq!(TOOL_ROUTE_PATHS.len(), 4);
    assert_eq!(MAX_HTTP_BODY_BYTES, 64 * 1024);
    let (status, body) = read_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/manage/release.rollback")
                    .header("authorization", format!("Bearer {ADMIN_TOKEN}"))
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body,
        json!({"error": {"code": "management_operation_plane_mismatch"}})
    );

    // 4. `enabled_capabilities` reflects live read-only probe_compose enable/disable transitions.
    let admin = Context::new(NS, "admin", Role::Admin).unwrap();
    let host = Context::new(NS, "gateway-host", Role::Host).unwrap();
    let body_bytes = b"health probe_compose dev source".to_vec();
    store_trace_authority(
        &store,
        &host,
        &StoredTraceAuthority {
            schema_version: "rsia.optimization.source.v1".into(),
            record: StoredRunRecord {
                id: "health-src-1".into(),
                body: body_bytes.clone(),
                parent_family: "fam-health".into(),
                task_origin: TaskOrigin::TrustedRun,
                execution_attestation: ExecutionAttestation::TrustedHost,
                purpose: Purpose::Development,
            },
            trace: OptimizationTrace {
                run_id: "health-src-1".into(),
                parent_family: "fam-health".into(),
                source_digest: hash(&body_bytes),
                purpose: Purpose::Development,
                outcome: TraceOutcome::Success,
                diagnosis: None,
                excerpt: String::from_utf8(body_bytes).unwrap(),
                seed: 1,
            },
            excerpt_start: 0,
            excerpt_end: 31,
        },
    )
    .await
    .unwrap();
    let mut s = store.session().await.unwrap();
    s.bump_watermark(&admin, "init").await.unwrap();
    s.commit().await.unwrap();
    store
        .authorize_root_budget(
            &admin,
            &evo_storage::budget::RootBudgetAuthorization {
                root_budget_id: "root-health".into(),
                billing_scope: "scope-health".into(),
                allowed_namespaces: vec![NS.into()],
                currency: "USD".into(),
                pricing_version: "local-zero-v1".into(),
                payment_subject: "software-fixture".into(),
                authorization_receipt_digest: hash(b"auth"),
                per_call_cap_micros: 50,
                total_limit_micros: 1000,
                created_at: 1,
            },
        )
        .await
        .unwrap();
    let control = ConfigProjectionControlV1::registered(
        "health-proj-ctrl",
        NS,
        "scope-health",
        "root-health",
        "executor",
        "grader",
        "optimizer",
        "manifest-health",
        vec![
            ConfigProjectionTaskV1::registered(
                "fam-health",
                json!({"template":"F","layer_count":2,"key_type":"B","placement":"E","seed":1}),
            )
            .unwrap(),
        ],
        hash(b"env-health"),
        hash(b"rules"),
        hash(b"tools"),
        vec!["health-src-1".into()],
        1,
    )
    .unwrap();
    register_config_projection_control(&admin, &store, control)
        .await
        .unwrap();

    let enable_job = state
        .management
        .submit(
            &admin,
            "development.probe_compose.enable",
            json!(DevelopmentProbeComposeEnableRequest {
                schema_version: DEVELOPMENT_PROBE_COMPOSE_ENABLE_SCHEMA.into(),
                request_key: "enable-health-pc".into(),
                e07_record_id: "E07.ag182_rerun_controller_acceptance".into(),
                plan_sha256: PLAN_SHA256.into(),
                runner_contract_digest: config_projection_runner_digest().unwrap(),
                implementation_version: "probe_compose_v1".into(),
                max_candidates_per_step: 3,
                repeat_count: 2,
                budget_cap_micros: 500,
                ledger_entry: "ledger-health-enable".into(),
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        wait_job_terminal(&state.management, &admin, enable_job.identity().id).await,
        ManagementJobState::Succeeded
    );

    let before_enabled_read = db_counts(&db_path).await;
    let (status, body) = read_json(
        app.clone()
            .oneshot(
                Request::builder()
                    .uri("/v1/health")
                    .header("authorization", format!("Bearer {ADMIN_TOKEN}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["enabled_capabilities"],
        json!([
            "evolution",
            "host_surface_v3",
            "management_dispatch",
            "probe_compose",
            "v1_tools"
        ])
    );
    assert_eq!(before_enabled_read, db_counts(&db_path).await);

    let disable_job = state
        .management
        .submit(
            &admin,
            "development.probe_compose.disable",
            json!(DevelopmentProbeComposeDisableRequest {
                schema_version: DEVELOPMENT_PROBE_COMPOSE_DISABLE_SCHEMA.into(),
                request_key: "disable-health-pc".into(),
                reason: "disable in health test".into(),
                withdrawn_record_id: None,
                ledger_entry: Some("ledger-health-disable".into()),
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        wait_job_terminal(&state.management, &admin, disable_job.identity().id).await,
        ManagementJobState::Succeeded
    );
    let (status, body) = read_json(
        app.oneshot(
            Request::builder()
                .uri("/v1/health")
                .header("authorization", format!("Bearer {ADMIN_TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["enabled_capabilities"],
        json!([
            "evolution",
            "host_surface_v3",
            "management_dispatch",
            "v1_tools"
        ])
    );
}
