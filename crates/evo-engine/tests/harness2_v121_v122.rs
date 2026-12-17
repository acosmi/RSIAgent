//! End-to-end automated verification suite for Harness² (HS01, HS02, HS03,
//! HS04, HS08) and V121.a–e + V122.a–g (plan §§2.9, 6.7.4, 6.7.5, 13.5).
#[path = "support/trusted_compiler_inputs.rs"]
mod trusted_compiler_inputs;

use evo_core::contract::{
    CompileParts, HostCapabilities, Profile, ResolvedBundleV3, SkillSnapshot,
};
use evo_core::evaluation::DataUse;
use evo_core::evidence::{ExecutionAttestation, Purpose, TaskOrigin};
use evo_core::optimization::{
    EditProbeObservationV1, EditProbeVerdict, EditSuggestion, OptimizationTrace, ReflectionBatch,
    ReflectionBatchKind, TraceOutcome, merge_suggestions,
};
use evo_core::skill_edit::{
    EvidenceClosure, EvidenceRef, ProtectedTextRange, SKILL_EDIT_COMPILER_VERSION,
    SKILL_EDIT_SCHEMA, SkillEditBatch, SkillTextEdit, SkillTextField, TextEditOperation,
    TrustedEditContext, skill_snapshot_digest,
};
use evo_core::strategy::{
    ElasticPolicyV1, ExperienceUncertainty, ExplorationCapsV1, HistoryOutcome, HistoryQuery,
    OptimizationHistoryEntry, SimulationContext, select_optimization_history,
};
use evo_core::{Context, Error, Role, Strategy, fingerprint, hash};
use evo_engine::curriculum_profiles::RegisteredPureFunctionProfileV1;
use evo_engine::development::projection::{
    ConfigProjectionControlV1, ConfigProjectionDevelopmentRunner, ConfigProjectionTaskV1,
    config_projection_runner_digest, load_config_projection_execution_receipt,
    register_config_projection_control,
};
use evo_engine::development::{
    CandidateConsumption, DEVELOPMENT_CONTROL_SCHEMA, DevelopmentControlV1,
    DevelopmentEvidenceScope, DevelopmentTaskSpecV1, EXECUTION_RECEIPT_KIND,
    RegisteredDevelopmentRunner, RegisteredTargetInputV1, register_development_control,
    registered_runner_digest, storage_id, typed_receipt_closure,
};
use evo_engine::dispatch::{
    DEVELOPMENT_PROBE_COMPOSE_DISABLE_SCHEMA, DEVELOPMENT_PROBE_COMPOSE_ENABLE_SCHEMA,
    DevelopmentProbeComposeDisableRequest, DevelopmentProbeComposeEnableRequest,
    ManagementDispatcher, ManagementJobState,
};
use evo_engine::evidence::{StoredRunRecord, StoredTraceAuthority, store_trace_authority};
use evo_engine::exploration::{
    ExplorationDependency, ExplorationWorldV1, PersistentCoordinator, RootOpportunity, WorldState,
};
use evo_engine::optimization::{
    DevRunner, DevelopmentManifest, DevelopmentRunReport, DevelopmentRunRequest,
    DevelopmentSelection, DevelopmentSelectionDecision, DevelopmentTask,
    OPTIMIZATION_STAGE_FACT_SCHEMA, OptimizationJournal, OptimizationJournalStage,
    PairedTaskResult, StageDependency, StageFact, StageFactKind, StoreOptimizationJournal,
    select_development, verify_development_observation,
    verify_development_selection_for_skill_content, verify_skill_content_development_evidence,
};
use evo_engine::probe_compose::{
    CompleteFailureDenominatorV1, ComposedCandidateInputV1, ProbeComposeArmSummaryV1,
    ProbeComposeBudgetStage, ProbeComposeCallOutcome, ProbeComposeComparisonReportV1,
    ProbeComposeRegistrationV1, ProbeComposeThreeControlsV1, SiblingCandidateProposalV1,
    StepMergeOwner, build_probe_merge_record, claim_step_merge_slot, compile_probe_compose_round,
    reexpress_candidate_against_approved_parent, require_probe_compose_enabled,
    settle_probe_compose_budget_call, validate_probe_selection_partition,
    verify_selection_score_isolation,
};
use evo_engine::streaming_evaluator::{FixedGraderMethod, FixedGraderSpec};
use evo_storage::Store;
use evo_storage::budget::{BudgetCallState, RootBudgetAuthorization, UsageCharge};
use evo_storage::lifecycle::{CleanupState, LifecycleStore, TypedObjectRef};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

const NS: &str = "harness2-v121-v122";
const SCOPE: &str = "harness2-budget";
const PLAN_SHA256: &str = "6e0ef9e3a769fb2881611fa59393a31c33c3fb5c6ed304fc896c1035f9ce71df";
const HIGH: &str = "config_precedence.v1: highest_layer_first";
const LOW: &str = "config_precedence.v1: lowest_layer_first";

static CONFIG_WORKSPACE_TEST_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn d(label: &str) -> String {
    hash(label.as_bytes())
}

fn ctx(actor: &str, role: Role) -> Context {
    Context::new(NS, actor, role).unwrap()
}

fn selector(placement: &str) -> Value {
    json!({"template":"F","layer_count":2,"key_type":"B","placement":placement,"seed":1})
}

fn trace_source(id: &str, family: &str) -> StoredTraceAuthority {
    let body = format!("development trace source {id}").into_bytes();
    StoredTraceAuthority {
        schema_version: "rsia.optimization.source.v1".into(),
        record: StoredRunRecord {
            id: id.into(),
            body: body.clone(),
            parent_family: family.into(),
            task_origin: TaskOrigin::TrustedRun,
            execution_attestation: ExecutionAttestation::TrustedHost,
            purpose: Purpose::Development,
        },
        trace: OptimizationTrace {
            run_id: id.into(),
            parent_family: family.into(),
            source_digest: hash(&body),
            purpose: Purpose::Development,
            outcome: TraceOutcome::Success,
            diagnosis: None,
            excerpt: String::from_utf8(body.clone()).unwrap(),
            seed: 1,
        },
        excerpt_start: 0,
        excerpt_end: body.len(),
    }
}

fn sample_registration() -> ProbeComposeRegistrationV1 {
    ProbeComposeRegistrationV1 {
        subcondition_id: "C_probe_compose".into(),
        implementation_version: "probe_compose_v1".into(),
        max_candidates_per_step: 3,
        repeat_count: 2,
        budget_cap_micros: 500,
        first_round_conditions: vec!["A".into(), "B1".into(), "C".into()],
        three_controls: ProbeComposeThreeControlsV1 {
            no_probe_direct_compose_id: "ctrl-no-probe-compose".into(),
            probe_select_only_id: "ctrl-probe-select-only".into(),
            fixed_budget_repeated_select_id: "ctrl-fixed-budget-repeat".into(),
        },
    }
}

async fn wait_terminal(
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

async fn setup_base_store() -> (tempfile::TempDir, Store, Context, Context, Context) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("harness2.sqlite3"))
        .await
        .unwrap();
    let admin = ctx("admin", Role::Admin);
    let executor = ctx("executor", Role::Worker);
    let grader = ctx("grader", Role::Evaluator);
    store_trace_authority(
        &store,
        &ctx("source-host", Role::Host),
        &trace_source("source-dev-1", "fam-dev"),
    )
    .await
    .unwrap();
    let mut s = store.session().await.unwrap();
    s.bump_watermark(&admin, "initial-watermark").await.unwrap();
    s.commit().await.unwrap();
    store
        .authorize_root_budget(
            &admin,
            &RootBudgetAuthorization {
                root_budget_id: "root-h2".into(),
                billing_scope: SCOPE.into(),
                allowed_namespaces: vec![NS.into()],
                currency: "USD".into(),
                pricing_version: "local-zero-v1".into(),
                payment_subject: "software-fixture".into(),
                authorization_receipt_digest: d("admin-auth"),
                per_call_cap_micros: 50,
                total_limit_micros: 1000,
                created_at: 1,
            },
        )
        .await
        .unwrap();
    (dir, store, admin, executor, grader)
}

async fn persist_bundle(
    store: &Store,
    executor: &Context,
    env: &str,
    content: &str,
    profile_id: &str,
) -> ResolvedBundleV3 {
    let skill = SkillSnapshot {
        content: content.into(),
        ..SkillSnapshot::empty()
    };
    let profile = Profile {
        id: profile_id.into(),
        evolution_enabled: true,
        parent_digest: d("dev-parent"),
        baseline_digest: d("dev-baseline"),
    };
    let baseline = SkillSnapshot::empty();
    let strategy = Strategy::default();
    let caps = HostCapabilities {
        available: Default::default(),
        granted: Default::default(),
    };
    let bundle = trusted_compiler_inputs::bundle_current(
        store,
        executor,
        CompileParts {
            profile: &profile,
            parent: &skill,
            baseline: &baseline,
            parent_strategy: &strategy,
            baseline_strategy: &strategy,
            skill_patch: &Default::default(),
            improver_patch: &Default::default(),
            caps: &caps,
            revoked: &Default::default(),
        },
        env,
        1,
    )
    .await
    .unwrap();
    trusted_compiler_inputs::persist_bundle_current(store, executor, &bundle, env, 1)
        .await
        .unwrap();
    bundle
}

async fn register_projection_control(
    store: &Store,
    admin: &Context,
    control_id: &str,
    family: &str,
    placement: &str,
    source_ids: Vec<String>,
) -> ConfigProjectionControlV1 {
    let control = ConfigProjectionControlV1::registered(
        control_id,
        NS,
        SCOPE,
        "root-h2",
        "executor",
        "grader",
        "optimizer",
        format!("manifest-{control_id}"),
        vec![ConfigProjectionTaskV1::registered(family, selector(placement)).unwrap()],
        d("env-proj"),
        d("rules"),
        d("tools"),
        source_ids,
        1,
    )
    .unwrap();
    register_config_projection_control(admin, store, control.clone())
        .await
        .unwrap();
    control
}

async fn run_projection_pair(
    store: &Store,
    executor: &Context,
    grader: &Context,
    control: &ConfigProjectionControlV1,
    parent: &ResolvedBundleV3,
    candidate: &ResolvedBundleV3,
    key: &str,
) -> (
    DevelopmentRunRequest,
    DevelopmentRunReport,
    DevelopmentSelection,
    String,
    String,
) {
    let request = DevelopmentRunRequest {
        request_id: format!("req-{key}"),
        namespace: NS.into(),
        purpose: Purpose::Development,
        episode_id: format!("ep-{key}"),
        step: 1,
        attempt: 1,
        manifest: control.manifest().unwrap(),
        parent_bundle_digest: parent.digest.clone(),
        candidate_bundle_digest: candidate.digest.clone(),
        environment_digest: control.environment_digest.clone(),
        grader_digest: control.grader_digest.clone(),
        rules_digest: control.rules_digest.clone(),
        tools_digest: control.tools_digest.clone(),
        revoke_watermark: 1,
        idempotency_key: format!("idem-{key}"),
    };
    let mut req_deps: Vec<StageDependency> = control
        .source_ids
        .iter()
        .map(|id| StageDependency {
            kind: "run".into(),
            id: id.clone(),
        })
        .collect();
    req_deps.push(StageDependency {
        kind: "revoke_watermark".into(),
        id: "1".into(),
    });
    for (kind, id) in [
        ("bundle", &request.parent_bundle_digest),
        ("bundle", &request.candidate_bundle_digest),
        ("environment", &request.environment_digest),
        ("grader", &request.grader_digest),
    ] {
        req_deps.push(StageDependency {
            kind: kind.into(),
            id: id.clone(),
        });
    }
    let req_fact = StageFact {
        schema_version: OPTIMIZATION_STAGE_FACT_SCHEMA.into(),
        artifact_id: String::new(),
        namespace: NS.into(),
        episode_id: request.episode_id.clone(),
        step: request.step,
        attempt: request.attempt,
        stage: OptimizationJournalStage::Development,
        kind: StageFactKind::DevelopmentRequestPrepared,
        request_id: request.request_id.clone(),
        input_digest: request.manifest.digest.clone(),
        output_digest: None,
        dependencies: req_deps,
        payload: serde_json::to_value(&request).unwrap(),
    }
    .seal()
    .unwrap();
    let req_fact_id = req_fact.artifact_id.clone();
    let inputs = trusted_compiler_inputs::bundle_use_current(
        store,
        executor,
        &request.candidate_bundle_digest,
        &request.environment_digest,
        request.revoke_watermark,
    )
    .await
    .unwrap();
    let journal =
        StoreOptimizationJournal::new(store.clone(), executor.clone(), "executor").unwrap();
    journal
        .commit_source_bound(req_fact, &inputs)
        .await
        .unwrap();

    let runner = ConfigProjectionDevelopmentRunner::with_clock(
        store.clone(),
        executor.clone(),
        grader.clone(),
        control.id.clone(),
        600,
        Arc::new(|| 100),
    )
    .unwrap();
    let report = runner.run(request.clone()).await.unwrap();
    let selection = select_development(&request, &report).unwrap();

    let mut obs_deps: Vec<StageDependency> = control
        .source_ids
        .iter()
        .map(|id| StageDependency {
            kind: "run".into(),
            id: id.clone(),
        })
        .collect();
    obs_deps.push(StageDependency {
        kind: "revoke_watermark".into(),
        id: "1".into(),
    });
    obs_deps.extend(typed_receipt_closure(&report).unwrap());
    for r in &report.results {
        obs_deps.push(StageDependency {
            kind: "execution".into(),
            id: r.parent_execution_id.clone(),
        });
        obs_deps.push(StageDependency {
            kind: "execution".into(),
            id: r.candidate_execution_id.clone(),
        });
        obs_deps.push(StageDependency {
            kind: "grader".into(),
            id: r.grader_receipt_digest.clone(),
        });
    }
    let obs_fact = StageFact {
        schema_version: OPTIMIZATION_STAGE_FACT_SCHEMA.into(),
        artifact_id: String::new(),
        namespace: NS.into(),
        episode_id: request.episode_id.clone(),
        step: request.step,
        attempt: request.attempt,
        stage: OptimizationJournalStage::Development,
        kind: StageFactKind::DevelopmentObserved,
        request_id: request.request_id.clone(),
        input_digest: request.manifest.digest.clone(),
        output_digest: None,
        dependencies: obs_deps,
        payload: serde_json::to_value(&report).unwrap(),
    }
    .seal()
    .unwrap();
    let obs_fact_id = obs_fact.artifact_id.clone();
    journal
        .commit_source_bound(obs_fact, &inputs)
        .await
        .unwrap();
    (request, report, selection, req_fact_id, obs_fact_id)
}

async fn register_identity_only_control(store: &Store, admin: &Context) -> DevelopmentControlV1 {
    let profile = RegisteredPureFunctionProfileV1::clamp_i64();
    let fixed_grader = FixedGraderSpec {
        schema_version: FixedGraderSpec::SCHEMA.into(),
        version: "exact-json-v1".into(),
        method: FixedGraderMethod::ExactJsonAnswerV1,
    };
    let task_spec = DevelopmentTaskSpecV1::registered(
        "clamp-task-1",
        "clamp-family",
        RegisteredTargetInputV1::ClampI64 {
            value: 5,
            min: 0,
            max: 3,
        },
    )
    .unwrap();
    let mut control = DevelopmentControlV1 {
        schema_version: DEVELOPMENT_CONTROL_SCHEMA.into(),
        id: "clamp-identity-control".into(),
        namespace: NS.into(),
        billing_scope: SCOPE.into(),
        root_budget_id: "root-h2".into(),
        executor_actor: "executor".into(),
        grader_actor: "grader".into(),
        proposer_actor: "optimizer".into(),
        manifest_id: "clamp-manifest".into(),
        manifest_digest: String::new(),
        tasks: vec![task_spec],
        environment_digest: d("env-clamp"),
        grader_digest: fingerprint(&fixed_grader).unwrap(),
        fixed_grader,
        oracle_digest: profile.oracle_digest.clone(),
        target_digest: profile.target_digest.clone(),
        runner_digest: registered_runner_digest().unwrap(),
        rules_digest: d("rules"),
        tools_digest: d("tools"),
        source_ids: vec!["source-dev-1".into()],
        evidence_scope: DevelopmentEvidenceScope::RegisteredPureFunctionExecution,
        created_at_unix_seconds: 1,
    };
    control.manifest_digest = control.manifest().unwrap().digest;
    register_development_control(admin, store, control.clone())
        .await
        .unwrap();
    control
}

#[tokio::test]
async fn v121a_identity_only_rejected_as_skill_content_evidence_while_projection_consumed_passes() {
    let _workspace_gate = CONFIG_WORKSPACE_TEST_GATE.lock().await;
    let (_dir, store, admin, executor, grader) = setup_base_store().await;

    // 1. Register an identity_only clamp control and run it end-to-end.
    let id_control = register_identity_only_control(&store, &admin).await;
    let id_parent = persist_bundle(
        &store,
        &executor,
        &id_control.environment_digest,
        "identity parent skill",
        "id-parent",
    )
    .await;
    let id_cand = persist_bundle(
        &store,
        &executor,
        &id_control.environment_digest,
        "identity candidate skill",
        "id-cand",
    )
    .await;
    let id_runner = RegisteredDevelopmentRunner::with_clock(
        store.clone(),
        executor.clone(),
        grader.clone(),
        id_control.id.clone(),
        600,
        Arc::new(|| 100),
    )
    .unwrap();
    let id_req = DevelopmentRunRequest {
        request_id: "req-id-only".into(),
        namespace: NS.into(),
        purpose: Purpose::Development,
        episode_id: "ep-id-only".into(),
        step: 1,
        attempt: 1,
        manifest: id_control.manifest().unwrap(),
        parent_bundle_digest: id_parent.digest.clone(),
        candidate_bundle_digest: id_cand.digest.clone(),
        environment_digest: id_control.environment_digest.clone(),
        grader_digest: id_control.grader_digest.clone(),
        rules_digest: id_control.rules_digest.clone(),
        tools_digest: id_control.tools_digest.clone(),
        revoke_watermark: 1,
        idempotency_key: "idem-id-only".into(),
    };
    let id_inputs = trusted_compiler_inputs::bundle_use_current(
        &store,
        &executor,
        &id_req.candidate_bundle_digest,
        &id_req.environment_digest,
        id_req.revoke_watermark,
    )
    .await
    .unwrap();
    let id_report = id_runner.run(id_req.clone()).await.unwrap();
    let id_selection = select_development(&id_req, &id_report).unwrap();
    let id_req_fact = StageFact {
        schema_version: OPTIMIZATION_STAGE_FACT_SCHEMA.into(),
        artifact_id: String::new(),
        namespace: NS.into(),
        episode_id: id_req.episode_id.clone(),
        step: 1,
        attempt: 1,
        stage: OptimizationJournalStage::Development,
        kind: StageFactKind::DevelopmentRequestPrepared,
        request_id: id_req.request_id.clone(),
        input_digest: id_req.manifest.digest.clone(),
        output_digest: None,
        dependencies: vec![
            StageDependency {
                kind: "run".into(),
                id: "source-dev-1".into(),
            },
            StageDependency {
                kind: "revoke_watermark".into(),
                id: "1".into(),
            },
            StageDependency {
                kind: "bundle".into(),
                id: id_req.parent_bundle_digest.clone(),
            },
            StageDependency {
                kind: "bundle".into(),
                id: id_req.candidate_bundle_digest.clone(),
            },
            StageDependency {
                kind: "environment".into(),
                id: id_req.environment_digest.clone(),
            },
            StageDependency {
                kind: "grader".into(),
                id: id_req.grader_digest.clone(),
            },
        ],
        payload: serde_json::to_value(&id_req).unwrap(),
    }
    .seal()
    .unwrap();
    let id_req_fact_id = id_req_fact.artifact_id.clone();
    let journal =
        StoreOptimizationJournal::new(store.clone(), executor.clone(), "executor").unwrap();
    journal
        .commit_source_bound(id_req_fact, &id_inputs)
        .await
        .unwrap();

    let mut obs_deps = vec![
        StageDependency {
            kind: "run".into(),
            id: "source-dev-1".into(),
        },
        StageDependency {
            kind: "revoke_watermark".into(),
            id: "1".into(),
        },
    ];
    obs_deps.extend(typed_receipt_closure(&id_report).unwrap());
    for r in &id_report.results {
        obs_deps.push(StageDependency {
            kind: "execution".into(),
            id: r.parent_execution_id.clone(),
        });
        obs_deps.push(StageDependency {
            kind: "execution".into(),
            id: r.candidate_execution_id.clone(),
        });
        obs_deps.push(StageDependency {
            kind: "grader".into(),
            id: r.grader_receipt_digest.clone(),
        });
    }
    let id_obs_fact = StageFact {
        schema_version: OPTIMIZATION_STAGE_FACT_SCHEMA.into(),
        artifact_id: String::new(),
        namespace: NS.into(),
        episode_id: id_req.episode_id.clone(),
        step: 1,
        attempt: 1,
        stage: OptimizationJournalStage::Development,
        kind: StageFactKind::DevelopmentObserved,
        request_id: id_req.request_id.clone(),
        input_digest: id_req.manifest.digest.clone(),
        output_digest: None,
        dependencies: obs_deps,
        payload: serde_json::to_value(&id_report).unwrap(),
    }
    .seal()
    .unwrap();
    let id_obs_fact_id = id_obs_fact.artifact_id.clone();
    journal
        .commit_source_bound(id_obs_fact, &id_inputs)
        .await
        .unwrap();

    // Base observation gate preserves identity/receipt/ledger proof for identity_only.
    let base_view =
        verify_development_observation(&store, &executor, &id_req_fact_id, &id_obs_fact_id)
            .await
            .unwrap();
    assert_eq!(
        base_view.candidate_consumption,
        Some(CandidateConsumption::IdentityOnly)
    );

    // V121.a: referencing identity_only as Skill content evidence (C_skillopt / E07) is FORBIDDEN.
    let err = verify_skill_content_development_evidence(
        &executor,
        &store,
        &id_req_fact_id,
        &id_obs_fact_id,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, Error::Forbidden), "got {err:?}");
    let err = verify_development_selection_for_skill_content(
        &executor,
        &store,
        &id_req_fact_id,
        &id_obs_fact_id,
        &id_selection,
    )
    .await
    .unwrap_err();
    assert!(matches!(err, Error::Forbidden), "got {err:?}");

    // V121.a: runner contract missing candidate_consumption (legacy v1) is rejected on registration.
    let mut legacy_control = id_control.clone();
    legacy_control.id = "legacy-no-cc".into();
    legacy_control.runner_digest = fingerprint(&json!({
        "schema_version": "rsia.registered_development_runner.v1",
        "runtime": "in_process_registered_pure_function",
        "isolation": "none",
        "provider_dispatch": false,
        "model_execution": false,
        "targets": ["reference_host.clamp_i64.v1"],
    }))
    .unwrap();
    assert!(
        register_development_control(&admin, &store, legacy_control)
            .await
            .is_err()
    );

    // 2. ProjectionConsumed runner passes Skill content evidence gate cleanly.
    let proj_control = register_projection_control(
        &store,
        &admin,
        "proj-ctrl",
        "fam-sel",
        "E",
        vec!["source-dev-1".into()],
    )
    .await;
    let parent = persist_bundle(
        &store,
        &executor,
        &proj_control.environment_digest,
        LOW,
        "dev-p",
    )
    .await;
    let cand = persist_bundle(
        &store,
        &executor,
        &proj_control.environment_digest,
        HIGH,
        "dev-c",
    )
    .await;
    let (_req, _rep, sel, req_id, obs_id) = run_projection_pair(
        &store,
        &executor,
        &grader,
        &proj_control,
        &parent,
        &cand,
        "proj1",
    )
    .await;
    let verified =
        verify_development_selection_for_skill_content(&executor, &store, &req_id, &obs_id, &sel)
            .await
            .unwrap();
    assert_eq!(
        verified.observation.candidate_consumption,
        Some(CandidateConsumption::ProjectionConsumed)
    );
    assert_eq!(verified.projection_inputs.len(), 1);
}

#[tokio::test]
async fn v121b_c_d_projection_tamper_fixtures_sensitivity_and_active_isolation() {
    let _workspace_gate = CONFIG_WORKSPACE_TEST_GATE.lock().await;
    let (_dir, store, admin, executor, grader) = setup_base_store().await;
    let control = register_projection_control(
        &store,
        &admin,
        "proj-tamper",
        "fam-tamper",
        "E",
        vec!["source-dev-1".into()],
    )
    .await;

    // Seed a production Active pointer to verify V121.d isolation.
    {
        let mut s = store.session().await.unwrap();
        s.put(
            &admin,
            "artifact",
            "profile-pointer-prod",
            admin.actor(),
            &json!({
                "id": "profile-pointer-prod",
                "schema_version": "rsia.profile_pointer.v1",
                "profile_id": "prod",
                "active_release_id": "rel-prod-1",
                "active_bundle_digest": d("prod-active-bundle"),
                "epoch": 7,
            }),
        )
        .await
        .unwrap();
        s.commit().await.unwrap();
    }

    // V121.c: identical content -> identical actual request projection digest, no false "unloaded".
    let p_same_1 = persist_bundle(
        &store,
        &executor,
        &control.environment_digest,
        LOW,
        "dev-s1",
    )
    .await;
    let p_same_2 = persist_bundle(
        &store,
        &executor,
        &control.environment_digest,
        LOW,
        "dev-s2",
    )
    .await;
    let (_req_s, _rep_s, sel_s, req_s_id, obs_s_id) = run_projection_pair(
        &store, &executor, &grader, &control, &p_same_1, &p_same_2, "same",
    )
    .await;
    let same_view = verify_development_selection_for_skill_content(
        &executor, &store, &req_s_id, &obs_s_id, &sel_s,
    )
    .await
    .unwrap();
    assert_eq!(
        same_view.projection_inputs[0]
            .parent_projection
            .instructions,
        same_view.projection_inputs[0]
            .candidate_projection
            .instructions
    );

    // V121.c: distinct content -> distinct projection digests and observable behavior difference.
    let p_low = persist_bundle(
        &store,
        &executor,
        &control.environment_digest,
        LOW,
        "dev-low",
    )
    .await;
    let c_high = persist_bundle(
        &store,
        &executor,
        &control.environment_digest,
        HIGH,
        "dev-high",
    )
    .await;
    let (_req_d, rep_d, sel_d, req_d_id, obs_d_id) = run_projection_pair(
        &store, &executor, &grader, &control, &p_low, &c_high, "diff",
    )
    .await;
    let diff_view = verify_development_selection_for_skill_content(
        &executor, &store, &req_d_id, &obs_d_id, &sel_d,
    )
    .await
    .unwrap();
    assert_ne!(
        diff_view.projection_inputs[0].parent_request_projection_digest,
        diff_view.projection_inputs[0].candidate_request_projection_digest
    );
    assert_eq!(
        sel_d.decision,
        DevelopmentSelectionDecision::AcceptCandidate
    );

    // V121.d: production Active pointer untouched during entire development run.
    {
        let mut s = store.session().await.unwrap();
        let ptr: Value = s
            .need(&admin, "artifact", "profile-pointer-prod")
            .await
            .unwrap();
        assert_eq!(ptr["active_release_id"], "rel-prod-1");
        assert_eq!(ptr["active_bundle_digest"], d("prod-active-bundle"));
        assert_eq!(ptr["epoch"], 7);
        s.commit().await.unwrap();
    }

    // V121.b: 4 tamper fixtures on persisted candidate execution receipt must all fail closed.
    let cand_exec_id = rep_d.results[0].candidate_execution_id.clone();
    let cand_storage_id = storage_id(EXECUTION_RECEIPT_KIND, &cand_exec_id).unwrap();
    let original_envelope: Value = {
        let mut s = store.session().await.unwrap();
        let v = s.need(&admin, "artifact", &cand_storage_id).await.unwrap();
        s.commit().await.unwrap();
        v
    };
    let loaded = load_config_projection_execution_receipt(&store, &executor, &cand_exec_id)
        .await
        .unwrap();
    let original_proj_digest = loaded.request_projection_digest.clone();

    type TamperCase = (&'static str, Box<dyn Fn(&mut Value)>);
    let tamper_cases: Vec<TamperCase> = vec![
        (
            "candidate_replaced_with_active",
            Box::new(|env: &mut Value| {
                env["payload"]["bundle_digest"] = json!(d("prod-active-bundle"));
            }),
        ),
        (
            "candidate_replaced_with_zero_skill_baseline",
            Box::new(|env: &mut Value| {
                env["payload"]["request_projection"]["instructions"] = json!("");
            }),
        ),
        (
            "projection_truncated",
            Box::new(|env: &mut Value| {
                env["payload"]["request_projection"]["instructions"] =
                    json!("config_precedence.v1: hig");
            }),
        ),
        (
            "projection_digest_missing_or_mismatched",
            Box::new(move |env: &mut Value| {
                assert!(!original_proj_digest.is_empty());
                env["payload"]["request_projection_digest"] = json!(d("forged-projection-digest"));
            }),
        ),
    ];

    for (label, mutate) in tamper_cases {
        let mut tampered = original_envelope.clone();
        mutate(&mut tampered);
        {
            let mut s = store.session().await.unwrap();
            s.put(
                &admin,
                "artifact",
                &cand_storage_id,
                admin.actor(),
                &tampered,
            )
            .await
            .unwrap();
            s.commit().await.unwrap();
        }
        let err =
            verify_skill_content_development_evidence(&executor, &store, &req_d_id, &obs_d_id)
                .await
                .unwrap_err();
        assert!(
            matches!(
                err,
                Error::Conflict(_) | Error::Invalid(_) | Error::Forbidden
            ),
            "{label}: expected fail-closed tamper refusal, got {err:?}"
        );
        // Restore original before next tamper case.
        let mut s = store.session().await.unwrap();
        s.put(
            &admin,
            "artifact",
            &cand_storage_id,
            admin.actor(),
            &original_envelope,
        )
        .await
        .unwrap();
        s.commit().await.unwrap();
    }
    verify_skill_content_development_evidence(&executor, &store, &req_d_id, &obs_d_id)
        .await
        .unwrap();
}

#[tokio::test]
async fn v122a_hs01_probe_compose_enable_disable_default_off_and_zero_index_coupling() {
    let (_dir, store, admin, executor, _grader) = setup_base_store().await;
    let dispatcher = ManagementDispatcher::new(store.clone(), vec![admin.clone()]).unwrap();
    let reg = sample_registration();

    // 1. Default OFF before any enablement fact.
    assert!(matches!(
        require_probe_compose_enabled(&admin, &store, &reg).await,
        Err(Error::Forbidden)
    ));

    // Unregistered / wrong first_round_conditions refused.
    let mut bad_reg = reg.clone();
    bad_reg.first_round_conditions.push("D".into());
    assert!(bad_reg.validate().is_err());

    // Register an identity_only control to test explicit rejection.
    let id_control = register_identity_only_control(&store, &admin).await;

    let valid_enable_payload = |key: &str, runner_digest: &str| {
        json!(DevelopmentProbeComposeEnableRequest {
            schema_version: DEVELOPMENT_PROBE_COMPOSE_ENABLE_SCHEMA.into(),
            request_key: key.into(),
            e07_record_id: "E07.ag182_rerun_controller_acceptance".into(),
            plan_sha256: PLAN_SHA256.into(),
            runner_contract_digest: runner_digest.into(),
            implementation_version: "probe_compose_v1".into(),
            max_candidates_per_step: 4,
            repeat_count: 2,
            budget_cap_micros: 1000,
            ledger_entry: "ledger-2026-12-16-enable-pc".into(),
        })
    };

    // 2. Reject invalid enable requests BEFORE job creation (zero jobs written):
    assert!(matches!(
        dispatcher
            .submit(
                &executor,
                "development.probe_compose.enable",
                valid_enable_payload("non-admin", &config_projection_runner_digest().unwrap()),
            )
            .await,
        Err(Error::Forbidden)
    ));
    assert!(
        dispatcher
            .submit(
                &admin,
                "development.probe_compose.enable",
                json!({
                    "schema_version": DEVELOPMENT_PROBE_COMPOSE_ENABLE_SCHEMA,
                    "request_key": "missing-ledger",
                    "e07_record_id": "E07.ag182_rerun_controller_acceptance",
                    "plan_sha256": PLAN_SHA256,
                    "runner_contract_digest": config_projection_runner_digest().unwrap(),
                    "implementation_version": "probe_compose_v1",
                    "max_candidates_per_step": 4,
                    "repeat_count": 2,
                    "budget_cap_micros": 1000
                }),
            )
            .await
            .is_err()
    );
    assert!(
        dispatcher
            .submit(
                &admin,
                "development.probe_compose.enable",
                valid_enable_payload("unreg-runner", &d("unregistered-runner")),
            )
            .await
            .is_err()
    );
    let id_err = dispatcher
        .submit(
            &admin,
            "development.probe_compose.enable",
            valid_enable_payload("id-only-runner", &id_control.runner_digest),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(id_err, Error::Invalid(ref msg) if msg.contains("identity_only")),
        "{id_err:?}"
    );
    {
        let mut s = store.session().await.unwrap();
        let jobs: Vec<Value> = s.list(&admin, "job").await.unwrap();
        assert!(
            jobs.is_empty(),
            "failed enable attempts must write zero jobs"
        );
        s.commit().await.unwrap();
    }

    // 3. Register a live projection_consumed control -> enable succeeds -> C_probe_compose active!
    let _proj_ctrl = register_projection_control(
        &store,
        &admin,
        "proj-enable-ctrl",
        "fam-enable",
        "E",
        vec!["source-dev-1".into()],
    )
    .await;
    let runner_digest = config_projection_runner_digest().unwrap();
    let submitted = dispatcher
        .submit(
            &admin,
            "development.probe_compose.enable",
            valid_enable_payload("enable-1", &runner_digest),
        )
        .await
        .unwrap();
    let state = wait_terminal(&dispatcher, &admin, submitted.identity().id).await;
    assert_eq!(state, ManagementJobState::Succeeded);

    let active = require_probe_compose_enabled(&admin, &store, &reg)
        .await
        .unwrap();
    assert_eq!(active.runner_contract_digest, runner_digest);
    assert_eq!(active.ledger_entry, "ledger-2026-12-16-enable-pc");

    // Registration exceeding enabled caps is refused.
    let mut over_cap = reg.clone();
    over_cap.max_candidates_per_step = 5;
    assert!(matches!(
        require_probe_compose_enabled(&admin, &store, &over_cap).await,
        Err(Error::Conflict(_))
    ));

    // 4. Disable transitions back to OFF immediately (ordered by monotonic audit.seq).
    let dis = dispatcher
        .submit(
            &admin,
            "development.probe_compose.disable",
            json!(DevelopmentProbeComposeDisableRequest {
                schema_version: DEVELOPMENT_PROBE_COMPOSE_DISABLE_SCHEMA.into(),
                request_key: "disable-1".into(),
                reason: "e07 record withdrawn pending recheck".into(),
                ledger_entry: Some("ledger-2026-12-16-disable-pc".into()),
                withdrawn_record_id: Some("E07.ag182_rerun_controller_acceptance".into()),
            }),
        )
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&dispatcher, &admin, dis.identity().id).await,
        ManagementJobState::Succeeded
    );
    assert!(matches!(
        require_probe_compose_enabled(&admin, &store, &reg).await,
        Err(Error::Forbidden)
    ));

    // 5. Re-enable, then revoke the bound control's source run -> fails closed immediately!
    let re = dispatcher
        .submit(
            &admin,
            "development.probe_compose.enable",
            valid_enable_payload("enable-2", &runner_digest),
        )
        .await
        .unwrap();
    assert_eq!(
        wait_terminal(&dispatcher, &admin, re.identity().id).await,
        ManagementJobState::Succeeded
    );
    require_probe_compose_enabled(&admin, &store, &reg)
        .await
        .unwrap();

    let status = LifecycleStore::begin_revoke(
        &admin,
        &store,
        TypedObjectRef {
            kind: "run".into(),
            id: "source-dev-1".into(),
        },
        "source revoked for V122.a test",
        200,
    )
    .await
    .unwrap();
    let _ = LifecycleStore::cleanup_step(&admin, &store, &status.job_id, 64, 201)
        .await
        .unwrap();
    assert!(matches!(
        require_probe_compose_enabled(&admin, &store, &reg).await,
        Err(Error::Forbidden)
    ));
}

#[tokio::test]
async fn v122b_c_g_hs02_cluster_disjointness_sibling_diversity_and_531_compilation() {
    let reg = sample_registration();
    let probe_manifest = DevelopmentManifest::build(
        "probe-gen-manifest",
        vec![DevelopmentTask {
            id: "probe-t1".into(),
            parent_family: "cluster-probe-a".into(),
            input_digest: d("pt1"),
        }],
    )
    .unwrap();
    let sel_manifest = DevelopmentManifest::build(
        "dev-sel-manifest",
        vec![DevelopmentTask {
            id: "sel-t1".into(),
            parent_family: "cluster-sel-b".into(),
            input_digest: d("st1"),
        }],
    )
    .unwrap();
    let formal = BTreeSet::from(["cluster-formal-z".to_string()]);
    let prior = BTreeSet::from(["cluster-prior-p".to_string()]);

    validate_probe_selection_partition(&probe_manifest, &sel_manifest, &formal, &prior).unwrap();

    let overlapping_sel = DevelopmentManifest::build(
        "bad-sel",
        vec![DevelopmentTask {
            id: "sel-overlap".into(),
            parent_family: "cluster-probe-a".into(),
            input_digest: d("st2"),
        }],
    )
    .unwrap();
    assert!(matches!(
        validate_probe_selection_partition(&probe_manifest, &overlapping_sel, &formal, &prior),
        Err(Error::Forbidden)
    ));

    let formal_overlap = BTreeSet::from(["cluster-probe-a".to_string()]);
    assert!(matches!(
        validate_probe_selection_partition(&probe_manifest, &sel_manifest, &formal_overlap, &prior),
        Err(Error::Forbidden)
    ));

    let prior_overlap = BTreeSet::from(["cluster-sel-b".to_string()]);
    assert!(matches!(
        validate_probe_selection_partition(&probe_manifest, &sel_manifest, &formal, &prior_overlap),
        Err(Error::Forbidden)
    ));

    // V122.c / V122.g / HS02: sibling diversity within fixed quota & per-sibling/composed §5.3.1 compilation.
    let incumbent = SkillSnapshot {
        content: "HEADER\nrule alpha\nrule beta\nFOOTER".into(),
        applicability: "dev".into(),
        counterexample: "none".into(),
        ..SkillSnapshot::empty()
    };
    let incumbent_digest = fingerprint(&incumbent).unwrap();
    let input_digest = skill_snapshot_digest(&incumbent).unwrap();
    let baseline_digest = d("safe-baseline");
    let ev_ref = EvidenceRef {
        id: "ev-1".into(),
        digest: d("ev-1"),
    };
    let trusted = TrustedEditContext::new(
        NS,
        "profile-dev",
        "skill-dev",
        "v1",
        &incumbent_digest,
        &baseline_digest,
        &incumbent,
        vec![ev_ref.clone()],
    )
    .unwrap();
    let evidence = EvidenceClosure {
        support: vec![ev_ref.clone()],
        counterexamples: vec![],
        dependencies: vec![ev_ref],
    };
    let make_batch = |edits: Vec<SkillTextEdit>| SkillEditBatch {
        schema_version: SKILL_EDIT_SCHEMA.into(),
        compiler_version: SKILL_EDIT_COMPILER_VERSION.into(),
        namespace: NS.into(),
        profile_id: "profile-dev".into(),
        skill_id: "skill-dev".into(),
        skill_version: "v1".into(),
        input_digest: input_digest.clone(),
        approved_parent_digest: incumbent_digest.clone(),
        safe_baseline_digest: baseline_digest.clone(),
        evidence: evidence.clone(),
        edits,
    };
    let replace = |old: &str, new: &str| {
        let start = incumbent.content.find(old).unwrap();
        SkillTextEdit {
            field: SkillTextField::Content,
            start,
            end: start + old.len(),
            expected_text_digest: hash(old.as_bytes()),
            exact_anchor: None,
            operation: TextEditOperation::Replace { text: new.into() },
        }
    };
    let protected = vec![ProtectedTextRange::new(
        SkillTextField::Content,
        0,
        6,
        hash(b"HEADER"),
    )];

    let sib_1 = SiblingCandidateProposalV1 {
        sibling_id: "sib-1".into(),
        failure_explanation_label: Some("parse-boundary".into()),
        incumbent_preimage_digest: incumbent_digest.clone(),
        batch: make_batch(vec![replace("rule alpha", "rule alpha_v2")]),
    };
    let sib_2 = SiblingCandidateProposalV1 {
        sibling_id: "sib-2".into(),
        failure_explanation_label: Some("ordering-tie".into()),
        incumbent_preimage_digest: incumbent_digest.clone(),
        batch: make_batch(vec![replace("rule beta", "rule beta_v2")]),
    };
    let composed = ComposedCandidateInputV1 {
        incumbent_preimage_digest: incumbent_digest.clone(),
        unassessed_fragment_count: 0,
        batch: make_batch(vec![
            replace("rule alpha", "rule alpha_v2"),
            replace("rule beta", "rule beta_v2"),
        ]),
    };
    let round = compile_probe_compose_round(
        &reg,
        &incumbent,
        &trusted,
        &protected,
        12,
        &[sib_1.clone(), sib_2.clone()],
        &composed,
    )
    .unwrap();
    assert_eq!(round.sibling_edits.len(), 2);
    assert!(round.composed_edit.output.content.contains("rule alpha_v2"));
    assert!(round.composed_edit.output.content.contains("rule beta_v2"));

    // Negative 1: sibling with different preimage rejected.
    let mut bad_pre = sib_1.clone();
    bad_pre.incumbent_preimage_digest = d("other-incumbent");
    assert!(
        compile_probe_compose_round(
            &reg,
            &incumbent,
            &trusted,
            &protected,
            12,
            &[bad_pre],
            &composed,
        )
        .is_err()
    );

    // Negative 2: split unassessed fragments rejected.
    let mut bad_frag = composed.clone();
    bad_frag.unassessed_fragment_count = 1;
    assert!(
        compile_probe_compose_round(
            &reg,
            &incumbent,
            &trusted,
            &protected,
            12,
            std::slice::from_ref(&sib_1),
            &bad_frag,
        )
        .is_err()
    );

    // Negative 3: touching protected range rejected.
    let mut bad_prot = composed.clone();
    bad_prot.batch = make_batch(vec![replace("HEADER", "HACKED")]);
    assert!(
        compile_probe_compose_round(
            &reg,
            &incumbent,
            &trusted,
            &protected,
            12,
            std::slice::from_ref(&sib_1),
            &bad_prot,
        )
        .is_err()
    );

    // Negative 4: > 4096 changed bytes on sibling OR composed rejected (V122.g).
    let mut big_sib = sib_1.clone();
    big_sib.batch = make_batch(vec![replace("rule alpha", &"x".repeat(4200))]);
    assert!(
        compile_probe_compose_round(
            &reg,
            &incumbent,
            &trusted,
            &protected,
            12,
            &[big_sib],
            &composed,
        )
        .is_err()
    );
    let mut big_comp = composed.clone();
    big_comp.batch = make_batch(vec![replace("rule alpha", &"y".repeat(4200))]);
    assert!(
        compile_probe_compose_round(
            &reg,
            &incumbent,
            &trusted,
            &protected,
            12,
            std::slice::from_ref(&sib_1),
            &big_comp,
        )
        .is_err()
    );

    // Negative 5: exceeding fixed candidate quota or node cap rejected.
    let mut sib_3 = sib_1.clone();
    sib_3.sibling_id = "sib-3".into();
    let mut sib_4 = sib_2.clone();
    sib_4.sibling_id = "sib-4".into();
    assert!(
        compile_probe_compose_round(
            &reg,
            &incumbent,
            &trusted,
            &protected,
            12,
            &[sib_1.clone(), sib_2.clone(), sib_3, sib_4],
            &composed,
        )
        .is_err()
    );
    assert!(
        compile_probe_compose_round(
            &reg,
            &incumbent,
            &trusted,
            &protected,
            1,
            &[sib_1.clone(), sib_2.clone()],
            &composed,
        )
        .is_err()
    );

    // Re-expression against approved parent P before release succeeds.
    let reexpressed = reexpress_candidate_against_approved_parent(
        &incumbent,
        &trusted,
        &composed.batch,
        &protected,
    )
    .unwrap();
    assert_eq!(
        reexpressed.output.content,
        round.composed_edit.output.content
    );
}

#[tokio::test]
async fn v122d_g_hs03_hs04_observation_isolation_history_budget_and_revocation_closure() {
    let _workspace_gate = CONFIG_WORKSPACE_TEST_GATE.lock().await;
    let (_dir, store, admin, executor, grader) = setup_base_store().await;

    // 1. HS03: MergeRecord backward-compat + probe_observations never auto-delete NoObservedEffect.
    let trace = trace_source("source-dev-1", "fam-dev").trace;
    let batches = vec![ReflectionBatch {
        id: "batch-1".into(),
        kind: ReflectionBatchKind::Success,
        independent_parent_families: BTreeSet::from([trace.parent_family.clone()]),
        source_closure: vec![EvidenceRef {
            id: trace.run_id.clone(),
            digest: trace.source_digest.clone(),
        }],
        traces: vec![trace.clone()],
    }];
    let ev_ref = batches[0].source_closure[0].clone();
    let suggestions = vec![
        EditSuggestion {
            id: "sug-1".into(),
            hypothesis: "keep helped edit".into(),
            batch_ids: vec![batches[0].id.clone()],
            support: vec![ev_ref.clone()],
            counterexamples: vec![],
            dependencies: vec![ev_ref.clone()],
            edit: SkillTextEdit {
                field: SkillTextField::Content,
                start: 0,
                end: 1,
                expected_text_digest: hash(b"a"),
                exact_anchor: None,
                operation: TextEditOperation::Replace { text: "b".into() },
            },
        },
        EditSuggestion {
            id: "sug-2".into(),
            hypothesis: "keep no_observed_effect edit".into(),
            batch_ids: vec![batches[0].id.clone()],
            support: vec![ev_ref.clone()],
            counterexamples: vec![],
            dependencies: vec![ev_ref.clone()],
            edit: SkillTextEdit {
                field: SkillTextField::Content,
                start: 2,
                end: 3,
                expected_text_digest: hash(b"c"),
                exact_anchor: None,
                operation: TextEditOperation::Replace { text: "d".into() },
            },
        },
    ];
    let plain =
        merge_suggestions(&batches, &suggestions, &["sug-1".into(), "sug-2".into()]).unwrap();
    let plain_json = serde_json::to_value(&plain).unwrap();
    assert!(plain_json.get("probe_observations").is_none());

    let obs = vec![
        EditProbeObservationV1 {
            suggestion_id: "sug-1".into(),
            verdict: EditProbeVerdict::Helped,
            evidence_refs: vec![ev_ref.clone()],
            uncertainty: Some(ExperienceUncertainty::Medium),
            note: "improved probe cluster".into(),
        },
        EditProbeObservationV1 {
            suggestion_id: "sug-2".into(),
            verdict: EditProbeVerdict::NoObservedEffect,
            evidence_refs: vec![ev_ref.clone()],
            uncertainty: Some(ExperienceUncertainty::Unverified),
            note: "neutral on probe cluster; must not be auto-deleted".into(),
        },
    ];
    let with_obs = build_probe_merge_record(
        &batches,
        &suggestions,
        &["sug-1".into(), "sug-2".into()],
        obs.clone(),
    )
    .unwrap();
    assert_eq!(
        with_obs.edits.len(),
        2,
        "no_observed_effect edit must NOT be auto-deleted"
    );
    assert_eq!(with_obs.probe_observations.len(), 2);

    // 2. HS04 (Q-45 Option B): OptimizationHistoryEntry carries ONLY `probe_observations`
    //    with explicit provenance `evidence_refs` + `uncertainty`, zero `cue`/`lesson` fields,
    //    enforcing DataUse::Development + 16 KiB UTF-8 budget + revocation closure edges.
    let hist = OptimizationHistoryEntry {
        entry_id: "hist-hs04-1".into(),
        sequence: 1,
        parent_digest: d("approved-p"),
        environment_digest: d("env-h"),
        task_family: "fam-dev".into(),
        source_watermark: 1,
        input_digest: d("in-1"),
        patch_digest: d("patch-1"),
        evidence_digest: d("ev-digest"),
        outcome: HistoryOutcome::DevelopmentImprovement,
        deterministic_error: false,
        data_use: DataUse::Development,
        summary: "probe compose observation + provenance/uncertainty binding".into(),
        probe_observations: obs.clone(),
    };
    hist.validate_extensions().unwrap();
    assert!(hist.utf8_budget_bytes().unwrap() > hist.summary.len());

    // HS04 negative guards:
    // (a) Confounded + Low uncertainty rejected;
    let bad_confounded = EditProbeObservationV1 {
        suggestion_id: "sug-1".into(),
        verdict: EditProbeVerdict::Confounded,
        evidence_refs: vec![ev_ref.clone()],
        uncertainty: Some(ExperienceUncertainty::Low),
        note: "invalid confounded low uncertainty".into(),
    };
    assert!(matches!(bad_confounded.validate(), Err(Error::Invalid(_))));
    // (b) Missing uncertainty in OptimizationHistoryEntry.probe_observations rejected;
    let mut missing_unc = hist.clone();
    missing_unc.probe_observations[0].uncertainty = None;
    assert!(matches!(
        missing_unc.validate_extensions(),
        Err(Error::Invalid(_))
    ));
    // (c) Q-45 prohibition: injecting `cue`, `lesson`, or `experience` MUST fail closed via deny_unknown_fields.
    let hist_json = serde_json::to_value(&hist).unwrap();
    for forbidden_key in ["cue", "lesson", "experience"] {
        let mut mutated = hist_json.clone();
        mutated[forbidden_key] = json!("forbidden-q45");
        assert!(
            serde_json::from_value::<OptimizationHistoryEntry>(mutated).is_err(),
            "OptimizationHistoryEntry must reject forbidden field {forbidden_key}"
        );
    }
    let obs_json = serde_json::to_value(&obs[0]).unwrap();
    for forbidden_key in ["cue", "lesson", "experience"] {
        let mut mutated = obs_json.clone();
        mutated[forbidden_key] = json!("forbidden-q45");
        assert!(
            serde_json::from_value::<EditProbeObservationV1>(mutated).is_err(),
            "EditProbeObservationV1 must reject forbidden field {forbidden_key}"
        );
    }
    // (d) Empty `probe_observations` is omitted for byte-identical backward compatibility.
    let mut empty_hist = hist.clone();
    empty_hist.probe_observations.clear();
    let empty_hist_json = serde_json::to_value(&empty_hist).unwrap();
    assert!(empty_hist_json.get("probe_observations").is_none());
    assert_eq!(
        empty_hist.utf8_budget_bytes().unwrap(),
        empty_hist.summary.len()
    );

    let mut formal_hist = hist.clone();
    formal_hist.data_use = DataUse::AcceptanceEpoch;
    assert!(matches!(
        formal_hist.validate_extensions(),
        Err(Error::Forbidden)
    ));

    let selected = select_optimization_history(
        std::slice::from_ref(&hist),
        HistoryQuery {
            parent_digest: &hist.parent_digest,
            environment_digest: &hist.environment_digest,
            task_family: &hist.task_family,
            source_watermark: 1,
        },
    )
    .unwrap();
    assert_eq!(selected.len(), 1);

    // Persist into ExplorationWorld via PersistentCoordinator::record_history, then revoke source-dev-1.
    let coordinator = PersistentCoordinator::new(store.clone(), admin.clone(), "admin").unwrap();
    let parent_skill = d("parent-skill");
    let parent_bundle = d("parent-bundle");
    let model = d("model");
    let tools = d("tools");
    let grader_dig = d("grader");
    let rules = d("rules");
    let context_signature = fingerprint(&(
        &parent_skill,
        &parent_bundle,
        &hist.environment_digest,
        &model,
        &tools,
        &grader_dig,
        &rules,
        1u64,
    ))
    .unwrap();
    let world = ExplorationWorldV1 {
        schema_version: ExplorationWorldV1::SCHEMA.into(),
        id: "world-hs04".into(),
        approved_parent_digest: hist.parent_digest.clone(),
        context_signature,
        parent_skill_digest: parent_skill,
        parent_bundle_digest: parent_bundle,
        environment_digest: hist.environment_digest.clone(),
        model_digest: model,
        tools_digest: tools,
        grader_digest: grader_dig,
        rules_digest: rules,
        source_watermark: 1,
        caps: ExplorationCapsV1::online(),
        policy: ElasticPolicyV1::default(),
        simulation: SimulationContext::Online { fixed_seed: 7 },
        root_opportunities: vec![RootOpportunity {
            root_slot: 1,
            branch_seq: 1,
            action_seq: 1,
            estimated_cost_upper_micros: 10,
        }],
        dependencies: vec![ExplorationDependency {
            kind: "run".into(),
            id: "source-dev-1".into(),
        }],
        successor_cost_upper_micros: 10,
        initial_baseline_quality_micros: 500_000,
        remaining_root_micros: 1_000,
        remaining_recovery_dispatches: 1,
        state: WorldState::Collecting,
        node_ids: vec![],
        dispatch_ids: vec![],
        history_ids: vec![],
        current_branch_seq: None,
        current_branch_focus_actions: 0,
        decision_round: 0,
        waits: vec![],
    };
    coordinator.register_world(world).await.unwrap();
    coordinator
        .record_history("world-hs04", hist.clone())
        .await
        .unwrap();

    // 3. V122.d & V122.g: verify_selection_score_isolation rejects probe manifest/request & forged grader receipts.
    let proj_control = register_projection_control(
        &store,
        &admin,
        "proj-iso",
        "fam-sel-iso",
        "E",
        vec!["source-dev-1".into()],
    )
    .await;
    let p_low = persist_bundle(
        &store,
        &executor,
        &proj_control.environment_digest,
        LOW,
        "iso-p",
    )
    .await;
    let c_high = persist_bundle(
        &store,
        &executor,
        &proj_control.environment_digest,
        HIGH,
        "iso-c",
    )
    .await;
    let (sel_req, sel_rep, sel_dec, sel_req_id, sel_obs_id) = run_projection_pair(
        &store,
        &executor,
        &grader,
        &proj_control,
        &p_low,
        &c_high,
        "iso",
    )
    .await;

    let probe_manifest = DevelopmentManifest::build(
        "probe-only-manifest",
        vec![DevelopmentTask {
            id: "probe-only-t1".into(),
            parent_family: "fam-probe-only".into(),
            input_digest: d("probe-only-in"),
        }],
    )
    .unwrap();
    let probe_req_ids = BTreeSet::from(["req-probe-1".to_string()]);

    verify_selection_score_isolation(
        &executor,
        &store,
        &probe_manifest,
        &sel_req.manifest,
        &probe_req_ids,
        &sel_req_id,
        &sel_obs_id,
        &sel_dec,
        &sel_rep,
    )
    .await
    .unwrap();

    let mut probe_as_sel = sel_dec.clone();
    probe_as_sel.manifest_digest = probe_manifest.digest.clone();
    assert!(matches!(
        verify_selection_score_isolation(
            &executor,
            &store,
            &probe_manifest,
            &sel_req.manifest,
            &probe_req_ids,
            &sel_req_id,
            &sel_obs_id,
            &probe_as_sel,
            &sel_rep,
        )
        .await,
        Err(Error::Forbidden)
    ));

    let mut probe_req_sel = sel_dec.clone();
    probe_req_sel.request_id = "req-probe-1".into();
    assert!(matches!(
        verify_selection_score_isolation(
            &executor,
            &store,
            &probe_manifest,
            &sel_req.manifest,
            &probe_req_ids,
            &sel_req_id,
            &sel_obs_id,
            &probe_req_sel,
            &sel_rep,
        )
        .await,
        Err(Error::Forbidden)
    ));

    let forged_rep = DevelopmentRunReport {
        results: vec![PairedTaskResult {
            grader_receipt_digest: d("forged-grader-receipt"),
            ..sel_rep.results[0].clone()
        }],
        ..sel_rep.clone()
    };
    let mut forged_obs_fact: StageFact = {
        let mut s = store.session().await.unwrap();
        let f = s.need(&admin, "artifact", &sel_obs_id).await.unwrap();
        s.commit().await.unwrap();
        f
    };
    forged_obs_fact.payload = serde_json::to_value(&forged_rep).unwrap();
    {
        let mut s = store.session().await.unwrap();
        s.put(
            &admin,
            "artifact",
            "forged-obs",
            admin.actor(),
            &forged_obs_fact,
        )
        .await
        .unwrap();
        s.commit().await.unwrap();
    }
    assert!(
        verify_selection_score_isolation(
            &executor,
            &store,
            &probe_manifest,
            &sel_req.manifest,
            &probe_req_ids,
            &sel_req_id,
            "forged-obs",
            &sel_dec,
            &forged_rep,
        )
        .await
        .is_err()
    );

    // 4. HS04 revocation closure: revoking source-dev-1 cascades via LifecycleStore to redact history entry.
    let mut status = LifecycleStore::begin_revoke(
        &admin,
        &store,
        TypedObjectRef {
            kind: "run".into(),
            id: "source-dev-1".into(),
        },
        "revoke source for HS04 closure",
        300,
    )
    .await
    .unwrap();
    for now in 301..330 {
        if status.state == CleanupState::Complete {
            break;
        }
        status = LifecycleStore::cleanup_step(&admin, &store, &status.job_id, 64, now)
            .await
            .unwrap();
    }
    assert_eq!(status.state, CleanupState::Complete);
    let hist_storage_id = format!(
        "e09-{}",
        fingerprint(&("optimization_history_v1", "hist-hs04-1")).unwrap()
    );
    let mut s = store.session().await.unwrap();
    let stored: Value = s.need(&admin, "artifact", &hist_storage_id).await.unwrap();
    assert_eq!(stored["schema_version"], "rsia.redacted.v1");
    s.commit().await.unwrap();
}

#[tokio::test]
async fn v122e_f_g_hs08_four_stage_budget_merge_exclusivity_and_complete_denominator() {
    let (_dir, store, admin, executor, _grader) = setup_base_store().await;
    let reg = sample_registration();

    // 1. V122.e: all 4 allowed stages with injected post-dispatch faults settle Uncertain
    //    (each in its own root billing scope so W_online=1 concurrency blocks unreconciled calls
    //    without preventing us from verifying all 4 fault classes); pre-dispatch cancel settles
    //    Cancelled; zero calls in candidate_generation.
    let stage_faults = [
        (
            "scope-refl-timeout",
            ProbeComposeBudgetStage::SiblingProposalReflection,
            "pc-refl-timeout",
            ProbeComposeCallOutcome::TimeoutAfterDispatch,
            BudgetCallState::Uncertain,
        ),
        (
            "scope-merge-invalid",
            ProbeComposeBudgetStage::ComposeMerge,
            "pc-merge-invalid-json",
            ProbeComposeCallOutcome::InvalidJsonAfterDispatch,
            BudgetCallState::Uncertain,
        ),
        (
            "scope-exec-cancel",
            ProbeComposeBudgetStage::ProbeOrSelectionExecution,
            "pc-exec-cancel-after",
            ProbeComposeCallOutcome::CancelledAfterDispatch,
            BudgetCallState::Uncertain,
        ),
        (
            "scope-score-missing",
            ProbeComposeBudgetStage::ProbeOrSelectionScoring,
            "pc-score-missing-cost",
            ProbeComposeCallOutcome::MissingCostAfterDispatch,
            BudgetCallState::Uncertain,
        ),
        (
            SCOPE,
            ProbeComposeBudgetStage::SiblingProposalReflection,
            "pc-refl-cancel-before",
            ProbeComposeCallOutcome::CancelledBeforeDispatch,
            BudgetCallState::Cancelled,
        ),
        (
            SCOPE,
            ProbeComposeBudgetStage::ProbeOrSelectionExecution,
            "pc-exec-finalized",
            ProbeComposeCallOutcome::Finalized(UsageCharge {
                amount_micros: 5,
                currency: "USD".into(),
                pricing_version: "local-zero-v1".into(),
                provider_request_id: "prov-req-1".into(),
                usage_record_id: "usage-rec-1".into(),
                output_digest: Some(d("pc-exec-out")),
            }),
            BudgetCallState::Finalized,
        ),
    ];

    for (idx, (scope, stage, call_id, outcome, expected_state)) in
        stage_faults.into_iter().enumerate()
    {
        if scope != SCOPE {
            store
                .authorize_root_budget(
                    &admin,
                    &RootBudgetAuthorization {
                        root_budget_id: format!("root-{scope}"),
                        billing_scope: scope.into(),
                        allowed_namespaces: vec![NS.into()],
                        currency: "USD".into(),
                        pricing_version: "local-zero-v1".into(),
                        payment_subject: "software-fixture".into(),
                        authorization_receipt_digest: d(scope),
                        per_call_cap_micros: 50,
                        total_limit_micros: 1000,
                        created_at: 1,
                    },
                )
                .await
                .unwrap();
        }
        let now = 500 + (idx as i64) * 10;
        let rec = settle_probe_compose_budget_call(
            &executor,
            &store,
            stage,
            scope,
            call_id,
            "ep-v122e",
            &d(call_id),
            10,
            &format!("lease-{call_id}"),
            now + 100,
            now,
            outcome,
        )
        .await
        .unwrap();
        assert_eq!(rec.state, expected_state, "{call_id}");
        assert_ne!(
            rec.stage,
            evo_storage::budget::BudgetStage::CandidateGeneration
        );
    }

    // Re-reserving an uncertain call with its stage idempotency key does NOT re-dispatch or reset quota,
    // and its reserved max_cost_micros remains encumbered until explicit reconciliation.
    let replayed_uncertain = store
        .reserve_budget_call(
            &executor,
            &evo_storage::budget::BudgetCallReservation {
                billing_scope: "scope-refl-timeout".into(),
                call_id: "pc-refl-timeout".into(),
                dispatch_group_id: "ep-v122e".into(),
                stage: evo_storage::budget::BudgetStage::Reflection,
                actual_input_digest: d("pc-refl-timeout"),
                request_artifact: None,
                max_cost_micros: 10,
                lease_token: "lease-pc-refl-timeout".into(),
                lease_until: 700,
                now: 590,
            },
        )
        .await
        .unwrap();
    assert_eq!(replayed_uncertain.state, BudgetCallState::Uncertain);
    assert_eq!(replayed_uncertain.reserved_micros, 10);
    // Attempting begin_budget_dispatch again on an Uncertain call NEVER re-dispatches
    // (returns new_dispatch = false while preserving Uncertain state and encumbered quota).
    let replay_dispatch = store
        .begin_budget_dispatch(
            &executor,
            &evo_storage::budget::BudgetCallFence {
                billing_scope: "scope-refl-timeout".into(),
                call_id: "pc-refl-timeout".into(),
                actual_input_digest: d("pc-refl-timeout"),
                lease_token: "lease-pc-refl-timeout".into(),
                lease_epoch: replayed_uncertain.lease_epoch,
                now: 591,
            },
        )
        .await
        .unwrap();
    assert!(!replay_dispatch.new_dispatch);
    assert_eq!(replay_dispatch.call.state, BudgetCallState::Uncertain);
    assert_eq!(replay_dispatch.call.reserved_micros, 10);

    // Confirm all recorded calls have non-CandidateGeneration stages.
    for (scope, call_id) in [
        ("scope-refl-timeout", "pc-refl-timeout"),
        ("scope-merge-invalid", "pc-merge-invalid-json"),
        ("scope-exec-cancel", "pc-exec-cancel-after"),
        ("scope-score-missing", "pc-score-missing-cost"),
        (SCOPE, "pc-refl-cancel-before"),
        (SCOPE, "pc-exec-finalized"),
    ] {
        let call = store
            .budget_call(&executor, scope, call_id)
            .await
            .unwrap()
            .unwrap();
        assert_ne!(
            call.stage,
            evo_storage::budget::BudgetStage::CandidateGeneration
        );
    }

    // 2. V122.e & V122.g: per-step merge/compose mutual exclusion in BOTH directions.
    assert!(
        claim_step_merge_slot(
            &executor,
            &store,
            "ep-excl",
            1,
            StepMergeOwner::StandardMerge,
            "merge-k1",
            &d("m1"),
        )
        .await
        .unwrap()
    );
    assert!(
        !claim_step_merge_slot(
            &executor,
            &store,
            "ep-excl",
            1,
            StepMergeOwner::StandardMerge,
            "merge-k1",
            &d("m1"),
        )
        .await
        .unwrap()
    );
    assert!(matches!(
        claim_step_merge_slot(
            &executor,
            &store,
            "ep-excl",
            1,
            StepMergeOwner::ProbeCompose,
            "compose-k1",
            &d("c1"),
        )
        .await,
        Err(Error::Conflict(_))
    ));

    assert!(
        claim_step_merge_slot(
            &executor,
            &store,
            "ep-excl",
            2,
            StepMergeOwner::ProbeCompose,
            "compose-k2",
            &d("c2"),
        )
        .await
        .unwrap()
    );
    assert!(matches!(
        claim_step_merge_slot(
            &executor,
            &store,
            "ep-excl",
            2,
            StepMergeOwner::ProbeCompose,
            "compose-k2-second",
            &d("c2b"),
        )
        .await,
        Err(Error::Conflict(_))
    ));
    assert!(matches!(
        claim_step_merge_slot(
            &executor,
            &store,
            "ep-excl",
            2,
            StepMergeOwner::StandardMerge,
            "merge-k2",
            &d("m2"),
        )
        .await,
        Err(Error::Conflict(_))
    ));

    // 3. V122.f & HS08: three controls, complete failure denominator, descriptive-only when feasibility unmet.
    let arm = |id: &str, cands: u32, scoring_failed: u64| ProbeComposeArmSummaryV1 {
        control_id: id.into(),
        candidate_count: cands,
        repeat_count: 2,
        task_count: 10,
        independent_cluster_count: 5,
        total_cost_micros: 120,
        denominator: CompleteFailureDenominatorV1 {
            planned_members: 10,
            scored_ok: 7 - scoring_failed,
            task_failed: 1,
            scoring_failed,
            no_change: 1,
            cancelled: 0,
            uncertain: 1,
        },
    };
    let report = ProbeComposeComparisonReportV1 {
        subcondition_id: "C_probe_compose".into(),
        probe_compose_arm: arm("c-probe-compose-arm", 3, 1),
        no_probe_direct_compose_control: arm("ctrl-no-probe-compose", 3, 0),
        probe_select_only_control: arm("ctrl-probe-select-only", 3, 1),
        fixed_budget_repeated_select_control: arm("ctrl-fixed-budget-repeat", 3, 0),
        compares_failure_explanation_vs_generic: true,
        feasibility_gate_passed: false,
        descriptive_only: true,
        consumes_research_family_budget: false,
        counts_as_mechanism_evolution_d: false,
        candidate_generation_stage_calls: 0,
        candidate_generation_stage_cost_micros: 0,
    };
    report.validate(&reg).unwrap();

    let mut dropped_denom = report.clone();
    dropped_denom.probe_compose_arm.denominator.scoring_failed = 0;
    assert!(matches!(
        dropped_denom.validate(&reg),
        Err(Error::Conflict(_))
    ));

    let mut unequal_cands = report.clone();
    unequal_cands
        .no_probe_direct_compose_control
        .candidate_count = 2;
    assert!(matches!(
        unequal_cands.validate(&reg),
        Err(Error::Conflict(_))
    ));

    let mut formal_claim = report.clone();
    formal_claim.descriptive_only = false;
    assert!(matches!(formal_claim.validate(&reg), Err(Error::Forbidden)));

    let mut family_budget = report.clone();
    family_budget.consumes_research_family_budget = true;
    assert!(matches!(
        family_budget.validate(&reg),
        Err(Error::Forbidden)
    ));

    let mut as_d = report.clone();
    as_d.counts_as_mechanism_evolution_d = true;
    assert!(matches!(as_d.validate(&reg), Err(Error::Forbidden)));

    let mut cg_booked = report;
    cg_booked.candidate_generation_stage_calls = 1;
    assert!(matches!(cg_booked.validate(&reg), Err(Error::Conflict(_))));
}
