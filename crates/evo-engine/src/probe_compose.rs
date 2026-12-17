//! Engine-native `C_probe_compose` fixed-method coordinator and verifier
//! (plan §2.9 HS01/HS02/HS03/HS04/HS08, §3.1.1 Q-30, §6.7.5 Q-45/Q-46,
//! §13.5 V122.a–g).
//!
//! Key invariants enforced natively in the engine:
//! - Default OFF; enabled strictly by the latest terminal `Succeeded`
//!   `development.probe_compose.{enable,disable}` management job ordered by
//!   monotonic persisted `audit.seq`, re-verifying the store-registered
//!   `projection_consumed` runner control with ZERO reads of derived index or
//!   ledger files (`HS01`, `V122.a`).
//! - Strict cluster (`parent_family`) disjointness between probe generation
//!   set, development selection set, and formal/acceptance slices (`V122.b`).
//! - Bounded sibling proposal diversity within the fixed candidate quota
//!   without hardcoded INV/DOM exclusive write zones (`HS02`), shared fixed
//!   incumbent preimage, independent `§5.3.1` compilation for EVERY sibling AND
//!   final composed candidate, rejection of multi-fragment unassessed splits,
//!   and re-expression relative to approved `P` before release (`V122.c`,
//!   `V122.g`).
//! - Strict observation/score separation: per-edit `EditProbeObservationV1`
//!   hypotheses (carrying provenance `evidence_refs` and `uncertainty` for
//!   `HS04`, with zero `cue`/`lesson` fields per plan §5.8 Q-45) enter only
//!   `MergeRecord` and `OptimizationHistoryEntry`, never `DevelopmentRunReport`
//!   or `DevelopmentSelection`, never auto-delete `NoObservedEffect` edits, and
//!   require full `projection_consumed` re-evaluation on the selection set for
//!   both composed candidates and probe-selected siblings (`HS03`, `HS04`,
//!   `V122.d`, `V122.g`).
//! - Strict 4-stage root budget mapping (`Reflection`, `Merge`,
//!   `DevelopmentExecution`, `DevelopmentScoring`) with ZERO booking into
//!   `BudgetStage::CandidateGeneration`, concurrency = 1, stage idempotency,
//!   mutual exclusion with `§6.7.2` merge in the same `(episode_id, step)`
//!   persisted via whitelisted `StageFactKind::RequestPrepared`, complete
//!   failure denominator (never excluding scoring/judge failures), three
//!   required controls, and descriptive-only reporting when the feasibility
//!   gate is unmet (`HS08`, `V122.e`, `V122.f`, `V122.g`).

use crate::development::projection::verify_registered_projection_runner_control;
use crate::optimization::{
    DevelopmentManifest, DevelopmentRunReport, DevelopmentSelection,
    OPTIMIZATION_STAGE_FACT_SCHEMA, OptimizationJournalStage, StageFact, StageFactKind,
    verify_skill_content_development_evidence_in_session,
};
use evo_core::contract::SkillSnapshot;
use evo_core::optimization::{
    EditProbeObservationV1, EditSuggestion, MAX_SUGGESTIONS, MergeRecord, ReflectionBatch,
    merge_suggestions_with_observations,
};
use evo_core::skill_edit::{
    CompiledSkillEdit, ProtectedTextRange, SkillEditBatch, TrustedEditContext,
    compile_skill_edit_batch,
};
use evo_core::strategy::MAX_NODES;
use evo_core::{Context, Error, Result, Role, fingerprint, identifier, text};
use evo_storage::budget::{
    BudgetCallFence, BudgetCallRecord, BudgetCallReservation, BudgetStage, UsageCharge,
};
use evo_storage::{ManagementProbeComposeResultV2, ManagementResultV2, Session, Store};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Fixed first-round research conditions that `C_probe_compose` must never
/// silently expand or rewrite (plan §3.1, V122.a).
pub const FIRST_ROUND_CONDITIONS: [&str; 3] = ["A", "B1", "C"];

/// Pre-registered three controls required by §6.7.5.e and V122.f.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeComposeThreeControlsV1 {
    pub no_probe_direct_compose_id: String,
    pub probe_select_only_id: String,
    pub fixed_budget_repeated_select_id: String,
}

impl ProbeComposeThreeControlsV1 {
    pub fn validate(&self) -> Result<()> {
        for id in [
            &self.no_probe_direct_compose_id,
            &self.probe_select_only_id,
            &self.fixed_budget_repeated_select_id,
        ] {
            identifier(id)?;
        }
        let unique = BTreeSet::from([
            self.no_probe_direct_compose_id.as_str(),
            self.probe_select_only_id.as_str(),
            self.fixed_budget_repeated_select_id.as_str(),
        ]);
        if unique.len() != 3 {
            return Err(Error::Conflict(
                "probe_compose three controls must have distinct identifiers".into(),
            ));
        }
        Ok(())
    }
}

/// Pre-generation subcondition registration required before running
/// `C_probe_compose` (plan §3.1.1 Q-30, §6.7.5, V122.a).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeComposeRegistrationV1 {
    pub subcondition_id: String,
    pub implementation_version: String,
    pub max_candidates_per_step: u32,
    pub repeat_count: u32,
    pub budget_cap_micros: u64,
    pub first_round_conditions: Vec<String>,
    pub three_controls: ProbeComposeThreeControlsV1,
}

impl ProbeComposeRegistrationV1 {
    pub fn validate(&self) -> Result<()> {
        if self.subcondition_id != "C_probe_compose" {
            return Err(Error::Invalid(
                "subcondition_id must be C_probe_compose".into(),
            ));
        }
        text(&self.implementation_version, "implementation_version", 128)?;
        if self.max_candidates_per_step == 0
            || self.max_candidates_per_step > MAX_SUGGESTIONS as u32
        {
            return Err(Error::Invalid(
                "max_candidates_per_step must be within 1..=8".into(),
            ));
        }
        if self.repeat_count == 0 || self.repeat_count > 16 {
            return Err(Error::Invalid("repeat_count must be within 1..=16".into()));
        }
        if self.budget_cap_micros == 0 {
            return Err(Error::Invalid(
                "budget_cap_micros must be greater than zero".into(),
            ));
        }
        let expected: Vec<String> = FIRST_ROUND_CONDITIONS
            .iter()
            .map(|c| (*c).to_owned())
            .collect();
        if self.first_round_conditions != expected {
            return Err(Error::Conflict(
                "first_round_conditions must remain [A, B1, C]".into(),
            ));
        }
        self.three_controls.validate()
    }
}

/// Active verified enablement view reconstructed strictly from SQLite
/// management jobs and registered `projection_consumed` controls (zero reads
/// of derived index or ledger files).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveProbeComposeEnablement {
    pub job_id: String,
    pub control_id: String,
    pub e07_record_id: String,
    pub plan_sha256: String,
    pub runner_contract_digest: String,
    pub implementation_version: String,
    pub max_candidates_per_step: u32,
    pub repeat_count: u32,
    pub budget_cap_micros: u64,
    pub ledger_entry: String,
}

/// Queries the current enablement state of `C_probe_compose` in `ctx.namespace()`
/// (plan §6.7.5 Q-46, HS01, V122.a). Default OFF: returns `Error::Forbidden`
/// when no enablement job exists, when disabled by a later terminal disable
/// job, when the bound `projection_consumed` control has been revoked/removed,
/// or when the subcondition registration exceeds the enabled bounds.
pub async fn require_probe_compose_enabled(
    ctx: &Context,
    store: &Store,
    registration: &ProbeComposeRegistrationV1,
) -> Result<ActiveProbeComposeEnablement> {
    registration.validate()?;
    let mut session = store.session().await?;
    let active = require_probe_compose_enabled_in_session(ctx, &mut session, registration).await?;
    session.commit().await?;
    Ok(active)
}

pub async fn require_probe_compose_enabled_in_session(
    ctx: &Context,
    session: &mut Session,
    registration: &ProbeComposeRegistrationV1,
) -> Result<ActiveProbeComposeEnablement> {
    registration.validate()?;
    let Some(job) = session.latest_succeeded_probe_compose_job(ctx).await? else {
        return Err(Error::Forbidden);
    };
    let Some(ManagementResultV2::ProbeCompose(result)) = job.result else {
        return Err(Error::Conflict("management_job_invalid_shape".into()));
    };
    let ManagementProbeComposeResultV2::ProbeComposeEnabled {
        e07_record_id,
        plan_sha256,
        runner_contract_digest,
        implementation_version,
        max_candidates_per_step,
        repeat_count,
        budget_cap_micros,
        ledger_entry,
    } = result
    else {
        return Err(Error::Forbidden);
    };
    let control_id =
        verify_registered_projection_runner_control(session, ctx, &runner_contract_digest).await?;
    if registration.implementation_version != implementation_version
        || registration.max_candidates_per_step > max_candidates_per_step
        || registration.repeat_count > repeat_count
        || registration.budget_cap_micros > budget_cap_micros
    {
        return Err(Error::Conflict(
            "probe_compose registration exceeds or differs from active enablement bounds".into(),
        ));
    }
    Ok(ActiveProbeComposeEnablement {
        job_id: job.id,
        control_id,
        e07_record_id,
        plan_sha256,
        runner_contract_digest,
        implementation_version,
        max_candidates_per_step,
        repeat_count,
        budget_cap_micros,
        ledger_entry,
    })
}

/// Validates §6.7.5.a / V122.b cluster disjointness:
/// - `probe_manifest` and `selection_manifest` must share ZERO `parent_family`
///   clusters and ZERO `task_id`s;
/// - neither may overlap any `formal_parent_families`;
/// - any `prior_probe_families_in_episode` previously used in probe execution
///   may never enter `selection_manifest`.
pub fn validate_probe_selection_partition(
    probe_manifest: &DevelopmentManifest,
    selection_manifest: &DevelopmentManifest,
    formal_parent_families: &BTreeSet<String>,
    prior_probe_families_in_episode: &BTreeSet<String>,
) -> Result<()> {
    probe_manifest.validate()?;
    selection_manifest.validate()?;
    let probe_families: BTreeSet<&str> = probe_manifest
        .tasks
        .iter()
        .map(|task| task.parent_family.as_str())
        .collect();
    let selection_families: BTreeSet<&str> = selection_manifest
        .tasks
        .iter()
        .map(|task| task.parent_family.as_str())
        .collect();
    let probe_task_ids: BTreeSet<&str> = probe_manifest
        .tasks
        .iter()
        .map(|task| task.id.as_str())
        .collect();
    if selection_manifest
        .tasks
        .iter()
        .any(|task| probe_task_ids.contains(task.id.as_str()))
    {
        return Err(Error::Forbidden);
    }
    if probe_families
        .iter()
        .any(|family| selection_families.contains(family))
    {
        return Err(Error::Forbidden);
    }
    if probe_families
        .iter()
        .chain(selection_families.iter())
        .any(|family| formal_parent_families.contains(*family))
    {
        return Err(Error::Forbidden);
    }
    if selection_families
        .iter()
        .any(|family| prior_probe_families_in_episode.contains(*family))
    {
        return Err(Error::Forbidden);
    }
    Ok(())
}

/// One sibling candidate proposed within a single step's fixed candidate quota
/// (plan §2.9 HS02, §6.7.5.b, V122.c, V122.g).
/// `failure_explanation_label` captures optional bounded proposal diversity
/// without hardcoding upstream INV/DOM prompt splits or exclusive write zones.
#[derive(Debug, Clone)]
pub struct SiblingCandidateProposalV1 {
    pub sibling_id: String,
    pub failure_explanation_label: Option<String>,
    pub incumbent_preimage_digest: String,
    pub batch: SkillEditBatch,
}

/// Final composed candidate built from sibling probe observations against the
/// exact same fixed incumbent preimage (plan §6.7.5.b, V122.c, V122.g).
#[derive(Debug, Clone)]
pub struct ComposedCandidateInputV1 {
    pub incumbent_preimage_digest: String,
    pub unassessed_fragment_count: u32,
    pub batch: SkillEditBatch,
}

/// Compiled outputs of a sibling pool + final composed candidate.
#[derive(Debug, Clone)]
pub struct CompiledProbeComposeRound {
    pub sibling_edits: Vec<(String, Option<String>, CompiledSkillEdit)>,
    pub composed_edit: CompiledSkillEdit,
}

/// Compiles every sibling candidate and the final composed candidate against
/// the single fixed development incumbent preimage under §5.3.1 constraints
/// (`<= 4` edits, `changed_bytes <= 4096`, body `<= 16 KiB`, non-overlapping
/// ranges, protected range refusal, atomic compile). Enforces HS02 quota
/// diversity and rejects split multi-fragment bypasses (V122.c, V122.g).
pub fn compile_probe_compose_round(
    registration: &ProbeComposeRegistrationV1,
    incumbent: &SkillSnapshot,
    trusted_context: &TrustedEditContext,
    protected_ranges: &[ProtectedTextRange],
    remaining_node_cap: u32,
    siblings: &[SiblingCandidateProposalV1],
    composed: &ComposedCandidateInputV1,
) -> Result<CompiledProbeComposeRound> {
    registration.validate()?;
    if siblings.is_empty() {
        return Err(Error::Invalid(
            "probe_compose requires at least one sibling candidate".into(),
        ));
    }
    let sibling_count = siblings.len() as u32;
    if sibling_count > registration.max_candidates_per_step {
        return Err(Error::Invalid(
            "sibling candidate count exceeds fixed max_candidates_per_step".into(),
        ));
    }
    let effective_node_cap = remaining_node_cap.min(u32::from(MAX_NODES));
    if sibling_count > effective_node_cap {
        return Err(Error::Conflict(
            "sibling candidate count exceeds remaining exploration node cap".into(),
        ));
    }
    if composed.unassessed_fragment_count != 0 {
        return Err(Error::Invalid(
            "composed candidate must not be split into unassessed fragments".into(),
        ));
    }
    let incumbent_digest = fingerprint(incumbent)?;
    if composed.incumbent_preimage_digest != incumbent_digest {
        return Err(Error::Conflict(
            "composed candidate preimage differs from fixed incumbent".into(),
        ));
    }
    let mut seen_ids = BTreeSet::new();
    let mut sibling_edits = Vec::with_capacity(siblings.len());
    for sibling in siblings {
        identifier(&sibling.sibling_id)?;
        if !seen_ids.insert(sibling.sibling_id.as_str()) {
            return Err(Error::Conflict("duplicate sibling_id in step".into()));
        }
        if let Some(label) = &sibling.failure_explanation_label {
            text(label, "failure_explanation_label", 64)?;
        }
        if sibling.incumbent_preimage_digest != incumbent_digest {
            return Err(Error::Conflict(
                "sibling candidate preimage differs from fixed incumbent".into(),
            ));
        }
        let compiled =
            compile_skill_edit_batch(incumbent, trusted_context, &sibling.batch, protected_ranges)?;
        sibling_edits.push((
            sibling.sibling_id.clone(),
            sibling.failure_explanation_label.clone(),
            compiled,
        ));
    }
    let composed_edit = compile_skill_edit_batch(
        incumbent,
        trusted_context,
        &composed.batch,
        protected_ranges,
    )?;
    Ok(CompiledProbeComposeRound {
        sibling_edits,
        composed_edit,
    })
}

/// Re-expresses the final composed candidate relative to the approved parent
/// `P` before release (plan §5.3.1, §6.7.5.b, V122.c).
pub fn reexpress_candidate_against_approved_parent(
    approved_parent: &SkillSnapshot,
    trusted_context: &TrustedEditContext,
    release_batch: &SkillEditBatch,
    protected_ranges: &[ProtectedTextRange],
) -> Result<CompiledSkillEdit> {
    compile_skill_edit_batch(
        approved_parent,
        trusted_context,
        release_batch,
        protected_ranges,
    )
}

/// Validates HS03 observation/score separation and merges probe observations
/// strictly into `MergeRecord` (never deleting `NoObservedEffect` edits).
pub fn build_probe_merge_record(
    batches: &[ReflectionBatch],
    suggestions: &[EditSuggestion],
    selected_ids: &[String],
    probe_observations: Vec<EditProbeObservationV1>,
) -> Result<MergeRecord> {
    merge_suggestions_with_observations(batches, suggestions, selected_ids, probe_observations)
}

/// Verifies §6.7.5.c / V122.d / V122.g score separation:
/// - rejects any `DevelopmentRunReport` or `DevelopmentSelection` built from
///   the probe generation manifest or a probe request id;
/// - requires every selection score (whether for a composed candidate or a
///   sibling chosen from probe observations) to come from a verified
///   `projection_consumed` comparison on `selection_manifest` with genuine
///   grader receipts (forged grader receipts fail closed).
#[allow(clippy::too_many_arguments)]
pub async fn verify_selection_score_isolation(
    ctx: &Context,
    store: &Store,
    probe_manifest: &DevelopmentManifest,
    selection_manifest: &DevelopmentManifest,
    probe_request_ids: &BTreeSet<String>,
    selection_request_fact_id: &str,
    selection_observed_fact_id: &str,
    selection: &DevelopmentSelection,
    report: &DevelopmentRunReport,
) -> Result<()> {
    probe_manifest.validate()?;
    selection_manifest.validate()?;
    if selection.manifest_digest == probe_manifest.digest
        || report.manifest_digest == probe_manifest.digest
        || probe_request_ids.contains(&selection.request_id)
        || probe_request_ids.contains(&report.request_id)
    {
        return Err(Error::Forbidden);
    }
    if selection.manifest_digest != selection_manifest.digest
        || report.manifest_digest != selection_manifest.digest
    {
        return Err(Error::Conflict(
            "selection score must come from a full development comparison on the selection set"
                .into(),
        ));
    }
    let mut session = store.session().await?;
    let view = verify_skill_content_development_evidence_in_session(
        ctx,
        &mut session,
        selection_request_fact_id,
        selection_observed_fact_id,
    )
    .await?;
    if view.observation.manifest_digest != selection_manifest.digest
        || view.observation.request_id != selection.request_id
    {
        return Err(Error::Conflict(
            "verified observation differs from declared selection manifest or request".into(),
        ));
    }
    session.commit().await?;
    Ok(())
}

/// Strictly closed stage mapping for `C_probe_compose` (plan §6.7.5.d, HS08,
/// V122.e). Notice `BudgetStage::CandidateGeneration` is structurally
/// unrepresentable here: zero calls or charges may be booked to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeComposeBudgetStage {
    SiblingProposalReflection,
    ComposeMerge,
    ProbeOrSelectionExecution,
    ProbeOrSelectionScoring,
}

impl ProbeComposeBudgetStage {
    pub const fn budget_stage(self) -> BudgetStage {
        match self {
            Self::SiblingProposalReflection => BudgetStage::Reflection,
            Self::ComposeMerge => BudgetStage::Merge,
            Self::ProbeOrSelectionExecution => BudgetStage::DevelopmentExecution,
            Self::ProbeOrSelectionScoring => BudgetStage::DevelopmentScoring,
        }
    }
}

/// Owner of the single per-step merge/compose slot (plan §6.7.5.d Q-45,
/// V122.e, V122.g).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepMergeOwner {
    StandardMerge,
    ProbeCompose,
}

const STEP_MERGE_SLOT_REQUEST_ID: &str = "step-merge-slot";

/// Atomically claims the single merge/compose slot for `(episode_id, step)`
/// using the whitelisted `StageFactKind::RequestPrepared` on
/// `OptimizationJournalStage::Merge` (plan §6.7.5.d Q-45, V122.e, V122.g;
/// compatible with `evo-storage/src/lifecycle.rs` cleanup whitelist).
///
/// - Same `(episode_id, step, owner, idempotency_key, input_digest)` replays
///   idempotently (`Ok(false)`).
/// - Any second compose call in the same step OR cross-call between
///   `§6.7.2` `StandardMerge` and `§6.7.5` `ProbeCompose` in either order is
///   rejected with `Error::Conflict`.
pub async fn claim_step_merge_slot(
    ctx: &Context,
    store: &Store,
    episode_id: &str,
    step: u32,
    owner: StepMergeOwner,
    idempotency_key: &str,
    input_digest: &str,
) -> Result<bool> {
    ctx.require(&[Role::Admin, Role::Worker])?;
    identifier(episode_id)?;
    identifier(idempotency_key)?;
    let fact = StageFact {
        schema_version: OPTIMIZATION_STAGE_FACT_SCHEMA.into(),
        artifact_id: String::new(),
        namespace: ctx.namespace().into(),
        episode_id: episode_id.into(),
        step,
        attempt: 1,
        stage: OptimizationJournalStage::Merge,
        kind: StageFactKind::RequestPrepared,
        request_id: STEP_MERGE_SLOT_REQUEST_ID.into(),
        input_digest: input_digest.into(),
        output_digest: None,
        dependencies: Vec::new(),
        payload: serde_json::json!({
            "merge_owner": owner,
            "idempotency_key": idempotency_key,
        }),
    }
    .seal()?;
    let artifact_id = fact.artifact_id.clone();
    let mut session = store.session().await?;
    if let Some(existing) = session
        .get::<StageFact>(ctx, "artifact", &artifact_id)
        .await?
    {
        let existing_owner = existing.payload["merge_owner"].as_str();
        let existing_key = existing.payload["idempotency_key"].as_str();
        let expected_owner = match owner {
            StepMergeOwner::StandardMerge => "standard_merge",
            StepMergeOwner::ProbeCompose => "probe_compose",
        };
        if existing_owner == Some(expected_owner)
            && existing_key == Some(idempotency_key)
            && existing.input_digest == input_digest
        {
            session.commit().await?;
            return Ok(false);
        }
        return Err(Error::Conflict(
            "step already consumed its single merge/compose slot".into(),
        ));
    }
    session
        .put(ctx, "artifact", &artifact_id, ctx.actor(), &fact)
        .await?;
    session.commit().await?;
    Ok(true)
}

/// Fault class observed during a root-budgeted `C_probe_compose` stage call
/// (plan §6.7.5.d, V122.e).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeComposeCallOutcome {
    Finalized(UsageCharge),
    CancelledBeforeDispatch,
    TimeoutAfterDispatch,
    CancelledAfterDispatch,
    InvalidJsonAfterDispatch,
    MissingCostAfterDispatch,
}

/// Executes one root-budgeted serial (`concurrency = 1`) stage call for
/// `C_probe_compose` under its stage idempotency key (`call_id`), enforcing:
/// - strict 4-stage mapping (zero `CandidateGeneration` calls);
/// - pre-dispatch cancellation releases the reservation cleanly;
/// - any post-dispatch fault (timeout, cancel, invalid JSON, missing cost)
///   marks the call `Uncertain` without re-dispatching or resetting quota.
#[allow(clippy::too_many_arguments)]
pub async fn settle_probe_compose_budget_call(
    ctx: &Context,
    store: &Store,
    stage: ProbeComposeBudgetStage,
    billing_scope: &str,
    call_id: &str,
    dispatch_group_id: &str,
    actual_input_digest: &str,
    max_cost_micros: u64,
    lease_token: &str,
    lease_until: i64,
    now: i64,
    outcome: ProbeComposeCallOutcome,
) -> Result<BudgetCallRecord> {
    let budget_stage = stage.budget_stage();
    debug_assert_ne!(budget_stage, BudgetStage::CandidateGeneration);
    let max_cost_micros = i64::try_from(max_cost_micros)
        .map_err(|_| Error::Invalid("max_cost_micros overflow".into()))?;
    let reserved = store
        .reserve_budget_call(
            ctx,
            &BudgetCallReservation {
                billing_scope: billing_scope.into(),
                call_id: call_id.into(),
                dispatch_group_id: dispatch_group_id.into(),
                stage: budget_stage,
                actual_input_digest: actual_input_digest.into(),
                request_artifact: None,
                max_cost_micros,
                lease_token: lease_token.into(),
                lease_until,
                now,
            },
        )
        .await?;
    let fence = BudgetCallFence {
        billing_scope: reserved.billing_scope.clone(),
        call_id: reserved.call_id.clone(),
        actual_input_digest: reserved.actual_input_digest.clone(),
        lease_token: reserved.lease_token.clone(),
        lease_epoch: reserved.lease_epoch,
        now: now + 1,
    };
    if matches!(outcome, ProbeComposeCallOutcome::CancelledBeforeDispatch) {
        return store
            .cancel_budget_call(ctx, &fence, "cancelled_before_dispatch")
            .await;
    }
    let dispatch_fence = BudgetCallFence {
        now: now + 1,
        ..fence.clone()
    };
    let _dispatched = store.begin_budget_dispatch(ctx, &dispatch_fence).await?;
    let settle_fence = BudgetCallFence {
        now: now + 2,
        ..fence
    };
    match outcome {
        ProbeComposeCallOutcome::Finalized(charge) => {
            store
                .finalize_budget_call(ctx, &settle_fence, &charge)
                .await
        }
        ProbeComposeCallOutcome::TimeoutAfterDispatch => {
            store
                .mark_budget_call_uncertain(ctx, &settle_fence, "timeout_after_dispatch")
                .await
        }
        ProbeComposeCallOutcome::CancelledAfterDispatch => {
            store
                .mark_budget_call_uncertain(ctx, &settle_fence, "cancelled_after_dispatch")
                .await
        }
        ProbeComposeCallOutcome::InvalidJsonAfterDispatch => {
            store
                .mark_budget_call_uncertain(ctx, &settle_fence, "invalid_json_after_dispatch")
                .await
        }
        ProbeComposeCallOutcome::MissingCostAfterDispatch => {
            store
                .mark_budget_call_uncertain(ctx, &settle_fence, "missing_cost_after_dispatch")
                .await
        }
        ProbeComposeCallOutcome::CancelledBeforeDispatch => unreachable!(),
    }
}

/// Complete failure denominator for one evaluated arm (plan §2.9.1, HS08,
/// §6.7.5.e, V122.f). Every planned member has a terminal status; scoring/judge
/// failures are NEVER excluded from the denominator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompleteFailureDenominatorV1 {
    pub planned_members: u64,
    pub scored_ok: u64,
    pub task_failed: u64,
    pub scoring_failed: u64,
    pub no_change: u64,
    pub cancelled: u64,
    pub uncertain: u64,
}

impl CompleteFailureDenominatorV1 {
    pub fn validate(&self) -> Result<()> {
        if self.planned_members == 0 {
            return Err(Error::Invalid(
                "planned_members must be greater than zero".into(),
            ));
        }
        let accounted = self
            .scored_ok
            .checked_add(self.task_failed)
            .and_then(|v| v.checked_add(self.scoring_failed))
            .and_then(|v| v.checked_add(self.no_change))
            .and_then(|v| v.checked_add(self.cancelled))
            .and_then(|v| v.checked_add(self.uncertain))
            .ok_or_else(|| Error::Invalid("failure denominator overflow".into()))?;
        if accounted != self.planned_members {
            return Err(Error::Conflict(
                "failure denominator does not account for every planned member (judge/scoring failures cannot be dropped)"
                    .into(),
            ));
        }
        Ok(())
    }
}

/// Metrics reported for each arm/control in a `C_probe_compose` comparison
/// report (plan §6.7.5.e, HS08, V122.f).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeComposeArmSummaryV1 {
    pub control_id: String,
    pub candidate_count: u32,
    pub repeat_count: u32,
    pub task_count: u32,
    pub independent_cluster_count: u32,
    pub total_cost_micros: u64,
    pub denominator: CompleteFailureDenominatorV1,
}

impl ProbeComposeArmSummaryV1 {
    pub fn validate(&self) -> Result<()> {
        identifier(&self.control_id)?;
        if self.candidate_count == 0
            || self.repeat_count == 0
            || self.task_count == 0
            || self.independent_cluster_count == 0
        {
            return Err(Error::Invalid(
                "arm summary counts must all be greater than zero".into(),
            ));
        }
        self.denominator.validate()
    }
}

/// Complete comparison report for `C_probe_compose` (plan §6.7.5.e, HS08,
/// V122.f).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeComposeComparisonReportV1 {
    pub subcondition_id: String,
    pub probe_compose_arm: ProbeComposeArmSummaryV1,
    pub no_probe_direct_compose_control: ProbeComposeArmSummaryV1,
    pub probe_select_only_control: ProbeComposeArmSummaryV1,
    pub fixed_budget_repeated_select_control: ProbeComposeArmSummaryV1,
    pub compares_failure_explanation_vs_generic: bool,
    pub feasibility_gate_passed: bool,
    pub descriptive_only: bool,
    pub consumes_research_family_budget: bool,
    pub counts_as_mechanism_evolution_d: bool,
    pub candidate_generation_stage_calls: u64,
    pub candidate_generation_stage_cost_micros: u64,
}

impl ProbeComposeComparisonReportV1 {
    pub fn validate(&self, registration: &ProbeComposeRegistrationV1) -> Result<()> {
        registration.validate()?;
        if self.subcondition_id != "C_probe_compose" {
            return Err(Error::Invalid(
                "comparison report must belong to C_probe_compose".into(),
            ));
        }
        if self.counts_as_mechanism_evolution_d {
            return Err(Error::Forbidden);
        }
        if self.candidate_generation_stage_calls != 0
            || self.candidate_generation_stage_cost_micros != 0
        {
            return Err(Error::Conflict(
                "C_probe_compose must book zero calls and cost to candidate_generation".into(),
            ));
        }
        self.probe_compose_arm.validate()?;
        self.no_probe_direct_compose_control.validate()?;
        self.probe_select_only_control.validate()?;
        self.fixed_budget_repeated_select_control.validate()?;
        if self.no_probe_direct_compose_control.control_id
            != registration.three_controls.no_probe_direct_compose_id
            || self.probe_select_only_control.control_id
                != registration.three_controls.probe_select_only_id
            || self.fixed_budget_repeated_select_control.control_id
                != registration.three_controls.fixed_budget_repeated_select_id
        {
            return Err(Error::Conflict(
                "comparison report controls differ from pre-registered three controls".into(),
            ));
        }
        if self.compares_failure_explanation_vs_generic
            && (self.probe_compose_arm.candidate_count
                != self.no_probe_direct_compose_control.candidate_count
                || self.probe_compose_arm.candidate_count
                    != self.probe_select_only_control.candidate_count)
        {
            return Err(Error::Conflict(
                "failure-explanation vs generic comparison requires identical candidate_count"
                    .into(),
            ));
        }
        if !self.feasibility_gate_passed
            && (!self.descriptive_only || self.consumes_research_family_budget)
        {
            return Err(Error::Forbidden);
        }
        Ok(())
    }
}
