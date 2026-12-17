//! generate → execute_dev → observe → decide. Intermediate nodes are not published.
//! A dispatched candidate is observed as a valid node only when E03's observation gate
//! verified the development report behind it ([`ExplorationEvidenceV1`]).
use crate::development::CandidateConsumption;
use crate::evidence::validate_stored_sources;
use crate::model::ModelPort;
use crate::optimization::{
    DevRunner, DevelopmentExecutionProvenance, DevelopmentRunReport, DevelopmentSelection,
    OptimizationJournal, OptimizationStepOutcome, OptimizationStepRequest, StageFact,
    StageFactKind, StepFuture, StepTerminalClass, development_stage_fact_ids,
    optimization_request_digest, resolve_compiler_inputs_boxed, run_optimization_step,
    verified_development_observation_in_session,
};
use evo_core::contract::ResolvedBundle;
use evo_core::evaluation::DataUse;
use evo_core::skill_edit::{CompiledSkillEdit, skill_snapshot_digest};
use evo_core::strategy::{
    ActionKindV1, BatchActionV1, BudgetViewV1, ElasticPolicyV1, ExplorationCapsV1,
    ExplorationPolicy, FailureKind, HistoryQuery, LegalActionV1, LegalActionsV1, MAX_NODES,
    MAX_REPAIR, ObservedStatus, OpportunityWait, OptimizationHistoryEntry, PrefixNodeV2,
    PrefixView, PrefixViewV2, REPAIR_TEMPLATE_SCHEMA, RESET_RECEIPT_SCHEMA, RepairTemplateV1,
    RepairableFailureProvenanceV1, ResetReceiptV1, RetryDecision, SimulationContext,
    decide_elastic, derive_repair_episode_id, deterministic_retry_decision, legal_candidates,
    select_optimization_history,
};
use evo_core::{Context, Error, Result, Role, Validate, fingerprint, identifier};
use evo_storage::{Session, Store};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeState {
    Generated,
    ExecutedDev,
    Observed,
    Selected,
    Interrupted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchNode {
    pub id: String,
    pub prefix: PrefixView,
    pub state: NodeState,
    pub published: bool,
}

pub struct Coordinator {
    pub policy: ExplorationPolicy,
    pub nodes: Vec<SearchNode>,
}

impl Coordinator {
    pub fn new(policy: ExplorationPolicy) -> Result<Self> {
        policy.validate()?;
        Ok(Self {
            policy,
            nodes: Vec::new(),
        })
    }

    pub fn generate(&mut self, id: String, prefix: PrefixView) -> Result<()> {
        prefix.validate()?;
        if self.nodes.len() as u8 >= self.policy.max_nodes {
            return Err(Error::Budget);
        }
        if prefix.depth > self.policy.max_depth {
            return Err(Error::Invalid("depth cap".into()));
        }
        self.nodes.push(SearchNode {
            id,
            prefix,
            state: NodeState::Generated,
            published: false,
        });
        Ok(())
    }

    pub fn execute_dev(&mut self, id: &str) -> Result<()> {
        self.advance(id, NodeState::Generated, NodeState::ExecutedDev)
    }

    pub fn observe(&mut self, id: &str) -> Result<()> {
        self.advance(id, NodeState::ExecutedDev, NodeState::Observed)
    }

    pub fn decide(&mut self, id: &str) -> Result<()> {
        self.advance(id, NodeState::Observed, NodeState::Selected)
    }

    pub fn publish(&self, id: &str) -> Result<()> {
        let node = self
            .nodes
            .iter()
            .find(|n| n.id == id)
            .ok_or(Error::NotFound)?;
        if node.state != NodeState::Selected {
            return Err(Error::Conflict(
                "search intermediate nodes are not published".into(),
            ));
        }
        Err(Error::Conflict(
            "final candidate must be re-resolved against approved_parent before publish".into(),
        ))
    }

    fn advance(&mut self, id: &str, from: NodeState, to: NodeState) -> Result<()> {
        let node = self
            .nodes
            .iter_mut()
            .find(|n| n.id == id)
            .ok_or(Error::NotFound)?;
        if node.state != from {
            return Err(Error::Conflict("illegal node transition".into()));
        }
        node.state = to;
        Ok(())
    }
}

// Revocation closure (plan §11.5, E08): a world depends on its source runs
// (`persist_world_registration`), and every node, dispatch fact and history
// entry depends on its world (`put_world_edge`). The cleanup walks the
// dependents of a revoked run, so it reaches the world and, through it, each of
// those records, which are all on its redact allow-list. A redacted record is
// named by the reads (`read_envelope`), not reported as a storage failure.
const WORLD_RECORD_KIND: &str = "exploration_world_v1";
pub(crate) const NODE_RECORD_KIND: &str = "exploration_node_v1";
const DISPATCH_RECORD_KIND: &str = "exploration_dispatch_v1";
const HISTORY_RECORD_KIND: &str = "optimization_history_v1";
/// Dispatch facts carry the decision's policy/caps digests (E14). The v1 shape
/// has none and is refused on read instead of being reinterpreted.
const DISPATCH_SCHEMA: &str = "rsia.exploration_dispatch.v2";
const DISPATCH_SCHEMA_V1: &str = "rsia.exploration_dispatch.v1";
pub(crate) const ENVELOPE_SCHEMA: &str = "rsia.exploration_artifact_envelope.v1";
/// Schema of the tombstone the revocation cleanup leaves in place of a record
/// whose source was revoked.
const REDACTED_SCHEMA: &str = "rsia.redacted.v1";

fn validate_digest(value: &str) -> Result<()> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(Error::Invalid("expected lowercase sha256 digest".into()));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ArtifactEnvelope<T> {
    schema_version: String,
    id: String,
    record_kind: String,
    payload: T,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RootOpportunity {
    pub root_slot: u32,
    pub branch_seq: u32,
    pub action_seq: u32,
    pub estimated_cost_upper_micros: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExplorationDependency {
    pub kind: String,
    pub id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorldState {
    Collecting,
    Sealed,
    Stopped,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExplorationWorldV1 {
    pub schema_version: String,
    pub id: String,
    pub approved_parent_digest: String,
    pub context_signature: String,
    pub parent_skill_digest: String,
    pub parent_bundle_digest: String,
    pub environment_digest: String,
    pub model_digest: String,
    pub tools_digest: String,
    pub grader_digest: String,
    pub rules_digest: String,
    pub source_watermark: u64,
    pub caps: ExplorationCapsV1,
    pub policy: ElasticPolicyV1,
    pub simulation: SimulationContext,
    pub root_opportunities: Vec<RootOpportunity>,
    pub dependencies: Vec<ExplorationDependency>,
    pub successor_cost_upper_micros: u64,
    pub initial_baseline_quality_micros: u32,
    pub remaining_root_micros: u64,
    pub remaining_recovery_dispatches: u8,
    pub state: WorldState,
    pub node_ids: Vec<String>,
    pub dispatch_ids: Vec<String>,
    pub history_ids: Vec<String>,
    pub current_branch_seq: Option<u32>,
    pub current_branch_focus_actions: u8,
    pub decision_round: u32,
    pub waits: Vec<OpportunityWait>,
}

impl ExplorationWorldV1 {
    pub const SCHEMA: &'static str = "rsia.exploration_world.v1";

    pub fn validate(&self) -> Result<()> {
        if self.schema_version != Self::SCHEMA {
            return Err(Error::Invalid(
                "unsupported exploration world schema".into(),
            ));
        }
        identifier(&self.id)?;
        for value in [
            &self.approved_parent_digest,
            &self.context_signature,
            &self.parent_skill_digest,
            &self.parent_bundle_digest,
            &self.environment_digest,
            &self.model_digest,
            &self.tools_digest,
            &self.grader_digest,
            &self.rules_digest,
        ] {
            validate_digest(value)?;
        }
        if self.context_signature
            != fingerprint(&(
                &self.parent_skill_digest,
                &self.parent_bundle_digest,
                &self.environment_digest,
                &self.model_digest,
                &self.tools_digest,
                &self.grader_digest,
                &self.rules_digest,
                self.source_watermark,
            ))?
        {
            return Err(Error::Conflict("world context signature mismatch".into()));
        }
        self.caps.validate()?;
        self.policy.validate()?;
        self.simulation.width()?;
        if self.initial_baseline_quality_micros > 1_000_000
            || self.node_ids.len() > usize::from(self.caps.max_nodes)
            || self.successor_cost_upper_micros == 0
        {
            return Err(Error::Invalid("invalid exploration world limits".into()));
        }
        let mut roots = BTreeSet::new();
        for root in &self.root_opportunities {
            if root.root_slot == 0
                || root.branch_seq == 0
                || root.action_seq == 0
                || root.action_seq >= 1_000_000
                || root.estimated_cost_upper_micros == 0
                || !roots.insert(root.action_seq)
            {
                return Err(Error::Invalid("invalid root opportunity".into()));
            }
        }
        let mut dependencies = BTreeSet::new();
        if self.dependencies.is_empty() {
            return Err(Error::Invalid(
                "exploration world requires a typed source closure".into(),
            ));
        }
        for dependency in &self.dependencies {
            identifier(&dependency.kind)?;
            identifier(&dependency.id)?;
            if dependency.kind != "run"
                || !dependencies.insert((dependency.kind.as_str(), dependency.id.as_str()))
            {
                return Err(Error::Invalid(
                    "exploration source closure must contain unique trusted runs".into(),
                ));
            }
        }
        for id in self
            .node_ids
            .iter()
            .chain(self.dispatch_ids.iter())
            .chain(self.history_ids.iter())
        {
            identifier(id)?;
        }
        Ok(())
    }

    /// Digest of the immutable registration request: identity, S0 digests,
    /// source closure, frozen caps/policy/simulation, root opportunities and
    /// the per-step cost and baseline (plan §7.1.1: the facts a world is
    /// registered with never change, its state is derived). Everything
    /// `run_next` and `record_history` move is excluded on purpose, so a crash
    /// re-run of the same registration, or the same registration after the
    /// world dispatched, converges on the persisted world (plan §6.7.4) instead
    /// of conflicting with its own earlier commits: the world state, the
    /// node/dispatch/history ids, branch focus, decision round, waits, and the
    /// two budget counters (`remaining_root_micros`,
    /// `remaining_recovery_dispatches`) that `run_next` spends. The counters are
    /// the registration's initial budget, so
    /// [`PersistentCoordinator::register_world_idempotent`] compares them apart,
    /// against the value the world was registered with.
    pub fn registration_fingerprint(&self) -> Result<String> {
        fingerprint(&(
            &self.schema_version,
            &self.id,
            &self.approved_parent_digest,
            &self.context_signature,
            (
                &self.parent_skill_digest,
                &self.parent_bundle_digest,
                &self.environment_digest,
                &self.model_digest,
                &self.tools_digest,
                &self.grader_digest,
                &self.rules_digest,
            ),
            self.source_watermark,
            &self.caps,
            &self.policy,
            self.simulation,
            &self.root_opportunities,
            &self.dependencies,
            (
                self.successor_cost_upper_micros,
                self.initial_baseline_quality_micros,
            ),
        ))
    }
}

/// What the E03 observation gate made of the development evidence behind a
/// dispatched candidate (plan E09: successors are chosen only after a real
/// per-node evaluation; E03: a self-reported provenance or score grants nothing).
/// A node's `Valid` status is a claim of the optimizer's report until the gate has
/// checked it, so the label travels with the node and its dispatch fact and every
/// consumer that needs a trusted observation reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplorationEvidenceV1 {
    /// The development report passed the observation gate: its receipts, budget
    /// rows and scores were reloaded and the node's quality is the server-recomputed
    /// one; and its runner contract declares `projection_consumed` (§6.7.4 Q-29), as
    /// only such a comparison is Skill content evidence. A verified report of an
    /// identity-only runner is `EvidenceRejected`. The only label a `Valid` node
    /// written by `run_next` can carry; a record written before the declaration was
    /// required keeps the label it was written with.
    Trusted,
    /// The report declared Fixture provenance. That is honest, and it can never be
    /// a trusted observation; the gate was not asked.
    FixtureDeclared,
    /// The report claimed an execution the gate refused: no receipts, scores that
    /// differ from the recomputed ones, or any other mismatch.
    EvidenceRejected,
    /// No gate verdict exists: the outcome was no candidate, the gate could not be
    /// reached, or the record was written before the gate existed (the default a
    /// record without the field reads as).
    #[default]
    NotObserved,
}

impl ExplorationEvidenceV1 {
    /// The label as it is stored, for messages that must not carry a raw error.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::FixtureDeclared => "fixture_declared",
            Self::EvidenceRejected => "evidence_rejected",
            Self::NotObserved => "not_observed",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersistentSearchNode {
    pub schema_version: String,
    pub world_id: String,
    pub node: PrefixNodeV2,
    pub candidate_bundle_digest: Option<String>,
    pub candidate_skill_digest: Option<String>,
    pub development_selection_digest: Option<String>,
    pub intermediate_only: bool,
    /// The gate's verdict on the evidence behind this node. A node stored without
    /// the field is `NotObserved`.
    #[serde(default)]
    pub evidence: ExplorationEvidenceV1,
    /// How the step that produced this node ended, as the closed class the optimization
    /// step reports (a no change, an incumbent kept for either of its two reasons, any
    /// kind of rejection, an uncertain dispatch, or the verdict on a candidate). It is a
    /// record, not an input: no decision reads it, so the node's status stays what the
    /// strategy knows (`HardFailure` for every outcome that is no candidate, `Valid`
    /// for a verified one, `UsageUncertain` for an unknown one). A node stored without
    /// the field, which every node written before the classes is, has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_class: Option<StepTerminalClass>,
    /// Coordinator-minted provenance for a repairable failure (plan §7.2.3 L1136, V106.b).
    /// Backward compatible with historical nodes (`None`); production settlement never mints
    /// repairable failures in v1.0, and bare storage rewrites without matching provenance
    /// never receive `Recover`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair_provenance: Option<RepairableFailureProvenanceV1>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplorationDispatchState {
    Claimed,
    Observed,
    Uncertain,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExplorationDispatchFact {
    pub schema_version: String,
    pub id: String,
    pub world_id: String,
    pub action_id: String,
    pub action_seq: u32,
    pub request_digest: String,
    pub idempotency_key: String,
    pub decision: CoordinatorDecision,
    pub selected_action: LegalActionV1,
    pub expected_parent_skill_digest: String,
    pub expected_parent_bundle_digest: String,
    pub context_signature: String,
    pub state: ExplorationDispatchState,
    pub node_id: Option<String>,
    /// The fixed code of the outcome ([`StepTerminalClass::code`]) once the dispatch is
    /// completed. A fact written before the classes existed holds the free text its
    /// step reported, and is read as it is.
    pub outcome_reason: Option<String>,
    /// The gate's verdict on the evidence of the dispatched step, the same label
    /// its node carries. `NotObserved` while the fact is claimed, for an outcome
    /// that is no candidate, and for a fact written before the gate existed (the
    /// schema is unchanged: a v2 fact without the field reads as `NotObserved`).
    #[serde(default)]
    pub evidence: ExplorationEvidenceV1,
    /// The class the dispatch ended with, the same value its node carries: the typed
    /// form of `outcome_reason` and the fields it cannot hold. `None` while the fact is
    /// claimed and for a fact written before the classes existed (the schema is
    /// unchanged: a v2 fact without the field has none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_class: Option<StepTerminalClass>,
    /// Coordinator-minted provenance for a repairable failure produced by this dispatch
    /// (plan §7.2.3 L1136, V106.b). Backward compatible (`None` on legacy facts and on
    /// every v1.0 production settlement).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair_provenance: Option<RepairableFailureProvenanceV1>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoordinatorDecision {
    pub world_id: String,
    pub prefix_digest: String,
    pub legal_actions_digest: String,
    /// Digest of the `ElasticPolicyV1` actually passed to `decide_elastic`.
    pub policy_digest: String,
    /// Digest of the `ExplorationCapsV1` actually passed to `decide_elastic`.
    pub caps_digest: String,
    pub action: BatchActionV1,
}

/// Outcome of an idempotent world registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegisterWorldOutcome {
    /// The world was persisted by this call.
    Registered,
    /// A world with the same id and the same registration fingerprint was
    /// already persisted; nothing was written.
    AlreadyRegistered,
}

/// Read-only projection of a world's pure decision, used by the management
/// `status` read side to re-verify a stored `exploration.start` result.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldDecisionView {
    pub context_signature: String,
    pub state: WorldState,
    pub decision: CoordinatorDecision,
}

/// Whether the real dispatch behind a usage record ended observed or
/// uncertain (an uncertain dispatch already cost something, so it counts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MechanismUsageState {
    Observed,
    Uncertain,
}

/// Derived, read-only evidence that an already dispatched real decision was
/// taken with a world's frozen policy and caps (plan §9.1, V036). It is a
/// view, not a fact source: it cannot be deserialized, its fields are private,
/// and [`PersistentCoordinator::verified_mechanism_usage`] is the only place
/// that builds one, after re-reading and cross-checking the stored facts. It
/// proves that the policy appeared in a dispatched decision, not that the
/// policy is better.
#[derive(Debug, Clone, Serialize)]
pub struct MechanismUsageRecordV1 {
    world_id: String,
    dispatch_id: String,
    context_signature: String,
    approved_parent_digest: String,
    policy_digest: String,
    caps_digest: String,
    prefix_digest: String,
    legal_actions_digest: String,
    action_digest: String,
    dispatch_state: MechanismUsageState,
    node_id: Option<String>,
    evidence: ExplorationEvidenceV1,
    content_status: ExplorationContentStatus,
}

/// Current content capability, derived on read without rewriting the historical label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplorationContentStatus {
    CurrentVerified,
    SourceLegacy,
    NotObserved,
}

impl MechanismUsageRecordV1 {
    pub fn world_id(&self) -> &str {
        &self.world_id
    }

    pub fn dispatch_id(&self) -> &str {
        &self.dispatch_id
    }

    pub fn context_signature(&self) -> &str {
        &self.context_signature
    }

    pub fn approved_parent_digest(&self) -> &str {
        &self.approved_parent_digest
    }

    pub fn policy_digest(&self) -> &str {
        &self.policy_digest
    }

    pub fn caps_digest(&self) -> &str {
        &self.caps_digest
    }

    pub fn prefix_digest(&self) -> &str {
        &self.prefix_digest
    }

    pub fn legal_actions_digest(&self) -> &str {
        &self.legal_actions_digest
    }

    /// `fingerprint` of the decision's actual `BatchActionV1`.
    pub fn action_digest(&self) -> &str {
        &self.action_digest
    }

    pub fn dispatch_state(&self) -> MechanismUsageState {
        self.dispatch_state
    }

    pub fn node_id(&self) -> Option<&str> {
        self.node_id.as_deref()
    }

    /// The gate's verdict on the development evidence of the dispatched step, as
    /// its dispatch fact stores it. A dispatch whose evidence is not `Trusted` still
    /// happened and still cost something; it is not a trusted observation.
    pub fn evidence(&self) -> ExplorationEvidenceV1 {
        self.evidence
    }

    pub fn content_status(&self) -> ExplorationContentStatus {
        self.content_status
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoordinatorStepResult {
    pub decision: CoordinatorDecision,
    pub dispatch_id: Option<String>,
    pub node_id: Option<String>,
    /// How the step ended: the fixed code of its class ([`StepTerminalClass::code`]) for a
    /// dispatch that was settled, the reason the decision stopped with when nothing was
    /// dispatched, and, for a dispatch settled before the classes existed, the free text
    /// its record holds.
    pub outcome: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinalCandidateRequest {
    pub world_id: String,
    pub selected_node_id: String,
    pub selected_bundle_digest: String,
    pub approved_parent_digest: String,
    pub requires_recompile_against_approved_parent: bool,
    pub requires_independent_formal_evaluation: bool,
}

#[derive(Clone)]
pub struct PersistentCoordinator {
    store: Store,
    context: Context,
    owner: String,
}

impl PersistentCoordinator {
    pub fn new(store: Store, context: Context, owner: impl Into<String>) -> Result<Self> {
        context.require(&[Role::Worker, Role::Admin])?;
        let owner = owner.into();
        identifier(&owner)?;
        Ok(Self {
            store,
            context,
            owner,
        })
    }

    pub async fn register_world(&self, world: ExplorationWorldV1) -> Result<()> {
        ensure_new_world_shape(&world)?;
        let mut session = self.store.session().await?;
        check_world_live(&mut session, &self.context, &world).await?;
        if get_record::<ExplorationWorldV1>(
            &mut session,
            &self.context,
            WORLD_RECORD_KIND,
            &world.id,
        )
        .await?
        .is_some()
        {
            return Err(Error::Conflict("exploration world already exists".into()));
        }
        session
            .admit_capacity(&[(evo_core::capacity::CapacityItem::ExplorationWorld, 1)])
            .await?;
        self.persist_world_registration(&mut session, &world)
            .await?;
        session.commit().await
    }

    /// Registers `world` at most once. A world with the same id whose
    /// registration fingerprint and registered budget equal the request is
    /// reported as `AlreadyRegistered` without writing anything, so a crash
    /// re-run of the same management job, or the same registration after the
    /// world dispatched, converges (plan §6.7.4); a same-id world with a
    /// different registration is a `Conflict`.
    ///
    /// The fingerprint leaves out the two budget counters `run_next` spends, so
    /// they are compared apart and exactly, against the value the world was
    /// registered with: the stored value plus what the world's own dispatch
    /// facts say was spent (`registered_budget`). Neither "not below the
    /// current value" (it would take 2_000 for a world registered with 1_000)
    /// nor the current value itself is a registration. Dispatch facts that do
    /// not account for the world leave no way to tell a spend from a lowered
    /// counter, and are a `Conflict` too. The comparison is
    /// `ensure_registered_as`, the one the management `status` of a started
    /// world makes as well.
    ///
    /// Liveness of the source closure is re-checked on every call: watermark
    /// drift is `Conflict`, a tombstoned dependency is `Forbidden`.
    pub async fn register_world_idempotent(
        &self,
        world: ExplorationWorldV1,
    ) -> Result<RegisterWorldOutcome> {
        ensure_new_world_shape(&world)?;
        let mut session = self.store.session().await?;
        check_world_live(&mut session, &self.context, &world).await?;
        if let Some(existing) = get_record::<ExplorationWorldV1>(
            &mut session,
            &self.context,
            WORLD_RECORD_KIND,
            &world.id,
        )
        .await?
        {
            existing.validate()?;
            ensure_registered_as(&mut session, &self.context, &existing, &world).await?;
            session.commit().await?;
            return Ok(RegisterWorldOutcome::AlreadyRegistered);
        }
        session
            .admit_capacity(&[(evo_core::capacity::CapacityItem::ExplorationWorld, 1)])
            .await?;
        self.persist_world_registration(&mut session, &world)
            .await?;
        session.commit().await?;
        Ok(RegisterWorldOutcome::Registered)
    }

    pub(crate) async fn persist_world_registration(
        &self,
        session: &mut Session,
        world: &ExplorationWorldV1,
    ) -> Result<()> {
        put_record(
            session,
            &self.context,
            WORLD_RECORD_KIND,
            &world.id,
            &self.owner,
            world,
        )
        .await?;
        let world_storage_id = storage_id(WORLD_RECORD_KIND, &world.id)?;
        for dependency in &world.dependencies {
            session
                .put_edge(
                    &self.context,
                    "artifact",
                    &world_storage_id,
                    &dependency.kind,
                    &dependency.id,
                )
                .await?;
        }
        Ok(())
    }

    pub async fn decide_next(&self, world_id: &str) -> Result<CoordinatorDecision> {
        let (world, nodes, facts, repair_readiness) = self.load_world_nodes(world_id).await?;
        pure_decision_with_readiness(&world, &nodes, &facts, &repair_readiness)
    }

    /// Same pure decision as [`Self::decide_next`], returned together with the
    /// world's context signature and state so a read side can compare it with
    /// a previously stored result. Nothing is written.
    pub async fn decision_view(&self, world_id: &str) -> Result<WorldDecisionView> {
        let (world, nodes, facts, repair_readiness) = self.load_world_nodes(world_id).await?;
        let decision = pure_decision_with_readiness(&world, &nodes, &facts, &repair_readiness)?;
        Ok(WorldDecisionView {
            context_signature: world.context_signature,
            state: world.state,
            decision,
        })
    }

    /// Mechanism usage derived from the world's persisted dispatch facts, in
    /// dispatch order (plan §9.1, V036/V086.d). A record exists only for a
    /// dispatch that really happened: `Observed`, or `Uncertain` (already paid
    /// for). A `Claimed` fact (not yet proven dispatched) yields none, and the
    /// first decision of `decide_next`/`decision_view`/`exploration.start`
    /// yields none either: no dispatch, no use.
    ///
    /// Every fact is cross-checked against the live world: the world must
    /// validate and its source closure must still be live (watermark drift is
    /// `Conflict`, a tombstoned source is `Forbidden`); a fact must belong to
    /// this world and context signature and to a dispatch listed exactly once;
    /// its decision must carry the digests of the world's frozen policy and
    /// caps and a single dispatch action equal to the fact's action; an
    /// observed fact must name a node persisted for this world. Any failure
    /// fails the whole call; nothing partial is returned.
    pub async fn verified_mechanism_usage(
        &self,
        world_id: &str,
    ) -> Result<Vec<MechanismUsageRecordV1>> {
        identifier(world_id)?;
        let mut session = self.store.session().await?;
        let world: ExplorationWorldV1 =
            need_record(&mut session, &self.context, WORLD_RECORD_KIND, world_id).await?;
        world.validate()?;
        if world.id != world_id {
            return Err(Error::Conflict(
                "stored exploration world differs from its storage identity".into(),
            ));
        }
        check_world_live(&mut session, &self.context, &world).await?;
        let policy_digest = world.policy.digest()?;
        let caps_digest = world.caps.digest()?;
        let mut listed = BTreeSet::new();
        let mut records = Vec::new();
        for dispatch_id in &world.dispatch_ids {
            if !listed.insert(dispatch_id.as_str()) {
                return Err(Error::Conflict(
                    "exploration world lists a dispatch more than once".into(),
                ));
            }
            let fact = need_dispatch_fact(&mut session, &self.context, dispatch_id).await?;
            if fact.id != *dispatch_id
                || fact.world_id != world.id
                || fact.context_signature != world.context_signature
                || fact.decision.world_id != world.id
            {
                return Err(Error::Conflict(
                    "dispatch fact does not belong to this exploration world".into(),
                ));
            }
            if fact.decision.policy_digest != policy_digest
                || fact.decision.caps_digest != caps_digest
            {
                return Err(Error::Conflict(
                    "dispatch decision was not taken with the world's frozen policy and caps"
                        .into(),
                ));
            }
            let dispatch_state = match fact.state {
                ExplorationDispatchState::Claimed => continue,
                ExplorationDispatchState::Observed => MechanismUsageState::Observed,
                ExplorationDispatchState::Uncertain => MechanismUsageState::Uncertain,
            };
            validate_digest(&fact.decision.prefix_digest)?;
            validate_digest(&fact.decision.legal_actions_digest)?;
            match &fact.decision.action {
                BatchActionV1::Dispatch {
                    action_ids,
                    action_seqs,
                    ..
                } if action_ids.len() == 1
                    && action_seqs.len() == 1
                    && action_ids[0] == fact.action_id
                    && action_seqs[0] == fact.action_seq
                    && fact.selected_action.action_id == fact.action_id
                    && fact.selected_action.action_seq == fact.action_seq => {}
                _ => {
                    return Err(Error::Conflict(
                        "dispatch fact does not match its decision action".into(),
                    ));
                }
            }
            let mut content_status = ExplorationContentStatus::NotObserved;
            match (&fact.node_id, dispatch_state) {
                (None, MechanismUsageState::Observed) => {
                    return Err(Error::Conflict(
                        "observed dispatch names no exploration node".into(),
                    ));
                }
                (Some(node_id), _) => {
                    if !world.node_ids.iter().any(|known| known == node_id) {
                        return Err(Error::Conflict(
                            "dispatch node is not listed by the exploration world".into(),
                        ));
                    }
                    let node: PersistentSearchNode =
                        need_record(&mut session, &self.context, NODE_RECORD_KIND, node_id).await?;
                    if node.world_id != world.id {
                        return Err(Error::Conflict(
                            "dispatch node belongs to a different exploration world".into(),
                        ));
                    }
                    if node.evidence == ExplorationEvidenceV1::Trusted {
                        content_status = node_content_status(
                            &mut session,
                            &self.context,
                            &world,
                            node_id,
                            &node,
                        )
                        .await?;
                    }
                }
                (None, MechanismUsageState::Uncertain) => {}
            }
            records.push(MechanismUsageRecordV1 {
                world_id: world.id.clone(),
                dispatch_id: fact.id.clone(),
                context_signature: world.context_signature.clone(),
                approved_parent_digest: world.approved_parent_digest.clone(),
                policy_digest: fact.decision.policy_digest.clone(),
                caps_digest: fact.decision.caps_digest.clone(),
                prefix_digest: fact.decision.prefix_digest.clone(),
                legal_actions_digest: fact.decision.legal_actions_digest.clone(),
                action_digest: fingerprint(&fact.decision.action)?,
                dispatch_state,
                node_id: fact.node_id.clone(),
                evidence: fact.evidence,
                content_status,
            });
        }
        session.commit().await?;
        Ok(records)
    }

    pub async fn record_history(
        &self,
        world_id: &str,
        entry: OptimizationHistoryEntry,
    ) -> Result<()> {
        if entry.data_use != DataUse::Development {
            return Err(Error::Forbidden);
        }
        identifier(&entry.entry_id)?;
        entry.validate_extensions()?;
        let mut session = self.store.session().await?;
        let mut world: ExplorationWorldV1 =
            need_record(&mut session, &self.context, WORLD_RECORD_KIND, world_id).await?;
        world.validate()?;
        check_world_live(&mut session, &self.context, &world).await?;
        if world.state != WorldState::Collecting {
            return Err(Error::Conflict(
                "sealed world cannot accept development history".into(),
            ));
        }
        if get_record::<OptimizationHistoryEntry>(
            &mut session,
            &self.context,
            HISTORY_RECORD_KIND,
            &entry.entry_id,
        )
        .await?
        .is_some()
        {
            return Err(Error::Conflict("history entry already exists".into()));
        }
        // HS03/HS04: when probe observations or experience entries name
        // evidence_refs, verify every referenced source is live, unrevoked, and
        // Development-scoped, and persist dependency edges into the revocation
        // cleanup closure (plan §5.8, §6.7.3, §11.3.1).
        let ext_refs = entry.extension_evidence_refs();
        let mut ext_edges: Vec<(&'static str, String)> = Vec::new();
        if !ext_refs.is_empty() {
            let mut seen = BTreeSet::new();
            let mut run_ids = Vec::new();
            for reference in &ext_refs {
                if !seen.insert(reference.id.clone()) {
                    continue;
                }
                if session
                    .object_row(&self.context, "run", &reference.id)
                    .await?
                    .is_some()
                {
                    run_ids.push(reference.id.clone());
                    ext_edges.push(("run", reference.id.clone()));
                } else if session
                    .object_row(&self.context, "artifact", &reference.id)
                    .await?
                    .is_some()
                {
                    if !artifact_is_live(&mut session, &self.context, &reference.id).await? {
                        return Err(Error::Forbidden);
                    }
                    ext_edges.push(("artifact", reference.id.clone()));
                } else {
                    return Err(Error::NotFound);
                }
            }
            if !run_ids.is_empty() {
                validate_stored_sources(
                    &mut session,
                    &self.context,
                    &run_ids,
                    world.source_watermark,
                )
                .await?;
            }
        }
        session
            .admit_capacity(&[(evo_core::capacity::CapacityItem::OptimizationHistory, 1)])
            .await?;
        world.history_ids.push(entry.entry_id.clone());
        put_record(
            &mut session,
            &self.context,
            HISTORY_RECORD_KIND,
            &entry.entry_id,
            &self.owner,
            &entry,
        )
        .await?;
        put_world_edge(
            &mut session,
            &self.context,
            HISTORY_RECORD_KIND,
            &entry.entry_id,
            world_id,
        )
        .await?;
        if !ext_edges.is_empty() {
            let history_storage_id = storage_id(HISTORY_RECORD_KIND, &entry.entry_id)?;
            for (kind, id) in ext_edges {
                session
                    .put_edge(&self.context, "artifact", &history_storage_id, kind, &id)
                    .await?;
            }
        }
        put_record(
            &mut session,
            &self.context,
            WORLD_RECORD_KIND,
            world_id,
            &self.owner,
            &world,
        )
        .await?;
        session.commit().await
    }

    pub async fn matching_history(
        &self,
        world_id: &str,
        query: HistoryQuery<'_>,
    ) -> Result<Vec<OptimizationHistoryEntry>> {
        let mut session = self.store.session().await?;
        let world: ExplorationWorldV1 =
            need_record(&mut session, &self.context, WORLD_RECORD_KIND, world_id).await?;
        world.validate()?;
        check_world_live(&mut session, &self.context, &world).await?;
        let mut entries = Vec::with_capacity(world.history_ids.len());
        for entry_id in &world.history_ids {
            entries.push(
                need_record(&mut session, &self.context, HISTORY_RECORD_KIND, entry_id).await?,
            );
        }
        session.commit().await?;
        select_optimization_history(&entries, query)
    }

    async fn dispatch_for_request(
        &self,
        world_id: &str,
        request_id: &str,
    ) -> Result<Option<ExplorationDispatchFact>> {
        let mut session = self.store.session().await?;
        let world: ExplorationWorldV1 =
            need_record(&mut session, &self.context, WORLD_RECORD_KIND, world_id).await?;
        world.validate()?;
        check_world_live(&mut session, &self.context, &world).await?;
        let mut found = None;
        for dispatch_id in &world.dispatch_ids {
            let dispatch = need_dispatch_fact(&mut session, &self.context, dispatch_id).await?;
            if dispatch.idempotency_key == request_id {
                if found.is_some() {
                    return Err(Error::Conflict(
                        "request id is bound to multiple exploration dispatches".into(),
                    ));
                }
                found = Some(dispatch);
            }
        }
        session.commit().await?;
        Ok(found)
    }

    /// Runs the next dispatch of a world: decides it (or resumes the claim this
    /// request already made), claims it, pays for the step and records its outcome.
    ///
    /// The claim is committed before the step is paid for, and from then on the call
    /// ends in a terminal state of the dispatch: exactly one node, the cost of its
    /// action spent, whatever the step produced and whatever became of the world
    /// meanwhile (plan §7.2.1: a dispatch that was cancelled, crashed or ended in an
    /// uncertain usage is a used opportunity, never repeated automatically). What
    /// cannot succeed is refused before the claim is written. Only a failure of the
    /// store returns an error once the claim is written; the claim then stays open,
    /// and the same request resumes it.
    ///
    /// The returned future is boxed (`StepFuture`); awaiting it is the same call.
    pub fn run_next<'a>(
        &'a self,
        model: Option<&'a dyn ModelPort>,
        runner: Option<&'a dyn DevRunner>,
        journal: Option<&'a dyn OptimizationJournal>,
        request: OptimizationStepRequest<'a>,
    ) -> StepFuture<'a, CoordinatorStepResult> {
        Box::pin(self.run_next_unboxed(model, runner, journal, request))
    }

    async fn run_next_unboxed(
        &self,
        model: Option<&dyn ModelPort>,
        runner: Option<&dyn DevRunner>,
        journal: Option<&dyn OptimizationJournal>,
        request: OptimizationStepRequest<'_>,
    ) -> Result<CoordinatorStepResult> {
        if let Some(journal) = journal {
            journal
                .current_compiler_inputs(&request.compiler_input_request())
                .await?;
        }
        {
            let mut session = self.store.session().await?;
            let inputs = resolve_compiler_inputs_boxed(
                &mut session,
                &self.context,
                &request.compiler_input_request(),
            )
            .await?;
            let world: ExplorationWorldV1 = need_record(
                &mut session,
                &self.context,
                WORLD_RECORD_KIND,
                &request.model_context.episode_id,
            )
            .await?;
            world.validate()?;
            check_world_live(&mut session, &self.context, &world).await?;
            if world.approved_parent_digest != inputs.binding().parent_digest
                || world.environment_digest != inputs.binding().environment_digest
            {
                return Err(Error::Conflict(
                    "exploration world differs from actual P/B authority".into(),
                ));
            }
            session.commit().await?;
        }
        let world_id = request.model_context.episode_id.clone();
        let request_digest = optimization_request_digest(&request)?;
        // The two facts the observation gate reads once the step is done. A pure
        // function of the request, derived before anything is claimed: nothing
        // that can fail may run between the paid step and the node's write.
        let (request_fact_id, observed_fact_id) =
            development_stage_fact_ids(&request.model_context, &request.development_request)?;
        let prior = self
            .dispatch_for_request(&world_id, &request.model_context.request_id)
            .await?;
        let decision = if let Some(existing) = &prior {
            if existing.request_digest != request_digest {
                return Err(Error::Conflict(
                    "request id is already bound to different optimization input".into(),
                ));
            }
            if existing.state != ExplorationDispatchState::Claimed {
                return Ok(terminal_result(existing.clone()));
            }
            existing.decision.clone()
        } else {
            if model.is_none() || runner.is_none() || journal.is_none() {
                return Err(Error::NotFound);
            }
            self.decide_next(&world_id).await?
        };
        if model.is_none() || runner.is_none() || journal.is_none() {
            return Err(Error::NotFound);
        }
        let (action_id, action_seq, cost) = match decision.action.clone() {
            BatchActionV1::Dispatch {
                action_ids,
                action_seqs,
                estimated_cost_upper_micros,
                ..
            } if action_ids.len() == 1 && action_seqs.len() == 1 => (
                action_ids[0].clone(),
                action_seqs[0],
                estimated_cost_upper_micros,
            ),
            BatchActionV1::Stop { reason } => {
                return Ok(CoordinatorStepResult {
                    decision,
                    dispatch_id: None,
                    node_id: None,
                    outcome: reason,
                });
            }
            _ => {
                return Err(Error::Invalid(
                    "real online coordinator requires exactly one W_online action".into(),
                ));
            }
        };
        let dispatch_id = format!(
            "dispatch-{}",
            &fingerprint(&(world_id.as_str(), action_seq))?[..32]
        );
        let mut session = self.store.session().await?;
        let inputs = resolve_compiler_inputs_boxed(
            &mut session,
            &self.context,
            &request.compiler_input_request(),
        )
        .await?;
        let world: ExplorationWorldV1 =
            need_record(&mut session, &self.context, WORLD_RECORD_KIND, &world_id).await?;
        world.validate()?;
        check_world_live(&mut session, &self.context, &world).await?;
        if world.approved_parent_digest != inputs.binding().parent_digest
            || world.environment_digest != inputs.binding().environment_digest
        {
            return Err(Error::Conflict(
                "exploration world differs from actual P/B authority".into(),
            ));
        }
        let mut history = Vec::with_capacity(world.history_ids.len());
        for entry_id in &world.history_ids {
            history.push(
                need_record(&mut session, &self.context, HISTORY_RECORD_KIND, entry_id).await?,
            );
        }
        if deterministic_retry_decision(
            &history,
            &request.model_context.parent_skill_digest,
            &request_digest,
            &fingerprint(&request.edit_batch_template)?,
            &request.development_request.environment_digest,
            &fingerprint(request.evidence)?,
        ) == RetryDecision::ReuseDeterministicDiagnostic
        {
            session.commit().await?;
            return Ok(CoordinatorStepResult {
                decision,
                dispatch_id: None,
                node_id: None,
                outcome: "deterministic_diagnostic_reused".into(),
            });
        }
        let nodes_before = self.load_nodes_in_session(&mut session, &world).await?;
        let facts_before = self
            .load_facts_in_session(&mut session, &world, &nodes_before)
            .await?;
        let readiness_before = evaluate_repair_readiness(
            &mut session,
            &self.context,
            &world,
            &nodes_before,
            &facts_before,
        )
        .await?;
        let legal_before = derive_legal_actions_with_readiness(
            &world,
            &nodes_before,
            &facts_before,
            &readiness_before,
        )?;
        let state = LoadedWorld {
            world,
            nodes: nodes_before,
            facts: facts_before,
            repair_readiness: readiness_before,
            legal: legal_before,
        };
        let stored_dispatch = get_dispatch_fact(&mut session, &self.context, &dispatch_id).await?;
        // A request that finds its own claim open resumes it. That claim may already
        // have been paid for (nobody knows how far the step got), so the inputs that
        // no longer hold are not a reason to leave it open: it is a used opportunity
        // (plan §7.2.1) and ends in a terminal state, never in an error that every
        // later request would meet again.
        let resumes_claim = prior
            .as_ref()
            .is_some_and(|fact| fact.state == ExplorationDispatchState::Claimed);
        let guarded = guard_dispatch_inputs(
            &state,
            &decision,
            &request,
            &request_digest,
            (&action_id, action_seq),
            stored_dispatch.as_ref(),
        );
        let (selected_action, expected_parent_skill_digest, expected_parent_bundle_digest) =
            match guarded {
                Ok(inputs) => inputs,
                Err(error) if resumes_claim => {
                    let own_claim = stored_dispatch.filter(|fact| {
                        fact.idempotency_key == request.model_context.request_id
                            && fact.request_digest == request_digest
                    });
                    let Some(claim) = own_claim else {
                        return Err(error);
                    };
                    if claim.state != ExplorationDispatchState::Claimed {
                        // Another resumer of the same request completed it on its way
                        // here: its terminal state is the answer.
                        session.commit().await?;
                        return Ok(terminal_result(claim));
                    }
                    let settled = self
                        .settle(
                            &mut session,
                            state,
                            &dispatch_id,
                            claim,
                            cost,
                            Settlement::uncertain(
                                StepTerminalClass::ClaimInputsChangedAfterDispatch,
                            ),
                        )
                        .await;
                    // A settlement that cannot be written leaves the claim open and
                    // resumable, with the error the guards gave.
                    return match settled {
                        Ok(result) => match session.commit().await {
                            Ok(()) => Ok(result),
                            Err(_) => Err(error),
                        },
                        Err(_) => Err(error),
                    };
                }
                Err(error) => return Err(error),
            };
        let mut world = state.world;
        let mut dispatch = match stored_dispatch {
            Some(existing) => {
                if existing.state != ExplorationDispatchState::Claimed {
                    session.commit().await?;
                    return Ok(terminal_result(existing));
                }
                existing
            }
            None => {
                // What cannot succeed is refused before anything is written, so before
                // anything is paid for: the node this dispatch derives is written after
                // the step, and a node id that is no identifier cannot be written then
                // (the claim would stay open for good). A world is refused whole when
                // it cannot name the last node it may hold.
                ensure_nodes_nameable(&world.id, world.node_ids.len() as u32 + 1)?;
                if world.remaining_root_micros < cost {
                    return Err(Error::Budget);
                }
                // E16.5: this dispatch derives one new exploration node and starts
                // one optimization job. Refuse inside the session, before the
                // dispatch fact and before any model call, at either instance bound.
                session
                    .admit_capacity(&[
                        (evo_core::capacity::CapacityItem::ExplorationNode, 1),
                        (
                            evo_core::capacity::CapacityItem::ConcurrentOptimizationJob,
                            1,
                        ),
                    ])
                    .await?;
                let fact = ExplorationDispatchFact {
                    schema_version: DISPATCH_SCHEMA.into(),
                    id: dispatch_id.clone(),
                    world_id: world_id.clone(),
                    action_id: action_id.clone(),
                    action_seq,
                    request_digest: request_digest.clone(),
                    idempotency_key: request.model_context.request_id.clone(),
                    decision: decision.clone(),
                    selected_action: selected_action.clone(),
                    expected_parent_skill_digest,
                    expected_parent_bundle_digest,
                    context_signature: world.context_signature.clone(),
                    state: ExplorationDispatchState::Claimed,
                    node_id: None,
                    outcome_reason: None,
                    evidence: ExplorationEvidenceV1::NotObserved,
                    terminal_class: None,
                    repair_provenance: None,
                };
                world.dispatch_ids.push(dispatch_id.clone());
                put_record(
                    &mut session,
                    &self.context,
                    DISPATCH_RECORD_KIND,
                    &dispatch_id,
                    &self.owner,
                    &fact,
                )
                .await?;
                put_world_edge(
                    &mut session,
                    &self.context,
                    DISPATCH_RECORD_KIND,
                    &dispatch_id,
                    &world.id,
                )
                .await?;
                put_record(
                    &mut session,
                    &self.context,
                    WORLD_RECORD_KIND,
                    &world.id,
                    &self.owner,
                    &world,
                )
                .await?;
                fact
            }
        };
        if dispatch.state != ExplorationDispatchState::Claimed {
            return Err(Error::Conflict("dispatch is not resumable".into()));
        }
        session.commit().await?;
        let task_count = request.development_request.manifest.tasks.len();
        let outcome = run_optimization_step(model, runner, journal, request).await;
        if matches!(&outcome, Err(Error::ClockRegressed)) {
            return Err(Error::ClockRegressed);
        }
        // From here the step is paid for and its dispatch is claimed. The claim never
        // stays open because of what this call finds: it ends in a terminal state of
        // the dispatch (exactly one node, the cost of its action spent), whatever the
        // step produced and whatever became of the world meanwhile. Only a failure of
        // the store itself returns an error, and it leaves the claim as it was,
        // resumable by the same request.
        let mut session = self.store.session().await?;
        let world: ExplorationWorldV1 =
            need_record(&mut session, &self.context, WORLD_RECORD_KIND, &world_id).await?;
        let (outcome, closure_changed) =
            match check_world_live(&mut session, &self.context, &world).await {
                Ok(()) => (outcome, false),
                // What the closure check refused with is not kept: it names a source.
                Err(_) => (
                    Ok(OptimizationStepOutcome::Uncertain {
                        class: StepTerminalClass::ExplorationSourceClosureChangedAfterDispatch,
                    }),
                    true,
                ),
            };
        dispatch = need_dispatch_fact(&mut session, &self.context, &dispatch_id).await?;
        // The same request may have more than one resumer: the one that finishes
        // first writes the node. A later one finds the dispatch already terminal and
        // returns that terminal state, as a reconnect does.
        if dispatch.state != ExplorationDispatchState::Claimed {
            session.commit().await?;
            return Ok(terminal_result(dispatch));
        }
        let nodes = self.load_nodes_in_session(&mut session, &world).await?;
        let facts = self
            .load_facts_in_session(&mut session, &world, &nodes)
            .await?;
        let repair_readiness =
            evaluate_repair_readiness(&mut session, &self.context, &world, &nodes, &facts).await?;
        let legal = derive_legal_actions_with_readiness(&world, &nodes, &facts, &repair_readiness)?;
        let prefix_moved = fingerprint(&prefix_projection_with_readiness(
            &world,
            &nodes,
            &facts,
            &repair_readiness,
        )?)? != decision.prefix_digest
            || fingerprint(&legal)? != decision.legal_actions_digest;
        // A step that was decided on another prefix cannot be recorded as observed on
        // this one, but it was paid for: the dispatch is a used opportunity.
        let settlement = if prefix_moved && !closure_changed {
            Settlement::uncertain(StepTerminalClass::ExplorationPrefixChangedAfterDispatch)
        } else {
            settlement_for(
                &mut session,
                &self.context,
                outcome,
                &request_fact_id,
                &observed_fact_id,
                task_count,
            )
            .await
        };
        // The error a moved prefix always gave stays the error of a settlement the
        // store refuses to write: the claim is then still open, and still resumable.
        let original_error = |error: Error| {
            if prefix_moved {
                Error::Conflict("exploration prefix changed while optimization was running".into())
            } else {
                error
            }
        };
        let current_content = settlement.evidence == ExplorationEvidenceV1::Trusted;
        let result = self
            .settle(
                &mut session,
                LoadedWorld {
                    world,
                    nodes,
                    facts,
                    repair_readiness,
                    legal,
                },
                &dispatch_id,
                dispatch,
                cost,
                settlement,
            )
            .await
            .map_err(original_error)?;
        if current_content
            && result.outcome == StepTerminalClass::CandidateObserved.code()
            && let Some(node_id) = &result.node_id
        {
            let stored = storage_id(NODE_RECORD_KIND, node_id)?;
            for fact_id in [&request_fact_id, &observed_fact_id] {
                session
                    .put_edge(&self.context, "artifact", &stored, "artifact", fact_id)
                    .await?;
            }
        }
        session.commit().await.map_err(original_error)?;
        Ok(result)
    }

    /// Writes the terminal state of a dispatch whose step was paid for: exactly one
    /// node (named after the world and its next sequence number, placed in the
    /// prefix as the dispatched action derives it), the edge from that node to its
    /// world, the dispatch fact (`Observed`, or `Uncertain` when the node is) and the
    /// world, in the caller's session, which the caller commits. Nothing else spends
    /// the dispatch: the cost of its action leaves `remaining_root_micros` here, and
    /// a `Recover` also spends one recovery dispatch (`registered_budget` rebuilds the
    /// registered budget from exactly this).
    ///
    /// A `Recover` writes nothing on the failed node it repairs: the repairs a failure
    /// has used are derived from the completed dispatch facts (`derive_recovery`), of
    /// which this one is the newest once it is written, never counted on a node that
    /// could be rewritten to give them back (plan §7.2.1: a repair generates a new
    /// successor and does not overwrite the failure it repairs). The node a dispatch
    /// writes records the counts its world derives for it, which only makes it readable
    /// (`recorded_with_derived_counts`).
    ///
    /// A `Recover` whose failed node is not where the world lists it has nothing to
    /// repair, so its outcome is recorded as uncertain. A node id that is already
    /// stored is never overwritten.
    async fn settle(
        &self,
        session: &mut Session,
        state: LoadedWorld,
        dispatch_id: &str,
        mut dispatch: ExplorationDispatchFact,
        cost: u64,
        mut settlement: Settlement,
    ) -> Result<CoordinatorStepResult> {
        let LoadedWorld {
            mut world,
            nodes: existing_nodes,
            facts,
            repair_readiness,
            legal,
        } = state;
        let action = dispatch.selected_action.clone();
        let next_seq = world.node_ids.len() as u32 + 1;
        let node_id = node_id_for(&world.id, next_seq);
        if get_record::<PersistentSearchNode>(session, &self.context, NODE_RECORD_KIND, &node_id)
            .await?
            .is_some()
        {
            return Err(Error::Conflict(
                "the exploration node of a dispatch already exists".into(),
            ));
        }
        // The legal opportunities of the decision round this dispatch completes (plan
        // §7.1.1: fairness waits move per completed round, and only a legal opportunity
        // waits): the structural actions above that evo-core's shared filter leaves
        // legal on the prefix, budget and caps `pure_decision` hands `decide_elastic`,
        // read before this settlement spends anything. An action over the remaining
        // root budget, or a Recover with no recovery dispatch left or past the depth
        // cap, is no opportunity: it neither waits nor stays among the waits. The replay
        // moves its waits over the same filter.
        let opportunity_seqs: Vec<u32> = {
            let prefix = prefix_projection_with_readiness(
                &world,
                &existing_nodes,
                &facts,
                &repair_readiness,
            )?;
            let budget = BudgetViewV1 {
                remaining_nodes: world
                    .caps
                    .max_nodes
                    .saturating_sub(existing_nodes.len() as u8),
                remaining_recovery_dispatches: world.remaining_recovery_dispatches,
                remaining_root_micros: world.remaining_root_micros,
            };
            legal_candidates(&prefix, &legal, &budget, &world.caps)?
                .into_iter()
                .map(|action| action.action_seq)
                .collect()
        };
        let (search_parent_seq, branch_seq, depth) = node_placement(&action);
        // A Recover spends a recovery dispatch whatever it ends in, and it is spent even
        // when there is nothing to repair: it was dispatched.
        if let ActionKindV1::Recover {
            failed_node_seq, ..
        } = &action.kind
        {
            world.remaining_recovery_dispatches =
                world.remaining_recovery_dispatches.saturating_sub(1);
            if find_recover_target(&world, &existing_nodes, *failed_node_seq).is_none() {
                settlement = Settlement::uncertain(StepTerminalClass::RecoverTargetMissing);
            }
        }
        let parent_node = search_parent_seq.and_then(|parent| {
            existing_nodes
                .iter()
                .find(|node| node.node.node_seq == parent)
        });
        // What a valid node's gain is measured against: the parent's own quality (its
        // best valid ancestor when the parent is not valid, the baseline for a root).
        // The replay computes the gain the same way (`node_from_transition`).
        let previous_quality = parent_node
            .and_then(|parent| match parent.node.status {
                ObservedStatus::Valid { quality_micros } => Some(quality_micros),
                _ => parent.node.best_valid_ancestor_micros,
            })
            .or(Some(world.initial_baseline_quality_micros));
        let mut gains = parent_node
            .map(|parent| parent.node.recent_valid_gains_micros.clone())
            .unwrap_or_default();
        if let (ObservedStatus::Valid { quality_micros }, Some(parent)) =
            (&settlement.status, previous_quality)
        {
            gains.push(*quality_micros as i32 - parent as i32);
            if gains.len() > 2 {
                gains.remove(0);
            }
        }
        // The best valid ancestor is not the gain's reference. `PrefixViewV2::validate`
        // requires a node's best to be its parent's best (the baseline for a root),
        // raised to the node's own quality when it is valid. The replay takes the
        // largest of the parent's quality, the parent's best and the baseline, which
        // is the same value on any prefix that check accepts. Taking the parent's
        // *quality* instead leaves a node the check refuses whenever that quality is
        // below the parent's best (a trusted root under the baseline, or a parent
        // that regressed), and `decide_next` and `status` then fail for good.
        let baseline_micros = world.initial_baseline_quality_micros;
        let inherited_best_micros = parent_node.map_or(baseline_micros, |parent| {
            let parent_quality = match parent.node.status {
                ObservedStatus::Valid { quality_micros } => Some(quality_micros),
                _ => None,
            };
            parent_quality
                .into_iter()
                .chain(parent.node.best_valid_ancestor_micros)
                .fold(baseline_micros, u32::max)
        });
        let best_valid_ancestor_micros = Some(match &settlement.status {
            ObservedStatus::Valid { quality_micros } => {
                (*quality_micros).max(inherited_best_micros)
            }
            _ => inherited_best_micros,
        });
        let node = PersistentSearchNode {
            schema_version: "rsia.exploration_node.v1".into(),
            world_id: world.id.clone(),
            node: PrefixNodeV2 {
                node_seq: next_seq,
                branch_seq,
                search_parent_seq,
                approved_parent_digest: world.approved_parent_digest.clone(),
                depth,
                status: settlement.status,
                best_valid_ancestor_micros,
                recent_valid_gains_micros: gains,
                // Replaced by the count its world derives for it, once the dispatch is
                // completed (`recorded_with_derived_counts`).
                repair_failures_dispatched: 0,
            },
            candidate_bundle_digest: settlement.bundle_digest,
            candidate_skill_digest: settlement.skill_digest,
            development_selection_digest: settlement.selection_digest,
            intermediate_only: true,
            evidence: settlement.evidence,
            terminal_class: Some(settlement.class),
            repair_provenance: None,
        };
        world.remaining_root_micros = world.remaining_root_micros.saturating_sub(cost);
        world.node_ids.push(node_id.clone());
        let previous_branch = world.current_branch_seq;
        world.current_branch_seq = Some(branch_seq);
        world.current_branch_focus_actions = if previous_branch == Some(branch_seq) {
            world.current_branch_focus_actions.saturating_add(1)
        } else {
            1
        };
        world.decision_round = world.decision_round.saturating_add(1);
        update_waits(&mut world, action.action_seq, &opportunity_seqs);
        dispatch.state = if matches!(node.node.status, ObservedStatus::UsageUncertain) {
            ExplorationDispatchState::Uncertain
        } else {
            ExplorationDispatchState::Observed
        };
        dispatch.node_id = Some(node_id.clone());
        dispatch.outcome_reason = Some(settlement.class.code().to_owned());
        dispatch.evidence = settlement.evidence;
        dispatch.terminal_class = Some(settlement.class);
        let node = recorded_with_derived_counts(&world, &existing_nodes, &facts, &dispatch, node);
        put_record(
            session,
            &self.context,
            NODE_RECORD_KIND,
            &node_id,
            &self.owner,
            &node,
        )
        .await?;
        put_world_edge(
            session,
            &self.context,
            NODE_RECORD_KIND,
            &node_id,
            &world.id,
        )
        .await?;
        put_record(
            session,
            &self.context,
            DISPATCH_RECORD_KIND,
            dispatch_id,
            &self.owner,
            &dispatch,
        )
        .await?;
        put_record(
            session,
            &self.context,
            WORLD_RECORD_KIND,
            &world.id,
            &self.owner,
            &world,
        )
        .await?;
        Ok(CoordinatorStepResult {
            decision: dispatch.decision,
            dispatch_id: Some(dispatch_id.to_owned()),
            node_id: Some(node_id),
            outcome: settlement.class.code().to_owned(),
        })
    }

    pub async fn final_candidate_request(
        &self,
        world_id: &str,
        node_id: &str,
    ) -> Result<FinalCandidateRequest> {
        let mut session = self.store.session().await?;
        let world: ExplorationWorldV1 =
            need_record(&mut session, &self.context, WORLD_RECORD_KIND, world_id).await?;
        world.validate()?;
        check_world_live(&mut session, &self.context, &world).await?;
        let node: PersistentSearchNode =
            need_record(&mut session, &self.context, NODE_RECORD_KIND, node_id).await?;
        if node.world_id != world.id
            || !world.node_ids.iter().any(|id| id == node_id)
            || !node.intermediate_only
        {
            return Err(Error::Conflict(
                "selected node does not belong to the requested world".into(),
            ));
        }
        // A final candidate is proposed for re-resolution against the approved
        // parent and independent formal evaluation, so it must rest on a development
        // observation the E03 gate verified: a valid node whose evidence is trusted.
        // A fixture, a refused report, an unobserved outcome and a record written
        // before the gate existed are none of those.
        if !matches!(node.node.status, ObservedStatus::Valid { .. }) {
            return Err(Error::Conflict(
                "selected node is not a valid observed candidate".into(),
            ));
        }
        if node.evidence != ExplorationEvidenceV1::Trusted {
            return Err(Error::Conflict(format!(
                "selected node's development evidence is {}, not trusted",
                node.evidence.as_str()
            )));
        }
        if node_content_status(&mut session, &self.context, &world, node_id, &node).await?
            != ExplorationContentStatus::CurrentVerified
        {
            return Err(source_legacy_content());
        }
        session.commit().await?;
        let bundle = node
            .candidate_bundle_digest
            .ok_or_else(|| Error::Invalid("selected node has no development candidate".into()))?;
        Ok(FinalCandidateRequest {
            world_id: world.id,
            selected_node_id: node_id.into(),
            selected_bundle_digest: bundle,
            approved_parent_digest: world.approved_parent_digest,
            requires_recompile_against_approved_parent: true,
            requires_independent_formal_evaluation: true,
        })
    }

    /// The world, the nodes it lists (in order) and the dispatch facts its recovery
    /// state is derived from (`load_facts_in_session`): what a decision is a function
    /// of (the recovery state is derived from the nodes and the facts together, never
    /// read from a stored counter).
    async fn load_world_nodes(
        &self,
        world_id: &str,
    ) -> Result<(
        ExplorationWorldV1,
        Vec<PersistentSearchNode>,
        Vec<ExplorationDispatchFact>,
        Vec<bool>,
    )> {
        let mut session = self.store.session().await?;
        let world: ExplorationWorldV1 =
            need_record(&mut session, &self.context, WORLD_RECORD_KIND, world_id).await?;
        world.validate()?;
        check_world_live(&mut session, &self.context, &world).await?;
        let nodes = self.load_nodes_in_session(&mut session, &world).await?;
        let facts = self
            .load_facts_in_session(&mut session, &world, &nodes)
            .await?;
        let repair_readiness =
            evaluate_repair_readiness(&mut session, &self.context, &world, &nodes, &facts).await?;
        for (id, node) in world.node_ids.iter().zip(&nodes) {
            if node.evidence == ExplorationEvidenceV1::Trusted
                && matches!(node.node.status, ObservedStatus::Valid { .. })
                && node_content_status(&mut session, &self.context, &world, id, node).await?
                    != ExplorationContentStatus::CurrentVerified
            {
                return Err(source_legacy_content());
            }
        }
        session.commit().await?;
        Ok((world, nodes, facts, repair_readiness))
    }

    async fn load_nodes_in_session(
        &self,
        session: &mut Session,
        world: &ExplorationWorldV1,
    ) -> Result<Vec<PersistentSearchNode>> {
        let mut nodes = Vec::with_capacity(world.node_ids.len());
        for node_id in &world.node_ids {
            nodes.push(need_record(session, &self.context, NODE_RECORD_KIND, node_id).await?);
        }
        Ok(nodes)
    }

    /// The dispatch facts the recovery state of `world` is derived from
    /// (`derive_recovery`): none when its nodes hold no repairable failure, otherwise
    /// every fact the world lists, in its order.
    ///
    /// A world that holds no repairable failure has no recovery to derive: a completed
    /// `Recover` repairs a repairable failure, which `settle` leaves as stored, so in a
    /// consistent world it names a node that still is one; a world that is not
    /// consistent is refused by `registered_budget`; and `run_next` reads every listed
    /// fact anyway (`dispatch_for_request`). The decision of such a world therefore
    /// does not depend on its facts being readable, which is what it always was.
    ///
    /// Once the world holds a repairable failure, whatever its kind, every listed fact
    /// is read, and one that cannot be read is the reader's own error, never skipped
    /// and never turned into an answer: a missing one is `NotFound`, a redacted one and
    /// one of an unsupported schema are `Conflict`s that name it. The recovery state a
    /// decision rests on is not guessed from part of the facts.
    async fn load_facts_in_session(
        &self,
        session: &mut Session,
        world: &ExplorationWorldV1,
        nodes: &[PersistentSearchNode],
    ) -> Result<Vec<ExplorationDispatchFact>> {
        if !holds_repairable_failure(nodes) {
            return Ok(Vec::new());
        }
        let mut facts = Vec::with_capacity(world.dispatch_ids.len());
        for dispatch_id in &world.dispatch_ids {
            facts.push(need_dispatch_fact(session, &self.context, dispatch_id).await?);
        }
        Ok(facts)
    }
}

fn source_legacy_content() -> Error {
    Error::Conflict("source_legacy: development evidence is not current Skill content".into())
}

// New nodes link their exact Prepared/Observed facts. Old immutable nodes have
// no such content edge and remain readable history, with no current capability.
async fn node_content_status(
    s: &mut Session,
    ctx: &Context,
    world: &ExplorationWorldV1,
    node_id: &str,
    node: &PersistentSearchNode,
) -> Result<ExplorationContentStatus> {
    let edges = s
        .outgoing_edges_bounded(ctx, "artifact", &storage_id(NODE_RECORD_KIND, node_id)?, 3)
        .await?;
    let mut observed = None;
    for (kind, id) in edges {
        if kind != "artifact" {
            continue;
        }
        let value: serde_json::Value = s.need(ctx, "artifact", &id).await?;
        if value["schema_version"] != crate::optimization::OPTIMIZATION_STAGE_FACT_SCHEMA
            || value["kind"] != "development_observed"
        {
            continue;
        }
        if observed.replace((id, value)).is_some() {
            return Err(Error::Conflict(
                "exploration node names multiple development observations".into(),
            ));
        }
    }
    let Some((observed_id, value)) = observed else {
        return Ok(ExplorationContentStatus::SourceLegacy);
    };
    let observed: StageFact = serde_json::from_value(value).map_err(|_| Error::Forbidden)?;
    let prepared_id = crate::optimization::development_request_fact_id(&observed)?;
    let view =
        verified_development_observation_in_session(ctx, s, &prepared_id, &observed_id).await?;
    if view.candidate_consumption != Some(CandidateConsumption::ProjectionConsumed) {
        return Ok(ExplorationContentStatus::SourceLegacy);
    }
    let prepared: StageFact = s.need(ctx, "artifact", &prepared_id).await?;
    let request: crate::optimization::DevelopmentRunRequest =
        serde_json::from_value(prepared.payload).map_err(|_| Error::Forbidden)?;
    let report: DevelopmentRunReport =
        serde_json::from_value(observed.payload).map_err(|_| Error::Forbidden)?;
    let quality = mean_quality_micros(
        view.outcomes
            .iter()
            .map(|task| u64::from(task.candidate_score_micros))
            .sum(),
        view.outcomes.len(),
    );
    let expected_parent = if let Some(parent_seq) = node.node.search_parent_seq {
        let mut parent: PersistentSearchNode = need_record(
            s,
            ctx,
            NODE_RECORD_KIND,
            &node_id_for(&world.id, parent_seq),
        )
        .await?;
        let recovering = matches!(parent.node.status, ObservedStatus::RepairableFailure { .. });
        loop {
            if let (Some(_), Some(bundle)) = (
                parent.candidate_skill_digest.as_ref(),
                parent.candidate_bundle_digest.as_ref(),
            ) {
                break bundle.clone();
            }
            if !recovering {
                return Err(Error::Conflict(
                    "development parent has no complete candidate Bundle".into(),
                ));
            }
            // Recover uses the same nearest complete ancestor as
            // expected_parent_binding; a candidate-less failure is not a Bundle.
            let Some(parent_seq) = parent.node.search_parent_seq else {
                break world.parent_bundle_digest.clone();
            };
            parent = need_record(
                s,
                ctx,
                NODE_RECORD_KIND,
                &node_id_for(&world.id, parent_seq),
            )
            .await?;
        }
    } else {
        world.parent_bundle_digest.clone()
    };
    if view.episode_id != world.id
        || view.step != node.node.node_seq
        || node.terminal_class != Some(StepTerminalClass::CandidateObserved)
        || view.environment_digest != world.environment_digest
        || request.parent_bundle_digest != expected_parent
        || node.candidate_bundle_digest.as_deref() != Some(request.candidate_bundle_digest.as_str())
        || node.development_selection_digest.as_deref()
            != Some(
                fingerprint(&crate::optimization::select_development(&request, &report)?)?.as_str(),
            )
        || !matches!(
            &node.node.status,
            ObservedStatus::Valid { quality_micros } if *quality_micros == quality
        )
    {
        return Err(Error::Conflict(
            "exploration node differs from its actual development observation".into(),
        ));
    }
    let bundle: crate::compiler::LoadedAuthenticatedBundleRecord = s
        .need(
            ctx,
            "artifact",
            &format!("formal-bundle-{}", request.candidate_bundle_digest),
        )
        .await?;
    if node.candidate_skill_digest.as_deref()
        != Some(skill_snapshot_digest(&bundle.bundle.skill)?.as_str())
    {
        return Err(Error::Conflict(
            "exploration node Skill differs from its actual development observation".into(),
        ));
    }
    Ok(ExplorationContentStatus::CurrentVerified)
}

/// A world as a dispatch finds it: the world, the nodes it lists (in order), the
/// dispatch facts its recovery state is derived from (`load_facts_in_session`) and
/// the actions it offers over them.
struct LoadedWorld {
    world: ExplorationWorldV1,
    nodes: Vec<PersistentSearchNode>,
    facts: Vec<ExplorationDispatchFact>,
    repair_readiness: Vec<bool>,
    legal: LegalActionsV1,
}

/// What the node of a dispatch records about the outcome of its step: its status and
/// the gate's label, the digests of the candidate it names (none unless a verdict saw
/// a candidate) and the closed class of the outcome, whose fixed code is the reason the
/// dispatch fact stores.
struct Settlement {
    status: ObservedStatus,
    evidence: ExplorationEvidenceV1,
    skill_digest: Option<String>,
    bundle_digest: Option<String>,
    selection_digest: Option<String>,
    class: StepTerminalClass,
}

impl Settlement {
    /// A step that ended without a candidate: a terminal failure, no gate verdict. A
    /// no change, an incumbent kept and every rejection are told apart by `class`, not
    /// by the status: the decision takes all of them as the terminal failure they were
    /// before the classes existed.
    fn hard_failure(class: StepTerminalClass) -> Self {
        Self {
            status: ObservedStatus::HardFailure,
            evidence: ExplorationEvidenceV1::NotObserved,
            skill_digest: None,
            bundle_digest: None,
            selection_digest: None,
            class,
        }
    }

    /// The terminal state of a dispatch that was paid for and whose outcome cannot
    /// be recorded as observed. After a dispatch a cancel, a crash and an uncertain
    /// usage all count as a used opportunity and are never repeated automatically
    /// (plan §7.2.1), so the node is `UsageUncertain` (no gate verdict, no candidate)
    /// and the dispatch ends `Uncertain`.
    fn uncertain(class: StepTerminalClass) -> Self {
        Self {
            status: ObservedStatus::UsageUncertain,
            evidence: ExplorationEvidenceV1::NotObserved,
            skill_digest: None,
            bundle_digest: None,
            selection_digest: None,
            class,
        }
    }
}

/// The step result of a dispatch that already has its terminal state: what a
/// reconnect gets, and what the resumer that finished after another one gets.
fn terminal_result(dispatch: ExplorationDispatchFact) -> CoordinatorStepResult {
    CoordinatorStepResult {
        decision: dispatch.decision,
        dispatch_id: Some(dispatch.id),
        node_id: dispatch.node_id,
        outcome: dispatch
            .outcome_reason
            .unwrap_or_else(|| "terminal_dispatch".into()),
    }
}

/// The guards a dispatch passes before it is claimed or resumed: the selected action
/// is still one the world offers, the request binds its parent and context, and a
/// fact already stored for this dispatch records exactly these inputs (a request that
/// meets another request's claim is an idempotency conflict).
fn guard_dispatch_inputs(
    state: &LoadedWorld,
    decision: &CoordinatorDecision,
    request: &OptimizationStepRequest<'_>,
    request_digest: &str,
    (action_id, action_seq): (&str, u32),
    stored: Option<&ExplorationDispatchFact>,
) -> Result<(LegalActionV1, String, String)> {
    let LoadedWorld {
        world,
        nodes,
        legal,
        ..
    } = state;
    let selected_action = legal
        .actions
        .iter()
        .find(|action| action.action_seq == action_seq && action.action_id == action_id)
        .ok_or_else(|| Error::Conflict("selected action is no longer legal".into()))?
        .clone();
    let (expected_parent_skill_digest, expected_parent_bundle_digest) =
        expected_parent_binding(world, nodes, &selected_action)?;
    validate_optimization_request_binding(world, nodes, &selected_action, request)?;
    if let Some(existing) = stored
        && (existing.request_digest != request_digest
            || existing.action_seq != action_seq
            || fingerprint(&existing.decision)? != fingerprint(decision)?
            || fingerprint(&existing.selected_action)? != fingerprint(&selected_action)?
            || existing.expected_parent_skill_digest != expected_parent_skill_digest
            || existing.expected_parent_bundle_digest != expected_parent_bundle_digest
            || existing.context_signature != world.context_signature)
    {
        return Err(Error::Conflict("dispatch idempotency conflict".into()));
    }
    Ok((
        selected_action,
        expected_parent_skill_digest.into(),
        expected_parent_bundle_digest.into(),
    ))
}

/// Id of the node a world writes as its `node_seq`-th.
fn node_id_for(world_id: &str, node_seq: u32) -> String {
    format!("node-{world_id}-{node_seq}")
}

/// Refuses a world whose nodes cannot be named: a node is stored under
/// `node-{world}-{seq}`, which has to be an identifier (128 bytes). It covers the
/// node about to be written and the last node a world may hold (`MAX_NODES`), so a
/// world is refused whole instead of at the node it first fails on: its id may not
/// pass 120 bytes (`ensure_new_world_shape` refuses a longer one at registration).
fn ensure_nodes_nameable(world_id: &str, next_node_seq: u32) -> Result<()> {
    for node_seq in [next_node_seq, u32::from(MAX_NODES)] {
        storage_id(NODE_RECORD_KIND, &node_id_for(world_id, node_seq)).map_err(|_| {
            Error::Invalid("exploration world id is too long to name its nodes".into())
        })?;
    }
    Ok(())
}

/// Where the node a dispatch derives sits in the prefix, as `derive_legal_actions`
/// numbers the action it comes from: `(search_parent_seq, branch_seq, depth)`. A
/// root has no parent and depth 1; a `Deepen` and a `Recover` are the child of the
/// node they start from.
fn node_placement(action: &LegalActionV1) -> (Option<u32>, u32, u8) {
    match &action.kind {
        ActionKindV1::Widen { .. } => (None, action.branch_seq, 1),
        ActionKindV1::Deepen { parent_node_seq } => (
            Some(*parent_node_seq),
            action.branch_seq,
            action.target_depth,
        ),
        ActionKindV1::Recover {
            failed_node_seq, ..
        } => (
            Some(*failed_node_seq),
            action.branch_seq,
            action.target_depth,
        ),
    }
}

/// The node a `Recover` repairs and the id it is stored under, found where the
/// dispatch looks for them: the node of sequence `failed_node_seq` is the
/// `failed_node_seq`-th node the world lists (`settle` numbers nodes that way).
/// `None` when the world does not list it there.
fn find_recover_target<'a>(
    world: &'a ExplorationWorldV1,
    nodes: &[PersistentSearchNode],
    failed_node_seq: u32,
) -> Option<(usize, &'a str)> {
    let index = usize::try_from(failed_node_seq).ok()?.checked_sub(1)?;
    let id = world.node_ids.get(index)?;
    (nodes.get(index)?.node.node_seq == failed_node_seq).then_some((index, id.as_str()))
}

// The outcome of a dispatch is always one closed class (`StepTerminalClass`): what a
// candidate's verdict, a step that ended without one and a dispatch that was paid for
// and could not be recorded as observed are settled as. The fixed code of the class
// is the only text the node, the dispatch fact and the step result keep of it: a
// refusal never stores the error, the model or the source it came from.

/// The observation gate's verdict on the evidence behind a `Candidate` outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CandidateVerdict {
    /// The gate verified the report; the quality is the mean of the scores it
    /// recomputed, not the runner's own.
    Trusted { quality_micros: u32 },
    /// The report declared Fixture provenance; the gate was not asked.
    FixtureDeclared,
    /// The gate refused the report.
    Rejected,
    /// The gate could not answer (a storage or infrastructure failure).
    Unverified,
    /// The verdict saw a candidate whose digests cannot be computed (`candidate_material`),
    /// so its node would name nothing. It is the uncertain path, like an unanswered
    /// gate: the step is paid for and its dispatch must still end in a node.
    Unmaterialized,
}

impl CandidateVerdict {
    /// The node status, evidence label and outcome class the verdict records. Only
    /// a verified report is `Valid`; a fixture or refused one is a terminal
    /// `HardFailure` (no new status: replay, strategy and the wire formats keep their
    /// vocabulary) told apart by its label; an unanswered gate is the existing
    /// uncertain path and the dispatch ends `Uncertain`.
    fn observed(self) -> (ObservedStatus, ExplorationEvidenceV1, StepTerminalClass) {
        match self {
            Self::Trusted { quality_micros } => (
                ObservedStatus::Valid { quality_micros },
                ExplorationEvidenceV1::Trusted,
                StepTerminalClass::CandidateObserved,
            ),
            Self::FixtureDeclared => (
                ObservedStatus::HardFailure,
                ExplorationEvidenceV1::FixtureDeclared,
                StepTerminalClass::FixtureEvidenceNotAccepted,
            ),
            Self::Rejected => (
                ObservedStatus::HardFailure,
                ExplorationEvidenceV1::EvidenceRejected,
                StepTerminalClass::DevelopmentEvidenceRejected,
            ),
            Self::Unverified => (
                ObservedStatus::UsageUncertain,
                ExplorationEvidenceV1::NotObserved,
                StepTerminalClass::DevelopmentEvidenceUnverified,
            ),
            Self::Unmaterialized => (
                ObservedStatus::UsageUncertain,
                ExplorationEvidenceV1::NotObserved,
                StepTerminalClass::CandidateMaterialUnavailable,
            ),
        }
    }

    /// Whether the node still names the candidate it dispatched (bundle, skill and
    /// selection digests). Every verdict that saw the candidate keeps them, for the
    /// audit trail and the revocation cleanup; an uncertain node names none, like
    /// every other uncertain node.
    fn keeps_candidate(self) -> bool {
        !matches!(self, Self::Unverified | Self::Unmaterialized)
    }
}

/// How the gate's error maps to a verdict. A refusal of the evidence itself (no
/// report or receipt, a mismatch, a forbidden provenance, a malformed fact) rejects
/// it. A storage or infrastructure failure says nothing about the evidence, so it
/// leaves it unverified rather than rejected. Every variant is named: a new one has
/// to be decided here.
fn verdict_for_gate_error(error: &Error) -> CandidateVerdict {
    match error {
        Error::Forbidden | Error::Conflict(_) | Error::NotFound | Error::Invalid(_) => {
            CandidateVerdict::Rejected
        }
        Error::ClockRegressed
        | Error::OccurrenceTimeColumnInvalid
        | Error::Budget
        | Error::Capacity(_)
        | Error::Cancelled
        | Error::Internal => CandidateVerdict::Unverified,
    }
}

/// The mean of the per-task candidate scores over the manifest's tasks, the same
/// rule the node's quality has always used, clamped to the score range.
fn mean_quality_micros(total_micros: u64, task_count: usize) -> u32 {
    if task_count == 0 {
        return 0;
    }
    u32::try_from(total_micros / task_count as u64)
        .unwrap_or(1_000_000)
        .min(1_000_000)
}

/// The provenance the stored `DevelopmentObserved` report declared about itself.
/// `None` when the fact is absent, redacted or no report; the gate then refuses it
/// on its own terms.
async fn declared_provenance(
    session: &mut Session,
    ctx: &Context,
    observed_fact_id: &str,
) -> Result<Option<DevelopmentExecutionProvenance>> {
    let Some(value) = session
        .get::<serde_json::Value>(ctx, "artifact", observed_fact_id)
        .await?
    else {
        return Ok(None);
    };
    let Ok(fact) = serde_json::from_value::<StageFact>(value) else {
        return Ok(None);
    };
    if fact.kind != StageFactKind::DevelopmentObserved {
        return Ok(None);
    }
    Ok(serde_json::from_value::<DevelopmentRunReport>(fact.payload)
        .ok()
        .map(|report| report.provenance))
}

/// Puts the development evidence behind a `Candidate` outcome through E03's
/// observation gate, inside the caller's session. A Fixture report is not sent to
/// the gate: it can never be trusted, and the label says it was a fixture, not that
/// it was forged. Any other declared provenance is a claim, checked by the gate
/// against the persisted receipts, budget rows, recomputed scores and live sources.
/// It never returns an error: the step has been paid for and its dispatch claimed,
/// and an error here would leave that claim open for good (the dispatch id depends
/// only on the world and the action, so a retry meets "dispatch idempotency
/// conflict").
///
/// The facts are read from the store, so a journal that does not persist its facts
/// there leaves nothing to verify: the evidence is refused, not trusted.
async fn judge_candidate_evidence(
    session: &mut Session,
    ctx: &Context,
    request_fact_id: &str,
    observed_fact_id: &str,
    task_count: usize,
) -> CandidateVerdict {
    match declared_provenance(session, ctx, observed_fact_id).await {
        Ok(Some(DevelopmentExecutionProvenance::Fixture)) => {
            return CandidateVerdict::FixtureDeclared;
        }
        Ok(_) => {}
        Err(error) => return verdict_for_gate_error(&error),
    }
    match verified_development_observation_in_session(
        ctx,
        session,
        request_fact_id,
        observed_fact_id,
    )
    .await
    {
        // §6.7.4 Q-29 (V121.a): a verified comparison is Skill content evidence only
        // when its runner consumed the candidate's projection. An identity-only (or
        // undeclared legacy) runner proves the receipt chain, never the content.
        Ok(view)
            if view.candidate_consumption != Some(CandidateConsumption::ProjectionConsumed) =>
        {
            CandidateVerdict::Rejected
        }
        Ok(view) => CandidateVerdict::Trusted {
            quality_micros: mean_quality_micros(
                view.outcomes
                    .iter()
                    .map(|outcome| u64::from(outcome.candidate_score_micros))
                    .sum(),
                task_count,
            ),
        },
        Err(error) => verdict_for_gate_error(&error),
    }
}

/// The digests a node names for the candidate it dispatched.
struct CandidateMaterial {
    skill_digest: String,
    bundle_digest: String,
    selection_digest: String,
}

/// The digests of a candidate, or `None` when one cannot be computed: the skill the
/// edit produced is validated before it is digested, and the selection is
/// serialized. A step that compiled and was selected is not expected to fail either,
/// but by then the step is paid for, and a failure here must not leave its claim
/// open.
fn candidate_material(
    edit: &CompiledSkillEdit,
    bundle: &ResolvedBundle,
    selection: &DevelopmentSelection,
) -> Option<CandidateMaterial> {
    Some(CandidateMaterial {
        skill_digest: skill_snapshot_digest(&edit.output).ok()?,
        bundle_digest: bundle.digest.clone(),
        selection_digest: fingerprint(selection).ok()?,
    })
}

fn current_candidate_material(
    edit: &CompiledSkillEdit,
    bundle: &evo_core::contract::ResolvedBundleV3,
    selection: &DevelopmentSelection,
) -> Option<CandidateMaterial> {
    Some(CandidateMaterial {
        skill_digest: skill_snapshot_digest(&edit.output).ok()?,
        bundle_digest: bundle.digest.clone(),
        selection_digest: fingerprint(selection).ok()?,
    })
}

/// The verdict a candidate ends up with once its material is known. A verdict that
/// saw the candidate (every verdict but an unanswered gate) names it, so without its
/// material it is `Unmaterialized`, the uncertain path; one that keeps nothing keeps
/// its own verdict and names nothing.
fn materialize<T>(verdict: CandidateVerdict, material: Option<T>) -> (CandidateVerdict, Option<T>) {
    if !verdict.keeps_candidate() {
        return (verdict, None);
    }
    match material {
        Some(material) => (verdict, Some(material)),
        None => (CandidateVerdict::Unmaterialized, None),
    }
}

/// What the node of a dispatch records of the outcome its step ended with. Every
/// outcome has one: the step is paid for and its dispatch is claimed, so nothing here
/// is an error. A candidate rests on the runner's own report (its provenance and
/// scores grant nothing, E03): the observation gate runs in the caller's session, so
/// its verdict and the node it decides are one commit, and a refusal is a terminal
/// node. A gate that could not answer, and a candidate without its digests, are the
/// uncertain path.
async fn settlement_for(
    session: &mut Session,
    ctx: &Context,
    outcome: Result<OptimizationStepOutcome>,
    request_fact_id: &str,
    observed_fact_id: &str,
    task_count: usize,
) -> Settlement {
    match outcome {
        Ok(OptimizationStepOutcome::Candidate {
            edit,
            bundle,
            selection,
        }) => {
            let verdict = judge_candidate_evidence(
                session,
                ctx,
                request_fact_id,
                observed_fact_id,
                task_count,
            )
            .await;
            let (verdict, material) =
                materialize(verdict, candidate_material(&edit, &bundle, &selection));
            let (status, evidence, class) = verdict.observed();
            let (skill_digest, bundle_digest, selection_digest) = match material {
                Some(material) => (
                    Some(material.skill_digest),
                    Some(material.bundle_digest),
                    Some(material.selection_digest),
                ),
                None => (None, None, None),
            };
            Settlement {
                status,
                evidence,
                skill_digest,
                bundle_digest,
                selection_digest,
                class,
            }
        }
        Ok(OptimizationStepOutcome::CurrentCandidate {
            edit,
            bundle,
            selection,
        }) => {
            let verdict = judge_candidate_evidence(
                session,
                ctx,
                request_fact_id,
                observed_fact_id,
                task_count,
            )
            .await;
            let (verdict, material) = materialize(
                verdict,
                current_candidate_material(&edit, &bundle, &selection),
            );
            let (status, evidence, class) = verdict.observed();
            let (skill_digest, bundle_digest, selection_digest) = match material {
                Some(material) => (
                    Some(material.skill_digest),
                    Some(material.bundle_digest),
                    Some(material.selection_digest),
                ),
                None => (None, None, None),
            };
            Settlement {
                status,
                evidence,
                skill_digest,
                bundle_digest,
                selection_digest,
                class,
            }
        }
        Ok(OptimizationStepOutcome::NoChange { class })
        | Ok(OptimizationStepOutcome::Rejected { class }) => Settlement::hard_failure(class),
        Ok(OptimizationStepOutcome::Uncertain { class }) => Settlement::uncertain(class),
        Err(Error::Cancelled) => Settlement::uncertain(StepTerminalClass::CancelledOrUncertain),
        // The error is not kept: it can echo a source, a model answer or a store.
        Err(_) => Settlement::uncertain(StepTerminalClass::OptimizationDispatchOutcomeUncertain),
    }
}

/// What a world has to be to be registered: valid and collecting, nothing listed (no
/// node, dispatch or history), the scheduling state a dispatch moves still at its
/// initial value, and an id that names every node it may hold.
fn ensure_new_world_shape(world: &ExplorationWorldV1) -> Result<()> {
    world.validate()?;
    if world.state != WorldState::Collecting
        || !world.node_ids.is_empty()
        || !world.dispatch_ids.is_empty()
        || !world.history_ids.is_empty()
    {
        return Err(Error::Invalid(
            "new world must start empty and collecting".into(),
        ));
    }
    // The scheduling state `run_next` moves starts as it is initially. It is no part
    // of the registration fingerprint, so a request that carried another would
    // converge on the registered world and report a first decision that is not the
    // registered world's own (plan §7.3: no fabricated branches).
    if world.decision_round != 0
        || world.current_branch_seq.is_some()
        || world.current_branch_focus_actions != 0
        || !world.waits.is_empty()
    {
        return Err(Error::Invalid(
            "new world must start at its initial scheduling state".into(),
        ));
    }
    // A world that cannot name its nodes could not finish a dispatch (its node is
    // written after the step is paid for).
    ensure_nodes_nameable(&world.id, 1)?;
    Ok(())
}

fn is_repairable_terminal_class(class: StepTerminalClass) -> bool {
    matches!(
        class,
        StepTerminalClass::EditCompileFailed | StepTerminalClass::BundleCompileFailed
    )
}

async fn artifact_is_live(session: &mut Session, ctx: &Context, id: &str) -> Result<bool> {
    let closure = session
        .upstream_closure(ctx, &[("artifact", id)], 256)
        .await?;
    Ok(!closure
        .iter()
        .any(|node| node.tombstone.is_some() || node.redacted))
}

/// Read-only §7.2.3 / V106.b/c triple gate over stored nodes:
/// 1. Coordinator provenance & derived `episode_id` anti-tamper (mismatch returns `Conflict`;
///    bare storage rewrites without provenance are never eligible for `Recover`).
/// 2. Matching live, unrevoked `RepairTemplateV1` covering `failure_kind`.
/// 3. Matching live, unrevoked `ResetReceiptV1` bound to `(world.id, node_id, episode_id)`
///    whose `post_environment_digest == world.environment_digest`.
///
/// Missing/revoked/drifted template or receipt fails closed (`false`, treated as not reset).
async fn evaluate_repair_readiness(
    session: &mut Session,
    ctx: &Context,
    world: &ExplorationWorldV1,
    nodes: &[PersistentSearchNode],
    facts: &[ExplorationDispatchFact],
) -> Result<Vec<bool>> {
    if !holds_repairable_failure(nodes) {
        return Ok(vec![false; nodes.len()]);
    }
    let mut live_templates: Vec<(String, RepairTemplateV1)> = Vec::new();
    for (id, value) in session
        .artifacts_by_schema(ctx, REPAIR_TEMPLATE_SCHEMA)
        .await?
    {
        if !artifact_is_live(session, ctx, &id).await? {
            continue;
        }
        if let Ok(template) = serde_json::from_value::<RepairTemplateV1>(value)
            && let Ok(digest) = template.digest()
        {
            live_templates.push((digest, template));
        }
    }
    let mut live_receipts: Vec<ResetReceiptV1> = Vec::new();
    for (id, value) in session
        .artifacts_by_schema(ctx, RESET_RECEIPT_SCHEMA)
        .await?
    {
        if !artifact_is_live(session, ctx, &id).await? {
            continue;
        }
        if let Ok(receipt) = serde_json::from_value::<ResetReceiptV1>(value)
            && receipt.validate().is_ok()
        {
            live_receipts.push(receipt);
        }
    }
    let mut readiness = vec![false; nodes.len()];
    for (index, node) in nodes.iter().enumerate() {
        let ObservedStatus::RepairableFailure {
            episode_id,
            failure_kind,
            repair_template_digest,
            environment_reset,
            ..
        } = &node.node.status
        else {
            continue;
        };
        if !is_repairable_kind(*failure_kind) {
            continue;
        }
        let Some(node_id) = world.node_ids.get(index) else {
            continue;
        };
        let producing_fact = facts
            .iter()
            .find(|fact| fact.node_id.as_deref() == Some(node_id.as_str()));
        // Gate 1: coordinator provenance & derived episode_id anti-tamper (§7.2.3 L1136, V106.b).
        match (
            node.repair_provenance.as_ref(),
            producing_fact.and_then(|fact| fact.repair_provenance.as_ref()),
        ) {
            (None, None) => {
                // Bare storage rewrite or legacy node without provenance: never offers Recover.
                continue;
            }
            (None, Some(_)) | (Some(_), None) => {
                return Err(Error::Conflict(
                    "repairable failure provenance mismatch between node and dispatch fact".into(),
                ));
            }
            (Some(node_prov), Some(fact_prov)) => {
                node_prov.validate().map_err(|_| {
                    Error::Conflict("invalid repairable failure provenance on node".into())
                })?;
                let Some(fact) = producing_fact else {
                    return Err(Error::Conflict(
                        "repairable failure lacks producing dispatch fact".into(),
                    ));
                };
                if node_prov != fact_prov
                    || fact.state != ExplorationDispatchState::Observed
                    || node.terminal_class.is_none()
                    || node.terminal_class != fact.terminal_class
                {
                    return Err(Error::Conflict(
                        "repairable failure provenance does not match producing dispatch fact"
                            .into(),
                    ));
                }
                let class = node.terminal_class.unwrap();
                if !is_repairable_terminal_class(class)
                    || class.code() != node_prov.terminal_class_code
                {
                    return Err(Error::Conflict(
                        "terminal class cannot mint a repairable failure".into(),
                    ));
                }
                let expected_episode = derive_repair_episode_id(
                    &world.id,
                    &world.context_signature,
                    &node_prov.terminal_class_code,
                    &node_prov.failure_locator_digest,
                )?;
                if episode_id != &expected_episode {
                    return Err(Error::Conflict(
                        "repairable failure episode_id differs from coordinator provenance".into(),
                    ));
                }
            }
        }
        if !*environment_reset {
            continue;
        }
        // Gate 2: registered, live RepairTemplateV1 matching digest and failure_kind.
        let template_ok = live_templates.iter().any(|(digest, template)| {
            digest == repair_template_digest && template.applies_to(*failure_kind)
        });
        if !template_ok {
            continue;
        }
        // Gate 3: persisted, live ResetReceiptV1 bound to world, node, episode and current env.
        let receipt_ok = live_receipts.iter().any(|receipt| {
            receipt.world_id == world.id
                && receipt.failed_node_id == *node_id
                && receipt.episode_id == *episode_id
                && receipt.post_environment_digest == world.environment_digest
        });
        readiness[index] = receipt_ok;
    }
    Ok(readiness)
}

/// Pure decision over a read-only prefix (plan §7.1): no store access, no
/// clock, no randomness beyond the world's frozen simulation seed.
fn pure_decision(
    world: &ExplorationWorldV1,
    nodes: &[PersistentSearchNode],
    facts: &[ExplorationDispatchFact],
) -> Result<CoordinatorDecision> {
    let readiness = vec![true; nodes.len()];
    pure_decision_with_readiness(world, nodes, facts, &readiness)
}

fn pure_decision_with_readiness(
    world: &ExplorationWorldV1,
    nodes: &[PersistentSearchNode],
    facts: &[ExplorationDispatchFact],
    repair_readiness: &[bool],
) -> Result<CoordinatorDecision> {
    // The decision records the digests of the very policy and caps it passes
    // to `decide_elastic` (E14): a dispatched decision is then evidence of the
    // mechanism that produced it, not of whichever policy is stored later.
    let policy = &world.policy;
    let caps = &world.caps;
    let policy_digest = policy.digest()?;
    let caps_digest = caps.digest()?;
    if world.state != WorldState::Collecting {
        return Ok(CoordinatorDecision {
            world_id: world.id.clone(),
            prefix_digest: fingerprint(&nodes)?,
            legal_actions_digest: fingerprint(&Vec::<String>::new())?,
            policy_digest,
            caps_digest,
            action: BatchActionV1::Stop {
                reason: "world_not_collecting".into(),
            },
        });
    }
    let prefix = prefix_projection_with_readiness(world, nodes, facts, repair_readiness)?;
    let legal = derive_legal_actions_with_readiness(world, nodes, facts, repair_readiness)?;
    let budget = BudgetViewV1 {
        remaining_nodes: world.caps.max_nodes.saturating_sub(nodes.len() as u8),
        remaining_recovery_dispatches: world.remaining_recovery_dispatches,
        remaining_root_micros: world.remaining_root_micros,
    };
    let action = decide_elastic(policy, &prefix, &legal, &budget, caps, world.simulation)?;
    Ok(CoordinatorDecision {
        world_id: world.id.clone(),
        prefix_digest: fingerprint(&prefix)?,
        legal_actions_digest: fingerprint(&legal)?,
        policy_digest,
        caps_digest,
        action,
    })
}

/// The projection of the stored nodes a decision is taken on: what evo-core's
/// `PrefixViewV2` holds, with the recovery state of every node derived
/// (`derive_recovery`), never read from the counters the nodes are stored with.
#[cfg(test)]
fn prefix_projection(
    world: &ExplorationWorldV1,
    nodes: &[PersistentSearchNode],
    facts: &[ExplorationDispatchFact],
) -> Result<PrefixViewV2> {
    let readiness = vec![true; nodes.len()];
    prefix_projection_with_readiness(world, nodes, facts, &readiness)
}

fn prefix_projection_with_readiness(
    world: &ExplorationWorldV1,
    nodes: &[PersistentSearchNode],
    facts: &[ExplorationDispatchFact],
    repair_readiness: &[bool],
) -> Result<PrefixViewV2> {
    let recovery = derive_recovery_with_readiness(world, nodes, facts, repair_readiness);
    let projected: Vec<_> = nodes
        .iter()
        .zip(recovery.nodes)
        .map(|(stored, derived)| PrefixNodeV2 {
            status: derived.status,
            repair_failures_dispatched: derived.repair_failures_dispatched,
            ..stored.node.clone()
        })
        .collect();
    Ok(PrefixViewV2 {
        schema_version: PrefixViewV2::SCHEMA.into(),
        context_signature: world.context_signature.clone(),
        approved_parent_digest: world.approved_parent_digest.clone(),
        initial_baseline_quality_micros: world.initial_baseline_quality_micros,
        nodes_used: projected.len() as u8,
        nodes: projected,
        current_branch_seq: world.current_branch_seq,
        current_branch_focus_actions: world.current_branch_focus_actions,
        decisions_completed: world.decision_round,
        waits: world.waits.clone(),
        recovery_dispatches_used: recovery.dispatches_used,
    })
}

/// Whether a failure of this kind can be repaired: the kinds a repair addresses
/// (plan §7.2.1: a locatable implementation, compile, type or output-shape problem),
/// which are the ones `PrefixViewV2::validate` accepts for a repairable failure. An
/// environment, resource, safety or unknown failure cannot be renamed into a
/// repairable one, so it is no `Recover`'s target. Every kind is named: a new one has
/// to be decided here.
fn is_repairable_kind(kind: FailureKind) -> bool {
    match kind {
        FailureKind::Compile
        | FailureKind::Implementation
        | FailureKind::Type
        | FailureKind::OutputShape => true,
        FailureKind::Environment
        | FailureKind::Resource
        | FailureKind::Safety
        | FailureKind::Unknown => false,
    }
}

/// Whether the nodes hold a repairable failure, by their stored status and of any kind
/// (one of a kind that cannot be repaired is recorded as the repairable failure it was
/// stored as, and a world that holds one has a recovery state to derive): the rule that
/// decides whether the dispatch facts are read at all (`load_facts_in_session`).
fn holds_repairable_failure(nodes: &[PersistentSearchNode]) -> bool {
    nodes
        .iter()
        .any(|node| matches!(node.node.status, ObservedStatus::RepairableFailure { .. }))
}

/// Whether `status` is a failure a `Recover` repairs: a repairable failure of a kind
/// that can be repaired. The replay refuses a `Recover` of anything else.
fn is_repairable_failure(status: &ObservedStatus) -> bool {
    matches!(
        status,
        ObservedStatus::RepairableFailure { failure_kind, .. } if is_repairable_kind(*failure_kind)
    )
}

/// What a node is for the decision, and what it counts: its status, as the decision
/// takes it, and the repair failures on its line.
struct RecoveryNode {
    /// The stored status, except that a repairable failure of a kind that cannot be
    /// repaired is a hard failure here (the stored record keeps its kind), and the
    /// repairs a repairable failure has used are the derived ones.
    status: ObservedStatus,
    repair_failures_dispatched: u8,
}

/// The recovery state of a world, derived (plan §7.2.1: the recovery queue is a view of
/// the observed failures and the dispatches that really happened, not a fact source
/// that could be edited on its own; it is rebuilt from the persisted nodes and
/// dispatch facts, and a repair that was spent is never given back).
struct RecoveryView {
    /// One entry per node, in the order of the nodes it was derived from.
    nodes: Vec<RecoveryNode>,
    /// The recoveries the world has used: every completed `Recover` (the replay adds
    /// one for each).
    dispatches_used: u8,
}

/// Derives the recovery state of `nodes` from the dispatch facts of the world, the way
/// the replay counts the same history (`node_from_transition`):
///
/// * the repairs of an episode are the `Recover` dispatches that were completed
///   (`Observed` or `Uncertain`: after a dispatch a cancel, a crash and an uncertain
///   usage are all a used chance, plan §7.2.1) whose failed node is a repairable
///   failure of that episode. A `Claimed` one is not counted: it has to stay legal
///   so that it resumes, like a claimed `Deepen`. A repairable failure's own
///   `dispatched_repairs` is the count of its episode, so one episode is repaired at
///   most as often as the caps allow (plan §7.1) wherever its failures sit;
/// * the recoveries a world has used are its completed `Recover` facts;
/// * the repair failures of a node are its parent's, plus one when it is the repair
///   (the node a `Recover` wrote) of a repairable failure and is a repairable failure
///   itself, so a `Deepen` repeats its parent's count, a root has none and a failed
///   node is not changed by the repair that was dispatched on it. A node is a repair
///   when the fact that produced it selected a `Recover` or when its parent is a
///   repairable failure (the only parent a `Recover` has): either alone is enough, so
///   an edit of the one the other does not cover cannot take a repair failure back;
/// * a repairable failure of a kind that cannot be repaired is a hard failure to the
///   decision (`RecoveryNode::status`). The stored record is not touched: failures are
///   recorded by kind, and a kind that is not repairable never becomes repairable
///   (plan §7.2: a safety rejection cannot be reclassified), but it must not leave a
///   prefix the check refuses for good either.
///
/// Nothing is read from the counters a node is stored with. A dispatch listed twice
/// counts once, and a fact whose failed node is not where the world lists it counts
/// as a recovery used and as no repair of any episode: `registered_budget` refuses
/// such a world, this only derives.
fn derive_recovery(
    world: &ExplorationWorldV1,
    nodes: &[PersistentSearchNode],
    facts: &[ExplorationDispatchFact],
) -> RecoveryView {
    let readiness = vec![true; nodes.len()];
    derive_recovery_with_readiness(world, nodes, facts, &readiness)
}

fn derive_recovery_with_readiness(
    world: &ExplorationWorldV1,
    nodes: &[PersistentSearchNode],
    facts: &[ExplorationDispatchFact],
    repair_readiness: &[bool],
) -> RecoveryView {
    let mut repairs_by_episode: BTreeMap<&str, u32> = BTreeMap::new();
    let mut repair_nodes: BTreeSet<&str> = BTreeSet::new();
    let mut counted = BTreeSet::new();
    let mut dispatches_used = 0u32;
    for fact in facts {
        // Every state is named, so a state added later has to be decided here: whether
        // it used the chance of a recovery is the whole question.
        let completed = match fact.state {
            ExplorationDispatchState::Claimed => false,
            ExplorationDispatchState::Observed | ExplorationDispatchState::Uncertain => true,
        };
        let ActionKindV1::Recover {
            failed_node_seq, ..
        } = &fact.selected_action.kind
        else {
            continue;
        };
        if !completed || !counted.insert(fact.id.as_str()) {
            continue;
        }
        dispatches_used += 1;
        if let Some(node_id) = fact.node_id.as_deref() {
            repair_nodes.insert(node_id);
        }
        if let Some((index, _)) = find_recover_target(world, nodes, *failed_node_seq)
            && let Some(target) = nodes.get(index)
            && let ObservedStatus::RepairableFailure {
                episode_id,
                failure_kind,
                ..
            } = &target.node.status
            && is_repairable_kind(*failure_kind)
        {
            *repairs_by_episode.entry(episode_id.as_str()).or_default() += 1;
        }
    }
    // What a node hands its children, by sequence: whether it is a repairable failure
    // and the repair failures on its line. A search parent is older than its children
    // (the prefix check refuses a prefix where it is not), so it is derived first.
    let mut lineage: BTreeMap<u32, (bool, u8)> = BTreeMap::new();
    let mut derived = Vec::with_capacity(nodes.len());
    for (index, stored) in nodes.iter().enumerate() {
        let node = &stored.node;
        let (status, repairable) = match &node.status {
            ObservedStatus::RepairableFailure {
                episode_id,
                failure_kind,
                repair_template_digest,
                environment_reset,
                ..
            } if is_repairable_kind(*failure_kind) => (
                ObservedStatus::RepairableFailure {
                    episode_id: episode_id.clone(),
                    failure_kind: *failure_kind,
                    repair_template_digest: repair_template_digest.clone(),
                    environment_reset: *environment_reset
                        && repair_readiness.get(index).copied().unwrap_or(false),
                    dispatched_repairs: repairs_by_episode
                        .get(episode_id.as_str())
                        .map_or(0, |repairs| u8::try_from(*repairs).unwrap_or(u8::MAX)),
                },
                true,
            ),
            ObservedStatus::RepairableFailure { .. } => (ObservedStatus::HardFailure, false),
            other => (other.clone(), false),
        };
        let parent = node
            .search_parent_seq
            .map(|seq| lineage.get(&seq).copied().unwrap_or((false, 0)));
        let produced_by_recover = world
            .node_ids
            .get(index)
            .is_some_and(|id| repair_nodes.contains(id.as_str()));
        let is_repair =
            parent.is_some_and(|(parent_repairable, _)| produced_by_recover || parent_repairable);
        let repair_failures_dispatched = parent
            .map_or(0, |(_, repair_failures)| repair_failures)
            .saturating_add(u8::from(is_repair && repairable));
        lineage.insert(node.node_seq, (repairable, repair_failures_dispatched));
        derived.push(RecoveryNode {
            status,
            repair_failures_dispatched,
        });
    }
    RecoveryView {
        nodes: derived,
        dispatches_used: u8::try_from(dispatches_used).unwrap_or(u8::MAX),
    }
}

/// The node a dispatch writes, with the counts its world derives for it once that
/// dispatch (`completed`, the fact as `settle` writes it) is completed. The counts only
/// make the stored node readable: nothing reads them back, the decision derives them
/// again from the facts and the lineage (`derive_recovery`), so they are what that
/// derivation gives for this node by construction. `world` already lists the node and
/// `nodes` are the nodes before it.
fn recorded_with_derived_counts(
    world: &ExplorationWorldV1,
    nodes: &[PersistentSearchNode],
    facts: &[ExplorationDispatchFact],
    completed: &ExplorationDispatchFact,
    mut node: PersistentSearchNode,
) -> PersistentSearchNode {
    let mut nodes_after = nodes.to_vec();
    nodes_after.push(node.clone());
    let facts_after: Vec<_> = facts
        .iter()
        .filter(|fact| fact.id != completed.id)
        .cloned()
        .chain(std::iter::once(completed.clone()))
        .collect();
    if let Some(derived) = derive_recovery(world, &nodes_after, &facts_after)
        .nodes
        .pop()
    {
        node.node.repair_failures_dispatched = derived.repair_failures_dispatched;
        if let (
            ObservedStatus::RepairableFailure {
                dispatched_repairs, ..
            },
            ObservedStatus::RepairableFailure {
                dispatched_repairs: derived_repairs,
                ..
            },
        ) = (&mut node.node.status, &derived.status)
        {
            *dispatched_repairs = *derived_repairs;
        }
    }
    node
}

/// The actions a world offers over its stored nodes: the roots whose branch has no
/// node yet, and the successors of the nodes that can have one.
///
/// A Deepen is the successor of a trusted observation (E09: a successor is chosen
/// only after a real per-node evaluation): its parent is `Valid` and the E03 gate
/// verified the evidence behind it. A record written before the gate existed, a
/// fixture and a refused report are none of those, exactly as they are no final
/// candidate (`final_candidate_request`).
///
/// A Deepen is also offered once. Its `action_seq`, and so its dispatch id, is fixed
/// by the world and the parent, so a second selection would meet the spent dispatch
/// id and conflict before anything is paid, and the decision being deterministic the
/// world could neither advance nor stop (§7.1.1). It is spent when a node names its
/// parent as the search parent, which `run_next` writes in the commit that consumes
/// the dispatch. It is not spent when the dispatch is merely claimed: a claimed
/// Deepen has to stay legal so that it resumes (`run_next` looks the selected action
/// up again, and checks the legal digest the claim recorded once the step is paid).
///
/// A Recover is the successor of a repairable failure (plan §7.2.1), offered only
/// while all of these hold, over the recovery state derived from the facts
/// (`derive_recovery`), never over the counters the node is stored with:
///
/// * the failure is of a kind that can be repaired (an environment, resource, safety
///   or unknown failure is a hard failure to the decision and is offered none);
/// * its environment was reset;
/// * its episode has repairs left: the completed `Recover` dispatches on the failures
///   of that episode are below the cap (plan §7.1, the administrator's hard limit);
/// * its own repair failures are below `MAX_REPAIR`, so that a repair that fails
///   again in a repairable way leaves a node the prefix check accepts (the failure of
///   a repair that kept the name of its episode is closed by the episode's count, and
///   one that renamed it, which would otherwise reset the chance, by this).
///
/// A Recover is also offered once: its `action_seq`, and so its dispatch id, is fixed
/// by the world and the failed node, so a second selection would meet the spent
/// dispatch id. It is spent when its dispatch is completed, not when it is merely
/// claimed: a claimed Recover has to stay legal so that it resumes, like a Deepen.
fn derive_legal_actions(
    world: &ExplorationWorldV1,
    nodes: &[PersistentSearchNode],
    facts: &[ExplorationDispatchFact],
) -> Result<LegalActionsV1> {
    let readiness = vec![true; nodes.len()];
    derive_legal_actions_with_readiness(world, nodes, facts, &readiness)
}

fn derive_legal_actions_with_readiness(
    world: &ExplorationWorldV1,
    nodes: &[PersistentSearchNode],
    facts: &[ExplorationDispatchFact],
    repair_readiness: &[bool],
) -> Result<LegalActionsV1> {
    let existing_branches: BTreeSet<_> = nodes.iter().map(|node| node.node.branch_seq).collect();
    // A `Valid` node is only ever the search parent of its Deepen: a Recover starts
    // from a repairable failure.
    let expanded_parents: BTreeSet<_> = nodes
        .iter()
        .filter_map(|node| node.node.search_parent_seq)
        .collect();
    let recovery = derive_recovery_with_readiness(world, nodes, facts, repair_readiness);
    let mut actions = Vec::new();
    for root in &world.root_opportunities {
        if !existing_branches.contains(&root.branch_seq) {
            actions.push(LegalActionV1 {
                action_id: format!("root-{}", root.root_slot),
                action_seq: root.action_seq,
                branch_seq: root.branch_seq,
                target_depth: 1,
                kind: ActionKindV1::Widen {
                    root_slot: root.root_slot,
                },
                estimated_cost_upper_micros: Some(root.estimated_cost_upper_micros),
            });
        }
    }
    let next_seq_base = 1_000_000u32;
    for (node, derived) in nodes.iter().zip(&recovery.nodes) {
        if node.node.depth < world.caps.max_depth
            && matches!(node.node.status, ObservedStatus::Valid { .. })
            && node.evidence == ExplorationEvidenceV1::Trusted
            && !expanded_parents.contains(&node.node.node_seq)
        {
            actions.push(LegalActionV1 {
                action_id: format!("deepen-{}", node.node.node_seq),
                action_seq: next_seq_base + node.node.node_seq * 2,
                branch_seq: node.node.branch_seq,
                target_depth: node.node.depth + 1,
                kind: ActionKindV1::Deepen {
                    parent_node_seq: node.node.node_seq,
                },
                estimated_cost_upper_micros: Some(world.successor_cost_upper_micros),
            });
        }
        if let ObservedStatus::RepairableFailure {
            episode_id,
            environment_reset: true,
            dispatched_repairs,
            ..
        } = &derived.status
            && *dispatched_repairs < world.caps.max_repair_dispatches_per_episode
            && derived.repair_failures_dispatched < MAX_REPAIR
        {
            actions.push(LegalActionV1 {
                action_id: format!("recover-{}", node.node.node_seq),
                action_seq: next_seq_base + node.node.node_seq * 2 + 1,
                branch_seq: node.node.branch_seq,
                target_depth: node.node.depth + 1,
                kind: ActionKindV1::Recover {
                    failed_node_seq: node.node.node_seq,
                    episode_id: episode_id.clone(),
                },
                estimated_cost_upper_micros: Some(world.successor_cost_upper_micros),
            });
        }
    }
    Ok(LegalActionsV1 {
        schema_version: "rsia.legal_actions.v1".into(),
        actions,
    })
}

fn expected_parent_binding<'a>(
    world: &'a ExplorationWorldV1,
    nodes: &'a [PersistentSearchNode],
    action: &LegalActionV1,
) -> Result<(&'a str, &'a str)> {
    match &action.kind {
        ActionKindV1::Widen { .. } => Ok((
            world.parent_skill_digest.as_str(),
            world.parent_bundle_digest.as_str(),
        )),
        ActionKindV1::Deepen { parent_node_seq } => {
            let parent = nodes
                .iter()
                .find(|node| node.node.node_seq == *parent_node_seq)
                .ok_or(Error::NotFound)?;
            Ok((
                parent.candidate_skill_digest.as_deref().ok_or_else(|| {
                    Error::Invalid("deepening parent lacks candidate skill".into())
                })?,
                parent.candidate_bundle_digest.as_deref().ok_or_else(|| {
                    Error::Invalid("deepening parent lacks candidate bundle".into())
                })?,
            ))
        }
        ActionKindV1::Recover {
            failed_node_seq, ..
        } => {
            let mut current = nodes
                .iter()
                .find(|node| node.node.node_seq == *failed_node_seq)
                .ok_or(Error::NotFound)?;
            loop {
                if let (Some(skill), Some(bundle)) = (
                    current.candidate_skill_digest.as_deref(),
                    current.candidate_bundle_digest.as_deref(),
                ) {
                    break Ok((skill, bundle));
                }
                let Some(parent_seq) = current.node.search_parent_seq else {
                    break Ok((
                        world.parent_skill_digest.as_str(),
                        world.parent_bundle_digest.as_str(),
                    ));
                };
                current = nodes
                    .iter()
                    .find(|node| node.node.node_seq == parent_seq)
                    .ok_or(Error::NotFound)?;
            }
        }
    }
}

fn validate_optimization_request_binding(
    world: &ExplorationWorldV1,
    nodes: &[PersistentSearchNode],
    action: &LegalActionV1,
    request: &OptimizationStepRequest<'_>,
) -> Result<()> {
    let (expected_skill, expected_bundle) = expected_parent_binding(world, nodes, action)?;
    let actual_parent_skill = skill_snapshot_digest(request.parent_skill)?;
    if request.model_context.episode_id != world.id
        || request.model_context.step != world.decision_round.saturating_add(1)
        || request.model_context.parent_skill_digest != expected_skill
        || actual_parent_skill != expected_skill
        || request.model_context.bundle_digest != expected_bundle
        || request.model_context.namespace != request.development_request.namespace
        || request.development_request.parent_bundle_digest != expected_bundle
        || request.development_request.episode_id != world.id
        || request.development_request.step != world.decision_round.saturating_add(1)
        || request.development_request.attempt != request.model_context.attempt
        || request.development_request.environment_digest != world.environment_digest
        || request.development_request.grader_digest != world.grader_digest
        || request.development_request.rules_digest != world.rules_digest
        || request.development_request.tools_digest != world.tools_digest
        || request.model_context.model_digest != world.model_digest
        || request.model_context.tools_digest != world.tools_digest
        || request.model_context.rules_digest != world.rules_digest
        || request.model_context.revoke_watermark != world.source_watermark
        || request.development_request.revoke_watermark != world.source_watermark
    {
        return Err(Error::Conflict(
            "optimization request does not bind the selected exploration parent/context".into(),
        ));
    }
    let dependency_ids: BTreeSet<_> = world
        .dependencies
        .iter()
        .map(|dependency| dependency.id.as_str())
        .collect();
    if request
        .source_selection
        .run_ids
        .iter()
        .any(|source| !dependency_ids.contains(source.as_str()))
    {
        return Err(Error::Conflict(
            "optimization source selection is outside the world dependency closure".into(),
        ));
    }
    Ok(())
}

fn update_waits(
    world: &mut ExplorationWorldV1,
    selected_action_seq: u32,
    available_action_seqs: &[u32],
) {
    world
        .waits
        .retain(|wait| available_action_seqs.contains(&wait.action_seq));
    for action_seq in available_action_seqs {
        if *action_seq == selected_action_seq {
            continue;
        }
        if let Some(wait) = world
            .waits
            .iter_mut()
            .find(|wait| wait.action_seq == *action_seq)
        {
            wait.waited_rounds = wait.waited_rounds.saturating_add(1);
        } else {
            world.waits.push(OpportunityWait {
                action_seq: *action_seq,
                waited_rounds: 1,
            });
        }
    }
    world.waits.sort_by_key(|wait| wait.action_seq);
}

pub(crate) async fn check_world_live(
    session: &mut Session,
    context: &Context,
    world: &ExplorationWorldV1,
) -> Result<()> {
    let watermark = session
        .watermark(context)
        .await?
        .and_then(|value| u64::try_from(value.0).ok())
        .ok_or_else(|| Error::Conflict("missing exploration source watermark".into()))?;
    if watermark != world.source_watermark {
        return Err(Error::Conflict(
            "exploration world source watermark changed".into(),
        ));
    }
    let source_ids = world
        .dependencies
        .iter()
        .map(|dependency| dependency.id.clone())
        .collect::<Vec<_>>();
    validate_stored_sources(session, context, &source_ids, world.source_watermark).await
}

/// Read-side view for the management `status` of an `exploration.start` job:
/// reloads the world through its live source closure (watermark drift is
/// `Conflict`, a tombstoned dependency is `Forbidden`, a missing source fails
/// closed) and re-runs the pure decision. The stored world is never rewritten.
pub async fn verified_world_decision_view(
    ctx: &Context,
    store: &Store,
    world_id: &str,
) -> Result<WorldDecisionView> {
    ctx.require(&[Role::Admin])?;
    identifier(world_id)?;
    let coordinator = PersistentCoordinator::new(store.clone(), ctx.clone(), ctx.actor())?;
    let view = coordinator.decision_view(world_id).await?;
    if view.decision.world_id != world_id {
        return Err(Error::Conflict(
            "stored exploration world differs from its storage identity".into(),
        ));
    }
    Ok(view)
}

/// What the management `status` of an `exploration.start` job reads of a stored
/// world besides its decision: the world read through its live source closure,
/// the digests its registration froze, and whether it moved past its
/// registration. A derived, read-only view; nothing is written.
#[derive(Debug, Clone)]
pub struct WorldRegistrationView {
    /// The stored world. It validated, it carries the id it is stored under and
    /// its source closure is live.
    pub registered_world: ExplorationWorldV1,
    pub context_signature: String,
    /// Digest of the world's frozen `ElasticPolicyV1`.
    pub policy_digest: String,
    /// Digest of the world's frozen `ExplorationCapsV1`.
    pub caps_digest: String,
    /// Whether a dispatch was claimed, a node written or a decision round taken:
    /// the stored world has moved on and is no longer the registered one (its
    /// budget, nodes, waits and the live decision are what `run_next` made of
    /// them). A world that has not started is exactly what was registered.
    pub started: bool,
}

/// Read-side view for the management `status` of an `exploration.start` job.
/// Unlike [`verified_world_decision_view`] it does not re-run the decision on the
/// stored prefix: it returns what a dispatch never changes (the world's id,
/// context signature and the digests of its frozen policy and caps) and whether
/// the world started, so the caller decides which first decision the stored
/// result is compared with. The world is read through its live source closure
/// (watermark drift is `Conflict`, a tombstoned dependency is `Forbidden`, a
/// missing source fails closed) and the stored world is never rewritten.
pub async fn verified_world_registration_view(
    ctx: &Context,
    store: &Store,
    world_id: &str,
) -> Result<WorldRegistrationView> {
    ctx.require(&[Role::Admin])?;
    identifier(world_id)?;
    let coordinator = PersistentCoordinator::new(store.clone(), ctx.clone(), ctx.actor())?;
    let registered_world = coordinator.registered_world(world_id).await?;
    Ok(WorldRegistrationView {
        context_signature: registered_world.context_signature.clone(),
        policy_digest: registered_world.policy.digest()?,
        caps_digest: registered_world.caps.digest()?,
        started: world_started(&registered_world),
        registered_world,
    })
}

/// Read-side check for the management `status` of an `exploration.start` job
/// whose world started: the world stored under the id of `requested` (the world
/// in the job's private input), read through its live source closure, is still
/// the registration `requested` describes. It is the comparison registration
/// makes (`ensure_registered_as`): the fingerprint of the immutable registration
/// facts and the budget the world was registered with, exactly. A started world
/// has moved on, so its decision cannot be compared, but these two cannot move.
/// A mismatch, and dispatch facts that do not account for the world, are a
/// `Conflict`; nothing is written.
pub(crate) async fn ensure_world_registered_as(
    ctx: &Context,
    store: &Store,
    requested: &ExplorationWorldV1,
) -> Result<()> {
    ctx.require(&[Role::Admin])?;
    let mut session = store.session().await?;
    let stored: ExplorationWorldV1 =
        need_record(&mut session, ctx, WORLD_RECORD_KIND, &requested.id).await?;
    stored.validate()?;
    check_world_live(&mut session, ctx, &stored).await?;
    ensure_registered_as(&mut session, ctx, &stored, requested).await?;
    session.commit().await
}

/// Whether a stored world moved past its registration: a dispatch is claimed or a
/// node is written, or a decision round was taken. Until then the stored world is
/// what was registered.
fn world_started(world: &ExplorationWorldV1) -> bool {
    !(world.node_ids.is_empty() && world.dispatch_ids.is_empty() && world.decision_round == 0)
}

/// The first pure decision of `world` as it was registered: the decision over an
/// empty prefix (plan §7.1), a function of the world's registration alone. After a
/// dispatch it is not the live decision (the prefix, the budget and the waits
/// moved), so a consumer that has to report or re-verify the first decision takes
/// it from the world as it was requested.
pub(crate) fn first_decision(world: &ExplorationWorldV1) -> Result<CoordinatorDecision> {
    world.validate()?;
    pure_decision(world, &[], &[])
}

/// The cost the world's immutable registration facts give `action`, as
/// `derive_legal_actions` derives it, or `None` when `action` is not one the world
/// could have derived.
///
/// A root action (`Widen`) is the one the world derives from the root opportunity
/// whose `action_seq` it carries, whole (id, branch, depth, kind and cost): its
/// cost is that root opportunity's. A `Deepen` or a `Recover` costs the world's
/// successor cost. The successors are numbered after the root opportunities, so a
/// successor never carries a root opportunity's `action_seq`, and a root action
/// always does: an action of one kind that is numbered like the other is none the
/// world derived.
///
/// It reads only what the registration fingerprint covers (the root opportunities
/// and the successor cost), so it is the registration's cost whenever the stored
/// world has the registration's fingerprint.
fn registered_action_cost(
    world: &ExplorationWorldV1,
    action: &LegalActionV1,
) -> Result<Option<u64>> {
    match &action.kind {
        ActionKindV1::Widen { .. } => {
            // With no node there is no branch yet: this derives the Widen of every root.
            let roots = derive_legal_actions(world, &[], &[])?;
            let Some(root) = roots
                .actions
                .iter()
                .find(|root| root.action_seq == action.action_seq)
            else {
                return Ok(None);
            };
            if fingerprint(root)? != fingerprint(action)? {
                return Ok(None);
            }
            Ok(root.estimated_cost_upper_micros)
        }
        ActionKindV1::Deepen { .. } | ActionKindV1::Recover { .. } => {
            if world
                .root_opportunities
                .iter()
                .any(|root| root.action_seq == action.action_seq)
            {
                return Ok(None);
            }
            Ok(Some(world.successor_cost_upper_micros))
        }
    }
}

/// Whether `node` is the node the dispatch of `action` derives: it has the search
/// parent, the depth and the branch `derive_legal_actions` gives that action
/// (`node_placement`), and a node with a search parent has one that is a node of the
/// world, older than it, on its branch and one level up. A root dispatch has no
/// parent and depth 1 on the branch of its root; a `Deepen` is the child of the node
/// it deepens.
fn node_follows_action(
    nodes: &[PersistentSearchNode],
    node: &PersistentSearchNode,
    action: &LegalActionV1,
) -> bool {
    let (search_parent_seq, branch_seq, depth) = node_placement(action);
    if node.node.search_parent_seq != search_parent_seq
        || node.node.branch_seq != branch_seq
        || node.node.depth != depth
    {
        return false;
    }
    let Some(parent_seq) = search_parent_seq else {
        return true;
    };
    nodes
        .iter()
        .find(|parent| parent.node.node_seq == parent_seq)
        .is_some_and(|parent| {
            parent.node.node_seq < node.node.node_seq
                && parent.node.branch_seq == node.node.branch_seq
                && parent.node.depth.checked_add(1) == Some(node.node.depth)
        })
}

/// The budget a stored world was registered with, rebuilt from the facts
/// `run_next` left behind: `(remaining_root_micros,
/// remaining_recovery_dispatches)`.
///
/// `run_next` spends the two counters in the one commit that completes a dispatch
/// (its node is written and its fact leaves `Claimed`): the cost the dispatched
/// decision announced, and one recovery dispatch when the selected action is a
/// `Recover`. Nothing else moves them. The registered value is therefore the
/// stored one plus exactly what the world's completed dispatch facts say was
/// spent; a claimed dispatch has spent nothing yet, and for a world nothing was
/// dispatched in it is the stored value itself.
///
/// The facts have to account for the world: each is listed once, belongs to this
/// world, names the one action its decision dispatched and selected, and a
/// completed one names a node the world lists, with as many completed facts as
/// nodes. Anything else leaves no way to tell a spend from a counter someone
/// lowered, so the registered budget is not rebuilt (`Conflict`), never guessed.
///
/// What a fact spent is not taken on its word. The cost of an action is fixed by
/// the world's registration (`registered_action_cost`), so every fact, a claimed
/// one included, has to record that cost, in its decision and in its selected
/// action; and it is that cost which is added back. A fact whose cost was edited
/// together with the counter that paid for it would otherwise balance the books
/// and raise what the world may still spend. The world's immutable facts are the
/// ones the registration fingerprint covers; the caller has compared that
/// fingerprint first (`ensure_registered_as`).
///
/// Nor is a completed fact taken on its word about the node it produced. The cost
/// is bound to the action the fact records, so the action is bound to the node:
/// the node sits where that action derives it (`node_follows_action`). A root
/// dispatch rewritten into a `Deepen`, with the counters that would pay for it,
/// would otherwise balance the books too.
///
/// Nor is a completed `Recover` taken on its word about its target: the node it
/// repairs is a repairable failure of a kind that can be repaired, as the replay
/// requires (it refuses a `Recover` of anything else). A root dispatch rewritten into
/// the `Recover` of a hard failure, with the counters that would pay for it, balanced
/// the books as well. The node is read where the world lists it (`find_recover_target`),
/// so a `Recover` whose target is not there is refused too.
///
/// This function states the spending rule of `run_next` (`settle`) from the reading
/// side: a change to when or by how much a dispatch spends, or to where its node is
/// placed, or to what a `Recover` may repair, has to change it with it
/// (`tests/exploration_start_after_dispatch_v42.rs`, `tests/exploration_postpaid_v42.rs`
/// and `tests/exploration_recovery_counting_v42.rs` pin these).
async fn registered_budget(
    session: &mut Session,
    ctx: &Context,
    world: &ExplorationWorldV1,
) -> Result<(u64, u8)> {
    let unaccounted = || {
        Error::Conflict(
            "the dispatch facts of the exploration world do not account for its budget".into(),
        )
    };
    let mut root_micros = world.remaining_root_micros;
    let mut recovery_dispatches = u32::from(world.remaining_recovery_dispatches);
    let mut listed = BTreeSet::new();
    let mut completed_nodes = BTreeSet::new();
    // The nodes the world lists, in its order, to hold each completed fact to its node.
    let mut nodes = Vec::with_capacity(world.node_ids.len());
    for node_id in &world.node_ids {
        nodes.push(
            get_record::<PersistentSearchNode>(session, ctx, NODE_RECORD_KIND, node_id)
                .await?
                .ok_or_else(unaccounted)?,
        );
    }
    for dispatch_id in &world.dispatch_ids {
        if !listed.insert(dispatch_id.as_str()) {
            return Err(unaccounted());
        }
        let fact = get_dispatch_fact(session, ctx, dispatch_id)
            .await?
            .ok_or_else(unaccounted)?;
        let BatchActionV1::Dispatch {
            action_ids,
            action_seqs,
            estimated_cost_upper_micros,
            ..
        } = &fact.decision.action
        else {
            return Err(unaccounted());
        };
        if fact.id != *dispatch_id
            || fact.world_id != world.id
            || fact.decision.world_id != world.id
            || fact.context_signature != world.context_signature
            || action_ids.len() != 1
            || action_seqs.len() != 1
            || action_ids[0] != fact.action_id
            || action_seqs[0] != fact.action_seq
            || fact.selected_action.action_id != fact.action_id
            || fact.selected_action.action_seq != fact.action_seq
        {
            return Err(unaccounted());
        }
        // The cost the fact records is the world's own cost of that action, in the
        // decision and in the selected action alike.
        let Some(cost) = registered_action_cost(world, &fact.selected_action)? else {
            return Err(unaccounted());
        };
        if *estimated_cost_upper_micros != cost
            || fact.selected_action.estimated_cost_upper_micros != Some(cost)
        {
            return Err(unaccounted());
        }
        // Every state is named, so a state added later has to be decided here:
        // whether it spent the dispatch's budget is the whole question.
        match fact.state {
            // Claimed and not completed: its node is not written, nothing spent.
            ExplorationDispatchState::Claimed => {
                if fact.node_id.is_some() {
                    return Err(unaccounted());
                }
            }
            ExplorationDispatchState::Observed | ExplorationDispatchState::Uncertain => {
                let Some(node_id) = fact.node_id.as_deref() else {
                    return Err(unaccounted());
                };
                if !world.node_ids.iter().any(|listed| listed == node_id)
                    || !completed_nodes.insert(node_id.to_owned())
                {
                    return Err(unaccounted());
                }
                let node = world
                    .node_ids
                    .iter()
                    .position(|listed| listed == node_id)
                    .and_then(|index| nodes.get(index));
                if !node
                    .is_some_and(|node| node_follows_action(&nodes, node, &fact.selected_action))
                {
                    return Err(unaccounted());
                }
                root_micros = root_micros.checked_add(cost).ok_or_else(unaccounted)?;
                if let ActionKindV1::Recover {
                    failed_node_seq, ..
                } = &fact.selected_action.kind
                {
                    let repairs_a_failure = find_recover_target(world, &nodes, *failed_node_seq)
                        .and_then(|(index, _)| nodes.get(index))
                        .is_some_and(|target| is_repairable_failure(&target.node.status));
                    if !repairs_a_failure {
                        return Err(unaccounted());
                    }
                    recovery_dispatches += 1;
                }
            }
        }
    }
    if completed_nodes.len() != world.node_ids.len() {
        return Err(unaccounted());
    }
    Ok((
        root_micros,
        u8::try_from(recovery_dispatches).map_err(|_| unaccounted())?,
    ))
}

/// The comparison registration and the management `status` of a started world
/// share, read-only: `stored` is still the registration `requested` describes.
/// It has the same id and the same registration fingerprint, and the budget it
/// was registered with, rebuilt from its dispatch facts (`registered_budget`),
/// is the one `requested` declares. Anything else is a `Conflict` with a fixed
/// message, and so are facts that do not account for the world.
pub(crate) async fn ensure_registered_as(
    session: &mut Session,
    ctx: &Context,
    stored: &ExplorationWorldV1,
    requested: &ExplorationWorldV1,
) -> Result<()> {
    if stored.id != requested.id
        || stored.registration_fingerprint()? != requested.registration_fingerprint()?
    {
        return Err(Error::Conflict(
            "exploration world already exists with a different registration".into(),
        ));
    }
    if registered_budget(session, ctx, stored).await?
        != (
            requested.remaining_root_micros,
            requested.remaining_recovery_dispatches,
        )
    {
        return Err(Error::Conflict(
            "exploration world already exists with a different registered budget".into(),
        ));
    }
    Ok(())
}

/// Storage id of a persisted exploration world envelope.
pub fn exploration_world_storage_id(world_id: &str) -> Result<String> {
    storage_id(WORLD_RECORD_KIND, world_id)
}

impl PersistentCoordinator {
    /// Reads one registered world through its live source closure. The stored
    /// world must validate and carry the id it is stored under, and its source
    /// closure must still be live: watermark drift is `Conflict`, a tombstoned
    /// source is `Forbidden`, a missing source fails closed, and a redacted
    /// world is named by the read (`Conflict`). Read-only: nothing is written
    /// and no model is reached. It is the read half the MetaTrial gate
    /// (`meta.rs`) builds on.
    pub(crate) async fn registered_world(&self, id: &str) -> Result<ExplorationWorldV1> {
        identifier(id)?;
        let mut session = self.store.session().await?;
        let world: ExplorationWorldV1 =
            need_record(&mut session, &self.context, WORLD_RECORD_KIND, id).await?;
        world.validate()?;
        if world.id != id {
            return Err(Error::Conflict(
                "stored exploration world differs from its storage identity".into(),
            ));
        }
        check_world_live(&mut session, &self.context, &world).await?;
        session.commit().await?;
        Ok(world)
    }
}

pub(crate) fn storage_id(record_kind: &str, id: &str) -> Result<String> {
    identifier(record_kind)?;
    identifier(id)?;
    Ok(format!("e09-{}", fingerprint(&(record_kind, id))?))
}

pub(crate) fn validate_content_envelope(id: &str, body: &serde_json::Value) -> Result<()> {
    if !body.is_object()
        || !body
            .get("payload")
            .is_some_and(serde_json::Value::is_object)
    {
        return Err(Error::Conflict(
            "typed content envelope and payload must be JSON objects".into(),
        ));
    }
    let e: ArtifactEnvelope<serde_json::Value> =
        serde_json::from_value(body.clone()).map_err(|_| Error::Forbidden)?;
    if e.schema_version != ENVELOPE_SCHEMA || e.id != id {
        return Err(Error::Forbidden);
    }
    let payload_id = match e.record_kind.as_str() {
        WORLD_RECORD_KIND => {
            let v: ExplorationWorldV1 =
                serde_json::from_value(e.payload).map_err(|_| Error::Forbidden)?;
            v.validate()?;
            v.id
        }
        NODE_RECORD_KIND => {
            let v: PersistentSearchNode =
                serde_json::from_value(e.payload).map_err(|_| Error::Forbidden)?;
            if v.schema_version != "rsia.exploration_node.v1" {
                return Err(Error::Forbidden);
            }
            node_id_for(&v.world_id, v.node.node_seq)
        }
        DISPATCH_RECORD_KIND => {
            let v: ExplorationDispatchFact =
                serde_json::from_value(e.payload).map_err(|_| Error::Forbidden)?;
            if v.schema_version != DISPATCH_SCHEMA {
                return Err(Error::Conflict("unsupported dispatch version".into()));
            }
            v.id
        }
        HISTORY_RECORD_KIND => {
            let v: OptimizationHistoryEntry =
                serde_json::from_value(e.payload).map_err(|_| Error::Forbidden)?;
            if v.data_use != DataUse::Development {
                return Err(Error::Forbidden);
            }
            v.entry_id
        }
        _ => {
            return Err(Error::Conflict(
                "unsupported exploration envelope kind".into(),
            ));
        }
    };
    if storage_id(&e.record_kind, &payload_id)? != id {
        return Err(Error::Conflict("exploration content alias".into()));
    }
    Ok(())
}

/// Reads the stored body of one exploration record as an envelope.
///
/// After a source revocation the cleanup replaces the body with an
/// `rsia.redacted.v1` tombstone, which is not an envelope. That is the expected
/// state of a revoked world, not corruption, so the read names it: a `Conflict`
/// carrying the record kind and id, the verdict E03's development artifacts give
/// the same state (`development.rs`, `get_record`), instead of a decode failure
/// that would surface as `Internal`. The body is inspected before it is decoded,
/// so the expected state does not raise the storage layer's "database operation
/// failed" error log either. Any other body that does not decode is corruption
/// and stays `Internal`.
async fn read_envelope<T: DeserializeOwned>(
    session: &mut Session,
    ctx: &Context,
    record_kind: &str,
    id: &str,
    storage_id: &str,
) -> Result<Option<ArtifactEnvelope<T>>> {
    let Some(body) = session
        .get::<serde_json::Value>(ctx, "artifact", storage_id)
        .await?
    else {
        return Ok(None);
    };
    if body
        .get("schema_version")
        .and_then(serde_json::Value::as_str)
        == Some(REDACTED_SCHEMA)
    {
        return Err(Error::Conflict(format!(
            "exploration record {record_kind} {id} was redacted because its source was revoked"
        )));
    }
    match serde_json::from_value(body) {
        Ok(envelope) => Ok(Some(envelope)),
        Err(error) => {
            tracing::error!(%error, record_kind, id, "stored exploration record does not decode");
            Err(Error::Internal)
        }
    }
}

pub(crate) async fn get_record<T: DeserializeOwned>(
    session: &mut Session,
    ctx: &Context,
    record_kind: &str,
    id: &str,
) -> Result<Option<T>> {
    let storage_id = storage_id(record_kind, id)?;
    let envelope = read_envelope::<T>(session, ctx, record_kind, id, &storage_id).await?;
    match envelope {
        Some(envelope)
            if envelope.schema_version == ENVELOPE_SCHEMA
                && envelope.id == storage_id
                && envelope.record_kind == record_kind =>
        {
            Ok(Some(envelope.payload))
        }
        Some(_) => Err(Error::Conflict(
            "exploration artifact envelope mismatch".into(),
        )),
        None => Ok(None),
    }
}

pub(crate) async fn need_record<T: DeserializeOwned>(
    session: &mut Session,
    ctx: &Context,
    record_kind: &str,
    id: &str,
) -> Result<T> {
    get_record(session, ctx, record_kind, id)
        .await?
        .ok_or(Error::NotFound)
}

/// Reads a dispatch fact. The envelope is checked like every other record, but
/// the payload is inspected as JSON first so a pre-E14 (v1) fact is refused by
/// name instead of failing as an opaque shape error: v1 carries no policy or
/// caps digest and is never reinterpreted as v2.
async fn get_dispatch_fact(
    session: &mut Session,
    ctx: &Context,
    id: &str,
) -> Result<Option<ExplorationDispatchFact>> {
    let storage_id = storage_id(DISPATCH_RECORD_KIND, id)?;
    let envelope =
        read_envelope::<serde_json::Value>(session, ctx, DISPATCH_RECORD_KIND, id, &storage_id)
            .await?;
    match envelope {
        Some(envelope)
            if envelope.schema_version == ENVELOPE_SCHEMA
                && envelope.id == storage_id
                && envelope.record_kind == DISPATCH_RECORD_KIND =>
        {
            decode_dispatch_fact(envelope.payload).map(Some)
        }
        Some(_) => Err(Error::Conflict(
            "exploration artifact envelope mismatch".into(),
        )),
        None => Ok(None),
    }
}

fn decode_dispatch_fact(payload: serde_json::Value) -> Result<ExplorationDispatchFact> {
    match payload
        .get("schema_version")
        .and_then(serde_json::Value::as_str)
    {
        Some(DISPATCH_SCHEMA_V1) => {
            return Err(Error::Conflict(
                "pre-E14 dispatch fact without policy digest".into(),
            ));
        }
        Some(DISPATCH_SCHEMA) => {}
        _ => {
            return Err(Error::Conflict(
                "unsupported exploration dispatch fact schema".into(),
            ));
        }
    }
    serde_json::from_value(payload).map_err(|_| Error::Internal)
}

async fn need_dispatch_fact(
    session: &mut Session,
    ctx: &Context,
    id: &str,
) -> Result<ExplorationDispatchFact> {
    get_dispatch_fact(session, ctx, id)
        .await?
        .ok_or(Error::NotFound)
}

pub(crate) async fn put_record<T: Serialize>(
    session: &mut Session,
    ctx: &Context,
    record_kind: &str,
    id: &str,
    owner: &str,
    payload: &T,
) -> Result<()> {
    let storage_id = storage_id(record_kind, id)?;
    session
        .put(
            ctx,
            "artifact",
            &storage_id,
            owner,
            &ArtifactEnvelope {
                schema_version: ENVELOPE_SCHEMA.into(),
                id: storage_id.clone(),
                record_kind: record_kind.into(),
                payload,
            },
        )
        .await
}

/// Ties one exploration record to the world that owns it with the dependency
/// edge `record -> world` (both are `artifact` objects, addressed by their
/// storage ids). Revocation cleanup follows `dependents`, so this is the edge
/// that carries a revoked run from the world to the record. `put_edge` is an
/// `INSERT OR IGNORE`: repeating the call never adds a second edge.
///
/// Callers write it in the session that first writes the record. A record
/// written before this edge existed has none, and nothing back-fills it.
async fn put_world_edge(
    session: &mut Session,
    ctx: &Context,
    record_kind: &str,
    record_id: &str,
    world_id: &str,
) -> Result<()> {
    session
        .put_edge(
            ctx,
            "artifact",
            &storage_id(record_kind, record_id)?,
            "artifact",
            &storage_id(WORLD_RECORD_KIND, world_id)?,
        )
        .await
}

/// The only engine constructor reloads the actual registration in its caller's
/// Session. There is no public-field or Deserialize constructor and no role cast.
pub(crate) struct CapturedReplayRegistration {
    material: evo_storage::replay::ValidatedReplayRootSource,
    s0: CapturedReplayS0,
}
struct CapturedReplayS0 {
    approved_parent_digest: String,
    world_context_signature: String,
    model_digest: String,
    tools_digest: String,
    scorer_digest: String,
    initial_baseline_quality_micros: u32,
    source_watermark: u64,
}
impl CapturedReplayRegistration {
    pub(crate) fn source(&self) -> &evo_core::replay::ReplayRootSourceV1 {
        self.material.source()
    }
    pub(crate) fn registration_image_utf8(&self) -> &[u8] {
        self.material.registration_image_utf8()
    }
    pub(crate) fn validate_replay_v3_s0(
        &self,
        manifest: &evo_core::replay::ReplayWorldManifestV3,
    ) -> Result<()> {
        if manifest.approved_parent_digest != self.s0.approved_parent_digest
            || manifest.world_context_signature != self.s0.world_context_signature
            || manifest.model_digest != self.s0.model_digest
            || manifest.tools_digest != self.s0.tools_digest
            || manifest.scorer_digest != self.s0.scorer_digest
            || manifest.initial_baseline_quality_micros != self.s0.initial_baseline_quality_micros
            || manifest.revoke_watermark != self.s0.source_watermark
        {
            return Err(Error::Conflict("replay_root_source_unproven".into()));
        }
        Ok(())
    }
}
pub(crate) async fn capture_replay_registration_in_session(
    session: &mut Session,
    ctx: &Context,
    exploration_world_id: &str,
) -> Result<CapturedReplayRegistration> {
    ctx.require(&[Role::Admin])?;
    identifier(exploration_world_id)?;
    // The bridge first strict-parses all physical source rows, private originals
    // and job identities through storage, then uses the real old typed decoder.
    // Both operations share this supplied Session, with no intervening write.
    let (material, requested_worlds) =
        crate::dispatch::management_replay_registration_images_in_session(
            session,
            ctx,
            exploration_world_id,
        )
        .await?;
    let world: ExplorationWorldV1 =
        need_record(session, ctx, WORLD_RECORD_KIND, exploration_world_id).await?;
    world.validate()?;
    if world.id != exploration_world_id {
        return Err(Error::Conflict("replay_root_source_unproven".into()));
    }
    check_world_live(session, ctx, &world).await?;
    // This uses the real private ParsedRequest decoder and original idempotent
    // registration/budget comparison, not a public caller-supplied requested world.
    for requested in requested_worlds {
        ensure_new_world_shape(&requested)?;
        ensure_registered_as(session, ctx, &world, &requested).await?;
    }
    if material.source().registration_digest != world.registration_fingerprint()? {
        return Err(Error::Conflict("replay_root_source_unproven".into()));
    }
    let s0 = CapturedReplayS0 {
        approved_parent_digest: world.approved_parent_digest,
        world_context_signature: world.context_signature,
        model_digest: world.model_digest,
        tools_digest: world.tools_digest,
        scorer_digest: world.grader_digest,
        initial_baseline_quality_micros: world.initial_baseline_quality_micros,
        source_watermark: world.source_watermark,
    };
    Ok(CapturedReplayRegistration { material, s0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use evo_core::strategy::ExplorationPolicy;

    fn prefix() -> PrefixView {
        PrefixView {
            search_parent: "s1".into(),
            approved_parent: "a1".into(),
            depth: 1,
        }
    }

    #[test]
    fn w_greater_than_one_rejected() {
        let p = ExplorationPolicy {
            w: 2,
            ..Default::default()
        };
        assert!(Coordinator::new(p).is_err());
    }

    #[test]
    fn must_eval_before_decide_and_cannot_publish_mid_search() {
        let mut c = Coordinator::new(ExplorationPolicy::default()).unwrap();
        c.generate("n1".into(), prefix()).unwrap();
        assert!(c.decide("n1").is_err());
        c.execute_dev("n1").unwrap();
        c.observe("n1").unwrap();
        c.decide("n1").unwrap();
        assert!(c.publish("n1").is_err());
    }

    #[test]
    fn legacy_search_parent_is_not_approved_parent() {
        let p = PrefixView {
            search_parent: "same".into(),
            approved_parent: "same".into(),
            depth: 1,
        };
        let mut c = Coordinator::new(ExplorationPolicy::default()).unwrap();
        assert!(c.generate("n1".into(), p).is_err());
    }

    // ----- AG-033: the observation gate and the evidence label -----

    fn verdicts() -> [CandidateVerdict; 4] {
        [
            CandidateVerdict::Trusted {
                quality_micros: 750_000,
            },
            CandidateVerdict::FixtureDeclared,
            CandidateVerdict::Rejected,
            CandidateVerdict::Unverified,
        ]
    }

    #[test]
    fn a_gate_error_rejects_the_evidence_or_leaves_it_unverified() {
        // The evidence itself was refused: missing, mismatching, forbidden or
        // malformed.
        for error in [
            Error::Forbidden,
            Error::Conflict("receipt differs".into()),
            Error::NotFound,
            Error::Invalid("not a report".into()),
        ] {
            assert_eq!(
                verdict_for_gate_error(&error),
                CandidateVerdict::Rejected,
                "{error:?}"
            );
        }
        // The gate could not answer: that is no verdict on the evidence.
        for error in [Error::Internal, Error::Budget, Error::Cancelled] {
            assert_eq!(
                verdict_for_gate_error(&error),
                CandidateVerdict::Unverified,
                "{error:?}"
            );
        }
    }

    #[test]
    fn only_a_verified_report_is_a_valid_node_and_every_refusal_is_terminal() {
        let [trusted, fixture, rejected, unverified] = verdicts().map(CandidateVerdict::observed);
        assert!(matches!(
            trusted.0,
            ObservedStatus::Valid {
                quality_micros: 750_000
            }
        ));
        assert_eq!(trusted.1, ExplorationEvidenceV1::Trusted);
        assert_eq!(trusted.2.code(), "candidate_observed");
        // A fixture and a refused report share the status the strategy already knows
        // and are told apart by the label and the fixed reason.
        assert!(matches!(fixture.0, ObservedStatus::HardFailure));
        assert_eq!(fixture.1, ExplorationEvidenceV1::FixtureDeclared);
        assert_eq!(fixture.2.code(), "fixture_evidence_not_accepted");
        assert!(matches!(rejected.0, ObservedStatus::HardFailure));
        assert_eq!(rejected.1, ExplorationEvidenceV1::EvidenceRejected);
        assert_eq!(rejected.2.code(), "development_evidence_rejected");
        // An unanswered gate is the uncertain path: the dispatch ends uncertain, and
        // nothing claims the evidence was seen.
        assert!(matches!(unverified.0, ObservedStatus::UsageUncertain));
        assert_eq!(unverified.1, ExplorationEvidenceV1::NotObserved);
        assert_eq!(unverified.2.code(), "development_evidence_unverified");
        // Only the verdicts that saw the candidate keep naming it.
        assert_eq!(
            verdicts().map(CandidateVerdict::keeps_candidate),
            [true, true, true, false]
        );
    }

    #[test]
    fn the_node_quality_is_the_mean_over_the_manifest_clamped_to_the_score_range() {
        assert_eq!(mean_quality_micros(0, 0), 0);
        assert_eq!(mean_quality_micros(900_000, 1), 900_000);
        assert_eq!(mean_quality_micros(1_000_000, 2), 500_000);
        assert_eq!(mean_quality_micros(1_000_001, 2), 500_000);
        assert_eq!(mean_quality_micros(2_000_000, 2), 1_000_000);
        assert_eq!(mean_quality_micros(5_000_000, 2), 1_000_000);
        assert_eq!(mean_quality_micros(u64::MAX, 1), 1_000_000);
    }

    #[test]
    fn evidence_labels_keep_their_wire_names_and_default_to_not_observed() {
        assert_eq!(
            ExplorationEvidenceV1::default(),
            ExplorationEvidenceV1::NotObserved
        );
        for (label, name) in [
            (ExplorationEvidenceV1::Trusted, "trusted"),
            (ExplorationEvidenceV1::FixtureDeclared, "fixture_declared"),
            (ExplorationEvidenceV1::EvidenceRejected, "evidence_rejected"),
            (ExplorationEvidenceV1::NotObserved, "not_observed"),
        ] {
            assert_eq!(label.as_str(), name);
            assert_eq!(serde_json::to_value(label).unwrap(), name);
            assert_eq!(
                serde_json::from_value::<ExplorationEvidenceV1>(serde_json::json!(name)).unwrap(),
                label
            );
        }
        assert!(
            serde_json::from_value::<ExplorationEvidenceV1>(serde_json::json!("verified")).is_err()
        );
    }

    fn sample_node() -> PersistentSearchNode {
        PersistentSearchNode {
            schema_version: "rsia.exploration_node.v1".into(),
            world_id: "world-1".into(),
            node: PrefixNodeV2 {
                node_seq: 1,
                branch_seq: 1,
                search_parent_seq: None,
                approved_parent_digest: evo_core::hash(b"approved-parent"),
                depth: 1,
                status: ObservedStatus::HardFailure,
                best_valid_ancestor_micros: Some(500_000),
                recent_valid_gains_micros: vec![],
                repair_failures_dispatched: 0,
            },
            candidate_bundle_digest: Some(evo_core::hash(b"bundle")),
            candidate_skill_digest: Some(evo_core::hash(b"skill")),
            development_selection_digest: Some(evo_core::hash(b"selection")),
            intermediate_only: true,
            evidence: ExplorationEvidenceV1::FixtureDeclared,
            terminal_class: Some(StepTerminalClass::FixtureEvidenceNotAccepted),
            repair_provenance: None,
        }
    }

    fn sample_dispatch_fact() -> ExplorationDispatchFact {
        let action = LegalActionV1 {
            action_id: "root-1".into(),
            action_seq: 1,
            branch_seq: 1,
            target_depth: 1,
            kind: ActionKindV1::Widen { root_slot: 1 },
            estimated_cost_upper_micros: Some(10),
        };
        ExplorationDispatchFact {
            schema_version: DISPATCH_SCHEMA.into(),
            id: "dispatch-1".into(),
            world_id: "world-1".into(),
            action_id: "root-1".into(),
            action_seq: 1,
            request_digest: evo_core::hash(b"request"),
            idempotency_key: "request-1".into(),
            decision: CoordinatorDecision {
                world_id: "world-1".into(),
                prefix_digest: evo_core::hash(b"prefix"),
                legal_actions_digest: evo_core::hash(b"legal"),
                policy_digest: evo_core::hash(b"policy"),
                caps_digest: evo_core::hash(b"caps"),
                action: BatchActionV1::Dispatch {
                    action_ids: vec!["root-1".into()],
                    action_seqs: vec![1],
                    reason: "first_preregistered_root".into(),
                    estimated_cost_upper_micros: 10,
                },
            },
            selected_action: action,
            expected_parent_skill_digest: evo_core::hash(b"parent-skill"),
            expected_parent_bundle_digest: evo_core::hash(b"parent-bundle"),
            context_signature: evo_core::hash(b"context"),
            state: ExplorationDispatchState::Observed,
            node_id: Some("node-world-1-1".into()),
            outcome_reason: Some("fixture_evidence_not_accepted".into()),
            evidence: ExplorationEvidenceV1::FixtureDeclared,
            terminal_class: Some(StepTerminalClass::FixtureEvidenceNotAccepted),
            repair_provenance: None,
        }
    }

    #[test]
    fn a_node_and_a_dispatch_fact_stored_before_the_label_read_as_not_observed() {
        let mut node = serde_json::to_value(sample_node()).unwrap();
        assert_eq!(node["evidence"], "fixture_declared");
        node.as_object_mut().unwrap().remove("evidence");
        let node: PersistentSearchNode = serde_json::from_value(node).unwrap();
        assert_eq!(node.evidence, ExplorationEvidenceV1::NotObserved);

        let mut fact = serde_json::to_value(sample_dispatch_fact()).unwrap();
        assert_eq!(fact["evidence"], "fixture_declared");
        fact.as_object_mut().unwrap().remove("evidence");
        let fact = decode_dispatch_fact(fact).unwrap();
        assert_eq!(fact.evidence, ExplorationEvidenceV1::NotObserved);
        // The schema is the same v2: the label is an addition, not a new version.
        assert_eq!(fact.schema_version, DISPATCH_SCHEMA);

        // The shape stays strict: a label that is not one of the four, and a field
        // that is not part of the record, are still refused.
        let mut forged = serde_json::to_value(sample_node()).unwrap();
        forged["evidence"] = serde_json::json!("verified");
        assert!(serde_json::from_value::<PersistentSearchNode>(forged).is_err());
        let mut unknown = serde_json::to_value(sample_node()).unwrap();
        unknown["trusted"] = serde_json::json!(true);
        assert!(serde_json::from_value::<PersistentSearchNode>(unknown).is_err());
    }

    #[test]
    fn a_node_and_a_dispatch_fact_stored_before_the_classes_read_without_one() {
        // A node and a fact written by this version carry the class as a typed object.
        let mut node = serde_json::to_value(sample_node()).unwrap();
        assert_eq!(
            node["terminal_class"],
            serde_json::json!({"class": "fixture_evidence_not_accepted"})
        );
        // A node stored before the classes has no field: it reads as having no class,
        // and writes none back (so its bytes are what they always were).
        node.as_object_mut().unwrap().remove("terminal_class");
        let node: PersistentSearchNode = serde_json::from_value(node).unwrap();
        assert_eq!(node.terminal_class, None);
        assert!(
            serde_json::to_value(&node)
                .unwrap()
                .get("terminal_class")
                .is_none()
        );

        // A fact stored before the classes holds the free text its step reported, and
        // is read as it is: the text is the reason, there is no class, and the schema
        // is still the v2 one.
        let mut fact = serde_json::to_value(sample_dispatch_fact()).unwrap();
        assert_eq!(
            fact["terminal_class"],
            serde_json::json!({"class": "fixture_evidence_not_accepted"})
        );
        let fields = fact.as_object_mut().unwrap();
        fields.remove("terminal_class");
        fields.insert(
            "outcome_reason".into(),
            serde_json::json!("model transport outcome unknown: state conflict: free text"),
        );
        let fact = decode_dispatch_fact(fact).unwrap();
        assert_eq!(fact.terminal_class, None);
        assert_eq!(
            fact.outcome_reason.as_deref(),
            Some("model transport outcome unknown: state conflict: free text")
        );
        assert_eq!(fact.schema_version, DISPATCH_SCHEMA);
        assert_eq!(
            terminal_result(fact).outcome,
            "model transport outcome unknown: state conflict: free text"
        );

        // A claimed fact has no class yet, and writes none.
        let mut claimed = sample_dispatch_fact();
        claimed.terminal_class = None;
        assert!(
            serde_json::to_value(&claimed)
                .unwrap()
                .get("terminal_class")
                .is_none()
        );

        // The class is the closed one: a tag that is not part of it is refused.
        let mut forged = serde_json::to_value(sample_node()).unwrap();
        forged["terminal_class"] = serde_json::json!({"class": "partially_changed"});
        assert!(serde_json::from_value::<PersistentSearchNode>(forged).is_err());
    }

    fn model_context() -> evo_core::optimization::ModelRequestContext {
        evo_core::optimization::ModelRequestContext {
            request_id: "optimizer-1".into(),
            namespace: "n".into(),
            purpose: evo_core::evidence::Purpose::Development,
            stage: evo_core::optimization::ModelStage::ReflectFailure,
            episode_id: "world-1".into(),
            step: 1,
            attempt: 1,
            parent_skill_digest: evo_core::hash(b"parent-skill"),
            bundle_digest: evo_core::hash(b"parent-bundle"),
            source_closure: vec![],
            model_digest: evo_core::hash(b"model"),
            tools_digest: evo_core::hash(b"tools"),
            rules_digest: evo_core::hash(b"rules"),
            sampling_digest: evo_core::hash(b"sampling"),
            revoke_watermark: 1,
            max_suggestions: 4,
        }
    }

    fn development_request() -> crate::optimization::DevelopmentRunRequest {
        crate::optimization::DevelopmentRunRequest {
            request_id: "dev-1".into(),
            namespace: "n".into(),
            purpose: evo_core::evidence::Purpose::Development,
            episode_id: "world-1".into(),
            step: 1,
            attempt: 1,
            manifest: crate::optimization::DevelopmentManifest::build(
                "manifest",
                vec![crate::optimization::DevelopmentTask {
                    id: "task".into(),
                    parent_family: "family".into(),
                    input_digest: evo_core::hash(b"task"),
                }],
            )
            .unwrap(),
            parent_bundle_digest: evo_core::hash(b"parent-bundle"),
            candidate_bundle_digest: evo_core::hash(b"candidate-bundle"),
            environment_digest: evo_core::hash(b"environment"),
            grader_digest: evo_core::hash(b"grader"),
            rules_digest: evo_core::hash(b"rules"),
            tools_digest: evo_core::hash(b"tools"),
            revoke_watermark: 1,
            idempotency_key: "dev-idempotency-1".into(),
        }
    }

    #[test]
    fn the_stage_fact_pair_follows_the_request_the_caller_built() {
        let context = model_context();
        let request = development_request();
        let (request_fact, observed_fact) = development_stage_fact_ids(&context, &request).unwrap();
        assert!(request_fact.starts_with("optstage-"));
        assert!(observed_fact.starts_with("optstage-"));
        assert_ne!(request_fact, observed_fact, "two facts, one stage");
        assert_eq!(
            development_stage_fact_ids(&context, &request).unwrap(),
            (request_fact.clone(), observed_fact.clone()),
            "a pure function of the request"
        );

        // What the step rewrites (the candidate bundle and the idempotency key) or
        // validates elsewhere is not part of the pair's identity.
        let mut rewritten = request.clone();
        rewritten.candidate_bundle_digest = evo_core::hash(b"another-candidate");
        rewritten.idempotency_key = "another-key".into();
        assert_eq!(
            development_stage_fact_ids(&context, &rewritten).unwrap(),
            (request_fact.clone(), observed_fact.clone())
        );

        // Everything that names the stage does move it.
        type Edit = fn(
            &mut evo_core::optimization::ModelRequestContext,
            &mut crate::optimization::DevelopmentRunRequest,
        );
        let edits: [Edit; 6] = [
            |context, _| context.namespace = "m".into(),
            |context, _| context.episode_id = "world-2".into(),
            |context, _| context.step = 2,
            |context, _| context.attempt = 2,
            |context, _| context.request_id = "optimizer-2".into(),
            |_, request| request.request_id = "dev-2".into(),
        ];
        let mut moved = Vec::new();
        for edit in edits {
            let mut context = model_context();
            let mut request = development_request();
            edit(&mut context, &mut request);
            let ids = development_stage_fact_ids(&context, &request).unwrap();
            assert_ne!(ids.0, request_fact);
            assert_ne!(ids.1, observed_fact);
            moved.push(ids);
        }
        let distinct: BTreeSet<_> = moved.iter().collect();
        assert_eq!(
            distinct.len(),
            moved.len(),
            "each input moves it its own way"
        );
    }

    // ----- AG-041: what a paid dispatch settles as, and where its node is named -----

    #[test]
    fn a_candidate_without_its_material_is_the_uncertain_path_and_names_nothing() {
        // Every verdict that saw the candidate names it, so without the material it is
        // unmaterialized; an unanswered gate kept nothing and keeps its own verdict.
        let seen = [
            CandidateVerdict::Trusted {
                quality_micros: 750_000,
            },
            CandidateVerdict::FixtureDeclared,
            CandidateVerdict::Rejected,
        ];
        for verdict in seen {
            assert_eq!(
                materialize(verdict, Some("digests")),
                (verdict, Some("digests"))
            );
            assert_eq!(
                materialize(verdict, None::<&str>),
                (CandidateVerdict::Unmaterialized, None)
            );
        }
        for kept_nothing in [
            CandidateVerdict::Unverified,
            CandidateVerdict::Unmaterialized,
        ] {
            assert_eq!(
                materialize(kept_nothing, Some("digests")),
                (kept_nothing, None)
            );
            assert_eq!(
                materialize(kept_nothing, None::<&str>),
                (kept_nothing, None)
            );
        }

        // Unmaterialized is the uncertain path of an unanswered gate, told apart by
        // its fixed reason: the dispatch ends uncertain, nothing claims the evidence
        // was seen and the node names no candidate.
        let (status, evidence, reason) = CandidateVerdict::Unmaterialized.observed();
        assert!(matches!(status, ObservedStatus::UsageUncertain));
        assert_eq!(evidence, ExplorationEvidenceV1::NotObserved);
        assert_eq!(reason.code(), "candidate_material_unavailable");
        assert!(!CandidateVerdict::Unmaterialized.keeps_candidate());
        let (unverified_status, unverified_evidence, unverified_reason) =
            CandidateVerdict::Unverified.observed();
        assert!(matches!(unverified_status, ObservedStatus::UsageUncertain));
        assert_eq!(unverified_evidence, evidence);
        assert_ne!(unverified_reason, reason);
    }

    fn compiled_edit(output: evo_core::contract::SkillSnapshot) -> CompiledSkillEdit {
        CompiledSkillEdit {
            output,
            patch: evo_core::contract::SkillPatch::default(),
            report: evo_core::skill_edit::EditApplyReport {
                schema_version: evo_core::skill_edit::SKILL_EDIT_SCHEMA.into(),
                compiler_version: evo_core::skill_edit::SKILL_EDIT_COMPILER_VERSION.into(),
                namespace: "n".into(),
                profile_id: "profile".into(),
                skill_id: "skill".into(),
                skill_version: "v1".into(),
                status: evo_core::skill_edit::EditApplyStatus::Applied,
                input_digest: evo_core::hash(b"input"),
                output_digest: evo_core::hash(b"output"),
                approved_parent_digest: evo_core::hash(b"approved-parent"),
                safe_baseline_digest: evo_core::hash(b"baseline"),
                evidence: evo_core::skill_edit::EvidenceClosure {
                    support: vec![],
                    counterexamples: vec![],
                    dependencies: vec![],
                },
                changed_bytes: 0,
                edits: vec![],
            },
        }
    }

    fn skill(content: &str) -> evo_core::contract::SkillSnapshot {
        evo_core::contract::SkillSnapshot {
            content: content.into(),
            applicability: "applies".into(),
            counterexample: "counter".into(),
            required_capabilities: vec![],
            dependencies: vec![],
        }
    }

    fn resolved_bundle() -> ResolvedBundle {
        ResolvedBundle {
            schema_version: "rsia.bundle.v1".into(),
            profile_id: "profile".into(),
            parent_digest: evo_core::hash(b"approved-parent"),
            baseline_digest: evo_core::hash(b"baseline"),
            skill: skill("new"),
            improver: evo_core::Strategy::default(),
            origins: vec![],
            digest: evo_core::hash(b"candidate-bundle"),
        }
    }

    // Complete compiled content for projection only: no registered producer,
    // Host, paid execution or approved-source authority is constructed here.
    fn current_resolved_bundle() -> evo_core::contract::ResolvedBundleV3 {
        use evo_core::contract::{
            CompilePartsV3, EmptyRootContentV1, FrozenCompilerProfileContentV1, HostCapabilities,
            ImproverPatch, ParentContentV3, PatchOp, Profile, ProfileContentProofV3, SkillPatch,
            SkillSnapshot, SystemSnapshot, compile_bundle_v3, replay_resolved_bundle_v3,
        };
        use evo_core::{Strategy, fingerprint, hash};
        use std::collections::BTreeSet;
        let snapshot = SystemSnapshot {
            schema_version: "rsia.system_snapshot.v1".into(),
            profile_id: "projection-profile".into(),
            host_id: "reference".into(),
            host_version: "0.1.0".into(),
            model_id: "development-model".into(),
            tools: vec![],
            mandatory_context_digest: hash(b"Complete projection context original.\n"),
        };
        let baseline = FrozenCompilerProfileContentV1 {
            id: "projection-profile-registration".into(),
            schema_version: "rsia.frozen_compiler_profile.v1".into(),
            namespace: "projection-data".into(),
            profile_id: snapshot.profile_id.clone(),
            version: 1,
            host_registration_id: "projection-host-registration".into(),
            provider_registration_id: "projection-provider-registration".into(),
            resource_instrumentation_id: None,
            environment_digest: snapshot.digest().unwrap(),
            system_snapshot: snapshot,
            capabilities: HostCapabilities {
                available: BTreeSet::new(),
                granted: BTreeSet::new(),
            },
            baseline_skill: SkillSnapshot::empty(),
            baseline_strategy: Strategy::default(),
            dependencies: vec![],
            purpose: evo_core::evidence::Purpose::Development,
            application_order: vec!["mandatory_context".into(), "skill".into(), "task".into()],
            authorized_by: "projection-data-operator".into(),
        };
        let root = EmptyRootContentV1 {
            id: "projection-empty-root".into(),
            schema_version: "rsia.empty_root_authorization.v1".into(),
            namespace: baseline.namespace.clone(),
            profile_registration_id: baseline.id.clone(),
            profile_digest: fingerprint(&baseline).unwrap(),
            host_registration_id: baseline.host_registration_id.clone(),
            skill: SkillSnapshot::empty(),
            strategy: Strategy {
                schema_version: "evo.strategy.v1".into(),
                instruction:
                    "Preserve the unchanged host baseline; no evolution instruction is applied."
                        .into(),
                max_candidates: 1,
                max_rounds: 1,
                require_counterexample: true,
            },
            authorized_by: "projection-data-operator".into(),
        };
        let proof = ProfileContentProofV3::from_content(
            Profile {
                id: baseline.profile_id.clone(),
                evolution_enabled: true,
                parent_digest: fingerprint(&root).unwrap(),
                baseline_digest: fingerprint(&baseline).unwrap(),
            },
            ParentContentV3::EmptyRoot(root),
            baseline,
        )
        .unwrap();
        let patch = SkillPatch {
            content: PatchOp::Set {
                value: "完整 Current 候选内容；保留 typed V3 全像。".into(),
            },
            ..SkillPatch::default()
        };
        let bundle = compile_bundle_v3(CompilePartsV3 {
            content: &proof,
            skill_patch: &patch,
            improver_patch: &ImproverPatch::default(),
            revoked: &BTreeSet::new(),
        })
        .unwrap();
        replay_resolved_bundle_v3(&bundle, &proof, &BTreeSet::new()).unwrap();
        bundle
    }

    fn development_selection() -> DevelopmentSelection {
        DevelopmentSelection {
            request_id: "dev-1".into(),
            manifest_digest: evo_core::hash(b"manifest"),
            parent_bundle_digest: evo_core::hash(b"parent-bundle"),
            candidate_bundle_digest: evo_core::hash(b"candidate-bundle"),
            decision: crate::optimization::DevelopmentSelectionDecision::AcceptCandidate,
            parent_total_micros: 1,
            candidate_total_micros: 2,
            reason: "better".into(),
        }
    }

    #[test]
    fn the_material_of_a_candidate_is_its_digests_or_nothing() {
        let selection = development_selection();
        let bundle = resolved_bundle();
        let output = skill("new");
        let material = candidate_material(&compiled_edit(output.clone()), &bundle, &selection)
            .expect("a candidate that compiled and was selected has its digests");
        assert_eq!(
            material.skill_digest,
            skill_snapshot_digest(&output).unwrap()
        );
        assert_eq!(material.bundle_digest, bundle.digest);
        assert_eq!(material.selection_digest, fingerprint(&selection).unwrap());

        // A skill that is no valid snapshot has no digest: the material is missing and
        // the step is paid for all the same, so the caller maps it, never an error.
        let invalid = skill(&"x".repeat(16 * 1024 + 1));
        assert!(skill_snapshot_digest(&invalid).is_err());
        assert!(candidate_material(&compiled_edit(invalid), &bundle, &selection).is_none());
    }

    #[test]
    fn current_candidate_material_uses_complete_v3_and_keeps_uncertain_mapping() {
        let bundle = current_resolved_bundle();
        let output = bundle.skill.clone();
        let mut selection = development_selection();
        selection.parent_bundle_digest = bundle.parent_digest.clone();
        selection.candidate_bundle_digest = bundle.digest.clone();
        let mut edit = compiled_edit(output.clone());
        edit.report.output_digest = skill_snapshot_digest(&output).unwrap();
        let material = current_candidate_material(&edit, &bundle, &selection)
            .expect("complete Current data has its projection digests");
        assert_eq!(
            material.skill_digest,
            skill_snapshot_digest(&output).unwrap()
        );
        assert_eq!(material.bundle_digest, bundle.digest);
        assert_eq!(material.selection_digest, fingerprint(&selection).unwrap());
        // Complete data is not an observation: an unanswered gate keeps no candidate.
        let (unverified, named) = materialize(CandidateVerdict::Unverified, Some(material));
        assert!(named.is_none());
        assert!(matches!(
            unverified.observed().0,
            ObservedStatus::UsageUncertain
        ));

        edit.output.content = "x".repeat(16 * 1024 + 1);
        let missing = current_candidate_material(&edit, &bundle, &selection);
        assert!(missing.is_none());
        let (verdict, named) = materialize(
            CandidateVerdict::Trusted {
                quality_micros: 750_000,
            },
            missing,
        );
        assert!(named.is_none());
        let (status, evidence, class) = verdict.observed();
        assert!(matches!(status, ObservedStatus::UsageUncertain));
        assert_eq!(evidence, ExplorationEvidenceV1::NotObserved);
        assert_eq!(class.code(), "candidate_material_unavailable");
    }

    #[test]
    fn a_settlement_that_is_uncertain_names_no_candidate_and_no_verdict() {
        let uncertain =
            Settlement::uncertain(StepTerminalClass::ExplorationPrefixChangedAfterDispatch);
        assert!(matches!(uncertain.status, ObservedStatus::UsageUncertain));
        assert_eq!(uncertain.evidence, ExplorationEvidenceV1::NotObserved);
        assert!(
            uncertain.skill_digest.is_none()
                && uncertain.bundle_digest.is_none()
                && uncertain.selection_digest.is_none()
        );
        assert_eq!(
            uncertain.class.code(),
            "exploration_prefix_changed_after_dispatch"
        );
        // The codes of the dispatches that were paid for and could not be recorded as
        // observed keep the fixed literals they have always been stored as.
        assert_eq!(
            [
                StepTerminalClass::ClaimInputsChangedAfterDispatch.code(),
                StepTerminalClass::RecoverTargetMissing.code(),
                StepTerminalClass::CandidateMaterialUnavailable.code(),
                StepTerminalClass::ExplorationSourceClosureChangedAfterDispatch.code(),
                StepTerminalClass::OptimizationDispatchOutcomeUncertain.code(),
                StepTerminalClass::CancelledOrUncertain.code(),
            ],
            [
                "claim_inputs_changed_after_dispatch",
                "recover_target_missing",
                "candidate_material_unavailable",
                "exploration_source_closure_changed_after_dispatch",
                "optimization_dispatch_outcome_uncertain",
                "cancelled_or_uncertain",
            ]
        );
        // A step that ended without a candidate is a terminal failure, not uncertain,
        // whichever way it ended: a no change, an incumbent kept and a rejection are
        // told apart by their class, and the decision takes them all alike.
        for class in [
            StepTerminalClass::NoEditSuggestions,
            StepTerminalClass::KeepIncumbentNotImproved {
                parent_total_micros: 1,
                candidate_total_micros: 1,
            },
            StepTerminalClass::KeepIncumbentRetentionBroken {
                parent_total_micros: 1,
                candidate_total_micros: 2,
            },
            StepTerminalClass::EditCompileFailed,
        ] {
            let failure = Settlement::hard_failure(class);
            assert!(matches!(failure.status, ObservedStatus::HardFailure));
            assert_eq!(failure.evidence, ExplorationEvidenceV1::NotObserved);
            assert!(
                failure.skill_digest.is_none()
                    && failure.bundle_digest.is_none()
                    && failure.selection_digest.is_none()
            );
            assert_eq!(failure.class, class);
        }
    }

    #[test]
    fn a_terminal_dispatch_answers_with_its_own_node_and_reason() {
        let mut fact = sample_dispatch_fact();
        let answered = terminal_result(fact.clone());
        assert_eq!(answered.dispatch_id.as_deref(), Some("dispatch-1"));
        assert_eq!(answered.node_id.as_deref(), Some("node-world-1-1"));
        assert_eq!(answered.outcome, "fixture_evidence_not_accepted");
        assert_eq!(
            fingerprint(&answered.decision).unwrap(),
            fingerprint(&fact.decision).unwrap()
        );
        fact.outcome_reason = None;
        assert_eq!(terminal_result(fact).outcome, "terminal_dispatch");
    }

    #[test]
    fn a_world_id_is_refused_whole_when_it_cannot_name_every_node() {
        let id = |len: usize| "w".repeat(len);
        // `node-{id}-{seq}` is an identifier up to 128 bytes, and the last node a world
        // may hold is numbered with two digits (`MAX_NODES` is 12): 120 bytes is the
        // longest world id that names them all.
        assert_eq!(MAX_NODES, 12, "the 120-byte bound follows the node cap");
        assert_eq!(node_id_for(&id(120), 1).len(), 127);
        assert_eq!(node_id_for(&id(120), u32::from(MAX_NODES)).len(), 128);
        for node_seq in [1, 9, 12] {
            ensure_nodes_nameable(&id(120), node_seq).unwrap();
        }
        // 121 bytes name the first nine nodes and not the tenth: the world is refused
        // whole, at its first dispatch, not at the tenth after it was paid for.
        assert!(storage_id(NODE_RECORD_KIND, &node_id_for(&id(121), 1)).is_ok());
        assert!(storage_id(NODE_RECORD_KIND, &node_id_for(&id(121), 10)).is_err());
        for len in [121, 122, 128] {
            assert!(
                matches!(ensure_nodes_nameable(&id(len), 1), Err(Error::Invalid(_))),
                "{len} bytes"
            );
        }
        // The node about to be written counts as well.
        assert!(matches!(
            ensure_nodes_nameable(&id(120), 100),
            Err(Error::Invalid(_))
        ));
        assert_eq!(node_id_for("world-1", 3), "node-world-1-3");
    }

    fn legal(kind: ActionKindV1, branch_seq: u32, target_depth: u8) -> LegalActionV1 {
        LegalActionV1 {
            action_id: "action".into(),
            action_seq: 1_000_002,
            branch_seq,
            target_depth,
            kind,
            estimated_cost_upper_micros: Some(10),
        }
    }

    /// A stored node of sequence `seq` on `branch_seq`, `depth` deep, under `parent`.
    fn node_at(seq: u32, branch_seq: u32, parent: Option<u32>, depth: u8) -> PersistentSearchNode {
        let mut node = sample_node();
        node.node.node_seq = seq;
        node.node.branch_seq = branch_seq;
        node.node.search_parent_seq = parent;
        node.node.depth = depth;
        node
    }

    #[test]
    fn a_node_is_placed_where_the_action_that_derived_it_puts_it() {
        let widen = legal(ActionKindV1::Widen { root_slot: 1 }, 3, 1);
        assert_eq!(node_placement(&widen), (None, 3, 1));
        let deepen = legal(ActionKindV1::Deepen { parent_node_seq: 2 }, 3, 2);
        assert_eq!(node_placement(&deepen), (Some(2), 3, 2));
        let recover = legal(
            ActionKindV1::Recover {
                failed_node_seq: 2,
                episode_id: "episode-1".into(),
            },
            3,
            2,
        );
        assert_eq!(node_placement(&recover), (Some(2), 3, 2));
    }

    #[test]
    fn a_node_follows_the_action_that_dispatched_it_or_it_is_refused() {
        let nodes = [
            node_at(1, 1, None, 1),
            node_at(2, 2, None, 1),
            node_at(3, 1, Some(1), 2),
        ];
        let widen_first = legal(ActionKindV1::Widen { root_slot: 1 }, 1, 1);
        let widen_second = legal(ActionKindV1::Widen { root_slot: 2 }, 2, 1);
        let deepen_first = legal(ActionKindV1::Deepen { parent_node_seq: 1 }, 1, 2);
        // A root dispatch has no parent, depth 1 and the branch of its root.
        assert!(node_follows_action(&nodes, &nodes[0], &widen_first));
        assert!(node_follows_action(&nodes, &nodes[1], &widen_second));
        assert!(!node_follows_action(&nodes, &nodes[1], &widen_first));
        assert!(!node_follows_action(&nodes, &nodes[2], &widen_first));
        // A Deepen is the child of its parent: on its branch, one level down.
        assert!(node_follows_action(&nodes, &nodes[2], &deepen_first));
        assert!(!node_follows_action(&nodes, &nodes[0], &deepen_first));
        assert!(!node_follows_action(&nodes, &nodes[1], &deepen_first));
        let wrong_depth = legal(ActionKindV1::Deepen { parent_node_seq: 1 }, 1, 3);
        assert!(!node_follows_action(&nodes, &nodes[2], &wrong_depth));
        let wrong_branch = legal(ActionKindV1::Deepen { parent_node_seq: 1 }, 2, 2);
        assert!(!node_follows_action(&nodes, &nodes[2], &wrong_branch));
        // The parent has to be a node of the world, older than the node, on its branch
        // and one level up, whatever the fact says about itself.
        let missing_parent = legal(ActionKindV1::Deepen { parent_node_seq: 9 }, 1, 2);
        let mut orphan = node_at(4, 1, Some(9), 2);
        assert!(!node_follows_action(&nodes, &orphan, &missing_parent));
        orphan.node.search_parent_seq = Some(4);
        let own_parent = legal(ActionKindV1::Deepen { parent_node_seq: 4 }, 1, 2);
        assert!(!node_follows_action(&nodes, &orphan, &own_parent));
        let shallow_parent = legal(ActionKindV1::Deepen { parent_node_seq: 3 }, 1, 2);
        let child_of_a_child = node_at(4, 1, Some(3), 2);
        assert!(!node_follows_action(
            &[nodes[0].clone(), nodes[1].clone(), nodes[2].clone()],
            &child_of_a_child,
            &shallow_parent
        ));
        // A Recover is placed like a Deepen of its failed node.
        let recover = legal(
            ActionKindV1::Recover {
                failed_node_seq: 1,
                episode_id: "episode-1".into(),
            },
            1,
            2,
        );
        assert!(node_follows_action(&nodes, &nodes[2], &recover));
        assert!(!node_follows_action(&nodes, &nodes[0], &recover));
    }

    #[test]
    fn a_recover_target_is_found_where_the_world_lists_it() {
        let mut world = world_listing(2);
        let nodes = [node_at(1, 1, None, 1), node_at(2, 2, None, 1)];
        assert_eq!(
            find_recover_target(&world, &nodes, 2),
            Some((1, "node-world-1-2"))
        );
        assert_eq!(
            find_recover_target(&world, &nodes, 1),
            Some((0, "node-world-1-1"))
        );
        // No such node, a sequence that is no position, and a node the world does not
        // list at the position of its sequence: the target is gone.
        assert_eq!(find_recover_target(&world, &nodes, 3), None);
        assert_eq!(find_recover_target(&world, &nodes, 0), None);
        let renumbered = [node_at(1, 1, None, 1), node_at(5, 2, None, 1)];
        assert_eq!(find_recover_target(&world, &renumbered, 2), None);
        assert_eq!(find_recover_target(&world, &renumbered, 5), None);
        world.node_ids.pop();
        assert_eq!(find_recover_target(&world, &nodes, 2), None);
    }

    // ----- AG-042: the recovery state is derived, never read from a stored counter -----

    /// A world that lists `count` nodes, named as `settle` names them, over the online
    /// caps: the repair of a failure is what the derivation is asked about.
    fn world_listing(count: u32) -> ExplorationWorldV1 {
        ExplorationWorldV1 {
            schema_version: ExplorationWorldV1::SCHEMA.into(),
            id: "world-1".into(),
            approved_parent_digest: evo_core::hash(b"approved-parent"),
            context_signature: evo_core::hash(b"context"),
            parent_skill_digest: evo_core::hash(b"skill"),
            parent_bundle_digest: evo_core::hash(b"bundle"),
            environment_digest: evo_core::hash(b"environment"),
            model_digest: evo_core::hash(b"model"),
            tools_digest: evo_core::hash(b"tools"),
            grader_digest: evo_core::hash(b"grader"),
            rules_digest: evo_core::hash(b"rules"),
            source_watermark: 1,
            caps: ExplorationCapsV1::online(),
            policy: ElasticPolicyV1::default(),
            simulation: SimulationContext::Online { fixed_seed: 7 },
            root_opportunities: vec![],
            dependencies: vec![],
            successor_cost_upper_micros: 10,
            initial_baseline_quality_micros: 500_000,
            remaining_root_micros: 1_000,
            remaining_recovery_dispatches: 2,
            state: WorldState::Collecting,
            node_ids: (1..=count)
                .map(|node_seq| node_id_for("world-1", node_seq))
                .collect(),
            dispatch_ids: vec![],
            history_ids: vec![],
            current_branch_seq: None,
            current_branch_focus_actions: 0,
            decision_round: 0,
            waits: vec![],
        }
    }

    /// A repairable failure of `kind` whose environment was reset and that no repair was
    /// dispatched on, as a step would write it.
    fn repairable(episode: &str, kind: FailureKind) -> ObservedStatus {
        ObservedStatus::RepairableFailure {
            episode_id: episode.into(),
            failure_kind: kind,
            repair_template_digest: evo_core::hash(b"repair-template"),
            environment_reset: true,
            dispatched_repairs: 0,
        }
    }

    /// A stored node of sequence `seq` on `branch_seq`, `depth` deep, under `parent`,
    /// with `status`.
    fn stored_node(
        seq: u32,
        branch_seq: u32,
        parent: Option<u32>,
        depth: u8,
        status: ObservedStatus,
    ) -> PersistentSearchNode {
        let mut node = node_at(seq, branch_seq, parent, depth);
        node.node.status = status;
        node
    }

    /// The fact of the `Recover` of node `failed_seq` that wrote node `wrote_seq`, in
    /// `state`.
    fn recover_fact(
        failed_seq: u32,
        wrote_seq: u32,
        state: ExplorationDispatchState,
    ) -> ExplorationDispatchFact {
        let mut fact = sample_dispatch_fact();
        fact.id = format!("dispatch-recover-{failed_seq}-{wrote_seq}");
        fact.state = state;
        fact.node_id = Some(node_id_for("world-1", wrote_seq));
        fact.selected_action.kind = ActionKindV1::Recover {
            failed_node_seq: failed_seq,
            episode_id: "episode-the-action-names".into(),
        };
        fact
    }

    /// The fact of the `Deepen` of node `parent_seq` that wrote node `wrote_seq`.
    fn deepen_fact(parent_seq: u32, wrote_seq: u32) -> ExplorationDispatchFact {
        let mut fact = sample_dispatch_fact();
        fact.id = format!("dispatch-deepen-{parent_seq}-{wrote_seq}");
        fact.node_id = Some(node_id_for("world-1", wrote_seq));
        fact.selected_action.kind = ActionKindV1::Deepen {
            parent_node_seq: parent_seq,
        };
        fact
    }

    /// What the derivation gives for every node, in order (the repairs dispatched on it
    /// when it is a repairable failure, its repair failures) and the recoveries used.
    fn derived(
        world: &ExplorationWorldV1,
        nodes: &[PersistentSearchNode],
        facts: &[ExplorationDispatchFact],
    ) -> (Vec<(Option<u8>, u8)>, u8) {
        let view = derive_recovery(world, nodes, facts);
        (
            view.nodes
                .iter()
                .map(|node| {
                    let repairs = match &node.status {
                        ObservedStatus::RepairableFailure {
                            dispatched_repairs, ..
                        } => Some(*dispatched_repairs),
                        _ => None,
                    };
                    (repairs, node.repair_failures_dispatched)
                })
                .collect(),
            view.dispatches_used,
        )
    }

    use ExplorationDispatchState::{Claimed, Observed, Uncertain};

    const ALL_KINDS: [FailureKind; 8] = [
        FailureKind::Compile,
        FailureKind::Implementation,
        FailureKind::Type,
        FailureKind::OutputShape,
        FailureKind::Environment,
        FailureKind::Resource,
        FailureKind::Safety,
        FailureKind::Unknown,
    ];

    #[test]
    fn a_failure_kind_is_repairable_exactly_when_the_prefix_check_accepts_it() {
        for kind in ALL_KINDS {
            let prefix = PrefixViewV2 {
                schema_version: PrefixViewV2::SCHEMA.into(),
                context_signature: evo_core::hash(b"context"),
                approved_parent_digest: evo_core::hash(b"approved-parent"),
                initial_baseline_quality_micros: 500_000,
                nodes_used: 1,
                nodes: vec![stored_node(1, 1, None, 1, repairable("episode-1", kind)).node],
                current_branch_seq: None,
                current_branch_focus_actions: 0,
                decisions_completed: 0,
                waits: vec![],
                recovery_dispatches_used: 0,
            };
            assert_eq!(
                prefix.validate().is_ok(),
                is_repairable_kind(kind),
                "{kind:?}"
            );
            assert_eq!(
                is_repairable_failure(&repairable("episode-1", kind)),
                is_repairable_kind(kind),
                "{kind:?}"
            );
        }
        // Nothing but a repairable failure is repaired.
        for status in [
            ObservedStatus::Valid {
                quality_micros: 600_000,
            },
            ObservedStatus::EnvironmentFailure,
            ObservedStatus::HardFailure,
            ObservedStatus::SafetyRejected,
            ObservedStatus::Cancelled,
            ObservedStatus::UsageUncertain,
        ] {
            assert!(!is_repairable_failure(&status), "{status:?}");
        }
    }

    #[test]
    fn the_dispatch_facts_are_read_only_when_a_repairable_failure_is_stored() {
        assert!(!holds_repairable_failure(&[]));
        for status in [
            ObservedStatus::Valid {
                quality_micros: 600_000,
            },
            ObservedStatus::EnvironmentFailure,
            ObservedStatus::HardFailure,
            ObservedStatus::SafetyRejected,
            ObservedStatus::Cancelled,
            ObservedStatus::UsageUncertain,
        ] {
            let nodes = [stored_node(1, 1, None, 1, status.clone())];
            assert!(!holds_repairable_failure(&nodes), "{status:?}");
        }
        // By stored status, of any kind: a failure that cannot be repaired is stored as the
        // repairable failure it was, and a world that holds one has a recovery state.
        for kind in ALL_KINDS {
            let nodes = [
                stored_node(1, 1, None, 1, ObservedStatus::HardFailure),
                stored_node(2, 2, None, 1, repairable("episode-1", kind)),
            ];
            assert!(holds_repairable_failure(&nodes), "{kind:?}");
        }
    }

    #[test]
    fn the_repairs_of_an_episode_are_the_completed_recovers_on_the_failures_of_that_episode() {
        // Two failures of episode-1 on two branches, one of episode-2.
        let nodes = [
            stored_node(1, 1, None, 1, repairable("episode-1", FailureKind::Compile)),
            stored_node(2, 2, None, 1, repairable("episode-1", FailureKind::Type)),
            stored_node(3, 3, None, 1, repairable("episode-2", FailureKind::Compile)),
        ];
        let world = world_listing(3);
        let open = vec![(Some(0), 0), (Some(0), 0), (Some(0), 0)];
        assert_eq!(derived(&world, &nodes, &[]), (open.clone(), 0));

        // A repair of either failure of episode-1 is one repair of the episode: both
        // failures of it have it, the failure of episode-2 does not. A `Recover` that ended
        // uncertain is as spent as an observed one (plan §7.2.1).
        for state in [Observed, Uncertain] {
            for failed in [1, 2] {
                assert_eq!(
                    derived(&world, &nodes, &[recover_fact(failed, 4, state)]),
                    (vec![(Some(1), 0), (Some(1), 0), (Some(0), 0)], 1),
                    "failed node {failed}, {state:?}"
                );
            }
        }
        assert_eq!(
            derived(&world, &nodes, &[recover_fact(3, 4, Observed)]),
            (vec![(Some(0), 0), (Some(0), 0), (Some(1), 0)], 1)
        );
        // Two repairs of one episode are two.
        assert_eq!(
            derived(
                &world,
                &nodes,
                &[recover_fact(1, 4, Observed), recover_fact(2, 5, Observed)]
            ),
            (vec![(Some(2), 0), (Some(2), 0), (Some(0), 0)], 2)
        );
    }

    #[test]
    fn a_dispatch_that_is_claimed_or_no_recover_or_listed_twice_does_not_count_wrongly() {
        let nodes = [
            stored_node(1, 1, None, 1, repairable("episode-1", FailureKind::Compile)),
            stored_node(2, 2, None, 1, ObservedStatus::HardFailure),
        ];
        let world = world_listing(2);
        let open = (vec![(Some(0), 0), (None, 0)], 0);
        // A claimed `Recover` has spent nothing: it has to stay legal so that it resumes.
        assert_eq!(
            derived(&world, &nodes, &[recover_fact(1, 3, Claimed)]),
            open
        );
        // Neither a root nor a `Deepen` is a recovery.
        assert_eq!(
            derived(&world, &nodes, &[sample_dispatch_fact(), deepen_fact(2, 3)]),
            open
        );
        // A dispatch is one dispatch however often the world lists it.
        let once = recover_fact(1, 3, Observed);
        assert_eq!(
            derived(&world, &nodes, &[once.clone(), once]),
            (vec![(Some(1), 0), (None, 0)], 1)
        );
    }

    #[test]
    fn a_recover_that_repairs_nothing_is_a_recovery_used_and_no_repair_of_any_episode() {
        // The failed node of the fact is a hard failure, a failure of a kind that cannot
        // be repaired, or not where the world lists it: the dispatch was made (the replay
        // adds one recovery for it), and no episode had a repair. `registered_budget`
        // refuses such a world; the derivation only counts what happened.
        let nodes = [
            stored_node(1, 1, None, 1, repairable("episode-1", FailureKind::Compile)),
            stored_node(2, 2, None, 1, ObservedStatus::HardFailure),
            stored_node(3, 3, None, 1, repairable("episode-1", FailureKind::Safety)),
        ];
        let world = world_listing(3);
        for failed in [2, 3, 9] {
            let (counts, used) = derived(&world, &nodes, &[recover_fact(failed, 4, Observed)]);
            assert_eq!(used, 1, "failed node {failed}");
            assert_eq!(counts[0], (Some(0), 0), "failed node {failed}");
        }
    }

    #[test]
    fn the_counters_a_node_is_stored_with_are_not_read() {
        let world = world_listing(2);
        let mut nodes = [
            stored_node(1, 1, None, 1, repairable("episode-1", FailureKind::Compile)),
            stored_node(2, 2, None, 1, repairable("episode-2", FailureKind::Compile)),
        ];
        // Counters raised on failures that were never repaired give nothing.
        for node in &mut nodes {
            node.node.repair_failures_dispatched = 1;
            if let ObservedStatus::RepairableFailure {
                dispatched_repairs, ..
            } = &mut node.node.status
            {
                *dispatched_repairs = 1;
            }
        }
        assert_eq!(
            derived(&world, &nodes, &[]),
            (vec![(Some(0), 0), (Some(0), 0)], 0)
        );
        // Counters put back to 0 take nothing: the fact is what holds the repair.
        for node in &mut nodes {
            node.node.repair_failures_dispatched = 0;
            if let ObservedStatus::RepairableFailure {
                dispatched_repairs, ..
            } = &mut node.node.status
            {
                *dispatched_repairs = 0;
            }
        }
        assert_eq!(
            derived(&world, &nodes, &[recover_fact(1, 3, Observed)]),
            (vec![(Some(1), 0), (Some(0), 0)], 1)
        );
        // The projection hands the decision the derived counters, and the stored node
        // is not touched by it.
        let prefix = prefix_projection(&world, &nodes, &[recover_fact(1, 3, Observed)]).unwrap();
        assert_eq!(prefix.recovery_dispatches_used, 1);
        assert!(matches!(
            prefix.nodes[0].status,
            ObservedStatus::RepairableFailure {
                dispatched_repairs: 1,
                ..
            }
        ));
        assert!(matches!(
            nodes[0].node.status,
            ObservedStatus::RepairableFailure {
                dispatched_repairs: 0,
                ..
            }
        ));
    }

    #[test]
    fn a_failure_of_a_kind_that_cannot_be_repaired_is_a_hard_failure_to_the_decision_only() {
        let world = world_listing(1);
        for kind in ALL_KINDS {
            let nodes = [stored_node(1, 1, None, 1, repairable("episode-1", kind))];
            let prefix = prefix_projection(&world, &nodes, &[]).unwrap();
            // What the decision is given: a repairable failure, or a hard failure.
            match (&prefix.nodes[0].status, is_repairable_kind(kind)) {
                (ObservedStatus::RepairableFailure { .. }, true)
                | (ObservedStatus::HardFailure, false) => {}
                (other, repairable) => panic!("{kind:?} (repairable: {repairable}): {other:?}"),
            }
            // The prefix check accepts what the decision is given, whatever the kind.
            prefix
                .validate()
                .unwrap_or_else(|error| panic!("{kind:?}: {error:?}"));
            // The stored record is as it was: its kind is not rewritten.
            assert!(
                matches!(&nodes[0].node.status, ObservedStatus::RepairableFailure { failure_kind, .. } if *failure_kind == kind),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn the_repair_failures_of_a_node_are_counted_as_the_replay_counts_them() {
        let world = world_listing(5);
        // S2: the repair of a repairable failure ends in a hard failure. The failed node
        // and the repair count none (the coordinator used to count one on both).
        let nodes = [
            stored_node(1, 1, None, 1, repairable("episode-1", FailureKind::Compile)),
            stored_node(2, 1, Some(1), 2, ObservedStatus::HardFailure),
        ];
        assert_eq!(
            derived(&world, &nodes, &[recover_fact(1, 2, Observed)]),
            (vec![(Some(1), 0), (None, 0)], 1)
        );

        // S3: a repairable failure repaired into a repairable failure of another episode,
        // repaired into a valid node. The valid node repeats the repair failure of the
        // node it repaired (the coordinator used to count none).
        let valid = ObservedStatus::Valid {
            quality_micros: 800_000,
        };
        let nodes = [
            stored_node(1, 1, None, 1, repairable("episode-1", FailureKind::Compile)),
            stored_node(
                2,
                1,
                Some(1),
                2,
                repairable("episode-2", FailureKind::Compile),
            ),
            stored_node(3, 1, Some(2), 3, valid.clone()),
        ];
        let facts = [recover_fact(1, 2, Observed), recover_fact(2, 3, Observed)];
        assert_eq!(
            derived(&world, &nodes, &facts),
            (vec![(Some(1), 0), (Some(1), 1), (None, 1)], 2)
        );

        // A `Deepen` repeats its parent's count, whatever it ends in: a valid node and a
        // repairable failure alike. A root has none, even when a fact says it was a repair
        // (a `Recover` has a parent).
        let nodes = [
            stored_node(1, 1, None, 1, repairable("episode-1", FailureKind::Compile)),
            stored_node(
                2,
                1,
                Some(1),
                2,
                repairable("episode-2", FailureKind::Compile),
            ),
            stored_node(3, 1, Some(2), 3, valid),
            stored_node(
                4,
                1,
                Some(3),
                4,
                repairable("episode-3", FailureKind::Compile),
            ),
            stored_node(5, 2, None, 1, repairable("episode-4", FailureKind::Compile)),
        ];
        let facts = [
            recover_fact(1, 2, Observed),
            recover_fact(2, 3, Observed),
            deepen_fact(3, 4),
            recover_fact(5, 5, Observed),
        ];
        assert_eq!(
            derived(&world, &nodes, &facts),
            (
                vec![
                    (Some(1), 0),
                    (Some(1), 1),
                    (None, 1),
                    (Some(0), 1),
                    (Some(1), 0)
                ],
                3
            )
        );
    }

    #[test]
    fn a_node_is_a_repair_when_its_fact_says_so_or_its_parent_is_a_repairable_failure() {
        let world = world_listing(2);
        let child = |status| {
            [
                stored_node(1, 1, None, 1, repairable("episode-1", FailureKind::Compile)),
                stored_node(2, 1, Some(1), 2, status),
            ]
        };
        let child_failure = || repairable("episode-2", FailureKind::Compile);
        let repair_failures = |nodes: &[PersistentSearchNode],
                               facts: &[ExplorationDispatchFact]| {
            derived(&world, nodes, facts).0[1].1
        };

        // Both say it: a repair that failed in a repairable way.
        let both = child(child_failure());
        assert_eq!(repair_failures(&both, &[recover_fact(1, 2, Observed)]), 1);
        // The fact was edited to say `Deepen`, or is not there: the parent is still the
        // repairable failure only a `Recover` has as its parent.
        assert_eq!(repair_failures(&both, &[deepen_fact(1, 2)]), 1);
        assert_eq!(repair_failures(&both, &[]), 1);
        // The parent's status was edited (a hard failure now): the fact still says it was a
        // repair. Neither edit alone takes a repair failure back.
        let mut edited = child(child_failure());
        edited[0].node.status = ObservedStatus::HardFailure;
        assert_eq!(repair_failures(&edited, &[recover_fact(1, 2, Observed)]), 1);
        // Neither says it: the child of a node that is no repairable failure, written by
        // something that is no `Recover`, is no repair.
        assert_eq!(repair_failures(&edited, &[deepen_fact(1, 2)]), 0);
        assert_eq!(repair_failures(&edited, &[]), 0);
        // A repair that is no repairable failure adds nothing, whoever says it is one.
        for status in [
            ObservedStatus::HardFailure,
            ObservedStatus::UsageUncertain,
            ObservedStatus::Valid {
                quality_micros: 600_000,
            },
            repairable("episode-2", FailureKind::Safety),
        ] {
            let nodes = child(status.clone());
            assert_eq!(
                repair_failures(&nodes, &[recover_fact(1, 2, Observed)]),
                0,
                "{status:?}"
            );
        }
        // A claimed fact does not make a node (none exists for it yet).
        assert_eq!(repair_failures(&edited, &[recover_fact(1, 2, Claimed)]), 0);
    }

    /// The ids of the actions the world offers over `nodes` and `facts`.
    fn offered_ids(
        world: &ExplorationWorldV1,
        nodes: &[PersistentSearchNode],
        facts: &[ExplorationDispatchFact],
    ) -> Vec<String> {
        derive_legal_actions(world, nodes, facts)
            .unwrap()
            .actions
            .into_iter()
            .map(|action| action.action_id)
            .collect()
    }

    #[test]
    fn a_recover_is_offered_only_while_every_one_of_its_conditions_holds() {
        let world = world_listing(2);
        let failure = |episode, kind| stored_node(1, 1, None, 1, repairable(episode, kind));
        let open = [failure("episode-1", FailureKind::Compile)];
        assert_eq!(offered_ids(&world, &open, &[]), ["recover-1"]);

        // The kind can be repaired: only the kinds the prefix check accepts are.
        for kind in ALL_KINDS {
            let nodes = [failure("episode-1", kind)];
            let expected: &[&str] = if is_repairable_kind(kind) {
                &["recover-1"]
            } else {
                &[]
            };
            assert_eq!(offered_ids(&world, &nodes, &[]), expected, "{kind:?}");
        }

        // The environment was reset.
        let mut not_reset = open.clone();
        if let ObservedStatus::RepairableFailure {
            environment_reset, ..
        } = &mut not_reset[0].node.status
        {
            *environment_reset = false;
        }
        assert!(offered_ids(&world, &not_reset, &[]).is_empty());

        // The episode has repairs left: one that was dispatched, observed or uncertain,
        // spends it; one that is only claimed does not.
        let one_node_two = [
            open[0].clone(),
            stored_node(2, 2, None, 1, repairable("episode-1", FailureKind::Type)),
        ];
        for state in [Observed, Uncertain] {
            let spent = [recover_fact(1, 3, state)];
            assert!(offered_ids(&world, &open, &spent).is_empty(), "{state:?}");
            // ... on any of the failures of the episode, not only the one that was repaired.
            assert!(
                offered_ids(&world, &one_node_two, &spent).is_empty(),
                "{state:?}"
            );
        }
        assert_eq!(
            offered_ids(&world, &open, &[recover_fact(1, 3, Claimed)]),
            ["recover-1"]
        );
        // Another episode has its own repair.
        let apart = [
            open[0].clone(),
            stored_node(2, 2, None, 1, repairable("episode-2", FailureKind::Type)),
        ];
        assert_eq!(
            offered_ids(&world, &apart, &[recover_fact(1, 3, Observed)]),
            ["recover-2"]
        );
        // The caps decide how many: none when the administrator allows none.
        let mut no_repairs = world.clone();
        no_repairs.caps.max_repair_dispatches_per_episode = 0;
        assert!(offered_ids(&no_repairs, &open, &[]).is_empty());

        // Its own repair failures are below `MAX_REPAIR`: the repair of a failure that
        // failed again in a repairable way, under another episode name (so that the
        // episode's count does not close it), is offered no second repair. The one it was
        // the repair of is spent.
        let renamed = [
            open[0].clone(),
            stored_node(
                2,
                1,
                Some(1),
                2,
                repairable("episode-2", FailureKind::Compile),
            ),
        ];
        assert!(
            offered_ids(&world, &renamed, &[recover_fact(1, 2, Observed)]).is_empty(),
            "a second repair would give a node {} repair failures",
            MAX_REPAIR + 1
        );
        // It is the repair failures on the line that close it, not the episode: without the
        // fact that spent the first repair, the lineage still does.
        assert_eq!(offered_ids(&world, &renamed, &[]), ["recover-1"]);

        // The counters the node is stored with decide nothing, either way.
        let mut raised = open.clone();
        raised[0].node.repair_failures_dispatched = 1;
        if let ObservedStatus::RepairableFailure {
            dispatched_repairs, ..
        } = &mut raised[0].node.status
        {
            *dispatched_repairs = 1;
        }
        assert_eq!(offered_ids(&world, &raised, &[]), ["recover-1"]);
    }

    #[test]
    fn the_node_a_dispatch_writes_records_the_counts_its_world_derives_for_it() {
        let world = world_listing(3);
        // The failed node, and the dispatch that repairs it: the fact `settle` completes.
        let failed = stored_node(1, 1, None, 1, repairable("episode-1", FailureKind::Compile));
        let completing = recover_fact(1, 2, Observed);
        let record = |status: ObservedStatus,
                      nodes: &[PersistentSearchNode],
                      facts: &[ExplorationDispatchFact],
                      completing: &ExplorationDispatchFact| {
            let mut written = stored_node(2, 1, Some(1), 2, status);
            written.node.repair_failures_dispatched = 7;
            recorded_with_derived_counts(&world, nodes, facts, completing, written)
        };

        // A repair that is a repairable failure of the same episode: one repair failure
        // more than its parent, and the repair this dispatch just spent on the episode.
        let written = record(
            repairable("episode-1", FailureKind::Compile),
            std::slice::from_ref(&failed),
            &[],
            &completing,
        );
        assert_eq!(written.node.repair_failures_dispatched, 1);
        assert!(matches!(
            written.node.status,
            ObservedStatus::RepairableFailure {
                dispatched_repairs: 1,
                ..
            }
        ));
        // ... of another episode: the same repair failure, and no repair on its episode.
        let written = record(
            repairable("episode-2", FailureKind::Compile),
            std::slice::from_ref(&failed),
            &[],
            &completing,
        );
        assert_eq!(written.node.repair_failures_dispatched, 1);
        assert!(matches!(
            written.node.status,
            ObservedStatus::RepairableFailure {
                dispatched_repairs: 0,
                ..
            }
        ));
        // A repair that is no repairable failure repeats its parent's count and keeps its
        // status as it is, a repairable failure of a kind that cannot be repaired included.
        for status in [
            ObservedStatus::HardFailure,
            ObservedStatus::UsageUncertain,
            ObservedStatus::Valid {
                quality_micros: 600_000,
            },
            repairable("episode-1", FailureKind::Unknown),
        ] {
            let written = record(
                status.clone(),
                std::slice::from_ref(&failed),
                &[],
                &completing,
            );
            assert_eq!(written.node.repair_failures_dispatched, 0, "{status:?}");
            assert_eq!(
                serde_json::to_value(&written.node.status).unwrap(),
                serde_json::to_value(&status).unwrap(),
                "{status:?}"
            );
        }
        // The claimed fact the world still lists is replaced by the completed one, not
        // counted next to it.
        let claimed = recover_fact(1, 2, Claimed);
        let written = record(
            repairable("episode-1", FailureKind::Compile),
            std::slice::from_ref(&failed),
            &[claimed],
            &completing,
        );
        assert!(matches!(
            written.node.status,
            ObservedStatus::RepairableFailure {
                dispatched_repairs: 1,
                ..
            }
        ));

        // A `Deepen` repeats the count of the node it deepens: a repair that succeeded
        // after a repair failure carries it on.
        let repaired = stored_node(
            2,
            1,
            Some(1),
            2,
            repairable("episode-2", FailureKind::Compile),
        );
        let valid = stored_node(
            3,
            1,
            Some(2),
            3,
            ObservedStatus::Valid {
                quality_micros: 800_000,
            },
        );
        let history = [failed.clone(), repaired, valid];
        let facts = [recover_fact(1, 2, Observed), recover_fact(2, 3, Observed)];
        let deepening = deepen_fact(3, 4);
        let mut deepened = stored_node(
            4,
            1,
            Some(3),
            4,
            ObservedStatus::Valid {
                quality_micros: 900_000,
            },
        );
        deepened.node.repair_failures_dispatched = 7;
        let world = world_listing(4);
        let written = recorded_with_derived_counts(&world, &history, &facts, &deepening, deepened);
        assert_eq!(written.node.repair_failures_dispatched, 1);
        // The nodes before it are not touched: only the node that is written carries the
        // counts (the failed node a repair was dispatched on is stored as it was).
        assert!(matches!(
            history[0].node.status,
            ObservedStatus::RepairableFailure {
                dispatched_repairs: 0,
                ..
            }
        ));
        assert_eq!(history[0].node.repair_failures_dispatched, 0);
    }

    /// The claimed dispatch of the `Recover` of node 1, as `run_next` writes it, and the
    /// node `settle` writes for it (`node-world-1-2`) once it ends in `status`.
    async fn settle_a_recover_of_node_1(
        status: ObservedStatus,
    ) -> (
        PersistentSearchNode,
        PersistentSearchNode,
        PersistentSearchNode,
        ExplorationDispatchFact,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("settle.sqlite3"))
            .await
            .unwrap();
        let ctx = Context::new("n", "worker", Role::Worker).unwrap();
        let coordinator = PersistentCoordinator::new(store.clone(), ctx.clone(), "worker").unwrap();
        let failed = stored_node(1, 1, None, 1, repairable("episode-1", FailureKind::Compile));
        let mut world = world_listing(1);
        world.dispatch_ids = vec!["dispatch-recover".into()];
        let mut claimed = recover_fact(1, 2, Claimed);
        claimed.id = "dispatch-recover".into();
        claimed.node_id = None;
        claimed.outcome_reason = None;
        claimed.action_id = "recover-1".into();
        claimed.action_seq = 1_000_003;
        claimed.selected_action = LegalActionV1 {
            action_id: "recover-1".into(),
            action_seq: 1_000_003,
            branch_seq: 1,
            target_depth: 2,
            kind: ActionKindV1::Recover {
                failed_node_seq: 1,
                episode_id: "episode-1".into(),
            },
            estimated_cost_upper_micros: Some(10),
        };
        let mut session = store.session().await.unwrap();
        put_record(
            &mut session,
            &ctx,
            NODE_RECORD_KIND,
            &node_id_for("world-1", 1),
            "worker",
            &failed,
        )
        .await
        .unwrap();
        coordinator
            .settle(
                &mut session,
                LoadedWorld {
                    world,
                    nodes: vec![failed.clone()],
                    facts: vec![claimed.clone()],
                    repair_readiness: vec![true],
                    legal: LegalActionsV1 {
                        schema_version: "rsia.legal_actions.v1".into(),
                        actions: vec![],
                    },
                },
                "dispatch-recover",
                claimed,
                10,
                Settlement {
                    status,
                    evidence: ExplorationEvidenceV1::NotObserved,
                    skill_digest: None,
                    bundle_digest: None,
                    selection_digest: None,
                    class: StepTerminalClass::NoEditSuggestions,
                },
            )
            .await
            .unwrap();
        session.commit().await.unwrap();
        let mut session = store.session().await.unwrap();
        let failed_after: PersistentSearchNode = need_record(
            &mut session,
            &ctx,
            NODE_RECORD_KIND,
            &node_id_for("world-1", 1),
        )
        .await
        .unwrap();
        let written: PersistentSearchNode = need_record(
            &mut session,
            &ctx,
            NODE_RECORD_KIND,
            &node_id_for("world-1", 2),
        )
        .await
        .unwrap();
        let fact = need_dispatch_fact(&mut session, &ctx, "dispatch-recover")
            .await
            .unwrap();
        (failed, failed_after, written, fact)
    }

    #[tokio::test]
    async fn settle_writes_the_derived_counts_on_its_node_and_nothing_on_the_failed_node() {
        // A repair that is a repairable failure of the same episode: one repair failure
        // more than the failed node, and the repair this dispatch just spent on the episode.
        let (failed, failed_after, written, fact) =
            settle_a_recover_of_node_1(repairable("episode-1", FailureKind::Compile)).await;
        assert_eq!(
            serde_json::to_value(&failed_after).unwrap(),
            serde_json::to_value(&failed).unwrap(),
            "the failed node was rewritten"
        );
        assert_eq!(written.node.search_parent_seq, Some(1));
        assert_eq!(written.node.repair_failures_dispatched, 1);
        assert!(matches!(
            written.node.status,
            ObservedStatus::RepairableFailure {
                dispatched_repairs: 1,
                ..
            }
        ));
        assert_eq!(fact.state, Observed);
        assert_eq!(fact.node_id.as_deref(), Some("node-world-1-2"));

        // Of another episode: the same repair failure, and no repair on its episode.
        let (_, _, written, _) =
            settle_a_recover_of_node_1(repairable("episode-2", FailureKind::Compile)).await;
        assert_eq!(written.node.repair_failures_dispatched, 1);
        assert!(matches!(
            written.node.status,
            ObservedStatus::RepairableFailure {
                dispatched_repairs: 0,
                ..
            }
        ));

        // A repair that ends in anything else repeats the failed node's count: none.
        for status in [
            ObservedStatus::HardFailure,
            ObservedStatus::UsageUncertain,
            ObservedStatus::Valid {
                quality_micros: 600_000,
            },
        ] {
            let (failed, failed_after, written, fact) =
                settle_a_recover_of_node_1(status.clone()).await;
            assert_eq!(
                serde_json::to_value(&failed_after).unwrap(),
                serde_json::to_value(&failed).unwrap(),
                "{status:?}: the failed node was rewritten"
            );
            assert_eq!(written.node.repair_failures_dispatched, 0, "{status:?}");
            assert_eq!(
                fact.state,
                if matches!(status, ObservedStatus::UsageUncertain) {
                    Uncertain
                } else {
                    Observed
                },
                "{status:?}"
            );
        }
    }
}
