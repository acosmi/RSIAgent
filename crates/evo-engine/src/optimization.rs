//! Development-only optimizer orchestration ports and deterministic selection.

use async_trait::async_trait;
use evo_core::contract::{HostCapabilities, ImproverPatch, Profile, ResolvedBundle, SkillSnapshot};
use evo_core::evidence::Purpose;
use evo_core::optimization::{
    EditSuggestion, MAX_FINAL_EDITS, MAX_SUGGESTIONS, ModelInputPart, ModelInputRole, ModelRequest,
    ModelRequestContext, ModelStage, OptimizationTrace, ReflectionBatch, ReflectionBatchKind,
    TrustedSourceBinding, build_reflection_batches, merge_suggestions, validate_suggestion_pool,
};
use evo_core::skill_edit::{
    CompiledSkillEdit, ProtectedTextRange, SkillEditBatch, TrustedEditContext,
};
use evo_core::{Context, Error, Result, Role, Strategy, fingerprint, identifier};
use evo_storage::lifecycle::{RevokeTombstone, redacted_object_body};
use evo_storage::{Session, Store};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;

use crate::compiler::compile_skill_edits;
use crate::model::{
    DevelopmentControlSelector, ModelExecutionReceipt, ModelPort, ModelRejectionKind, ModelResponse,
};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DevelopmentExecutionProvenance {
    Fixture,
    /// Reserved for a future sandboxed runner; nothing issues it today.
    IsolatedRunner,
    /// Registered pure-function adapters executed in-process by the fixed
    /// trusted runner (`crate::development`). Not isolated, not a sandbox.
    RegisteredPureFunction,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DevelopmentTask {
    pub id: String,
    pub parent_family: String,
    pub input_digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DevelopmentManifest {
    pub id: String,
    pub tasks: Vec<DevelopmentTask>,
    pub digest: String,
}

impl DevelopmentManifest {
    pub fn build(id: impl Into<String>, tasks: Vec<DevelopmentTask>) -> Result<Self> {
        let id = id.into();
        identifier(&id)?;
        if tasks.is_empty() {
            return Err(Error::Invalid("development manifest is empty".into()));
        }
        let mut ids = BTreeSet::new();
        for task in &tasks {
            identifier(&task.id)?;
            identifier(&task.parent_family)?;
            validate_digest(&task.input_digest, "development task input digest")?;
            if !ids.insert(task.id.as_str()) {
                return Err(Error::Conflict("duplicate development task".into()));
            }
        }
        let digest = fingerprint(&(id.as_str(), tasks.as_slice()))?;
        Ok(Self { id, tasks, digest })
    }

    pub fn validate(&self) -> Result<()> {
        let rebuilt = Self::build(self.id.clone(), self.tasks.clone())?;
        if rebuilt.digest != self.digest {
            return Err(Error::Conflict(
                "development manifest digest mismatch".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DevelopmentRunRequest {
    pub request_id: String,
    pub namespace: String,
    pub purpose: Purpose,
    pub episode_id: String,
    pub step: u32,
    pub attempt: u32,
    pub manifest: DevelopmentManifest,
    pub parent_bundle_digest: String,
    pub candidate_bundle_digest: String,
    pub environment_digest: String,
    pub grader_digest: String,
    pub rules_digest: String,
    pub tools_digest: String,
    pub revoke_watermark: u64,
    pub idempotency_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairedTaskResult {
    pub task_id: String,
    pub parent_score_micros: u32,
    pub candidate_score_micros: u32,
    pub parent_passed: bool,
    pub candidate_passed: bool,
    pub parent_execution_id: String,
    pub candidate_execution_id: String,
    pub grader_receipt_digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DevelopmentRunReport {
    pub request_id: String,
    pub manifest_digest: String,
    pub parent_bundle_digest: String,
    pub candidate_bundle_digest: String,
    pub environment_digest: String,
    pub grader_digest: String,
    pub results: Vec<PairedTaskResult>,
    pub execution_receipt_id: String,
    pub usage_record_ids: Vec<String>,
    pub provenance: DevelopmentExecutionProvenance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DevelopmentSelectionDecision {
    AcceptCandidate,
    KeepIncumbent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DevelopmentSelection {
    pub request_id: String,
    pub manifest_digest: String,
    pub parent_bundle_digest: String,
    pub candidate_bundle_digest: String,
    pub decision: DevelopmentSelectionDecision,
    pub parent_total_micros: u64,
    pub candidate_total_micros: u64,
    pub reason: String,
}

pub fn select_development(
    request: &DevelopmentRunRequest,
    report: &DevelopmentRunReport,
) -> Result<DevelopmentSelection> {
    select_development_detailed(request, report).map(|(selection, _)| selection)
}

/// [`select_development`], and whether the candidate kept every task the incumbent
/// passed. The step needs the second to tell the two ways a selection keeps the
/// incumbent apart without reading the sentence of the selection.
fn select_development_detailed(
    request: &DevelopmentRunRequest,
    report: &DevelopmentRunReport,
) -> Result<(DevelopmentSelection, bool)> {
    validate_development_binding(request, report)?;
    let result_by_id: BTreeMap<&str, &PairedTaskResult> = report
        .results
        .iter()
        .map(|result| (result.task_id.as_str(), result))
        .collect();
    if result_by_id.len() != request.manifest.tasks.len() {
        return Err(Error::Invalid(
            "development report task list is incomplete".into(),
        ));
    }
    let mut parent_total_micros = 0u64;
    let mut candidate_total_micros = 0u64;
    let mut preserves_passes = true;
    for task in &request.manifest.tasks {
        let result = result_by_id.get(task.id.as_str()).ok_or_else(|| {
            Error::Invalid("development report does not match the full manifest".into())
        })?;
        if result.parent_score_micros > 1_000_000 || result.candidate_score_micros > 1_000_000 {
            return Err(Error::Invalid(
                "development score micros must be within 0..=1000000".into(),
            ));
        }
        identifier(&result.parent_execution_id)?;
        identifier(&result.candidate_execution_id)?;
        validate_digest(&result.grader_receipt_digest, "grader receipt digest")?;
        parent_total_micros = parent_total_micros
            .checked_add(u64::from(result.parent_score_micros))
            .ok_or_else(|| Error::Invalid("parent development total overflow".into()))?;
        candidate_total_micros = candidate_total_micros
            .checked_add(u64::from(result.candidate_score_micros))
            .ok_or_else(|| Error::Invalid("candidate development total overflow".into()))?;
        preserves_passes &= !result.parent_passed || result.candidate_passed;
    }
    let improved = candidate_total_micros > parent_total_micros && preserves_passes;
    Ok((
        DevelopmentSelection {
            request_id: request.request_id.clone(),
            manifest_digest: request.manifest.digest.clone(),
            parent_bundle_digest: request.parent_bundle_digest.clone(),
            candidate_bundle_digest: request.candidate_bundle_digest.clone(),
            decision: if improved {
                DevelopmentSelectionDecision::AcceptCandidate
            } else {
                DevelopmentSelectionDecision::KeepIncumbent
            },
            parent_total_micros,
            candidate_total_micros,
            reason: if improved {
                "strictly improved the same full development manifest and preserved passes".into()
            } else {
                "candidate did not strictly improve while preserving all incumbent passes".into()
            },
        },
        preserves_passes,
    ))
}

fn validate_development_binding(
    request: &DevelopmentRunRequest,
    report: &DevelopmentRunReport,
) -> Result<()> {
    validate_development_request(request)?;
    if request.purpose != Purpose::Development {
        return Err(Error::Forbidden);
    }
    for value in [
        &request.request_id,
        &request.namespace,
        &request.episode_id,
        &request.idempotency_key,
        &report.execution_receipt_id,
    ] {
        identifier(value)?;
    }
    for (value, name) in [
        (&request.parent_bundle_digest, "parent bundle digest"),
        (&request.candidate_bundle_digest, "candidate bundle digest"),
        (&request.environment_digest, "environment digest"),
        (&request.grader_digest, "grader digest"),
        (&request.rules_digest, "rules digest"),
        (&request.tools_digest, "tools digest"),
    ] {
        validate_digest(value, name)?;
    }
    if request.request_id != report.request_id
        || request.manifest.digest != report.manifest_digest
        || request.parent_bundle_digest != report.parent_bundle_digest
        || request.candidate_bundle_digest != report.candidate_bundle_digest
        || request.environment_digest != report.environment_digest
        || request.grader_digest != report.grader_digest
    {
        return Err(Error::Conflict(
            "development report binding mismatch".into(),
        ));
    }
    let expected_order: Vec<&str> = request
        .manifest
        .tasks
        .iter()
        .map(|task| task.id.as_str())
        .collect();
    let observed_order: Vec<&str> = report
        .results
        .iter()
        .map(|result| result.task_id.as_str())
        .collect();
    if observed_order != expected_order {
        return Err(Error::Conflict(
            "development report task order differs from frozen manifest".into(),
        ));
    }
    for usage in &report.usage_record_ids {
        identifier(usage)?;
    }
    Ok(())
}

pub(crate) fn validate_development_request(request: &DevelopmentRunRequest) -> Result<()> {
    if request.purpose != Purpose::Development {
        return Err(Error::Forbidden);
    }
    request.manifest.validate()?;
    for value in [
        &request.request_id,
        &request.namespace,
        &request.episode_id,
        &request.idempotency_key,
    ] {
        identifier(value)?;
    }
    for (value, name) in [
        (&request.parent_bundle_digest, "parent bundle digest"),
        (&request.candidate_bundle_digest, "candidate bundle digest"),
        (&request.environment_digest, "environment digest"),
        (&request.grader_digest, "grader digest"),
        (&request.rules_digest, "rules digest"),
        (&request.tools_digest, "tools digest"),
    ] {
        validate_digest(value, name)?;
    }
    Ok(())
}

#[async_trait]
pub trait DevRunner: Send + Sync {
    async fn run(&self, request: DevelopmentRunRequest) -> Result<DevelopmentRunReport>;
    /// The actual persisted control this runner will use. The default is
    /// Unknown: a model call is then never treated as planned by name, root or
    /// stage, and a bound root refuses it as unattributed.
    fn development_control_selector(&self) -> Option<DevelopmentControlSelector> {
        None
    }
}

#[derive(Debug, Clone, Serialize)]
pub enum SuggestionOutcome {
    NoChange {
        response_id: String,
        output: String,
        output_digest: String,
        receipt: ModelExecutionReceipt,
    },
    Suggestions {
        items: Vec<EditSuggestion>,
        response_id: String,
        output: String,
        output_digest: String,
        receipt: ModelExecutionReceipt,
    },
    /// The provider rejected the request. Only the typed kind of the rejection is kept:
    /// the words that came with it are the provider's, not the engine's.
    Rejected {
        kind: ModelRejectionKind,
        dependency_ids: Vec<String>,
    },
    Uncertain {
        dependency_ids: Vec<String>,
    },
}

pub async fn request_suggestions(
    port: Option<&dyn ModelPort>,
    request: ModelRequest,
    batches: &[ReflectionBatch],
) -> Result<SuggestionOutcome> {
    suggestion_outcome(port, request, batches)
        .await?
        // The text of the parser's error is not kept: it echoes the answer.
        .ok_or_else(|| {
            Error::Invalid("optimizer suggestions are not a valid suggestion list".into())
        })
}

/// [`request_suggestions`], with the one verdict that is no outcome and no error: `None`
/// when the answer is complete and is not a suggestion list (it does not parse as one,
/// or it holds more suggestions than the request allowed). The step records that exit
/// as a class of its own, and writes no fact for it, as it never did.
async fn suggestion_outcome(
    port: Option<&dyn ModelPort>,
    request: ModelRequest,
    batches: &[ReflectionBatch],
) -> Result<Option<SuggestionOutcome>> {
    request.validate()?;
    validate_model_source_scope(&request, batches)?;
    let port = port.ok_or(Error::NotFound)?;
    let response = port.dispatch(request.clone()).await?;
    response.validate_against(&request)?;
    let (response_id, output, output_digest, execution_receipt) = match response {
        ModelResponse::Completed {
            response_id,
            output,
            output_digest,
            execution_receipt,
            ..
        } => (response_id, output, output_digest, execution_receipt),
        ModelResponse::Rejected { kind, dispatch, .. } => {
            let dependency_ids = match dispatch {
                crate::model::RejectedDispatch::NotDispatched => vec![],
                crate::model::RejectedDispatch::Dispatched { receipt } => vec![
                    receipt.call_id,
                    receipt.dispatch_id,
                    receipt.root_budget_id,
                    receipt.provider_request_id,
                    receipt.usage_record_id,
                ],
            };
            return Ok(Some(SuggestionOutcome::Rejected {
                kind,
                dependency_ids,
            }));
        }
        ModelResponse::Uncertain {
            dispatch_id,
            root_budget_id,
            provider_request_id,
            usage_record_id,
            ..
        } => {
            let mut dependency_ids = vec![dispatch_id, root_budget_id];
            dependency_ids.extend(provider_request_id);
            dependency_ids.extend(usage_record_id);
            return Ok(Some(SuggestionOutcome::Uncertain { dependency_ids }));
        }
    };
    let Ok(suggestions) = serde_json::from_str::<Vec<EditSuggestion>>(&output) else {
        return Ok(None);
    };
    if suggestions.is_empty() {
        return Ok(Some(SuggestionOutcome::NoChange {
            response_id,
            output,
            output_digest,
            receipt: execution_receipt,
        }));
    }
    if suggestions.len() > request.max_suggestions || suggestions.len() > MAX_SUGGESTIONS {
        return Ok(None);
    }
    validate_suggestion_pool(batches, &suggestions)?;
    Ok(Some(SuggestionOutcome::Suggestions {
        items: suggestions,
        response_id,
        output,
        output_digest,
        receipt: execution_receipt,
    }))
}

fn validate_model_source_scope(request: &ModelRequest, batches: &[ReflectionBatch]) -> Result<()> {
    if batches.is_empty() {
        return Err(Error::Invalid(
            "model request has no reflection batch".into(),
        ));
    }
    let request_sources: BTreeSet<_> = request.source_closure.iter().cloned().collect();
    let batch_sources: BTreeSet<_> = batches
        .iter()
        .flat_map(|batch| batch.source_closure.iter().cloned())
        .collect();
    if request_sources != batch_sources {
        return Err(Error::Conflict(
            "model request source closure differs from reflection batches".into(),
        ));
    }
    Ok(())
}

pub async fn run_development(
    runner: Option<&dyn DevRunner>,
    request: DevelopmentRunRequest,
) -> Result<DevelopmentSelection> {
    validate_development_request(&request)?;
    let runner = runner.ok_or(Error::NotFound)?;
    let report = runner.run(request.clone()).await?;
    select_development(&request, &report)
}

pub const OPTIMIZATION_STAGE_FACT_SCHEMA: &str = "rsia.optimization.stage_fact.v1";
pub const OPTIMIZATION_STAGE_FACT_SCHEMA_V2: &str = "rsia.optimization.stage_fact.v2";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageFactKind {
    RequestPrepared,
    ResponseObserved,
    EditCompiled,
    DevelopmentRequestPrepared,
    DevelopmentObserved,
    TerminalNoChange,
    TerminalRejected,
    TerminalCandidate,
    StepPrepared,
    StepCompleted,
    DispatchPrepared,
    DispatchObserved,
    TerminalUncertain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptimizationJournalStage {
    ReflectFailure,
    ReflectSuccess,
    Merge,
    Rank,
    EditCompile,
    Development,
    /// The model-call facts of a consolidation step (`ModelStage::Consolidate`).
    /// The step's own `StepPrepared`/`StepCompleted` facts stay under `Merge`.
    Consolidate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageFact {
    pub schema_version: String,
    pub artifact_id: String,
    pub namespace: String,
    pub episode_id: String,
    pub step: u32,
    pub attempt: u32,
    pub stage: OptimizationJournalStage,
    pub kind: StageFactKind,
    pub request_id: String,
    pub input_digest: String,
    pub output_digest: Option<String>,
    pub dependencies: Vec<StageDependency>,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageDependency {
    pub kind: String,
    pub id: String,
}

fn dependency(kind: &str, id: String) -> StageDependency {
    StageDependency {
        kind: kind.into(),
        id,
    }
}

impl StageFact {
    pub fn seal(mut self) -> Result<Self> {
        self.artifact_id = canonical_stage_artifact_id(&self)?;
        self.output_digest = Some(fingerprint(&self.payload)?);
        self.validate()?;
        Ok(self)
    }
    pub fn validate(&self) -> Result<()> {
        if !matches!(
            self.schema_version.as_str(),
            OPTIMIZATION_STAGE_FACT_SCHEMA | OPTIMIZATION_STAGE_FACT_SCHEMA_V2
        ) {
            return Err(Error::Invalid(
                "unsupported optimization stage fact schema".into(),
            ));
        }
        if self.schema_version == OPTIMIZATION_STAGE_FACT_SCHEMA_V2 {
            let scope: OptimizationJobScopeV2 =
                serde_json::from_value(self.payload["job_scope"].clone())
                    .map_err(|_| Error::Forbidden)?;
            if scope.groups.is_empty()
                || self.kind != StageFactKind::StepPrepared
                || !scope.groups.iter().any(|g| {
                    g.request_id == self.request_id
                        && g.episode_id == self.episode_id
                        && g.step == self.step
                        && g.attempt == self.attempt
                        && g.input_digest == self.input_digest
                })
            {
                return Err(Error::Forbidden);
            }
        }
        for value in [
            &self.artifact_id,
            &self.namespace,
            &self.episode_id,
            &self.request_id,
        ] {
            identifier(value)?;
        }
        validate_digest(&self.input_digest, "stage input digest")?;
        if let Some(output) = &self.output_digest {
            validate_digest(output, "stage output digest")?;
        }
        for dependency in &self.dependencies {
            identifier(&dependency.kind)?;
            identifier(&dependency.id)?;
        }
        if self.output_digest.as_deref() != Some(fingerprint(&self.payload)?.as_str()) {
            return Err(Error::Conflict("stage payload digest mismatch".into()));
        }
        if self.payload.is_null() {
            return Err(Error::Invalid(
                "stage fact requires its typed payload".into(),
            ));
        }
        if self.artifact_id != canonical_stage_artifact_id(self)? {
            return Err(Error::Conflict("non-canonical stage artifact id".into()));
        }
        Ok(())
    }
}

pub(crate) fn canonical_stage_artifact_id(fact: &StageFact) -> Result<String> {
    if fact.schema_version == OPTIMIZATION_STAGE_FACT_SCHEMA_V2
        && fact.kind == StageFactKind::StepPrepared
    {
        return Ok(format!(
            "optstage-{}",
            fingerprint(&(
                OPTIMIZATION_STAGE_FACT_SCHEMA_V2,
                &fact.namespace,
                &fact.episode_id,
                fact.step,
                fact.attempt,
                fact.stage,
                fact.kind,
                &fact.request_id
            ))?
        ));
    }
    Ok(format!(
        "optstage-{}",
        fingerprint(&(
            &fact.namespace,
            &fact.episode_id,
            fact.step,
            fact.attempt,
            fact.stage,
            fact.kind,
            &fact.request_id,
        ))?
    ))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct OptimizationGroupScopeV2 {
    group_id: String,
    episode_id: String,
    request_id: String,
    step: u32,
    attempt: u32,
    input_digest: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct OptimizationJobScopeV2 {
    job_id: String,
    groups: Vec<OptimizationGroupScopeV2>,
}
struct OptimizationJobMember {
    fact: StageFact,
    inputs: crate::model::CurrentCompilerInputUse,
    selection: evo_core::evidence::SourceSelection,
    evidence: evo_core::evidence::EvidenceSet,
    bindings: Vec<TrustedSourceBinding>,
    traces: Vec<OptimizationTrace>,
}
/// Constructed only from the real direct/group requests inside this module.
/// It has no deserializer or public fields through which a caller can tag work.
pub struct OptimizationJobIntent {
    scope: OptimizationJobScopeV2,
    members: Vec<OptimizationJobMember>,
    entry: OptimizationJobEntry,
}
impl OptimizationJobIntent {
    /// Read-only claims let journal wrappers keep their existing observation
    /// and failure boundaries without constructing or replacing the intent.
    pub fn members(
        &self,
    ) -> impl Iterator<Item = (&StageFact, &crate::model::CurrentCompilerInputUse)> {
        self.members
            .iter()
            .map(|member| (&member.fact, &member.inputs))
    }
}
enum OptimizationJobEntry {
    Direct,
    Groups,
}

fn optimization_job_member(
    group_id: &str,
    request: &OptimizationStepRequest<'_>,
    inputs: crate::model::CurrentCompilerInputUse,
) -> Result<(OptimizationGroupScopeV2, OptimizationJobMember)> {
    let context = &request.model_context;
    let input_digest = optimization_bound_request_digest(request, &inputs)?;
    let group = OptimizationGroupScopeV2 {
        group_id: group_id.into(),
        episode_id: context.episode_id.clone(),
        request_id: context.request_id.clone(),
        step: context.step,
        attempt: context.attempt,
        input_digest: input_digest.clone(),
    };
    let mut input = optimization_request_input(request);
    input["compiler_request"] =
        serde_json::to_value(&inputs.request).map_err(|_| Error::Internal)?;
    input["compiler_binding"] =
        serde_json::to_value(&inputs.binding).map_err(|_| Error::Internal)?;
    let mut fact = recovery_fact(
        context,
        OptimizationJournalStage::Merge,
        StageFactKind::StepPrepared,
        context.request_id.clone(),
        input_digest,
        input,
    )?;
    fact.schema_version = OPTIMIZATION_STAGE_FACT_SCHEMA_V2.into();
    fact.dependencies.extend(
        request
            .source_selection
            .run_ids
            .iter()
            .map(|id| dependency("run", id.clone())),
    );
    fact.dependencies.push(dependency(
        "revoke_watermark",
        context.revoke_watermark.to_string(),
    ));
    fact.dependencies.push(dependency(
        "artifact",
        format!("optgrant-{}", fingerprint(request.source_selection)?),
    ));
    Ok((
        group,
        OptimizationJobMember {
            fact,
            inputs,
            selection: request.source_selection.clone(),
            evidence: request.evidence.clone(),
            bindings: request.source_bindings.to_vec(),
            traces: request.traces.clone(),
        },
    ))
}
fn seal_job_intent(
    job_id: String,
    entry: OptimizationJobEntry,
    mut members: Vec<(OptimizationGroupScopeV2, OptimizationJobMember)>,
) -> Result<OptimizationJobIntent> {
    let namespace = members[0].1.fact.namespace.clone();
    let groups: Vec<_> = members.iter().map(|(group, _)| group.clone()).collect();
    // The server id binds the whole member list: a caller label reused with
    // other members names another job and can never adopt this one's claims.
    let scope = OptimizationJobScopeV2 {
        job_id: format!(
            "optjob-{}",
            fingerprint(&("rsia.optimization.job.v2", &namespace, job_id, &groups))?
        ),
        groups,
    };
    for (_, member) in &mut members {
        member.fact.payload["job_scope"] =
            serde_json::to_value(&scope).map_err(|_| Error::Internal)?;
        member.fact = member.fact.clone().seal()?;
    }
    Ok(OptimizationJobIntent {
        scope,
        members: members.into_iter().map(|(_, member)| member).collect(),
        entry,
    })
}
pub(crate) async fn prepare_group_job(
    journal: &dyn OptimizationJournal,
    job_id: &str,
    groups: &[(String, &OptimizationStepRequest<'_>)],
) -> Result<()> {
    let mut members = Vec::with_capacity(groups.len());
    for (group_id, request) in groups {
        let member: Result<_> = async {
            let resolved = journal
                .current_compiler_inputs(&request.compiler_input_request())
                .await?;
            let inputs = crate::model::CurrentCompilerInputUse::new(
                request.compiler_input_request(),
                resolved.binding().clone(),
            );
            optimization_job_member(group_id, request, inputs)
        }
        .await;
        match member {
            Ok(member) => members.push(member),
            Err(Error::ClockRegressed) => return Err(Error::ClockRegressed),
            // Same rule as the claim: the group's own step reports its error.
            Err(_) => {}
        }
    }
    if members.is_empty() {
        return Ok(());
    }
    journal
        .claim_optimization_job(seal_job_intent(
            job_id.into(),
            OptimizationJobEntry::Groups,
            members,
        )?)
        .await?;
    Ok(())
}

/// Canonical id of the `DevelopmentRequestPrepared` fact that pairs with a
/// `DevelopmentObserved` fact. E03 stores the two as one Development stage, so
/// namespace, episode, step, attempt and request id are shared and only the kind
/// differs. A consumer handed just the observation (E13's cycle close) names the
/// request half to the observation gate from this, never from the caller.
pub(crate) fn development_request_fact_id(observed: &StageFact) -> Result<String> {
    if observed.stage != OptimizationJournalStage::Development
        || observed.kind != StageFactKind::DevelopmentObserved
    {
        return Err(Error::Invalid(
            "a development request pairs with a DevelopmentObserved fact".into(),
        ));
    }
    canonical_stage_artifact_id(&StageFact {
        kind: StageFactKind::DevelopmentRequestPrepared,
        ..observed.clone()
    })
}

/// Canonical ids `(request_fact_id, observed_fact_id)` of the
/// `DevelopmentRequestPrepared` / `DevelopmentObserved` pair that
/// `run_optimization_step` journals for the development stage of `context` and
/// `development_request` (the request as the caller built it, before the step
/// rewrites its identity). A consumer that holds only the step's request, such as
/// the exploration coordinator, names the two facts to the E03 observation gate
/// from this, never from the runner's report.
///
/// It mirrors, without sharing code with it, the request-id rewrite in
/// `run_optimization_step_inner` (`optdev-` and a fingerprint of the scope, the
/// step's request id and the caller's development request id) and the canonical id
/// of `StageFact`. If the step ever derives either differently, the gate finds no
/// fact and refuses the evidence: it fails closed, and the trusted-path tests of
/// the coordinator fail with it.
pub(crate) fn development_stage_fact_ids(
    context: &ModelRequestContext,
    development_request: &DevelopmentRunRequest,
) -> Result<(String, String)> {
    let request_id = format!(
        "optdev-{}",
        fingerprint(&(
            &context.namespace,
            &context.episode_id,
            context.step,
            context.attempt,
            &context.request_id,
            &development_request.request_id
        ))?
    );
    let observed = StageFact {
        schema_version: OPTIMIZATION_STAGE_FACT_SCHEMA.into(),
        artifact_id: String::new(),
        namespace: context.namespace.clone(),
        episode_id: context.episode_id.clone(),
        step: context.step,
        attempt: context.attempt,
        stage: OptimizationJournalStage::Development,
        kind: StageFactKind::DevelopmentObserved,
        request_id,
        input_digest: String::new(),
        output_digest: None,
        dependencies: vec![],
        payload: serde_json::Value::Null,
    };
    Ok((
        development_request_fact_id(&observed)?,
        canonical_stage_artifact_id(&observed)?,
    ))
}

#[async_trait]
pub trait OptimizationJournal: Send + Sync {
    /// Required capability: every implementation resolves actual immutable
    /// inputs. Wrappers must forward; there is no default successful answer.
    async fn compiler_inputs(
        &self,
        request: &crate::formal_authority::CompilerInputRequest,
    ) -> Result<crate::formal_authority::VerifiedCompilerInputs>;
    async fn current_compiler_inputs(
        &self,
        _request: &crate::formal_authority::CompilerInputRequest,
    ) -> Result<crate::formal_authority::CurrentVerifiedCompilerInputs> {
        Err(Error::Forbidden)
    }
    /// The first claim receives only a server-built closed intent. Wrappers
    /// must forward it; legacy fact data cannot stand in for this capability.
    async fn claim_optimization_job(
        &self,
        _intent: OptimizationJobIntent,
    ) -> Result<Vec<StageFact>> {
        Err(Error::Forbidden)
    }
    /// Must commit one typed artifact and all dependency edges atomically.
    /// The implementation must return only after the transaction commits.
    async fn commit(&self, fact: StageFact) -> Result<()>;
    async fn lookup(&self, artifact_id: &str) -> Result<Option<StageFact>>;
    async fn claim(&self, fact: StageFact) -> Result<bool>;
    async fn claim_source_bound(
        &self,
        _fact: StageFact,
        _inputs: &crate::model::CurrentCompilerInputUse,
    ) -> Result<bool> {
        Err(Error::Forbidden)
    }
    async fn lookup_source_bound(
        &self,
        _id: &str,
        _inputs: &crate::model::CurrentCompilerInputUse,
    ) -> Result<Option<StageFact>> {
        Err(Error::Forbidden)
    }
    async fn commit_source_bound(
        &self,
        _fact: StageFact,
        _inputs: &crate::model::CurrentCompilerInputUse,
    ) -> Result<()> {
        Err(Error::Forbidden)
    }
    async fn claim_bound(
        &self,
        _fact: StageFact,
        _inputs: &crate::model::CompilerInputUse,
    ) -> Result<bool> {
        Err(Error::Forbidden)
    }
    async fn lookup_bound(
        &self,
        _id: &str,
        _inputs: &crate::model::CompilerInputUse,
    ) -> Result<Option<StageFact>> {
        Err(Error::Forbidden)
    }
    async fn commit_bound(
        &self,
        _fact: StageFact,
        _inputs: &crate::model::CompilerInputUse,
    ) -> Result<()> {
        Err(Error::Forbidden)
    }
    async fn verify_sources(
        &self,
        selection: &evo_core::evidence::SourceSelection,
        evidence: &evo_core::evidence::EvidenceSet,
        bindings: &[TrustedSourceBinding],
        traces: &[OptimizationTrace],
        watermark: u64,
    ) -> Result<()>;
    async fn check_live(&self, source_ids: &[String], watermark: u64) -> Result<()>;
}

#[derive(Clone)]
pub struct StoreOptimizationJournal {
    store: Store,
    context: Context,
    owner: String,
    management: Option<std::sync::Arc<crate::dispatch::ManagementOptimizationClaim>>,
}

pub use crate::development::VerifiedDevelopmentTaskOutcome;

/// A DevelopmentObserved report whose receipts, budget rows, scores, and
/// source closure were reloaded and verified. Never built from caller JSON.
#[derive(Debug, Clone)]
pub struct VerifiedDevelopmentObservationView {
    pub episode_id: String,
    pub step: u32,
    pub attempt: u32,
    pub request_id: String,
    pub manifest_digest: String,
    pub environment_digest: String,
    pub grader_digest: String,
    pub outcomes: Vec<VerifiedDevelopmentTaskOutcome>,
    /// What the runner contract behind the receipts declares about the candidate
    /// (§6.7.4): `None` for the frozen v1 contract, which declares nothing. The
    /// verified chain is Skill content evidence only when it is `ProjectionConsumed`.
    pub candidate_consumption: Option<crate::development::CandidateConsumption>,
}

/// Inspect response containing the observation and both actual per-task projections.
#[derive(Debug, Clone)]
pub struct VerifiedDevelopmentProjectionView {
    pub observation: VerifiedDevelopmentObservationView,
    pub projection_inputs:
        Vec<crate::development::projection::VerifiedConfigProjectionTaskInputView>,
}

/// E03 observation gate shared by E12 (`record_cycle`) and other consumers.
///
/// The two stage facts must form one Development stage; the report must pass
/// `select_development`; the fact's `execution`/`grader` dependencies must
/// equal the report's receipt ids (other dependency kinds such as `run`,
/// `revoke_watermark`, and `artifact` are added by the recovery journal and
/// are checked separately, not counted here); then every receipt is reloaded
/// as a typed envelope and verified against the Admin-registered control, its
/// persisted budget rows, server-recomputed scores, and the live source
/// closure. `report.provenance` is non-authoritative: Fixture is rejected
/// outright, and any other value grants nothing by itself.
pub(crate) async fn verified_development_observation_in_session(
    ctx: &Context,
    session: &mut Session,
    request_fact_id: &str,
    observed_fact_id: &str,
) -> Result<VerifiedDevelopmentObservationView> {
    Ok(
        verified_development_projection_in_session(ctx, session, request_fact_id, observed_fact_id)
            .await?
            .observation,
    )
}

/// V121.a / §6.7.4 Skill-content development evidence gate shared by `C_skillopt`,
/// `C_probe_compose`, and E07 consumers. Loads and verifies the complete
/// development observation chain and explicitly rejects any `IdentityOnly` or
/// undeclared (`None`) runner when referenced as Skill content evidence
/// (preserving the base identity/receipt/ledger/failure-closure proof on
/// `verified_development_observation_in_session`).
pub async fn verify_skill_content_development_evidence_in_session(
    ctx: &Context,
    session: &mut Session,
    request_fact_id: &str,
    observed_fact_id: &str,
) -> Result<VerifiedDevelopmentProjectionView> {
    let view =
        verified_development_projection_in_session(ctx, session, request_fact_id, observed_fact_id)
            .await?;
    if view.observation.candidate_consumption
        != Some(crate::development::CandidateConsumption::ProjectionConsumed)
    {
        return Err(Error::Forbidden);
    }
    if view.projection_inputs.len() != view.observation.outcomes.len() {
        return Err(Error::Conflict(
            "projection_consumed evidence is missing per-task actual request projections".into(),
        ));
    }
    Ok(view)
}

/// Store-level wrapper for [`verify_skill_content_development_evidence_in_session`]
/// (V121.a/b).
pub async fn verify_skill_content_development_evidence(
    ctx: &Context,
    store: &Store,
    request_fact_id: &str,
    observed_fact_id: &str,
) -> Result<VerifiedDevelopmentProjectionView> {
    let mut session = store.session().await?;
    let view = verify_skill_content_development_evidence_in_session(
        ctx,
        &mut session,
        request_fact_id,
        observed_fact_id,
    )
    .await?;
    session.commit().await?;
    Ok(view)
}

/// Store-level wrapper for [`verify_skill_content_development_evidence_in_session`]
/// that also binds a `DevelopmentSelection` against the verified `DevelopmentRunRequest`
/// and `DevelopmentRunReport` (V121.a/b, V122.d).
pub async fn verify_development_selection_for_skill_content(
    ctx: &Context,
    store: &Store,
    request_fact_id: &str,
    observed_fact_id: &str,
    selection: &DevelopmentSelection,
) -> Result<VerifiedDevelopmentProjectionView> {
    let mut session = store.session().await?;
    let view = verify_skill_content_development_evidence_in_session(
        ctx,
        &mut session,
        request_fact_id,
        observed_fact_id,
    )
    .await?;
    let request_fact = load_stage_fact(&mut session, ctx, request_fact_id).await?;
    let observed_fact = load_stage_fact(&mut session, ctx, observed_fact_id).await?;
    let request: DevelopmentRunRequest = serde_json::from_value(request_fact.payload)
        .map_err(|_| Error::Invalid("development request fact payload is invalid".into()))?;
    let report: DevelopmentRunReport = serde_json::from_value(observed_fact.payload)
        .map_err(|_| Error::Invalid("development report fact payload is invalid".into()))?;
    let recomputed = select_development(&request, &report)?;
    if recomputed.request_id != selection.request_id
        || recomputed.manifest_digest != selection.manifest_digest
        || recomputed.parent_bundle_digest != selection.parent_bundle_digest
        || recomputed.candidate_bundle_digest != selection.candidate_bundle_digest
        || recomputed.decision != selection.decision
        || recomputed.parent_total_micros != selection.parent_total_micros
        || recomputed.candidate_total_micros != selection.candidate_total_micros
    {
        return Err(Error::Conflict(
            "development selection differs from verified projection_consumed report".into(),
        ));
    }
    session.commit().await?;
    Ok(view)
}

async fn verified_development_projection_in_session(
    ctx: &Context,
    session: &mut Session,
    request_fact_id: &str,
    observed_fact_id: &str,
) -> Result<VerifiedDevelopmentProjectionView> {
    ctx.require(&[Role::Admin, Role::Worker])?;
    for id in [request_fact_id, observed_fact_id] {
        identifier(id)?;
    }
    let request_fact = load_stage_fact(session, ctx, request_fact_id).await?;
    let observed_fact = load_stage_fact(session, ctx, observed_fact_id).await?;
    request_fact.validate()?;
    observed_fact.validate()?;
    if request_fact.stage != OptimizationJournalStage::Development
        || request_fact.kind != StageFactKind::DevelopmentRequestPrepared
        || observed_fact.stage != OptimizationJournalStage::Development
        || observed_fact.kind != StageFactKind::DevelopmentObserved
        || request_fact.namespace != ctx.namespace()
        || observed_fact.namespace != ctx.namespace()
        || request_fact.episode_id != observed_fact.episode_id
        || request_fact.step != observed_fact.step
        || request_fact.attempt != observed_fact.attempt
    {
        return Err(Error::Conflict(
            "development request/observation facts do not form one stage".into(),
        ));
    }
    let request: DevelopmentRunRequest = serde_json::from_value(request_fact.payload.clone())
        .map_err(|_| Error::Invalid("development request fact payload is invalid".into()))?;
    let report: DevelopmentRunReport = serde_json::from_value(observed_fact.payload.clone())
        .map_err(|_| Error::Invalid("development report fact payload is invalid".into()))?;
    let _selection = select_development(&request, &report)?;
    if request_fact.request_id != request.request_id
        || observed_fact.request_id != request.request_id
        || request_fact.input_digest != request.manifest.digest
        || observed_fact.input_digest != request.manifest.digest
    {
        return Err(Error::Conflict(
            "development facts differ from request/report identity".into(),
        ));
    }
    let expected_dependencies = report
        .results
        .iter()
        .flat_map(|result| {
            [
                ("execution", result.parent_execution_id.as_str()),
                ("execution", result.candidate_execution_id.as_str()),
                ("grader", result.grader_receipt_digest.as_str()),
            ]
        })
        .collect::<std::collections::BTreeSet<_>>();
    let actual_dependencies = observed_fact
        .dependencies
        .iter()
        .filter(|dependency| matches!(dependency.kind.as_str(), "execution" | "grader"))
        .map(|dependency| (dependency.kind.as_str(), dependency.id.as_str()))
        .collect::<std::collections::BTreeSet<_>>();
    if actual_dependencies != expected_dependencies {
        return Err(Error::Conflict(
            "development observation dependency closure differs from report".into(),
        ));
    }
    if observed_fact.dependencies.iter().any(|dependency| {
        matches!(
            dependency.kind.as_str(),
            "formal" | "holdout" | "oracle" | "anchor" | "evaluation"
        )
    }) {
        return Err(Error::Forbidden);
    }
    // A self-declared fixture is honest and can never become cycle evidence.
    // Any other declared provenance is checked, not trusted: the receipts,
    // budget rows, scores, and sources are reloaded below.
    if report.provenance == DevelopmentExecutionProvenance::Fixture {
        return Err(Error::Forbidden);
    }
    // Keep the receipt verifier's state out of the shared gate's inline future.
    let (outcomes, candidate_consumption, projection_inputs) = Box::pin(
        crate::development::verify_observed_report_with_consumption_in_session(
            ctx,
            session,
            &observed_fact,
            &request,
            &report,
        ),
    )
    .await?;
    if outcomes.len() != report.results.len() {
        return Err(Error::Internal);
    }
    Ok(VerifiedDevelopmentProjectionView {
        observation: VerifiedDevelopmentObservationView {
            episode_id: observed_fact.episode_id,
            step: observed_fact.step,
            attempt: observed_fact.attempt,
            request_id: request.request_id,
            manifest_digest: request.manifest.digest,
            environment_digest: request.environment_digest,
            grader_digest: request.grader_digest,
            outcomes,
            candidate_consumption,
        },
        projection_inputs,
    })
}

/// A redacted or untyped artifact is a clean verdict, not a storage failure.
async fn load_stage_fact(session: &mut Session, ctx: &Context, id: &str) -> Result<StageFact> {
    let value: serde_json::Value = session.need(ctx, "artifact", id).await?;
    if value.get("schema_version").and_then(|value| value.as_str())
        != Some(OPTIMIZATION_STAGE_FACT_SCHEMA)
    {
        return Err(Error::Conflict(
            "development stage fact is redacted or untyped".into(),
        ));
    }
    serde_json::from_value(value)
        .map_err(|_| Error::Invalid("development stage fact is not a strict stage fact".into()))
}

/// The schema of the tombstone the revocation cleanup leaves in place of an object.
const REDACTED_SCHEMA: &str = "rsia.redacted.v1";

/// Reads the stored body of the stage fact `id`.
///
/// After a source revocation the cleanup replaces the body with an
/// `rsia.redacted.v1` tombstone, which is not a stage fact, and a fact written
/// after the revocation is stored as one (`StoreOptimizationJournal::commit_redacted`).
/// That is the expected state of a revoked step, not corruption, so the read names
/// it: a `Conflict` with a fixed message, the verdict the exploration, curriculum and
/// replay stores give a redacted record of theirs (`read_envelope`, `get_record`),
/// instead of a decode failure that would surface as `Internal`. The body is
/// inspected before it is decoded, so the expected state does not raise the storage
/// layer's "database operation failed" error log either. Any other body that does
/// not decode is corruption and stays `Internal`.
async fn read_stage_fact(
    session: &mut Session,
    context: &Context,
    id: &str,
) -> Result<Option<StageFact>> {
    let Some(body) = session
        .get::<serde_json::Value>(context, "artifact", id)
        .await?
    else {
        return Ok(None);
    };
    if body.get("schema_version").and_then(|value| value.as_str()) == Some(REDACTED_SCHEMA) {
        return Err(Error::Conflict(format!(
            "optimization stage fact {id} was redacted because its source was revoked"
        )));
    }
    match serde_json::from_value(body) {
        Ok(fact) => Ok(Some(fact)),
        Err(error) => {
            tracing::error!(%error, id, "stored optimization stage fact does not decode");
            Err(Error::Internal)
        }
    }
}

/// Public entry to the E03 observation gate for consumers that do not hold a
/// session (E13 and operators). Same rules as the in-session gate.
pub async fn verify_development_observation(
    store: &Store,
    ctx: &Context,
    request_fact_id: &str,
    observed_fact_id: &str,
) -> Result<VerifiedDevelopmentObservationView> {
    let mut session = store.session().await?;
    let view = verified_development_observation_in_session(
        ctx,
        &mut session,
        request_fact_id,
        observed_fact_id,
    )
    .await?;
    session.commit().await?;
    Ok(view)
}

/// Inspects both actual projections using the same single read/verification as E03.
pub async fn verify_development_projection_observation(
    store: &Store,
    ctx: &Context,
    request_fact_id: &str,
    observed_fact_id: &str,
) -> Result<VerifiedDevelopmentProjectionView> {
    let mut session = store.session().await?;
    let view = verified_development_projection_in_session(
        ctx,
        &mut session,
        request_fact_id,
        observed_fact_id,
    )
    .await?;
    session.commit().await?;
    Ok(view)
}

#[cfg(test)]
mod verified_development_tests {
    use super::*;
    use evo_core::hash;

    #[tokio::test]
    async fn fixture_development_facts_cannot_become_verified_cycle_evidence() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("verified-development.sqlite3"))
            .await
            .unwrap();
        let context = Context::new("n", "admin", Role::Admin).unwrap();
        let manifest = DevelopmentManifest::build(
            "manifest",
            vec![DevelopmentTask {
                id: "task".into(),
                parent_family: "family".into(),
                input_digest: hash(b"task"),
            }],
        )
        .unwrap();
        let request = DevelopmentRunRequest {
            request_id: "development-request".into(),
            namespace: "n".into(),
            purpose: Purpose::Development,
            episode_id: "episode".into(),
            step: 1,
            attempt: 1,
            manifest: manifest.clone(),
            parent_bundle_digest: hash(b"parent"),
            candidate_bundle_digest: hash(b"candidate"),
            environment_digest: hash(b"environment"),
            grader_digest: hash(b"grader"),
            rules_digest: hash(b"rules"),
            tools_digest: hash(b"tools"),
            revoke_watermark: 1,
            idempotency_key: "development-idempotency".into(),
        };
        let report = DevelopmentRunReport {
            request_id: request.request_id.clone(),
            manifest_digest: manifest.digest.clone(),
            parent_bundle_digest: request.parent_bundle_digest.clone(),
            candidate_bundle_digest: request.candidate_bundle_digest.clone(),
            environment_digest: request.environment_digest.clone(),
            grader_digest: request.grader_digest.clone(),
            results: vec![PairedTaskResult {
                task_id: "task".into(),
                parent_score_micros: 500_000,
                candidate_score_micros: 600_000,
                parent_passed: true,
                candidate_passed: true,
                parent_execution_id: "parent-execution".into(),
                candidate_execution_id: "candidate-execution".into(),
                grader_receipt_digest: hash(b"grade"),
            }],
            execution_receipt_id: "fixture-execution".into(),
            usage_record_ids: vec!["fixture-usage".into()],
            provenance: DevelopmentExecutionProvenance::Fixture,
        };
        let request_fact = StageFact {
            schema_version: OPTIMIZATION_STAGE_FACT_SCHEMA.into(),
            artifact_id: String::new(),
            namespace: "n".into(),
            episode_id: "episode".into(),
            step: 1,
            attempt: 1,
            stage: OptimizationJournalStage::Development,
            kind: StageFactKind::DevelopmentRequestPrepared,
            request_id: request.request_id.clone(),
            input_digest: manifest.digest.clone(),
            output_digest: None,
            dependencies: vec![],
            payload: serde_json::to_value(&request).unwrap(),
        }
        .seal()
        .unwrap();
        let observed_fact = StageFact {
            schema_version: OPTIMIZATION_STAGE_FACT_SCHEMA.into(),
            artifact_id: String::new(),
            namespace: "n".into(),
            episode_id: "episode".into(),
            step: 1,
            attempt: 1,
            stage: OptimizationJournalStage::Development,
            kind: StageFactKind::DevelopmentObserved,
            request_id: request.request_id.clone(),
            input_digest: manifest.digest,
            output_digest: None,
            dependencies: vec![
                StageDependency {
                    kind: "execution".into(),
                    id: "parent-execution".into(),
                },
                StageDependency {
                    kind: "execution".into(),
                    id: "candidate-execution".into(),
                },
                StageDependency {
                    kind: "grader".into(),
                    id: hash(b"grade"),
                },
            ],
            payload: serde_json::to_value(report).unwrap(),
        }
        .seal()
        .unwrap();
        let mut session = store.session().await.unwrap();
        for fact in [&request_fact, &observed_fact] {
            session
                .put(&context, "artifact", &fact.artifact_id, "admin", fact)
                .await
                .unwrap();
        }
        session.commit().await.unwrap();
        let mut session = store.session().await.unwrap();
        assert!(matches!(
            verified_development_observation_in_session(
                &context,
                &mut session,
                &request_fact.artifact_id,
                &observed_fact.artifact_id,
            )
            .await,
            Err(Error::Forbidden)
        ));
    }
}

impl StoreOptimizationJournal {
    /// One new first claim of a job, written with its Current material, content
    /// edges, cache entry and audit inside the claiming transaction.
    async fn persist_job_member(
        &self,
        session: &mut Session,
        member: &OptimizationJobMember,
    ) -> Result<()> {
        let fact = &member.fact;
        if let Some(claim) = &self.management {
            claim
                .record_prepared_stage(session, fact, &self.owner)
                .await?;
        }
        persist_fact_current_material(session, &self.context, fact, Some(&member.inputs)).await?;
        session
            .put(
                &self.context,
                "artifact",
                &fact.artifact_id,
                &self.owner,
                fact,
            )
            .await?;
        put_stage_content_edges(session, &self.context, fact).await?;
        session
            .cache(
                &self.context,
                "optimization.stage",
                &fact.artifact_id,
                fact,
                &fact.artifact_id,
                fact,
            )
            .await?;
        session
            .audit(&self.context, "optimization.stage.claim", &fact.artifact_id)
            .await
    }

    pub fn new(store: Store, context: Context, owner: impl Into<String>) -> Result<Self> {
        context.require(&[Role::Worker, Role::Admin])?;
        let owner = owner.into();
        identifier(&owner)?;
        Ok(Self {
            store,
            context,
            owner,
            management: None,
        })
    }

    pub(crate) fn for_management(
        mut self,
        claim: std::sync::Arc<crate::dispatch::ManagementOptimizationClaim>,
    ) -> Self {
        self.management = Some(claim);
        self
    }

    pub async fn reload(&self, artifact_id: &str) -> Result<StageFact> {
        self.lookup(artifact_id).await?.ok_or(Error::NotFound)
    }

    /// Stores `fact` as the `rsia.redacted.v1` object the revocation cleanup would
    /// have made of it (`redacted_object_body`, the one construction), and nothing
    /// of its payload. The dependency edges are kept, so the fact stays on the
    /// closure of the runs it depends on. The idempotency row is written for the
    /// same key and the same digest and is redacted at once: the same fact is
    /// refused if it is committed again (`cached` refuses a redacted subject), and
    /// no stored response holds its content. `session` is the transaction the
    /// decision was taken in.
    async fn commit_redacted(&self, mut session: Session, fact: &StageFact) -> Result<()> {
        if let Some(claim) = &self.management {
            claim
                .record_observed_stage(&mut session, fact, &self.owner)
                .await?;
        }
        let value = serde_json::to_value(fact).map_err(|_| Error::Internal)?;
        let body = serde_json::to_string(fact).map_err(|_| Error::Internal)?;
        let redacted = redacted_object_body("artifact", &fact.artifact_id, &value, &body);
        session
            .put(
                &self.context,
                "artifact",
                &fact.artifact_id,
                &self.owner,
                &redacted,
            )
            .await?;
        for dependency in &fact.dependencies {
            session
                .put_edge(
                    &self.context,
                    "artifact",
                    &fact.artifact_id,
                    &dependency.kind,
                    &dependency.id,
                )
                .await?;
        }
        session
            .cache(
                &self.context,
                "optimization.stage",
                &fact.artifact_id,
                fact,
                &fact.artifact_id,
                &serde_json::Value::Null,
            )
            .await?;
        session
            .redact_cache(&self.context, &fact.artifact_id)
            .await?;
        session
            .audit(
                &self.context,
                "optimization.stage.commit_redacted",
                &fact.artifact_id,
            )
            .await?;
        session.commit().await
    }
}

async fn prepare_fact_compiler_use(
    s: &mut Session,
    ctx: &Context,
    fact: &mut StageFact,
    inputs: &crate::model::CurrentCompilerInputUse,
) -> Result<()> {
    let id = inputs.artifact_id()?;
    if let Some(old) = s.get::<serde_json::Value>(ctx, "artifact", &id).await?
        && crate::formal_authority::content_digest(&old)?
            != crate::formal_authority::content_digest(inputs)?
    {
        return Err(Error::Conflict("compiler use was changed".into()));
    }
    fact.dependencies.push(dependency("artifact", id));
    fact.dependencies
        .sort_by(|a, b| (&a.kind, &a.id).cmp(&(&b.kind, &b.id)));
    fact.dependencies
        .dedup_by(|a, b| a.kind == b.kind && a.id == b.id);
    Ok(())
}
/// A follow-on fact inherits its actual persisted first claim; its context
/// and compiler use cannot substitute another declared member or request.
async fn match_registered_job_claim(
    s: &mut Session,
    ctx: &Context,
    fact: &StageFact,
    inputs: Option<&crate::model::CurrentCompilerInputUse>,
) -> Result<()> {
    for dependency in &fact.dependencies {
        if dependency.kind != "artifact" {
            continue;
        }
        let Some(row) = s.object_row(ctx, "artifact", &dependency.id).await? else {
            continue;
        };
        let value = evo_storage::lifecycle::parse_strict_json(&row.body)?;
        if value["schema_version"] != OPTIMIZATION_STAGE_FACT_SCHEMA_V2 {
            continue;
        }
        let claim: StageFact = serde_json::from_value(value).map_err(|_| Error::Forbidden)?;
        claim.validate()?;
        if claim.artifact_id != dependency.id
            || claim.namespace != ctx.namespace()
            || claim.episode_id != fact.episode_id
            || claim.step != fact.step
            || claim.attempt != fact.attempt
        {
            return Err(Error::Conflict(
                "optimization fact differs from its registered job member".into(),
            ));
        }
        if matches!(
            fact.kind,
            StageFactKind::StepCompleted
                | StageFactKind::TerminalNoChange
                | StageFactKind::TerminalRejected
                | StageFactKind::TerminalCandidate
                | StageFactKind::TerminalUncertain
        ) && fact.request_id != claim.request_id
        {
            return Err(Error::Conflict(
                "optimization fact request differs from its first claim".into(),
            ));
        }
        if let Some(inputs) = inputs
            && (claim.payload["compiler_request"]
                != serde_json::to_value(&inputs.request).map_err(|_| Error::Internal)?
                || claim.payload["compiler_binding"]
                    != serde_json::to_value(&inputs.binding).map_err(|_| Error::Internal)?)
        {
            return Err(Error::Conflict(
                "optimization fact compiler request differs from its first claim".into(),
            ));
        }
    }
    Ok(())
}

async fn persist_fact_current_material(
    s: &mut Session,
    ctx: &Context,
    fact: &StageFact,
    inputs: Option<&crate::model::CurrentCompilerInputUse>,
) -> Result<()> {
    if let Some(inputs) = inputs {
        let id = inputs.artifact_id()?;
        if s.get::<serde_json::Value>(ctx, "artifact", &id)
            .await?
            .is_none()
        {
            s.put(ctx, "artifact", &id, ctx.actor(), inputs).await?;
            for node in &inputs.binding.closure.nodes {
                s.put_edge(ctx, "artifact", &id, &node.kind, &node.id)
                    .await?;
            }
        }
    }
    if fact.kind == StageFactKind::EditCompiled {
        let request = serde_json::from_value(fact.payload["compiler_request"].clone())
            .map_err(|_| Error::Forbidden)?;
        let bundle =
            serde_json::from_value(fact.payload["bundle"].clone()).map_err(|_| Error::Internal)?;
        persist_authenticated_bundle_boxed(s, ctx, &request, &bundle).await?;
    }
    Ok(())
}
async fn verify_fact_compiler_use(
    s: &mut Session,
    ctx: &Context,
    fact: &StageFact,
    inputs: &crate::model::CurrentCompilerInputUse,
) -> Result<()> {
    let id = inputs.artifact_id()?;
    if !fact
        .dependencies
        .iter()
        .any(|d| d.kind == "artifact" && d.id == id)
    {
        return Err(Error::Conflict(
            "legacy unbound continuation; quarantine".into(),
        ));
    }
    let old: crate::model::CurrentCompilerInputUse = s.need(ctx, "artifact", &id).await?;
    if fingerprint(&old)? != fingerprint(inputs)? {
        return Err(Error::Conflict(
            "continuation compiler input mismatch".into(),
        ));
    }
    Ok(())
}
// Raw observations remain accounting/audit records. A bound continuation
// reloads the original request its observation is bound to, and a cached
// candidate terminal reloads its gate-verified development observation.
async fn verify_current_development_cache_in_session(
    session: &mut Session,
    ctx: &Context,
    fact: &StageFact,
) -> Result<()> {
    if fact.kind == StageFactKind::DispatchObserved
        && fact.stage == OptimizationJournalStage::Development
    {
        let report: DevelopmentRunReport =
            serde_json::from_value(fact.payload.clone()).map_err(|_| Error::Internal)?;
        // Honest fixture data retains its original downstream classification;
        // it does not become typed execution evidence by entering a cache.
        if report.provenance == DevelopmentExecutionProvenance::Fixture {
            return Ok(());
        }
        let prepared_id = canonical_stage_artifact_id(&StageFact {
            kind: StageFactKind::DispatchPrepared,
            ..fact.clone()
        })?;
        let prepared = load_stage_fact(session, ctx, &prepared_id).await?;
        prepared.validate()?;
        let request: DevelopmentRunRequest =
            serde_json::from_value(prepared.payload.clone()).map_err(|_| Error::Internal)?;
        validate_development_binding(&request, &report)?;
        if prepared.input_digest != fact.input_digest
            || fact.input_digest != fingerprint(&request)?
            || request.request_id != fact.request_id
        {
            return Err(Error::Conflict("development recovery input differs".into()));
        }
        // The report itself is verified by the shared E03 gate once the step
        // observes it, fresh or reused: a forged or legacy report keeps that
        // gate's rejection instead of failing here as a step error.
    } else if fact.kind == StageFactKind::StepCompleted {
        // A v1 step keeps its legacy prepared fact; a new step's is the v2 job member.
        let mut prepared = None;
        for schema in [
            OPTIMIZATION_STAGE_FACT_SCHEMA,
            OPTIMIZATION_STAGE_FACT_SCHEMA_V2,
        ] {
            let prepared_id = canonical_stage_artifact_id(&StageFact {
                schema_version: schema.into(),
                kind: StageFactKind::StepPrepared,
                ..fact.clone()
            })?;
            prepared = read_stage_fact(session, ctx, &prepared_id).await?;
            if prepared.is_some() {
                break;
            }
        }
        let Some(prepared) = prepared else {
            // A rejected grant can be terminal before a step was prepared.
            return if fact.payload["status"] == "candidate" {
                Err(Error::NotFound)
            } else {
                Ok(())
            };
        };
        prepared.validate()?;
        if prepared.input_digest != fact.input_digest {
            return Err(Error::Conflict("terminal input differs".into()));
        }
        let context: ModelRequestContext =
            serde_json::from_value(prepared.payload["context"].clone())
                .map_err(|_| Error::Internal)?;
        let request: DevelopmentRunRequest =
            serde_json::from_value(prepared.payload["development"].clone())
                .map_err(|_| Error::Internal)?;
        if context.namespace != fact.namespace
            || context.episode_id != fact.episode_id
            || context.step != fact.step
            || context.attempt != fact.attempt
            || context.request_id != fact.request_id
        {
            return Err(Error::Conflict("terminal input differs".into()));
        }
        let (request_id, observed_id) = development_stage_fact_ids(&context, &request)?;
        let Some(observed) = read_stage_fact(session, ctx, &observed_id).await? else {
            return if fact.payload["status"] == "candidate" {
                Err(Error::Conflict(
                    "current step cache lacks its development observation".into(),
                ))
            } else {
                Ok(())
            };
        };
        let report: DevelopmentRunReport =
            serde_json::from_value(observed.payload.clone()).map_err(|_| Error::Internal)?;
        if report.provenance != DevelopmentExecutionProvenance::Fixture {
            if !fact
                .dependencies
                .iter()
                .any(|d| d.kind == "artifact" && d.id == observed_id)
            {
                return Err(Error::Conflict(
                    "current step cache omits its development observation".into(),
                ));
            }
            verified_development_observation_in_session(ctx, session, &request_id, &observed_id)
                .await?;
        }
    }
    Ok(())
}

/// Read a persisted bound fact inside the consumer's existing transaction.
/// The caller owns commit and may atomically create a proposal from this value.
pub(crate) async fn read_bound_stage_fact_in_session(
    s: &mut Session,
    ctx: &Context,
    id: &str,
    inputs: &crate::model::CurrentCompilerInputUse,
) -> Result<Option<StageFact>> {
    verify_compiler_use_boxed(inputs, s, ctx).await?;
    let fact = read_stage_fact(s, ctx, id).await?;
    if let Some(fact) = &fact {
        fact.validate()?;
        if fact.namespace != ctx.namespace() || fact.artifact_id != id {
            return Err(Error::Forbidden);
        }
        verify_fact_compiler_use(s, ctx, fact, inputs).await?;
        if let Some(w) = fact
            .dependencies
            .iter()
            .find(|d| d.kind == "revoke_watermark")
        {
            let sources = fact
                .dependencies
                .iter()
                .filter(|d| d.kind == "run")
                .map(|d| d.id.clone())
                .collect::<Vec<_>>();
            crate::evidence::validate_stored_sources(
                s,
                ctx,
                &sources,
                w.id.parse().map_err(|_| Error::Internal)?,
            )
            .await?;
        }
        Box::pin(verify_current_development_cache_in_session(s, ctx, fact)).await?;
    }
    Ok(fact)
}
impl StoreOptimizationJournal {
    // `claim_current`, `lookup_current` and `commit_current` return boxed
    // futures (`StepFuture`); each body is the `*_unboxed` method below it.
    fn claim_current<'a>(
        &'a self,
        fact: StageFact,
        inputs: Option<&'a crate::model::CurrentCompilerInputUse>,
    ) -> StepFuture<'a, bool> {
        Box::pin(self.claim_current_unboxed(fact, inputs))
    }

    async fn claim_current_unboxed(
        &self,
        mut fact: StageFact,
        inputs: Option<&crate::model::CurrentCompilerInputUse>,
    ) -> Result<bool> {
        fact.validate()?;
        if fact.namespace != self.context.namespace() {
            return Err(Error::Forbidden);
        }
        let mut session = self.store.session().await?;
        if fact.schema_version == OPTIMIZATION_STAGE_FACT_SCHEMA_V2
            && session
                .object_row(&self.context, "artifact", &fact.artifact_id)
                .await?
                .is_none()
        {
            return Err(Error::Forbidden);
        }

        if let Some(inputs) = inputs {
            verify_compiler_use_boxed(inputs, &mut session, &self.context).await?;
            prepare_fact_compiler_use(&mut session, &self.context, &mut fact, inputs).await?;
        }
        validate_live_fact(&mut session, &self.context, &fact, inputs).await?;
        match_registered_job_claim(&mut session, &self.context, &fact, inputs).await?;
        if let Some(old) = session
            .get::<StageFact>(&self.context, "artifact", &fact.artifact_id)
            .await?
        {
            old.validate()?;
            if fingerprint(&old)? != fingerprint(&fact)? {
                return Err(Error::Conflict("prepared claim differs".into()));
            }
            if let Some(claim) = &self.management {
                claim.require_stage(&mut session, &fact).await?;
                claim.admit_new(&mut session).await?;
            }
            persist_fact_current_material(&mut session, &self.context, &fact, inputs).await?;
            session.commit().await?;
            return Ok(false);
        }
        // A redacted/deleted idempotency subject must never become a fresh dispatch.
        if session
            .cached::<StageFact, _>(
                &self.context,
                "optimization.stage",
                &fact.artifact_id,
                &fact,
            )
            .await?
            .is_some()
        {
            return Err(Error::Conflict("prepared subject missing".into()));
        }
        if let Some(claim) = &self.management {
            claim
                .record_prepared_stage(&mut session, &fact, &self.owner)
                .await?;
        }
        persist_fact_current_material(&mut session, &self.context, &fact, inputs).await?;
        session
            .put(
                &self.context,
                "artifact",
                &fact.artifact_id,
                &self.owner,
                &fact,
            )
            .await?;
        put_stage_content_edges(&mut session, &self.context, &fact).await?;
        session
            .cache(
                &self.context,
                "optimization.stage",
                &fact.artifact_id,
                &fact,
                &fact.artifact_id,
                &fact,
            )
            .await?;
        session
            .audit(&self.context, "optimization.stage.claim", &fact.artifact_id)
            .await?;
        session.commit().await?;
        Ok(true)
    }
    fn lookup_current<'a>(
        &'a self,
        artifact_id: &'a str,
        inputs: Option<&'a crate::model::CurrentCompilerInputUse>,
    ) -> StepFuture<'a, Option<StageFact>> {
        Box::pin(self.lookup_current_unboxed(artifact_id, inputs))
    }

    async fn lookup_current_unboxed(
        &self,
        artifact_id: &str,
        inputs: Option<&crate::model::CurrentCompilerInputUse>,
    ) -> Result<Option<StageFact>> {
        let mut session = self.store.session().await?;
        if let Some(inputs) = inputs {
            let fact =
                read_bound_stage_fact_in_session(&mut session, &self.context, artifact_id, inputs)
                    .await?;
            if let (Some(claim), Some(fact)) = (&self.management, &fact) {
                match fact.kind {
                    StageFactKind::RequestPrepared
                    | StageFactKind::DevelopmentRequestPrepared
                    | StageFactKind::EditCompiled
                    | StageFactKind::StepPrepared
                    | StageFactKind::DispatchPrepared => {
                        claim.require_stage(&mut session, fact).await?
                    }
                    _ => claim.require_observation_origin(&mut session, fact).await?,
                }
            }
            session.commit().await?;
            return Ok(fact);
        }
        let fact = read_stage_fact(&mut session, &self.context, artifact_id).await?;
        if let Some(fact) = &fact {
            fact.validate()?;
            if fact.namespace != self.context.namespace() {
                return Err(Error::Forbidden);
            }
            let sources = fact
                .dependencies
                .iter()
                .filter(|d| d.kind == "run")
                .map(|d| d.id.clone())
                .collect::<Vec<_>>();
            if let Some(w) = fact
                .dependencies
                .iter()
                .find(|d| d.kind == "revoke_watermark")
            {
                crate::evidence::validate_stored_sources(
                    &mut session,
                    &self.context,
                    &sources,
                    w.id.parse().map_err(|_| Error::Internal)?,
                )
                .await?;
            }
        }
        if let (Some(claim), Some(fact)) = (&self.management, &fact) {
            match fact.kind {
                StageFactKind::RequestPrepared
                | StageFactKind::DevelopmentRequestPrepared
                | StageFactKind::EditCompiled
                | StageFactKind::StepPrepared
                | StageFactKind::DispatchPrepared => {
                    claim.require_stage(&mut session, fact).await?
                }
                _ => claim.require_observation_origin(&mut session, fact).await?,
            }
        }
        session.commit().await?;
        Ok(fact)
    }
    fn commit_current<'a>(
        &'a self,
        fact: StageFact,
        inputs: Option<&'a crate::model::CurrentCompilerInputUse>,
    ) -> StepFuture<'a, ()> {
        Box::pin(self.commit_current_unboxed(fact, inputs))
    }

    async fn commit_current_unboxed(
        &self,
        mut fact: StageFact,
        inputs: Option<&crate::model::CurrentCompilerInputUse>,
    ) -> Result<()> {
        fact.validate()?;
        self.context.require(&[Role::Worker, Role::Admin])?;
        if fact.namespace != self.context.namespace() {
            return Err(Error::Forbidden);
        }
        let key = fact.artifact_id.clone();
        let mut session = self.store.session().await?;
        if fact.schema_version == OPTIMIZATION_STAGE_FACT_SCHEMA_V2
            && session
                .object_row(&self.context, "artifact", &fact.artifact_id)
                .await?
                .is_none()
        {
            return Err(Error::Forbidden);
        }

        if let Some(inputs) = inputs {
            if let Err(error) = verify_compiler_use_boxed(inputs, &mut session, &self.context).await
            {
                if holds_model_output(&fact)
                    && (run_dependency_revoked(&mut session, &self.context, &fact).await?
                        || compiler_source_revoked(&mut session, &self.context, inputs).await?)
                {
                    return self.commit_redacted(session, &fact).await;
                }
                // A settled dispatch observation preserves accounting truth.
                // Authority or watermark drift alone is not source deletion;
                // consumers still require the original full current use.
                if fact.kind != StageFactKind::DispatchObserved {
                    return Err(Error::Conflict(
                        "compiler authority changed before fact commit".into(),
                    ));
                }
                if !matches!(
                    error,
                    Error::Conflict(_) | Error::Forbidden | Error::NotFound
                ) {
                    return Err(error);
                }
                // A late accounting observation may refer to its previously
                // persisted use, but lost authority cannot mint a new raw use.
                let use_id = inputs.artifact_id()?;
                if session
                    .get::<serde_json::Value>(&self.context, "artifact", &use_id)
                    .await?
                    .is_none()
                {
                    return Err(Error::Conflict(
                        "compiler authority changed before first fact use".into(),
                    ));
                }
            }
            // Only a reverified Current use can be created here. The revoked
            // branch above commits the redacted observation without its raw use.
            prepare_fact_compiler_use(&mut session, &self.context, &mut fact, inputs).await?;
        }
        validate_live_fact(&mut session, &self.context, &fact, inputs).await?;
        match_registered_job_claim(&mut session, &self.context, &fact, inputs).await?;
        if let Some(claim) = &self.management {
            match fact.kind {
                StageFactKind::RequestPrepared
                | StageFactKind::DevelopmentRequestPrepared
                | StageFactKind::EditCompiled
                | StageFactKind::StepPrepared
                | StageFactKind::DispatchPrepared => {
                    claim
                        .record_prepared_stage(&mut session, &fact, &self.owner)
                        .await?
                }
                _ => {
                    claim
                        .record_observed_stage(&mut session, &fact, &self.owner)
                        .await?
                }
            }
        }
        if session
            .cached::<StageFact, _>(&self.context, "optimization.stage", &key, &fact)
            .await?
            .is_some()
        {
            let old: StageFact = session
                .get(&self.context, "artifact", &fact.artifact_id)
                .await?
                .ok_or_else(|| Error::Conflict("cached stage subject was deleted".into()))?;
            old.validate()?;
            if fingerprint(&old)? != fingerprint(&fact)? {
                return Err(Error::Conflict("cached stage payload differs".into()));
            }
            persist_fact_current_material(&mut session, &self.context, &fact, inputs).await?;
            session.commit().await?;
            return Ok(());
        }
        if let Some(old) = session
            .get::<StageFact>(&self.context, "artifact", &fact.artifact_id)
            .await?
        {
            old.validate()?;
            if fingerprint(&old)? != fingerprint(&fact)? {
                return Err(Error::Conflict("immutable stage differs".into()));
            }
            persist_fact_current_material(&mut session, &self.context, &fact, inputs).await?;
            session.commit().await?;
            return Ok(());
        }
        // A fact that holds a model's answer and lands after a run it depends on was
        // revoked is accepted, because the receipt it carries is accounting truth,
        // but its content is not kept: the revocation cleanup only reaches what
        // exists when it looks, so an answer stored in plaintext now could stay in
        // the database for good. The decision is taken here, in the transaction that
        // would write the fact, so that no revocation can fall between the check and
        // the write.
        if holds_model_output(&fact)
            && run_dependency_revoked(&mut session, &self.context, &fact).await?
        {
            return self.commit_redacted(session, &fact).await;
        }
        persist_fact_current_material(&mut session, &self.context, &fact, inputs).await?;
        session
            .put(
                &self.context,
                "artifact",
                &fact.artifact_id,
                &self.owner,
                &fact,
            )
            .await?;
        put_stage_content_edges(&mut session, &self.context, &fact).await?;
        session
            .cache(
                &self.context,
                "optimization.stage",
                &key,
                &fact,
                &fact.artifact_id,
                &fact,
            )
            .await?;
        session
            .audit(
                &self.context,
                "optimization.stage.commit",
                &fact.artifact_id,
            )
            .await?;
        session.commit().await
    }
}

#[async_trait]
impl OptimizationJournal for StoreOptimizationJournal {
    async fn claim_optimization_job(
        &self,
        mut intent: OptimizationJobIntent,
    ) -> Result<Vec<StageFact>> {
        self.context.require(&[Role::Worker, Role::Admin])?;
        let mut session = self.store.session().await?;
        let mut missing = Vec::new();
        let mut facts = Vec::new();
        let mut known_job = false;
        for (index, member) in intent.members.iter_mut().enumerate() {
            if member.fact.namespace != self.context.namespace() {
                return Err(Error::Forbidden);
            }
            let checked: Result<Option<StageFact>> = async {
                verify_optimization_sources_in_session(
                    &mut session,
                    &self.context,
                    &member.selection,
                    &member.evidence,
                    &member.bindings,
                    &member.traces,
                    member.inputs.request.revoke_watermark,
                )
                .await?;
                verify_compiler_use_boxed(&member.inputs, &mut session, &self.context).await?;
                prepare_fact_compiler_use(
                    &mut session,
                    &self.context,
                    &mut member.fact,
                    &member.inputs,
                )
                .await?;
                let Some(existing) =
                    read_stage_fact(&mut session, &self.context, &member.fact.artifact_id).await?
                else {
                    return Ok(None);
                };
                existing.validate()?;
                let mut old_input = existing.payload.clone();
                old_input
                    .as_object_mut()
                    .ok_or(Error::Forbidden)?
                    .remove("job_scope");
                let mut new_input = member.fact.payload.clone();
                new_input
                    .as_object_mut()
                    .ok_or(Error::Forbidden)?
                    .remove("job_scope");
                if existing.input_digest != member.fact.input_digest || old_input != new_input {
                    return Err(Error::Conflict("optimization job scope changed".into()));
                }
                Ok(Some(existing))
            }
            .await;
            let existing = match checked {
                Ok(existing) => existing,
                // A group whose own inputs fail stays out of the job's claim; its
                // own step answers that error as the group's outcome.
                Err(error)
                    if matches!(intent.entry, OptimizationJobEntry::Groups)
                        && !matches!(error, Error::ClockRegressed) =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            };
            if let Some(existing) = existing {
                if let Some(claim) = &self.management {
                    claim.require_stage(&mut session, &existing).await?;
                    claim.admit_new(&mut session).await?;
                }
                known_job |= existing.payload["job_scope"]["job_id"] == intent.scope.job_id;
                facts.push(existing);
            } else {
                missing.push(index);
                facts.push(member.fact.clone());
            }
        }
        if !missing.is_empty() {
            session
                .admit_capacity(&[(
                    evo_core::capacity::CapacityItem::ConcurrentOptimizationJob,
                    u64::from(!known_job),
                )])
                .await?;
        }
        for index in missing {
            self.persist_job_member(&mut session, &intent.members[index])
                .await?;
        }
        session.commit().await?;
        Ok(facts)
    }

    async fn claim_source_bound(
        &self,
        fact: StageFact,
        inputs: &crate::model::CurrentCompilerInputUse,
    ) -> Result<bool> {
        self.claim_current(fact, Some(inputs)).await
    }
    async fn lookup_source_bound(
        &self,
        id: &str,
        inputs: &crate::model::CurrentCompilerInputUse,
    ) -> Result<Option<StageFact>> {
        self.lookup_current(id, Some(inputs)).await
    }
    async fn commit_source_bound(
        &self,
        fact: StageFact,
        inputs: &crate::model::CurrentCompilerInputUse,
    ) -> Result<()> {
        self.commit_current(fact, Some(inputs)).await
    }

    async fn compiler_inputs(
        &self,
        request: &crate::formal_authority::CompilerInputRequest,
    ) -> Result<crate::formal_authority::VerifiedCompilerInputs> {
        let mut session = self.store.session().await?;
        let inputs = Box::pin(crate::formal_authority::resolve_compiler_inputs(
            &mut session,
            &self.context,
            request,
        ))
        .await?;
        session.commit().await?;
        Ok(inputs)
    }
    async fn current_compiler_inputs(
        &self,
        request: &crate::formal_authority::CompilerInputRequest,
    ) -> Result<crate::formal_authority::CurrentVerifiedCompilerInputs> {
        let mut session = self.store.session().await?;
        let inputs = resolve_compiler_inputs_boxed(&mut session, &self.context, request).await?;
        session.commit().await?;
        Ok(inputs)
    }
    async fn claim(&self, fact: StageFact) -> Result<bool> {
        self.claim_current(fact, None).await
    }
    async fn lookup(&self, artifact_id: &str) -> Result<Option<StageFact>> {
        self.lookup_current(artifact_id, None).await
    }
    async fn check_live(&self, source_ids: &[String], watermark: u64) -> Result<()> {
        let mut session = self.store.session().await?;
        crate::evidence::validate_stored_sources(
            &mut session,
            &self.context,
            source_ids,
            watermark,
        )
        .await?;
        session.commit().await
    }
    async fn verify_sources(
        &self,
        selection: &evo_core::evidence::SourceSelection,
        evidence: &evo_core::evidence::EvidenceSet,
        bindings: &[TrustedSourceBinding],
        traces: &[OptimizationTrace],
        watermark: u64,
    ) -> Result<()> {
        let mut session = self.store.session().await?;
        verify_optimization_sources_in_session(
            &mut session,
            &self.context,
            selection,
            evidence,
            bindings,
            traces,
            watermark,
        )
        .await?;
        session.commit().await
    }
    async fn commit(&self, fact: StageFact) -> Result<()> {
        self.commit_current(fact, None).await
    }
}

pub struct BundleCompileContext<'a> {
    pub profile: &'a Profile,
    pub baseline: &'a SkillSnapshot,
    pub parent_strategy: &'a Strategy,
    pub baseline_strategy: &'a Strategy,
    pub improver_patch: &'a ImproverPatch,
    pub caps: &'a HostCapabilities,
    pub revoked: &'a BTreeSet<String>,
}

pub struct OptimizationStepRequest<'a> {
    pub evidence: &'a evo_core::evidence::EvidenceSet,
    pub source_selection: &'a evo_core::evidence::SourceSelection,
    pub source_bindings: &'a [TrustedSourceBinding],
    pub traces: Vec<OptimizationTrace>,
    pub model_context: ModelRequestContext,
    pub parent_skill: &'a SkillSnapshot,
    pub edit_context: &'a TrustedEditContext,
    pub edit_batch_template: SkillEditBatch,
    pub protected_ranges: &'a [ProtectedTextRange],
    pub bundle_context: BundleCompileContext<'a>,
    pub development_request: DevelopmentRunRequest,
    pub allow_rank_call: bool,
}

/// Owned data backing for the borrowed optimization request used by one handler.
/// These values retain their original types and order; source, Current and
/// budget authority are checked by the actual consumers, independently of this
/// in-memory data adapter. It contains no management claim or credential.
#[derive(Clone)]
pub(crate) struct OptimizationStepOwnedInputs {
    evidence: evo_core::evidence::EvidenceSet,
    source_selection: evo_core::evidence::SourceSelection,
    source_bindings: Vec<TrustedSourceBinding>,
    traces: Vec<OptimizationTrace>,
    model_context: ModelRequestContext,
    parent_skill: SkillSnapshot,
    edit_context: TrustedEditContext,
    edit_batch_template: SkillEditBatch,
    protected_ranges: Vec<ProtectedTextRange>,
    profile: Profile,
    baseline: SkillSnapshot,
    parent_strategy: Strategy,
    baseline_strategy: Strategy,
    improver_patch: ImproverPatch,
    caps: HostCapabilities,
    revoked: BTreeSet<String>,
    development_request: DevelopmentRunRequest,
    allow_rank_call: bool,
}

impl OptimizationStepOwnedInputs {
    pub(crate) fn model_context(&self) -> &ModelRequestContext {
        &self.model_context
    }

    /// Keep a complete existing library request after its borrowed owners leave
    /// the resolver's scope. Existing owned fields move; borrowed values clone.
    pub(crate) fn from_request(request: OptimizationStepRequest<'_>) -> Self {
        let BundleCompileContext {
            profile,
            baseline,
            parent_strategy,
            baseline_strategy,
            improver_patch,
            caps,
            revoked,
        } = request.bundle_context;
        Self {
            evidence: request.evidence.clone(),
            source_selection: request.source_selection.clone(),
            source_bindings: request.source_bindings.to_vec(),
            traces: request.traces,
            model_context: request.model_context,
            parent_skill: request.parent_skill.clone(),
            edit_context: request.edit_context.clone(),
            edit_batch_template: request.edit_batch_template,
            protected_ranges: request.protected_ranges.to_vec(),
            profile: profile.clone(),
            baseline: baseline.clone(),
            parent_strategy: parent_strategy.clone(),
            baseline_strategy: baseline_strategy.clone(),
            improver_patch: improver_patch.clone(),
            caps: caps.clone(),
            revoked: revoked.clone(),
            development_request: request.development_request,
            allow_rank_call: request.allow_rank_call,
        }
    }

    /// Borrow the same complete inputs for the original library API. Its four
    /// owned request fields clone because the backing remains alive across the
    /// consumer's await; no original validation or dispatch path is replaced.
    pub(crate) fn as_request(&self) -> OptimizationStepRequest<'_> {
        OptimizationStepRequest {
            evidence: &self.evidence,
            source_selection: &self.source_selection,
            source_bindings: &self.source_bindings,
            traces: self.traces.clone(),
            model_context: self.model_context.clone(),
            parent_skill: &self.parent_skill,
            edit_context: &self.edit_context,
            edit_batch_template: self.edit_batch_template.clone(),
            protected_ranges: &self.protected_ranges,
            bundle_context: BundleCompileContext {
                profile: &self.profile,
                baseline: &self.baseline,
                parent_strategy: &self.parent_strategy,
                baseline_strategy: &self.baseline_strategy,
                improver_patch: &self.improver_patch,
                caps: &self.caps,
                revoked: &self.revoked,
            },
            development_request: self.development_request.clone(),
            allow_rank_call: self.allow_rank_call,
        }
    }
}

/// Startup configuration of the one existing optimization.step handler.
/// These are existing data/backend choices, not request JSON or paid authority.
#[derive(Clone)]
pub struct ManagementOptimizationSettings {
    pub model_digest: String,
    pub sampling_digest: String,
    pub max_suggestions: usize,
    pub protected_ranges: Vec<ProtectedTextRange>,
    pub allow_rank_call: bool,
}

#[derive(Clone)]
pub struct ManagementOptimizationRuntime {
    backend: std::sync::Arc<dyn ManagementOptimizationBackend>,
    journal_context: Context,
    settings: ManagementOptimizationSettings,
}

#[async_trait]
trait ManagementOptimizationBackend: Send + Sync {
    async fn budget_binding(&self, namespace: &str) -> Result<crate::broker::BudgetPortBinding>;
    async fn development_control(&self) -> Result<crate::development::DevelopmentControlV1>;
    fn model(
        &self,
        claim: std::sync::Arc<crate::dispatch::ManagementOptimizationClaim>,
    ) -> std::sync::Arc<dyn ModelPort>;
    fn runner(
        &self,
        claim: std::sync::Arc<crate::dispatch::ManagementOptimizationClaim>,
    ) -> std::sync::Arc<dyn DevRunner>;
}

struct ManagementOptimizationBackends<T> {
    broker: std::sync::Arc<crate::broker::PersistentModelBroker<T>>,
    runner: std::sync::Arc<crate::development::RegisteredDevelopmentRunner>,
}

#[async_trait]
impl<T: crate::broker::ModelTransport + 'static> ManagementOptimizationBackend
    for ManagementOptimizationBackends<T>
{
    async fn budget_binding(&self, namespace: &str) -> Result<crate::broker::BudgetPortBinding> {
        self.broker.budget_binding(namespace).await
    }
    async fn development_control(&self) -> Result<crate::development::DevelopmentControlV1> {
        self.runner.management_control().await
    }
    fn model(
        &self,
        claim: std::sync::Arc<crate::dispatch::ManagementOptimizationClaim>,
    ) -> std::sync::Arc<dyn ModelPort> {
        std::sync::Arc::new(self.broker.for_management(claim))
    }
    fn runner(
        &self,
        claim: std::sync::Arc<crate::dispatch::ManagementOptimizationClaim>,
    ) -> std::sync::Arc<dyn DevRunner> {
        std::sync::Arc::new(self.runner.for_management(claim))
    }
}

impl ManagementOptimizationRuntime {
    /// Takes already configured ordinary backends and their real Context.
    /// The private live claim is created later by the dispatcher, not here.
    pub fn new<T: crate::broker::ModelTransport + 'static>(
        broker: std::sync::Arc<crate::broker::PersistentModelBroker<T>>,
        runner: std::sync::Arc<crate::development::RegisteredDevelopmentRunner>,
        journal_context: Context,
        settings: ManagementOptimizationSettings,
    ) -> Result<Self> {
        journal_context.require(&[Role::Worker, Role::Admin])?;
        validate_digest(&settings.model_digest, "management model digest")?;
        validate_digest(&settings.sampling_digest, "management sampling digest")?;
        if settings.max_suggestions == 0 || settings.max_suggestions > MAX_SUGGESTIONS {
            return Err(Error::Invalid(
                "management optimization suggestion bound differs".into(),
            ));
        }
        Ok(Self {
            backend: std::sync::Arc::new(ManagementOptimizationBackends { broker, runner }),
            journal_context,
            settings,
        })
    }

    pub(crate) async fn resolve_inputs(
        &self,
        caller: &Context,
        store: &Store,
        job_id: &str,
        request: &crate::dispatch::OptimizationStepManagementRequest,
    ) -> Result<(
        OptimizationStepOwnedInputs,
        crate::broker::BudgetPortBinding,
    )> {
        caller.require(&[Role::Admin])?;
        if self.journal_context.namespace() != caller.namespace()
            || request.compiler.purpose != Purpose::Development
        {
            return Err(Error::Forbidden);
        }
        // Store wrappers finish before the one resolver Session starts.
        let control = self.backend.development_control().await?;
        let budget = self.backend.budget_binding(caller.namespace()).await?;
        if control.proposer_actor != self.journal_context.actor()
            || control.id != request.development_control_id
            || control.namespace != caller.namespace()
            || control.billing_scope != budget.billing_scope
            || control.root_budget_id != budget.root_budget_id
            || control.environment_digest != request.compiler.environment_digest
        {
            return Err(Error::Conflict(
                "management optimization runtime differs from original control".into(),
            ));
        }
        let mut session = store.session().await?;
        let current =
            resolve_compiler_inputs_boxed(&mut session, caller, &request.compiler).await?;
        let selection: evo_core::evidence::SourceSelection = session
            .need(caller, "artifact", &request.source_selection_ref)
            .await?;
        if request.source_selection_ref != format!("optgrant-{}", fingerprint(&selection)?) {
            return Err(Error::Forbidden);
        }
        validate_outbound_grant(&selection)?;
        crate::evidence::validate_stored_sources(
            &mut session,
            caller,
            &selection.run_ids,
            request.compiler.revoke_watermark,
        )
        .await?;
        let mut records = Vec::new();
        let mut bindings = Vec::new();
        let mut traces = Vec::new();
        for id in &selection.run_ids {
            let original = crate::evidence::load_stored_source(&mut session, caller, id).await?;
            bindings.push(TrustedSourceBinding {
                source_id: original.record.id.clone(),
                source_digest: original.trace.source_digest.clone(),
                parent_family: original.record.parent_family.clone(),
            });
            traces.push(original.trace);
            records.push(original.record);
        }
        let evidence = crate::evidence::ingest_trusted_run_records(&selection, &records)?;
        let template: SkillEditBatch = session
            .need(caller, "artifact", &request.edit_template_ref)
            .await?;
        let improver: ImproverPatch = session
            .need(caller, "artifact", &request.improver_patch_ref)
            .await?;
        let closure = traces
            .iter()
            .map(|trace| evo_core::skill_edit::EvidenceRef {
                id: trace.run_id.clone(),
                digest: trace.source_digest.clone(),
            })
            .collect::<Vec<_>>();
        let parent = &request.compiler.search_parent;
        let baseline = &request.compiler.baseline;
        let edit_context = TrustedEditContext::new(
            caller.namespace(),
            &request.compiler.profile.id,
            &template.skill_id,
            &template.skill_version,
            &request.compiler.profile.parent_digest,
            &request.compiler.profile.baseline_digest,
            parent,
            closure.clone(),
        )?;
        let mut revoked = BTreeSet::new();
        for id in parent.dependencies.iter().chain(&baseline.dependencies) {
            if session
                .get::<serde_json::Value>(caller, "tombstone", id)
                .await?
                .is_some()
            {
                revoked.insert(id.clone());
            }
        }
        let root = session
            .root_budget(caller, &budget.billing_scope)
            .await?
            .ok_or(Error::Budget)?;
        if root.root_budget_id != budget.root_budget_id {
            return Err(Error::Conflict(
                "management optimization root differs".into(),
            ));
        }
        let identity = fingerprint(&(caller.namespace(), caller.actor(), job_id))?;
        let model_context = ModelRequestContext {
            request_id: format!("management-opt-{identity}"),
            namespace: caller.namespace().into(),
            purpose: Purpose::Development,
            stage: ModelStage::Merge,
            episode_id: format!("management-episode-{identity}"),
            step: 0,
            attempt: 0,
            parent_skill_digest: evo_core::skill_edit::skill_snapshot_digest(parent)?,
            bundle_digest: request.compiler.profile.parent_digest.clone(),
            source_closure: closure,
            model_digest: self.settings.model_digest.clone(),
            tools_digest: control.tools_digest.clone(),
            rules_digest: control.rules_digest.clone(),
            sampling_digest: self.settings.sampling_digest.clone(),
            revoke_watermark: request.compiler.revoke_watermark,
            max_suggestions: self.settings.max_suggestions,
        };
        let development = DevelopmentRunRequest {
            request_id: format!("management-dev-{identity}"),
            namespace: caller.namespace().into(),
            purpose: Purpose::Development,
            episode_id: model_context.episode_id.clone(),
            step: model_context.step,
            attempt: model_context.attempt,
            manifest: control.manifest()?,
            parent_bundle_digest: request.compiler.profile.parent_digest.clone(),
            candidate_bundle_digest: request.compiler.profile.parent_digest.clone(),
            environment_digest: control.environment_digest.clone(),
            grader_digest: control.grader_digest.clone(),
            rules_digest: control.rules_digest.clone(),
            tools_digest: control.tools_digest.clone(),
            revoke_watermark: request.compiler.revoke_watermark,
            idempotency_key: format!("management-dev-{identity}"),
        };
        let borrowed = OptimizationStepRequest {
            evidence: &evidence,
            source_selection: &selection,
            source_bindings: &bindings,
            traces,
            model_context,
            parent_skill: parent,
            edit_context: &edit_context,
            edit_batch_template: template,
            protected_ranges: &self.settings.protected_ranges,
            bundle_context: BundleCompileContext {
                profile: &request.compiler.profile,
                baseline,
                parent_strategy: &request.compiler.search_parent_strategy,
                baseline_strategy: &request.compiler.baseline_strategy,
                improver_patch: &improver,
                caps: &request.compiler.capabilities,
                revoked: &revoked,
            },
            development_request: development,
            allow_rank_call: self.settings.allow_rank_call,
        };
        // Reject any field that the original borrowed API cannot preserve.
        if fingerprint(&borrowed.compiler_input_request())? != fingerprint(&request.compiler)? {
            return Err(Error::Conflict(
                "management optimization complete compiler input differs".into(),
            ));
        }
        let resolved = OptimizationStepOwnedInputs::from_request(borrowed);
        let expected = crate::model::CurrentCompilerInputUse::new(
            request.compiler.clone(),
            current.binding().clone(),
        );
        optimization_bound_request_digest(&resolved.as_request(), &expected)?;
        session.commit().await?;
        Ok((resolved, budget))
    }

    pub(crate) async fn run_claimed(
        &self,
        store: &Store,
        claim: std::sync::Arc<crate::dispatch::ManagementOptimizationClaim>,
        inputs: &OptimizationStepOwnedInputs,
    ) -> Result<(StageFact, Vec<StageFact>)> {
        let model = self.backend.model(claim.clone());
        let runner = self.backend.runner(claim.clone());
        let journal = StoreOptimizationJournal::new(
            store.clone(),
            self.journal_context.clone(),
            self.journal_context.actor(),
        )?
        .for_management(claim.clone());
        let outcome = run_optimization_step(
            Some(model.as_ref()),
            Some(runner.as_ref()),
            Some(&journal),
            inputs.as_request(),
        )
        .await?;
        let mut session = store.session().await?;
        let mut completed = claim.step_prepared(&mut session).await?;
        let compiled = claim.compiled_stages(&mut session).await?;
        completed.kind = StageFactKind::StepCompleted;
        completed.artifact_id = canonical_stage_artifact_id(&completed)?;
        session.commit().await?;
        let actual = journal.reload(&completed.artifact_id).await?;
        if actual.input_digest != completed.input_digest
            || fingerprint(&actual.payload)? != fingerprint(&encode_outcome(&outcome)?)?
        {
            return Err(Error::Conflict(
                "management optimization terminal differs from actual outcome".into(),
            ));
        }
        Ok((actual, compiled))
    }
}

impl OptimizationStepRequest<'_> {
    pub fn compiler_input_request(&self) -> crate::formal_authority::CompilerInputRequest {
        crate::formal_authority::CompilerInputRequest {
            profile: self.bundle_context.profile.clone(),
            search_parent: self.parent_skill.clone(),
            baseline: self.bundle_context.baseline.clone(),
            search_parent_strategy: self.bundle_context.parent_strategy.clone(),
            expected_parent_strategy_digest: None,
            baseline_strategy: self.bundle_context.baseline_strategy.clone(),
            capabilities: self.bundle_context.caps.clone(),
            environment_digest: self.development_request.environment_digest.clone(),
            purpose: self.model_context.purpose,
            revoke_watermark: self.model_context.revoke_watermark,
        }
    }
}

/// The kind of the error that ended a step for a reason no named [`StepTerminalClass`]
/// describes. The error itself is dropped: its message can echo a source, a model
/// answer or what a store said, and what a record keeps of it is this closed kind and
/// nothing else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepErrorKind {
    Invalid,
    Forbidden,
    NotFound,
    Budget,
    Conflict,
    Cancelled,
    Internal,
}

impl StepErrorKind {
    /// The fixed code of the kind, the suffix of the code of a [`StepTerminalClass::StepError`].
    pub fn code(self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::Forbidden => "forbidden",
            Self::NotFound => "not_found",
            Self::Budget => "budget",
            Self::Conflict => "conflict",
            Self::Cancelled => "cancelled",
            Self::Internal => "internal",
        }
    }
}

impl From<&Error> for StepErrorKind {
    /// Every error is named, so an error added to `evo_core` has to be decided here.
    fn from(error: &Error) -> Self {
        match error {
            Error::Invalid(_) => Self::Invalid,
            Error::Forbidden => Self::Forbidden,
            Error::NotFound => Self::NotFound,
            Error::Budget => Self::Budget,
            Error::Conflict(_) | Error::Capacity(_) => Self::Conflict,
            Error::Cancelled => Self::Cancelled,
            Error::ClockRegressed | Error::OccurrenceTimeColumnInvalid | Error::Internal => {
                Self::Internal
            }
        }
    }
}

/// The closed set of ways an optimization step, or the dispatch that paid for one,
/// ends without a candidate (plan §5.3.1: no change is an explicit end point; §5.8 and
/// §6.7.3: the accepted, the rejected and the unchanged end points, the unmatched edits
/// and the failure modes are recorded; §7.2: a legal direction that failed, a compile,
/// shape or implementation error, an external failure, a lack of resources and a safety
/// rejection are recorded apart, and an unknown one as unknown).
///
/// Every exit is one variant. A variant serializes as a fixed snake_case `class` tag
/// plus the typed fields it carries (a number, a model's rejection kind, an error
/// kind), and has one fixed [`code`](Self::code), the only text any record keeps of the
/// outcome: the stage facts and the `StepCompleted` payload of the journal, the
/// reason of an exploration dispatch fact and the category of a consolidation run. The
/// text of an error, of a model's rejection or of a source never becomes part of a
/// class, so nothing derived from them reaches a record that outlives the source.
///
/// The variants are grouped by the outcome that carries them
/// ([`OptimizationStepOutcome::NoChange`], `Rejected`, `Uncertain`); the last group is
/// what the exploration coordinator settles a dispatch as when the step is not the one
/// that ended it, and what it records of a candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "class", rename_all = "snake_case")]
pub enum StepTerminalClass {
    // ----- no change: the step ended on purpose, with nothing to propose (V088.b, V089.c)
    /// No reflection batch could be built from the traces of the step.
    NoEligibleReflectionBatch,
    /// Every reflection call answered with no suggestion.
    NoEditSuggestions,
    /// The atomic edit compiled and changed nothing.
    EditProducedNoChange,

    // ----- the incumbent is kept: the candidate was run and not accepted (V090.a)
    /// The development selection kept the incumbent: the candidate did not strictly
    /// improve the total of the same full manifest, and no incumbent pass was lost.
    KeepIncumbentNotImproved {
        parent_total_micros: u64,
        candidate_total_micros: u64,
    },
    /// The development selection kept the incumbent because the candidate lost a task
    /// the incumbent passed, whatever its total (a higher total included).
    KeepIncumbentRetentionBroken {
        parent_total_micros: u64,
        candidate_total_micros: u64,
    },

    // ----- rejected: the step ended on a refusal
    /// The source grant does not allow a model excerpt, or is not the one of the step.
    GrantUnavailable,
    /// The model's provider rejected a request. The kind is the typed answer; the
    /// words that came with it are never kept.
    ModelRejected { kind: ModelRejectionKind },
    /// The model's answer is not a suggestion list: it does not parse as one, or it is
    /// longer than the request allowed.
    SuggestionShapeInvalid,
    /// The pool holds more suggestions than the final edit limit and no ranking call
    /// was preregistered.
    SuggestionPoolUnranked,
    /// The atomic skill edit did not compile.
    EditCompileFailed,
    /// The complete bundle did not compile.
    BundleCompileFailed,
    /// The development selection refused the report of the development runner.
    DevelopmentReportRejected,
    /// Any other refusal of the step, by the kind of the error that ended it.
    StepError { error: StepErrorKind },

    // ----- uncertain: the dispatch was paid for and its outcome cannot be recorded
    /// The usage of a model call is unknown.
    ModelUsageUnknown,
    /// A model dispatch was prepared and has no durable response: its usage is unknown.
    ModelDispatchUnrecorded,
    /// Another worker holds the model dispatch.
    ModelDispatchConcurrent,
    /// The model transport failed after the dispatch.
    ModelTransportOutcomeUnknown,
    /// A development execution was prepared and has no durable result.
    DevelopmentExecutionUnrecorded,
    /// Another worker holds the development execution.
    DevelopmentExecutionConcurrent,
    /// The development runner failed after the dispatch.
    DevelopmentExecutionOutcomeUnknown,
    /// The dispatch was cancelled, or its outcome cannot be told.
    CancelledOrUncertain,
    /// The optimization step ended in an error the coordinator cannot classify.
    OptimizationDispatchOutcomeUncertain,
    /// The source closure of the world changed while the step ran.
    ExplorationSourceClosureChangedAfterDispatch,
    /// The prefix the step was decided on is not the one the world holds when it ends.
    ExplorationPrefixChangedAfterDispatch,
    /// A claim was resumed on a world that no longer carries the inputs it was claimed with.
    ClaimInputsChangedAfterDispatch,
    /// The node a `Recover` repairs is not where the world lists it.
    RecoverTargetMissing,
    /// The observation gate could not answer for the evidence of a candidate.
    DevelopmentEvidenceUnverified,
    /// The digests of a candidate that compiled and was selected cannot be computed.
    CandidateMaterialUnavailable,

    // ----- a candidate, as the exploration coordinator records the verdict on it
    /// The observation gate verified the candidate's evidence.
    CandidateObserved,
    /// The report declared Fixture provenance, which can never be trusted evidence.
    FixtureEvidenceNotAccepted,
    /// The observation gate refused the report.
    DevelopmentEvidenceRejected,

    // ----- a record written before the classes existed
    /// The terminal of a step journaled as free text. The text is not carried forward.
    LegacyUnclassified,
}

impl StepTerminalClass {
    /// The fixed code of the class: lowercase ASCII and underscores, the same for the
    /// same class on every record. A class that carries a typed field adds the field's
    /// own code where the field decides the outcome (the kind of a model's rejection,
    /// the kind of an error); a number is never part of a code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoEligibleReflectionBatch => "no_eligible_reflection_batch",
            Self::NoEditSuggestions => "no_edit_suggestions",
            Self::EditProducedNoChange => "edit_produced_no_change",
            Self::KeepIncumbentNotImproved { .. } => "keep_incumbent_not_improved",
            Self::KeepIncumbentRetentionBroken { .. } => "keep_incumbent_retention_broken",
            Self::GrantUnavailable => "grant_unavailable",
            Self::ModelRejected { kind } => match kind {
                ModelRejectionKind::Unauthorized => "model_rejected_unauthorized",
                ModelRejectionKind::BudgetUnavailable => "model_rejected_budget_unavailable",
                ModelRejectionKind::InvalidRequest => "model_rejected_invalid_request",
                ModelRejectionKind::ProviderRejected => "model_rejected_provider_rejected",
                ModelRejectionKind::CancelledBeforeDispatch => {
                    "model_rejected_cancelled_before_dispatch"
                }
                ModelRejectionKind::CancelledAfterDispatch => {
                    "model_rejected_cancelled_after_dispatch"
                }
            },
            Self::SuggestionShapeInvalid => "suggestion_shape_invalid",
            Self::SuggestionPoolUnranked => "suggestion_pool_unranked",
            Self::EditCompileFailed => "edit_compile_failed",
            Self::BundleCompileFailed => "bundle_compile_failed",
            Self::DevelopmentReportRejected => "development_report_rejected",
            Self::StepError { error } => match error {
                StepErrorKind::Invalid => "step_error_invalid",
                StepErrorKind::Forbidden => "step_error_forbidden",
                StepErrorKind::NotFound => "step_error_not_found",
                StepErrorKind::Budget => "step_error_budget",
                StepErrorKind::Conflict => "step_error_conflict",
                StepErrorKind::Cancelled => "step_error_cancelled",
                StepErrorKind::Internal => "step_error_internal",
            },
            Self::ModelUsageUnknown => "model_usage_unknown",
            Self::ModelDispatchUnrecorded => "model_dispatch_unrecorded",
            Self::ModelDispatchConcurrent => "model_dispatch_concurrent",
            Self::ModelTransportOutcomeUnknown => "model_transport_outcome_unknown",
            Self::DevelopmentExecutionUnrecorded => "development_execution_unrecorded",
            Self::DevelopmentExecutionConcurrent => "development_execution_concurrent",
            Self::DevelopmentExecutionOutcomeUnknown => "development_execution_outcome_unknown",
            Self::CancelledOrUncertain => "cancelled_or_uncertain",
            Self::OptimizationDispatchOutcomeUncertain => "optimization_dispatch_outcome_uncertain",
            Self::ExplorationSourceClosureChangedAfterDispatch => {
                "exploration_source_closure_changed_after_dispatch"
            }
            Self::ExplorationPrefixChangedAfterDispatch => {
                "exploration_prefix_changed_after_dispatch"
            }
            Self::ClaimInputsChangedAfterDispatch => "claim_inputs_changed_after_dispatch",
            Self::RecoverTargetMissing => "recover_target_missing",
            Self::DevelopmentEvidenceUnverified => "development_evidence_unverified",
            Self::CandidateMaterialUnavailable => "candidate_material_unavailable",
            Self::CandidateObserved => "candidate_observed",
            Self::FixtureEvidenceNotAccepted => "fixture_evidence_not_accepted",
            Self::DevelopmentEvidenceRejected => "development_evidence_rejected",
            Self::LegacyUnclassified => "legacy_unclassified",
        }
    }
}

/// The code of a rejection kind: what a journaled rejection keeps where the provider's
/// own words were (`journaled_response`).
fn rejection_kind_code(kind: ModelRejectionKind) -> &'static str {
    match kind {
        ModelRejectionKind::Unauthorized => "unauthorized",
        ModelRejectionKind::BudgetUnavailable => "budget_unavailable",
        ModelRejectionKind::InvalidRequest => "invalid_request",
        ModelRejectionKind::ProviderRejected => "provider_rejected",
        ModelRejectionKind::CancelledBeforeDispatch => "cancelled_before_dispatch",
        ModelRejectionKind::CancelledAfterDispatch => "cancelled_after_dispatch",
    }
}

/// How a step ended. An outcome that is no candidate carries the closed class of its
/// exit, never the text of an error, of a model or of a source.
#[derive(Debug)]
pub enum OptimizationStepOutcome {
    NoChange {
        class: StepTerminalClass,
    },
    /// The candidate, the model or the step was refused: a rejection proper, or the
    /// incumbent kept (`KeepIncumbent*`, which is what a development selection that
    /// does not accept the candidate ends in).
    Rejected {
        class: StepTerminalClass,
    },
    Uncertain {
        class: StepTerminalClass,
    },
    Candidate {
        edit: Box<CompiledSkillEdit>,
        bundle: Box<ResolvedBundle>,
        selection: DevelopmentSelection,
    },
    CurrentCandidate {
        edit: Box<CompiledSkillEdit>,
        bundle: Box<evo_core::contract::ResolvedBundleV3>,
        selection: DevelopmentSelection,
    },
}

async fn run_optimization_step_inner(
    model: Option<&dyn ModelPort>,
    runner: Option<&dyn DevRunner>,
    journal: Option<&dyn OptimizationJournal>,
    request: OptimizationStepRequest<'_>,
) -> Result<OptimizationStepOutcome> {
    let model = model.ok_or(Error::NotFound)?;
    let runner = runner.ok_or(Error::NotFound)?;
    let journal = journal.ok_or(Error::NotFound)?;
    let compiler_request = request.compiler_input_request();
    let compiler_inputs = journal.current_compiler_inputs(&compiler_request).await?;
    if validate_outbound_grant(request.source_selection).is_err() {
        let class = StepTerminalClass::GrantUnavailable;
        commit_terminal(
            journal,
            &request.model_context,
            StageFactKind::TerminalRejected,
            &class,
            vec![],
        )
        .await?;
        return Ok(OptimizationStepOutcome::Rejected { class });
    }
    let reflection =
        build_reflection_batches(request.evidence, request.source_bindings, request.traces)?;
    if reflection.batches.is_empty() {
        let class = StepTerminalClass::NoEligibleReflectionBatch;
        commit_terminal(
            journal,
            &request.model_context,
            StageFactKind::TerminalNoChange,
            &class,
            vec![],
        )
        .await?;
        return Ok(OptimizationStepOutcome::NoChange { class });
    }

    let per_batch_limit = MAX_SUGGESTIONS / reflection.batches.len();
    let mut suggestions = Vec::new();
    for (index, batch) in reflection.batches.iter().enumerate() {
        let stage = call_stage(
            request.model_context.stage,
            match batch.kind {
                ReflectionBatchKind::Failure => ModelStage::ReflectFailure,
                ReflectionBatchKind::Success => ModelStage::ReflectSuccess,
            },
        );
        let context =
            model_context_for_batch(&request.model_context, batch, stage, index, per_batch_limit);
        let payload = serde_json::to_string(batch).map_err(|_| Error::Internal)?;
        validate_batch_grant(request.source_selection, batch)?;
        let model_request = ModelRequest::build(
            context,
            vec![
                ModelInputPart {
                    role: ModelInputRole::System,
                    label: "generation-strategy".into(),
                    content: serde_json::to_string(request.bundle_context.parent_strategy)
                        .map_err(|_| Error::Internal)?,
                },
                ModelInputPart {
                    role: ModelInputRole::Evidence,
                    label: batch.id.clone(),
                    content: payload,
                },
                ModelInputPart {
                    role: ModelInputRole::User,
                    label: "parent-skill".into(),
                    content: serde_json::to_string(request.parent_skill)
                        .map_err(|_| Error::Internal)?,
                },
                ModelInputPart {
                    role: ModelInputRole::System,
                    label: "fixed-controls".into(),
                    content: format!(
                        "max_suggestions={per_batch_limit};max_final_edits={MAX_FINAL_EDITS};preserve_all_sources_and_counterexamples=true"
                    ),
                },
            ],
        )?;
        commit_model_fact(
            journal,
            &model_request,
            StageFactKind::RequestPrepared,
            None,
            vec![],
            serde_json::to_value(&model_request).map_err(|_| Error::Internal)?,
        )
        .await?;
        let outcome = match suggestion_outcome(
            Some(model),
            model_request.clone(),
            std::slice::from_ref(batch),
        )
        .await
        {
            Ok(Some(outcome)) => outcome,
            // The exit that ends the step without a fact of its own, as it always did:
            // only the terminal fact of the step (`StepCompleted`) records it.
            Ok(None) => {
                return Ok(OptimizationStepOutcome::Rejected {
                    class: StepTerminalClass::SuggestionShapeInvalid,
                });
            }
            Err(error) => return Err(error),
        };
        let outcome_payload = serde_json::to_value(&outcome).map_err(|_| Error::Internal)?;
        let (mut items, response_id, output_digest, receipt) = match outcome {
            SuggestionOutcome::NoChange {
                response_id,
                output: _,
                output_digest,
                receipt,
            } => (Vec::new(), response_id, output_digest, receipt),
            SuggestionOutcome::Suggestions {
                items,
                response_id,
                output: _,
                output_digest,
                receipt,
            } => (items, response_id, output_digest, receipt),
            SuggestionOutcome::Rejected {
                kind,
                dependency_ids,
            } => {
                let class = StepTerminalClass::ModelRejected { kind };
                commit_model_fact(
                    journal,
                    &model_request,
                    StageFactKind::ResponseObserved,
                    None,
                    dependency_ids.clone(),
                    outcome_payload,
                )
                .await?;
                commit_terminal(
                    journal,
                    &request.model_context,
                    StageFactKind::TerminalRejected,
                    &class,
                    dependency_ids,
                )
                .await?;
                return Ok(OptimizationStepOutcome::Rejected { class });
            }
            SuggestionOutcome::Uncertain { dependency_ids } => {
                let class = StepTerminalClass::ModelUsageUnknown;
                commit_model_fact(
                    journal,
                    &model_request,
                    StageFactKind::ResponseObserved,
                    None,
                    dependency_ids.clone(),
                    outcome_payload,
                )
                .await?;
                commit_terminal(
                    journal,
                    &request.model_context,
                    StageFactKind::TerminalUncertain,
                    &class,
                    dependency_ids,
                )
                .await?;
                return Ok(OptimizationStepOutcome::Uncertain { class });
            }
        };
        commit_model_fact(
            journal,
            &model_request,
            StageFactKind::ResponseObserved,
            Some(output_digest),
            vec![
                response_id,
                receipt.call_id,
                receipt.dispatch_id,
                receipt.root_budget_id,
                receipt.provider_request_id,
                receipt.usage_record_id,
            ],
            outcome_payload,
        )
        .await?;
        suggestions.append(&mut items);
    }
    if suggestions.is_empty() {
        let class = StepTerminalClass::NoEditSuggestions;
        commit_terminal(
            journal,
            &request.model_context,
            StageFactKind::TerminalNoChange,
            &class,
            vec![],
        )
        .await?;
        return Ok(OptimizationStepOutcome::NoChange { class });
    }
    if suggestions.len() > MAX_FINAL_EDITS && !request.allow_rank_call {
        let class = StepTerminalClass::SuggestionPoolUnranked;
        commit_terminal(
            journal,
            &request.model_context,
            StageFactKind::TerminalRejected,
            &class,
            vec![],
        )
        .await?;
        return Ok(OptimizationStepOutcome::Rejected { class });
    }
    let selected_ids: Vec<String> = if suggestions.len() > MAX_FINAL_EDITS {
        match rank_suggestions(
            model,
            journal,
            &request.model_context,
            &reflection.batches,
            &suggestions,
            request.parent_skill,
            request.bundle_context.parent_strategy,
        )
        .await
        {
            Ok(selected) => selected,
            Err(error) => return Err(error),
        }
    } else {
        suggestions.iter().map(|item| item.id.clone()).collect()
    };
    let merged = merge_suggestions(&reflection.batches, &suggestions, &selected_ids)?;
    let merge_record = serde_json::to_value(&merged).map_err(|_| Error::Internal)?;
    let mut edit_batch = request.edit_batch_template;
    edit_batch.evidence = merged.evidence;
    edit_batch.edits = merged.edits;
    let compile_key = recovery_fact(
        &request.model_context,
        OptimizationJournalStage::EditCompile,
        StageFactKind::EditCompiled,
        request.model_context.request_id.clone(),
        current_edit_compiled_input_digest(&edit_batch, Some(compiler_inputs.binding()))?,
        serde_json::json!({}),
    )?;
    let saved_compile = journal.lookup(&compile_key.artifact_id).await?;
    if let Some(saved) = &saved_compile
        && saved.input_digest != compile_key.input_digest
    {
        return Err(Error::Conflict("compile input differs".into()));
    }
    let compiled = if let Some(saved) = &saved_compile {
        CompiledSkillEdit {
            output: serde_json::from_value(saved.payload["output"].clone())
                .map_err(|_| Error::Internal)?,
            patch: serde_json::from_value(saved.payload["patch"].clone())
                .map_err(|_| Error::Internal)?,
            report: serde_json::from_value(saved.payload["report"].clone())
                .map_err(|_| Error::Internal)?,
        }
    } else {
        match compile_skill_edits(
            request.parent_skill,
            request.edit_context,
            &edit_batch,
            request.protected_ranges,
        ) {
            Ok(compiled) => compiled,
            Err(_) => {
                let class = StepTerminalClass::EditCompileFailed;
                commit_terminal(
                    journal,
                    &request.model_context,
                    StageFactKind::TerminalRejected,
                    &class,
                    vec![],
                )
                .await?;
                return Ok(OptimizationStepOutcome::Rejected { class });
            }
        }
    };
    if compiled.report.status == evo_core::skill_edit::EditApplyStatus::NoChange {
        let class = StepTerminalClass::EditProducedNoChange;
        commit_terminal(
            journal,
            &request.model_context,
            StageFactKind::TerminalNoChange,
            &class,
            vec![],
        )
        .await?;
        return Ok(OptimizationStepOutcome::NoChange { class });
    }
    let bundle = if let Some(saved) = &saved_compile {
        let bundle =
            serde_json::from_value(saved.payload["bundle"].clone()).map_err(|_| Error::Internal)?;
        compiler_inputs.replay(&bundle)?;
        bundle
    } else {
        match compiler_inputs
            .compile_search_edit(&compiled.output, request.bundle_context.improver_patch)
        {
            Ok(bundle) => bundle,
            Err(_) => {
                let class = StepTerminalClass::BundleCompileFailed;
                commit_terminal(
                    journal,
                    &request.model_context,
                    StageFactKind::TerminalRejected,
                    &class,
                    vec![],
                )
                .await?;
                return Ok(OptimizationStepOutcome::Rejected { class });
            }
        }
    };
    let mut output_request = compiler_request.clone();
    output_request.search_parent = bundle.skill.clone();
    journal
        .current_compiler_inputs(&output_request)
        .await?
        .replay(&bundle)?;
    let compile_fact = StageFact {
        schema_version: OPTIMIZATION_STAGE_FACT_SCHEMA.into(),
        artifact_id: format!(
            "{}-{}-{}-edit",
            request.model_context.episode_id,
            request.model_context.step,
            request.model_context.attempt
        ),
        namespace: request.model_context.namespace.clone(),
        episode_id: request.model_context.episode_id.clone(),
        step: request.model_context.step,
        attempt: request.model_context.attempt,
        stage: OptimizationJournalStage::EditCompile,
        kind: StageFactKind::EditCompiled,
        request_id: request.model_context.request_id.clone(),
        input_digest: compile_key.input_digest,
        output_digest: Some(compiled.report.output_digest.clone()),
        dependencies: merged
            .read_dependencies
            .iter()
            .map(|reference| dependency("run", reference.id.clone()))
            .collect(),
        payload: serde_json::json!({"output":compiled.output,"patch":compiled.patch,"report":compiled.report,"bundle":bundle,
            "merge":merge_record,"compiler_request":compiler_request,"compiler_binding":compiler_inputs.binding()}),
    };
    commit_stage(journal, compile_fact).await?;

    let mut development_request = request.development_request;
    development_request.request_id = format!(
        "optdev-{}",
        fingerprint(&(
            &request.model_context.namespace,
            &request.model_context.episode_id,
            request.model_context.step,
            request.model_context.attempt,
            &request.model_context.request_id,
            &development_request.request_id
        ))?
    );
    development_request.idempotency_key = format!(
        "optdevidem-{}",
        fingerprint(&(
            &development_request.request_id,
            &development_request.idempotency_key
        ))?
    );
    development_request.candidate_bundle_digest = bundle.digest.clone();
    validate_development_request(&development_request)?;
    commit_stage(
        journal,
        StageFact {
            schema_version: OPTIMIZATION_STAGE_FACT_SCHEMA.into(),
            artifact_id: format!(
                "{}-{}-{}-development-request",
                request.model_context.episode_id,
                request.model_context.step,
                request.model_context.attempt
            ),
            namespace: request.model_context.namespace.clone(),
            episode_id: request.model_context.episode_id.clone(),
            step: request.model_context.step,
            attempt: request.model_context.attempt,
            stage: OptimizationJournalStage::Development,
            kind: StageFactKind::DevelopmentRequestPrepared,
            request_id: development_request.request_id.clone(),
            input_digest: development_request.manifest.digest.clone(),
            output_digest: None,
            dependencies: vec![
                dependency("bundle", development_request.parent_bundle_digest.clone()),
                dependency(
                    "bundle",
                    development_request.candidate_bundle_digest.clone(),
                ),
                dependency(
                    "environment",
                    development_request.environment_digest.clone(),
                ),
                dependency("grader", development_request.grader_digest.clone()),
            ],
            payload: serde_json::to_value(&development_request).map_err(|_| Error::Internal)?,
        },
    )
    .await?;
    let report = match runner.run(development_request.clone()).await {
        Ok(report) => report,
        Err(error) => return Err(error),
    };
    let (selection, preserves_passes) =
        match select_development_detailed(&development_request, &report) {
            Ok(selected) => selected,
            Err(_) => {
                let class = StepTerminalClass::DevelopmentReportRejected;
                commit_terminal(
                    journal,
                    &request.model_context,
                    StageFactKind::TerminalRejected,
                    &class,
                    vec![bundle.digest.clone()],
                )
                .await?;
                return Ok(OptimizationStepOutcome::Rejected { class });
            }
        };
    commit_stage(
        journal,
        StageFact {
            schema_version: OPTIMIZATION_STAGE_FACT_SCHEMA.into(),
            artifact_id: format!(
                "{}-{}-{}-development",
                request.model_context.episode_id,
                request.model_context.step,
                request.model_context.attempt
            ),
            namespace: request.model_context.namespace.clone(),
            episode_id: request.model_context.episode_id.clone(),
            step: request.model_context.step,
            attempt: request.model_context.attempt,
            stage: OptimizationJournalStage::Development,
            kind: StageFactKind::DevelopmentObserved,
            request_id: development_request.request_id.clone(),
            input_digest: development_request.manifest.digest,
            output_digest: Some(fingerprint(&selection)?),
            dependencies: {
                let mut dependencies: Vec<StageDependency> = report
                    .results
                    .iter()
                    .flat_map(|result| {
                        [
                            dependency("execution", result.parent_execution_id.clone()),
                            dependency("execution", result.candidate_execution_id.clone()),
                            dependency("grader", result.grader_receipt_digest.clone()),
                        ]
                    })
                    .collect();
                // A non-fixture report names typed receipts; declare them so
                // revocation traverses fact -> receipts and the gate can
                // require the closure. Fixture ids are opaque and untyped.
                if report.provenance != DevelopmentExecutionProvenance::Fixture {
                    dependencies.extend(crate::development::typed_receipt_closure(&report)?);
                }
                dependencies
            },
            payload: serde_json::to_value(&report).map_err(|_| Error::Internal)?,
        },
    )
    .await?;
    if selection.decision == DevelopmentSelectionDecision::AcceptCandidate {
        let outcome = OptimizationStepOutcome::CurrentCandidate {
            edit: Box::new(compiled),
            bundle: Box::new(bundle),
            selection,
        };
        let mut fact = recovery_fact(
            &request.model_context,
            OptimizationJournalStage::Development,
            StageFactKind::TerminalCandidate,
            request.model_context.request_id.clone(),
            fingerprint(&request.model_context)?,
            encode_outcome(&outcome)?,
        )?;
        fact.dependencies
            .push(dependency("artifact", compile_key.artifact_id));
        let dev_fact = recovery_fact(
            &request.model_context,
            OptimizationJournalStage::Development,
            StageFactKind::DevelopmentObserved,
            development_request.request_id.clone(),
            fingerprint(&request.model_context)?,
            serde_json::json!({}),
        )?;
        fact.dependencies
            .push(dependency("artifact", dev_fact.artifact_id));
        commit_stage(journal, fact).await?;
        Ok(outcome)
    } else {
        let class = keep_incumbent_class(&selection, preserves_passes);
        commit_terminal(
            journal,
            &request.model_context,
            StageFactKind::TerminalRejected,
            &class,
            vec![bundle.digest],
        )
        .await?;
        Ok(OptimizationStepOutcome::Rejected { class })
    }
}

/// The class of a development selection that kept the incumbent. Which way it was kept
/// is read from the pass-retention verdict of the selection, never from its sentence:
/// a candidate that lost a task the incumbent passed is `retention_broken` whatever its
/// total was (a higher one included), and every other candidate the selection did not
/// accept is `not_improved`. The totals are the selection's, and the only numbers the
/// class carries.
fn keep_incumbent_class(
    selection: &DevelopmentSelection,
    preserves_passes: bool,
) -> StepTerminalClass {
    let (parent_total_micros, candidate_total_micros) = (
        selection.parent_total_micros,
        selection.candidate_total_micros,
    );
    if preserves_passes {
        StepTerminalClass::KeepIncumbentNotImproved {
            parent_total_micros,
            candidate_total_micros,
        }
    } else {
        StepTerminalClass::KeepIncumbentRetentionBroken {
            parent_total_micros,
            candidate_total_micros,
        }
    }
}

fn model_context_for_batch(
    base: &ModelRequestContext,
    batch: &ReflectionBatch,
    stage: ModelStage,
    index: usize,
    max_suggestions: usize,
) -> ModelRequestContext {
    ModelRequestContext {
        request_id: format!(
            "optrequest-{}",
            fingerprint(&(&base.request_id, index)).expect("serializable request identity")
        ),
        namespace: base.namespace.clone(),
        purpose: base.purpose,
        stage,
        episode_id: base.episode_id.clone(),
        step: base.step,
        attempt: base.attempt,
        parent_skill_digest: base.parent_skill_digest.clone(),
        bundle_digest: base.bundle_digest.clone(),
        source_closure: batch.source_closure.clone(),
        model_digest: base.model_digest.clone(),
        tools_digest: base.tools_digest.clone(),
        rules_digest: base.rules_digest.clone(),
        sampling_digest: base.sampling_digest.clone(),
        revoke_watermark: base.revoke_watermark,
        max_suggestions,
    }
}

async fn verify_optimization_sources_in_session(
    session: &mut Session,
    context: &Context,
    selection: &evo_core::evidence::SourceSelection,
    evidence: &evo_core::evidence::EvidenceSet,
    bindings: &[TrustedSourceBinding],
    traces: &[OptimizationTrace],
    watermark: u64,
) -> Result<()> {
    validate_outbound_grant(selection)?;
    evidence.validate_current()?;
    crate::evidence::validate_stored_sources(session, context, &selection.run_ids, watermark)
        .await?;
    let grant: evo_core::evidence::SourceSelection = session
        .need(
            context,
            "artifact",
            &format!("optgrant-{}", fingerprint(selection)?),
        )
        .await?;
    if fingerprint(&grant)? != fingerprint(selection)? {
        return Err(Error::Forbidden);
    }
    let mut records = Vec::new();
    for id in &selection.run_ids {
        let stored = crate::evidence::load_stored_source(session, context, id).await?;
        let binding = bindings
            .iter()
            .find(|b| &b.source_id == id)
            .ok_or(Error::Forbidden)?;
        if binding.source_digest != stored.trace.source_digest
            || binding.parent_family != stored.record.parent_family
        {
            return Err(Error::Forbidden);
        }
        for trace in traces.iter().filter(|t| &t.run_id == id) {
            if fingerprint(trace)? != fingerprint(&stored.trace)? {
                return Err(Error::Forbidden);
            }
        }
        records.push(stored.record);
    }
    if traces
        .iter()
        .any(|t| !selection.run_ids.contains(&t.run_id))
    {
        return Err(Error::Forbidden);
    }
    let actual = crate::evidence::ingest_trusted_run_records(selection, &records)?;
    if fingerprint(&actual.members)? != fingerprint(&evidence.members)?
        || actual.independent_clusters != evidence.independent_clusters
        || fingerprint(&actual.coverage)? != fingerprint(&evidence.coverage)?
    {
        return Err(Error::Forbidden);
    }
    Ok(())
}

fn validate_outbound_grant(selection: &evo_core::evidence::SourceSelection) -> Result<()> {
    selection.validate()?;
    if selection.purpose != Purpose::Development || !selection.allow_model_excerpts {
        return Err(Error::Forbidden);
    }
    Ok(())
}

fn validate_batch_grant(
    selection: &evo_core::evidence::SourceSelection,
    batch: &ReflectionBatch,
) -> Result<()> {
    let selected: BTreeSet<&str> = selection.run_ids.iter().map(String::as_str).collect();
    if !batch
        .source_closure
        .iter()
        .all(|reference| selected.contains(reference.id.as_str()))
    {
        return Err(Error::Forbidden);
    }
    Ok(())
}

async fn rank_suggestions(
    model: &dyn ModelPort,
    journal: &dyn OptimizationJournal,
    base: &ModelRequestContext,
    batches: &[ReflectionBatch],
    suggestions: &[EditSuggestion],
    parent: &SkillSnapshot,
    strategy: &Strategy,
) -> Result<Vec<String>> {
    let source_closure: Vec<_> = batches
        .iter()
        .flat_map(|batch| batch.source_closure.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let request = ModelRequest::build(
        ModelRequestContext {
            request_id: format!("optrank-{}", fingerprint(&base.request_id)?),
            namespace: base.namespace.clone(),
            purpose: base.purpose,
            stage: call_stage(base.stage, ModelStage::Rank),
            episode_id: base.episode_id.clone(),
            step: base.step,
            attempt: base.attempt,
            parent_skill_digest: base.parent_skill_digest.clone(),
            bundle_digest: base.bundle_digest.clone(),
            source_closure,
            model_digest: base.model_digest.clone(),
            tools_digest: base.tools_digest.clone(),
            rules_digest: base.rules_digest.clone(),
            sampling_digest: base.sampling_digest.clone(),
            revoke_watermark: base.revoke_watermark,
            max_suggestions: MAX_FINAL_EDITS,
        },
        vec![
            ModelInputPart {
                role: ModelInputRole::System,
                label: "generation-strategy".into(),
                content: serde_json::to_string(strategy).map_err(|_| Error::Internal)?,
            },
            ModelInputPart {
                role: ModelInputRole::User,
                label: "parent-skill".into(),
                content: serde_json::to_string(parent).map_err(|_| Error::Internal)?,
            },
            ModelInputPart {
                role: ModelInputRole::Evidence,
                label: "suggestion-pool".into(),
                content: serde_json::to_string(suggestions).map_err(|_| Error::Internal)?,
            },
            ModelInputPart {
                role: ModelInputRole::System,
                label: "rank-controls".into(),
                content: "return 1..=4 suggestion ids; preserve provenance and counterexamples"
                    .into(),
            },
        ],
    )?;
    commit_model_fact(
        journal,
        &request,
        StageFactKind::RequestPrepared,
        None,
        vec![],
        serde_json::to_value(&request).map_err(|_| Error::Internal)?,
    )
    .await?;
    let response = model.dispatch(request.clone()).await?;
    response.validate_against(&request)?;
    let response_payload = serde_json::to_value(&response).map_err(|_| Error::Internal)?;
    let ModelResponse::Completed {
        output,
        output_digest,
        execution_receipt,
        response_id,
        ..
    } = response
    else {
        commit_model_fact(
            journal,
            &request,
            StageFactKind::ResponseObserved,
            None,
            vec![],
            response_payload,
        )
        .await?;
        return Err(Error::Invalid("ranking model did not complete".into()));
    };
    commit_model_fact(
        journal,
        &request,
        StageFactKind::ResponseObserved,
        Some(output_digest),
        vec![
            response_id,
            execution_receipt.call_id,
            execution_receipt.dispatch_id,
            execution_receipt.root_budget_id,
            execution_receipt.provider_request_id,
            execution_receipt.usage_record_id,
        ],
        response_payload,
    )
    .await?;
    let selected: Vec<String> = serde_json::from_str(&output)
        .map_err(|error| Error::Invalid(format!("invalid ranking response: {error}")))?;
    let available: BTreeSet<&str> = suggestions.iter().map(|item| item.id.as_str()).collect();
    let unique: BTreeSet<&str> = selected.iter().map(String::as_str).collect();
    if selected.is_empty()
        || selected.len() > MAX_FINAL_EDITS
        || unique.len() != selected.len()
        || !unique.iter().all(|id| available.contains(id))
    {
        return Err(Error::Invalid(
            "ranking selected invalid suggestion ids".into(),
        ));
    }
    Ok(selected)
}

async fn commit_model_fact(
    journal: &dyn OptimizationJournal,
    request: &ModelRequest,
    kind: StageFactKind,
    output_digest: Option<String>,
    dependencies: Vec<String>,
    payload: serde_json::Value,
) -> Result<()> {
    commit_stage(
        journal,
        StageFact {
            schema_version: OPTIMIZATION_STAGE_FACT_SCHEMA.into(),
            artifact_id: format!("{}-{:?}", request.request_id, kind).to_lowercase(),
            namespace: request.namespace.clone(),
            episode_id: request.episode_id.clone(),
            step: request.step,
            attempt: request.attempt,
            stage: journal_stage(request.stage),
            kind,
            request_id: request.request_id.clone(),
            input_digest: request.input_digest.clone(),
            output_digest,
            dependencies: dependencies
                .into_iter()
                .map(|id| dependency("model_receipt", id))
                .chain(
                    request
                        .source_closure
                        .iter()
                        .map(|reference| dependency("run", reference.id.clone())),
                )
                .collect(),
            payload,
        },
    )
    .await
}

async fn commit_stage(journal: &dyn OptimizationJournal, fact: StageFact) -> Result<()> {
    journal.commit(fact.seal()?).await
}

/// Commits the terminal stage fact of a step that ended without a candidate. Its payload
/// is the fixed code of the class and the class itself (typed fields included): the
/// fact never holds the text of an error, of a model or of a source.
async fn commit_terminal(
    journal: &dyn OptimizationJournal,
    context: &ModelRequestContext,
    kind: StageFactKind,
    class: &StepTerminalClass,
    dependencies: Vec<String>,
) -> Result<()> {
    let payload = serde_json::json!({"reason": class.code(), "class": class});
    commit_stage(
        journal,
        StageFact {
            schema_version: OPTIMIZATION_STAGE_FACT_SCHEMA.into(),
            artifact_id: format!(
                "{}-{}-{}-{:?}",
                context.episode_id, context.step, context.attempt, kind
            )
            .to_lowercase(),
            namespace: context.namespace.clone(),
            episode_id: context.episode_id.clone(),
            step: context.step,
            attempt: context.attempt,
            stage: OptimizationJournalStage::Development,
            kind,
            request_id: context.request_id.clone(),
            input_digest: fingerprint(&payload)?,
            output_digest: None,
            dependencies: dependencies
                .into_iter()
                .map(|id| dependency("artifact", id))
                .collect(),
            payload,
        },
    )
    .await
}

fn journal_stage(stage: ModelStage) -> OptimizationJournalStage {
    match stage {
        ModelStage::ReflectFailure => OptimizationJournalStage::ReflectFailure,
        ModelStage::ReflectSuccess => OptimizationJournalStage::ReflectSuccess,
        ModelStage::Merge => OptimizationJournalStage::Merge,
        ModelStage::Rank => OptimizationJournalStage::Rank,
        ModelStage::Consolidate => OptimizationJournalStage::Consolidate,
    }
}

/// The stage one model call of a step is made under. A consolidation step (base
/// stage `Consolidate`) makes all of its calls under that one stage, so the
/// ledger meters them as `Consolidation` (plan §3.6, §11.5) inside the claim's
/// root budget. For every other step the base stage is ignored and `otherwise`
/// (the batch kind, or `Rank`) decides, exactly as before.
fn call_stage(base: ModelStage, otherwise: ModelStage) -> ModelStage {
    if base == ModelStage::Consolidate {
        ModelStage::Consolidate
    } else {
        otherwise
    }
}

/// The one `StageFact.input_digest` rule of an `EditCompiled` fact (plan §5.2:
/// a public field has exactly one digest rule). The producer
/// (`run_optimization_step`) and the stored-review reader
/// (`review::validate_compiled`) both call this function, so the digest the
/// producer writes is, by construction, the digest review recomputes (V070,
/// AG-108).
///
/// * `Some(binding)`: a fact compiled under an authenticated compiler-input
///   binding. The digest covers the complete compiled batch AND that binding,
///   so any change of either is a different effective digest (plan §5.1: a
///   signature binds the actual final request/composition).
/// * `None`: a fact stored before compiler bindings existed. It keeps its old
///   algorithm and interpretation (plan §5.1: old v1 objects keep their
///   algorithm).
///
/// The hashed value of each branch is carried by every stored fact; it must
/// never change.
pub fn edit_compiled_input_digest(
    batch: &SkillEditBatch,
    binding: Option<&crate::formal_authority::FormalCompilerInputBinding>,
) -> Result<String> {
    match binding {
        Some(binding) => fingerprint(&(batch, binding)),
        None => fingerprint(batch),
    }
}

// Recovery records are ordinary typed artifacts, committed by the same Store journal.
pub(crate) fn current_edit_compiled_input_digest(
    batch: &SkillEditBatch,
    binding: Option<&crate::formal_authority::CurrentFormalCompilerInputBinding>,
) -> Result<String> {
    match binding {
        Some(binding) => fingerprint(&(batch, binding)),
        None => fingerprint(batch),
    }
}

// Recovery records are ordinary typed artifacts, committed by the same Store journal.
fn recovery_fact(
    context: &ModelRequestContext,
    stage: OptimizationJournalStage,
    kind: StageFactKind,
    request_id: String,
    input_digest: String,
    payload: serde_json::Value,
) -> Result<StageFact> {
    StageFact {
        schema_version: OPTIMIZATION_STAGE_FACT_SCHEMA.into(),
        artifact_id: String::new(),
        namespace: context.namespace.clone(),
        episode_id: context.episode_id.clone(),
        step: context.step,
        attempt: context.attempt,
        stage,
        kind,
        request_id,
        input_digest,
        output_digest: None,
        dependencies: vec![],
        payload,
    }
    .seal()
}

/// The immutable claim input remains the authority for the whole child run.
/// Resolving a derived search skill never selects a new profile/P/B snapshot.
#[derive(Clone, Copy)]
struct FixedConsolidationInputs<'a> {
    store: &'a Store,
    context: &'a Context,
    original: &'a crate::model::CurrentCompilerInputUse,
}
impl FixedConsolidationInputs<'_> {
    async fn resolve_current(
        &self,
        request: &crate::formal_authority::CompilerInputRequest,
    ) -> Result<crate::formal_authority::CurrentVerifiedCompilerInputs> {
        let mut expected = self.original.request.clone();
        // The existing output replay changes only the search Skill. Every
        // authority field and the search Strategy must still be the original A.
        expected.search_parent = request.search_parent.clone();
        if fingerprint(&expected)? != fingerprint(request)? {
            return Err(Error::Conflict(
                "consolidation compiler request differs from fixed claim".into(),
            ));
        }
        let mut session = self.store.session().await?;
        verify_compiler_use_boxed(self.original, &mut session, self.context).await?;
        let verified = resolve_compiler_inputs_boxed(&mut session, self.context, request).await?;
        session.commit().await?;
        Ok(verified)
    }
}

struct RecoveryJournal<'a> {
    inner: &'a dyn OptimizationJournal,
    sources: Vec<String>,
    watermark: u64,
    step_id: String,
    grant_id: String,
    stage_ids: std::sync::Mutex<BTreeSet<String>>,
    compiler_use: crate::model::CurrentCompilerInputUse,
    fixed_consolidation_inputs: Option<FixedConsolidationInputs<'a>>,
}
#[async_trait]
impl OptimizationJournal for RecoveryJournal<'_> {
    async fn claim_optimization_job(
        &self,
        intent: OptimizationJobIntent,
    ) -> Result<Vec<StageFact>> {
        self.inner.claim_optimization_job(intent).await
    }
    async fn compiler_inputs(
        &self,
        request: &crate::formal_authority::CompilerInputRequest,
    ) -> Result<crate::formal_authority::VerifiedCompilerInputs> {
        self.inner.compiler_inputs(request).await
    }
    async fn current_compiler_inputs(
        &self,
        request: &crate::formal_authority::CompilerInputRequest,
    ) -> Result<crate::formal_authority::CurrentVerifiedCompilerInputs> {
        match self.fixed_consolidation_inputs {
            Some(fixed) => fixed.resolve_current(request).await,
            None => self.inner.current_compiler_inputs(request).await,
        }
    }
    async fn claim(&self, mut fact: StageFact) -> Result<bool> {
        self.check_live(&self.sources, self.watermark).await?;
        fact.dependencies
            .extend(self.sources.iter().map(|id| dependency("run", id.clone())));
        fact.dependencies
            .push(dependency("revoke_watermark", self.watermark.to_string()));
        fact.dependencies
            .push(dependency("artifact", self.grant_id.clone()));
        fact.dependencies
            .push(dependency("artifact", self.step_id.clone()));
        fact.dependencies
            .sort_by(|a, b| (&a.kind, &a.id).cmp(&(&b.kind, &b.id)));
        fact.dependencies
            .dedup_by(|a, b| a.kind == b.kind && a.id == b.id);
        let id = fact.artifact_id.clone();
        let claimed = self
            .inner
            .claim_source_bound(fact, &self.compiler_use)
            .await?;
        self.stage_ids
            .lock()
            .map_err(|_| Error::Internal)?
            .insert(id);
        Ok(claimed)
    }
    async fn lookup(&self, id: &str) -> Result<Option<StageFact>> {
        self.check_live(&self.sources, self.watermark).await?;
        let found = self
            .inner
            .lookup_source_bound(id, &self.compiler_use)
            .await?;
        if found.is_some() {
            self.stage_ids
                .lock()
                .map_err(|_| Error::Internal)?
                .insert(id.into());
        }
        Ok(found)
    }
    async fn check_live(&self, ids: &[String], watermark: u64) -> Result<()> {
        self.inner.check_live(ids, watermark).await
    }
    async fn verify_sources(
        &self,
        s: &evo_core::evidence::SourceSelection,
        e: &evo_core::evidence::EvidenceSet,
        b: &[TrustedSourceBinding],
        t: &[OptimizationTrace],
        w: u64,
    ) -> Result<()> {
        self.inner.verify_sources(s, e, b, t, w).await
    }
    async fn commit(&self, mut fact: StageFact) -> Result<()> {
        self.check_live(&self.sources, self.watermark).await?;
        fact.dependencies
            .extend(self.sources.iter().map(|id| dependency("run", id.clone())));
        fact.dependencies
            .push(dependency("revoke_watermark", self.watermark.to_string()));
        fact.dependencies
            .push(dependency("artifact", self.grant_id.clone()));
        if fact.artifact_id != self.step_id {
            fact.dependencies
                .push(dependency("artifact", self.step_id.clone()));
        }
        fact.dependencies
            .sort_by(|a, b| (&a.kind, &a.id).cmp(&(&b.kind, &b.id)));
        fact.dependencies
            .dedup_by(|a, b| a.kind == b.kind && a.id == b.id);
        self.inner
            .commit_source_bound(fact.clone(), &self.compiler_use)
            .await?;
        self.stage_ids
            .lock()
            .map_err(|_| Error::Internal)?
            .insert(fact.artifact_id);
        Ok(())
    }
}

struct RecoveryModel<'a> {
    port: &'a dyn ModelPort,
    journal: &'a RecoveryJournal<'a>,
    context: &'a ModelRequestContext,
    uncertain: &'a std::sync::Mutex<Option<StepTerminalClass>>,
    development_control: Option<DevelopmentControlSelector>,
}

/// What the journal keeps of a model's answer: all of it, except the words a rejection
/// came with. They are the provider's, they do not decide anything (the typed kind
/// does), and a rejected call has nothing else to recover from them, so the journal
/// keeps the code of the kind where they were. The answer a completed call returned is
/// the model's work product and is kept whole, as the recovery of the step needs it.
fn journaled_response(response: &ModelResponse) -> Result<serde_json::Value> {
    let kept = match response {
        ModelResponse::Rejected {
            request_id,
            kind,
            dispatch,
            ..
        } => ModelResponse::Rejected {
            request_id: request_id.clone(),
            kind: *kind,
            reason: rejection_kind_code(*kind).into(),
            dispatch: dispatch.clone(),
        },
        other => other.clone(),
    };
    serde_json::to_value(&kept).map_err(|_| Error::Internal)
}
#[async_trait]
impl ModelPort for RecoveryModel<'_> {
    async fn dispatch(&self, request: ModelRequest) -> Result<ModelResponse> {
        let bound = crate::model::ReadBoundModelRequest::from_current(
            crate::model::CurrentBoundModelRequest::new(
                request.clone(),
                self.journal.compiler_use.clone(),
            )?,
        )?;
        let mut prepared = recovery_fact(
            self.context,
            journal_stage(request.stage),
            StageFactKind::DispatchPrepared,
            request.request_id.clone(),
            fingerprint(&bound)?,
            serde_json::to_value(&bound).map_err(|_| Error::Internal)?,
        )?;
        let observed = recovery_fact(
            self.context,
            journal_stage(request.stage),
            StageFactKind::DispatchObserved,
            request.request_id.clone(),
            prepared.input_digest.clone(),
            serde_json::json!({}),
        )?;
        if let Some(old) = self.journal.lookup(&observed.artifact_id).await? {
            if old.input_digest != prepared.input_digest {
                return Err(Error::Conflict("model recovery input differs".into()));
            }
            let response: ModelResponse =
                serde_json::from_value(old.payload).map_err(|_| Error::Internal)?;
            response.validate_against(&request)?;
            if matches!(response, ModelResponse::Uncertain { .. }) {
                *self.uncertain.lock().map_err(|_| Error::Internal)? =
                    Some(StepTerminalClass::ModelUsageUnknown);
            }
            return Ok(response);
        }
        if let Some(old) = self.journal.lookup(&prepared.artifact_id).await? {
            if old.input_digest != prepared.input_digest {
                return Err(Error::Conflict("model recovery input differs".into()));
            }
            *self.uncertain.lock().map_err(|_| Error::Internal)? =
                Some(StepTerminalClass::ModelDispatchUnrecorded);
            return Err(Error::Conflict(
                "model dispatch uncertain; automatic retry forbidden".into(),
            ));
        }
        if !self.journal.claim(prepared.clone()).await? {
            *self.uncertain.lock().map_err(|_| Error::Internal)? =
                Some(StepTerminalClass::ModelDispatchConcurrent);
            return Err(Error::Conflict("model dispatch already claimed".into()));
        }
        let response = match self
            .port
            .dispatch_compiler_bound_with_development_control(
                bound,
                self.development_control.clone(),
            )
            .await
        {
            Ok(r) => r,
            Err(e) => {
                // The error is the port's own and is not kept: the outcome is unknown.
                *self.uncertain.lock().map_err(|_| Error::Internal)? =
                    Some(StepTerminalClass::ModelTransportOutcomeUnknown);
                return Err(e);
            }
        };
        prepared.kind = StageFactKind::DispatchObserved;
        prepared.payload = journaled_response(&response)?;
        // Preserve the receipt even if revocation raced with dispatch. It cannot be reused.
        prepared.dependencies.extend(
            self.journal
                .sources
                .iter()
                .map(|id| dependency("run", id.clone())),
        );
        prepared.dependencies.push(dependency(
            "revoke_watermark",
            self.journal.watermark.to_string(),
        ));
        prepared
            .dependencies
            .push(dependency("artifact", self.journal.step_id.clone()));
        let prepared = prepared.seal()?;
        self.journal
            .inner
            .commit_source_bound(prepared.clone(), &self.journal.compiler_use)
            .await?;
        self.journal
            .inner
            .lookup_source_bound(&prepared.artifact_id, &self.journal.compiler_use)
            .await?;
        self.journal
            .stage_ids
            .lock()
            .map_err(|_| Error::Internal)?
            .insert(prepared.artifact_id);
        self.journal
            .check_live(&self.journal.sources, self.journal.watermark)
            .await?;
        if matches!(response, ModelResponse::Uncertain { .. }) {
            *self.uncertain.lock().map_err(|_| Error::Internal)? =
                Some(StepTerminalClass::ModelUsageUnknown);
        }
        response.validate_against(&request)?;
        Ok(response)
    }
}

struct RecoveryRunner<'a> {
    runner: &'a dyn DevRunner,
    journal: &'a RecoveryJournal<'a>,
    context: &'a ModelRequestContext,
    uncertain: &'a std::sync::Mutex<Option<StepTerminalClass>>,
}
#[async_trait]
impl DevRunner for RecoveryRunner<'_> {
    fn development_control_selector(&self) -> Option<DevelopmentControlSelector> {
        self.runner.development_control_selector()
    }

    async fn run(&self, request: DevelopmentRunRequest) -> Result<DevelopmentRunReport> {
        let prepared = recovery_fact(
            self.context,
            OptimizationJournalStage::Development,
            StageFactKind::DispatchPrepared,
            request.request_id.clone(),
            fingerprint(&request)?,
            serde_json::to_value(&request).map_err(|_| Error::Internal)?,
        )?;
        let mut observed = recovery_fact(
            self.context,
            OptimizationJournalStage::Development,
            StageFactKind::DispatchObserved,
            request.request_id.clone(),
            prepared.input_digest.clone(),
            serde_json::json!({}),
        )?;
        if let Some(old) = self.journal.lookup(&observed.artifact_id).await? {
            if old.input_digest != prepared.input_digest {
                return Err(Error::Conflict("development recovery input differs".into()));
            }
            let report = serde_json::from_value(old.payload).map_err(|_| Error::Internal)?;
            validate_development_binding(&request, &report)?;
            return Ok(report);
        }
        if let Some(old) = self.journal.lookup(&prepared.artifact_id).await? {
            if old.input_digest != prepared.input_digest {
                return Err(Error::Conflict("development recovery input differs".into()));
            }
            *self.uncertain.lock().map_err(|_| Error::Internal)? =
                Some(StepTerminalClass::DevelopmentExecutionUnrecorded);
            return Err(Error::Conflict(
                "development execution uncertain; automatic retry forbidden".into(),
            ));
        }
        if !self.journal.claim(prepared).await? {
            *self.uncertain.lock().map_err(|_| Error::Internal)? =
                Some(StepTerminalClass::DevelopmentExecutionConcurrent);
            return Err(Error::Conflict(
                "development execution already claimed".into(),
            ));
        }
        let report = match self.runner.run(request.clone()).await {
            Ok(r) => r,
            Err(e) => {
                // The error is the runner's own and is not kept: the outcome is unknown.
                *self.uncertain.lock().map_err(|_| Error::Internal)? =
                    Some(StepTerminalClass::DevelopmentExecutionOutcomeUnknown);
                return Err(e);
            }
        };
        observed.payload = serde_json::to_value(&report).map_err(|_| Error::Internal)?;
        observed.dependencies.extend(
            self.journal
                .sources
                .iter()
                .map(|id| dependency("run", id.clone())),
        );
        observed.dependencies.push(dependency(
            "revoke_watermark",
            self.journal.watermark.to_string(),
        ));
        observed
            .dependencies
            .push(dependency("artifact", self.journal.step_id.clone()));
        let observed = observed.seal()?;
        self.journal
            .inner
            .commit_source_bound(observed.clone(), &self.journal.compiler_use)
            .await?;
        self.journal
            .inner
            .lookup_source_bound(&observed.artifact_id, &self.journal.compiler_use)
            .await?;
        self.journal
            .stage_ids
            .lock()
            .map_err(|_| Error::Internal)?
            .insert(observed.artifact_id);
        self.journal
            .check_live(&self.journal.sources, self.journal.watermark)
            .await?;
        validate_development_binding(&request, &report)?;
        Ok(report)
    }
}

fn encode_outcome(outcome: &OptimizationStepOutcome) -> Result<serde_json::Value> {
    Ok(match outcome {
        OptimizationStepOutcome::Candidate {
            edit,
            bundle,
            selection,
        } => {
            serde_json::json!({"status":"candidate", "output": edit.output, "patch":edit.patch, "report":edit.report, "bundle":bundle, "selection":selection})
        }
        OptimizationStepOutcome::Rejected { class } => terminal_payload("rejected", class),
        OptimizationStepOutcome::NoChange { class } => terminal_payload("no_change", class),
        OptimizationStepOutcome::Uncertain { class } => terminal_payload("uncertain", class),
        OptimizationStepOutcome::CurrentCandidate {
            edit,
            bundle,
            selection,
        } => {
            serde_json::json!({"status":"candidate", "output": edit.output, "patch":edit.patch, "report":edit.report, "bundle":bundle, "selection":selection})
        }
    })
}

/// The `StepCompleted` payload of an outcome that is no candidate: its status, the
/// fixed code of its class and the class. No text of an error, a model or a source.
fn terminal_payload(status: &str, class: &StepTerminalClass) -> serde_json::Value {
    serde_json::json!({"status": status, "reason": class.code(), "class": class})
}

/// The class a stored terminal names. A terminal journaled before the classes existed
/// carries free text only, which is never carried forward: it reads as
/// [`StepTerminalClass::LegacyUnclassified`].
fn stored_class(value: &serde_json::Value) -> Result<StepTerminalClass> {
    match value.get("class") {
        Some(class) => serde_json::from_value(class.clone()).map_err(|_| Error::Internal),
        None => Ok(StepTerminalClass::LegacyUnclassified),
    }
}
fn decode_outcome(value: serde_json::Value) -> Result<OptimizationStepOutcome> {
    fn field<T: serde::de::DeserializeOwned>(v: &serde_json::Value, name: &str) -> Result<T> {
        serde_json::from_value(v.get(name).ok_or(Error::Internal)?.clone())
            .map_err(|_| Error::Internal)
    }
    match value.get("status").and_then(|s| s.as_str()) {
        Some("candidate") => {
            let edit = Box::new(CompiledSkillEdit {
                output: field(&value, "output")?,
                patch: field(&value, "patch")?,
                report: field(&value, "report")?,
            });
            let selection = field(&value, "selection")?;
            match value["bundle"]["schema_version"].as_str() {
                Some(evo_core::contract::BUNDLE_SCHEMA_V3) => {
                    Ok(OptimizationStepOutcome::CurrentCandidate {
                        edit,
                        bundle: Box::new(field(&value, "bundle")?),
                        selection,
                    })
                }
                Some(evo_core::contract::BUNDLE_SCHEMA) => Ok(OptimizationStepOutcome::Candidate {
                    edit,
                    bundle: Box::new(field(&value, "bundle")?),
                    selection,
                }),
                _ => Err(Error::Invalid(
                    "unsupported durable candidate bundle schema".into(),
                )),
            }
        }
        Some("rejected") => Ok(OptimizationStepOutcome::Rejected {
            class: stored_class(&value)?,
        }),
        Some("no_change") => Ok(OptimizationStepOutcome::NoChange {
            class: stored_class(&value)?,
        }),
        Some("uncertain") => Ok(OptimizationStepOutcome::Uncertain {
            class: stored_class(&value)?,
        }),
        _ => Err(Error::Invalid(
            "invalid durable optimization outcome".into(),
        )),
    }
}

pub(crate) fn management_completed_stage_id(prepared: &StageFact) -> Result<String> {
    prepared.validate()?;
    if prepared.kind != StageFactKind::StepPrepared {
        return Err(Error::Conflict(
            "management_optimization_origin_unknown".into(),
        ));
    }
    let mut identity = prepared.clone();
    identity.kind = StageFactKind::StepCompleted;
    canonical_stage_artifact_id(&identity)
}

pub(crate) fn management_observed_stage_id(prepared: &StageFact) -> Result<String> {
    prepared.validate()?;
    if prepared.kind != StageFactKind::DispatchPrepared {
        return Err(Error::Conflict(
            "management_optimization_origin_unknown".into(),
        ));
    }
    let mut identity = prepared.clone();
    identity.kind = StageFactKind::DispatchObserved;
    canonical_stage_artifact_id(&identity)
}

pub(crate) fn management_completed_outcome(fact: &StageFact) -> Result<OptimizationStepOutcome> {
    fact.validate()?;
    if fact.kind != StageFactKind::StepCompleted {
        return Err(Error::Conflict(
            "management_optimization_origin_unknown".into(),
        ));
    }
    decode_current_outcome(fact.payload.clone())
}

fn decode_current_outcome(value: serde_json::Value) -> Result<OptimizationStepOutcome> {
    match decode_outcome(value)? {
        OptimizationStepOutcome::Candidate { .. } => Err(Error::Conflict(
            "legacy candidate is not Current input".into(),
        )),
        outcome => Ok(outcome),
    }
}

fn optimization_request_input(request: &OptimizationStepRequest<'_>) -> serde_json::Value {
    serde_json::json!({"evidence":request.evidence, "selection":request.source_selection,
        "bindings":request.source_bindings.iter().map(|b| (&b.source_id,&b.source_digest,&b.parent_family)).collect::<Vec<_>>(),
        "traces":request.traces, "context":request.model_context, "parent":request.parent_skill,
        "trusted_edit_context":format!("{:?}",request.edit_context), "edit_template":request.edit_batch_template,
        "protected_ranges":format!("{:?}",request.protected_ranges), "profile":request.bundle_context.profile,
        "baseline":request.bundle_context.baseline,"parent_strategy":request.bundle_context.parent_strategy,
        "baseline_strategy":request.bundle_context.baseline_strategy,"improver":request.bundle_context.improver_patch,
        "caps":request.bundle_context.caps,"revoked":request.bundle_context.revoked,
        "development":request.development_request,"allow_rank":request.allow_rank_call})
}

pub(crate) fn optimization_request_digest(request: &OptimizationStepRequest<'_>) -> Result<String> {
    fingerprint(&optimization_request_input(request))
}

/// Producer and consolidation consumer share the exact complete input identity.
/// A raw request digest never authenticates its compiler authority on its own.
pub(crate) fn optimization_bound_request_digest(
    request: &OptimizationStepRequest<'_>,
    inputs: &crate::model::CurrentCompilerInputUse,
) -> Result<String> {
    if fingerprint(&request.compiler_input_request())? != fingerprint(&inputs.request)? {
        return Err(Error::Conflict("step and compiler request differ".into()));
    }
    fingerprint(&(optimization_request_digest(request)?, &inputs.binding))
}

pub(crate) fn historical_optimization_bound_request_digest(
    request: &OptimizationStepRequest<'_>,
    inputs: &crate::model::CompilerInputUse,
) -> Result<String> {
    if fingerprint(&request.compiler_input_request())? != fingerprint(&inputs.request)? {
        return Err(Error::Conflict("step and compiler request differ".into()));
    }
    fingerprint(&(optimization_request_digest(request)?, &inputs.binding))
}

/// The future of a step-path call, kept on the heap.
///
/// A caller that awaits an inline `async fn` future reserves that whole state
/// machine in its own frame, and an unoptimized build (`opt-level = 0`) keeps
/// its own stack slots for it at every await site. The step path nests the
/// optimization step, its compiler-input reads and the exploration and
/// monitoring consumers, so inline it no longer fits a default 2 MiB thread
/// stack. A boxed future costs the caller one pointer. The boxed future is the
/// same future: same order, same errors, same outcome.
pub(crate) type StepFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;

/// [`crate::formal_authority::resolve_current_compiler_inputs`], boxed (`StepFuture`).
pub(crate) fn resolve_compiler_inputs_boxed<'a>(
    session: &'a mut Session,
    context: &'a Context,
    request: &'a crate::formal_authority::CompilerInputRequest,
) -> StepFuture<'a, crate::formal_authority::CurrentVerifiedCompilerInputs> {
    Box::pin(crate::formal_authority::resolve_current_compiler_inputs(
        session, context, request,
    ))
}

/// [`crate::model::CurrentCompilerInputUse::verify_current`], boxed (`StepFuture`).
pub(crate) fn verify_compiler_use_boxed<'a>(
    inputs: &'a crate::model::CurrentCompilerInputUse,
    session: &'a mut Session,
    context: &'a Context,
) -> StepFuture<'a, ()> {
    Box::pin(inputs.verify_current(session, context))
}

/// [`crate::model::ReadBoundModelRequest::verify_current`], boxed (`StepFuture`).
fn verify_bound_request_boxed<'a>(
    bound: &'a crate::model::ReadBoundModelRequest,
    session: &'a mut Session,
    context: &'a Context,
) -> StepFuture<'a, ()> {
    Box::pin(bound.verify_current(session, context))
}

/// [`crate::compiler::persist_current_authenticated_bundle`], boxed (`StepFuture`).
fn persist_authenticated_bundle_boxed<'a>(
    session: &'a mut Session,
    context: &'a Context,
    request: &'a crate::formal_authority::CompilerInputRequest,
    bundle: &'a evo_core::contract::ResolvedBundleV3,
) -> StepFuture<'a, crate::formal_authority::CurrentVerifiedCompilerInputs> {
    Box::pin(crate::compiler::persist_current_authenticated_bundle(
        session, context, request, bundle,
    ))
}

/// Runs one ordinary optimization step. The `Consolidate` base stage belongs to
/// the consolidation run alone (`MonitoringCoordinator::run_consolidation`): any
/// other caller presenting it is refused before anything is journaled or
/// dispatched.
///
/// The returned future is boxed (`StepFuture`); awaiting it is the same call.
pub fn run_optimization_step<'a>(
    model: Option<&'a dyn ModelPort>,
    runner: Option<&'a dyn DevRunner>,
    journal: Option<&'a dyn OptimizationJournal>,
    request: OptimizationStepRequest<'a>,
) -> StepFuture<'a, OptimizationStepOutcome> {
    Box::pin(async move {
        if request.model_context.stage == ModelStage::Consolidate {
            return Err(Error::Forbidden);
        }
        run_step(model, runner, journal, request, None).await
    })
}

/// Entry of `MonitoringCoordinator::run_consolidation`. The step must carry the
/// `Consolidate` base stage, which meters every model call of the step under the
/// `Consolidation` budget stage; any other base stage is refused before anything
/// is journaled or dispatched.
// The outer Result is child admission: no StepPrepared or outbound work has
// started. The inner Result preserves the existing paid/uncertain execution path.
pub(crate) fn run_consolidation_step<'a>(
    model: Option<&'a dyn ModelPort>,
    runner: Option<&'a dyn DevRunner>,
    journal: Option<&'a dyn OptimizationJournal>,
    request: OptimizationStepRequest<'a>,
    original: &'a crate::model::CurrentCompilerInputUse,
    store: &'a Store,
    context: &'a Context,
) -> StepFuture<'a, Result<OptimizationStepOutcome>> {
    Box::pin(run_consolidation_step_unboxed(
        model, runner, journal, request, original, store, context,
    ))
}

async fn run_consolidation_step_unboxed(
    model: Option<&dyn ModelPort>,
    runner: Option<&dyn DevRunner>,
    journal: Option<&dyn OptimizationJournal>,
    request: OptimizationStepRequest<'_>,
    original: &crate::model::CurrentCompilerInputUse,
    store: &Store,
    context: &Context,
) -> Result<Result<OptimizationStepOutcome>> {
    if request.model_context.stage != ModelStage::Consolidate {
        return Err(Error::Forbidden);
    }
    let journal = journal.ok_or(Error::NotFound)?;
    let compiler_request = request.compiler_input_request();
    if fingerprint(&compiler_request)? != fingerprint(&original.request)? {
        return Err(Error::Conflict(
            "consolidation child request differs from captured claim".into(),
        ));
    }
    // Retain legitimate fixture/API setup, then authenticate the original A in
    // the actual reader Session. A fresh answer B cannot replace the claim input.
    let fresh = journal.current_compiler_inputs(&compiler_request).await?;
    let fixed = FixedConsolidationInputs {
        store,
        context,
        original,
    };
    let verified = fixed.resolve_current(&compiler_request).await?;
    if fingerprint(fresh.binding())? != fingerprint(&original.binding)?
        || fingerprint(verified.binding())? != fingerprint(&original.binding)?
    {
        return Err(Error::Conflict(
            "consolidation child binding differs from captured claim".into(),
        ));
    }
    Ok(run_step(model, runner, Some(journal), request, Some(fixed)).await)
}

fn run_step<'a>(
    model: Option<&'a dyn ModelPort>,
    runner: Option<&'a dyn DevRunner>,
    journal: Option<&'a dyn OptimizationJournal>,
    request: OptimizationStepRequest<'a>,
    fixed_consolidation_inputs: Option<FixedConsolidationInputs<'a>>,
) -> StepFuture<'a, OptimizationStepOutcome> {
    Box::pin(run_step_unboxed(
        model,
        runner,
        journal,
        request,
        fixed_consolidation_inputs,
    ))
}

async fn run_step_unboxed(
    model: Option<&dyn ModelPort>,
    runner: Option<&dyn DevRunner>,
    journal: Option<&dyn OptimizationJournal>,
    request: OptimizationStepRequest<'_>,
    fixed_consolidation_inputs: Option<FixedConsolidationInputs<'_>>,
) -> Result<OptimizationStepOutcome> {
    let journal = journal.ok_or(Error::NotFound)?;
    let compiler_use = match fixed_consolidation_inputs {
        Some(fixed) => fixed.original.clone(),
        None => {
            let inputs = journal
                .current_compiler_inputs(&request.compiler_input_request())
                .await?;
            crate::model::CurrentCompilerInputUse::new(
                request.compiler_input_request(),
                inputs.binding().clone(),
            )
        }
    };
    let mut input = optimization_request_input(&request);
    input["compiler_request"] =
        serde_json::to_value(&compiler_use.request).map_err(|_| Error::Internal)?;
    input["compiler_binding"] =
        serde_json::to_value(&compiler_use.binding).map_err(|_| Error::Internal)?;
    let context = request.model_context.clone();
    let prepared = recovery_fact(
        &context,
        OptimizationJournalStage::Merge,
        StageFactKind::StepPrepared,
        context.request_id.clone(),
        optimization_bound_request_digest(&request, &compiler_use)?,
        input,
    )?;
    let mut terminal = recovery_fact(
        &context,
        OptimizationJournalStage::Merge,
        StageFactKind::StepCompleted,
        context.request_id.clone(),
        prepared.input_digest.clone(),
        serde_json::json!({}),
    )?;
    // No outbound action, including a cached continuation, is allowed without the current grant.
    if validate_outbound_grant(request.source_selection).is_err() {
        if let Some(old) = journal
            .lookup_source_bound(&terminal.artifact_id, &compiler_use)
            .await?
        {
            if old.input_digest != terminal.input_digest {
                return Err(Error::Conflict("terminal input differs".into()));
            }
            return decode_current_outcome(old.payload);
        }
        let class = StepTerminalClass::GrantUnavailable;
        commit_terminal(
            journal,
            &request.model_context,
            StageFactKind::TerminalRejected,
            &class,
            vec![],
        )
        .await?;
        terminal.payload = encode_outcome(&OptimizationStepOutcome::Rejected { class })?;
        journal
            .commit_source_bound(terminal.seal()?, &compiler_use)
            .await?;
        return Ok(OptimizationStepOutcome::Rejected { class });
    }
    journal
        .verify_sources(
            request.source_selection,
            request.evidence,
            request.source_bindings,
            &request.traces,
            request.model_context.revoke_watermark,
        )
        .await?;
    if request.model_context.namespace != request.development_request.namespace
        || request.model_context.episode_id != request.development_request.episode_id
        || request.model_context.step != request.development_request.step
        || request.model_context.attempt != request.development_request.attempt
        || request.model_context.revoke_watermark != request.development_request.revoke_watermark
    {
        return Err(Error::Conflict("step/development scope differs".into()));
    }
    let legacy_prepared = journal
        .lookup_source_bound(&prepared.artifact_id, &compiler_use)
        .await?;
    let mut current_prepared = prepared.clone();
    current_prepared.schema_version = OPTIMIZATION_STAGE_FACT_SCHEMA_V2.into();
    let current_id = canonical_stage_artifact_id(&current_prepared)?;
    let current_prepared = journal
        .lookup_source_bound(&current_id, &compiler_use)
        .await?;
    let existing_prepared = legacy_prepared.or(current_prepared);
    if let Some(old) = &existing_prepared
        && old.input_digest != prepared.input_digest
    {
        return Err(Error::Conflict(
            "same optimization key has different full input".into(),
        ));
    }
    if let Some(old) = journal
        .lookup_source_bound(&terminal.artifact_id, &compiler_use)
        .await?
    {
        if old.input_digest != prepared.input_digest {
            return Err(Error::Conflict("terminal input differs".into()));
        }
        return decode_current_outcome(old.payload);
    }
    // Existing v1 claims retain their original bytes and resume through their
    // durable per-dispatch claims. Only a new step creates a v2 job intent.
    let prepared = match existing_prepared {
        Some(old) => old,
        None => {
            let group_id = context.request_id.clone();
            let intent = seal_job_intent(
                format!("direct-{}", context.request_id),
                OptimizationJobEntry::Direct,
                vec![optimization_job_member(
                    &group_id,
                    &request,
                    compiler_use.clone(),
                )?],
            )?;
            journal
                .claim_optimization_job(intent)
                .await?
                .into_iter()
                .next()
                .ok_or(Error::Internal)?
        }
    };
    let recovery = RecoveryJournal {
        inner: journal,
        sources: request.source_selection.run_ids.clone(),
        watermark: context.revoke_watermark,
        step_id: prepared.artifact_id.clone(),
        grant_id: format!("optgrant-{}", fingerprint(request.source_selection)?),
        stage_ids: std::sync::Mutex::new(BTreeSet::from([prepared.artifact_id.clone()])),
        compiler_use: compiler_use.clone(),
        fixed_consolidation_inputs,
    };
    if let Some(old) = recovery.lookup(&prepared.artifact_id).await?
        && old.input_digest != prepared.input_digest
    {
        return Err(Error::Conflict(
            "same optimization key has different full input".into(),
        ));
    }
    if let Some(old) = recovery.lookup(&terminal.artifact_id).await? {
        if old.input_digest != prepared.input_digest {
            return Err(Error::Conflict("terminal input differs".into()));
        }
        return decode_current_outcome(old.payload);
    }
    let uncertain = std::sync::Mutex::new(None);
    let development_control = runner.and_then(|runner| runner.development_control_selector());
    let model = RecoveryModel {
        port: model.ok_or(Error::NotFound)?,
        journal: &recovery,
        context: &context,
        uncertain: &uncertain,
        development_control,
    };
    let runner = RecoveryRunner {
        runner: runner.ok_or(Error::NotFound)?,
        journal: &recovery,
        context: &context,
        uncertain: &uncertain,
    };
    let result =
        run_optimization_step_inner(Some(&model), Some(&runner), Some(&recovery), request).await;
    // A refused clock forbids a terminal write even if a later audit clock recovers.
    if matches!(&result, Err(Error::ClockRegressed)) {
        return Err(Error::ClockRegressed);
    }
    let outcome = if let Some(class) = uncertain.into_inner().map_err(|_| Error::Internal)? {
        OptimizationStepOutcome::Uncertain { class }
    } else {
        match result {
            Ok(v) => v,
            // Any other refusal is recorded by the kind of the error, never by its
            // message: it can echo a source, a model answer or a store.
            Err(e) => OptimizationStepOutcome::Rejected {
                class: StepTerminalClass::StepError {
                    error: StepErrorKind::from(&e),
                },
            },
        }
    };
    terminal.payload = encode_outcome(&outcome)?;
    terminal.dependencies.extend(
        recovery
            .stage_ids
            .lock()
            .map_err(|_| Error::Internal)?
            .iter()
            .map(|id| dependency("artifact", id.clone())),
    );
    recovery.commit(terminal.seal()?).await?;
    Ok(outcome)
}

/// A stage fact also carries scalar ledger ids, comparison hashes and the
/// namespace watermark. Those are values, not objects in `objects`. Their
/// existing gates validate them; billing closure is verified against the root
/// ledger by the formal issuer. Every actual content read becomes a real edge.
async fn put_stage_content_edges(s: &mut Session, ctx: &Context, fact: &StageFact) -> Result<()> {
    for d in &fact.dependencies {
        match d.kind.as_str() {
            "artifact" | "run" | "release" | "formal_parent" | "pointer" | "receipt" => {
                // Late observations retain accounting truth after revocation;
                // the caller redacts answers and ordinary consumers still gate.
                s.put_edge(ctx, "artifact", &fact.artifact_id, &d.kind, &d.id)
                    .await?;
            }
            "bundle" => {
                let id = format!("formal-bundle-{}", d.id);
                if s.get::<serde_json::Value>(ctx, "artifact", &id)
                    .await?
                    .is_some()
                {
                    s.put_edge(ctx, "artifact", &fact.artifact_id, "artifact", &id)
                        .await?;
                }
            }
            "environment"
                if fact.stage == OptimizationJournalStage::Development
                    && fact.kind == StageFactKind::DevelopmentRequestPrepared => {}
            "revoke_watermark" | "execution" | "grader" | "model_receipt" => {}
            _ => return Err(Error::Conflict("unsupported stage dependency kind".into())),
        }
    }
    if let Some(value) = fact.payload.get("compiler_binding") {
        let binding: crate::formal_authority::CurrentFormalCompilerInputBinding =
            serde_json::from_value(value.clone()).map_err(|_| Error::Forbidden)?;
        for r in binding.closure.nodes {
            s.put_edge(ctx, "artifact", &fact.artifact_id, &r.kind, &r.id)
                .await?;
        }
    }
    Ok(())
}

/// Boxed (`StepFuture`); the body is `validate_live_fact_unboxed`.
fn validate_live_fact<'a>(
    session: &'a mut evo_storage::Session,
    context: &'a Context,
    fact: &'a StageFact,
    original_inputs: Option<&'a crate::model::CurrentCompilerInputUse>,
) -> StepFuture<'a, ()> {
    Box::pin(validate_live_fact_unboxed(
        session,
        context,
        fact,
        original_inputs,
    ))
}

async fn validate_live_fact_unboxed(
    session: &mut evo_storage::Session,
    context: &Context,
    fact: &StageFact,
    original_inputs: Option<&crate::model::CurrentCompilerInputUse>,
) -> Result<()> {
    let environments = fact
        .dependencies
        .iter()
        .filter(|dependency| dependency.kind == "environment")
        .collect::<Vec<_>>();
    if !environments.is_empty() || fact.kind == StageFactKind::DevelopmentRequestPrepared {
        if fact.stage != OptimizationJournalStage::Development
            || fact.kind != StageFactKind::DevelopmentRequestPrepared
            || environments.len() != 1
        {
            return Err(Error::Conflict(
                "environment dependency requires one development request".into(),
            ));
        }
        // The caller has verified these original inputs in this same Session.
        // An environment digest is a value of that request, never an object id.
        let inputs = original_inputs.ok_or(Error::Forbidden)?;
        let request: DevelopmentRunRequest = serde_json::from_value(fact.payload.clone())
            .map_err(|_| Error::Invalid("development request fact payload is invalid".into()))?;
        validate_development_request(&request)?;
        validate_digest(&environments[0].id, "stage environment digest")?;
        if fact.namespace != request.namespace
            || fact.episode_id != request.episode_id
            || fact.step != request.step
            || fact.attempt != request.attempt
            || fact.request_id != request.request_id
            || fact.input_digest != request.manifest.digest
            || request.namespace != inputs.binding.namespace
            || request.purpose != inputs.request.purpose
            || request.purpose != inputs.binding.purpose
            || request.revoke_watermark != inputs.request.revoke_watermark
            || request.environment_digest != inputs.request.environment_digest
            || request.environment_digest != inputs.binding.environment_digest
            || environments[0].id != request.environment_digest
        {
            return Err(Error::Conflict(
                "development environment differs from original compiler input".into(),
            ));
        }
    }
    for dependency in &fact.dependencies {
        if !matches!(
            dependency.kind.as_str(),
            "artifact"
                | "run"
                | "release"
                | "formal_parent"
                | "pointer"
                | "receipt"
                | "bundle"
                | "environment"
                | "revoke_watermark"
                | "execution"
                | "grader"
                | "model_receipt"
        ) {
            return Err(Error::Conflict("unsupported stage dependency kind".into()));
        }
    }
    if let Some(value) = fact.payload.get("compiler_binding") {
        let _: crate::formal_authority::CurrentFormalCompilerInputBinding =
            serde_json::from_value(value.clone()).map_err(|_| Error::Forbidden)?;
    }
    if fact.kind == StageFactKind::StepPrepared && fact.payload.get("compiler_request").is_some() {
        let request: crate::formal_authority::CompilerInputRequest =
            serde_json::from_value(fact.payload["compiler_request"].clone())
                .map_err(|_| Error::Forbidden)?;
        let recorded: crate::formal_authority::CurrentFormalCompilerInputBinding =
            serde_json::from_value(fact.payload["compiler_binding"].clone())
                .map_err(|_| Error::Forbidden)?;
        let verified = resolve_compiler_inputs_boxed(session, context, &request).await?;
        if fingerprint(verified.binding())? != fingerprint(&recorded)? {
            return Err(Error::Conflict(
                "prepared inputs changed before claim".into(),
            ));
        }
    }
    if fact.kind == StageFactKind::DispatchPrepared
        && fact.stage != OptimizationJournalStage::Development
    {
        let bound: crate::model::ReadBoundModelRequest =
            serde_json::from_value(fact.payload.clone()).map_err(|_| {
                Error::Conflict("dispatch claim lacks complete compiler input".into())
            })?;
        verify_bound_request_boxed(&bound, session, context).await?;
        if fact.input_digest != fingerprint(&bound)? {
            return Err(Error::Conflict("dispatch claim input differs".into()));
        }
    }
    if fact.kind == StageFactKind::EditCompiled {
        let request: crate::formal_authority::CompilerInputRequest =
            serde_json::from_value(fact.payload["compiler_request"].clone()).map_err(|_| {
                Error::Conflict("edit fact lacks authenticated compiler request".into())
            })?;
        let bundle: evo_core::contract::ResolvedBundleV3 =
            serde_json::from_value(fact.payload["bundle"].clone()).map_err(|_| Error::Internal)?;
        let inputs = resolve_compiler_inputs_boxed(session, context, &request).await?;
        inputs.replay(&bundle)?;
        let recorded_binding: crate::formal_authority::CurrentFormalCompilerInputBinding =
            serde_json::from_value(fact.payload["compiler_binding"].clone())
                .map_err(|_| Error::Forbidden)?;
        if fingerprint(inputs.binding())? != fingerprint(&recorded_binding)? {
            return Err(Error::Conflict(
                "edit fact compiler binding changed before commit".into(),
            ));
        }
        Box::pin(crate::compiler::preflight_current_authenticated_bundle(
            session, context, &request, &bundle,
        ))
        .await?;
    }
    // Raw late receipts preserve billing/audit truth; every consumer still checks their watermark.
    // What such a receipt holds of a revoked source's answer is not kept: `commit` stores
    // it redacted (`run_dependency_revoked`).
    if fact.kind == StageFactKind::DispatchObserved {
        return Ok(());
    }
    if let Some(w) = fact
        .dependencies
        .iter()
        .find(|d| d.kind == "revoke_watermark")
    {
        let expected = w.id.parse::<u64>().map_err(|_| Error::Internal)?;
        let ids = fact
            .dependencies
            .iter()
            .filter(|d| d.kind == "run")
            .map(|d| d.id.clone())
            .collect::<Vec<_>>();
        crate::evidence::validate_stored_sources(session, context, &ids, expected).await?;
    }
    Ok(())
}

/// Whether `fact` holds the answer of a model: the observation of a model call (the
/// whole `ModelResponse`, or the outcome built from it) of a model stage. The
/// scores-only observation of the development runner holds none, and is not handled.
fn holds_model_output(fact: &StageFact) -> bool {
    matches!(
        fact.kind,
        StageFactKind::DispatchObserved | StageFactKind::ResponseObserved
    ) && fact.stage != OptimizationJournalStage::Development
}

/// Full compiler content sources keep their typed identity during late receipt
/// storage. A tombstone for another supported kind does not delete this source;
/// an unreadable or unknown-kind tombstone fails closed.
async fn compiler_source_revoked(
    session: &mut Session,
    context: &Context,
    inputs: &crate::model::CurrentCompilerInputUse,
) -> Result<bool> {
    for node in &inputs.binding.closure.nodes {
        let Some(body) = session
            .get::<serde_json::Value>(context, "tombstone", &node.id)
            .await?
        else {
            continue;
        };
        let tombstone = serde_json::from_value::<RevokeTombstone>(body).ok();
        match tombstone {
            Some(tombstone)
                if matches!(tombstone.source_kind.as_str(), "run" | "artifact")
                    && tombstone.source_kind != node.kind => {}
            _ => return Ok(true),
        }
    }
    Ok(false)
}

/// Whether a run `fact` depends on was revoked as a run, inside the caller's
/// transaction. The tombstone of the run decides, and nothing else:
///
/// * not the watermark, which any revocation moves (another source's included): a
///   fact over live runs must not be redacted because something unrelated was
///   revoked, and the consumers of such a fact still check the watermark on read;
/// * the kind is compared exactly: a tombstone is keyed by the id of its source
///   alone and records the kind it was written for, so the tombstone of an artifact
///   that shares the id of a run revokes the artifact, not the run, and spares the
///   fact. Every other tombstone revokes: one written for a run, and one that cannot
///   be read as a tombstone `begin_revoke` writes (a kind it does not write, or a
///   body that does not decode) cannot be matched to anything and fails closed, the
///   rule of the other tombstone gates (the management submit check, the budget
///   reservation, dispatch and settlement gates). Production never writes such a
///   tombstone; the rule only decides what a hand-written one means. (The readers of
///   the fact go further: `validate_stored_sources` takes any tombstone for a
///   revocation.)
async fn run_dependency_revoked(
    session: &mut Session,
    context: &Context,
    fact: &StageFact,
) -> Result<bool> {
    for dependency in fact.dependencies.iter().filter(|d| d.kind == "run") {
        let Some(body) = session
            .get::<serde_json::Value>(context, "tombstone", &dependency.id)
            .await?
        else {
            continue;
        };
        let source_kind = serde_json::from_value::<RevokeTombstone>(body)
            .ok()
            .map(|tombstone| tombstone.source_kind);
        if source_kind.as_deref() != Some("artifact") {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod step_terminal_class_tests {
    use super::*;
    use serde_json::json;
    use std::collections::BTreeSet;

    /// One value of every variant (and of every typed field that decides a code). A
    /// variant added to the enum has to be named here: [`ordinal`] matches without a
    /// wildcard, so it does not compile until it is.
    fn every_class() -> Vec<StepTerminalClass> {
        use StepTerminalClass as C;
        let mut classes = vec![
            C::NoEligibleReflectionBatch,
            C::NoEditSuggestions,
            C::EditProducedNoChange,
            C::KeepIncumbentNotImproved {
                parent_total_micros: 500_000,
                candidate_total_micros: 400_000,
            },
            C::KeepIncumbentRetentionBroken {
                parent_total_micros: 500_000,
                candidate_total_micros: 900_000,
            },
            C::GrantUnavailable,
            C::SuggestionShapeInvalid,
            C::SuggestionPoolUnranked,
            C::EditCompileFailed,
            C::BundleCompileFailed,
            C::DevelopmentReportRejected,
            C::ModelUsageUnknown,
            C::ModelDispatchUnrecorded,
            C::ModelDispatchConcurrent,
            C::ModelTransportOutcomeUnknown,
            C::DevelopmentExecutionUnrecorded,
            C::DevelopmentExecutionConcurrent,
            C::DevelopmentExecutionOutcomeUnknown,
            C::CancelledOrUncertain,
            C::OptimizationDispatchOutcomeUncertain,
            C::ExplorationSourceClosureChangedAfterDispatch,
            C::ExplorationPrefixChangedAfterDispatch,
            C::ClaimInputsChangedAfterDispatch,
            C::RecoverTargetMissing,
            C::DevelopmentEvidenceUnverified,
            C::CandidateMaterialUnavailable,
            C::CandidateObserved,
            C::FixtureEvidenceNotAccepted,
            C::DevelopmentEvidenceRejected,
            C::LegacyUnclassified,
        ];
        classes.extend(
            [
                ModelRejectionKind::Unauthorized,
                ModelRejectionKind::BudgetUnavailable,
                ModelRejectionKind::InvalidRequest,
                ModelRejectionKind::ProviderRejected,
                ModelRejectionKind::CancelledBeforeDispatch,
                ModelRejectionKind::CancelledAfterDispatch,
            ]
            .map(|kind| C::ModelRejected { kind }),
        );
        classes.extend(
            [
                StepErrorKind::Invalid,
                StepErrorKind::Forbidden,
                StepErrorKind::NotFound,
                StepErrorKind::Budget,
                StepErrorKind::Conflict,
                StepErrorKind::Cancelled,
                StepErrorKind::Internal,
            ]
            .map(|error| C::StepError { error }),
        );
        classes
    }

    /// The position of a variant in the declaration, with no wildcard: it exists to
    /// stop compiling when a variant is added without being listed above.
    fn ordinal(class: &StepTerminalClass) -> usize {
        use StepTerminalClass as C;
        match class {
            C::NoEligibleReflectionBatch => 0,
            C::NoEditSuggestions => 1,
            C::EditProducedNoChange => 2,
            C::KeepIncumbentNotImproved { .. } => 3,
            C::KeepIncumbentRetentionBroken { .. } => 4,
            C::GrantUnavailable => 5,
            C::ModelRejected { .. } => 6,
            C::SuggestionShapeInvalid => 7,
            C::SuggestionPoolUnranked => 8,
            C::EditCompileFailed => 9,
            C::BundleCompileFailed => 10,
            C::DevelopmentReportRejected => 11,
            C::StepError { .. } => 12,
            C::ModelUsageUnknown => 13,
            C::ModelDispatchUnrecorded => 14,
            C::ModelDispatchConcurrent => 15,
            C::ModelTransportOutcomeUnknown => 16,
            C::DevelopmentExecutionUnrecorded => 17,
            C::DevelopmentExecutionConcurrent => 18,
            C::DevelopmentExecutionOutcomeUnknown => 19,
            C::CancelledOrUncertain => 20,
            C::OptimizationDispatchOutcomeUncertain => 21,
            C::ExplorationSourceClosureChangedAfterDispatch => 22,
            C::ExplorationPrefixChangedAfterDispatch => 23,
            C::ClaimInputsChangedAfterDispatch => 24,
            C::RecoverTargetMissing => 25,
            C::DevelopmentEvidenceUnverified => 26,
            C::CandidateMaterialUnavailable => 27,
            C::CandidateObserved => 28,
            C::FixtureEvidenceNotAccepted => 29,
            C::DevelopmentEvidenceRejected => 30,
            C::LegacyUnclassified => 31,
        }
    }

    #[test]
    fn every_variant_is_listed_and_has_its_own_fixed_snake_case_code() {
        let classes = every_class();
        let variants: BTreeSet<usize> = classes.iter().map(ordinal).collect();
        assert_eq!(variants, (0..=31).collect::<BTreeSet<_>>());
        let codes: BTreeSet<&str> = classes.iter().map(StepTerminalClass::code).collect();
        assert_eq!(codes.len(), classes.len(), "two classes share a code");
        for code in &codes {
            assert!(
                !code.is_empty()
                    && code.len() <= 64
                    && code
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte == b'_'),
                "{code}"
            );
        }
    }

    #[test]
    fn the_serialized_tag_of_a_class_is_its_code_unless_a_typed_field_decides_the_code() {
        for class in every_class() {
            let value = serde_json::to_value(class).unwrap();
            let tag = value["class"].as_str().unwrap();
            match class {
                StepTerminalClass::ModelRejected { kind } => {
                    assert_eq!(tag, "model_rejected");
                    assert_eq!(
                        class.code(),
                        format!("model_rejected_{}", rejection_kind_code(kind))
                    );
                    assert_eq!(value["kind"], json!(rejection_kind_code(kind)));
                }
                StepTerminalClass::StepError { error } => {
                    assert_eq!(tag, "step_error");
                    assert_eq!(class.code(), format!("step_error_{}", error.code()));
                    assert_eq!(value["error"], json!(error.code()));
                }
                _ => assert_eq!(tag, class.code(), "{class:?}"),
            }
        }
    }

    #[test]
    fn a_class_round_trips_through_json_and_is_read_strictly() {
        for class in every_class() {
            let value = serde_json::to_value(class).unwrap();
            assert_eq!(
                serde_json::from_value::<StepTerminalClass>(value).unwrap(),
                class
            );
        }
        // The totals of a kept incumbent are numbers and nothing else.
        let kept = StepTerminalClass::KeepIncumbentNotImproved {
            parent_total_micros: 7,
            candidate_total_micros: 3,
        };
        assert_eq!(
            serde_json::to_value(kept).unwrap(),
            json!({
                "class": "keep_incumbent_not_improved",
                "parent_total_micros": 7,
                "candidate_total_micros": 3,
            })
        );
        // A class that is not one of the closed set, a typed field outside its set or of
        // the wrong type, a typed field that is missing and a value that is no object
        // are refused. (A field the class does not have is not read, so no text under
        // another name is carried by it.)
        for forged in [
            json!({"class": "something_else"}),
            json!({"class": "model_rejected", "kind": "politely_declined"}),
            json!({"class": "model_rejected"}),
            json!({"class": "step_error", "error": "boom"}),
            json!({"class": "keep_incumbent_not_improved", "parent_total_micros": "7"}),
            json!({"class": "keep_incumbent_retention_broken", "parent_total_micros": 7}),
            json!("no_edit_suggestions"),
            json!(null),
        ] {
            assert!(
                serde_json::from_value::<StepTerminalClass>(forged.clone()).is_err(),
                "{forged}"
            );
        }
    }

    #[test]
    fn an_error_is_kept_as_its_kind_alone() {
        for (error, kind, code) in [
            (
                Error::Invalid("echoes a source".into()),
                StepErrorKind::Invalid,
                "invalid",
            ),
            (Error::Forbidden, StepErrorKind::Forbidden, "forbidden"),
            (Error::NotFound, StepErrorKind::NotFound, "not_found"),
            (Error::Budget, StepErrorKind::Budget, "budget"),
            (
                Error::Conflict("echoes a store".into()),
                StepErrorKind::Conflict,
                "conflict",
            ),
            (Error::Cancelled, StepErrorKind::Cancelled, "cancelled"),
            (Error::Internal, StepErrorKind::Internal, "internal"),
        ] {
            assert_eq!(StepErrorKind::from(&error), kind);
            assert_eq!(kind.code(), code);
        }
    }

    #[test]
    fn a_terminal_payload_is_the_status_the_code_and_the_class_and_reads_back() {
        for class in every_class() {
            for (status, outcome) in [
                ("no_change", OptimizationStepOutcome::NoChange { class }),
                ("rejected", OptimizationStepOutcome::Rejected { class }),
                ("uncertain", OptimizationStepOutcome::Uncertain { class }),
            ] {
                let payload = encode_outcome(&outcome).unwrap();
                assert_eq!(payload["status"], status);
                assert_eq!(payload["reason"], class.code());
                assert_eq!(payload["class"], serde_json::to_value(class).unwrap());
                let read = match (status, decode_outcome(payload).unwrap()) {
                    ("no_change", OptimizationStepOutcome::NoChange { class }) => class,
                    ("rejected", OptimizationStepOutcome::Rejected { class }) => class,
                    ("uncertain", OptimizationStepOutcome::Uncertain { class }) => class,
                    (status, other) => panic!("{status} read back as {other:?}"),
                };
                assert_eq!(read, class);
            }
        }
    }

    #[test]
    fn a_terminal_journaled_as_free_text_reads_as_unclassified_and_carries_no_text() {
        for (status, free_text) in [
            ("no_change", "model returned no edit suggestions"),
            (
                "rejected",
                "invalid input: invalid optimizer suggestions: unknown field `x`",
            ),
            (
                "uncertain",
                "model transport outcome unknown: state conflict: words",
            ),
        ] {
            let read = decode_outcome(json!({"status": status, "reason": free_text})).unwrap();
            let class = match read {
                OptimizationStepOutcome::NoChange { class }
                | OptimizationStepOutcome::Rejected { class }
                | OptimizationStepOutcome::Uncertain { class } => class,
                OptimizationStepOutcome::Candidate { .. }
                | OptimizationStepOutcome::CurrentCandidate { .. } => panic!("{status}"),
            };
            assert_eq!(class, StepTerminalClass::LegacyUnclassified);
            assert_eq!(class.code(), "legacy_unclassified");
        }
        // A class that is not one of the closed set is a corrupt terminal, not a text.
        assert!(matches!(
            decode_outcome(json!({"status": "rejected", "reason": "x", "class": {"class": "x"}})),
            Err(Error::Internal)
        ));
        // And an unknown status is refused as it always was.
        assert!(decode_outcome(json!({"status": "approved", "reason": "x"})).is_err());
    }

    /// A development request and its report over `results.len()` tasks:
    /// `(parent score, candidate score, parent passed, candidate passed)` per task.
    fn development_pair(
        results: &[(u32, u32, bool, bool)],
    ) -> (DevelopmentRunRequest, DevelopmentRunReport) {
        let tasks: Vec<DevelopmentTask> = (0..results.len())
            .map(|index| DevelopmentTask {
                id: format!("task-{index}"),
                parent_family: "family".into(),
                input_digest: evo_core::hash(format!("task-{index}").as_bytes()),
            })
            .collect();
        let manifest = DevelopmentManifest::build("manifest", tasks).unwrap();
        let request = DevelopmentRunRequest {
            request_id: "development-request".into(),
            namespace: "n".into(),
            purpose: Purpose::Development,
            episode_id: "episode".into(),
            step: 1,
            attempt: 1,
            manifest: manifest.clone(),
            parent_bundle_digest: evo_core::hash(b"parent"),
            candidate_bundle_digest: evo_core::hash(b"candidate"),
            environment_digest: evo_core::hash(b"environment"),
            grader_digest: evo_core::hash(b"grader"),
            rules_digest: evo_core::hash(b"rules"),
            tools_digest: evo_core::hash(b"tools"),
            revoke_watermark: 1,
            idempotency_key: "idempotency".into(),
        };
        let report = DevelopmentRunReport {
            request_id: request.request_id.clone(),
            manifest_digest: manifest.digest,
            parent_bundle_digest: request.parent_bundle_digest.clone(),
            candidate_bundle_digest: request.candidate_bundle_digest.clone(),
            environment_digest: request.environment_digest.clone(),
            grader_digest: request.grader_digest.clone(),
            results: results
                .iter()
                .enumerate()
                .map(
                    |(index, (parent, candidate, parent_passed, candidate_passed))| {
                        PairedTaskResult {
                            task_id: format!("task-{index}"),
                            parent_score_micros: *parent,
                            candidate_score_micros: *candidate,
                            parent_passed: *parent_passed,
                            candidate_passed: *candidate_passed,
                            parent_execution_id: format!("parent-{index}"),
                            candidate_execution_id: format!("candidate-{index}"),
                            grader_receipt_digest: evo_core::hash(
                                format!("grade-{index}").as_bytes(),
                            ),
                        }
                    },
                )
                .collect(),
            execution_receipt_id: "execution".into(),
            usage_record_ids: vec![],
            provenance: DevelopmentExecutionProvenance::Fixture,
        };
        (request, report)
    }

    #[test]
    fn a_kept_incumbent_is_told_apart_by_the_retention_of_passes_and_carries_only_the_totals() {
        use DevelopmentSelectionDecision::{AcceptCandidate, KeepIncumbent};
        // `(results, decision, preserves passes, class)`.
        type Case = (
            Vec<(u32, u32, bool, bool)>,
            DevelopmentSelectionDecision,
            bool,
            Option<StepTerminalClass>,
        );
        let cases: Vec<Case> = vec![
            // Strictly better with every pass kept: the candidate is accepted.
            (
                vec![(500_000, 900_000, true, true)],
                AcceptCandidate,
                true,
                None,
            ),
            // Equal totals, every pass kept: not improved.
            (
                vec![(500_000, 500_000, true, true)],
                KeepIncumbent,
                true,
                Some(StepTerminalClass::KeepIncumbentNotImproved {
                    parent_total_micros: 500_000,
                    candidate_total_micros: 500_000,
                }),
            ),
            // A lower total, every pass kept: not improved.
            (
                vec![(500_000, 100_000, false, false)],
                KeepIncumbent,
                true,
                Some(StepTerminalClass::KeepIncumbentNotImproved {
                    parent_total_micros: 500_000,
                    candidate_total_micros: 100_000,
                }),
            ),
            // A higher total that loses a task the incumbent passed: retention broken.
            (
                vec![(400_000, 900_000, true, false)],
                KeepIncumbent,
                false,
                Some(StepTerminalClass::KeepIncumbentRetentionBroken {
                    parent_total_micros: 400_000,
                    candidate_total_micros: 900_000,
                }),
            ),
            // The same over two tasks, one lost and one gained.
            (
                vec![
                    (400_000, 100_000, true, false),
                    (100_000, 900_000, false, true),
                ],
                KeepIncumbent,
                false,
                Some(StepTerminalClass::KeepIncumbentRetentionBroken {
                    parent_total_micros: 500_000,
                    candidate_total_micros: 1_000_000,
                }),
            ),
            // A lower total that also loses a pass: retention is what broke.
            (
                vec![(500_000, 100_000, true, false)],
                KeepIncumbent,
                false,
                Some(StepTerminalClass::KeepIncumbentRetentionBroken {
                    parent_total_micros: 500_000,
                    candidate_total_micros: 100_000,
                }),
            ),
        ];
        for (results, decision, preserves, class) in cases {
            let (request, report) = development_pair(&results);
            let (selection, preserved) = select_development_detailed(&request, &report).unwrap();
            assert_eq!(selection.decision, decision, "{results:?}");
            assert_eq!(preserved, preserves, "{results:?}");
            // The public selection is the same one.
            let public = select_development(&request, &report).unwrap();
            assert_eq!(
                serde_json::to_value(&public).unwrap(),
                serde_json::to_value(&selection).unwrap(),
                "{results:?}"
            );
            if decision == KeepIncumbent {
                assert_eq!(
                    Some(keep_incumbent_class(&selection, preserved)),
                    class,
                    "{results:?}"
                );
            }
        }
    }

    #[test]
    fn a_journaled_rejection_keeps_its_kind_and_receipt_and_never_the_providers_words() {
        let receipt = ModelExecutionReceipt {
            call_id: "call".into(),
            dispatch_id: "dispatch".into(),
            root_budget_id: "root".into(),
            provider_request_id: "provider".into(),
            usage_record_id: "usage".into(),
            provenance: crate::model::ModelExecutionProvenance::Fixture,
        };
        for kind in [
            ModelRejectionKind::Unauthorized,
            ModelRejectionKind::BudgetUnavailable,
            ModelRejectionKind::InvalidRequest,
            ModelRejectionKind::ProviderRejected,
            ModelRejectionKind::CancelledBeforeDispatch,
            ModelRejectionKind::CancelledAfterDispatch,
        ] {
            let dispatch = match kind {
                ModelRejectionKind::ProviderRejected
                | ModelRejectionKind::CancelledAfterDispatch => {
                    crate::model::RejectedDispatch::Dispatched {
                        receipt: receipt.clone(),
                    }
                }
                _ => crate::model::RejectedDispatch::NotDispatched,
            };
            let rejected = ModelResponse::Rejected {
                request_id: "request".into(),
                kind,
                reason: "the provider's own words".into(),
                dispatch: dispatch.clone(),
            };
            let kept = journaled_response(&rejected).unwrap();
            assert!(!kept.to_string().contains("own words"), "{kept}");
            // It is still a rejection that reads back, with the same kind and dispatch,
            // and its reason is a non-empty text (the model response contract).
            let read: ModelResponse = serde_json::from_value(kept).unwrap();
            let ModelResponse::Rejected {
                kind: read_kind,
                reason,
                dispatch: read_dispatch,
                ..
            } = read
            else {
                panic!("a rejection reads back as something else");
            };
            assert_eq!((read_kind, read_dispatch), (kind, dispatch));
            assert_eq!(reason, rejection_kind_code(kind));
        }
        // An answer that completed is the model's work product and is kept whole.
        let completed = ModelResponse::Completed {
            request_id: "request".into(),
            response_id: "response".into(),
            actual_model_digest: evo_core::hash(b"model"),
            input_digest: evo_core::hash(b"input"),
            output: "[]".into(),
            output_digest: evo_core::hash(b"[]"),
            execution_receipt: receipt,
        };
        assert_eq!(
            journaled_response(&completed).unwrap(),
            serde_json::to_value(&completed).unwrap()
        );
    }
}

#[cfg(test)]
mod current_use_late_revocation_tests {
    use super::*;
    use crate::formal_authority::{
        CURRENT_BINDING_SCHEMA, CompilerInputRequest, CurrentFormalCompilerInputBinding,
        TypedContentClosure, TypedContentRef,
    };
    use crate::model::CurrentCompilerInputUse;
    use evo_storage::lifecycle::{LifecycleStore, TypedObjectRef};
    use serde_json::{Value, json};

    const RAW_CLAIM: &str = "untrusted raw compiler body must not be resurrected";

    // Deliberately untrusted data, not an issued Current input or an OS/role
    // fixture. The actual resolver must reject it. Its claimed source names a
    // real local run only so the late-revocation bookkeeping path is exercised.
    fn untrusted_use(namespace: &str) -> CurrentCompilerInputUse {
        let digest = evo_core::hash(b"unregistered compiler claim");
        let mut skill = SkillSnapshot::empty();
        skill.content = RAW_CLAIM.into();
        let strategy = Strategy::default();
        let caps = HostCapabilities {
            available: BTreeSet::new(),
            granted: BTreeSet::new(),
        };
        let request = CompilerInputRequest {
            profile: Profile {
                id: "unregistered-profile".into(),
                evolution_enabled: true,
                parent_digest: digest.clone(),
                baseline_digest: digest.clone(),
            },
            search_parent: skill.clone(),
            baseline: skill.clone(),
            search_parent_strategy: strategy.clone(),
            expected_parent_strategy_digest: None,
            baseline_strategy: strategy.clone(),
            capabilities: caps.clone(),
            environment_digest: digest.clone(),
            purpose: Purpose::Development,
            revoke_watermark: 0,
        };
        let binding = CurrentFormalCompilerInputBinding {
            schema_version: CURRENT_BINDING_SCHEMA.into(),
            namespace: namespace.into(),
            profile_registration_id: "unregistered-profile".into(),
            profile_digest: digest.clone(),
            parent_digest: digest.clone(),
            baseline_digest: digest.clone(),
            parent_skill_digest: fingerprint(&skill).unwrap(),
            parent_strategy_digest: fingerprint(&strategy).unwrap(),
            search_parent_skill_digest: fingerprint(&skill).unwrap(),
            search_parent_strategy_digest: fingerprint(&strategy).unwrap(),
            baseline_skill_digest: fingerprint(&skill).unwrap(),
            baseline_strategy_digest: fingerprint(&strategy).unwrap(),
            environment_digest: digest.clone(),
            capabilities_digest: fingerprint(&caps).unwrap(),
            purpose: Purpose::Development,
            application_order: vec![],
            watermark: None,
            live_profile_pointer_digest: None,
            closure: TypedContentClosure {
                nodes: vec![TypedContentRef {
                    kind: "run".into(),
                    id: "source".into(),
                    schema_version: "rsia.optimization.source.v1".into(),
                    content_digest: digest.clone(),
                }],
                edges: vec![],
                digest: digest.clone(),
            },
            binding_digest: digest,
        };
        CurrentCompilerInputUse::new(request, binding)
    }

    fn observation(namespace: &str, kind: StageFactKind) -> StageFact {
        StageFact {
            schema_version: OPTIMIZATION_STAGE_FACT_SCHEMA.into(),
            artifact_id: String::new(),
            namespace: namespace.into(),
            episode_id: "late-observation".into(),
            step: 0,
            attempt: 0,
            stage: OptimizationJournalStage::Consolidate,
            kind,
            request_id: "recorded-call".into(),
            input_digest: evo_core::hash(b"observation input"),
            output_digest: None,
            dependencies: vec![dependency("run", "source".into())],
            // Claimed bookkeeping data only; no provider is called or paid.
            payload: json!({"call_id":"recorded-call","actual_cost_micros":7,"output":RAW_CLAIM}),
        }
        .seal()
        .unwrap()
    }

    #[tokio::test]
    async fn revoked_observation_keeps_bookkeeping_without_resurrecting_raw_use() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("late-use.sqlite3"))
            .await
            .unwrap();
        let admin = Context::new("n", "admin", Role::Admin).unwrap();
        let mut session = store.session().await.unwrap();
        session
            .put(
                &admin,
                "run",
                "source",
                "admin",
                &json!({"id":"source","body":"local run data"}),
            )
            .await
            .unwrap();
        session.commit().await.unwrap();
        LifecycleStore::begin_revoke(
            &admin,
            &store,
            TypedObjectRef {
                kind: "run".into(),
                id: "source".into(),
            },
            "late-use regression",
            evo_core::now().unwrap(),
        )
        .await
        .unwrap();
        let inputs = untrusted_use(admin.namespace());
        let id = inputs.artifact_id().unwrap();
        let fact = observation(admin.namespace(), StageFactKind::ResponseObserved);
        fact.validate().unwrap();
        let journal = StoreOptimizationJournal::new(store.clone(), admin.clone(), "admin").unwrap();
        journal
            .commit_current(fact.clone(), Some(&inputs))
            .await
            .unwrap();
        let mut session = store.session().await.unwrap();
        assert!(
            session
                .get::<Value>(&admin, "artifact", &id)
                .await
                .unwrap()
                .is_none()
        );
        let kept: Value = session
            .need(&admin, "artifact", &fact.artifact_id)
            .await
            .unwrap();
        assert_eq!(kept["schema_version"], "rsia.redacted.v1");
        assert_eq!(
            kept["metadata"]["historical_facts"]["call_id"],
            "recorded-call"
        );
        assert_eq!(
            kept["metadata"]["historical_facts"]["actual_cost_micros"],
            7
        );
        assert!(!serde_json::to_string(&kept).unwrap().contains(RAW_CLAIM));
        session.commit().await.unwrap();
        store.close().await;
    }

    #[tokio::test]
    async fn lost_authority_cannot_create_a_first_raw_use_or_observation() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("first-use.sqlite3"))
            .await
            .unwrap();
        let admin = Context::new("n", "admin", Role::Admin).unwrap();
        let mut session = store.session().await.unwrap();
        session
            .put(
                &admin,
                "artifact",
                "before",
                "admin",
                &json!({"id":"before","body":"unchanged"}),
            )
            .await
            .unwrap();
        let before = session.list::<Value>(&admin, "artifact").await.unwrap();
        session.commit().await.unwrap();
        let before_audit = store.verify_audit(&admin).await.unwrap();
        let inputs = untrusted_use(admin.namespace());
        let fact = observation(admin.namespace(), StageFactKind::DispatchObserved);
        let journal = StoreOptimizationJournal::new(store.clone(), admin.clone(), "admin").unwrap();
        assert!(matches!(journal.commit_current(fact, Some(&inputs)).await,
            Err(Error::Conflict(ref message)) if message == "compiler authority changed before first fact use"));
        let mut session = store.session().await.unwrap();
        assert_eq!(
            session.list::<Value>(&admin, "artifact").await.unwrap(),
            before
        );
        session.commit().await.unwrap();
        assert_eq!(store.verify_audit(&admin).await.unwrap(), before_audit);
        store.close().await;
    }
}
