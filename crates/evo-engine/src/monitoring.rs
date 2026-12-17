//! Persistent deployment monitoring and bounded cross-cycle consolidation.
//!
//! Facts are derived from stored Host and E03 evidence. Monitoring never
//! consumes hidden formal details, publishes a release, or mutates Active.
//!
//! Revocation: every object written here is `kind = "artifact"` and is classified
//! by schema in the cleanup matching of `evo-storage` (`lifecycle.rs`). Content
//! derived from sources (environment and observation identities, cycles and their
//! report bindings, claims, proposals and the bindings that reserve their candidate
//! ids) is redacted; the scope index, terminal run records (outcome and the budget
//! calls they reconcile) and environment-drift facts are preserved. A new
//! monitoring schema must be classified there too, or a revoked run that reaches
//! it fails its cleanup job closed.

use crate::broker::{BudgetPortBinding, ModelTransport, PersistentModelBroker};
use crate::development::{
    CandidateConsumption, RUN_RECEIPT_KIND, run_receipt_candidate_consumption, storage_id,
};
use crate::evidence::{load_stored_source, validate_stored_sources};
use crate::model::{ModelPort, ModelResponse, RejectedDispatch};
use crate::optimization::{
    DevRunner, DevelopmentExecutionProvenance, DevelopmentRunReport, DevelopmentSelection,
    DevelopmentSelectionDecision, OPTIMIZATION_STAGE_FACT_SCHEMA, OptimizationJournal,
    OptimizationJournalStage, OptimizationStepOutcome, OptimizationStepRequest, StageFact,
    StageFactKind, StepFuture, VerifiedDevelopmentObservationView, development_request_fact_id,
    historical_optimization_bound_request_digest, optimization_bound_request_digest,
    read_bound_stage_fact_in_session, resolve_compiler_inputs_boxed, run_consolidation_step,
    verified_development_observation_in_session, verify_compiler_use_boxed,
};
#[cfg(test)]
use crate::release_store::StageBundleRequest;
use crate::release_store::{
    CurrentReleaseCandidateRecord, CurrentStageBundleRequest, HostApplicationRecord,
    LoadedRunApplicationSnapshot as RunApplicationSnapshot, RELEASE_CANDIDATE_SCHEMA,
    RELEASE_CANDIDATE_SCHEMA_V2, ReleaseCandidateRecord, ReleaseStore, TrustedHostExecutionReceipt,
    TypedSourceRef,
};
use crate::releases::validate_resolved_bundle_identity;
use async_trait::async_trait;
use evo_core::contract::{ResolvedBundle, ResolvedBundleV3};
use evo_core::evidence::Purpose;
use evo_core::optimization::{ModelRequest, ModelRequestContext, ModelStage, TraceOutcome};
use evo_core::skill_edit::skill_snapshot_digest;
use evo_core::strategy::{ConsolidationClass, classify_consolidation_pair};
use evo_core::{Context, Error, Result, Role, fingerprint, hash, identifier};
use evo_storage::{Session, Store};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const ENVIRONMENT_IDENTITY_SCHEMA: &str = "rsia.monitoring.environment.v1";
pub const ENVIRONMENT_IDENTITY_SCHEMA_V3: &str = "rsia.monitoring.environment.v3";
const TOOL_ONLY_DIAGNOSTIC_SCHEMA: &str = "rsia.monitoring.environment.v2";
pub const DEPLOYMENT_OBSERVATION_SCHEMA: &str = "rsia.monitoring.observation.v1";
/// Current cycle schema. `v1` kept a score-biased `pair_classes` list without task
/// ids; it is refused when read (there is no production writer to migrate).
pub const DEVELOPMENT_CYCLE_SCHEMA: &str = "rsia.monitoring.development_cycle.v2";
pub const DEVELOPMENT_REPORT_BINDING_SCHEMA: &str = "rsia.monitoring.development_report_binding.v1";
pub const CONSOLIDATION_SCOPE_SCHEMA: &str = "rsia.monitoring.consolidation_scope.v1";
pub const CONSOLIDATION_CLAIM_SCHEMA: &str = "rsia.monitoring.consolidation_claim.v1";
pub const CONSOLIDATION_PROPOSAL_SCHEMA: &str = "rsia.monitoring.consolidation_proposal.v1";
pub const CONSOLIDATION_PROPOSAL_SCHEMA_V2: &str = "rsia.monitoring.consolidation_proposal.v2";
pub const CONSOLIDATION_STAGING_SCHEMA: &str = "rsia.monitoring.consolidation_staging.v1";
pub const CONSOLIDATION_RUN_SCHEMA: &str = "rsia.monitoring.consolidation_run.v1";
pub const ENVIRONMENT_DRIFT_SCHEMA: &str = "rsia.monitoring.environment_drift.v1";

const LEGACY_DEVELOPMENT_CYCLE_SCHEMA_V1: &str = "rsia.monitoring.development_cycle.v1";
/// Body schema that source-revocation cleanup leaves behind for redacted content.
const REDACTED_SCHEMA: &str = "rsia.redacted.v1";
const ARTIFACT_KIND: &str = "artifact";
const RECEIPT_KIND: &str = "receipt";
/// Every consolidation claim id starts with this (`claim_consolidation` builds
/// it). The self-trigger guard reads it off a redacted claim, whose body no longer
/// says what it was.
const CLAIM_ID_PREFIX: &str = "consolidation-claim-";

/// A retained routing fact, deliberately separate from complete environment identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ToolOnlyDiagnostic {
    pub id: String,
    pub schema_version: String,
    pub record_kind: String,
    pub namespace: String,
    pub host_actor: String,
    pub run_id: String,
    pub snapshot_id: String,
    pub snapshot_digest: String,
    pub application_id: String,
    pub application_digest: String,
    pub route: String,
    pub consumer: String,
    pub state: String,
    pub failure_kind: String,
}

pub(crate) fn tool_only_diagnostic_id(namespace: &str, run_id: &str) -> Result<String> {
    Ok(format!(
        "monitor-env-diag-{}",
        &fingerprint(&(TOOL_ONLY_DIAGNOSTIC_SCHEMA, namespace, run_id))?[..32]
    ))
}

fn is_tool_only_not_attached(
    snapshot: &RunApplicationSnapshot,
    application: &HostApplicationRecord,
) -> bool {
    snapshot.capability_level == evo_core::contract::CapabilityLevel::ToolOnly
        && !snapshot.projection.instructions.is_empty()
        && application.receipt.as_ref().is_some_and(|receipt| {
            receipt.capability_level == evo_core::contract::CapabilityLevel::ToolOnly
        })
        && application_status(snapshot, application) == ApplicationStatus::OfferedNotAttached
}

// The application writer has already passed its actual Current/material gates.
// Its new-write and replay commits call this same Session function; no service
// run or second transaction is needed to retain the routing fact.
pub(crate) async fn record_tool_only_diagnostic_in_session(
    session: &mut Session,
    ctx: &Context,
    snapshot: &RunApplicationSnapshot,
    application: &HostApplicationRecord,
) -> Result<()> {
    if !is_tool_only_not_attached(snapshot, application) {
        return Ok(());
    }
    let snapshot_body = session
        .need::<evo_core::contract::StrictJsonValue>(ctx, ARTIFACT_KIND, &snapshot.id)
        .await?
        .0;
    let application_body = session
        .need::<evo_core::contract::StrictJsonValue>(ctx, RECEIPT_KIND, &application.id)
        .await?
        .0;
    let diagnostic = ToolOnlyDiagnostic {
        id: tool_only_diagnostic_id(ctx.namespace(), &snapshot.run_id)?,
        schema_version: TOOL_ONLY_DIAGNOSTIC_SCHEMA.into(),
        record_kind: "tool_only_diagnostic".into(),
        namespace: ctx.namespace().into(),
        host_actor: ctx.actor().into(),
        run_id: snapshot.run_id.clone(),
        snapshot_id: snapshot.id.clone(),
        snapshot_digest: crate::formal_authority::content_digest(&snapshot_body)?,
        application_id: application.id.clone(),
        application_digest: crate::formal_authority::content_digest(&application_body)?,
        route: "environment".into(),
        consumer: "inspect".into(),
        state: "retained".into(),
        failure_kind: "host_capability_tool_only".into(),
    };
    if let Some(existing) = session
        .get::<ToolOnlyDiagnostic>(ctx, ARTIFACT_KIND, &diagnostic.id)
        .await?
    {
        if existing != diagnostic {
            return Err(Error::Conflict(
                "tool-only diagnostic id reused with different facts".into(),
            ));
        }
        // Replays also require the original two edges and authenticated sources.
        load_tool_only_diagnostic_in_session(session, ctx, &diagnostic.id, &snapshot.run_id)
            .await?;
        return Ok(());
    }
    crate::revocation_gate::ensure_dependencies_live(
        ctx,
        session,
        &[
            (ARTIFACT_KIND.into(), snapshot.id.clone()),
            (RECEIPT_KIND.into(), application.id.clone()),
        ],
        "tool-only diagnostic",
    )
    .await?;
    session
        .put(ctx, ARTIFACT_KIND, &diagnostic.id, ctx.actor(), &diagnostic)
        .await?;
    session
        .put_edge(
            ctx,
            ARTIFACT_KIND,
            &diagnostic.id,
            ARTIFACT_KIND,
            &snapshot.id,
        )
        .await?;
    session
        .put_edge(
            ctx,
            ARTIFACT_KIND,
            &diagnostic.id,
            RECEIPT_KIND,
            &application.id,
        )
        .await?;
    crate::formal_authority::attest_content(
        session,
        ctx,
        ARTIFACT_KIND,
        &diagnostic.id,
        &diagnostic,
    )
    .await
}

/// Loads this routing version and its complete authenticated source closure.
pub(crate) async fn load_tool_only_diagnostic_in_session(
    session: &mut Session,
    ctx: &Context,
    id: &str,
    run_id: &str,
) -> Result<Option<ToolOnlyDiagnostic>> {
    let Some(body) = session
        .get::<evo_core::contract::StrictJsonValue>(ctx, ARTIFACT_KIND, id)
        .await?
        .map(|value| value.0)
    else {
        return Ok(None);
    };
    if body["schema_version"] != TOOL_ONLY_DIAGNOSTIC_SCHEMA {
        // A retained locator whose body was removed or changed cannot become
        // usable Skill evidence through the historical/cache return path.
        if id == tool_only_diagnostic_id(ctx.namespace(), run_id)? {
            return Err(Error::Conflict(
                "invalid or redacted tool-only diagnostic schema".into(),
            ));
        }
        return Ok(None);
    }
    let diagnostic: ToolOnlyDiagnostic = serde_json::from_value(body.clone())
        .map_err(|_| Error::Conflict("invalid tool-only diagnostic body".into()))?;
    if diagnostic.id != id
        || diagnostic.id != tool_only_diagnostic_id(ctx.namespace(), run_id)?
        || diagnostic.namespace != ctx.namespace()
        || diagnostic.host_actor != ctx.actor()
        || diagnostic.run_id != run_id
        || diagnostic.record_kind != "tool_only_diagnostic"
        || diagnostic.route != "environment"
        || diagnostic.consumer != "inspect"
        || diagnostic.state != "retained"
        || diagnostic.failure_kind != "host_capability_tool_only"
    {
        return Err(Error::Conflict(
            "tool-only diagnostic scope or route differs".into(),
        ));
    }
    crate::formal_authority::require_content_witness(
        session,
        ctx,
        ARTIFACT_KIND,
        id,
        &body,
        Role::Host,
    )
    .await?;
    crate::revocation_gate::ensure_dependencies_live(
        ctx,
        session,
        &[(ARTIFACT_KIND.into(), id.into())],
        "tool-only diagnostic",
    )
    .await?;
    let edges = session.dependency_edges(ctx, ARTIFACT_KIND, id).await?;
    if edges.len() != 2
        || !edges.contains(&(ARTIFACT_KIND.into(), diagnostic.snapshot_id.clone()))
        || !edges.contains(&(RECEIPT_KIND.into(), diagnostic.application_id.clone()))
    {
        return Err(Error::Conflict(
            "tool-only diagnostic lacks its actual source edges".into(),
        ));
    }
    // Read the complete original wire, rather than serializing the shared view.
    let snapshot_body = session
        .need::<evo_core::contract::StrictJsonValue>(ctx, ARTIFACT_KIND, &diagnostic.snapshot_id)
        .await?
        .0;
    let application_body = session
        .need::<evo_core::contract::StrictJsonValue>(ctx, RECEIPT_KIND, &diagnostic.application_id)
        .await?
        .0;
    if crate::formal_authority::content_digest(&snapshot_body)? != diagnostic.snapshot_digest
        || crate::formal_authority::content_digest(&application_body)?
            != diagnostic.application_digest
    {
        return Err(Error::Conflict(
            "tool-only diagnostic source content changed".into(),
        ));
    }
    crate::formal_authority::require_content_witness(
        session,
        ctx,
        ARTIFACT_KIND,
        &diagnostic.snapshot_id,
        &snapshot_body,
        Role::Host,
    )
    .await?;
    let snapshot: RunApplicationSnapshot = serde_json::from_value(snapshot_body)
        .map_err(|_| Error::Conflict("invalid tool-only diagnostic snapshot".into()))?;
    let application: HostApplicationRecord = serde_json::from_value(application_body)
        .map_err(|_| Error::Conflict("invalid tool-only diagnostic application".into()))?;
    if snapshot.id != diagnostic.snapshot_id
        || snapshot.run_id != run_id
        || application.id != diagnostic.application_id
        || application
            .receipt
            .as_ref()
            .is_none_or(|receipt| receipt.attested_by != diagnostic.host_actor)
        || !is_tool_only_not_attached(&snapshot, &application)
    {
        return Err(Error::Conflict(
            "tool-only diagnostic differs from frozen offering".into(),
        ));
    }
    validate_host_application(session, ctx, &snapshot, &application).await?;
    Ok(Some(diagnostic))
}

fn validate_digest(value: &str, name: &str) -> Result<()> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(Error::Invalid(format!("{name} must be a lowercase sha256")));
    }
    Ok(())
}

fn canonical_strings(mut values: Vec<String>, name: &str) -> Result<Vec<String>> {
    for value in &values {
        identifier(value)?;
    }
    values.sort();
    if values.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(Error::Conflict(format!("duplicate {name}")));
    }
    Ok(values)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentIdentityRecord {
    pub id: String,
    pub schema_version: String,
    pub identity_digest: String,
    pub namespace: String,
    pub evidence_scope: EnvironmentEvidenceScope,
    pub profile_id: String,
    pub release_id: Option<String>,
    pub bundle_digest: Option<String>,
    pub environment_digest: String,
    pub model_identity: String,
    pub ordered_tools: Vec<String>,
    pub host_id: String,
    pub host_version: String,
    pub host_surface_digest: String,
    pub host_capabilities_digest: String,
    pub mandatory_context_digest: String,
    pub development_manifest_digest: String,
    pub grader_digest: String,
    pub generation_strategy_digest: String,
    pub revoke_watermark: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentIdentityRecordV3 {
    pub id: String,
    pub schema_version: String,
    pub identity_digest: String,
    pub namespace: String,
    pub evidence_scope: EnvironmentEvidenceScope,
    pub profile_id: String,
    pub release_id: Option<String>,
    pub bundle_digest: Option<String>,
    pub environment_digest: String,
    pub model_identity: String,
    pub ordered_tools: Vec<String>,
    pub host_id: String,
    pub host_version: String,
    pub host_surface_digest: String,
    pub host_capabilities_digest: String,
    pub mandatory_context_digest: String,
    pub development_manifest_digest: String,
    pub grader_digest: String,
    pub generation_strategy_digest: String,
    pub revoke_watermark: u64,
    pub run_scope: Option<String>,
    pub system_snapshot: evo_core::contract::SystemSnapshotV3,
    pub host_capabilities: evo_core::contract::HostCapabilities,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentView {
    pub id: String,
    pub schema_version: String,
    pub identity_digest: String,
    pub namespace: String,
    pub evidence_scope: EnvironmentEvidenceScope,
    pub profile_id: String,
    pub release_id: Option<String>,
    pub bundle_digest: Option<String>,
    pub environment_digest: String,
    pub model_identity: String,
    pub ordered_tools: Vec<String>,
    pub host_id: String,
    pub host_version: String,
    pub host_surface_digest: String,
    pub host_capabilities_digest: String,
    pub mandatory_context_digest: String,
    pub development_manifest_digest: String,
    pub grader_digest: String,
    pub generation_strategy_digest: String,
    pub revoke_watermark: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum EnvironmentOriginal {
    Legacy(Box<EnvironmentIdentityRecord>),
    Complete(Box<EnvironmentIdentityRecordV3>),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedEnvironment {
    original: EnvironmentOriginal,
    view: EnvironmentView,
}
impl LoadedEnvironment {
    fn from_original(original: EnvironmentOriginal) -> Self {
        macro_rules! view {
            ($value:expr) => {{
                let value = $value;
                EnvironmentView {
                    id: value.id.clone(),
                    schema_version: value.schema_version.clone(),
                    identity_digest: value.identity_digest.clone(),
                    namespace: value.namespace.clone(),
                    evidence_scope: value.evidence_scope,
                    profile_id: value.profile_id.clone(),
                    release_id: value.release_id.clone(),
                    bundle_digest: value.bundle_digest.clone(),
                    environment_digest: value.environment_digest.clone(),
                    model_identity: value.model_identity.clone(),
                    ordered_tools: value.ordered_tools.clone(),
                    host_id: value.host_id.clone(),
                    host_version: value.host_version.clone(),
                    host_surface_digest: value.host_surface_digest.clone(),
                    host_capabilities_digest: value.host_capabilities_digest.clone(),
                    mandatory_context_digest: value.mandatory_context_digest.clone(),
                    development_manifest_digest: value.development_manifest_digest.clone(),
                    grader_digest: value.grader_digest.clone(),
                    generation_strategy_digest: value.generation_strategy_digest.clone(),
                    revoke_watermark: value.revoke_watermark,
                }
            }};
        }
        let view = match &original {
            EnvironmentOriginal::Legacy(v) => view!(v),
            EnvironmentOriginal::Complete(v) => view!(v),
        };
        Self { original, view }
    }
    pub fn complete(&self) -> Option<&EnvironmentIdentityRecordV3> {
        match &self.original {
            EnvironmentOriginal::Complete(v) => Some(v),
            _ => None,
        }
    }
    pub fn legacy(&self) -> Option<&EnvironmentIdentityRecord> {
        match &self.original {
            EnvironmentOriginal::Legacy(v) => Some(v),
            _ => None,
        }
    }
}
impl From<EnvironmentIdentityRecord> for LoadedEnvironment {
    fn from(v: EnvironmentIdentityRecord) -> Self {
        Self::from_original(EnvironmentOriginal::Legacy(Box::new(v)))
    }
}
impl From<EnvironmentIdentityRecordV3> for LoadedEnvironment {
    fn from(v: EnvironmentIdentityRecordV3) -> Self {
        Self::from_original(EnvironmentOriginal::Complete(Box::new(v)))
    }
}
impl std::ops::Deref for LoadedEnvironment {
    type Target = EnvironmentView;
    fn deref(&self) -> &Self::Target {
        &self.view
    }
}
impl Serialize for LoadedEnvironment {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        match &self.original {
            EnvironmentOriginal::Legacy(v) => v.serialize(s),
            EnvironmentOriginal::Complete(v) => v.serialize(s),
        }
    }
}
impl<'de> Deserialize<'de> for LoadedEnvironment {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let value = evo_core::contract::StrictJsonValue::deserialize(d)?.0;
        match value
            .get("schema_version")
            .and_then(serde_json::Value::as_str)
        {
            Some(ENVIRONMENT_IDENTITY_SCHEMA) => {
                serde_json::from_value::<EnvironmentIdentityRecord>(value)
                    .map(Self::from)
                    .map_err(serde::de::Error::custom)
            }
            Some(ENVIRONMENT_IDENTITY_SCHEMA_V3) => {
                let v: EnvironmentIdentityRecordV3 =
                    serde_json::from_value(value).map_err(serde::de::Error::custom)?;
                v.validate().map_err(serde::de::Error::custom)?;
                Ok(Self::from(v))
            }
            _ => Err(serde::de::Error::custom("unsupported environment schema")),
        }
    }
}
impl EnvironmentIdentityRecordV3 {
    pub fn recompute_identity(&self) -> Result<String> {
        let mut original = serde_json::to_value(self).map_err(|_| Error::Internal)?;
        let fields = original.as_object_mut().ok_or(Error::Internal)?;
        fields.remove("id");
        fields.remove("identity_digest");
        evo_core::canonical_fingerprint(&("rsia.monitoring.environment.identity.v3", original))
    }
    pub fn validate(&self) -> Result<()> {
        identifier(&self.profile_id)?;
        self.system_snapshot.validate()?;
        for (value, name) in [
            (
                &self.development_manifest_digest,
                "development manifest digest",
            ),
            (&self.grader_digest, "grader digest"),
            (
                &self.generation_strategy_digest,
                "generation strategy digest",
            ),
        ] {
            validate_digest(value, name)?;
        }
        if self.schema_version != ENVIRONMENT_IDENTITY_SCHEMA_V3
            || self.id != format!("monitor-env-v3-{}", self.identity_digest)
            || self.identity_digest != self.recompute_identity()?
            || self.profile_id != self.system_snapshot.profile_id
            || self.model_identity != self.system_snapshot.model_id
            || self.ordered_tools != self.system_snapshot.tools
            || self.host_id != self.system_snapshot.host_id
            || self.host_version != self.system_snapshot.host_version
            || self.mandatory_context_digest != self.system_snapshot.mandatory_context_digest
            || self.host_capabilities_digest != fingerprint(&self.host_capabilities)?
            || self.environment_digest
                != self
                    .system_snapshot
                    .environment_digest(&self.host_capabilities)?
            || ((self.evidence_scope == EnvironmentEvidenceScope::ProgramFixture)
                != self.run_scope.is_some())
        {
            return Err(Error::Conflict(
                "complete environment original binding differs".into(),
            ));
        }
        if let Some(run) = &self.run_scope {
            identifier(run)?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnvironmentEvidenceScope {
    TrustedExecution,
    ProgramFixture,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplicationStatus {
    NotSelected,
    OfferedNotAttached,
    AttachedNotUsed,
    Used,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityStatus {
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeploymentObservation {
    pub id: String,
    pub schema_version: String,
    pub run_id: String,
    pub environment_id: String,
    pub snapshot_id: String,
    pub application_id: String,
    pub request_digest: String,
    pub execution_receipt_id: Option<String>,
    pub application_status: ApplicationStatus,
    pub quality_status: QualityStatus,
}

#[derive(Debug, Clone)]
pub struct RecordEnvironmentRequest {
    pub run_id: String,
    pub development_manifest_digest: String,
    pub grader_digest: String,
    pub generation_strategy_digest: String,
    pub revoke_watermark: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedEnvironment {
    pub environment: LoadedEnvironment,
    pub observation: DeploymentObservation,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceDependency {
    pub id: String,
    pub content_digest: String,
}

/// One manifest task before and after the candidate within a completed cycle.
///
/// `class` is the pure pass/fail transition from `classify_consolidation_pair`
/// (plan §11.5, V091.c). The scores are recorded evidence only: a rise in score
/// never turns a failure into an improvement or a pass into a non-regression.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskPairV1 {
    pub task_id: String,
    pub parent_passed: bool,
    pub candidate_passed: bool,
    pub class: ConsolidationClass,
    pub parent_score_micros: u32,
    pub candidate_score_micros: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsolidationScope {
    pub namespace: String,
    pub skill_id: String,
    pub profile_id: String,
    pub development_manifest_digest: String,
    pub environment_id: String,
    pub environment_identity_digest: String,
    pub environment_digest: String,
    pub grader_digest: String,
    pub generation_strategy_digest: String,
    pub parent_skill_digest: String,
    pub parent_bundle_digest: String,
    pub billing_scope: String,
    pub root_budget_id: String,
    pub revoke_watermark: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DevelopmentCycleRecord {
    pub id: String,
    pub schema_version: String,
    pub scope_id: String,
    pub ordinal: u64,
    pub report_fact_id: String,
    pub report_digest: String,
    pub request_id: String,
    pub candidate_bundle_digest: String,
    pub execution_receipt_id: String,
    pub usage_record_ids: Vec<String>,
    pub provenance: DevelopmentExecutionProvenance,
    /// One entry per reported task, in report order (`v1` kept a score-biased
    /// `pair_classes` list without task ids instead).
    pub pairs: Vec<TaskPairV1>,
    pub has_contrast: bool,
    pub sources: Vec<SourceDependency>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DevelopmentReportBinding {
    schema_version: String,
    id: String,
    report_fact_id: String,
    scope_id: String,
    cycle_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsolidationScopeIndex {
    pub id: String,
    pub schema_version: String,
    pub scope: ConsolidationScope,
    pub cycle_ids: Vec<String>,
    pub report_fact_ids: Vec<String>,
    pub claim_ids: BTreeMap<u64, String>,
    pub invalidated_by: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CompleteDevelopmentCycleRequest {
    pub skill_id: String,
    pub profile_id: String,
    pub environment_id: String,
    pub development_manifest_digest: String,
    pub grader_digest: String,
    pub generation_strategy_digest: String,
    pub parent_skill_digest: String,
    pub parent_bundle_digest: String,
    pub billing_scope: String,
    pub root_budget_id: String,
    pub report_fact_id: String,
    pub source_ids: Vec<String>,
    pub revoke_watermark: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsolidationClaimState {
    Claimed,
    NoContrast,
    Running,
    CompletedNoChange,
    CompletedCandidate,
    CompletedRejected,
    CompletedUncertain,
    CompletedRevoked,
    BlockedBudget,
    /// A generation with a contrast that never ran before a later generation was
    /// claimed (plan L851): explicitly terminal, never dispatchable.
    GenerationExpired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsolidationClaim {
    pub id: String,
    pub schema_version: String,
    pub scope_id: String,
    pub generation: u64,
    pub cycle_ids: Vec<String>,
    pub sources: Vec<SourceDependency>,
    pub revoke_watermark: u64,
    pub state: ConsolidationClaimState,
    pub execution_input_digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimOutcome {
    NotEligible { completed_cycles: usize },
    Claimed(ConsolidationClaim),
    AlreadyClaimed(ConsolidationClaim),
}

/// A claim attempt made inside a caller's Session, with what the management
/// trigger reports beyond [`ClaimOutcome`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GenerationClaim {
    pub(crate) outcome: ClaimOutcome,
    pub(crate) completed_cycles: usize,
    /// Older generations this attempt wrote as terminal (`no_contrast` or
    /// `generation_expired`), ascending.
    pub(crate) terminated_generations: Vec<u64>,
}

/// What the consolidation trigger made of a closed cycle; see
/// [`MonitoringCoordinator::close_development_cycle_and_trigger`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsolidationTrigger {
    /// Fewer than two cycles are complete, so no generation exists to claim.
    NotEligible,
    /// This call claimed the generation. `state` is `NoContrast` when neither of
    /// its two cycles held a before/after difference.
    Claimed {
        claim_id: String,
        state: ConsolidationClaimState,
    },
    /// The newest complete generation was claimed by an earlier call.
    AlreadyClaimed { claim_id: String },
    /// The cycle is closed and kept, but the claim could not be made or read just
    /// now (a source was revoked, the claim was redacted, the scope drifted, a
    /// storage failure...). Nothing was rolled back; `reason` names the failure.
    Unavailable { reason: String },
}

/// A closed development cycle together with its consolidation trigger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleTriggerOutcome {
    pub cycle: DevelopmentCycleRecord,
    pub trigger: ConsolidationTrigger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConsolidationRunOutcome {
    NoChange,
    Candidate,
    Rejected,
    Uncertain,
    Revoked,
    BlockedBudget,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsolidationRunRecord {
    pub id: String,
    pub schema_version: String,
    pub claim_id: String,
    pub input_digest: Option<String>,
    pub outcome: ConsolidationRunOutcome,
    /// The bounded terminal category of the outcome: [`terminal_category`] of its
    /// reason. Since the classes of the optimization step (`StepTerminalClass`) the
    /// reason of a step outcome is always a fixed code, so the category is that code:
    /// no text of an error, a model or a source is kept here. A record written before
    /// the classes holds the bounded prefix of the free text its step reported, and is
    /// read as it is.
    pub reason: String,
    pub budget_call_ids: Vec<String>,
    /// Set exactly when `outcome` is `Candidate`: the durable proposal that was
    /// written before this terminal record. Records written before proposals
    /// existed deserialize as `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
}

/// The most bytes the terminal category of a run record holds.
const TERMINAL_CATEGORY_MAX_BYTES: usize = 128;
/// The category of an outcome that gave no reason (the fixed codes of the step's
/// classes are never empty, so only a caller outside the step can give none).
const TERMINAL_CATEGORY_UNSPECIFIED: &str = "unspecified";
/// What ends a cut category, right before the digest: the ellipsis `U+2026`, `#`.
const TERMINAL_CATEGORY_MARK: &str = "\u{2026}#";
/// Hex digits of the sha256 of the whole reason that a cut category keeps.
const TERMINAL_CATEGORY_DIGEST_HEX: usize = 16;

/// Derives the terminal category a consolidation run record stores from the raw
/// reason of its outcome (plan section 11.5: every outcome, a rejection included,
/// ends in a durable terminal record).
///
/// It is a pure function of `reason`, so a re-entry that reaches the same outcome
/// derives the same category and the idempotent comparisons of the terminal record
/// keep holding:
///
/// * a reason of 1..=128 bytes is kept as it is;
/// * an empty reason is `unspecified`;
/// * a longer reason is cut on a UTF-8 character boundary and ends in the ellipsis
///   `U+2026`, `#` and the first 16 hex digits of the sha256 of the whole reason,
///   128 bytes at most in all.
///
/// The run record does not keep the full reason anywhere else: a terminal record
/// survives a source revocation, and a long reason can carry model- or
/// source-derived text. The cut prefix and the digest are what it keeps to tell
/// one outcome from another. The reason a consolidation run passes is the fixed code of
/// the step's terminal class (`StepTerminalClass::code`), which is short and carries no
/// such text, so in practice the category is the code itself; the bound stays for the
/// callers that give a longer reason, and for records written before the classes.
pub fn terminal_category(reason: &str) -> String {
    if reason.is_empty() {
        return TERMINAL_CATEGORY_UNSPECIFIED.into();
    }
    if reason.len() <= TERMINAL_CATEGORY_MAX_BYTES {
        return reason.into();
    }
    let suffix = format!(
        "{TERMINAL_CATEGORY_MARK}{}",
        &hash(reason.as_bytes())[..TERMINAL_CATEGORY_DIGEST_HEX]
    );
    let mut end = TERMINAL_CATEGORY_MAX_BYTES - suffix.len();
    while !reason.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{suffix}", &reason[..end])
}

/// The durable form of a `Candidate` consolidation outcome (plan §11.5). It
/// freezes the candidate bundle and the evidence it came from so a later
/// release candidate is staged from stored facts, never from a caller's memory.
/// A proposal is not an approval: the complete candidate chain (development
/// selection, formal evaluation, human approval) still applies and Active is
/// never rewritten here.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsolidationProposal {
    pub id: String,
    pub schema_version: String,
    pub claim_id: String,
    pub scope_id: String,
    pub cycle_ids: Vec<String>,
    /// Fingerprint of the per-task pairings of the claim's two cycles.
    pub pairs_digest: String,
    pub parent_skill_digest: String,
    pub parent_bundle_digest: String,
    pub candidate_skill_digest: String,
    pub candidate_bundle: ResolvedBundle,
    pub candidate_bundle_digest: String,
    pub selection_digest: String,
    /// The optimization journal's terminal `StepCompleted` fact this candidate
    /// was read from; it also holds the edit, patch and report.
    pub terminal_fact_id: String,
    pub sources: Vec<SourceDependency>,
    /// `ProgramFixture` when the environment or any backing cycle is fixture
    /// evidence. Fixture proposals may be staged; formal approval still refuses
    /// fixture evidence (`ReleaseStore::approve_verified`).
    pub provenance: EnvironmentEvidenceScope,
    pub environment_digest: String,
    pub revoke_watermark: u64,
}

/// Current content retains the complete v3 bundle; this DTO grants no authority.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CurrentConsolidationProposal {
    pub id: String,
    pub schema_version: String,
    pub claim_id: String,
    pub scope_id: String,
    pub cycle_ids: Vec<String>,
    /// Fingerprint of the per-task pairings of the claim's two cycles.
    pub pairs_digest: String,
    pub parent_skill_digest: String,
    pub parent_bundle_digest: String,
    pub candidate_skill_digest: String,
    pub candidate_bundle: ResolvedBundleV3,
    pub candidate_bundle_digest: String,
    pub selection_digest: String,
    /// The optimization journal's terminal `StepCompleted` fact this candidate
    /// was read from; it also holds the edit, patch and report.
    pub terminal_fact_id: String,
    pub sources: Vec<SourceDependency>,
    /// `ProgramFixture` when the environment or any backing cycle is fixture
    /// evidence. Fixture proposals may be staged; formal approval still refuses
    /// fixture evidence (`ReleaseStore::approve_verified`).
    pub provenance: EnvironmentEvidenceScope,
    pub environment_digest: String,
    pub revoke_watermark: u64,
}

/// Result of staging a proposal as a release candidate. No release, pointer or
/// Active state exists after staging. `provenance` is recomputed from the claim's
/// frozen environment and cycles at staging time, never read back from the stored
/// proposal.
#[derive(Debug, Clone)]
pub struct StagedConsolidationCandidate {
    pub candidate: ReleaseCandidateRecord,
    pub proposal_id: String,
    pub provenance: EnvironmentEvidenceScope,
}

#[derive(Debug, Clone)]
pub struct StagedCurrentConsolidationCandidate {
    pub candidate: CurrentReleaseCandidateRecord,
    pub proposal_id: String,
    pub provenance: EnvironmentEvidenceScope,
}

/// The one candidate id a proposal may be staged as. It is written before the
/// candidate, in the transaction that validates the proposal, so neither a crash
/// between the two writes nor a concurrent second call can leave a proposal with
/// two candidates: a call that names any other id is refused and told this one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsolidationStagingBinding {
    /// `consolidation-staging-{proposal id}`: one binding per proposal.
    pub id: String,
    pub schema_version: String,
    pub proposal_id: String,
    pub candidate_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnvironmentDriftRecord {
    pub id: String,
    pub schema_version: String,
    pub previous_environment_id: String,
    pub current_environment_id: String,
    pub previous_identity_digest: String,
    pub current_identity_digest: String,
    pub invalidated_scope_id: String,
    pub reason: String,
}

pub struct MonitoringCoordinator;

#[async_trait]
pub trait ConsolidationModelPort: ModelPort {
    async fn trusted_budget_binding(&self, namespace: &str) -> Result<BudgetPortBinding>;
}

#[async_trait]
impl<T: ModelTransport> ConsolidationModelPort for PersistentModelBroker<T> {
    async fn trusted_budget_binding(&self, namespace: &str) -> Result<BudgetPortBinding> {
        self.budget_binding(namespace).await
    }
}

#[async_trait]
pub trait ConsolidationDevRunner: DevRunner {
    async fn trusted_budget_binding(&self, namespace: &str) -> Result<BudgetPortBinding>;
}

impl MonitoringCoordinator {
    pub async fn record_environment_from_run(
        ctx: &Context,
        store: &Store,
        request: RecordEnvironmentRequest,
    ) -> Result<RecordedEnvironment> {
        ctx.require(&[Role::Host, Role::Admin])?;
        identifier(&request.run_id)?;
        for (value, name) in [
            (
                &request.development_manifest_digest,
                "development manifest digest",
            ),
            (&request.grader_digest, "grader digest"),
            (
                &request.generation_strategy_digest,
                "generation strategy digest",
            ),
        ] {
            validate_digest(value, name)?;
        }
        let mut session = store.session().await?;
        let snapshot =
            ReleaseStore::validate_run_snapshot_live_in_session(ctx, &mut session, &request.run_id)
                .await?;
        let application_id = format!("host-application-{}", request.run_id);
        let application: HostApplicationRecord =
            session.need(ctx, RECEIPT_KIND, &application_id).await?;
        validate_host_application(&mut session, ctx, &snapshot, &application).await?;
        require_watermark(&mut session, ctx, request.revoke_watermark).await?;

        let evidence_scope = if application.execution_receipt_id.is_some() {
            EnvironmentEvidenceScope::TrustedExecution
        } else {
            EnvironmentEvidenceScope::ProgramFixture
        };
        let complete_run = snapshot.current_v3().ok_or_else(|| {
            Error::Conflict("legacy run cannot create a current environment".into())
        })?;
        let mut complete_environment = EnvironmentIdentityRecordV3 {
            id: String::new(),
            schema_version: ENVIRONMENT_IDENTITY_SCHEMA_V3.into(),
            identity_digest: String::new(),
            namespace: ctx.namespace().into(),
            evidence_scope,
            profile_id: snapshot.profile_id.clone(),
            release_id: snapshot.release_id.clone(),
            bundle_digest: snapshot.bundle_digest.clone(),
            environment_digest: snapshot.environment_digest.clone(),
            model_identity: snapshot.system_snapshot.model_id.clone(),
            ordered_tools: snapshot.system_snapshot.tools.clone(),
            host_id: snapshot.system_snapshot.host_id.clone(),
            host_version: snapshot.system_snapshot.host_version.clone(),
            host_surface_digest: snapshot.host_surface_digest.clone(),
            host_capabilities_digest: snapshot.host_capabilities_digest.clone(),
            mandatory_context_digest: snapshot.system_snapshot.mandatory_context_digest.clone(),
            development_manifest_digest: request.development_manifest_digest,
            grader_digest: request.grader_digest,
            generation_strategy_digest: request.generation_strategy_digest,
            revoke_watermark: request.revoke_watermark,
            run_scope: (evidence_scope == EnvironmentEvidenceScope::ProgramFixture)
                .then(|| request.run_id.clone()),
            system_snapshot: complete_run.system_snapshot.clone(),
            host_capabilities: complete_run.host_capabilities.clone(),
        };
        complete_environment.identity_digest = complete_environment.recompute_identity()?;
        complete_environment.id =
            format!("monitor-env-v3-{}", complete_environment.identity_digest);
        complete_environment.validate()?;
        let environment_id = complete_environment.id.clone();
        let environment = LoadedEnvironment::from(complete_environment);
        put_immutable(&mut session, ctx, &environment.id, &environment).await?;
        session
            .put_edge(
                ctx,
                ARTIFACT_KIND,
                &environment.id,
                ARTIFACT_KIND,
                &snapshot.id,
            )
            .await?;
        session
            .put_edge(
                ctx,
                ARTIFACT_KIND,
                &environment.id,
                RECEIPT_KIND,
                &application.id,
            )
            .await?;

        if let Some(execution_id) = &application.execution_receipt_id {
            session
                .put_edge(
                    ctx,
                    ARTIFACT_KIND,
                    &environment.id,
                    ARTIFACT_KIND,
                    execution_id,
                )
                .await?;
        }

        let application_status = application_status(&snapshot, &application);
        let observation = DeploymentObservation {
            id: format!(
                "monitor-observation-env3-v1-{}",
                evo_core::canonical_fingerprint(&(
                    "rsia.monitoring.observation.env3.identity.v1",
                    &request.run_id,
                    &environment_id,
                ))?
            ),
            schema_version: DEPLOYMENT_OBSERVATION_SCHEMA.into(),
            run_id: request.run_id,
            environment_id,
            snapshot_id: snapshot.id.clone(),
            application_id: application.id,
            request_digest: application.actual_request_digest,
            execution_receipt_id: application.execution_receipt_id,
            application_status,
            quality_status: QualityStatus::Unknown,
        };
        put_immutable(&mut session, ctx, &observation.id, &observation).await?;
        session
            .put_edge(
                ctx,
                ARTIFACT_KIND,
                &observation.id,
                ARTIFACT_KIND,
                &environment.id,
            )
            .await?;
        session
            .put_edge(
                ctx,
                ARTIFACT_KIND,
                &observation.id,
                RECEIPT_KIND,
                &observation.application_id,
            )
            .await?;
        if let Some(execution_id) = &observation.execution_receipt_id {
            session
                .put_edge(
                    ctx,
                    ARTIFACT_KIND,
                    &observation.id,
                    ARTIFACT_KIND,
                    execution_id,
                )
                .await?;
        }
        session
            .audit(ctx, "monitoring.environment.record", &environment.id)
            .await?;
        session.commit().await?;
        Ok(RecordedEnvironment {
            environment,
            observation,
        })
    }

    /// Closes one completed development cycle from its E03 `DevelopmentObserved`
    /// fact, in one transaction.
    ///
    /// How the receipts behind the fact are checked follows what the report says
    /// about itself, and only a fixture stays a fixture:
    ///
    /// - `provenance == Fixture`: the original path. The receipt ids are opaque
    ///   objects that must exist under their own ids, and the cycle is labeled
    ///   `Fixture` (fixture evidence; a proposal built on it stays
    ///   `ProgramFixture`).
    /// - any other declared provenance grants nothing by itself. The fact and its
    ///   request half must pass the E03 observation gate
    ///   (`verified_development_observation_in_session`) in this very transaction:
    ///   typed execution, grader and run receipts, the Admin-registered control,
    ///   persisted budget rows and server-recomputed scores. The verified view must
    ///   then agree with the report and the cycle scope item by item. A fact that
    ///   declares itself non-fixture but cannot pass is refused, and the cycle's
    ///   label is what the verified receipts attest (`RegisteredPureFunction`), not
    ///   what the report claims.
    ///
    /// The development run of a consolidation cannot be closed as a cycle (see
    /// [`MonitoringCoordinator::run_consolidation`]); that is a `Conflict`.
    pub async fn close_development_cycle(
        ctx: &Context,
        store: &Store,
        request: CompleteDevelopmentCycleRequest,
    ) -> Result<DevelopmentCycleRecord> {
        let mut session = store.session().await?;
        let cycle = Self::close_development_cycle_in_session(ctx, &mut session, request).await?;
        session.commit().await?;
        Ok(cycle)
    }

    /// [`Self::close_development_cycle`] inside the caller's Session: every read
    /// and write happens there and nothing is committed, so the management
    /// trigger can close the cycle and claim in one transaction.
    pub(crate) async fn close_development_cycle_in_session(
        ctx: &Context,
        session: &mut Session,
        request: CompleteDevelopmentCycleRequest,
    ) -> Result<DevelopmentCycleRecord> {
        ctx.require(&[Role::Worker, Role::Admin])?;
        validate_cycle_request(&request)?;
        let root = session
            .root_budget(ctx, &request.billing_scope)
            .await?
            .ok_or(Error::Budget)?;
        if root.root_budget_id != request.root_budget_id {
            return Err(Error::Conflict(
                "development cycle root budget mismatch".into(),
            ));
        }
        require_watermark(session, ctx, request.revoke_watermark).await?;
        let source_ids = canonical_strings(request.source_ids.clone(), "cycle source")?;
        if source_ids.is_empty() {
            return Err(Error::Invalid("completed cycle requires sources".into()));
        }
        validate_stored_sources(session, ctx, &source_ids, request.revoke_watermark).await?;
        let sources = load_source_dependencies(session, ctx, &source_ids).await?;
        let environment: LoadedEnvironment = session
            .need(ctx, ARTIFACT_KIND, &request.environment_id)
            .await?;
        validate_environment_live(session, ctx, &environment).await?;
        if environment.namespace != ctx.namespace()
            || environment.profile_id != request.profile_id
            || environment.development_manifest_digest != request.development_manifest_digest
            || environment.grader_digest != request.grader_digest
            || environment.generation_strategy_digest != request.generation_strategy_digest
            || environment.revoke_watermark != request.revoke_watermark
        {
            return Err(Error::Conflict(
                "cycle differs from frozen environment".into(),
            ));
        }
        let fact: StageFact = session
            .need(ctx, ARTIFACT_KIND, &request.report_fact_id)
            .await?;
        fact.validate()?;
        reject_consolidation_own_episode(session, ctx, &fact.episode_id).await?;
        require_development_observed(ctx, &fact)?;
        let report: DevelopmentRunReport = serde_json::from_value(fact.payload.clone())
            .map_err(|_| Error::Invalid("development fact is not a strict report".into()))?;
        let evidence = CycleEvidence::declared_by(&report);
        validate_development_fact(
            session,
            ctx,
            &fact,
            &source_ids,
            request.revoke_watermark,
            evidence,
        )
        .await?;
        validate_report_scope(&report, &request, &environment)?;
        validate_report_receipts(session, ctx, &fact, &report, evidence).await?;
        if evidence == CycleEvidence::Verified {
            verify_trusted_development(session, ctx, &fact, &report, &request, &environment)
                .await?;
        }
        validate_cycle_cost_evidence(
            session,
            ctx,
            &request.billing_scope,
            &fact.episode_id,
            &report,
        )
        .await?;
        let scope = ConsolidationScope {
            namespace: ctx.namespace().into(),
            skill_id: request.skill_id,
            profile_id: request.profile_id,
            development_manifest_digest: request.development_manifest_digest,
            environment_id: environment.id.clone(),
            environment_identity_digest: environment.identity_digest.clone(),
            environment_digest: environment.environment_digest.clone(),
            grader_digest: request.grader_digest,
            generation_strategy_digest: request.generation_strategy_digest,
            parent_skill_digest: request.parent_skill_digest,
            parent_bundle_digest: request.parent_bundle_digest,
            billing_scope: request.billing_scope,
            root_budget_id: request.root_budget_id,
            revoke_watermark: request.revoke_watermark,
        };
        let scope_id = scope_id(&scope)?;
        let mut index = session
            .get::<ConsolidationScopeIndex>(ctx, ARTIFACT_KIND, &scope_id)
            .await?
            .unwrap_or(ConsolidationScopeIndex {
                id: scope_id.clone(),
                schema_version: CONSOLIDATION_SCOPE_SCHEMA.into(),
                scope: scope.clone(),
                cycle_ids: Vec::new(),
                report_fact_ids: Vec::new(),
                claim_ids: BTreeMap::new(),
                invalidated_by: None,
            });
        if index.scope != scope || index.schema_version != CONSOLIDATION_SCOPE_SCHEMA {
            return Err(Error::Conflict(
                "consolidation scope identity changed".into(),
            ));
        }
        if index.invalidated_by.is_some() {
            return Err(Error::Conflict("consolidation scope is invalidated".into()));
        }
        if let Some(position) = index
            .report_fact_ids
            .iter()
            .position(|id| id == &request.report_fact_id)
        {
            return load_cycle(session, ctx, &index.cycle_ids[position]).await;
        }
        let ordinal = u64::try_from(index.cycle_ids.len())
            .map_err(|_| Error::Invalid("cycle ordinal overflow".into()))?
            .checked_add(1)
            .ok_or_else(|| Error::Invalid("cycle ordinal overflow".into()))?;
        let cycle_id = development_cycle_id(&scope_id, &request.report_fact_id)?;
        let (pairs, has_contrast) = pair_tasks(&report)?;
        let cycle = DevelopmentCycleRecord {
            id: cycle_id.clone(),
            schema_version: DEVELOPMENT_CYCLE_SCHEMA.into(),
            scope_id: scope_id.clone(),
            ordinal,
            report_fact_id: request.report_fact_id.clone(),
            report_digest: fingerprint(&report)?,
            request_id: report.request_id,
            candidate_bundle_digest: report.candidate_bundle_digest,
            execution_receipt_id: report.execution_receipt_id,
            usage_record_ids: canonical_strings(report.usage_record_ids, "usage record")?,
            provenance: evidence.label(report.provenance),
            pairs,
            has_contrast,
            sources,
        };
        let binding = DevelopmentReportBinding {
            schema_version: DEVELOPMENT_REPORT_BINDING_SCHEMA.into(),
            id: format!(
                "development-report-binding-{}",
                &fingerprint(&cycle.report_fact_id)?[..32]
            ),
            report_fact_id: cycle.report_fact_id.clone(),
            scope_id: scope_id.clone(),
            cycle_id: cycle.id.clone(),
        };
        let cycle_delta = u64::from(
            !session
                .capacity_cycle_exists(ctx, &request.report_fact_id)
                .await?,
        );
        session
            .admit_capacity(&[(
                evo_core::capacity::CapacityItem::DevelopmentCycle,
                cycle_delta,
            )])
            .await?;
        put_immutable(session, ctx, &binding.id, &binding).await?;
        put_immutable(session, ctx, &cycle.id, &cycle).await?;
        // The binding names the report fact and cycle of a completed cycle; without
        // an edge revocation cleanup could never reach it.
        session
            .put_edge(ctx, ARTIFACT_KIND, &binding.id, ARTIFACT_KIND, &cycle.id)
            .await?;
        session
            .put_edge(ctx, ARTIFACT_KIND, &cycle.id, ARTIFACT_KIND, &scope_id)
            .await?;
        session
            .put_edge(
                ctx,
                ARTIFACT_KIND,
                &cycle.id,
                ARTIFACT_KIND,
                &cycle.report_fact_id,
            )
            .await?;
        // A verified cycle depends on the typed run receipt, which is what exists
        // under `e03dev-…`; the report's own id for it is not a stored object.
        let receipt_edge = match evidence {
            CycleEvidence::Fixture => cycle.execution_receipt_id.clone(),
            CycleEvidence::Verified => storage_id(RUN_RECEIPT_KIND, &cycle.execution_receipt_id)?,
        };
        session
            .put_edge(ctx, ARTIFACT_KIND, &cycle.id, ARTIFACT_KIND, &receipt_edge)
            .await?;
        for source in &cycle.sources {
            session
                .put_edge(ctx, ARTIFACT_KIND, &cycle.id, "run", &source.id)
                .await?;
        }
        index.cycle_ids.push(cycle_id);
        index.report_fact_ids.push(request.report_fact_id);
        session
            .put(ctx, ARTIFACT_KIND, &scope_id, ctx.actor(), &index)
            .await?;
        session
            .audit(ctx, "monitoring.development_cycle.complete", &cycle.id)
            .await?;
        Ok(cycle)
    }

    /// Closes a development cycle and then triggers the consolidation claim for
    /// the scope it belongs to (E13: at most one consolidation trigger per two
    /// development cycles).
    ///
    /// The cycle is closed first, by [`Self::close_development_cycle`] with all of
    /// its checks; that transaction is committed and its session released before
    /// [`Self::claim_consolidation`] runs in its own. A cycle that cannot be closed
    /// is an `Err` and nothing is claimed. A cycle that was closed stays closed
    /// whatever the claim does: if the claim cannot be made or read (a source was
    /// revoked in between, the claim was redacted, a storage failure) the result is
    /// `Ok` with [`ConsolidationTrigger::Unavailable`], never a rollback.
    ///
    /// The trigger is `claim_consolidation`'s and inherits its semantics:
    /// - a generation is two cycles (`completed cycles / 2`), so the first cycle is
    ///   `NotEligible`, the second `Claimed`, the third `AlreadyClaimed` and the
    ///   fourth claims generation two;
    /// - only the newest complete generation is claimed, and no generation is
    ///   skipped silently (plan L851): the claim also writes every older
    ///   generation that has no claim yet as terminal (`NoContrast` without a
    ///   contrast, `GenerationExpired` with one) and expires an older `Claimed`
    ///   one that never ran;
    /// - two concurrent calls for one generation produce exactly one `Claimed`.
    ///
    /// A trigger is not a run. `Claimed` only freezes the generation: the
    /// consolidation itself (`run_consolidation`) still needs the caller's complete
    /// optimization request and its model and development-runner ports, and a
    /// `NoContrast` claim is finished with `complete_no_contrast`. Nothing here
    /// dispatches a model or a runner, spends budget, or touches Active.
    pub async fn close_development_cycle_and_trigger(
        ctx: &Context,
        store: &Store,
        request: CompleteDevelopmentCycleRequest,
    ) -> Result<CycleTriggerOutcome> {
        let cycle = Self::close_development_cycle(ctx, store, request).await?;
        let claimed = Self::claim_consolidation(ctx, store, &cycle.scope_id).await;
        if matches!(&claimed, Err(Error::ClockRegressed)) {
            return Err(Error::ClockRegressed);
        }
        let trigger = trigger_from_claim(claimed);
        Ok(CycleTriggerOutcome { cycle, trigger })
    }

    pub async fn claim_consolidation(
        ctx: &Context,
        store: &Store,
        scope_id: &str,
    ) -> Result<ClaimOutcome> {
        let mut session = store.session().await?;
        let claimed = Self::claim_consolidation_in_session(ctx, &mut session, scope_id).await?;
        session.commit().await?;
        Ok(claimed.outcome)
    }

    /// [`Self::claim_consolidation`] inside the caller's Session, uncommitted.
    ///
    /// Claiming generation N also settles every older one (plan L851, V100.b: no
    /// generation is skipped silently): a generation without a claim record is
    /// written as terminal (`NoContrast` without a contrast, `GenerationExpired`
    /// with one), and an older claim still `Claimed` (never run) is rewritten to
    /// `GenerationExpired`. Running, blocked and completed claims are left alone.
    /// All of it is validated before the first write and admitted against the
    /// claim capacity at once. An `AlreadyClaimed` newest generation returns
    /// before any of this.
    pub(crate) async fn claim_consolidation_in_session(
        ctx: &Context,
        session: &mut Session,
        scope_id: &str,
    ) -> Result<GenerationClaim> {
        ctx.require(&[Role::Worker, Role::Admin])?;
        identifier(scope_id)?;
        let mut index: ConsolidationScopeIndex = session.need(ctx, ARTIFACT_KIND, scope_id).await?;
        validate_scope_index(&index)?;
        if index.invalidated_by.is_some() {
            return Err(Error::Conflict("consolidation scope is invalidated".into()));
        }
        require_watermark(session, ctx, index.scope.revoke_watermark).await?;
        let completed_cycles = index.cycle_ids.len();
        let generation = u64::try_from(completed_cycles / 2)
            .map_err(|_| Error::Invalid("generation overflow".into()))?;
        if generation == 0 {
            return Ok(GenerationClaim {
                outcome: ClaimOutcome::NotEligible { completed_cycles },
                completed_cycles,
                terminated_generations: Vec::new(),
            });
        }
        if let Some(claim_id) = index.claim_ids.get(&generation) {
            let claim = load_live_claim(session, ctx, claim_id).await?;
            return Ok(GenerationClaim {
                outcome: ClaimOutcome::AlreadyClaimed(claim),
                completed_cycles,
                terminated_generations: Vec::new(),
            });
        }
        let environment: LoadedEnvironment = session
            .need(ctx, ARTIFACT_KIND, &index.scope.environment_id)
            .await?;
        validate_environment_live(session, ctx, &environment).await?;
        if environment.identity_digest != index.scope.environment_identity_digest
            || environment.environment_digest != index.scope.environment_digest
        {
            return Err(Error::Conflict(
                "claim differs from current complete environment".into(),
            ));
        }
        let mut created = Vec::new();
        let mut expired = Vec::new();
        for current in 1..=generation {
            if let Some(claim_id) = index.claim_ids.get(&current) {
                let mut claim = load_claim_record(session, ctx, claim_id).await?;
                if claim.state == ConsolidationClaimState::Claimed {
                    claim.state = ConsolidationClaimState::GenerationExpired;
                    expired.push(claim);
                }
                continue;
            }
            let start = usize::try_from((current - 1) * 2)
                .map_err(|_| Error::Invalid("generation overflow".into()))?;
            let cycle_ids = index.cycle_ids[start..start + 2].to_vec();
            let mut sources = BTreeSet::new();
            let mut has_contrast = false;
            for cycle_id in &cycle_ids {
                let cycle = load_cycle(session, ctx, cycle_id).await?;
                if cycle.scope_id != scope_id {
                    return Err(Error::Conflict("cycle escaped consolidation scope".into()));
                }
                has_contrast |= cycle.has_contrast;
                sources.extend(cycle.sources);
            }
            let sources: Vec<_> = sources.into_iter().collect();
            validate_source_dependency_identities(&sources)?;
            let source_ids = sources
                .iter()
                .map(|source| source.id.clone())
                .collect::<Vec<_>>();
            validate_stored_sources(session, ctx, &source_ids, index.scope.revoke_watermark)
                .await?;
            let state = match (current == generation, has_contrast) {
                (true, true) => ConsolidationClaimState::Claimed,
                (false, true) => ConsolidationClaimState::GenerationExpired,
                (_, false) => ConsolidationClaimState::NoContrast,
            };
            created.push(ConsolidationClaim {
                id: format!(
                    "{CLAIM_ID_PREFIX}{}",
                    &fingerprint(&(scope_id, current))?[..32]
                ),
                schema_version: CONSOLIDATION_CLAIM_SCHEMA.into(),
                scope_id: scope_id.into(),
                generation: current,
                cycle_ids,
                sources,
                revoke_watermark: index.scope.revoke_watermark,
                state,
                execution_input_digest: None,
            });
        }
        // Rewriting an older claim to its terminal state takes no new slot.
        session
            .admit_capacity(&[(
                evo_core::capacity::CapacityItem::ConsolidationClaim,
                created.len() as u64,
            )])
            .await?;
        for claim in &created {
            put_immutable(session, ctx, &claim.id, claim).await?;
            for cycle_id in &claim.cycle_ids {
                session
                    .put_edge(ctx, ARTIFACT_KIND, &claim.id, ARTIFACT_KIND, cycle_id)
                    .await?;
            }
            for source in &claim.sources {
                session
                    .put_edge(ctx, ARTIFACT_KIND, &claim.id, "run", &source.id)
                    .await?;
            }
            index.claim_ids.insert(claim.generation, claim.id.clone());
            let action = if claim.state == ConsolidationClaimState::GenerationExpired {
                "monitoring.consolidation.expire"
            } else {
                "monitoring.consolidation.claim"
            };
            session.audit(ctx, action, &claim.id).await?;
        }
        for claim in &expired {
            session
                .put(ctx, ARTIFACT_KIND, &claim.id, ctx.actor(), claim)
                .await?;
            session
                .audit(ctx, "monitoring.consolidation.expire", &claim.id)
                .await?;
        }
        session
            .put(ctx, ARTIFACT_KIND, scope_id, ctx.actor(), &index)
            .await?;
        let mut terminated_generations = created
            .iter()
            .chain(&expired)
            .map(|claim| claim.generation)
            .filter(|&terminated| terminated != generation)
            .collect::<Vec<_>>();
        terminated_generations.sort_unstable();
        // The newest generation had no claim, so the loop created it last.
        let newest = created.pop().ok_or(Error::Internal)?;
        Ok(GenerationClaim {
            outcome: ClaimOutcome::Claimed(newest),
            completed_cycles,
            terminated_generations,
        })
    }

    pub async fn complete_no_contrast(
        ctx: &Context,
        store: &Store,
        claim_id: &str,
    ) -> Result<ConsolidationRunRecord> {
        ctx.require(&[Role::Worker, Role::Admin])?;
        let mut session = store.session().await?;
        let mut claim = load_live_claim(&mut session, ctx, claim_id).await?;
        let run_id = format!("consolidation-run-{}", claim.id);
        if let Some(existing) = session
            .get::<ConsolidationRunRecord>(ctx, ARTIFACT_KIND, &run_id)
            .await?
        {
            session.commit().await?;
            return Ok(existing);
        }
        if claim.state != ConsolidationClaimState::NoContrast {
            return Err(Error::Conflict(
                "only a no-contrast claim can finish without dispatch".into(),
            ));
        }
        claim.state = ConsolidationClaimState::CompletedNoChange;
        session
            .put(ctx, ARTIFACT_KIND, &claim.id, ctx.actor(), &claim)
            .await?;
        let record = ConsolidationRunRecord {
            id: run_id,
            schema_version: CONSOLIDATION_RUN_SCHEMA.into(),
            claim_id: claim.id.clone(),
            input_digest: None,
            outcome: ConsolidationRunOutcome::NoChange,
            reason: terminal_category(
                "two completed development cycles contained no before/after contrast",
            ),
            budget_call_ids: vec![],
            proposal_id: None,
        };
        put_immutable(&mut session, ctx, &record.id, &record).await?;
        session
            .put_edge(ctx, ARTIFACT_KIND, &record.id, ARTIFACT_KIND, &claim.id)
            .await?;
        session
            .audit(ctx, "monitoring.consolidation.no_change", &record.id)
            .await?;
        session.commit().await?;
        Ok(record)
    }

    /// Runs one claimed generation through the optimization step.
    ///
    /// A `Candidate` outcome first persists its [`ConsolidationProposal`] and only
    /// then the terminal run record that names it, so a crash in between re-enters
    /// with the journal replaying the same candidate and finds the same proposal.
    /// No other outcome (no change, rejected, uncertain, revoked, blocked budget)
    /// leaves a proposal, and none of them can touch Active.
    ///
    /// The caller builds the request, and its base stage (`model_context.stage`)
    /// must be [`ModelStage::Consolidate`]: that is what meters every model call
    /// of the step under the `Consolidation` budget stage, inside the claim's root
    /// budget. Any other base stage is `Forbidden` before the claim is taken.
    ///
    /// The returned future is boxed (`StepFuture`); awaiting it is the same call.
    pub fn run_consolidation<'a>(
        ctx: &'a Context,
        store: &'a Store,
        claim_id: &'a str,
        model: Option<&'a dyn ConsolidationModelPort>,
        runner: Option<&'a dyn ConsolidationDevRunner>,
        journal: Option<&'a dyn OptimizationJournal>,
        request: OptimizationStepRequest<'a>,
    ) -> StepFuture<'a, ConsolidationRunRecord> {
        Box::pin(Self::run_consolidation_unboxed(
            ctx, store, claim_id, model, runner, journal, request,
        ))
    }

    async fn run_consolidation_unboxed(
        ctx: &Context,
        store: &Store,
        claim_id: &str,
        model: Option<&dyn ConsolidationModelPort>,
        runner: Option<&dyn ConsolidationDevRunner>,
        journal: Option<&dyn OptimizationJournal>,
        request: OptimizationStepRequest<'_>,
    ) -> Result<ConsolidationRunRecord> {
        ctx.require(&[Role::Worker, Role::Admin])?;
        let compiler_request = request.compiler_input_request();
        // Preserve the admission order before any journal adapter can prepare
        // compiler fixtures. Invalid actual content cannot cause setup writes.
        {
            let mut session = store.session().await?;
            let claim = load_claim_record(&mut session, ctx, claim_id).await?;
            let revoked_id = format!("consolidation-revoked-{}", claim.id);
            let revoked = session
                .get::<ConsolidationRunRecord>(ctx, ARTIFACT_KIND, &revoked_id)
                .await?;
            let completed = session
                .get::<ConsolidationRunRecord>(
                    ctx,
                    ARTIFACT_KIND,
                    &format!("consolidation-run-{}", claim.id),
                )
                .await?;
            if let Some(existing) = revoked.as_ref().or(completed.as_ref())
                && historical_consolidation_input_matches(&mut session, ctx, &request, existing)
                    .await?
            {
                // A terminal read authenticates the complete original request
                // against its persisted binding. It grants no new use, and
                // must remain possible after the latest watermark changes.
                if revoked.is_some()
                    || validate_claim_sources(&mut session, ctx, &claim)
                        .await
                        .is_ok()
                {
                    session.commit().await?;
                    return Ok(existing.clone());
                }
                let input_digest = existing.input_digest.clone();
                drop(session);
                return persist_terminal_run_with_id(
                    ctx,
                    store,
                    claim,
                    revoked_id,
                    input_digest,
                    ConsolidationRunOutcome::Revoked,
                    ConsolidationClaimState::CompletedRevoked,
                    "source_revoked_after_consolidation",
                )
                .await;
            }
            let completed = revoked.is_some() || completed.is_some();
            if !completed {
                let index: ConsolidationScopeIndex =
                    session.need(ctx, ARTIFACT_KIND, &claim.scope_id).await?;
                validate_execution_binding(ctx, &claim, &index, &request)?;
                require_content_cycles(&mut session, ctx, &claim).await?;
            }
            session.commit().await?;
        }
        // Fixture adapters may install an explicit Admin EmptyRoot before use.
        // This preflight grants no authority: the caller Session resolves again.
        if let Some(journal) = journal {
            journal.current_compiler_inputs(&compiler_request).await?;
        }
        let (claim, scope, compiler_use, input_digest) = {
            let mut session = store.session().await?;
            let claim = load_claim_record(&mut session, ctx, claim_id).await?;
            if journal.is_none()
                && session
                    .get::<ConsolidationRunRecord>(
                        ctx,
                        ARTIFACT_KIND,
                        &format!("consolidation-run-{}", claim.id),
                    )
                    .await?
                    .is_none()
                && session
                    .get::<ConsolidationRunRecord>(
                        ctx,
                        ARTIFACT_KIND,
                        &format!("consolidation-revoked-{}", claim.id),
                    )
                    .await?
                    .is_none()
            {
                let index: ConsolidationScopeIndex =
                    session.need(ctx, ARTIFACT_KIND, &claim.scope_id).await?;
                validate_execution_binding(ctx, &claim, &index, &request)?;
            }
            let verified =
                resolve_compiler_inputs_boxed(&mut session, ctx, &compiler_request).await?;
            let compiler_use = crate::model::CurrentCompilerInputUse::new(
                compiler_request,
                verified.binding().clone(),
            );
            let input_digest = optimization_bound_request_digest(&request, &compiler_use)?;
            let revoked_id = format!("consolidation-revoked-{}", claim.id);
            if let Some(existing) = session
                .get::<ConsolidationRunRecord>(ctx, ARTIFACT_KIND, &revoked_id)
                .await?
            {
                if existing.input_digest.as_deref() != Some(&input_digest) {
                    return Err(Error::Conflict(
                        "revoked consolidation input differs".into(),
                    ));
                }
                session.commit().await?;
                return Ok(existing);
            }
            let run_id = format!("consolidation-run-{}", claim.id);
            if let Some(existing) = session
                .get::<ConsolidationRunRecord>(ctx, ARTIFACT_KIND, &run_id)
                .await?
            {
                if existing.input_digest.as_deref() != Some(&input_digest) {
                    return Err(Error::Conflict(
                        "completed consolidation input differs".into(),
                    ));
                }
                match validate_claim_sources(&mut session, ctx, &claim).await {
                    Ok(()) => {
                        session.commit().await?;
                        return Ok(existing);
                    }
                    Err(_) => {
                        drop(session);
                        return persist_terminal_run_with_id(
                            ctx,
                            store,
                            claim,
                            revoked_id,
                            Some(input_digest),
                            ConsolidationRunOutcome::Revoked,
                            ConsolidationClaimState::CompletedRevoked,
                            "source_revoked_after_consolidation",
                        )
                        .await;
                    }
                }
            }
            let index: ConsolidationScopeIndex =
                session.need(ctx, ARTIFACT_KIND, &claim.scope_id).await?;
            validate_execution_binding(ctx, &claim, &index, &request)?;
            if let Err(error) = validate_claim_sources(&mut session, ctx, &claim).await {
                if claim.state == ConsolidationClaimState::Running {
                    drop(session);
                    let revoked_id = format!("consolidation-revoked-{}", claim.id);
                    return persist_terminal_run_with_id(
                        ctx,
                        store,
                        claim,
                        revoked_id,
                        Some(input_digest),
                        ConsolidationRunOutcome::Revoked,
                        ConsolidationClaimState::CompletedRevoked,
                        "source_revoked_while_running",
                    )
                    .await;
                }
                return Err(error);
            }
            session.commit().await?;
            (claim, index.scope, compiler_use, input_digest)
        };
        let root = store
            .root_budget(ctx, &scope.billing_scope)
            .await?
            .ok_or(Error::Budget)?;
        let available = root
            .total_limit_micros
            .checked_sub(root.spent_micros)
            .and_then(|remaining| remaining.checked_sub(root.reserved_micros))
            .ok_or_else(|| Error::Conflict("root budget accounting overflow".into()))?;
        if root.root_budget_id != scope.root_budget_id || root.stopped || available <= 0 {
            return persist_terminal_run_with_state(
                ctx,
                store,
                claim,
                Some(input_digest),
                ConsolidationRunOutcome::BlockedBudget,
                ConsolidationClaimState::BlockedBudget,
                "root budget is stopped or has no dispatchable balance",
            )
            .await;
        }
        let model = model.ok_or(Error::NotFound)?;
        let runner = runner.ok_or(Error::NotFound)?;
        let journal = journal.ok_or(Error::NotFound)?;
        let model_binding = model.trusted_budget_binding(ctx.namespace()).await?;
        let runner_binding = runner.trusted_budget_binding(ctx.namespace()).await?;
        for binding in [&model_binding, &runner_binding] {
            if binding.billing_scope != scope.billing_scope
                || binding.root_budget_id != scope.root_budget_id
            {
                return Err(Error::Conflict(
                    "consolidation port budget binding differs from the claim".into(),
                ));
            }
        }
        {
            let mut session = store.session().await?;
            let mut current = load_live_claim(&mut session, ctx, &claim.id).await?;
            verify_compiler_use_boxed(&compiler_use, &mut session, ctx).await?;
            match current.state {
                ConsolidationClaimState::Claimed => {
                    evo_core::capacity::CapacityItem::ProposalPerClaim.admit(
                        session
                            .capacity_proposals_for_claim(ctx, &current.id)
                            .await?,
                        1,
                    )?;
                    current.state = ConsolidationClaimState::Running;
                    current.execution_input_digest = Some(input_digest.clone());
                    session
                        .put(ctx, ARTIFACT_KIND, &current.id, ctx.actor(), &current)
                        .await?;
                }
                ConsolidationClaimState::Running
                    if current.execution_input_digest.as_deref() == Some(&input_digest) => {}
                _ => {
                    return Err(Error::Conflict(
                        "consolidation claim is not dispatchable".into(),
                    ));
                }
            }
            session.commit().await?;
        }
        let root_bound_model = RootBoundModelPort {
            inner: model,
            root_budget_id: &scope.root_budget_id,
        };
        let root_bound_runner = RootBoundDevRunner {
            inner: runner,
            store,
            context: ctx,
            billing_scope: &scope.billing_scope,
        };
        // The step consumes its request; a Candidate's terminal journal fact is
        // located from the identity of the request afterwards.
        let step_context = request.model_context.clone();
        let outcome = run_consolidation_step(
            Some(&root_bound_model),
            Some(&root_bound_runner),
            Some(journal),
            request,
            &compiler_use,
            store,
            ctx,
        )
        .await?;
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(Error::ClockRegressed) => return Err(Error::ClockRegressed),
            Err(error) => {
                let revoked = {
                    let mut session = store.session().await?;
                    let revoked = validate_claim_sources(&mut session, ctx, &claim)
                        .await
                        .is_err();
                    session.commit().await?;
                    revoked
                };
                let (outcome, state, reason) = if revoked {
                    (
                        ConsolidationRunOutcome::Revoked,
                        ConsolidationClaimState::CompletedRevoked,
                        format!("source_revoked_after_{}", error_category(&error)),
                    )
                } else {
                    (
                        ConsolidationRunOutcome::Uncertain,
                        ConsolidationClaimState::CompletedUncertain,
                        format!("optimization_step_{}", error_category(&error)),
                    )
                };
                return if outcome == ConsolidationRunOutcome::Revoked {
                    let revoked_id = format!("consolidation-revoked-{}", claim.id);
                    persist_terminal_run_with_id(
                        ctx,
                        store,
                        claim,
                        revoked_id,
                        Some(input_digest),
                        outcome,
                        state,
                        &reason,
                    )
                    .await
                } else {
                    persist_terminal_run_with_state(
                        ctx,
                        store,
                        claim,
                        Some(input_digest),
                        outcome,
                        state,
                        &reason,
                    )
                    .await
                };
            }
        };
        {
            let mut session = store.session().await?;
            if validate_claim_sources(&mut session, ctx, &claim)
                .await
                .is_err()
            {
                drop(session);
                let revoked_id = format!("consolidation-revoked-{}", claim.id);
                return persist_terminal_run_with_id(
                    ctx,
                    store,
                    claim,
                    revoked_id,
                    Some(input_digest),
                    ConsolidationRunOutcome::Revoked,
                    ConsolidationClaimState::CompletedRevoked,
                    "source_revoked_after_optimization",
                )
                .await;
            }
            session.commit().await?;
        }
        let mut proposal_id = None;
        let (run_outcome, claim_state, reason) = match outcome {
            OptimizationStepOutcome::NoChange { class } => (
                ConsolidationRunOutcome::NoChange,
                ConsolidationClaimState::CompletedNoChange,
                class.code().to_owned(),
            ),
            OptimizationStepOutcome::Candidate { .. } => {
                return Err(Error::Conflict(
                    "legacy candidate is not Current input".into(),
                ));
            }
            OptimizationStepOutcome::CurrentCandidate {
                bundle, selection, ..
            } => {
                // The proposal is durable before the terminal record names it. A
                // crash in between re-enters here, the journal replays the same
                // Candidate and the same proposal is found instead of rewritten.
                let terminal_fact_id = optimization_terminal_fact_id(&step_context, &input_digest)?;
                let written = persist_consolidation_proposal(
                    ctx,
                    store,
                    &compiler_use,
                    &claim,
                    CandidateMaterial {
                        bundle: &bundle,
                        selection: &selection,
                        terminal_fact_id: &terminal_fact_id,
                        input_digest: &input_digest,
                    },
                )
                .await;
                match written {
                    Ok(proposal) => proposal_id = Some(proposal.id),
                    Err(Error::ClockRegressed) => return Err(Error::ClockRegressed),
                    Err(error) => {
                        let revoked = {
                            let mut session = store.session().await?;
                            let revoked = validate_claim_sources(&mut session, ctx, &claim)
                                .await
                                .is_err();
                            session.commit().await?;
                            revoked
                        };
                        if !revoked {
                            return Err(error);
                        }
                        let revoked_id = format!("consolidation-revoked-{}", claim.id);
                        return persist_terminal_run_with_id(
                            ctx,
                            store,
                            claim,
                            revoked_id,
                            Some(input_digest),
                            ConsolidationRunOutcome::Revoked,
                            ConsolidationClaimState::CompletedRevoked,
                            "source_revoked_after_optimization",
                        )
                        .await;
                    }
                }
                (
                    ConsolidationRunOutcome::Candidate,
                    ConsolidationClaimState::CompletedCandidate,
                    "development candidate produced; Active remains unchanged".to_owned(),
                )
            }
            OptimizationStepOutcome::Rejected { class } => (
                ConsolidationRunOutcome::Rejected,
                ConsolidationClaimState::CompletedRejected,
                class.code().to_owned(),
            ),
            OptimizationStepOutcome::Uncertain { class } => (
                ConsolidationRunOutcome::Uncertain,
                ConsolidationClaimState::CompletedUncertain,
                class.code().to_owned(),
            ),
        };
        let run_id = format!("consolidation-run-{}", claim.id);
        persist_terminal_run(
            ctx,
            store,
            claim,
            run_id,
            Some(input_digest),
            run_outcome,
            claim_state,
            &reason,
            proposal_id,
        )
        .await
    }

    /// Stages a stored consolidation proposal as a release candidate.
    ///
    /// Only a `ReleaseCandidateRecord` is written: no release, no pointer, and
    /// Active is untouched. The candidate still needs its own development
    /// selection, formal evaluation and a different approver (plan §11.5, E13).
    /// A proposal whose sources were revoked, whose content was redacted, whose
    /// scope drifted, or whose stored fields no longer equal what its claim's
    /// evidence yields is refused.
    ///
    /// A proposal has at most one candidate. The candidate id is reserved in a
    /// [`ConsolidationStagingBinding`] in the transaction that validates the
    /// proposal, before the candidate is written: staging the same id again with
    /// the same content is idempotent, any other id is a conflict that names the
    /// id already taken, and two concurrent calls cannot both pass. A failed
    /// staging hands its reservation back, so a refusal never wedges a proposal.
    /// Fixture-backed proposals may be staged; their provenance is carried on the
    /// proposal and on the result, and formal approval refuses fixture evidence.
    ///
    /// The returned future is boxed (`StepFuture`); awaiting it is the same call.
    pub fn stage_consolidation_candidate<'a>(
        ctx: &'a Context,
        store: &'a Store,
        proposal_id: &'a str,
        candidate_id: &'a str,
    ) -> StepFuture<'a, StagedConsolidationCandidate> {
        Box::pin(Self::stage_consolidation_candidate_unboxed(
            ctx,
            store,
            proposal_id,
            candidate_id,
        ))
    }

    async fn stage_consolidation_candidate_unboxed(
        ctx: &Context,
        store: &Store,
        proposal_id: &str,
        candidate_id: &str,
    ) -> Result<StagedConsolidationCandidate> {
        ctx.require(&[Role::Worker, Role::Admin])?;
        identifier(proposal_id)?;
        identifier(candidate_id)?;
        let mut session = store.session().await?;
        load_stageable_proposal(&mut session, ctx, proposal_id).await?;
        Err(Error::Conflict(
            "source_legacy: consolidation proposal is not Current input".into(),
        ))
    }

    pub fn stage_current_consolidation_candidate<'a>(
        ctx: &'a Context,
        store: &'a Store,
        proposal_id: &'a str,
        candidate_id: &'a str,
    ) -> StepFuture<'a, StagedCurrentConsolidationCandidate> {
        Box::pin(Self::stage_current_consolidation_candidate_unboxed(
            ctx,
            store,
            proposal_id,
            candidate_id,
        ))
    }

    async fn stage_current_consolidation_candidate_unboxed(
        ctx: &Context,
        store: &Store,
        proposal_id: &str,
        candidate_id: &str,
    ) -> Result<StagedCurrentConsolidationCandidate> {
        ctx.require(&[Role::Worker, Role::Admin])?;
        identifier(proposal_id)?;
        identifier(candidate_id)?;
        let mut session = store.session().await?;
        let (proposal, provenance) =
            load_stageable_current_proposal(&mut session, ctx, proposal_id).await?;
        crate::formal_authority::resolve_current_bundle_in_session(
            &mut session,
            ctx,
            &proposal.candidate_bundle,
            &proposal.environment_digest,
            proposal.revoke_watermark,
            evo_core::evidence::Purpose::Development,
        )
        .await?;
        reserve_staging_identity(
            &mut session,
            ctx,
            &proposal.claim_id,
            &proposal.id,
            &proposal.candidate_bundle_digest,
            candidate_id,
        )
        .await?;
        let candidate = ReleaseStore::stage_current_bundle_in_session(
            ctx,
            &mut session,
            CurrentStageBundleRequest {
                candidate_id: candidate_id.into(),
                bundle: proposal.candidate_bundle.clone(),
                environment_digest: proposal.environment_digest.clone(),
                proposer_actor: ctx.actor().into(),
                sources: proposal
                    .sources
                    .iter()
                    .map(|source| TypedSourceRef {
                        kind: "run".into(),
                        id: source.id.clone(),
                        content_digest: source.content_digest.clone(),
                    })
                    .collect(),
                revoke_watermark: proposal.revoke_watermark,
            },
        )
        .await;
        let candidate = match candidate {
            Ok(candidate) => candidate,
            Err(error) => {
                // This exact identity refusal precedes all candidate writes.
                // A candidate staged by another proposer that already holds
                // this bundle still owns the proposal's reservation.
                if matches!(&error, Error::Conflict(message)
                    if message == "candidate id reused with different content")
                    && session
                        .get::<serde_json::Value>(ctx, ARTIFACT_KIND, candidate_id)
                        .await?
                        .is_some_and(|stored| {
                            holds_bundle(&stored, &proposal.candidate_bundle_digest)
                        })
                {
                    session.commit().await?;
                }
                return Err(error);
            }
        };
        session
            .put_edge(
                ctx,
                ARTIFACT_KIND,
                &candidate.id,
                ARTIFACT_KIND,
                &proposal.id,
            )
            .await?;
        session.commit().await?;
        Ok(StagedCurrentConsolidationCandidate {
            candidate,
            proposal_id: proposal.id,
            provenance,
        })
    }

    pub async fn record_environment_drift(
        ctx: &Context,
        store: &Store,
        previous_environment_id: &str,
        current_environment_id: &str,
        scope_id: &str,
        reason: &str,
    ) -> Result<EnvironmentDriftRecord> {
        // Preserve the original public error ordering: authority and input
        // shape were judged before a Session was opened. The in-session kernel
        // repeats the checks for the management handler path.
        ctx.require(&[Role::Admin])?;
        for value in [previous_environment_id, current_environment_id, scope_id] {
            identifier(value)?;
        }
        if reason.is_empty() || reason.len() > 512 {
            return Err(Error::Invalid("drift reason must be 1..=512 bytes".into()));
        }
        let mut session = store.session().await?;
        let drift = Self::record_environment_drift_in_session(
            ctx,
            &mut session,
            previous_environment_id,
            current_environment_id,
            scope_id,
            reason,
        )
        .await?;
        session.commit().await?;
        Ok(drift)
    }

    /// The drift writer composed into a caller-owned transaction: the
    /// management handler writes the drift, the scope invalidation, the two
    /// environment edges, the audit record and its job terminal state in one
    /// commit. Both environments and their actual run/application/execution
    /// source closures, the revoke watermark, the namespace and the stored
    /// scope index are re-read and re-checked in this session before its first
    /// write. The public entry above keeps the original open-session/commit
    /// behaviour.
    pub(crate) async fn record_environment_drift_in_session(
        ctx: &Context,
        session: &mut Session,
        previous_environment_id: &str,
        current_environment_id: &str,
        scope_id: &str,
        reason: &str,
    ) -> Result<EnvironmentDriftRecord> {
        ctx.require(&[Role::Admin])?;
        for value in [previous_environment_id, current_environment_id, scope_id] {
            identifier(value)?;
        }
        if reason.is_empty() || reason.len() > 512 {
            return Err(Error::Invalid("drift reason must be 1..=512 bytes".into()));
        }
        let previous: LoadedEnvironment = session
            .need(ctx, ARTIFACT_KIND, previous_environment_id)
            .await?;
        let current: LoadedEnvironment = session
            .need(ctx, ARTIFACT_KIND, current_environment_id)
            .await?;
        validate_environment_record(&previous)?;
        validate_environment_record(&current)?;
        validate_environment_live(session, ctx, &previous).await?;
        validate_environment_live(session, ctx, &current).await?;
        if previous.identity_digest == current.identity_digest {
            return Err(Error::Conflict("environment identity did not drift".into()));
        }
        let mut index: ConsolidationScopeIndex = session.need(ctx, ARTIFACT_KIND, scope_id).await?;
        validate_scope_index(&index)?;
        if index.scope.namespace != ctx.namespace() {
            return Err(Error::Forbidden);
        }
        if index.scope.environment_identity_digest != previous.identity_digest {
            return Err(Error::Conflict(
                "drift does not describe the persisted scope environment".into(),
            ));
        }
        let id = format!(
            "environment-drift-{}",
            &fingerprint(&(previous_environment_id, current_environment_id, scope_id))?[..32]
        );
        let drift = EnvironmentDriftRecord {
            id: id.clone(),
            schema_version: ENVIRONMENT_DRIFT_SCHEMA.into(),
            previous_environment_id: previous_environment_id.into(),
            current_environment_id: current_environment_id.into(),
            previous_identity_digest: previous.identity_digest.clone(),
            current_identity_digest: current.identity_digest.clone(),
            invalidated_scope_id: scope_id.into(),
            reason: reason.into(),
        };
        if let Some(existing) = session
            .get::<EnvironmentDriftRecord>(ctx, ARTIFACT_KIND, &id)
            .await?
        {
            if fingerprint(&existing)? != fingerprint(&drift)? {
                return Err(Error::Conflict("environment drift id changed".into()));
            }
            return Ok(existing);
        }
        if let Some(old) = &index.invalidated_by
            && old != &id
        {
            return Err(Error::Conflict(
                "scope already invalidated by another drift fact".into(),
            ));
        }
        index.invalidated_by = Some(id.clone());
        session
            .put(ctx, ARTIFACT_KIND, scope_id, ctx.actor(), &index)
            .await?;
        put_immutable(session, ctx, &id, &drift).await?;
        for environment_id in [previous_environment_id, current_environment_id] {
            session
                .put_edge(ctx, ARTIFACT_KIND, &id, ARTIFACT_KIND, environment_id)
                .await?;
        }
        session
            .audit(ctx, "monitoring.environment.drift", &id)
            .await?;
        Ok(drift)
    }
}

struct RootBoundModelPort<'a> {
    inner: &'a dyn ConsolidationModelPort,
    root_budget_id: &'a str,
}

#[async_trait]
impl ModelPort for RootBoundModelPort<'_> {
    async fn dispatch(&self, request: ModelRequest) -> Result<ModelResponse> {
        let response = self.inner.dispatch(request).await?;
        let actual_root = match &response {
            ModelResponse::Completed {
                execution_receipt, ..
            } => Some(execution_receipt.root_budget_id.as_str()),
            ModelResponse::Rejected {
                dispatch: RejectedDispatch::Dispatched { receipt },
                ..
            } => Some(receipt.root_budget_id.as_str()),
            ModelResponse::Rejected {
                dispatch: RejectedDispatch::NotDispatched,
                ..
            } => None,
            ModelResponse::Uncertain { root_budget_id, .. } => Some(root_budget_id.as_str()),
        };
        if actual_root.is_some_and(|root| root != self.root_budget_id) {
            return Err(Error::Conflict(
                "model dispatch escaped the consolidation root budget".into(),
            ));
        }
        Ok(response)
    }
    async fn dispatch_bound(
        &self,
        request: crate::model::BoundModelRequest,
    ) -> Result<ModelResponse> {
        let response = self.inner.dispatch_bound(request).await?;
        let actual_root = match &response {
            ModelResponse::Completed {
                execution_receipt, ..
            } => Some(execution_receipt.root_budget_id.as_str()),
            ModelResponse::Rejected {
                dispatch: RejectedDispatch::Dispatched { receipt },
                ..
            } => Some(receipt.root_budget_id.as_str()),
            ModelResponse::Rejected {
                dispatch: RejectedDispatch::NotDispatched,
                ..
            } => None,
            ModelResponse::Uncertain { root_budget_id, .. } => Some(root_budget_id.as_str()),
        };
        if actual_root.is_some_and(|root| root != self.root_budget_id) {
            return Err(Error::Conflict(
                "model dispatch escaped the consolidation root budget".into(),
            ));
        }
        Ok(response)
    }
    async fn dispatch_compiler_bound(
        &self,
        request: crate::model::ReadBoundModelRequest,
    ) -> Result<ModelResponse> {
        let response = self.inner.dispatch_compiler_bound(request).await?;
        let actual_root = match &response {
            ModelResponse::Completed {
                execution_receipt, ..
            } => Some(execution_receipt.root_budget_id.as_str()),
            ModelResponse::Rejected {
                dispatch: RejectedDispatch::Dispatched { receipt },
                ..
            } => Some(receipt.root_budget_id.as_str()),
            ModelResponse::Rejected {
                dispatch: RejectedDispatch::NotDispatched,
                ..
            } => None,
            ModelResponse::Uncertain { root_budget_id, .. } => Some(root_budget_id.as_str()),
        };
        if actual_root.is_some_and(|root| root != self.root_budget_id) {
            return Err(Error::Conflict(
                "model dispatch escaped the consolidation root budget".into(),
            ));
        }
        Ok(response)
    }
}

struct RootBoundDevRunner<'a> {
    inner: &'a dyn ConsolidationDevRunner,
    store: &'a Store,
    context: &'a Context,
    billing_scope: &'a str,
}

#[async_trait]
impl DevRunner for RootBoundDevRunner<'_> {
    async fn run(
        &self,
        request: crate::optimization::DevelopmentRunRequest,
    ) -> Result<DevelopmentRunReport> {
        let episode_id = request.episode_id.clone();
        let report = self.inner.run(request).await?;
        let mut session = self.store.session().await?;
        let calls = session
            .budget_calls_for_group(self.context, self.billing_scope, &episode_id)
            .await?;
        session.commit().await?;
        let usage_ids: BTreeSet<_> = calls
            .iter()
            .filter_map(|call| call.usage_record_id.as_deref())
            .collect();
        if report.usage_record_ids.is_empty()
            || !report
                .usage_record_ids
                .iter()
                .all(|usage| usage_ids.contains(usage.as_str()))
        {
            return Err(Error::Conflict(
                "development report usage escaped the consolidation root ledger".into(),
            ));
        }
        Ok(report)
    }
}

async fn validate_environment_live(
    session: &mut Session,
    ctx: &Context,
    environment: &LoadedEnvironment,
) -> Result<()> {
    let original = environment
        .complete()
        .ok_or_else(|| Error::Conflict("legacy environment cannot authorize new use".into()))?;
    original.validate()?;
    if original.namespace != ctx.namespace() {
        return Err(Error::Forbidden);
    }
    require_watermark(session, ctx, original.revoke_watermark).await?;
    let edges = session
        .outgoing_edges_bounded(ctx, ARTIFACT_KIND, &original.id, 10_000)
        .await?;
    let runs = edges
        .iter()
        .filter(|(kind, _)| kind == ARTIFACT_KIND)
        .filter_map(|(_, id)| id.strip_prefix("run-snapshot-v3-"))
        .collect::<Vec<_>>();
    if runs.is_empty() {
        return Err(Error::Conflict(
            "environment lacks its actual run source".into(),
        ));
    }
    for run_id in runs {
        let snapshot =
            ReleaseStore::validate_environment_run_source_in_session(ctx, session, run_id).await?;
        let run = snapshot
            .current_v3()
            .ok_or_else(|| Error::Conflict("legacy environment run source".into()))?;
        let application_id = format!("host-application-{run_id}");
        if !edges.contains(&(RECEIPT_KIND.into(), application_id.clone())) {
            return Err(Error::Conflict(
                "environment lacks its application edge".into(),
            ));
        }
        let application: HostApplicationRecord =
            session.need(ctx, RECEIPT_KIND, &application_id).await?;
        validate_host_application(session, ctx, &snapshot, &application).await?;
        if let Some(execution_id) = &application.execution_receipt_id
            && !edges.contains(&(ARTIFACT_KIND.into(), execution_id.clone()))
        {
            return Err(Error::Conflict(
                "environment lacks its actual execution edge".into(),
            ));
        }
        let scope = if application.execution_receipt_id.is_some() {
            EnvironmentEvidenceScope::TrustedExecution
        } else {
            EnvironmentEvidenceScope::ProgramFixture
        };
        if original.profile_id != run.profile_id
            || original.release_id != run.release_id
            || original.bundle_digest != run.bundle_digest
            || original.environment_digest != run.environment_digest
            || original.system_snapshot != run.system_snapshot
            || original.host_capabilities != run.host_capabilities
            || original.host_surface_digest != run.host_surface_digest
            || original.evidence_scope != scope
            || original.run_scope
                != (scope == EnvironmentEvidenceScope::ProgramFixture).then(|| run_id.to_owned())
        {
            return Err(Error::Conflict(
                "environment differs from its complete live run/application".into(),
            ));
        }
    }
    Ok(())
}

async fn validate_host_application(
    session: &mut Session,
    ctx: &Context,
    snapshot: &RunApplicationSnapshot,
    application: &HostApplicationRecord,
) -> Result<()> {
    if application.schema_version != "rsia.host_application.v1"
        || application.run_id != snapshot.run_id
        || application.release_id != snapshot.release_id
        || application.actual_request_digest != snapshot.request_digest
    {
        return Err(Error::Conflict(
            "stored Host application differs from the run snapshot".into(),
        ));
    }
    crate::formal_authority::require_content_witness(
        session,
        ctx,
        RECEIPT_KIND,
        &application.id,
        &serde_json::to_value(application).map_err(|_| Error::Internal)?,
        Role::Host,
    )
    .await?;
    if let Some(receipt) = &application.receipt {
        receipt.validate()?;
        if receipt.request_digest != snapshot.request_digest
            || Some(receipt.bundle_digest.as_str()) != snapshot.bundle_digest.as_deref()
        {
            return Err(Error::Conflict(
                "stored application receipt differs from frozen projection".into(),
            ));
        }
    }
    if let Some(execution_id) = &application.execution_receipt_id {
        let execution: TrustedHostExecutionReceipt =
            session.need(ctx, ARTIFACT_KIND, execution_id).await?;
        crate::formal_authority::require_content_witness(
            session,
            ctx,
            ARTIFACT_KIND,
            execution_id,
            &serde_json::to_value(&execution).map_err(|_| Error::Internal)?,
            Role::Host,
        )
        .await?;
        if execution.run_id != snapshot.run_id
            || execution.request_digest != snapshot.request_digest
            || execution.environment_digest != snapshot.environment_digest
            || execution.host_surface_digest != snapshot.host_surface_digest
        {
            return Err(Error::Conflict(
                "Host execution receipt differs from frozen projection".into(),
            ));
        }
    } else if application
        .receipt
        .as_ref()
        .is_some_and(|receipt| !receipt.used.is_empty())
    {
        return Err(Error::Conflict(
            "used application lacks a stored execution receipt".into(),
        ));
    }
    Ok(())
}

fn application_status(
    snapshot: &RunApplicationSnapshot,
    application: &HostApplicationRecord,
) -> ApplicationStatus {
    if snapshot.bundle_digest.is_none() {
        return ApplicationStatus::NotSelected;
    }
    let Some(receipt) = &application.receipt else {
        return ApplicationStatus::Unknown;
    };
    if receipt.truncated {
        ApplicationStatus::Unknown
    } else if !receipt.used.is_empty() {
        ApplicationStatus::Used
    } else if !receipt.attached.is_empty() {
        ApplicationStatus::AttachedNotUsed
    } else if !receipt.offered.is_empty() {
        ApplicationStatus::OfferedNotAttached
    } else {
        ApplicationStatus::Unknown
    }
}

fn validate_cycle_request(request: &CompleteDevelopmentCycleRequest) -> Result<()> {
    for value in [
        &request.skill_id,
        &request.profile_id,
        &request.environment_id,
        &request.billing_scope,
        &request.root_budget_id,
        &request.report_fact_id,
    ] {
        identifier(value)?;
    }
    for (value, name) in [
        (
            &request.development_manifest_digest,
            "development manifest digest",
        ),
        (&request.grader_digest, "grader digest"),
        (
            &request.generation_strategy_digest,
            "generation strategy digest",
        ),
        (&request.parent_skill_digest, "parent skill digest"),
        (&request.parent_bundle_digest, "parent bundle digest"),
    ] {
        validate_digest(value, name)?;
    }
    Ok(())
}

fn require_development_observed(ctx: &Context, fact: &StageFact) -> Result<()> {
    if fact.stage != OptimizationJournalStage::Development
        || fact.kind != StageFactKind::DevelopmentObserved
        || fact.namespace != ctx.namespace()
    {
        return Err(Error::Invalid(
            "cycle must consume an E03 DevelopmentObserved fact".into(),
        ));
    }
    Ok(())
}

/// How the receipts behind a development fact are checked (see
/// [`MonitoringCoordinator::close_development_cycle`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CycleEvidence {
    /// The report declares itself a fixture: its receipt ids are opaque stored
    /// objects and the cycle stays fixture evidence.
    Fixture,
    /// The report declares any other provenance, which grants nothing by itself:
    /// the receipts are the typed E03 receipts, verified by the observation gate.
    Verified,
}

impl CycleEvidence {
    fn declared_by(report: &DevelopmentRunReport) -> Self {
        if report.provenance == DevelopmentExecutionProvenance::Fixture {
            Self::Fixture
        } else {
            Self::Verified
        }
    }

    /// The provenance a closed cycle carries. A fixture keeps its declaration; a
    /// verified cycle carries what the typed receipts attest (the registered
    /// pure-function runner is the only issuer), never the report's own word.
    fn label(self, declared: DevelopmentExecutionProvenance) -> DevelopmentExecutionProvenance {
        match self {
            Self::Fixture => declared,
            Self::Verified => DevelopmentExecutionProvenance::RegisteredPureFunction,
        }
    }
}

#[cfg(test)]
mod current_proposal_identity_controls {
    use super::*;

    #[test]
    fn current_proposal_identity_binds_real_content_digest_and_terminal() {
        let first = hash(b"Actual first candidate body.");
        let second = hash(b"Actual distinct candidate body.");
        let terminal_a = format!("terminal-{}", hash(b"Actual first terminal body."));
        let terminal_b = format!("terminal-{}", hash(b"Actual second terminal body."));
        let healthy = current_consolidation_proposal_id("claim", &first, &terminal_a).unwrap();
        assert_eq!(
            healthy,
            current_consolidation_proposal_id("claim", &first, &terminal_a).unwrap()
        );
        assert_ne!(
            healthy,
            current_consolidation_proposal_id("claim", &second, &terminal_a).unwrap()
        );
        assert_ne!(
            healthy,
            current_consolidation_proposal_id("claim", &first, &terminal_b).unwrap()
        );
        assert_ne!(healthy, consolidation_proposal_id("claim"));
    }

    #[test]
    fn candidate_reservation_recognizes_only_the_two_exact_candidate_versions() {
        let digest = hash(b"Actual candidate content.");
        for schema in [RELEASE_CANDIDATE_SCHEMA, RELEASE_CANDIDATE_SCHEMA_V2] {
            let healthy = serde_json::json!({"schema_version":schema,"bundle_digest":digest});
            assert!(holds_bundle(&healthy, &digest));
            assert!(!holds_bundle(&healthy, &hash(b"Another actual content.")));
        }
        let unknown = serde_json::json!({"schema_version":"rsia.release_candidate.v99","bundle_digest":digest});
        assert!(!holds_bundle(&unknown, &digest));
    }
}

async fn validate_development_fact(
    session: &mut Session,
    ctx: &Context,
    fact: &StageFact,
    expected_source_ids: &[String],
    expected_watermark: u64,
    evidence: CycleEvidence,
) -> Result<()> {
    let mut executions = 0usize;
    let mut graders = 0usize;
    let mut source_ids = Vec::new();
    let mut watermarks = Vec::new();
    for dependency in &fact.dependencies {
        if matches!(
            dependency.kind.as_str(),
            "formal" | "holdout" | "oracle" | "anchor" | "evaluation"
        ) {
            return Err(Error::Forbidden);
        }
        match dependency.kind.as_str() {
            "execution" => executions += 1,
            "grader" => graders += 1,
            "run" => source_ids.push(dependency.id.clone()),
            "revoke_watermark" => {
                watermarks.push(
                    dependency
                        .id
                        .parse::<u64>()
                        .map_err(|_| Error::Invalid("invalid stage revoke watermark".into()))?,
                );
                continue;
            }
            "artifact" => {}
            _ => {
                return Err(Error::Invalid(
                    "development report has unsupported dependencies".into(),
                ));
            }
        }
        // The execution and grader ids of a real E03 report are not stored under
        // themselves (the typed receipts live under `e03dev-…` and the grader id is
        // a digest); the observation gate loads and verifies those instead.
        if evidence == CycleEvidence::Verified
            && matches!(dependency.kind.as_str(), "execution" | "grader")
        {
            continue;
        }
        let actual_kind = if dependency.kind == "run" {
            "run"
        } else {
            ARTIFACT_KIND
        };
        let _: serde_json::Value = session.need(ctx, actual_kind, &dependency.id).await?;
    }
    if executions == 0 || graders == 0 {
        return Err(Error::Invalid(
            "development report lacks execution or grader receipts".into(),
        ));
    }
    source_ids.sort();
    if source_ids != expected_source_ids || watermarks != [expected_watermark] {
        return Err(Error::Conflict(
            "development fact source closure differs from completed cycle".into(),
        ));
    }
    Ok(())
}

fn validate_report_scope(
    report: &DevelopmentRunReport,
    request: &CompleteDevelopmentCycleRequest,
    environment: &EnvironmentView,
) -> Result<()> {
    identifier(&report.request_id)?;
    identifier(&report.execution_receipt_id)?;
    if report.manifest_digest != request.development_manifest_digest
        || report.parent_bundle_digest != request.parent_bundle_digest
        || report.environment_digest != environment.environment_digest
        || report.grader_digest != request.grader_digest
    {
        return Err(Error::Conflict(
            "development report differs from cycle scope".into(),
        ));
    }
    for value in [
        &report.manifest_digest,
        &report.parent_bundle_digest,
        &report.candidate_bundle_digest,
        &report.environment_digest,
        &report.grader_digest,
    ] {
        validate_digest(value, "development report digest")?;
    }
    if report.results.is_empty() {
        return Err(Error::Invalid(
            "development report has no task results".into(),
        ));
    }
    Ok(())
}

async fn validate_report_receipts(
    session: &mut Session,
    ctx: &Context,
    fact: &StageFact,
    report: &DevelopmentRunReport,
    evidence: CycleEvidence,
) -> Result<()> {
    let expected: BTreeSet<_> = report
        .results
        .iter()
        .flat_map(|result| {
            [
                ("execution".to_string(), result.parent_execution_id.clone()),
                (
                    "execution".to_string(),
                    result.candidate_execution_id.clone(),
                ),
                ("grader".to_string(), result.grader_receipt_digest.clone()),
            ]
        })
        .collect();
    let actual: BTreeSet<_> = fact
        .dependencies
        .iter()
        .filter(|dependency| matches!(dependency.kind.as_str(), "execution" | "grader"))
        .map(|dependency| (dependency.kind.clone(), dependency.id.clone()))
        .collect();
    if expected.is_empty() || expected != actual {
        return Err(Error::Conflict(
            "development report receipt closure differs from stage fact".into(),
        ));
    }
    // A real run receipt is stored as a typed envelope under `e03dev-…`, not under
    // the report's id; the observation gate loads it.
    if evidence == CycleEvidence::Fixture {
        let _: serde_json::Value = session
            .need(ctx, ARTIFACT_KIND, &report.execution_receipt_id)
            .await?;
    }
    Ok(())
}

/// The E03 observation gate for a report that declares a provenance other than
/// fixture, in the caller's transaction. The request half of the stage is named
/// from the observation itself; the gate reloads both facts and verifies every
/// typed receipt against the registered control, budget rows and sources. What it
/// verified must then equal what the report and the cycle scope say.
async fn verify_trusted_development(
    session: &mut Session,
    ctx: &Context,
    fact: &StageFact,
    report: &DevelopmentRunReport,
    request: &CompleteDevelopmentCycleRequest,
    environment: &EnvironmentView,
) -> Result<()> {
    let request_fact_id = development_request_fact_id(fact)?;
    let view = verified_development_observation_in_session(
        ctx,
        session,
        &request_fact_id,
        &request.report_fact_id,
    )
    .await?;
    require_view_matches(&view, fact, report, request, environment)
}

/// The verified observation against the report (task by task, in order) and the
/// scope the cycle is closed into. The report's own scores and pass flags are
/// never trusted: they must equal the server-recomputed ones.
fn require_view_matches(
    view: &VerifiedDevelopmentObservationView,
    fact: &StageFact,
    report: &DevelopmentRunReport,
    request: &CompleteDevelopmentCycleRequest,
    environment: &EnvironmentView,
) -> Result<()> {
    let same_tasks = view.outcomes.len() == report.results.len()
        && view
            .outcomes
            .iter()
            .zip(&report.results)
            .all(|(outcome, result)| {
                outcome.task_id == result.task_id
                    && outcome.parent_score_micros == result.parent_score_micros
                    && outcome.candidate_score_micros == result.candidate_score_micros
                    && outcome.parent_passed == result.parent_passed
                    && outcome.candidate_passed == result.candidate_passed
                    && outcome.parent_execution_id == result.parent_execution_id
                    && outcome.candidate_execution_id == result.candidate_execution_id
                    && outcome.grader_receipt_digest == result.grader_receipt_digest
            });
    if !same_tasks
        || view.episode_id != fact.episode_id
        || view.step != fact.step
        || view.attempt != fact.attempt
        || view.request_id != report.request_id
        || view.manifest_digest != report.manifest_digest
        || view.manifest_digest != request.development_manifest_digest
        || view.environment_digest != report.environment_digest
        || view.environment_digest != environment.environment_digest
        || view.grader_digest != report.grader_digest
        || view.grader_digest != request.grader_digest
    {
        return Err(Error::Conflict(
            "verified development observation differs from the cycle report and scope".into(),
        ));
    }
    Ok(())
}

/// A consolidation step runs under its claim id as its episode (plan E13;
/// `validate_execution_binding` pins `episode_id == claim.id`), and its own
/// development observation agrees with the scope item by item. Closing it as a
/// cycle would let a consolidation feed the next one: consolidate, cycle,
/// consolidate. So a fact whose episode is a claim is refused, whether the claim is
/// still readable or has been redacted: a redacted claim leaves a tombstone under
/// its own id and no longer says what it was, only that it was a claim id.
async fn reject_consolidation_own_episode(
    session: &mut Session,
    ctx: &Context,
    episode_id: &str,
) -> Result<()> {
    let Some(stored) = session
        .get::<serde_json::Value>(ctx, ARTIFACT_KIND, episode_id)
        .await?
    else {
        return Ok(());
    };
    let schema = stored
        .get("schema_version")
        .and_then(|schema| schema.as_str());
    let is_claim = schema == Some(CONSOLIDATION_CLAIM_SCHEMA);
    let is_claim_tombstone =
        schema == Some(REDACTED_SCHEMA) && episode_id.starts_with(CLAIM_ID_PREFIX);
    if is_claim || is_claim_tombstone {
        return Err(Error::Conflict(
            "the development run of a consolidation cannot be closed as a new development cycle"
                .into(),
        ));
    }
    Ok(())
}

/// The consolidation trigger a claim attempt amounts to. A failed attempt is
/// `Unavailable`: the cycle it follows is already committed.
fn trigger_from_claim(claim: Result<ClaimOutcome>) -> ConsolidationTrigger {
    match claim {
        Ok(ClaimOutcome::NotEligible { .. }) => ConsolidationTrigger::NotEligible,
        Ok(ClaimOutcome::Claimed(claim)) => ConsolidationTrigger::Claimed {
            claim_id: claim.id,
            state: claim.state,
        },
        Ok(ClaimOutcome::AlreadyClaimed(claim)) => {
            ConsolidationTrigger::AlreadyClaimed { claim_id: claim.id }
        }
        Err(error) => ConsolidationTrigger::Unavailable {
            reason: error.to_string(),
        },
    }
}

async fn validate_cycle_cost_evidence(
    session: &mut Session,
    ctx: &Context,
    billing_scope: &str,
    dispatch_group_id: &str,
    report: &DevelopmentRunReport,
) -> Result<()> {
    if report.usage_record_ids.is_empty() {
        if report.provenance == DevelopmentExecutionProvenance::Fixture {
            return Ok(());
        }
        return Err(Error::Invalid(
            "isolated development report lacks usage records".into(),
        ));
    }
    let calls = session
        .budget_calls_for_group(ctx, billing_scope, dispatch_group_id)
        .await?;
    let actual_usage: BTreeSet<_> = calls
        .iter()
        .filter_map(|call| call.usage_record_id.as_deref())
        .collect();
    if !report
        .usage_record_ids
        .iter()
        .all(|usage| actual_usage.contains(usage.as_str()))
    {
        return Err(Error::Conflict(
            "development report usage is absent from the root ledger".into(),
        ));
    }
    Ok(())
}

/// Pairs every reported task with its parent and candidate outcomes.
///
/// The class is the pure pass/fail transition; scores are kept as evidence and
/// never decide it. `has_contrast` keeps its earlier meaning: any task whose
/// score or pass state differs between parent and candidate. A report with no
/// results or a repeated task id is not a pairing and is refused. Tasks that the
/// frozen manifest lists but the report omits are not detectable here; that
/// check belongs to the E03 pre-registered manifest gate.
fn pair_tasks(report: &DevelopmentRunReport) -> Result<(Vec<TaskPairV1>, bool)> {
    if report.results.is_empty() {
        return Err(Error::Invalid(
            "development report has no task results".into(),
        ));
    }
    let mut seen = BTreeSet::new();
    let mut pairs = Vec::with_capacity(report.results.len());
    let mut contrast = false;
    for result in &report.results {
        identifier(&result.task_id)?;
        if !seen.insert(result.task_id.as_str()) {
            return Err(Error::Invalid(
                "development report repeats a task id".into(),
            ));
        }
        if result.parent_score_micros > 1_000_000 || result.candidate_score_micros > 1_000_000 {
            return Err(Error::Invalid(
                "development score micros must be within 0..=1000000".into(),
            ));
        }
        contrast |= result.parent_score_micros != result.candidate_score_micros
            || result.parent_passed != result.candidate_passed;
        pairs.push(TaskPairV1 {
            task_id: result.task_id.clone(),
            parent_passed: result.parent_passed,
            candidate_passed: result.candidate_passed,
            class: classify_consolidation_pair(result.parent_passed, result.candidate_passed),
            parent_score_micros: result.parent_score_micros,
            candidate_score_micros: result.candidate_score_micros,
        });
    }
    Ok((pairs, contrast))
}

/// Reads a development cycle. Pre-v2 records are refused explicitly, redacted
/// content is reported as redacted, and a stored record must still be exactly
/// what `pair_tasks` would have produced (no score-derived or altered class).
async fn load_cycle(
    session: &mut Session,
    ctx: &Context,
    cycle_id: &str,
) -> Result<DevelopmentCycleRecord> {
    identifier(cycle_id)?;
    let value: serde_json::Value = session.need(ctx, ARTIFACT_KIND, cycle_id).await?;
    match value
        .get("schema_version")
        .and_then(|schema| schema.as_str())
    {
        Some(DEVELOPMENT_CYCLE_SCHEMA) => {}
        Some(LEGACY_DEVELOPMENT_CYCLE_SCHEMA_V1) => {
            return Err(Error::Invalid(
                "pre-v2 development cycle records are not supported".into(),
            ));
        }
        Some(REDACTED_SCHEMA) => {
            return Err(Error::Conflict(
                "development cycle was redacted after source revocation".into(),
            ));
        }
        _ => {
            return Err(Error::Invalid(
                "unsupported development cycle schema".into(),
            ));
        }
    }
    let cycle: DevelopmentCycleRecord =
        serde_json::from_value(value).map_err(|_| Error::Internal)?;
    validate_cycle_record(&cycle)?;
    validate_cycle_report_binding(session, ctx, cycle_id, &cycle).await?;
    Ok(cycle)
}

fn development_cycle_id(scope_id: &str, report_fact_id: &str) -> Result<String> {
    Ok(format!(
        "development-cycle-{}",
        &fingerprint(&(scope_id, report_fact_id))?[..32]
    ))
}

/// A cycle is a projection of its original E03 report, not independent evidence.
/// Existing schema/redaction/self-consistency errors are checked before this gate.
/// This does not repeat the receipt/fee proof from close or alter historical reads.
async fn validate_cycle_report_binding(
    session: &mut Session,
    ctx: &Context,
    requested_cycle_id: &str,
    cycle: &DevelopmentCycleRecord,
) -> Result<()> {
    if cycle.id != requested_cycle_id
        || cycle.id != development_cycle_id(&cycle.scope_id, &cycle.report_fact_id)?
    {
        return Err(Error::Conflict(
            "development cycle identity differs from its binding".into(),
        ));
    }
    let fact: StageFact = session
        .need(ctx, ARTIFACT_KIND, &cycle.report_fact_id)
        .await?;
    fact.validate()?;
    require_development_observed(ctx, &fact)?;
    if fact.artifact_id != cycle.report_fact_id {
        return Err(Error::Conflict(
            "development report fact differs from its stored key".into(),
        ));
    }
    let report: DevelopmentRunReport = serde_json::from_value(fact.payload)
        .map_err(|_| Error::Invalid("development fact is not a strict report".into()))?;
    if fingerprint(&report)? != cycle.report_digest {
        return Err(Error::Conflict(
            "development cycle report digest changed".into(),
        ));
    }
    let (pairs, has_contrast) = pair_tasks(&report)?;
    if pairs != cycle.pairs
        || has_contrast != cycle.has_contrast
        || report.request_id != cycle.request_id
        || report.candidate_bundle_digest != cycle.candidate_bundle_digest
        || report.execution_receipt_id != cycle.execution_receipt_id
        || canonical_strings(report.usage_record_ids.clone(), "usage record")?
            != cycle.usage_record_ids
        || CycleEvidence::declared_by(&report).label(report.provenance) != cycle.provenance
    {
        return Err(Error::Conflict(
            "development cycle differs from its original report".into(),
        ));
    }
    Ok(())
}

fn validate_cycle_record(cycle: &DevelopmentCycleRecord) -> Result<()> {
    identifier(&cycle.id)?;
    identifier(&cycle.scope_id)?;
    if cycle.pairs.is_empty() {
        return Err(Error::Invalid("development cycle has no task pairs".into()));
    }
    let mut seen = BTreeSet::new();
    let mut contrast = false;
    for pair in &cycle.pairs {
        identifier(&pair.task_id)?;
        if !seen.insert(pair.task_id.as_str()) {
            return Err(Error::Invalid("development cycle repeats a task id".into()));
        }
        if pair.parent_score_micros > 1_000_000 || pair.candidate_score_micros > 1_000_000 {
            return Err(Error::Invalid(
                "development score micros must be within 0..=1000000".into(),
            ));
        }
        if pair.class != classify_consolidation_pair(pair.parent_passed, pair.candidate_passed) {
            return Err(Error::Conflict(
                "stored pair class differs from its pass/fail outcomes".into(),
            ));
        }
        contrast |= pair.parent_score_micros != pair.candidate_score_micros
            || pair.parent_passed != pair.candidate_passed;
    }
    if contrast != cycle.has_contrast {
        return Err(Error::Conflict(
            "stored cycle contrast differs from its pairs".into(),
        ));
    }
    Ok(())
}

fn scope_id(scope: &ConsolidationScope) -> Result<String> {
    Ok(format!(
        "consolidation-scope-{}",
        &fingerprint(scope)?[..32]
    ))
}

fn validate_scope_index(index: &ConsolidationScopeIndex) -> Result<()> {
    if index.schema_version != CONSOLIDATION_SCOPE_SCHEMA
        || index.id != scope_id(&index.scope)?
        || index.cycle_ids.len() != index.report_fact_ids.len()
    {
        return Err(Error::Conflict("invalid consolidation scope".into()));
    }
    Ok(())
}

async fn load_live_claim(
    session: &mut Session,
    ctx: &Context,
    claim_id: &str,
) -> Result<ConsolidationClaim> {
    let claim = load_claim_record(session, ctx, claim_id).await?;
    validate_claim_sources(session, ctx, &claim).await?;
    Ok(claim)
}

async fn load_claim_record(
    session: &mut Session,
    ctx: &Context,
    claim_id: &str,
) -> Result<ConsolidationClaim> {
    identifier(claim_id)?;
    let value: serde_json::Value = session.need(ctx, ARTIFACT_KIND, claim_id).await?;
    if value
        .get("schema_version")
        .and_then(|schema| schema.as_str())
        == Some(REDACTED_SCHEMA)
    {
        return Err(Error::Conflict(
            "consolidation claim was redacted after source revocation".into(),
        ));
    }
    let claim: ConsolidationClaim = serde_json::from_value(value).map_err(|_| Error::Internal)?;
    if claim.schema_version != CONSOLIDATION_CLAIM_SCHEMA {
        return Err(Error::Invalid("unsupported claim schema".into()));
    }
    let index: ConsolidationScopeIndex = session.need(ctx, ARTIFACT_KIND, &claim.scope_id).await?;
    validate_scope_index(&index)?;
    if index.claim_ids.get(&claim.generation) != Some(&claim.id)
        || claim.revoke_watermark != index.scope.revoke_watermark
    {
        return Err(Error::Conflict("consolidation claim is stale".into()));
    }
    Ok(claim)
}

async fn validate_claim_sources(
    session: &mut Session,
    ctx: &Context,
    claim: &ConsolidationClaim,
) -> Result<()> {
    let index: ConsolidationScopeIndex = session.need(ctx, ARTIFACT_KIND, &claim.scope_id).await?;
    if index.invalidated_by.is_some() {
        return Err(Error::Conflict("consolidation claim is stale".into()));
    }
    validate_stored_sources(
        session,
        ctx,
        &claim
            .sources
            .iter()
            .map(|source| source.id.clone())
            .collect::<Vec<_>>(),
        claim.revoke_watermark,
    )
    .await?;
    for source in &claim.sources {
        let stored = load_stored_source(session, ctx, &source.id).await?;
        if stored.trace.source_digest != source.content_digest {
            return Err(Error::Conflict("claim source content changed".into()));
        }
    }
    Ok(())
}

/// §11.5 (Q-58, V121.e): the pair classes of a consolidation take Skill content
/// evidence only from a `projection_consumed` runner. A verified cycle whose
/// runner contract declares anything else (`identity_only`, or nothing for the
/// frozen v1 contract) proves the chain and its closure, so it cannot start a
/// consolidation. A fixture cycle keeps its own path: a proposal built on it stays
/// `ProgramFixture`. Reads only.
async fn require_content_cycles(
    session: &mut Session,
    ctx: &Context,
    claim: &ConsolidationClaim,
) -> Result<()> {
    for cycle_id in &claim.cycle_ids {
        let cycle = load_cycle(session, ctx, cycle_id).await?;
        if cycle.provenance != DevelopmentExecutionProvenance::Fixture
            && run_receipt_candidate_consumption(session, ctx, &cycle.execution_receipt_id).await?
                != Some(CandidateConsumption::ProjectionConsumed)
        {
            return Err(Error::Conflict(
                "identity_only development evidence cannot support Skill content".into(),
            ));
        }
    }
    Ok(())
}

fn validate_source_dependency_identities(sources: &[SourceDependency]) -> Result<()> {
    let mut by_id = BTreeMap::new();
    for source in sources {
        if let Some(previous) = by_id.insert(&source.id, &source.content_digest)
            && previous != &source.content_digest
        {
            return Err(Error::Conflict(
                "same source id has different content digests".into(),
            ));
        }
    }
    Ok(())
}

fn error_category(error: &Error) -> &'static str {
    match error {
        Error::Invalid(_) => "invalid",
        Error::Forbidden => "forbidden",
        Error::NotFound => "not_found",
        Error::Budget => "budget",
        Error::Conflict(_) | Error::Capacity(_) => "conflict",
        Error::Cancelled => "cancelled",
        Error::ClockRegressed => "clock_regressed",
        Error::OccurrenceTimeColumnInvalid => "occurrence_time_column_invalid",
        Error::Internal => "internal",
    }
}

fn validate_execution_binding(
    ctx: &Context,
    claim: &ConsolidationClaim,
    index: &ConsolidationScopeIndex,
    request: &OptimizationStepRequest<'_>,
) -> Result<()> {
    if claim.state != ConsolidationClaimState::Claimed
        && claim.state != ConsolidationClaimState::Running
    {
        return Err(Error::Conflict("claim is not dispatchable".into()));
    }
    // A consolidation step is the one step whose base stage is `Consolidate`: that
    // stage is what meters every one of its model calls under the Consolidation
    // budget stage (plan §3.6, §11.5), inside the claim's root budget. A request
    // that labels its calls otherwise would be metered as ordinary reflection or
    // ranking, so it is refused, and it never moves the claim to Running. The
    // mirror rule, that no other step may use `Consolidate`, is enforced by
    // `run_optimization_step`.
    if request.model_context.stage != ModelStage::Consolidate {
        return Err(Error::Forbidden);
    }
    let scope = &index.scope;
    let request_sources: BTreeSet<_> = request
        .model_context
        .source_closure
        .iter()
        .map(|source| (source.id.clone(), source.digest.clone()))
        .collect();
    let claim_sources: BTreeSet<_> = claim
        .sources
        .iter()
        .map(|source| (source.id.clone(), source.content_digest.clone()))
        .collect();
    let selected: BTreeSet<_> = request.source_selection.run_ids.iter().cloned().collect();
    let expected_ids: BTreeSet<_> = claim
        .sources
        .iter()
        .map(|source| source.id.clone())
        .collect();
    if request.model_context.namespace != ctx.namespace()
        || request.model_context.purpose != Purpose::Development
        || request.model_context.episode_id != claim.id
        || request.model_context.parent_skill_digest != scope.parent_skill_digest
        || request.model_context.bundle_digest != scope.parent_bundle_digest
        || request.model_context.revoke_watermark != claim.revoke_watermark
        || request_sources != claim_sources
        || selected != expected_ids
        || request.development_request.namespace != ctx.namespace()
        || request.development_request.purpose != Purpose::Development
        || request.development_request.episode_id != claim.id
        || request.development_request.manifest.digest != scope.development_manifest_digest
        || request.development_request.parent_bundle_digest != scope.parent_bundle_digest
        || request.development_request.environment_digest != scope.environment_digest
        || request.development_request.grader_digest != scope.grader_digest
        || request.development_request.revoke_watermark != scope.revoke_watermark
        || request.bundle_context.profile.id != scope.profile_id
        || fingerprint(request.bundle_context.parent_strategy)? != scope.generation_strategy_digest
    {
        return Err(Error::Conflict(
            "optimization request differs from persisted claim".into(),
        ));
    }
    if skill_snapshot_digest(request.parent_skill)? != scope.parent_skill_digest {
        return Err(Error::Conflict(
            "actual parent skill differs from persisted claim".into(),
        ));
    }
    request.development_request.manifest.validate()?;
    Ok(())
}

async fn require_watermark(session: &mut Session, ctx: &Context, expected: u64) -> Result<()> {
    let (actual, _) = session.watermark(ctx).await?.ok_or_else(|| {
        Error::Conflict("namespace revoke watermark is missing; zero is not inferred".into())
    })?;
    if u64::try_from(actual).map_err(|_| Error::Internal)? != expected {
        return Err(Error::Conflict("namespace revoke watermark changed".into()));
    }
    Ok(())
}

async fn load_source_dependencies(
    session: &mut Session,
    ctx: &Context,
    source_ids: &[String],
) -> Result<Vec<SourceDependency>> {
    let mut sources = Vec::with_capacity(source_ids.len());
    for id in source_ids {
        let stored = load_stored_source(session, ctx, id).await?;
        if stored.trace.purpose != Purpose::Development
            || matches!(
                stored.trace.outcome,
                TraceOutcome::Invalid | TraceOutcome::Incomplete
            )
        {
            return Err(Error::Forbidden);
        }
        sources.push(SourceDependency {
            id: id.clone(),
            content_digest: stored.trace.source_digest,
        });
    }
    Ok(sources)
}

fn validate_environment_record(environment: &LoadedEnvironment) -> Result<()> {
    match environment.complete() {
        Some(v) => v.validate(),
        None => Err(Error::Conflict(
            "legacy environment cannot authorize new use".into(),
        )),
    }
}

async fn put_immutable<T>(session: &mut Session, ctx: &Context, id: &str, value: &T) -> Result<()>
where
    T: Serialize + for<'de> Deserialize<'de>,
{
    if let Some(existing) = session.get::<T>(ctx, ARTIFACT_KIND, id).await? {
        if fingerprint(&existing)? != fingerprint(value)? {
            return Err(Error::Conflict(
                "immutable monitoring artifact changed".into(),
            ));
        }
        return Ok(());
    }
    session
        .put(ctx, ARTIFACT_KIND, id, ctx.actor(), value)
        .await
}

fn consolidation_proposal_id(claim_id: &str) -> String {
    format!("consolidation-proposal-{claim_id}")
}

fn current_consolidation_proposal_id(
    claim_id: &str,
    bundle_digest: &str,
    terminal_fact_id: &str,
) -> Result<String> {
    Ok(format!(
        "consolidation-proposal-v2-{}",
        fingerprint(&(
            CONSOLIDATION_PROPOSAL_SCHEMA_V2,
            claim_id,
            bundle_digest,
            terminal_fact_id
        ))?
    ))
}

/// Only a historical terminal read may use the original persisted compiler
/// binding. New execution and proposal admission still resolve current inputs.
async fn historical_consolidation_input_matches(
    session: &mut Session,
    ctx: &Context,
    request: &OptimizationStepRequest<'_>,
    terminal: &ConsolidationRunRecord,
) -> Result<bool> {
    let Some(input_digest) = terminal.input_digest.as_deref() else {
        return Ok(false);
    };
    let mut prepared = None;
    for schema in [
        OPTIMIZATION_STAGE_FACT_SCHEMA,
        crate::optimization::OPTIMIZATION_STAGE_FACT_SCHEMA_V2,
    ] {
        let id = optimization_step_fact_id(
            &request.model_context,
            input_digest,
            StageFactKind::StepPrepared,
            schema,
        )?;
        if let Some(body) = session
            .get::<serde_json::Value>(ctx, ARTIFACT_KIND, &id)
            .await?
        {
            prepared = Some((id, body));
            break;
        }
    }
    let Some((id, body)) = prepared else {
        return Ok(false);
    };
    if body.get("schema_version").and_then(|value| value.as_str()) == Some(REDACTED_SCHEMA) {
        return Ok(false);
    }
    let fact: StageFact = serde_json::from_value(body).map_err(|_| Error::Internal)?;
    fact.validate()?;
    if fact.namespace != ctx.namespace()
        || fact.artifact_id != id
        || fact.stage != OptimizationJournalStage::Merge
        || fact.kind != StageFactKind::StepPrepared
        || fact.input_digest != input_digest
    {
        return Err(Error::Conflict(
            "historical consolidation preparation differs".into(),
        ));
    }
    let compiler_request = serde_json::from_value(fact.payload["compiler_request"].clone())
        .map_err(|_| Error::Forbidden)?;
    let binding: crate::formal_authority::ReadCompilerBinding =
        serde_json::from_value(fact.payload["compiler_binding"].clone())
            .map_err(|_| Error::Forbidden)?;
    if !binding.seal_is_valid()? {
        return Err(Error::Conflict(
            "historical compiler binding seal differs".into(),
        ));
    }
    let (inputs, expected_digest) = if binding.is_current() {
        let actual = crate::model::CurrentCompilerInputUse::new(
            compiler_request,
            binding.current()?.clone(),
        );
        let digest = optimization_bound_request_digest(request, &actual);
        (
            crate::model::ReadCompilerInputUse::from_current(actual)?,
            digest,
        )
    } else {
        let actual = crate::model::CompilerInputUse::new(
            compiler_request,
            binding.legacy().ok_or(Error::Forbidden)?.clone(),
        );
        let digest = historical_optimization_bound_request_digest(request, &actual);
        (
            crate::model::ReadCompilerInputUse::from_legacy(actual)?,
            digest,
        )
    };
    let compiler_use_id = inputs.artifact_id()?;
    if inputs.binding.namespace != ctx.namespace()
        || !fact
            .dependencies
            .iter()
            .any(|dependency| dependency.kind == ARTIFACT_KIND && dependency.id == compiler_use_id)
    {
        return Err(Error::Conflict(
            "historical consolidation lacks its bound input".into(),
        ));
    }
    let persisted: crate::model::ReadCompilerInputUse =
        session.need(ctx, ARTIFACT_KIND, &compiler_use_id).await?;
    if fingerprint(&persisted)? != fingerprint(&inputs)? {
        return Err(Error::Conflict(
            "historical consolidation compiler input differs".into(),
        ));
    }
    if fingerprint(&request.compiler_input_request())? != fingerprint(&inputs.request)? {
        return Err(Error::Conflict(
            if terminal.outcome == ConsolidationRunOutcome::Revoked {
                "revoked consolidation input differs"
            } else {
                "completed consolidation input differs"
            }
            .into(),
        ));
    }
    let expected_digest = expected_digest?;
    if expected_digest != input_digest {
        return Err(Error::Conflict(
            if terminal.outcome == ConsolidationRunOutcome::Revoked {
                "revoked consolidation input differs"
            } else {
                "completed consolidation input differs"
            }
            .into(),
        ));
    }
    Ok(true)
}

/// Id of the optimization journal's terminal `StepCompleted` fact for a step:
/// the same canonical identity `run_optimization_step` seals for it.
fn optimization_terminal_fact_id(
    context: &ModelRequestContext,
    input_digest: &str,
) -> Result<String> {
    optimization_step_fact_id(
        context,
        input_digest,
        StageFactKind::StepCompleted,
        OPTIMIZATION_STAGE_FACT_SCHEMA,
    )
}

fn optimization_step_fact_id(
    context: &ModelRequestContext,
    input_digest: &str,
    kind: StageFactKind,
    schema: &str,
) -> Result<String> {
    crate::optimization::canonical_stage_artifact_id(&StageFact {
        schema_version: schema.into(),
        artifact_id: String::new(),
        namespace: context.namespace.clone(),
        episode_id: context.episode_id.clone(),
        step: context.step,
        attempt: context.attempt,
        stage: OptimizationJournalStage::Merge,
        kind,
        request_id: context.request_id.clone(),
        input_digest: input_digest.into(),
        output_digest: None,
        dependencies: vec![],
        payload: serde_json::json!({}),
    })
}

struct CandidateMaterial<'a> {
    bundle: &'a ResolvedBundleV3,
    selection: &'a DevelopmentSelection,
    terminal_fact_id: &'a str,
    input_digest: &'a str,
}

/// The journal's terminal fact must be the very step this claim executed and
/// must carry the same candidate bundle and selection the proposal will freeze.
fn verify_terminal_candidate_fact(
    fact: &StageFact,
    claim: &ConsolidationClaim,
    material: &CandidateMaterial<'_>,
) -> Result<()> {
    fact.validate()?;
    if fact.artifact_id != material.terminal_fact_id
        || fact.stage != OptimizationJournalStage::Merge
        || fact.kind != StageFactKind::StepCompleted
        || fact.episode_id != claim.id
        || fact.input_digest != material.input_digest
    {
        return Err(Error::Conflict(
            "optimization terminal fact differs from the consolidation step".into(),
        ));
    }
    let payload_bundle_digest = fact
        .payload
        .get("bundle")
        .and_then(|bundle| bundle.get("digest"))
        .and_then(|digest| digest.as_str());
    let selection = serde_json::to_value(material.selection).map_err(|_| Error::Internal)?;
    let stored_bundle: ResolvedBundleV3 = serde_json::from_value(fact.payload["bundle"].clone())
        .map_err(|_| Error::Invalid("terminal candidate is not a strict Current bundle".into()))?;
    crate::compiler::ReadBundle::from_current(stored_bundle.clone())?.validate_identity()?;
    if serde_json::to_vec(&stored_bundle).map_err(|_| Error::Internal)?
        != serde_json::to_vec(material.bundle).map_err(|_| Error::Internal)?
    {
        return Err(Error::Conflict(
            "terminal candidate full bundle differs".into(),
        ));
    }
    if fact
        .payload
        .get("status")
        .and_then(|status| status.as_str())
        != Some("candidate")
        || payload_bundle_digest != Some(material.bundle.digest.as_str())
        || fact.payload.get("selection") != Some(&selection)
    {
        return Err(Error::Conflict(
            "optimization terminal fact does not hold this candidate".into(),
        ));
    }
    Ok(())
}

fn pairs_digest(cycles: &[DevelopmentCycleRecord]) -> Result<String> {
    fingerprint(
        &cycles
            .iter()
            .map(|cycle| (&cycle.id, &cycle.pairs))
            .collect::<Vec<_>>(),
    )
}

/// A proposal is fixture-grade unless both the frozen environment and every
/// backing cycle are free of fixture evidence.
fn proposal_provenance(
    environment: &EnvironmentView,
    cycles: &[DevelopmentCycleRecord],
) -> EnvironmentEvidenceScope {
    if environment.evidence_scope == EnvironmentEvidenceScope::TrustedExecution
        && cycles
            .iter()
            .all(|cycle| cycle.provenance != DevelopmentExecutionProvenance::Fixture)
    {
        EnvironmentEvidenceScope::TrustedExecution
    } else {
        EnvironmentEvidenceScope::ProgramFixture
    }
}

/// The frozen environment and the completed cycles behind a claim: what the
/// derived fields of its proposal are recomputed from.
struct ClaimEvidence {
    environment: LoadedEnvironment,
    cycles: Vec<DevelopmentCycleRecord>,
}

async fn load_claim_evidence(
    session: &mut Session,
    ctx: &Context,
    claim: &ConsolidationClaim,
    scope: &ConsolidationScope,
) -> Result<ClaimEvidence> {
    let environment: LoadedEnvironment = session
        .need(ctx, ARTIFACT_KIND, &scope.environment_id)
        .await?;
    validate_environment_live(session, ctx, &environment).await?;
    let mut cycles = Vec::with_capacity(claim.cycle_ids.len());
    for cycle_id in &claim.cycle_ids {
        let cycle = load_cycle(session, ctx, cycle_id).await?;
        if cycle.scope_id != claim.scope_id {
            return Err(Error::Conflict("cycle escaped consolidation scope".into()));
        }
        cycles.push(cycle);
    }
    Ok(ClaimEvidence {
        environment,
        cycles,
    })
}

/// The proposal fields that are a function of the claim's scope and evidence.
/// They are computed here when the proposal is written and recomputed here when
/// it is staged; a stored value is never trusted on its own.
struct DerivedProposalFields {
    pairs_digest: String,
    parent_skill_digest: String,
    parent_bundle_digest: String,
    environment_digest: String,
    provenance: EnvironmentEvidenceScope,
}

fn derive_proposal_fields(
    scope: &ConsolidationScope,
    evidence: &ClaimEvidence,
) -> Result<DerivedProposalFields> {
    Ok(DerivedProposalFields {
        pairs_digest: pairs_digest(&evidence.cycles)?,
        parent_skill_digest: scope.parent_skill_digest.clone(),
        parent_bundle_digest: scope.parent_bundle_digest.clone(),
        environment_digest: scope.environment_digest.clone(),
        provenance: proposal_provenance(&evidence.environment, &evidence.cycles),
    })
}

/// Persists the proposal of a `Candidate` outcome exactly once. The identity is
/// derived from the claim; replaying the same content after a crash finds the
/// stored proposal and writes nothing, different content under that identity is
/// a conflict. The source closure is re-checked in the writing transaction so a
/// proposal can never appear after the logical revocation block.
async fn persist_consolidation_proposal(
    ctx: &Context,
    store: &Store,
    compiler_use: &crate::model::CurrentCompilerInputUse,
    claim: &ConsolidationClaim,
    material: CandidateMaterial<'_>,
) -> Result<CurrentConsolidationProposal> {
    if material.selection.decision != DevelopmentSelectionDecision::AcceptCandidate
        || material.selection.candidate_bundle_digest != material.bundle.digest
    {
        return Err(Error::Conflict(
            "development selection does not accept this candidate bundle".into(),
        ));
    }
    crate::compiler::ReadBundle::from_current(material.bundle.clone())?.validate_identity()?;
    // Terminal content, its original full compiler use, current authority and
    // the proposal are read/validated/written in one caller-owned Session.
    // No journal adapter can replace this private persisted terminal read.
    let mut session = store.session().await?;
    let terminal = read_bound_stage_fact_in_session(
        &mut session,
        ctx,
        material.terminal_fact_id,
        compiler_use,
    )
    .await?
    .ok_or_else(|| Error::Conflict("optimization terminal fact is missing".into()))?;
    verify_terminal_candidate_fact(&terminal, claim, &material)?;
    validate_claim_sources(&mut session, ctx, claim).await?;
    let index: ConsolidationScopeIndex = session.need(ctx, ARTIFACT_KIND, &claim.scope_id).await?;
    validate_scope_index(&index)?;
    if index.claim_ids.get(&claim.generation) != Some(&claim.id)
        || claim.revoke_watermark != index.scope.revoke_watermark
    {
        return Err(Error::Conflict("consolidation claim is stale".into()));
    }
    let scope = &index.scope;
    if material.selection.manifest_digest != scope.development_manifest_digest
        || material.selection.parent_bundle_digest != scope.parent_bundle_digest
    {
        return Err(Error::Conflict(
            "development selection differs from the consolidation scope".into(),
        ));
    }
    let evidence = load_claim_evidence(&mut session, ctx, claim, scope).await?;
    let derived = derive_proposal_fields(scope, &evidence)?;
    let proposal = CurrentConsolidationProposal {
        id: current_consolidation_proposal_id(
            &claim.id,
            &material.bundle.digest,
            material.terminal_fact_id,
        )?,
        schema_version: CONSOLIDATION_PROPOSAL_SCHEMA_V2.into(),
        claim_id: claim.id.clone(),
        scope_id: claim.scope_id.clone(),
        cycle_ids: claim.cycle_ids.clone(),
        pairs_digest: derived.pairs_digest,
        parent_skill_digest: derived.parent_skill_digest,
        parent_bundle_digest: derived.parent_bundle_digest,
        candidate_skill_digest: skill_snapshot_digest(&material.bundle.skill)?,
        candidate_bundle: material.bundle.clone(),
        candidate_bundle_digest: material.bundle.digest.clone(),
        selection_digest: fingerprint(&terminal.payload["selection"])?,
        terminal_fact_id: material.terminal_fact_id.into(),
        sources: claim.sources.clone(),
        provenance: derived.provenance,
        environment_digest: derived.environment_digest,
        revoke_watermark: claim.revoke_watermark,
    };
    validate_current_proposal(&proposal, claim)?;
    // Same content: nothing is written again. Other content under this identity is
    // a conflict (`put_immutable`). A transaction either holds the proposal with
    // all its edges or none of it, so an existing proposal already has its edges.
    let already_written = session
        .get::<CurrentConsolidationProposal>(ctx, ARTIFACT_KIND, &proposal.id)
        .await?
        .is_some();
    if !already_written {
        evo_core::capacity::CapacityItem::ProposalPerClaim.admit(
            session.capacity_proposals_for_claim(ctx, &claim.id).await?,
            1,
        )?;
    }
    put_immutable(&mut session, ctx, &proposal.id, &proposal).await?;
    if already_written {
        session.commit().await?;
        return Ok(proposal);
    }
    session
        .put_edge(ctx, ARTIFACT_KIND, &proposal.id, ARTIFACT_KIND, &claim.id)
        .await?;
    session
        .put_edge(
            ctx,
            ARTIFACT_KIND,
            &proposal.id,
            ARTIFACT_KIND,
            &proposal.terminal_fact_id,
        )
        .await?;
    for source in &proposal.sources {
        session
            .put_edge(ctx, ARTIFACT_KIND, &proposal.id, "run", &source.id)
            .await?;
    }
    session
        .audit(ctx, "monitoring.consolidation.proposal", &proposal.id)
        .await?;
    session.commit().await?;
    Ok(proposal)
}

/// What a stored proposal must equal, field for field, given its claim.
fn validate_proposal(proposal: &ConsolidationProposal, claim: &ConsolidationClaim) -> Result<()> {
    if proposal.schema_version != CONSOLIDATION_PROPOSAL_SCHEMA {
        return Err(Error::Invalid(
            "unsupported consolidation proposal schema".into(),
        ));
    }
    if proposal.id != consolidation_proposal_id(&claim.id)
        || proposal.claim_id != claim.id
        || proposal.scope_id != claim.scope_id
        || proposal.cycle_ids != claim.cycle_ids
        || proposal.sources != claim.sources
        || proposal.revoke_watermark != claim.revoke_watermark
    {
        return Err(Error::Conflict(
            "consolidation proposal differs from its claim".into(),
        ));
    }
    for (value, name) in [
        (&proposal.pairs_digest, "proposal pairs digest"),
        (
            &proposal.parent_skill_digest,
            "proposal parent skill digest",
        ),
        (
            &proposal.parent_bundle_digest,
            "proposal parent bundle digest",
        ),
        (
            &proposal.candidate_skill_digest,
            "proposal candidate skill digest",
        ),
        (
            &proposal.candidate_bundle_digest,
            "proposal candidate bundle digest",
        ),
        (&proposal.selection_digest, "proposal selection digest"),
        (&proposal.environment_digest, "proposal environment digest"),
    ] {
        validate_digest(value, name)?;
    }
    identifier(&proposal.terminal_fact_id)?;
    validate_resolved_bundle_identity(&proposal.candidate_bundle)?;
    if proposal.candidate_bundle.digest != proposal.candidate_bundle_digest
        || proposal.candidate_skill_digest
            != skill_snapshot_digest(&proposal.candidate_bundle.skill)?
    {
        return Err(Error::Conflict(
            "consolidation proposal candidate digests differ from its bundle".into(),
        ));
    }
    Ok(())
}

fn validate_current_proposal(
    proposal: &CurrentConsolidationProposal,
    claim: &ConsolidationClaim,
) -> Result<()> {
    if proposal.schema_version != CONSOLIDATION_PROPOSAL_SCHEMA_V2 {
        return Err(Error::Invalid(
            "unsupported consolidation proposal schema".into(),
        ));
    }
    if proposal.id
        != current_consolidation_proposal_id(
            &claim.id,
            &proposal.candidate_bundle_digest,
            &proposal.terminal_fact_id,
        )?
        || proposal.claim_id != claim.id
        || proposal.scope_id != claim.scope_id
        || proposal.cycle_ids != claim.cycle_ids
        || proposal.sources != claim.sources
        || proposal.revoke_watermark != claim.revoke_watermark
    {
        return Err(Error::Conflict(
            "consolidation proposal differs from its claim".into(),
        ));
    }
    for (value, name) in [
        (&proposal.pairs_digest, "proposal pairs digest"),
        (
            &proposal.parent_skill_digest,
            "proposal parent skill digest",
        ),
        (
            &proposal.parent_bundle_digest,
            "proposal parent bundle digest",
        ),
        (
            &proposal.candidate_skill_digest,
            "proposal candidate skill digest",
        ),
        (
            &proposal.candidate_bundle_digest,
            "proposal candidate bundle digest",
        ),
        (&proposal.selection_digest, "proposal selection digest"),
        (&proposal.environment_digest, "proposal environment digest"),
    ] {
        validate_digest(value, name)?;
    }
    identifier(&proposal.terminal_fact_id)?;
    crate::compiler::ReadBundle::from_current(proposal.candidate_bundle.clone())?
        .validate_identity()?;
    if proposal.candidate_bundle.digest != proposal.candidate_bundle_digest
        || proposal.candidate_skill_digest
            != skill_snapshot_digest(&proposal.candidate_bundle.skill)?
    {
        return Err(Error::Conflict(
            "consolidation proposal candidate digests differ from its bundle".into(),
        ));
    }
    Ok(())
}

/// Reads a proposal; content that cleanup redacted is reported as such.
async fn load_proposal(
    session: &mut Session,
    ctx: &Context,
    proposal_id: &str,
) -> Result<ConsolidationProposal> {
    identifier(proposal_id)?;
    let value: serde_json::Value = session.need(ctx, ARTIFACT_KIND, proposal_id).await?;
    match value
        .get("schema_version")
        .and_then(|schema| schema.as_str())
    {
        Some(CONSOLIDATION_PROPOSAL_SCHEMA) => {}
        Some(REDACTED_SCHEMA) => {
            return Err(Error::Conflict(
                "consolidation proposal was redacted after source revocation".into(),
            ));
        }
        _ => {
            return Err(Error::Invalid(
                "unsupported consolidation proposal schema".into(),
            ));
        }
    }
    serde_json::from_value(value).map_err(|_| Error::Internal)
}

async fn load_current_proposal(
    session: &mut Session,
    ctx: &Context,
    proposal_id: &str,
) -> Result<CurrentConsolidationProposal> {
    identifier(proposal_id)?;
    let value: serde_json::Value = session.need(ctx, ARTIFACT_KIND, proposal_id).await?;
    match value
        .get("schema_version")
        .and_then(|schema| schema.as_str())
    {
        Some(CONSOLIDATION_PROPOSAL_SCHEMA_V2) => {}
        Some(CONSOLIDATION_PROPOSAL_SCHEMA) => {
            let legacy: ConsolidationProposal = serde_json::from_value(value)
                .map_err(|_| Error::Invalid("invalid historical consolidation proposal".into()))?;
            validate_resolved_bundle_identity(&legacy.candidate_bundle)?;
            if legacy.id != proposal_id
                || legacy.candidate_bundle_digest != legacy.candidate_bundle.digest
            {
                return Err(Error::Conflict(
                    "invalid historical consolidation proposal identity".into(),
                ));
            }
            return Err(Error::Conflict(
                "source_legacy: consolidation proposal is not Current input".into(),
            ));
        }
        Some(REDACTED_SCHEMA) => {
            return Err(Error::Conflict(
                "consolidation proposal was redacted after source revocation".into(),
            ));
        }
        _ => {
            return Err(Error::Invalid(
                "unsupported consolidation proposal schema".into(),
            ));
        }
    }
    let proposal: CurrentConsolidationProposal =
        serde_json::from_value(value).map_err(|_| Error::Internal)?;
    if proposal.id != proposal_id {
        return Err(Error::Conflict(
            "consolidation proposal identity alias".into(),
        ));
    }
    Ok(proposal)
}

/// A proposal can be staged only while it is the recorded candidate outcome of a
/// live claim: its sources unrevoked, its scope undrifted and its terminal run
/// record naming it. A proposal written but not yet named (a crash between the
/// two writes) is not stageable until the run completes.
///
/// Nothing stored on the proposal is trusted for what staging carries forward:
/// every field that is a function of the claim's scope and evidence (pairing,
/// parent and environment digests, provenance) is recomputed from the stored
/// environment and cycles and must equal the stored value. The provenance that
/// is returned is the recomputed one.
async fn load_stageable_proposal(
    session: &mut Session,
    ctx: &Context,
    proposal_id: &str,
) -> Result<(ConsolidationProposal, EnvironmentEvidenceScope)> {
    let proposal = load_proposal(session, ctx, proposal_id).await?;
    let claim = load_live_claim(session, ctx, &proposal.claim_id).await?;
    validate_proposal(&proposal, &claim)?;
    let index: ConsolidationScopeIndex = session.need(ctx, ARTIFACT_KIND, &claim.scope_id).await?;
    validate_scope_index(&index)?;
    let evidence = load_claim_evidence(session, ctx, &claim, &index.scope).await?;
    let derived = derive_proposal_fields(&index.scope, &evidence)?;
    for (name, agrees) in [
        (
            "pairs digest",
            proposal.pairs_digest == derived.pairs_digest,
        ),
        (
            "parent skill digest",
            proposal.parent_skill_digest == derived.parent_skill_digest,
        ),
        (
            "parent bundle digest",
            proposal.parent_bundle_digest == derived.parent_bundle_digest,
        ),
        (
            "environment digest",
            proposal.environment_digest == derived.environment_digest,
        ),
        ("provenance", proposal.provenance == derived.provenance),
    ] {
        if !agrees {
            return Err(Error::Conflict(format!(
                "consolidation proposal {name} differs from its evidence"
            )));
        }
    }
    let record = session
        .get::<ConsolidationRunRecord>(
            ctx,
            ARTIFACT_KIND,
            &format!("consolidation-run-{}", claim.id),
        )
        .await?
        .ok_or_else(|| {
            Error::Conflict("consolidation proposal has no terminal run record yet".into())
        })?;
    if claim.state != ConsolidationClaimState::CompletedCandidate
        || record.outcome != ConsolidationRunOutcome::Candidate
        || record.proposal_id.as_deref() != Some(proposal.id.as_str())
    {
        return Err(Error::Conflict(
            "proposal is not the recorded candidate outcome of its claim".into(),
        ));
    }
    Ok((proposal, derived.provenance))
}

async fn load_stageable_current_proposal(
    session: &mut Session,
    ctx: &Context,
    proposal_id: &str,
) -> Result<(CurrentConsolidationProposal, EnvironmentEvidenceScope)> {
    let proposal = load_current_proposal(session, ctx, proposal_id).await?;
    let claim = load_live_claim(session, ctx, &proposal.claim_id).await?;
    validate_current_proposal(&proposal, &claim)?;
    let index: ConsolidationScopeIndex = session.need(ctx, ARTIFACT_KIND, &claim.scope_id).await?;
    validate_scope_index(&index)?;
    let evidence = load_claim_evidence(session, ctx, &claim, &index.scope).await?;
    let derived = derive_proposal_fields(&index.scope, &evidence)?;
    for (name, agrees) in [
        (
            "pairs digest",
            proposal.pairs_digest == derived.pairs_digest,
        ),
        (
            "parent skill digest",
            proposal.parent_skill_digest == derived.parent_skill_digest,
        ),
        (
            "parent bundle digest",
            proposal.parent_bundle_digest == derived.parent_bundle_digest,
        ),
        (
            "environment digest",
            proposal.environment_digest == derived.environment_digest,
        ),
        ("provenance", proposal.provenance == derived.provenance),
    ] {
        if !agrees {
            return Err(Error::Conflict(format!(
                "consolidation proposal {name} differs from its evidence"
            )));
        }
    }
    let record = session
        .get::<ConsolidationRunRecord>(
            ctx,
            ARTIFACT_KIND,
            &format!("consolidation-run-{}", claim.id),
        )
        .await?
        .ok_or_else(|| {
            Error::Conflict("consolidation proposal has no terminal run record yet".into())
        })?;
    if claim.state != ConsolidationClaimState::CompletedCandidate
        || record.outcome != ConsolidationRunOutcome::Candidate
        || record.proposal_id.as_deref() != Some(proposal.id.as_str())
    {
        return Err(Error::Conflict(
            "proposal is not the recorded candidate outcome of its claim".into(),
        ));
    }
    // Fixture cycles retain software staging, without Skill content credit.
    // A non-fixture label needs the actual frozen execution/score closure.
    for cycle in &evidence.cycles {
        if cycle.provenance != DevelopmentExecutionProvenance::Fixture
            && run_receipt_candidate_consumption(session, ctx, &cycle.execution_receipt_id).await?
                != Some(CandidateConsumption::ProjectionConsumed)
        {
            return Err(Error::Conflict(
                "source_legacy: consolidation proposal is not Current input".into(),
            ));
        }
    }
    Ok((proposal, derived.provenance))
}

/// Writes the candidate of a proposal whose candidate id is reserved, then links
/// it to the proposal. `stage` is `ReleaseStore::stage_bundle`; it is a parameter
/// so that the hand-back of a failed staging can be tested without a race.
#[cfg(test)]
async fn stage_reserved_candidate<F, Fut>(
    ctx: &Context,
    store: &Store,
    proposal: &ConsolidationProposal,
    candidate_id: &str,
    reserved: bool,
    stage: F,
) -> Result<ReleaseCandidateRecord>
where
    F: FnOnce(StageBundleRequest) -> Fut,
    Fut: std::future::Future<Output = Result<ReleaseCandidateRecord>>,
{
    let request = StageBundleRequest {
        candidate_id: candidate_id.into(),
        bundle: proposal.candidate_bundle.clone(),
        environment_digest: proposal.environment_digest.clone(),
        proposer_actor: ctx.actor().into(),
        sources: proposal
            .sources
            .iter()
            .map(|source| TypedSourceRef {
                kind: "run".into(),
                id: source.id.clone(),
                content_digest: source.content_digest.clone(),
            })
            .collect(),
        revoke_watermark: proposal.revoke_watermark,
    };
    let candidate = match stage(request).await {
        Ok(candidate) => candidate,
        Err(error) => {
            // A refusal writes nothing, so a reservation this call made is handed
            // back. An I/O failure leaves it: its outcome is unknown and a retry
            // with the same id finishes the job. If the hand-back itself fails the
            // reservation stays and the same retry heals it.
            if reserved && !matches!(error, Error::Internal) {
                let _ = release_staging_binding(
                    store,
                    ctx,
                    &proposal.id,
                    &proposal.candidate_bundle_digest,
                    candidate_id,
                )
                .await;
            }
            return Err(error);
        }
    };
    // The candidate depends on the proposal it was staged from (plan §11.5
    // closure: ConsolidationProposal -> Candidate), idempotently.
    let mut session = store.session().await?;
    session
        .put_edge(
            ctx,
            ARTIFACT_KIND,
            &candidate.id,
            ARTIFACT_KIND,
            &proposal.id,
        )
        .await?;
    session.commit().await?;
    Ok(candidate)
}

fn consolidation_staging_id(proposal_id: &str) -> String {
    format!("consolidation-staging-{proposal_id}")
}

/// Whether the object stored under a candidate id is a release candidate that
/// holds this bundle.
fn holds_bundle(stored: &serde_json::Value, bundle_digest: &str) -> bool {
    stored
        .get("schema_version")
        .and_then(|schema| schema.as_str())
        .is_some_and(|schema| {
            matches!(
                schema,
                RELEASE_CANDIDATE_SCHEMA | RELEASE_CANDIDATE_SCHEMA_V2
            )
        })
        && stored
            .get("bundle_digest")
            .and_then(|digest| digest.as_str())
            == Some(bundle_digest)
}

fn parse_staging_binding(
    value: serde_json::Value,
    proposal_id: &str,
) -> Result<ConsolidationStagingBinding> {
    match value
        .get("schema_version")
        .and_then(|schema| schema.as_str())
    {
        Some(CONSOLIDATION_STAGING_SCHEMA) => {}
        Some(REDACTED_SCHEMA) => {
            return Err(Error::Conflict(
                "consolidation staging binding was redacted after source revocation".into(),
            ));
        }
        _ => {
            return Err(Error::Invalid(
                "unsupported consolidation staging binding schema".into(),
            ));
        }
    }
    let binding: ConsolidationStagingBinding =
        serde_json::from_value(value).map_err(|_| Error::Internal)?;
    if binding.id != consolidation_staging_id(proposal_id) || binding.proposal_id != proposal_id {
        return Err(Error::Conflict(
            "consolidation staging binding differs from its proposal".into(),
        ));
    }
    identifier(&binding.candidate_id)?;
    Ok(binding)
}

/// Reserves `candidate_id` as the one candidate of `proposal`, in the caller's
/// transaction. Returns `true` when this call created the reservation and
/// `false` when the proposal was already reserved for this very id. Any other
/// id is a conflict that names the id taken, unless that reservation can never
/// be fulfilled because other content holds its candidate id; then it is
/// replaced rather than left to wedge the proposal.
async fn reserve_staging_identity(
    session: &mut Session,
    ctx: &Context,
    claim_id: &str,
    proposal_id: &str,
    bundle_digest: &str,
    candidate_id: &str,
) -> Result<bool> {
    let binding_id = consolidation_staging_id(proposal_id);
    let mut release_previous = false;
    if let Some(stored) = session
        .get::<serde_json::Value>(ctx, ARTIFACT_KIND, &binding_id)
        .await?
    {
        let bound = parse_staging_binding(stored, proposal_id)?;
        if bound.candidate_id == candidate_id {
            let used = session
                .capacity_staging_bindings_for_claim(ctx, claim_id)
                .await?;
            evo_core::capacity::CapacityItem::StagingBindingPerClaim.admit(used, 0)?;
            return Ok(false);
        }
        match session
            .get::<serde_json::Value>(ctx, ARTIFACT_KIND, &bound.candidate_id)
            .await?
        {
            Some(holder) if holds_bundle(&holder, bundle_digest) => {
                return Err(Error::Conflict(format!(
                    "consolidation proposal {} is already staged as candidate {}",
                    proposal_id, bound.candidate_id
                )));
            }
            None => {
                return Err(Error::Conflict(format!(
                    "consolidation proposal {} is reserved for candidate {}; stage it under that id",
                    proposal_id, bound.candidate_id
                )));
            }
            Some(_) => {
                release_previous = true;
            }
        }
    }
    let existing = session
        .get::<serde_json::Value>(ctx, ARTIFACT_KIND, candidate_id)
        .await?;
    if existing
        .as_ref()
        .is_some_and(|holder| !holds_bundle(holder, bundle_digest))
    {
        return Err(Error::Conflict(format!(
            "candidate id {candidate_id} already holds other content"
        )));
    }
    let staging_used = session
        .capacity_staging_bindings_for_claim(ctx, claim_id)
        .await?;
    evo_core::capacity::CapacityItem::StagingBindingPerClaim
        .admit(staging_used, u64::from(!release_previous))?;
    session
        .admit_capacity(&[(
            evo_core::capacity::CapacityItem::Skill,
            u64::from(existing.is_none()),
        )])
        .await?;
    if release_previous {
        session.delete(ctx, ARTIFACT_KIND, &binding_id).await?;
        session
            .audit(ctx, "monitoring.consolidation.stage.release", &binding_id)
            .await?;
    }
    let binding = ConsolidationStagingBinding {
        id: binding_id,
        schema_version: CONSOLIDATION_STAGING_SCHEMA.into(),
        proposal_id: proposal_id.into(),
        candidate_id: candidate_id.into(),
    };
    session
        .put(ctx, ARTIFACT_KIND, &binding.id, ctx.actor(), &binding)
        .await?;
    // Without an edge revocation cleanup could never reach the binding.
    session
        .put_edge(ctx, ARTIFACT_KIND, &binding.id, ARTIFACT_KIND, proposal_id)
        .await?;
    session
        .audit(ctx, "monitoring.consolidation.stage.reserve", &binding.id)
        .await?;
    Ok(true)
}

/// Hands back a reservation that a refused staging call made. The reservation is
/// deleted only if it still names `candidate_id` and no candidate holding the
/// proposal's bundle exists under that id; if one does, somebody completed the
/// staging and the proposal is staged as that id.
#[cfg(test)]
async fn release_staging_binding(
    store: &Store,
    ctx: &Context,
    proposal_id: &str,
    bundle_digest: &str,
    candidate_id: &str,
) -> Result<()> {
    let binding_id = consolidation_staging_id(proposal_id);
    let mut session = store.session().await?;
    let reserved_here = session
        .get::<ConsolidationStagingBinding>(ctx, ARTIFACT_KIND, &binding_id)
        .await?
        .is_some_and(|binding| binding.candidate_id == candidate_id);
    let completed = session
        .get::<serde_json::Value>(ctx, ARTIFACT_KIND, candidate_id)
        .await?
        .is_some_and(|holder| holds_bundle(&holder, bundle_digest));
    if reserved_here && !completed {
        session.delete(ctx, ARTIFACT_KIND, &binding_id).await?;
        session
            .audit(ctx, "monitoring.consolidation.stage.release", &binding_id)
            .await?;
    }
    session.commit().await
}

async fn persist_terminal_run_with_state(
    ctx: &Context,
    store: &Store,
    claim: ConsolidationClaim,
    input_digest: Option<String>,
    outcome: ConsolidationRunOutcome,
    state: ConsolidationClaimState,
    reason: &str,
) -> Result<ConsolidationRunRecord> {
    let id = format!("consolidation-run-{}", claim.id);
    persist_terminal_run_with_id(ctx, store, claim, id, input_digest, outcome, state, reason).await
}

#[allow(clippy::too_many_arguments)]
async fn persist_terminal_run_with_id(
    ctx: &Context,
    store: &Store,
    claim: ConsolidationClaim,
    id: String,
    input_digest: Option<String>,
    outcome: ConsolidationRunOutcome,
    state: ConsolidationClaimState,
    reason: &str,
) -> Result<ConsolidationRunRecord> {
    persist_terminal_run(
        ctx,
        store,
        claim,
        id,
        input_digest,
        outcome,
        state,
        reason,
        None,
    )
    .await
}

/// Writes the terminal run record and the claim's terminal state in one
/// transaction. Only a `Candidate` outcome names a proposal, and it must: every
/// other outcome (no change, rejected, uncertain, revoked, blocked budget)
/// leaves no proposal behind.
///
/// `reason` is the reason of the outcome, of any length: the fixed code of the step's
/// class, or a fixed sentence of the run's own. Every terminal record is written here
/// (a claim without contrast derives its category the same way), so the category it
/// stores is always [`terminal_category`] of it: a long reason can no longer be
/// refused and leave the claim in `Running`.
#[allow(clippy::too_many_arguments)]
async fn persist_terminal_run(
    ctx: &Context,
    store: &Store,
    claim: ConsolidationClaim,
    id: String,
    input_digest: Option<String>,
    outcome: ConsolidationRunOutcome,
    state: ConsolidationClaimState,
    reason: &str,
    proposal_id: Option<String>,
) -> Result<ConsolidationRunRecord> {
    let category = terminal_category(reason);
    if (outcome == ConsolidationRunOutcome::Candidate) != proposal_id.is_some() {
        return Err(Error::Invalid(
            "only a candidate consolidation outcome names a proposal".into(),
        ));
    }
    let mut session = store.session().await?;
    let mut current = load_claim_record(&mut session, ctx, &claim.id).await?;
    if let Some(existing) = session
        .get::<ConsolidationRunRecord>(ctx, ARTIFACT_KIND, &id)
        .await?
    {
        if existing.input_digest != input_digest {
            return Err(Error::Conflict(
                "terminal consolidation input differs".into(),
            ));
        }
        if existing.proposal_id != proposal_id {
            return Err(Error::Conflict(
                "terminal consolidation proposal differs".into(),
            ));
        }
        session.commit().await?;
        return Ok(existing);
    }
    let index: ConsolidationScopeIndex =
        session.need(ctx, ARTIFACT_KIND, &current.scope_id).await?;
    let mut budget_call_ids = session
        .budget_calls_for_group(ctx, &index.scope.billing_scope, &current.id)
        .await?
        .into_iter()
        .map(|call| call.call_id)
        .collect::<Vec<_>>();
    budget_call_ids.sort();
    current.state = state;
    current.execution_input_digest = input_digest.clone();
    session
        .put(ctx, ARTIFACT_KIND, &current.id, ctx.actor(), &current)
        .await?;
    let record = ConsolidationRunRecord {
        id,
        schema_version: CONSOLIDATION_RUN_SCHEMA.into(),
        claim_id: current.id.clone(),
        input_digest,
        outcome,
        reason: category,
        budget_call_ids,
        proposal_id,
    };
    put_immutable(&mut session, ctx, &record.id, &record).await?;
    session
        .put_edge(ctx, ARTIFACT_KIND, &record.id, ARTIFACT_KIND, &current.id)
        .await?;
    session
        .audit(ctx, "monitoring.consolidation.complete", &record.id)
        .await?;
    session.commit().await?;
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::optimization::{PairedTaskResult, VerifiedDevelopmentTaskOutcome};

    fn result(
        task_id: &str,
        parent_score_micros: u32,
        candidate_score_micros: u32,
        parent_passed: bool,
        candidate_passed: bool,
    ) -> PairedTaskResult {
        PairedTaskResult {
            task_id: task_id.into(),
            parent_score_micros,
            candidate_score_micros,
            parent_passed,
            candidate_passed,
            parent_execution_id: format!("parent-{task_id}"),
            candidate_execution_id: format!("candidate-{task_id}"),
            grader_receipt_digest: "0".repeat(64),
        }
    }

    fn report(results: Vec<PairedTaskResult>) -> DevelopmentRunReport {
        DevelopmentRunReport {
            request_id: "request".into(),
            manifest_digest: "0".repeat(64),
            parent_bundle_digest: "0".repeat(64),
            candidate_bundle_digest: "0".repeat(64),
            environment_digest: "0".repeat(64),
            grader_digest: "0".repeat(64),
            results,
            execution_receipt_id: "execution".into(),
            usage_record_ids: vec![],
            provenance: DevelopmentExecutionProvenance::Fixture,
        }
    }

    #[test]
    fn a_pair_class_is_the_pass_fail_transition_and_the_score_is_only_recorded() {
        let (pairs, contrast) = pair_tasks(&report(vec![
            result("fail-fail-up", 100, 900, false, false),
            result("pass-fail-up", 500, 600, true, false),
            result("fail-pass-down", 500, 100, false, true),
            result("pass-pass-down", 900, 800, true, true),
        ]))
        .unwrap();
        let classes: Vec<_> = pairs
            .iter()
            .map(|pair| (pair.task_id.as_str(), pair.class))
            .collect();
        assert_eq!(
            classes,
            vec![
                ("fail-fail-up", ConsolidationClass::PersistentFail),
                ("pass-fail-up", ConsolidationClass::Regressed),
                ("fail-pass-down", ConsolidationClass::Improved),
                ("pass-pass-down", ConsolidationClass::StableSuccess),
            ]
        );
        assert!(contrast);
        assert_eq!(pairs[0].parent_score_micros, 100);
        assert_eq!(pairs[0].candidate_score_micros, 900);
    }

    #[test]
    fn contrast_is_any_score_or_pass_difference_and_nothing_else() {
        assert!(
            !pair_tasks(&report(vec![result("same", 5, 5, true, true)]))
                .unwrap()
                .1
        );
        assert!(
            pair_tasks(&report(vec![result("score-only", 5, 6, true, true)]))
                .unwrap()
                .1
        );
        assert!(
            pair_tasks(&report(vec![result("pass-only", 5, 5, false, true)]))
                .unwrap()
                .1
        );
    }

    #[test]
    fn a_repeated_task_an_empty_report_or_an_out_of_range_score_is_not_a_pairing() {
        assert!(matches!(
            pair_tasks(&report(vec![])),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            pair_tasks(&report(vec![
                result("task", 1, 2, true, true),
                result("task", 3, 4, true, true),
            ])),
            Err(Error::Invalid(message)) if message.contains("repeats a task id")
        ));
        assert!(matches!(
            pair_tasks(&report(vec![result("task", 1, 1_000_001, true, true)])),
            Err(Error::Invalid(_))
        ));
    }

    fn environment(scope: EnvironmentEvidenceScope) -> EnvironmentView {
        EnvironmentView {
            id: "environment".into(),
            schema_version: ENVIRONMENT_IDENTITY_SCHEMA.into(),
            identity_digest: "1".repeat(64),
            namespace: "tenant".into(),
            evidence_scope: scope,
            profile_id: "profile".into(),
            release_id: None,
            bundle_digest: None,
            environment_digest: "2".repeat(64),
            model_identity: "model".into(),
            ordered_tools: vec![],
            host_id: "host".into(),
            host_version: "1".into(),
            host_surface_digest: "3".repeat(64),
            host_capabilities_digest: "4".repeat(64),
            mandatory_context_digest: "5".repeat(64),
            development_manifest_digest: "6".repeat(64),
            grader_digest: "7".repeat(64),
            generation_strategy_digest: "8".repeat(64),
            revoke_watermark: 1,
        }
    }

    fn cycle(provenance: DevelopmentExecutionProvenance) -> DevelopmentCycleRecord {
        DevelopmentCycleRecord {
            id: "cycle".into(),
            schema_version: DEVELOPMENT_CYCLE_SCHEMA.into(),
            scope_id: "scope".into(),
            ordinal: 1,
            report_fact_id: "fact".into(),
            report_digest: "9".repeat(64),
            request_id: "request".into(),
            candidate_bundle_digest: "a".repeat(64),
            execution_receipt_id: "execution".into(),
            usage_record_ids: vec![],
            provenance,
            pairs: vec![],
            has_contrast: false,
            sources: vec![],
        }
    }

    #[test]
    fn a_proposal_is_trusted_only_when_neither_the_environment_nor_any_cycle_is_fixture() {
        use DevelopmentExecutionProvenance::{Fixture, IsolatedRunner, RegisteredPureFunction};
        use EnvironmentEvidenceScope::{ProgramFixture, TrustedExecution};
        let trusted = environment(TrustedExecution);
        let fixture = environment(ProgramFixture);
        assert_eq!(
            proposal_provenance(
                &trusted,
                &[cycle(RegisteredPureFunction), cycle(IsolatedRunner)]
            ),
            TrustedExecution
        );
        // One fixture cycle taints the proposal; so does a fixture environment.
        assert_eq!(
            proposal_provenance(&trusted, &[cycle(RegisteredPureFunction), cycle(Fixture)]),
            ProgramFixture
        );
        assert_eq!(
            proposal_provenance(&fixture, &[cycle(RegisteredPureFunction)]),
            ProgramFixture
        );
        assert_eq!(
            proposal_provenance(&fixture, &[cycle(Fixture)]),
            ProgramFixture
        );
    }

    #[test]
    fn a_stored_cycle_must_equal_what_pairing_would_have_written() {
        let pair = |class| TaskPairV1 {
            task_id: "task".into(),
            parent_passed: true,
            candidate_passed: true,
            class,
            parent_score_micros: 1,
            candidate_score_micros: 2,
        };
        let mut valid = cycle(DevelopmentExecutionProvenance::Fixture);
        valid.pairs = vec![pair(ConsolidationClass::StableSuccess)];
        valid.has_contrast = true;
        assert!(validate_cycle_record(&valid).is_ok());
        let mut score_biased = valid.clone();
        score_biased.pairs = vec![pair(ConsolidationClass::Improved)];
        assert!(matches!(
            validate_cycle_record(&score_biased),
            Err(Error::Conflict(_))
        ));
        let mut wrong_contrast = valid.clone();
        wrong_contrast.has_contrast = false;
        assert!(matches!(
            validate_cycle_record(&wrong_contrast),
            Err(Error::Conflict(_))
        ));
        let mut empty = valid;
        empty.pairs.clear();
        assert!(matches!(
            validate_cycle_record(&empty),
            Err(Error::Invalid(_))
        ));
    }

    async fn unit_store() -> (tempfile::TempDir, Store, Context) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("unit.sqlite3")).await.unwrap();
        let ctx = Context::new("tenant", "worker", Role::Worker).unwrap();
        (dir, store, ctx)
    }

    async fn put_object(store: &Store, ctx: &Context, id: &str, body: &serde_json::Value) {
        let mut session = store.session().await.unwrap();
        session
            .put(ctx, ARTIFACT_KIND, id, ctx.actor(), body)
            .await
            .unwrap();
        session.commit().await.unwrap();
    }

    async fn reserve(store: &Store, ctx: &Context, proposal_id: &str, candidate_id: &str) {
        let binding = ConsolidationStagingBinding {
            id: consolidation_staging_id(proposal_id),
            schema_version: CONSOLIDATION_STAGING_SCHEMA.into(),
            proposal_id: proposal_id.into(),
            candidate_id: candidate_id.into(),
        };
        put_object(
            store,
            ctx,
            &binding.id,
            &serde_json::to_value(&binding).unwrap(),
        )
        .await;
    }

    async fn is_stored(store: &Store, ctx: &Context, id: &str) -> bool {
        let mut session = store.session().await.unwrap();
        let found = session
            .get::<serde_json::Value>(ctx, ARTIFACT_KIND, id)
            .await
            .unwrap()
            .is_some();
        session.commit().await.unwrap();
        found
    }

    fn candidate_holding(id: &str, bundle_digest: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "schema_version": RELEASE_CANDIDATE_SCHEMA,
            "bundle_digest": bundle_digest,
        })
    }

    #[test]
    fn a_candidate_holds_a_bundle_only_by_schema_and_digest() {
        let bundle = "b".repeat(64);
        assert!(holds_bundle(&candidate_holding("c", &bundle), &bundle));
        assert!(!holds_bundle(
            &candidate_holding("c", &"c".repeat(64)),
            &bundle
        ));
        let other_schema = serde_json::json!({
            "schema_version": "rsia.redacted.v1",
            "bundle_digest": bundle,
        });
        assert!(!holds_bundle(&other_schema, &bundle));
        assert!(!holds_bundle(&serde_json::json!({}), &bundle));
    }

    #[tokio::test]
    async fn a_refused_staging_hands_its_reservation_back_unless_its_candidate_exists() {
        let (_dir, store, ctx) = unit_store().await;
        let bundle = "b".repeat(64);

        // Reserved and never staged: the reservation goes back.
        reserve(&store, &ctx, "proposal-a", "candidate-a").await;
        release_staging_binding(&store, &ctx, "proposal-a", &bundle, "candidate-a")
            .await
            .unwrap();
        assert!(!is_stored(&store, &ctx, &consolidation_staging_id("proposal-a")).await);

        // A candidate holding the bundle exists under the id (another caller
        // completed it): the proposal is staged as that id, so the reservation stays.
        reserve(&store, &ctx, "proposal-b", "candidate-b").await;
        put_object(
            &store,
            &ctx,
            "candidate-b",
            &candidate_holding("candidate-b", &bundle),
        )
        .await;
        release_staging_binding(&store, &ctx, "proposal-b", &bundle, "candidate-b")
            .await
            .unwrap();
        assert!(is_stored(&store, &ctx, &consolidation_staging_id("proposal-b")).await);

        // The id holds other content: the reservation can never be fulfilled.
        reserve(&store, &ctx, "proposal-c", "candidate-c").await;
        put_object(
            &store,
            &ctx,
            "candidate-c",
            &candidate_holding("candidate-c", &"c".repeat(64)),
        )
        .await;
        release_staging_binding(&store, &ctx, "proposal-c", &bundle, "candidate-c")
            .await
            .unwrap();
        assert!(!is_stored(&store, &ctx, &consolidation_staging_id("proposal-c")).await);

        // A reservation for another id is not this call's to hand back.
        reserve(&store, &ctx, "proposal-d", "candidate-d").await;
        release_staging_binding(&store, &ctx, "proposal-d", &bundle, "candidate-other")
            .await
            .unwrap();
        assert!(is_stored(&store, &ctx, &consolidation_staging_id("proposal-d")).await);

        // Nothing reserved: nothing to do, and no error.
        release_staging_binding(&store, &ctx, "proposal-e", &bundle, "candidate-e")
            .await
            .unwrap();
    }
    fn bundle_fixture() -> ResolvedBundle {
        let mut bundle = ResolvedBundle {
            schema_version: "rsia.resolved_bundle.v2".into(),
            profile_id: "profile".into(),
            parent_digest: "1".repeat(64),
            baseline_digest: "2".repeat(64),
            skill: evo_core::contract::SkillSnapshot {
                content: "rule".into(),
                applicability: "development only".into(),
                counterexample: "counterexample".into(),
                required_capabilities: vec![],
                dependencies: vec![],
            },
            improver: evo_core::Strategy::default(),
            origins: vec![],
            digest: String::new(),
        };
        bundle.digest = fingerprint(&bundle).unwrap();
        bundle
    }

    fn proposal_fixture(proposal_id: &str) -> ConsolidationProposal {
        let bundle = bundle_fixture();
        ConsolidationProposal {
            id: proposal_id.into(),
            schema_version: CONSOLIDATION_PROPOSAL_SCHEMA.into(),
            claim_id: "claim".into(),
            scope_id: "scope".into(),
            cycle_ids: vec![],
            pairs_digest: "3".repeat(64),
            parent_skill_digest: "4".repeat(64),
            parent_bundle_digest: "5".repeat(64),
            candidate_skill_digest: "6".repeat(64),
            candidate_bundle_digest: bundle.digest.clone(),
            candidate_bundle: bundle,
            selection_digest: "7".repeat(64),
            terminal_fact_id: "terminal".into(),
            sources: vec![SourceDependency {
                id: "source".into(),
                content_digest: "8".repeat(64),
            }],
            provenance: EnvironmentEvidenceScope::ProgramFixture,
            environment_digest: "9".repeat(64),
            revoke_watermark: 1,
        }
    }

    fn staged_as(request: StageBundleRequest) -> ReleaseCandidateRecord {
        ReleaseCandidateRecord {
            id: request.candidate_id,
            schema_version: RELEASE_CANDIDATE_SCHEMA.into(),
            bundle_digest: request.bundle.digest.clone(),
            environment_digest: request.environment_digest,
            profile_id: request.bundle.profile_id.clone(),
            parent_digest: request.bundle.parent_digest.clone(),
            proposer_actor: request.proposer_actor,
            sources: request.sources,
            revoke_watermark: request.revoke_watermark,
            bundle: request.bundle,
        }
    }

    #[tokio::test]
    async fn a_failed_staging_keeps_or_hands_back_its_reservation_by_who_made_it() {
        let (_dir, store, ctx) = unit_store().await;
        let proposal = proposal_fixture("proposal-w");
        let binding_id = consolidation_staging_id(&proposal.id);

        // A reservation this call made and a refusal that wrote nothing: handed back.
        reserve(&store, &ctx, &proposal.id, "candidate-w").await;
        let refused =
            stage_reserved_candidate(&ctx, &store, &proposal, "candidate-w", true, |_| {
                std::future::ready(Err(Error::Conflict("refused".into())))
            })
            .await;
        assert!(matches!(refused, Err(Error::Conflict(_))));
        assert!(!is_stored(&store, &ctx, &binding_id).await);

        // An I/O failure has an unknown outcome: the reservation stays for the retry.
        reserve(&store, &ctx, &proposal.id, "candidate-w").await;
        let unknown =
            stage_reserved_candidate(&ctx, &store, &proposal, "candidate-w", true, |_| {
                std::future::ready(Err(Error::Internal))
            })
            .await;
        assert!(matches!(unknown, Err(Error::Internal)));
        assert!(is_stored(&store, &ctx, &binding_id).await);

        // A reservation made by an earlier call is not this call's to hand back.
        let earlier =
            stage_reserved_candidate(&ctx, &store, &proposal, "candidate-w", false, |_| {
                std::future::ready(Err(Error::Conflict("refused".into())))
            })
            .await;
        assert!(matches!(earlier, Err(Error::Conflict(_))));
        assert!(is_stored(&store, &ctx, &binding_id).await);

        // Refused, but a candidate holding the bundle now exists under the id: the
        // proposal is staged as that id, the reservation stays.
        put_object(
            &store,
            &ctx,
            "candidate-w",
            &candidate_holding("candidate-w", &proposal.candidate_bundle_digest),
        )
        .await;
        let completed =
            stage_reserved_candidate(&ctx, &store, &proposal, "candidate-w", true, |_| {
                std::future::ready(Err(Error::Conflict("refused".into())))
            })
            .await;
        assert!(matches!(completed, Err(Error::Conflict(_))));
        assert!(is_stored(&store, &ctx, &binding_id).await);
    }

    #[tokio::test]
    async fn a_staged_candidate_depends_on_its_proposal_and_carries_the_proposals_content() {
        let (_dir, store, ctx) = unit_store().await;
        let proposal = proposal_fixture("proposal-x");
        let candidate =
            stage_reserved_candidate(&ctx, &store, &proposal, "candidate-x", true, |request| {
                std::future::ready(Ok(staged_as(request)))
            })
            .await
            .unwrap();
        assert_eq!(candidate.id, "candidate-x");
        assert_eq!(candidate.bundle_digest, proposal.candidate_bundle_digest);
        assert_eq!(candidate.environment_digest, proposal.environment_digest);
        assert_eq!(candidate.proposer_actor, "worker");
        assert_eq!(candidate.revoke_watermark, 1);
        assert_eq!(candidate.sources.len(), 1);
        assert_eq!(candidate.sources[0].kind, "run");
        let mut session = store.session().await.unwrap();
        let dependents = session
            .dependents(&ctx, ARTIFACT_KIND, &proposal.id)
            .await
            .unwrap();
        session.commit().await.unwrap();
        assert!(dependents.contains(&(ARTIFACT_KIND.to_string(), "candidate-x".to_string())));
    }

    // ---- E13 cycle trigger, E03-gated cycles and the self-trigger guard --------

    fn claim_in_state(id: &str, state: ConsolidationClaimState) -> ConsolidationClaim {
        ConsolidationClaim {
            id: id.into(),
            schema_version: CONSOLIDATION_CLAIM_SCHEMA.into(),
            scope_id: "scope".into(),
            generation: 1,
            cycle_ids: vec![],
            sources: vec![],
            revoke_watermark: 1,
            state,
            execution_input_digest: None,
        }
    }

    #[test]
    fn a_claim_attempt_is_the_trigger_and_a_failed_one_is_unavailable_not_an_error() {
        assert_eq!(
            trigger_from_claim(Ok(ClaimOutcome::NotEligible {
                completed_cycles: 1
            })),
            ConsolidationTrigger::NotEligible
        );
        assert_eq!(
            trigger_from_claim(Ok(ClaimOutcome::Claimed(claim_in_state(
                "claim",
                ConsolidationClaimState::NoContrast
            )))),
            ConsolidationTrigger::Claimed {
                claim_id: "claim".into(),
                state: ConsolidationClaimState::NoContrast,
            }
        );
        assert_eq!(
            trigger_from_claim(Ok(ClaimOutcome::AlreadyClaimed(claim_in_state(
                "claim",
                ConsolidationClaimState::Running
            )))),
            ConsolidationTrigger::AlreadyClaimed {
                claim_id: "claim".into()
            }
        );
        for error in [
            Error::Conflict("consolidation claim was redacted after source revocation".into()),
            Error::Forbidden,
            Error::NotFound,
            Error::Budget,
            Error::Internal,
        ] {
            let reason = error.to_string();
            assert_eq!(
                trigger_from_claim(Err(error)),
                ConsolidationTrigger::Unavailable { reason }
            );
        }
    }

    #[test]
    fn only_a_declared_fixture_takes_the_fixture_path_and_a_verified_cycle_is_labeled_by_its_receipts()
     {
        use DevelopmentExecutionProvenance::{Fixture, IsolatedRunner, RegisteredPureFunction};
        let mut declared = report(vec![]);
        assert_eq!(declared.provenance, Fixture);
        assert_eq!(
            CycleEvidence::declared_by(&declared),
            CycleEvidence::Fixture
        );
        for provenance in [IsolatedRunner, RegisteredPureFunction] {
            declared.provenance = provenance;
            assert_eq!(
                CycleEvidence::declared_by(&declared),
                CycleEvidence::Verified
            );
        }
        assert_eq!(CycleEvidence::Fixture.label(Fixture), Fixture);
        // What a verified report says about itself never reaches the cycle label.
        assert_eq!(
            CycleEvidence::Verified.label(IsolatedRunner),
            RegisteredPureFunction
        );
        assert_eq!(
            CycleEvidence::Verified.label(RegisteredPureFunction),
            RegisteredPureFunction
        );
    }

    fn development_fact(kind: StageFactKind) -> StageFact {
        StageFact {
            schema_version: OPTIMIZATION_STAGE_FACT_SCHEMA.into(),
            artifact_id: String::new(),
            namespace: "tenant".into(),
            episode_id: "episode".into(),
            step: 3,
            attempt: 2,
            stage: OptimizationJournalStage::Development,
            kind,
            request_id: "request".into(),
            input_digest: "0".repeat(64),
            output_digest: None,
            dependencies: vec![],
            payload: serde_json::json!({"marker": format!("{kind:?}")}),
        }
        .seal()
        .unwrap()
    }

    #[test]
    fn the_request_half_of_a_development_stage_is_named_from_its_observation() {
        let request = development_fact(StageFactKind::DevelopmentRequestPrepared);
        let observed = development_fact(StageFactKind::DevelopmentObserved);
        assert_ne!(request.artifact_id, observed.artifact_id);
        assert_eq!(
            development_request_fact_id(&observed).unwrap(),
            request.artifact_id
        );
        // Only a development observation has a request half.
        assert!(matches!(
            development_request_fact_id(&request),
            Err(Error::Invalid(_))
        ));
        let mut elsewhere = observed.clone();
        elsewhere.stage = OptimizationJournalStage::Merge;
        assert!(matches!(
            development_request_fact_id(&elsewhere),
            Err(Error::Invalid(_))
        ));
        // A different episode, step, attempt or request id is a different stage.
        for change in [
            |fact: &mut StageFact| fact.episode_id = "other-episode".into(),
            |fact: &mut StageFact| fact.step += 1,
            |fact: &mut StageFact| fact.attempt += 1,
            |fact: &mut StageFact| fact.request_id = "other-request".into(),
        ] {
            let mut other = observed.clone();
            change(&mut other);
            assert_ne!(
                development_request_fact_id(&other).unwrap(),
                request.artifact_id
            );
        }
    }

    /// A verified observation, its report, stage fact, cycle request and frozen
    /// environment that all agree with one another.
    fn agreeing_observation() -> (
        VerifiedDevelopmentObservationView,
        StageFact,
        DevelopmentRunReport,
        CompleteDevelopmentCycleRequest,
        EnvironmentView,
    ) {
        let environment = environment(EnvironmentEvidenceScope::ProgramFixture);
        let mut report = report(vec![
            result("task-a", 500_000, 600_000, true, true),
            result("task-b", 0, 0, false, false),
        ]);
        report.environment_digest = environment.environment_digest.clone();
        let mut fact = development_fact(StageFactKind::DevelopmentObserved);
        fact.request_id = report.request_id.clone();
        let request = CompleteDevelopmentCycleRequest {
            skill_id: "skill".into(),
            profile_id: "profile".into(),
            environment_id: environment.id.clone(),
            development_manifest_digest: report.manifest_digest.clone(),
            grader_digest: report.grader_digest.clone(),
            generation_strategy_digest: "8".repeat(64),
            parent_skill_digest: "4".repeat(64),
            parent_bundle_digest: report.parent_bundle_digest.clone(),
            billing_scope: "billing".into(),
            root_budget_id: "root".into(),
            report_fact_id: fact.artifact_id.clone(),
            source_ids: vec!["source".into()],
            revoke_watermark: 1,
        };
        let view = VerifiedDevelopmentObservationView {
            episode_id: fact.episode_id.clone(),
            step: fact.step,
            attempt: fact.attempt,
            request_id: report.request_id.clone(),
            manifest_digest: report.manifest_digest.clone(),
            environment_digest: report.environment_digest.clone(),
            grader_digest: report.grader_digest.clone(),
            outcomes: report
                .results
                .iter()
                .map(|result| VerifiedDevelopmentTaskOutcome {
                    task_id: result.task_id.clone(),
                    parent_family: format!("family-{}", result.task_id),
                    parent_score_micros: result.parent_score_micros,
                    candidate_score_micros: result.candidate_score_micros,
                    parent_passed: result.parent_passed,
                    candidate_passed: result.candidate_passed,
                    parent_execution_id: result.parent_execution_id.clone(),
                    candidate_execution_id: result.candidate_execution_id.clone(),
                    grader_receipt_digest: result.grader_receipt_digest.clone(),
                })
                .collect(),
            candidate_consumption: Some(CandidateConsumption::IdentityOnly),
        };
        (view, fact, report, request, environment)
    }

    #[test]
    fn a_verified_observation_must_agree_with_the_report_and_the_scope_item_by_item() {
        let (view, fact, report, request, environment) = agreeing_observation();
        require_view_matches(&view, &fact, &report, &request, &environment).unwrap();

        // The server-recomputed outcome differs from what the report claims.
        type Change = fn(&mut VerifiedDevelopmentObservationView);
        let changes: [(&str, Change); 15] = [
            ("parent score", |view| {
                view.outcomes[0].parent_score_micros += 1
            }),
            ("candidate score", |view| {
                view.outcomes[1].candidate_score_micros += 1
            }),
            ("parent pass flag", |view| {
                view.outcomes[0].parent_passed = !view.outcomes[0].parent_passed
            }),
            ("candidate pass flag", |view| {
                view.outcomes[1].candidate_passed = !view.outcomes[1].candidate_passed
            }),
            ("task id", |view| {
                view.outcomes[0].task_id = "other-task".into()
            }),
            ("task order", |view| view.outcomes.swap(0, 1)),
            ("missing task", |view| {
                view.outcomes.pop();
            }),
            ("extra task", |view| {
                let extra = view.outcomes[0].clone();
                view.outcomes.push(extra);
            }),
            ("parent execution id", |view| {
                view.outcomes[0].parent_execution_id = "other-execution".into()
            }),
            ("grader receipt digest", |view| {
                view.outcomes[1].grader_receipt_digest = "f".repeat(64)
            }),
            ("episode", |view| view.episode_id = "other-episode".into()),
            ("step", |view| view.step += 1),
            ("attempt", |view| view.attempt += 1),
            ("request id", |view| {
                view.request_id = "other-request".into()
            }),
            ("manifest digest", |view| {
                view.manifest_digest = "f".repeat(64)
            }),
        ];
        for (name, change) in changes {
            let mut changed = view.clone();
            change(&mut changed);
            assert!(
                matches!(
                    require_view_matches(&changed, &fact, &report, &request, &environment),
                    Err(Error::Conflict(_))
                ),
                "{name}"
            );
        }
        let mut environment_drift = view.clone();
        environment_drift.environment_digest = "f".repeat(64);
        let mut grader_drift = view.clone();
        grader_drift.grader_digest = "f".repeat(64);
        for (name, changed) in [
            ("environment digest", environment_drift),
            ("grader digest", grader_drift),
        ] {
            assert!(
                matches!(
                    require_view_matches(&changed, &fact, &report, &request, &environment),
                    Err(Error::Conflict(_))
                ),
                "{name}"
            );
        }

        // The scope is checked against the view too, not only through the report.
        let mut other_manifest = request.clone();
        other_manifest.development_manifest_digest = "f".repeat(64);
        let mut other_grader = request.clone();
        other_grader.grader_digest = "f".repeat(64);
        for (name, scope) in [
            ("scope manifest", other_manifest),
            ("scope grader", other_grader),
        ] {
            assert!(
                matches!(
                    require_view_matches(&view, &fact, &report, &scope, &environment),
                    Err(Error::Conflict(_))
                ),
                "{name}"
            );
        }
        let mut other_environment = environment.clone();
        other_environment.environment_digest = "f".repeat(64);
        assert!(matches!(
            require_view_matches(&view, &fact, &report, &request, &other_environment),
            Err(Error::Conflict(_))
        ));
    }

    async fn episode_refusal(store: &Store, ctx: &Context, episode_id: &str) -> Result<()> {
        let mut session = store.session().await.unwrap();
        let verdict = reject_consolidation_own_episode(&mut session, ctx, episode_id).await;
        session.commit().await.unwrap();
        verdict
    }

    fn claim_tombstone(id: &str) -> serde_json::Value {
        // The shape the revocation cleanup leaves under a redacted object's own id.
        serde_json::json!({
            "id": id,
            "schema_version": REDACTED_SCHEMA,
            "state": "source_revoked",
            "original_kind": ARTIFACT_KIND,
            "original_schema": CONSOLIDATION_CLAIM_SCHEMA,
            "original_digest": "0".repeat(64),
            "metadata": {},
        })
    }

    #[tokio::test]
    async fn an_episode_that_is_a_claim_or_a_claim_tombstone_is_not_a_development_cycle() {
        let (_dir, store, ctx) = unit_store().await;
        let live = format!("{CLAIM_ID_PREFIX}live");
        let redacted = format!("{CLAIM_ID_PREFIX}redacted");
        let claim = claim_in_state(&live, ConsolidationClaimState::Claimed);
        put_object(&store, &ctx, &live, &serde_json::to_value(&claim).unwrap()).await;
        put_object(&store, &ctx, &redacted, &claim_tombstone(&redacted)).await;
        // Redacted objects that were never claims, other monitoring objects and an
        // absent id are ordinary episodes.
        put_object(
            &store,
            &ctx,
            "redacted-cycle",
            &claim_tombstone("redacted-cycle"),
        )
        .await;
        put_object(
            &store,
            &ctx,
            "some-scope",
            &serde_json::json!({"id":"some-scope","schema_version":CONSOLIDATION_SCOPE_SCHEMA}),
        )
        .await;

        for episode in [live.as_str(), redacted.as_str()] {
            assert!(
                matches!(
                    episode_refusal(&store, &ctx, episode).await,
                    Err(Error::Conflict(message)) if message.contains("consolidation")
                ),
                "{episode}"
            );
        }
        for episode in ["redacted-cycle", "some-scope", "development-episode-1"] {
            episode_refusal(&store, &ctx, episode).await.unwrap();
        }
    }
}

#[cfg(test)]
mod proposal_lineage_read_tests {
    use super::*;
    #[tokio::test]
    async fn version_lineage_keeps_legacy_sources_out_of_current_selection() {
        // Complete content controls only; neither raw DTO receives a claim,
        // source permission, approval or execution authority from this fixture.
        let (current_bundle, legacy_bundle) =
            crate::compiler::current_carrier_content_controls::content_bundles();
        let claim = "lineage-claim";
        let terminal = "lineage-terminal";
        let old_id = consolidation_proposal_id(claim);
        let new_id =
            current_consolidation_proposal_id(claim, &current_bundle.digest, terminal).unwrap();
        assert_ne!(old_id, new_id);
        assert_eq!(
            new_id,
            current_consolidation_proposal_id(claim, &current_bundle.digest, terminal).unwrap()
        );
        let legacy = ConsolidationProposal {
            id: old_id.clone(),
            schema_version: CONSOLIDATION_PROPOSAL_SCHEMA.into(),
            claim_id: claim.into(),
            scope_id: "scope".into(),
            cycle_ids: vec!["first".into(), "second".into()],
            pairs_digest: hash(b"complete pairing data"),
            parent_skill_digest: skill_snapshot_digest(&legacy_bundle.skill).unwrap(),
            parent_bundle_digest: legacy_bundle.parent_digest.clone(),
            candidate_skill_digest: skill_snapshot_digest(&legacy_bundle.skill).unwrap(),
            candidate_bundle_digest: legacy_bundle.digest.clone(),
            candidate_bundle: legacy_bundle,
            selection_digest: hash(b"complete selection data"),
            terminal_fact_id: terminal.into(),
            sources: vec![],
            provenance: EnvironmentEvidenceScope::ProgramFixture,
            environment_digest: hash(b"complete environment data"),
            revoke_watermark: 0,
        };
        let current = CurrentConsolidationProposal {
            id: new_id.clone(),
            schema_version: CONSOLIDATION_PROPOSAL_SCHEMA_V2.into(),
            claim_id: legacy.claim_id.clone(),
            scope_id: legacy.scope_id.clone(),
            cycle_ids: legacy.cycle_ids.clone(),
            pairs_digest: legacy.pairs_digest.clone(),
            parent_skill_digest: legacy.parent_skill_digest.clone(),
            parent_bundle_digest: current_bundle.parent_digest.clone(),
            candidate_skill_digest: skill_snapshot_digest(&current_bundle.skill).unwrap(),
            candidate_bundle_digest: current_bundle.digest.clone(),
            candidate_bundle: current_bundle,
            selection_digest: legacy.selection_digest.clone(),
            terminal_fact_id: terminal.into(),
            sources: vec![],
            provenance: EnvironmentEvidenceScope::ProgramFixture,
            environment_digest: legacy.environment_digest.clone(),
            revoke_watermark: 0,
        };
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("lineage.sqlite3"))
            .await
            .unwrap();
        let admin = Context::new("n", "admin", Role::Admin).unwrap();
        let old_bytes = serde_json::to_vec(&legacy).unwrap();
        let mut session = store.session().await.unwrap();
        session
            .put(&admin, "artifact", &old_id, admin.actor(), &legacy)
            .await
            .unwrap();
        session
            .put(&admin, "artifact", &new_id, admin.actor(), &current)
            .await
            .unwrap();
        let before = session
            .list::<serde_json::Value>(&admin, "artifact")
            .await
            .unwrap();
        assert_eq!(
            load_current_proposal(&mut session, &admin, &new_id)
                .await
                .unwrap()
                .id,
            new_id
        );
        assert!(
            matches!(load_current_proposal(&mut session,&admin,&old_id).await,
            Err(Error::Conflict(message)) if message=="source_legacy: consolidation proposal is not Current input")
        );
        session.commit().await.unwrap();
        let audit = store.verify_audit(&admin).await.unwrap();
        assert!(
            matches!(MonitoringCoordinator::stage_current_consolidation_candidate(&admin,&store,&old_id,"candidate").await,
            Err(Error::Conflict(message)) if message=="source_legacy: consolidation proposal is not Current input")
        );
        let mut session = store.session().await.unwrap();
        assert_eq!(
            session
                .list::<serde_json::Value>(&admin, "artifact")
                .await
                .unwrap(),
            before
        );
        assert_eq!(
            serde_json::to_vec(
                &session
                    .need::<ConsolidationProposal>(&admin, "artifact", &old_id)
                    .await
                    .unwrap()
            )
            .unwrap(),
            old_bytes
        );
        session.commit().await.unwrap();
        assert_eq!(store.verify_audit(&admin).await.unwrap(), audit);
        store.close().await;
    }
}

#[cfg(test)]
mod tool_only_diagnostic_controls {
    use super::*;
    use crate::release_store::{AppliedRequestMaterial, RunApplicationSnapshotV2};
    use evo_core::contract::{
        AppliedReceipt, CapabilityLevel, HostCapabilities, RunProjection, SystemSnapshot,
    };
    use serde_json::{Value, json};

    // Given frozen legacy software components only. These tests neither invoke
    // prepare with an Active release nor authenticate a Current/P combination.
    fn inputs(run_id: &str, nonempty: bool) -> (RunApplicationSnapshot, HostApplicationRecord) {
        let system = SystemSnapshot {
            schema_version: "rsia.system_snapshot.v2".into(),
            profile_id: "component-profile".into(),
            host_id: "component-host".into(),
            host_version: "1".into(),
            model_id: "disabled".into(),
            tools: vec!["fs_read".into()],
            mandatory_context_digest: hash(b"mandatory component data"),
        };
        let caps = HostCapabilities {
            available: Default::default(),
            granted: Default::default(),
        };
        let bundle_digest = nonempty.then(|| hash(b"given legacy component bundle"));
        let instructions = if nonempty {
            vec!["given frozen software offering".into()]
        } else {
            vec![]
        };
        let material = AppliedRequestMaterial {
            mandatory_context_digest: system.mandatory_context_digest.clone(),
            task_input_digest: hash(b"component task"),
            instructions: instructions.clone(),
            tools: system.tools.clone(),
        };
        let request_digest = fingerprint(&material).unwrap();
        let original = RunApplicationSnapshotV2 {
            id: format!("run-snapshot-{run_id}"),
            schema_version: "rsia.run_application.v2".into(),
            run_id: run_id.into(),
            profile_id: system.profile_id.clone(),
            pointer_epoch: 0,
            release_id: None,
            bundle_digest: bundle_digest.clone(),
            environment_digest: system.digest().unwrap(),
            system_snapshot: system,
            host_surface_id: "component-surface".into(),
            host_surface_digest: hash(b"given software surface"),
            host_capabilities_digest: fingerprint(&caps).unwrap(),
            host_capabilities: caps,
            projection: RunProjection {
                bundle_digest: bundle_digest.clone().unwrap_or_default(),
                instructions,
                tools: material.tools.clone(),
            },
            request_material: material,
            request_digest: request_digest.clone(),
            capability_level: CapabilityLevel::ToolOnly,
            evolution_enabled: true,
        };
        let snapshot: RunApplicationSnapshot =
            serde_json::from_value(serde_json::to_value(original).unwrap()).unwrap();
        assert!(snapshot.current_v3().is_none());
        let application = HostApplicationRecord {
            id: format!("component-application-{run_id}"),
            schema_version: "rsia.host_application.v1".into(),
            run_id: run_id.into(),
            release_id: None,
            actual_request_digest: request_digest.clone(),
            execution_receipt_id: None,
            receipt: bundle_digest.map(|bundle_digest| AppliedReceipt {
                offered: vec!["component-skill".into()],
                attached: vec![],
                used: vec![],
                verified_benefit: vec![],
                bundle_digest,
                request_digest,
                capability_level: CapabilityLevel::ToolOnly,
                truncated: false,
                attested_by: "host".into(),
            }),
        };
        (snapshot, application)
    }

    async fn store() -> (tempfile::TempDir, Store, Context) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("component.sqlite3"))
            .await
            .unwrap();
        let host = Context::new("component-ns", "host", Role::Host).unwrap();
        (dir, store, host)
    }

    async fn put_inputs(
        session: &mut Session,
        host: &Context,
        snapshot: &RunApplicationSnapshot,
        application: &HostApplicationRecord,
    ) {
        session
            .put(host, ARTIFACT_KIND, &snapshot.id, host.actor(), snapshot)
            .await
            .unwrap();
        crate::formal_authority::attest_content(
            session,
            host,
            ARTIFACT_KIND,
            &snapshot.id,
            snapshot,
        )
        .await
        .unwrap();
        session
            .put(
                host,
                RECEIPT_KIND,
                &application.id,
                host.actor(),
                application,
            )
            .await
            .unwrap();
        crate::formal_authority::attest_content(
            session,
            host,
            RECEIPT_KIND,
            &application.id,
            application,
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn tool_only_diagnostic_requires_nontruncated_offering() {
        let (_dir, store, host) = store().await;
        let mut session = store.session().await.unwrap();
        for (run_id, nonempty, truncated, report_offered) in [
            ("positive", true, false, true),
            ("baseline", false, false, false),
            ("truncated", true, true, true),
            ("unknown", true, false, false),
        ] {
            let (snapshot, mut application) = inputs(run_id, nonempty);
            if let Some(receipt) = &mut application.receipt {
                receipt.truncated = truncated;
                if !report_offered {
                    receipt.offered.clear();
                }
            }
            put_inputs(&mut session, &host, &snapshot, &application).await;
            record_tool_only_diagnostic_in_session(&mut session, &host, &snapshot, &application)
                .await
                .unwrap();
            let id = tool_only_diagnostic_id(host.namespace(), run_id).unwrap();
            assert_eq!(
                load_tool_only_diagnostic_in_session(&mut session, &host, &id, run_id)
                    .await
                    .unwrap()
                    .is_some(),
                run_id == "positive",
                "{run_id}"
            );
        }
        assert_eq!(
            session
                .namespace_object_count(&host, "candidate")
                .await
                .unwrap(),
            0
        );
        assert_eq!(
            session
                .namespace_object_count(&host, "capability_request")
                .await
                .unwrap(),
            0
        );
        session.commit().await.unwrap();
    }

    #[tokio::test]
    async fn tool_only_diagnostic_rolls_back_with_application() {
        let (_dir, store, host) = store().await;
        let admin = Context::new(host.namespace(), "admin", Role::Admin).unwrap();
        let (snapshot, application) = inputs("rollback", true);
        let id = tool_only_diagnostic_id(host.namespace(), &snapshot.run_id).unwrap();
        {
            let mut session = store.session().await.unwrap();
            put_inputs(&mut session, &host, &snapshot, &application).await;
            record_tool_only_diagnostic_in_session(&mut session, &host, &snapshot, &application)
                .await
                .unwrap();
            assert!(
                load_tool_only_diagnostic_in_session(&mut session, &host, &id, &snapshot.run_id)
                    .await
                    .unwrap()
                    .is_some()
            );
            // The application's transaction fails before commit.
        }
        let mut session = store.session().await.unwrap();
        for (kind, key) in [
            (ARTIFACT_KIND, id.as_str()),
            (ARTIFACT_KIND, snapshot.id.as_str()),
            (RECEIPT_KIND, application.id.as_str()),
        ] {
            assert!(
                session
                    .get::<Value>(&host, kind, key)
                    .await
                    .unwrap()
                    .is_none()
            );
            assert!(
                session
                    .dependency_edges(&host, kind, key)
                    .await
                    .unwrap()
                    .is_empty()
            );
        }
        session.commit().await.unwrap();
        assert_eq!(store.verify_audit(&admin).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn tool_only_diagnostic_replay_is_single_and_conflict_is_atomic() {
        let (_dir, store, host) = store().await;
        let admin = Context::new(host.namespace(), "admin", Role::Admin).unwrap();
        let (snapshot, application) = inputs("replay", true);
        let id = tool_only_diagnostic_id(host.namespace(), &snapshot.run_id).unwrap();
        let mut session = store.session().await.unwrap();
        put_inputs(&mut session, &host, &snapshot, &application).await;
        record_tool_only_diagnostic_in_session(&mut session, &host, &snapshot, &application)
            .await
            .unwrap();
        let original: Value = session.need(&host, ARTIFACT_KIND, &id).await.unwrap();
        session.commit().await.unwrap();
        let audit_count = store.verify_audit(&admin).await.unwrap();
        let mut session = store.session().await.unwrap();
        record_tool_only_diagnostic_in_session(&mut session, &host, &snapshot, &application)
            .await
            .unwrap();
        assert_eq!(
            session
                .dependency_edges(&host, ARTIFACT_KIND, &id)
                .await
                .unwrap()
                .len(),
            2
        );
        let values: Vec<Value> = session.list(&host, ARTIFACT_KIND).await.unwrap();
        assert_eq!(
            values
                .iter()
                .filter(|value| value["schema_version"] == TOOL_ONLY_DIAGNOSTIC_SCHEMA)
                .count(),
            1
        );
        session.commit().await.unwrap();
        assert_eq!(store.verify_audit(&admin).await.unwrap(), audit_count);
        let mut changed = application.clone();
        changed.id = "different-component-application".into();
        {
            let mut session = store.session().await.unwrap();
            session
                .put(&host, RECEIPT_KIND, &changed.id, host.actor(), &changed)
                .await
                .unwrap();
            crate::formal_authority::attest_content(
                &mut session,
                &host,
                RECEIPT_KIND,
                &changed.id,
                &changed,
            )
            .await
            .unwrap();
            assert!(
                matches!(record_tool_only_diagnostic_in_session(&mut session, &host, &snapshot, &changed).await,
                Err(Error::Conflict(reason)) if reason == "tool-only diagnostic id reused with different facts")
            );
        }
        let mut session = store.session().await.unwrap();
        assert!(
            session
                .get::<Value>(&host, RECEIPT_KIND, &changed.id)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(
            session
                .need::<Value>(&host, ARTIFACT_KIND, &id)
                .await
                .unwrap(),
            original
        );
        session.commit().await.unwrap();
        assert_eq!(store.verify_audit(&admin).await.unwrap(), audit_count);
    }

    #[tokio::test]
    async fn tool_only_diagnostic_is_not_full_environment_identity() {
        let (_dir, store, host) = store().await;
        let (snapshot, application) = inputs("identity", true);
        let mut session = store.session().await.unwrap();
        put_inputs(&mut session, &host, &snapshot, &application).await;
        record_tool_only_diagnostic_in_session(&mut session, &host, &snapshot, &application)
            .await
            .unwrap();
        let id = tool_only_diagnostic_id(host.namespace(), &snapshot.run_id).unwrap();
        let body: Value = session.need(&host, ARTIFACT_KIND, &id).await.unwrap();
        assert_eq!(body.as_object().unwrap().len(), 14);
        assert!(serde_json::from_value::<LoadedEnvironment>(body.clone()).is_err());
        assert!(body.get("identity_digest").is_none());
        assert!(body.get("instructions").is_none());
        assert_eq!(
            body["snapshot_digest"],
            crate::formal_authority::content_digest(
                &session
                    .need::<Value>(&host, ARTIFACT_KIND, &snapshot.id)
                    .await
                    .unwrap()
            )
            .unwrap()
        );
        assert_eq!(
            body["application_digest"],
            crate::formal_authority::content_digest(&application).unwrap()
        );
        session.commit().await.unwrap();
    }

    #[tokio::test]
    async fn tool_only_diagnostic_rejects_forged_cross_namespace_and_cross_run_refs() {
        let (_dir, store, host) = store().await;
        let (snapshot, application) = inputs("scope", true);
        let id = tool_only_diagnostic_id(host.namespace(), &snapshot.run_id).unwrap();
        let mut session = store.session().await.unwrap();
        put_inputs(&mut session, &host, &snapshot, &application).await;
        record_tool_only_diagnostic_in_session(&mut session, &host, &snapshot, &application)
            .await
            .unwrap();
        let original: Value = session.need(&host, ARTIFACT_KIND, &id).await.unwrap();
        assert!(
            load_tool_only_diagnostic_in_session(&mut session, &host, &id, "another-run")
                .await
                .is_err()
        );
        let other = Context::new("other-ns", "host", Role::Host).unwrap();
        assert!(
            load_tool_only_diagnostic_in_session(&mut session, &other, &id, "scope")
                .await
                .unwrap()
                .is_none()
        );
        session.commit().await.unwrap();
        for (key, value) in [
            ("namespace", json!("other-ns")),
            ("run_id", json!("another-run")),
            ("snapshot_digest", json!(hash(b"forged digest"))),
            ("extra", json!("not allowed")),
        ] {
            let mut session = store.session().await.unwrap();
            let mut forged = original.clone();
            forged[key] = value;
            session
                .put(&host, ARTIFACT_KIND, &id, host.actor(), &forged)
                .await
                .unwrap();
            assert!(
                load_tool_only_diagnostic_in_session(&mut session, &host, &id, "scope")
                    .await
                    .is_err(),
                "{key}"
            );
            // Roll back the mutation instead of rewriting accepted original evidence.
        }
        let mut session = store.session().await.unwrap();
        session
            .put(
                &host,
                ARTIFACT_KIND,
                "forged-prefix",
                host.actor(),
                &json!({"id":"forged-prefix","failure_kind":"host_capability_tool_only"}),
            )
            .await
            .unwrap();
        assert!(
            load_tool_only_diagnostic_in_session(&mut session, &host, "forged-prefix", "scope")
                .await
                .unwrap()
                .is_none()
        );
        session
            .put(
                &host,
                ARTIFACT_KIND,
                &snapshot.id,
                host.actor(),
                &json!({"schema_version":"rsia.redacted.v1"}),
            )
            .await
            .unwrap();
        assert!(
            load_tool_only_diagnostic_in_session(&mut session, &host, &id, "scope")
                .await
                .is_err()
        );
    }
}
