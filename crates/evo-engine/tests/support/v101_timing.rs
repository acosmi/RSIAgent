//! Actual management consumers, scoped program fixtures and real persistent costs.
//! No external provider, OS isolation or real payment is claimed.
#[path = "trusted_compiler_inputs.rs"]
mod trusted_compiler_inputs;
use async_trait::async_trait;
use evo_core::contract::{HostCapabilities, ImproverPatch, SkillSnapshot};
use evo_core::evidence::{ExecutionAttestation, Purpose, SourceSelection, TaskOrigin};
use evo_core::optimization::{
    EditSuggestion, ModelRequest, ModelStage, OptimizationTrace, SkillFailureDiagnosis,
    SkillFailureKind, TraceOutcome,
};
use evo_core::skill_edit::{
    EvidenceClosure, EvidenceRef, SKILL_EDIT_COMPILER_VERSION, SKILL_EDIT_SCHEMA, SkillEditBatch,
    SkillTextEdit, SkillTextField, TextEditOperation, skill_snapshot_digest,
};
use evo_core::{Context, Error, Result, Role, Strategy, fingerprint, hash, now};
use evo_engine::broker::{
    BrokerConfig, ModelTransport, PersistentModelBroker, TransportCompletion,
};
use evo_engine::curriculum_profiles::RegisteredPureFunctionProfileV1;
use evo_engine::development::{
    DevelopmentControlV1, DevelopmentEvidenceScope, DevelopmentTaskSpecV1,
    RegisteredDevelopmentRunner, RegisteredTargetInputV1, register_development_control,
    registered_runner_digest,
};
use evo_engine::dispatch::{
    ManagementDispatcher, ManagementJobState, ManagementJobV2, OptimizationStepManagementRequest,
    VersionedManagementJob,
};
use evo_engine::evidence::{
    StoredRunRecord, StoredTraceAuthority, store_source_selection, store_trace_authority,
};
use evo_engine::formal_authority::CompilerInputRequest;
use evo_engine::model::ModelExecutionProvenance;
use evo_engine::optimization::{ManagementOptimizationRuntime, ManagementOptimizationSettings};
use evo_engine::streaming_evaluator::{FixedGraderMethod, FixedGraderSpec};
use evo_storage::budget::{
    BudgetCallRecord, BudgetCallState, RootBudgetAuthorization, UsageCharge,
};
use evo_storage::{Store, decode_management_job, sqlx};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

fn current(record: VersionedManagementJob) -> ManagementJobV2 {
    match record {
        VersionedManagementJob::V2(v) => v,
        VersionedManagementJob::V1(_) => panic!("expected real current producer"),
    }
}

async fn raw_record(store: &Store, ctx: &Context, id: &str) -> String {
    let mut s = store.session().await.unwrap();
    let row = s.object_row(ctx, "job", id).await.unwrap().unwrap();
    s.commit().await.unwrap();
    row.body
}

#[derive(Clone)]
struct Witness {
    call_id: String,
    group: String,
    dispatch_id: String,
    charge: UsageCharge,
}
#[derive(Clone)]
struct Gate {
    mode: u8,
    calls: Arc<AtomicUsize>,
    entered: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Semaphore>,
    witnesses: Arc<Mutex<Vec<Witness>>>,
}
impl Gate {
    fn new(mode: u8) -> Self {
        Self {
            mode,
            calls: Arc::new(AtomicUsize::new(0)),
            entered: Arc::new(tokio::sync::Notify::new()),
            release: Arc::new(tokio::sync::Semaphore::new(0)),
            witnesses: Arc::new(Mutex::new(Vec::new())),
        }
    }
}
#[async_trait]
impl ModelTransport for Gate {
    fn provenance(&self) -> Option<ModelExecutionProvenance> {
        Some(ModelExecutionProvenance::Fixture)
    }
    async fn execute(
        &self,
        request: &ModelRequest,
        dispatch_id: &str,
    ) -> Result<TransportCompletion> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let output = if self.mode == 0 {
            fixture_suggestion(request)?
        } else {
            "measured fixture work completed before link loss".into()
        };
        let charge = UsageCharge {
            amount_micros: 10,
            currency: "USD".into(),
            pricing_version: "price-v1".into(),
            provider_request_id: format!("fixture-provider-{}", request.request_id),
            usage_record_id: format!("fixture-usage-{}", request.request_id),
            output_digest: Some(hash(output.as_bytes())),
        };
        self.witnesses.lock().unwrap().push(Witness {
            call_id: request.request_id.clone(),
            group: request.episode_id.clone(),
            dispatch_id: dispatch_id.into(),
            charge: charge.clone(),
        });
        self.entered.notify_one();
        if self.mode != 0 {
            let permit = self.release.acquire().await.map_err(|_| Error::Internal)?;
            permit.forget();
            if self.mode == 2 {
                panic!("controlled fixture worker exits after actual dispatch");
            }
            return Err(Error::Internal);
        }
        Ok(TransportCompletion {
            response_id: format!("fixture-response-{}", request.request_id),
            provider_request_id: charge.provider_request_id,
            usage_record_id: charge.usage_record_id,
            actual_model_digest: request.model_digest.clone(),
            output,
            actual_cost_micros: charge.amount_micros,
            currency: charge.currency,
            pricing_version: charge.pricing_version,
        })
    }
}
fn fixture_suggestion(request: &ModelRequest) -> Result<String> {
    let source = request
        .source_closure
        .first()
        .ok_or(Error::NotFound)?
        .clone();
    let parent: SkillSnapshot = serde_json::from_str(
        &request
            .input
            .iter()
            .find(|p| p.label == "parent-skill")
            .ok_or(Error::NotFound)?
            .content,
    )
    .map_err(|_| Error::Internal)?;
    let (id, batch, field, start) = match request.stage {
        ModelStage::ReflectFailure => (
            "fix-rule",
            "reflection-failure",
            SkillTextField::Content,
            parent.content.len(),
        ),
        ModelStage::ReflectSuccess => (
            "preserve-rule",
            "reflection-success",
            SkillTextField::Applicability,
            parent.applicability.len(),
        ),
        _ => return Err(Error::Invalid("unexpected fixture stage".into())),
    };
    serde_json::to_string(&vec![EditSuggestion {
        id: id.into(),
        hypothesis: "bounded fixture hypothesis".into(),
        batch_ids: vec![batch.into()],
        support: vec![source.clone()],
        counterexamples: if request.stage == ModelStage::ReflectSuccess {
            vec![source.clone()]
        } else {
            vec![]
        },
        dependencies: vec![source],
        edit: SkillTextEdit {
            field,
            start,
            end: start,
            expected_text_digest: hash(b""),
            exact_anchor: None,
            operation: TextEditOperation::Insert {
                text: " [fixture]".into(),
            },
        },
    }])
    .map_err(|_| Error::Internal)
}
struct PaidFixture {
    _dir: tempfile::TempDir,
    path: PathBuf,
    store: Store,
    admin: Context,
    gate: Gate,
    dispatcher: ManagementDispatcher,
    request: Value,
}
async fn paid_fixture(mode: u8) -> PaidFixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("paid.sqlite3");
    let store = Store::open(&path).await.unwrap();
    let admin = Context::new("n", "admin", Role::Admin).unwrap();
    let host = Context::new("n", "host", Role::Host).unwrap();
    let journal = Context::new("n", "optimizer", Role::Worker).unwrap();
    let caps = HostCapabilities {
        available: BTreeSet::new(),
        granted: BTreeSet::new(),
    };
    let skill = SkillSnapshot {
        content: "old".into(),
        applicability: "applies".into(),
        counterexample: "counter".into(),
        required_capabilities: vec![],
        dependencies: vec![],
    };
    let originals = trusted_compiler_inputs::inputs(
        "n",
        "management-profile",
        skill,
        Strategy::default(),
        caps.clone(),
        &hash(b"environment"),
    );
    trusted_compiler_inputs::install(&store, &originals)
        .await
        .unwrap();
    let compiler = CompilerInputRequest {
        profile: originals.profile.clone(),
        search_parent: originals.root.skill.clone(),
        baseline: originals.frozen.baseline_skill.clone(),
        search_parent_strategy: originals.root.strategy.clone(),
        expected_parent_strategy_digest: None,
        baseline_strategy: originals.frozen.baseline_strategy.clone(),
        capabilities: caps,
        environment_digest: hash(b"environment"),
        purpose: Purpose::Development,
        revoke_watermark: 1,
    };
    for (id, family, outcome) in [
        ("run-failure", "family-a", TraceOutcome::TaskFailure),
        ("run-success", "family-b", TraceOutcome::Success),
    ] {
        let trace = OptimizationTrace {
            run_id: id.into(),
            parent_family: family.into(),
            source_digest: hash(id.as_bytes()),
            purpose: Purpose::Development,
            outcome,
            diagnosis: (outcome == TraceOutcome::TaskFailure).then(|| SkillFailureDiagnosis {
                kind: SkillFailureKind::SkillDefect,
                skill_id: "skill-a".into(),
                bundle_digest: compiler.profile.parent_digest.clone(),
                request_digest: hash(b"task-request"),
                rule_id: Some("rule-a".into()),
                support: vec![EvidenceRef {
                    id: id.into(),
                    digest: hash(id.as_bytes()),
                }],
                counterexamples: vec![],
                reason: "fixture defect".into(),
            }),
            excerpt: id.into(),
            seed: 1,
        };
        store_trace_authority(
            &store,
            &host,
            &StoredTraceAuthority {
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
            },
        )
        .await
        .unwrap();
    }
    let selection = SourceSelection {
        roots: vec![],
        run_ids: vec!["run-failure".into(), "run-success".into()],
        purpose: Purpose::Development,
        allow_model_excerpts: true,
    };
    store_source_selection(&store, &host, &selection)
        .await
        .unwrap();
    let mut s = store.session().await.unwrap();
    s.bump_watermark(&admin, &hash(b"initial-watermark"))
        .await
        .unwrap();
    let template = SkillEditBatch {
        schema_version: SKILL_EDIT_SCHEMA.into(),
        compiler_version: SKILL_EDIT_COMPILER_VERSION.into(),
        namespace: "n".into(),
        profile_id: compiler.profile.id.clone(),
        skill_id: "skill-a".into(),
        skill_version: "v1".into(),
        input_digest: skill_snapshot_digest(&compiler.search_parent).unwrap(),
        approved_parent_digest: compiler.profile.parent_digest.clone(),
        safe_baseline_digest: compiler.profile.baseline_digest.clone(),
        evidence: EvidenceClosure {
            support: vec![],
            counterexamples: vec![],
            dependencies: vec![],
        },
        edits: vec![],
    };
    s.put(
        &admin,
        "artifact",
        "management-edit-template",
        admin.actor(),
        &template,
    )
    .await
    .unwrap();
    s.put(
        &admin,
        "artifact",
        "management-improver-patch",
        admin.actor(),
        &ImproverPatch::default(),
    )
    .await
    .unwrap();
    s.commit().await.unwrap();
    store
        .authorize_root_budget(
            &admin,
            &RootBudgetAuthorization {
                root_budget_id: "management-root".into(),
                billing_scope: "management-scope".into(),
                allowed_namespaces: vec!["n".into()],
                currency: "USD".into(),
                pricing_version: "price-v1".into(),
                payment_subject: "fixture-only".into(),
                authorization_receipt_digest: hash(b"real-admin-software-authorization"),
                per_call_cap_micros: 20,
                total_limit_micros: 1000,
                created_at: 1,
            },
        )
        .await
        .unwrap();
    let profile = RegisteredPureFunctionProfileV1::clamp_i64();
    let grader = FixedGraderSpec {
        schema_version: FixedGraderSpec::SCHEMA.into(),
        version: "exact-json-v1".into(),
        method: FixedGraderMethod::ExactJsonAnswerV1,
    };
    let mut control = DevelopmentControlV1 {
        schema_version: DevelopmentControlV1::SCHEMA.into(),
        id: "management-development".into(),
        namespace: "n".into(),
        billing_scope: "management-scope".into(),
        root_budget_id: "management-root".into(),
        executor_actor: "dev-executor".into(),
        grader_actor: "dev-grader".into(),
        proposer_actor: "optimizer".into(),
        manifest_id: "management-manifest".into(),
        manifest_digest: String::new(),
        tasks: vec![
            DevelopmentTaskSpecV1::registered(
                "task-a",
                "family-a",
                RegisteredTargetInputV1::ClampI64 {
                    value: 2,
                    min: -1,
                    max: 1,
                },
            )
            .unwrap(),
        ],
        environment_digest: compiler.environment_digest.clone(),
        fixed_grader: grader.clone(),
        grader_digest: fingerprint(&grader).unwrap(),
        oracle_digest: profile.oracle_digest,
        target_digest: profile.target_digest,
        runner_digest: registered_runner_digest().unwrap(),
        rules_digest: hash(b"rules"),
        tools_digest: hash(b"tools"),
        source_ids: vec!["run-failure".into(), "run-success".into()],
        evidence_scope: DevelopmentEvidenceScope::RegisteredPureFunctionExecution,
        created_at_unix_seconds: 1,
    };
    control.manifest_digest = control.manifest().unwrap().digest;
    register_development_control(&admin, &store, control)
        .await
        .unwrap();
    let gate = Gate::new(mode);
    let broker = Arc::new(
        PersistentModelBroker::new(
            store.clone(),
            gate.clone(),
            BrokerConfig {
                billing_scope: "management-scope".into(),
                actor: "optimizer".into(),
                currency: "USD".into(),
                pricing_version: "price-v1".into(),
                max_cost_micros: 20,
                // AG-206: a worker that exits without settling (mode 2) leaves
                // a dispatched call that Admin may reconcile only after its
                // lease; keep that real-clock wait short.
                lease_seconds: if mode == 2 { 3 } else { 180 },
            },
        )
        .unwrap(),
    );
    let runner = Arc::new(
        RegisteredDevelopmentRunner::new(
            store.clone(),
            Context::new("n", "dev-executor", Role::Worker).unwrap(),
            Context::new("n", "dev-grader", Role::Evaluator).unwrap(),
            "management-development",
            180,
        )
        .unwrap(),
    );
    let runtime = ManagementOptimizationRuntime::new(
        broker,
        runner,
        journal,
        ManagementOptimizationSettings {
            model_digest: hash(b"fixture-model"),
            sampling_digest: hash(b"sampling"),
            max_suggestions: 1,
            protected_ranges: vec![],
            allow_rank_call: false,
        },
    )
    .unwrap();
    let dispatcher = ManagementDispatcher::with_optimization_runtime(
        store.clone(),
        vec![admin.clone()],
        Some(runtime),
    )
    .unwrap();
    let request = serde_json::to_value(OptimizationStepManagementRequest {
        schema_version: "rsia.management.optimization_step.v1".into(),
        request_key: "paid-management".into(),
        compiler,
        source_selection_ref: format!("optgrant-{}", fingerprint(&selection).unwrap()),
        edit_template_ref: "management-edit-template".into(),
        improver_patch_ref: "management-improver-patch".into(),
        development_control_id: "management-development".into(),
    })
    .unwrap();
    PaidFixture {
        _dir: dir,
        path,
        store,
        admin,
        gate,
        dispatcher,
        request,
    }
}
async fn paid_start(fx: &PaidFixture) -> ManagementJobV2 {
    let record = fx
        .dispatcher
        .submit(&fx.admin, "optimization.step", fx.request.clone())
        .await
        .unwrap();
    let id = record.identity().id.to_owned();
    tokio::time::timeout(Duration::from_secs(30), fx.gate.entered.notified())
        .await
        .expect("real broker never reached the configured transport");
    let current = decode_management_job(&raw_record(&fx.store, &fx.admin, &id).await).unwrap();
    assert_eq!(current.identity().state, ManagementJobState::Running);
    let job = match current {
        VersionedManagementJob::V2(v) => v,
        _ => panic!("expected v2 claim"),
    };
    assert!(!job.optimization.as_ref().unwrap().calls.is_empty());
    let progress = job.optimization.as_ref().unwrap();
    assert_eq!(
        progress
            .stages
            .iter()
            .filter(|s| s.kind == "step_prepared")
            .count(),
        1
    );
    let prepared = progress
        .stages
        .iter()
        .find(|s| s.kind == "step_prepared")
        .unwrap();
    assert_eq!(prepared.generation, job.generation);
    let mut session = fx.store.session().await.unwrap();
    let row = session
        .object_row(&fx.admin, "artifact", &prepared.artifact_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.owner, progress.journal_actor);
    assert_eq!(prepared.record_digest, hash(row.body.as_bytes()));
    let fact: evo_engine::optimization::StageFact = serde_json::from_str(&row.body).unwrap();
    fact.validate().unwrap();
    assert_eq!(fact.schema_version, "rsia.optimization.stage_fact.v2");
    assert_eq!(
        fact.kind,
        evo_engine::optimization::StageFactKind::StepPrepared
    );
    assert_eq!(fact.artifact_id, prepared.artifact_id);
    assert_eq!(fact.input_digest, prepared.input_digest);
    session.commit().await.unwrap();
    job
}
async fn paid_state(fx: &PaidFixture, id: &str, state: ManagementJobState) -> ManagementJobV2 {
    let start = Instant::now();
    loop {
        let current = current(fx.dispatcher.status(&fx.admin, id).await.unwrap());
        if current.state == state {
            return current;
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "actual worker did not reach {state:?}: {current:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
async fn call_rows(fx: &PaidFixture) -> Vec<BudgetCallRecord> {
    let group = fx
        .gate
        .witnesses
        .lock()
        .unwrap()
        .first()
        .expect("actual transport witness")
        .group
        .clone();
    let mut s = fx.store.session().await.unwrap();
    let rows = s
        .budget_calls_for_group(&fx.admin, "management-scope", &group)
        .await
        .unwrap();
    s.commit().await.unwrap();
    rows
}

fn full_image(path: &std::path::Path) -> serde_json::Value {
    let program = r#"
import json,sqlite3,struct,sys,urllib.parse
def qi(s):return '"'+s.replace('"','""')+'"'
def cell(k,v):
 if k==b'null':return ['null']
 if k==b'integer':return ['integer',str(v)]
 if k==b'real':return ['real',struct.pack('>d',v).hex()]
 if k in (b'text',b'blob'):return [k.decode(),v.hex()]
 raise AssertionError(k)
c=sqlite3.connect('file:'+urllib.parse.quote(sys.argv[1],safe='/')+'?mode=ro',uri=True,isolation_level=None);c.text_factory=bytes
c.execute('PRAGMA query_only=ON');c.execute('BEGIN');assert c.execute('PRAGMA integrity_check').fetchall()==[(b'ok',)]
schema=c.execute('SELECT type,name,tbl_name,rootpage,sql FROM sqlite_schema ORDER BY type COLLATE BINARY,name COLLATE BINARY').fetchall();tables=[]
for typ,n,_,_,ddl in schema:
 if typ!=b'table':continue
 name=n.decode();info=c.execute('PRAGMA table_xinfo('+qi(name)+')').fetchall();cols=[x[1].decode() for x in info if x[6]!=1]
 rowid=b'WITHOUT ROWID' not in (ddl or b'').upper();fields=['_rowid_'] if rowid else []
 for col in cols:fields.extend(['typeof('+qi(col)+')',qi(col)])
 rows=[]
 for v in c.execute('SELECT '+','.join(fields)+' FROM '+qi(name)):
  off=1 if rowid else 0;rows.append([str(v[0]) if rowid else None,[cell(v[off+2*i],v[off+2*i+1]) for i in range(len(cols))]])
 rows.sort(key=lambda v:json.dumps(v,separators=(',',':')));tables.append({'name':name,'columns':cols,'rowid':rowid,'rows':rows})
calls=c.execute('SELECT state,actual_cost_micros,execution_closed FROM root_budget_calls ORDER BY billing_scope,call_id').fetchall()
c.execute('ROLLBACK');c.close();print(json.dumps({'schema':[[a.hex(),b.hex(),d.hex(),p,None if sql is None else sql.hex()] for a,b,d,p,sql in schema],'tables':tables,'calls':[[s.decode(),a,x] for s,a,x in calls]},sort_keys=True,separators=(',',':')))
"#;
    let output = std::process::Command::new("python3")
        .args(["-I", "-B", "-c", program])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "owned readonly full database image failed"
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

// External V101 timing overlay. Compiled as a private unit module, never part
// of the product patch. The observer controls scheduling only, never outcomes.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub(crate) enum ObservationPoint {
    Joined,
    Read,
    Actions,
}

pub(crate) struct V101Monitor {
    id: std::sync::OnceLock<String>,
    point: ObservationPoint,
    reached: tokio::sync::Notify,
    resume: tokio::sync::Notify,
    removed: tokio::sync::Notify,
    events: Mutex<Vec<&'static str>>,
}

impl V101Monitor {
    pub(crate) fn owns(&self, id: &str) -> bool {
        self.id.get().is_some_and(|wanted| wanted == id)
    }
    pub(crate) fn event(&self, note: &'static str) {
        let mut events = self.events.lock().unwrap();
        events.push(note);
        println!("V101 {:?} #{} {}", self.point, events.len(), note);
    }
    pub(crate) fn stopped(&self) {
        self.event("supervisor_unregistered");
        self.removed.notify_one();
    }
    pub(crate) async fn pause(&self, point: ObservationPoint) {
        if point == self.point {
            self.reached.notify_one();
            self.resume.notified().await;
        }
    }
    pub(crate) fn has(&self, tag: &'static str) -> bool {
        self.events.lock().unwrap().contains(&tag)
    }
}

async fn v101_actual_admin_reconcile(fx: &PaidFixture, w: &Witness) {
    let receipt = fx
        .dispatcher
        .submit(
            &fx.admin,
            "budget.call.reconcile",
            json!({
                "schema_version":"rsia.management.budget_call_reconcile.v1",
                "request_key":"v101-interleave-bill",
                "billing_scope":"management-scope",
                "call_id":w.call_id,
                "provider_request_id":w.charge.provider_request_id,
                "usage_record_id":w.charge.usage_record_id,
                "output_digest":w.charge.output_digest,
                "amount_micros":w.charge.amount_micros,
                "currency":w.charge.currency,
                "pricing_version":w.charge.pricing_version,
            }),
        )
        .await
        .unwrap();
    let receipt = paid_state(fx, receipt.identity().id, ManagementJobState::Succeeded).await;
    assert_eq!(receipt.step, "call_reconciled");
    let Some(evo_storage::ManagementResultV2::Budget(
        evo_storage::ManagementBudgetResultV2::CallReconciled {
            call,
            accounting_overflow: false,
            provider_source_verified: false,
        },
    )) = receipt.result
    else {
        panic!("missing real Admin receipt")
    };
    assert!(call.call_id == w.call_id && call.dispatch_id.as_ref() == Some(&w.dispatch_id));
    assert_eq!(call.state, BudgetCallState::Finalized);
    assert_eq!(call.actual_cost_micros, Some(10));
    assert!(call.execution_closed);
}

async fn retained_store_refusals(fx: &PaidFixture, c: &BudgetCallRecord, w: &Witness) {
    use evo_storage::budget::BudgetCallFence;
    let fence = BudgetCallFence {
        billing_scope: c.billing_scope.clone(),
        call_id: c.call_id.clone(),
        actual_input_digest: c.actual_input_digest.clone(),
        lease_token: c.lease_token.clone(),
        lease_epoch: c.lease_epoch,
        now: now().unwrap(),
    };
    let image = full_image(&fx.path);
    let bad = Context::new("n", "agent", Role::Agent).unwrap();
    let other = Context::new("other", "admin", Role::Admin).unwrap();
    for actor in [bad, other] {
        assert!(matches!(
            fx.store
                .cancel_budget_call(&actor, &fence, "management_job_stopped")
                .await,
            Err(Error::Forbidden)
        ));
    }
    let mut wrong_epoch = fence.clone();
    wrong_epoch.lease_epoch += 1;
    let mut wrong_token = fence.clone();
    wrong_token.lease_token = hash(b"different-lease");
    let mut wrong_digest = fence.clone();
    wrong_digest.actual_input_digest = hash(b"different-input");
    for f in [wrong_token, wrong_epoch, wrong_digest] {
        assert!(matches!(
            fx.store
                .cancel_budget_call(&fx.admin, &f, "management_job_stopped")
                .await,
            Err(Error::Cancelled)
        ));
    }
    assert!(
        matches!(fx.store.cancel_budget_call(&fx.admin,&fence,"management_job_stopped").await,
        Err(Error::Conflict(reason)) if reason=="call_not_cancellable")
    );
    let mut different = w.charge.clone();
    different.amount_micros += 1;
    assert!(
        matches!(fx.store.reconcile_budget_call_cost(&fx.admin,&fence.billing_scope,&fence.call_id,&different,now().unwrap()).await,
        Err(Error::Conflict(reason)) if reason=="finalized_call_reused_with_different_charge")
    );
    assert!(
        image == full_image(&fx.path),
        "real refusals changed the durable image"
    );
    println!(
        "V101 negative_controls=role,namespace,lease_token,lease_epoch,input_digest,finalized_cancel,different_charge; unchanged_sqlite_image=true"
    );
}

async fn v101_schedule(point: ObservationPoint) {
    use evo_storage::{ManagementCancelArrival, ManagementPendingTerminalState};
    let mut fx = paid_fixture(1).await;
    let obs = Arc::new(V101Monitor {
        id: Default::default(),
        point,
        reached: tokio::sync::Notify::new(),
        resume: tokio::sync::Notify::new(),
        removed: tokio::sync::Notify::new(),
        events: Mutex::new(Vec::new()),
    });
    fx.dispatcher.v101_monitor = Some(obs.clone());
    let claimed = paid_start(&fx).await;
    obs.id.set(claimed.id.clone()).expect("set once");
    let w = fx.gate.witnesses.lock().unwrap()[0].clone();
    let initial = call_rows(&fx).await;
    assert_eq!(initial.len(), 1);
    assert_eq!(initial[0].state, BudgetCallState::Dispatched);
    assert!(!initial[0].execution_closed);
    obs.event("real_request_dispatched");
    let cancel = current(fx.dispatcher.cancel(&fx.admin, &claimed.id).await.unwrap());
    assert_eq!(cancel.state, ManagementJobState::Draining);
    assert!(cancel.cancel_requested);
    let open = call_rows(&fx).await;
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].state, BudgetCallState::Uncertain);
    assert!(!open[0].execution_closed && open[0].actual_cost_micros.is_none());
    obs.event("cancel_committed_uncertain_execution_open");
    fx.gate.release.add_permits(1);
    tokio::time::timeout(Duration::from_secs(60), obs.reached.notified())
        .await
        .expect("real monitored checkpoint not reached");
    assert!(obs.has("worker_joined_completed"));
    let pending = current(fx.dispatcher.status(&fx.admin, &claimed.id).await.unwrap());
    assert_eq!(pending.state, ManagementJobState::Draining);
    assert_eq!(pending.generation, claimed.generation);
    assert_eq!(
        pending.pending_terminal_state,
        Some(ManagementPendingTerminalState::Blocked)
    );
    assert_eq!(pending.step, "optimization_completed");
    assert_eq!(pending.error_code.as_deref(), Some("model_usage_unknown"));
    assert_eq!(
        pending.cancel_arrival,
        Some(ManagementCancelArrival::AfterSideEffect)
    );
    assert!(pending.cancel_requested && pending.result.is_some() && pending.diagnostics.is_empty());
    let closed = call_rows(&fx).await;
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].state, BudgetCallState::Uncertain);
    assert_eq!(
        closed[0].execution_close_reason.as_deref(),
        Some("transport_returned_usage_unknown")
    );
    assert!(
        closed[0].execution_closed
            && closed[0].execution_closed_at.is_some()
            && closed[0].actual_cost_micros.is_none()
    );
    assert!(closed[0].dispatch_id.as_ref() == Some(&w.dispatch_id));
    let root = fx
        .store
        .root_budget(&fx.admin, "management-scope")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(root.spent_micros, 0);
    assert!(root.reserved_micros > 0);
    assert_eq!(
        obs.has("snapshot_uncertain_closed_requested"),
        point != ObservationPoint::Joined
    );
    assert_eq!(
        obs.has("budget_actions_returned"),
        point == ObservationPoint::Actions
    );
    obs.event("real_terminal_intent_preserved_unpaid");
    v101_actual_admin_reconcile(&fx, &w).await;
    let paid = call_rows(&fx).await;
    assert_eq!(paid.len(), 1);
    assert_eq!(paid[0].state, BudgetCallState::Finalized);
    assert_eq!(paid[0].actual_cost_micros, Some(10));
    assert!(
        paid[0].execution_closed && paid[0].execution_closed_at == closed[0].execution_closed_at
    );
    assert!(
        paid[0].dispatch_id == closed[0].dispatch_id
            && paid[0].provider_request_id.as_ref() == Some(&w.charge.provider_request_id)
    );
    let receipt = current(fx.dispatcher.status(&fx.admin, &claimed.id).await.unwrap());
    assert_eq!(receipt.state, ManagementJobState::Draining);
    assert!(fingerprint(&pending).unwrap() == fingerprint(&receipt).unwrap());
    obs.event("admin_commit_finalized_verified");
    obs.resume.notify_one();
    tokio::time::timeout(Duration::from_secs(60), obs.removed.notified())
        .await
        .expect("supervisor did not actually unregister");
    let done = current(fx.dispatcher.status(&fx.admin, &claimed.id).await.unwrap());
    assert_eq!(done.generation, claimed.generation);
    assert_eq!(
        done.pending_terminal_state.is_some(),
        done.state == ManagementJobState::Draining
    );
    assert!(done.cancel_requested && done.cancel_arrival == pending.cancel_arrival);
    assert!(done.step == pending.step && done.error_code == pending.error_code);
    assert!(fingerprint(&done.result).unwrap() == fingerprint(&pending.result).unwrap());
    assert_eq!(fx.gate.calls.load(Ordering::SeqCst), 1);
    assert_eq!(fx.gate.witnesses.lock().unwrap().len(), 1);
    assert!(call_rows(&fx).await == paid);
    let root = fx
        .store
        .root_budget(&fx.admin, "management-scope")
        .await
        .unwrap()
        .unwrap();
    assert_eq!((root.spent_micros, root.reserved_micros), (10, 0));
    let opts = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&fx.path)
        .read_only(true);
    let pool = sqlx::SqlitePool::connect_with(opts).await.unwrap();
    for event in [
        "execution_closed",
        "cost_reconciled",
        "cancel_requested_after_dispatch",
    ] {
        let n:i64=sqlx::query_scalar("SELECT count(*) FROM root_budget_events WHERE billing_scope=? AND call_id=? AND event_kind=?")
            .bind("management-scope").bind(&w.call_id).bind(event).fetch_one(&pool).await.unwrap();
        assert_eq!(n, 1, "{event}");
    }
    pool.close().await;
    println!(
        "V101 {:?}: final={:?}, intended=Blocked, model_usage_unknown, result_preserved, AfterSideEffect, generation_unchanged, diagnostics={}, calls=1, close=1, charged=10, reserved=0, reconciled=1",
        point,
        done.state,
        done.diagnostics.len()
    );
    if obs.has("supervisor_conflict_call_not_cancellable") {
        assert_eq!(point, ObservationPoint::Read);
        assert!(obs.has("decision_cancel") && !obs.has("budget_actions_returned"));
        assert_eq!(done.state, ManagementJobState::Draining);
        assert_eq!(done.diagnostics.len(), 1);
        assert_eq!(done.diagnostics[0].code, "conflict");
        assert_eq!(done.diagnostics[0].observed_generation, claimed.generation);
        obs.event("persisted_conflict_and_real_supervisor_stopped");
    }
    retained_store_refusals(&fx, &paid[0], &w).await;
    // Only static tags from actual observer callbacks enter the failure report.
    let observed_events = obs.events.lock().unwrap().clone();
    assert_eq!(
        done.state,
        ManagementJobState::Blocked,
        "V101 actual supervisor failed to close after real reconciliation; observed={}",
        observed_events.join(" -> ")
    );
    assert!(done.diagnostics.is_empty() && done.pending_terminal_state.is_none());
    assert!(obs.has("budget_actions_returned") && !obs.has("supervisor_other_error"));
    assert_eq!(
        obs.has("snapshot_finalized_closed_requested"),
        point == ObservationPoint::Joined
    );

    // Successful tests have no captured stdout in the ordinary CI transcript.
    // Verify the complete order, including exactly one decision. When accounting
    // has already returned before the bill, either decision must preserve closure.
    let ordered = match point {
        ObservationPoint::Joined => matches!(
            observed_events.as_slice(),
            [
                "real_request_dispatched",
                "cancel_committed_uncertain_execution_open",
                "worker_joined_completed",
                "real_terminal_intent_preserved_unpaid",
                "admin_commit_finalized_verified",
                "snapshot_finalized_closed_requested",
                "decision_skip",
                "budget_actions_returned",
                "supervisor_unregistered",
            ]
        ),
        ObservationPoint::Actions => matches!(
            observed_events.as_slice(),
            [
                "real_request_dispatched",
                "cancel_committed_uncertain_execution_open",
                "worker_joined_completed",
                "snapshot_uncertain_closed_requested",
                "decision_cancel" | "decision_skip",
                "budget_actions_returned",
                "real_terminal_intent_preserved_unpaid",
                "admin_commit_finalized_verified",
                "supervisor_unregistered",
            ]
        ),
        ObservationPoint::Read => matches!(
            observed_events.as_slice(),
            [
                "real_request_dispatched",
                "cancel_committed_uncertain_execution_open",
                "worker_joined_completed",
                "snapshot_uncertain_closed_requested",
                "real_terminal_intent_preserved_unpaid",
                "admin_commit_finalized_verified",
                "decision_skip",
                "budget_actions_returned",
                "supervisor_unregistered",
            ]
        ),
    };
    assert!(
        ordered,
        "V101 unexpected order: {}",
        observed_events.join(" -> ")
    );
}

#[tokio::test]
async fn v101_schedule_interleaved() {
    v101_schedule(ObservationPoint::Read).await;
}
#[tokio::test]
async fn v101_schedule_cancel_first() {
    v101_schedule(ObservationPoint::Actions).await;
}
#[tokio::test]
async fn v101_schedule_reconcile_first() {
    v101_schedule(ObservationPoint::Joined).await;
}
