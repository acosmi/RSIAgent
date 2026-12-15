//! Cross-run evidence, coverage, and routing records. Not a third publishable asset.
use crate::{Error, Result, fingerprint, identifier, text};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::Path;

pub const LEGACY_EVIDENCE_SCHEMA_V2: &str = "rsia.evidence_set.v2";
pub const EVIDENCE_SCHEMA: &str = "rsia.evidence_set.v3";
pub const MAX_DISCOVERED_FILES: usize = 200;
pub const MAX_EXCERPTS: usize = 32;
pub const MAX_HEADER_PROBE_BYTES: usize = 64 * 1024;
pub const MAX_TOTAL_READ_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_EVENT_BYTES: usize = 256 * 1024;
pub const MAX_TOTAL_EXCERPT_BYTES: usize = 128 * 1024;

/// The registered revocation sources (§11.3.1). Registration names the physical
/// wire kind; the storage boundary still verifies the complete source identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevocableSourceKind {
    TrustedRun,
    ImportSource,
}

impl RevocableSourceKind {
    pub const fn physical_kind(self) -> &'static str {
        match self {
            Self::TrustedRun => "run",
            Self::ImportSource => "artifact",
        }
    }

    pub fn from_physical_kind(kind: &str) -> Option<Self> {
        match kind {
            "run" => Some(Self::TrustedRun),
            "artifact" => Some(Self::ImportSource),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskOrigin {
    TrustedRun,
    Synthetic,
    ImportedHistory,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionAttestation {
    TrustedHost,
    UnverifiedImport,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Development,
    Inspection,
    Generation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteClass {
    Procedural,
    ImprovementMethod,
    Preference,
    Environment,
    CapabilityRequest,
    OutOfScope,
    InsufficientOrUnsafe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteStatus {
    ReadyForSkill,
    BlockedFeature,
    InspectPending,
    Diagnostic,
    AdminReview,
    Rejected,
    Quarantined,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceSelection {
    pub roots: Vec<String>,
    pub run_ids: Vec<String>,
    pub purpose: Purpose,
    pub allow_model_excerpts: bool,
}

impl SourceSelection {
    pub fn validate(&self) -> Result<()> {
        if self.roots.is_empty() && self.run_ids.is_empty() {
            return Err(Error::Invalid("source selection is empty".into()));
        }
        for id in &self.run_ids {
            identifier(id)?;
        }
        for root in &self.roots {
            assert_authorized_root(root)?;
        }
        Ok(())
    }
}

/// Splits `path` into its normalised components. Only absolute paths made of plain
/// components are accepted: relative paths, `.`/`..` components, empty components
/// (`//x`) and NUL bytes are malformed (`Error::Invalid`). A single trailing `/` is
/// tolerated only for roots. The filesystem root `/` yields an empty component list.
fn normalized_components(path: &str, is_root: bool) -> Result<Vec<&str>> {
    if path.is_empty() || path.contains('\0') {
        return Err(Error::Invalid("invalid path".into()));
    }
    if !Path::new(path).is_absolute() || !path.starts_with('/') {
        return Err(Error::Invalid("path must be absolute".into()));
    }
    let mut body = &path[1..];
    if is_root && body.ends_with('/') {
        body = &body[..body.len() - 1];
    }
    if is_root && body.is_empty() {
        return Ok(Vec::new());
    }
    let components: Vec<&str> = body.split('/').collect();
    if components
        .iter()
        .any(|component| component.is_empty() || *component == "." || *component == "..")
    {
        return Err(Error::Invalid("invalid path".into()));
    }
    Ok(components)
}

fn reject_log_command(path: &str) -> Result<()> {
    if path.contains('\n') || path.contains("sudo ") {
        return Err(Error::Invalid(
            "log command is data, not a new source".into(),
        ));
    }
    Ok(())
}

/// A per-user home directory shape (`/Users/<name>`, `/home/<name>`) or one of its
/// ancestors. This floor applies regardless of `HOME`, so an unset or attacker-chosen
/// `HOME` cannot re-open a whole-home scan.
fn is_home_shape(components: &[&str]) -> bool {
    matches!(
        components,
        ["Users"] | ["home"] | ["Users", _] | ["home", _]
    )
}

/// Refuses the filesystem root, the current home directory (`HOME`, compared
/// component-wise without resolving symlinks), any ancestor of it, and any
/// `/Users/<name>` or `/home/<name>` shaped directory. `path` must already be a
/// normalised absolute path; malformed input is `Error::Invalid`.
pub fn assert_not_whole_home_scan(path: &str) -> Result<()> {
    let components = normalized_components(path, true)?;
    if components.is_empty() || is_home_shape(&components) {
        return Err(Error::Forbidden);
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = home.to_string_lossy();
        if let Ok(home_components) = normalized_components(&home, true)
            && !home_components.is_empty()
            && components.len() <= home_components.len()
            && home_components[..components.len()] == components[..]
        {
            return Err(Error::Forbidden);
        }
    }
    Ok(())
}

/// A source root must be an absolute, normalised directory path (a single trailing
/// `/` is tolerated) that is not the filesystem root, a home directory, or an
/// ancestor of one.
pub fn assert_authorized_root(root: &str) -> Result<()> {
    normalized_components(root, true)?;
    assert_not_whole_home_scan(root)?;
    reject_log_command(root)
}

/// A source path must be an absolute, normalised path (no `.`/`..`/empty components,
/// no trailing `/`) whose components extend some root's components by at least one
/// component. Malformed paths are `Error::Invalid`; paths outside every root are
/// `Error::Forbidden`. A malformed root never authorizes anything.
pub fn assert_authorized_path(path: &str, roots: &[String]) -> Result<()> {
    let components = normalized_components(path, false)?;
    let authorized = roots.iter().any(|root| {
        normalized_components(root, true).is_ok_and(|root_components| {
            !root_components.is_empty()
                && components.len() > root_components.len()
                && components[..root_components.len()] == root_components[..]
        })
    });
    if !authorized {
        return Err(Error::Forbidden);
    }
    reject_log_command(path)
}

/// Frozen coverage wire used by both historical import results. Missing
/// parameter counts are unknown, never zero. This type has no completion gate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegacySourceCoverageV2 {
    pub discovery_exhausted: bool,
    pub files_known: bool,
    pub bytes_read: u64,
    pub parsed_ok: u64,
    pub parsed_fail: u64,
    pub permission_denied: u64,
    pub missing: u64,
    pub unsupported_format: u64,
    pub zero_records: u64,
    pub event_truncated: u64,
    pub char_truncated: u64,
    pub excerpt_truncated: u64,
    pub outbound_truncated: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceCoverage {
    pub discovery_exhausted: bool,
    pub files_known: bool,
    pub bytes_read: u64,
    pub parsed_ok: u64,
    pub parsed_fail: u64,
    pub permission_denied: u64,
    pub missing: u64,
    pub unsupported_format: u64,
    pub zero_records: u64,
    pub event_truncated: u64,
    pub char_truncated: u64,
    pub parameter_truncated_events: u64,
    pub parameter_truncated_bytes: u64,
    pub excerpt_truncated: u64,
    pub outbound_truncated: u64,
    /// The original event exceeded the byte budget. This is a resource
    /// observation, not a claim that normalized content was shortened.
    pub raw_event_span_limit_hit: bool,
}

impl SourceCoverage {
    pub fn complete(&self) -> bool {
        self.discovery_exhausted
            && self.files_known
            && self.parsed_fail == 0
            && self.permission_denied == 0
            && self.missing == 0
            && self.unsupported_format == 0
            && self.zero_records == 0
            && self.event_truncated == 0
            && self.char_truncated == 0
            && self.parameter_truncated_events == 0
            && self.parameter_truncated_bytes == 0
            && self.excerpt_truncated == 0
            && self.outbound_truncated == 0
            && !self.raw_event_span_limit_hit
    }

    pub fn as_label(&self) -> &'static str {
        if self.complete() {
            "complete"
        } else {
            "partial"
        }
    }
}

/// Complete coverage carrier (§6.3, v4.5 Q-43): parameter truncation is counted
/// apart from event and character truncation. Preserve this exact wire for
/// Native v1 declarations and historical v2 reader statistics.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TraceCoverage {
    pub discovery_exhausted: bool,
    pub files_known: bool,
    pub bytes_read: u64,
    pub parsed_ok: u64,
    pub parsed_fail: u64,
    pub permission_denied: u64,
    pub missing: u64,
    pub unsupported_format: u64,
    pub zero_records: u64,
    pub events_seen: u64,
    pub events_exported: u64,
    pub events_filtered: u64,
    pub event_truncated: u64,
    pub char_truncated: u64,
    pub parameter_truncated_events: u64,
    pub parameter_truncated_bytes: u64,
    pub excerpt_truncated: u64,
    pub outbound_truncated: u64,
}

impl TraceCoverage {
    /// An unknown denominator, any failure or any truncation keeps it partial.
    pub fn complete(&self) -> bool {
        self.discovery_exhausted
            && self.files_known
            && self.parsed_fail == 0
            && self.permission_denied == 0
            && self.missing == 0
            && self.unsupported_format == 0
            && self.zero_records == 0
            && self.event_truncated == 0
            && self.char_truncated == 0
            && self.parameter_truncated_events == 0
            && self.parameter_truncated_bytes == 0
            && self.excerpt_truncated == 0
            && self.outbound_truncated == 0
    }

    /// Boundary check of an exporter's declaration: it exported exactly the
    /// events present, and seen = exported + filtered + truncated without overflow.
    pub fn validate_declared(&self, exported: u64) -> Result<()> {
        let seen = self
            .events_exported
            .checked_add(self.events_filtered)
            .and_then(|count| count.checked_add(self.event_truncated));
        if self.events_exported != exported || seen != Some(self.events_seen) {
            return Err(Error::Invalid(
                "inconsistent coverage for rsia.trace".into(),
            ));
        }
        Ok(())
    }
}

/// The v3 reader observes the raw event span independently of the three
/// truncation classes. Keep its extra field mandatory and its wire closed:
/// Native v1 headers and legacy v2 records neither supply nor accept it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportTraceCoverageV3 {
    pub discovery_exhausted: bool,
    pub files_known: bool,
    pub bytes_read: u64,
    pub parsed_ok: u64,
    pub parsed_fail: u64,
    pub permission_denied: u64,
    pub missing: u64,
    pub unsupported_format: u64,
    pub zero_records: u64,
    pub events_seen: u64,
    pub events_exported: u64,
    pub events_filtered: u64,
    pub event_truncated: u64,
    pub char_truncated: u64,
    pub parameter_truncated_events: u64,
    pub parameter_truncated_bytes: u64,
    pub excerpt_truncated: u64,
    pub outbound_truncated: u64,
    pub raw_event_span_limit_hit: bool,
}

impl ImportTraceCoverageV3 {
    // Reuse the trace equation without projecting a v3 record to an old
    // wire on a read or exposing a separate, less conservative public gate.
    fn trace_counts(&self) -> TraceCoverage {
        TraceCoverage {
            discovery_exhausted: self.discovery_exhausted,
            files_known: self.files_known,
            bytes_read: self.bytes_read,
            parsed_ok: self.parsed_ok,
            parsed_fail: self.parsed_fail,
            permission_denied: self.permission_denied,
            missing: self.missing,
            unsupported_format: self.unsupported_format,
            zero_records: self.zero_records,
            events_seen: self.events_seen,
            events_exported: self.events_exported,
            events_filtered: self.events_filtered,
            event_truncated: self.event_truncated,
            char_truncated: self.char_truncated,
            parameter_truncated_events: self.parameter_truncated_events,
            parameter_truncated_bytes: self.parameter_truncated_bytes,
            excerpt_truncated: self.excerpt_truncated,
            outbound_truncated: self.outbound_truncated,
        }
    }

    pub fn complete(&self) -> bool {
        !self.raw_event_span_limit_hit && self.trace_counts().complete()
    }

    pub fn validate_declared(&self, exported: u64) -> Result<()> {
        self.trace_counts().validate_declared(exported)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceMember {
    pub source_id: String,
    pub content_digest: String,
    pub task_origin: TaskOrigin,
    pub execution_attestation: ExecutionAttestation,
    pub purpose: Purpose,
}

impl EvidenceMember {
    pub fn validate(&self) -> Result<()> {
        identifier(&self.source_id)?;
        identifier(&self.content_digest)?;
        Ok(())
    }
}

/// New byte-binding check only. The historical member/set validators retain
/// their identifier-only contract; the caller establishes source authority.
pub fn verify_evidence_member_content_v3(
    member: &EvidenceMember,
    actual_bytes: &[u8],
) -> Result<()> {
    member.validate()?;
    import_material_digest(&member.content_digest)
        .map_err(|_| Error::Invalid("invalid evidence SHA-256 digest".into()))?;
    if member.content_digest != crate::hash(actual_bytes) {
        return Err(Error::Conflict("evidence_content_digest_mismatch".into()));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceSet<C = SourceCoverage> {
    pub schema_version: String,
    pub id: String,
    pub members: Vec<EvidenceMember>,
    pub coverage: C,
    pub independent_clusters: BTreeSet<String>,
    pub digest: String,
}

// The digest must be checked on the original wire. In particular a v2
// evidence set is never rebuilt with a v3 schema or synthesized counters.
impl<C: Serialize + Clone> EvidenceSet<C> {
    fn validate_wire(&self, expected: &str) -> Result<()> {
        if self.schema_version != expected || self.members.is_empty() {
            return Err(Error::Conflict("import evidence identity mismatch".into()));
        }
        identifier(&self.id)?;
        for member in &self.members {
            member.validate()?;
        }
        let mut unsigned = self.clone();
        unsigned.digest.clear();
        if fingerprint(&unsigned)? != self.digest {
            return Err(Error::Conflict("import evidence identity mismatch".into()));
        }
        Ok(())
    }
}

impl EvidenceSet<LegacySourceCoverageV2> {
    pub fn validate_legacy(&self) -> Result<()> {
        self.validate_wire(LEGACY_EVIDENCE_SCHEMA_V2)
    }
}

impl EvidenceSet {
    pub fn validate_current(&self) -> Result<()> {
        self.validate_wire(EVIDENCE_SCHEMA)
    }

    pub fn build(
        id: impl Into<String>,
        members: Vec<EvidenceMember>,
        coverage: SourceCoverage,
        clusters: BTreeSet<String>,
    ) -> Result<Self> {
        let id = id.into();
        identifier(&id)?;
        if members.is_empty() {
            return Err(Error::Invalid("evidence set needs members".into()));
        }
        for m in &members {
            m.validate()?;
        }
        let mut set = Self {
            schema_version: EVIDENCE_SCHEMA.into(),
            id,
            members,
            coverage,
            independent_clusters: clusters,
            digest: String::new(),
        };
        set.digest = fingerprint(&set)?;
        Ok(set)
    }

    pub fn contains_source(&self, source_id: &str) -> bool {
        self.members.iter().any(|m| m.source_id == source_id)
    }
}

/// Immutable locator binding source object digest, byte/event range, and excerpt digest (§5.6, §6.3).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EvidenceLocator {
    pub source_id: String,
    pub source_digest: String,
    pub byte_start: usize,
    pub byte_end: usize,
    pub event_index: usize,
    pub excerpt_digest: String,
}

impl EvidenceLocator {
    pub fn build(
        source_id: impl Into<String>,
        source_digest: impl Into<String>,
        byte_start: usize,
        byte_end: usize,
        event_index: usize,
        excerpt_digest: impl Into<String>,
    ) -> Result<Self> {
        let source_id = source_id.into();
        let source_digest = source_digest.into();
        let excerpt_digest = excerpt_digest.into();
        identifier(&source_id)?;
        identifier(&source_digest)?;
        identifier(&excerpt_digest)?;
        if byte_start > byte_end {
            return Err(Error::Invalid("invalid byte range".into()));
        }
        Ok(Self {
            source_id,
            source_digest,
            byte_start,
            byte_end,
            event_index,
            excerpt_digest,
        })
    }

    /// Verifies source digest and extracts excerpt. Returns Error::Conflict("source_changed")
    /// if the source file changed between probe and read (§6.3, V056).
    pub fn verify_and_extract<'a>(&self, current_source_bytes: &'a [u8]) -> Result<&'a [u8]> {
        let current_digest = crate::hash(current_source_bytes);
        if current_digest != self.source_digest {
            return Err(Error::Conflict("source_changed".into()));
        }
        let excerpt = current_source_bytes
            .get(self.byte_start..self.byte_end)
            .ok_or_else(|| Error::Invalid("offset out of bounds".into()))?;
        let excerpt_digest = crate::hash(excerpt);
        if excerpt_digest != self.excerpt_digest {
            return Err(Error::Conflict("excerpt_digest_mismatch".into()));
        }
        Ok(excerpt)
    }
}

/// New strict-format check before the existing byte/range extractor. Historical
/// `build` and `verify_and_extract` error ordering remains unchanged.
pub fn verify_evidence_locator_content_v3<'a>(
    locator: &EvidenceLocator,
    actual_bytes: &'a [u8],
) -> Result<&'a [u8]> {
    for digest in [&locator.source_digest, &locator.excerpt_digest] {
        import_material_digest(digest)
            .map_err(|_| Error::Invalid("invalid evidence SHA-256 digest".into()))?;
    }
    locator.verify_and_extract(actual_bytes)
}

/// Aggregate summary of forensic history across sources (§5.6, §6.3).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AggregateSummary<C = SourceCoverage> {
    pub total_sources: usize,
    pub total_events: usize,
    pub tool_calls_count: usize,
    pub failure_count: usize,
    pub unique_clusters: usize,
    pub counter_examples: Vec<String>,
    pub coverage: C,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pattern {
    pub id: String,
    pub class: RouteClass,
    pub hypothesis: String,
    pub supporting: Vec<String>,
    pub counter_refs: Vec<String>,
    pub evidence_set_id: String,
}

impl Pattern {
    pub fn validate(&self) -> Result<()> {
        identifier(&self.id)?;
        identifier(&self.evidence_set_id)?;
        text(&self.hypothesis, "hypothesis", 4096)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoutingDecision {
    pub pattern_id: String,
    pub class: RouteClass,
    pub consumer: String,
    pub status: RouteStatus,
    pub reason: String,
}

pub fn route(class: RouteClass, meta_enabled: bool) -> RoutingDecision {
    let (consumer, status, reason) = match class {
        RouteClass::Procedural => (
            "skill_generator",
            RouteStatus::ReadyForSkill,
            "reusable method",
        ),
        RouteClass::ImprovementMethod if meta_enabled => (
            "improver_job",
            RouteStatus::ReadyForSkill,
            "improvement method",
        ),
        RouteClass::ImprovementMethod => (
            "inspect",
            RouteStatus::BlockedFeature,
            "E14 consumer not enabled",
        ),
        RouteClass::Preference => (
            "inspect",
            RouteStatus::InspectPending,
            "preference is not auto-applied",
        ),
        RouteClass::Environment => (
            "inspect",
            RouteStatus::Diagnostic,
            "environment failure is not a skill",
        ),
        RouteClass::CapabilityRequest => (
            "inspect",
            RouteStatus::AdminReview,
            "capability request is not authorization",
        ),
        RouteClass::OutOfScope => (
            "inspect",
            RouteStatus::Rejected,
            "out of current authorized scope",
        ),
        RouteClass::InsufficientOrUnsafe => (
            "inspect",
            RouteStatus::Quarantined,
            "insufficient or unsafe evidence",
        ),
    };
    RoutingDecision {
        pattern_id: String::new(),
        class,
        consumer: consumer.into(),
        status,
        reason: reason.into(),
    }
}

pub fn cluster_retries(source_family: &str, retries: usize) -> String {
    format!("{source_family}:{retries}")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelEvidenceRequest {
    pub evidence_set_id: String,
    pub source_ids: Vec<String>,
    pub excerpts: Vec<String>,
}

impl ModelEvidenceRequest {
    pub fn from_set(set: &EvidenceSet, excerpts: Vec<String>) -> Result<Self> {
        set.validate_current()?;
        if set.members.len() < 2 || set.independent_clusters.len() < 2 {
            return Err(Error::Invalid(
                "generator request needs at least two authorized independent sources".into(),
            ));
        }
        if excerpts.len() > MAX_EXCERPTS {
            return Err(Error::Invalid("too many excerpts".into()));
        }
        Ok(Self {
            evidence_set_id: set.id.clone(),
            source_ids: set.members.iter().map(|m| m.source_id.clone()).collect(),
            excerpts,
        })
    }
}

pub fn invalidate_jobs_if_source_revoked(
    set: &EvidenceSet,
    revoked: &str,
    pending: &[String],
) -> Result<Vec<String>> {
    if !set.contains_source(revoked) {
        return Ok(Vec::new());
    }
    if pending.is_empty() {
        return Ok(Vec::new());
    }
    Ok(pending.to_vec())
}

pub const LEGACY_IMPORT_RESULT_SCHEMA_V1: &str = "rsia.e16.import_result.v1";
pub const IMPORT_RESULT_SCHEMA_V2: &str = "rsia.e16.import_result.v2";
pub const IMPORT_READER_SET_V2: &str = "rsia.e16.reader_set.v2";
pub const IMPORT_NORMALIZATION_V2: &str = "rsia.e16.import_normalization.v2";
pub const IMPORT_RESULT_SCHEMA_V3: &str = "rsia.e16.import_result.v3";
pub const IMPORT_READER_SET_V3: &str = "rsia.e16.reader_set.v3";
pub const IMPORT_NORMALIZATION_V3: &str = "rsia.e16.import_normalization.v3";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportResultVersion {
    pub schema_version: &'static str,
    pub introduced_change: &'static str,
    pub retains_judge: bool,
}

/// Reviewed table (§5.1.1). Only the current reader recomputes derived
/// content. A known historical format is distinct from an unknown version.
pub const IMPORT_RESULT_VERSIONS: [ImportResultVersion; 3] = [
    ImportResultVersion {
        schema_version: LEGACY_IMPORT_RESULT_SCHEMA_V1,
        introduced_change: "PR44 readers: Native schema/role fallback to user and internal authority alias",
        retains_judge: false,
    },
    ImportResultVersion {
        schema_version: IMPORT_RESULT_SCHEMA_V2,
        introduced_change: "AG-148 strict Native reader (reader_set.v2) and normalization.v2",
        retains_judge: false,
    },
    ImportResultVersion {
        schema_version: IMPORT_RESULT_SCHEMA_V3,
        introduced_change: "AG-212 independent source, content and parameter truncation (Q-64)",
        retains_judge: true,
    },
];

/// Historical v1 result identity: the selection id alone.
pub fn legacy_import_result_id_v1(selection_id: &str) -> String {
    format!("e16res-{}", &crate::hash(selection_id.as_bytes())[..24])
}

/// Frozen v2 identity, also used to locate the v3 predecessor.
pub fn import_result_id_v2(selection_id: &str, selection_input_digest: &str) -> Result<String> {
    let digest = fingerprint(&(
        IMPORT_RESULT_SCHEMA_V2,
        IMPORT_READER_SET_V2,
        IMPORT_NORMALIZATION_V2,
        selection_id,
        selection_input_digest,
    ))?;
    Ok(format!("e16res-{}", &digest[..24]))
}

/// A new result never overwrites the v1/v2 rows for the same selection.
pub fn import_result_id_v3(selection_id: &str, selection_input_digest: &str) -> Result<String> {
    let digest = fingerprint(&(
        IMPORT_RESULT_SCHEMA_V3,
        IMPORT_READER_SET_V3,
        IMPORT_NORMALIZATION_V3,
        selection_id,
        selection_input_digest,
    ))?;
    Ok(format!("e16res-{}", &digest[..24]))
}

/// E16 object identity. Every variant names an `artifact`, never a trusted run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImportArtifactSchema {
    #[serde(rename = "rsia.e16.source_selection.v1")]
    SourceSelection,
    #[serde(rename = "rsia.e16.import_source.v1")]
    ImportSource,
    /// The current result version, the only one a new material request names.
    #[serde(rename = "rsia.e16.import_result.v3")]
    ImportResult,
    #[serde(rename = "rsia.e16.import_result.v2")]
    LegacyImportResultV2,
    /// Statically readable history; refused as input of any new derivation.
    #[serde(rename = "rsia.e16.import_result.v1")]
    LegacyImportResultV1,
}

impl ImportArtifactSchema {
    pub fn storage_kind(self) -> &'static str {
        "artifact"
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SourceSelection => "rsia.e16.source_selection.v1",
            Self::ImportSource => "rsia.e16.import_source.v1",
            Self::ImportResult => IMPORT_RESULT_SCHEMA_V3,
            Self::LegacyImportResultV2 => IMPORT_RESULT_SCHEMA_V2,
            Self::LegacyImportResultV1 => LEGACY_IMPORT_RESULT_SCHEMA_V1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportArtifactRef {
    pub schema: ImportArtifactSchema,
    pub id: String,
    /// Fingerprint of the entire typed persisted object, not its raw blob.
    pub object_digest: String,
}

fn import_material_digest(value: &str) -> Result<()> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(Error::Invalid("invalid import material SHA-256".into()));
    }
    Ok(())
}

impl ImportArtifactRef {
    pub fn validate(&self) -> Result<()> {
        identifier(&self.id)?;
        let prefix = match self.schema {
            ImportArtifactSchema::SourceSelection => "e16sel-",
            ImportArtifactSchema::ImportSource => "e16src-",
            ImportArtifactSchema::ImportResult
            | ImportArtifactSchema::LegacyImportResultV2
            | ImportArtifactSchema::LegacyImportResultV1 => "e16res-",
        };
        if self.id.strip_prefix(prefix).is_none_or(|suffix| {
            suffix.len() != 24
                || !suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        }) {
            return Err(Error::Invalid("expected opaque import artifact id".into()));
        }
        import_material_digest(&self.object_digest)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportedSourceBinding {
    pub artifact: ImportArtifactRef,
    /// Registered immutable raw digest. Unreadable sources remain dependencies;
    /// this field alone does not claim that they parsed or executed successfully.
    pub raw_digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportEventKey {
    pub source_id: String,
    pub event_index: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportMaterialReadRequest {
    pub result: ImportArtifactRef,
    pub events: Vec<ImportEventKey>,
}

impl ImportMaterialReadRequest {
    pub fn validate(&self) -> Result<()> {
        self.result.validate()?;
        if matches!(
            self.result.schema,
            ImportArtifactSchema::LegacyImportResultV1 | ImportArtifactSchema::LegacyImportResultV2
        ) {
            return Err(Error::Conflict("import_result_legacy".into()));
        }
        if self.result.schema != ImportArtifactSchema::ImportResult
            || self.events.len() > MAX_EXCERPTS
        {
            return Err(Error::Invalid(
                "invalid local import material selection".into(),
            ));
        }
        let mut keys = BTreeSet::new();
        for key in &self.events {
            identifier(&key.source_id)?;
            if !keys.insert(key) {
                return Err(Error::Invalid("duplicate import event key".into()));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportedMaterialExcerpt {
    pub source_id: String,
    pub event_index: usize,
    pub byte_start: usize,
    pub byte_end: usize,
    pub raw_fragment_digest: String,
    /// Digest of the normalized content reconstructed with the pinned reader
    /// and the original import's event limit, before this local projection.
    pub normalized_content_digest: String,
    pub content_digest: String,
    pub role: String,
    pub kind: String,
    pub content: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportMaterialCursor {
    pub event: ImportEventKey,
    /// UTF-8 byte offset in the reconstructed normalized content. Informational:
    /// this API does not accept offsets or promise resumable pagination.
    pub byte_offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportProjectionCoverage {
    pub requested_events: usize,
    pub returned_excerpts: usize,
    pub serialized_excerpt_bytes: usize,
    pub partial: bool,
    pub next: Option<ImportMaterialCursor>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportMaterialPrivacyStatus {
    Unreviewed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportMaterialDispatchPolicy {
    NoModelDispatch,
}

/// Local data snapshot, not an outbound, execution, or future-use authority.
/// Every future consumer must reload live sources and independently authorize use.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportedDevelopmentMaterial {
    pub namespace: String,
    pub revoke_watermark: u64,
    pub result: ImportArtifactRef,
    pub selection: ImportArtifactRef,
    pub sources: Vec<ImportedSourceBinding>,
    pub evidence_set_id: String,
    pub evidence_digest: String,
    pub aggregate_summary: AggregateSummary,
    pub independent_cluster_count: usize,
    pub excerpts: Vec<ImportedMaterialExcerpt>,
    pub projection_coverage: ImportProjectionCoverage,
    pub digest: String,
    pub task_origin: TaskOrigin,
    pub execution_attestation: ExecutionAttestation,
    pub purpose: Purpose,
    pub privacy_status: ImportMaterialPrivacyStatus,
    pub dispatch_policy: ImportMaterialDispatchPolicy,
}

impl ImportedDevelopmentMaterial {
    /// Shape and deterministic binding only; this is not a live storage gate.
    pub fn validate(&self) -> Result<()> {
        identifier(&self.namespace)?;
        identifier(&self.evidence_set_id)?;
        import_material_digest(&self.evidence_digest)?;
        self.result.validate()?;
        self.selection.validate()?;
        if self.result.schema != ImportArtifactSchema::ImportResult
            || self.selection.schema != ImportArtifactSchema::SourceSelection
            || self.sources.is_empty()
            || self.sources.len() > MAX_DISCOVERED_FILES
            || self.task_origin != TaskOrigin::ImportedHistory
            || self.execution_attestation != ExecutionAttestation::UnverifiedImport
            || self.purpose != Purpose::Development
            || self.independent_cluster_count != self.aggregate_summary.unique_clusters
            || self.aggregate_summary.total_sources > self.sources.len()
        {
            return Err(Error::Invalid(
                "invalid local imported material identity".into(),
            ));
        }
        let mut source_ids = BTreeSet::new();
        for source in &self.sources {
            source.artifact.validate()?;
            import_material_digest(&source.raw_digest)?;
            if source.artifact.schema != ImportArtifactSchema::ImportSource
                || !source_ids.insert(source.artifact.id.as_str())
            {
                return Err(Error::Invalid(
                    "invalid import material source closure".into(),
                ));
            }
        }
        let coverage = &self.projection_coverage;
        let bytes = serde_json::to_vec(&self.excerpts)
            .map_err(|_| Error::Internal)?
            .len();
        if coverage.requested_events > MAX_EXCERPTS
            || self.excerpts.len() > coverage.requested_events
            || coverage.returned_excerpts != self.excerpts.len()
            || coverage.serialized_excerpt_bytes != bytes
            || bytes > MAX_TOTAL_EXCERPT_BYTES
            || coverage.partial != coverage.next.is_some()
            || (!coverage.partial
                && (self.excerpts.len() != coverage.requested_events
                    || self.excerpts.iter().any(|excerpt| excerpt.truncated)))
        {
            return Err(Error::Invalid("invalid import projection coverage".into()));
        }
        let mut keys = BTreeSet::new();
        for excerpt in &self.excerpts {
            if !source_ids.contains(excerpt.source_id.as_str())
                || excerpt.byte_start >= excerpt.byte_end
                || !keys.insert((excerpt.source_id.as_str(), excerpt.event_index))
            {
                return Err(Error::Invalid(
                    "invalid import material excerpt binding".into(),
                ));
            }
            import_material_digest(&excerpt.raw_fragment_digest)?;
            import_material_digest(&excerpt.normalized_content_digest)?;
            import_material_digest(&excerpt.content_digest)?;
            if crate::hash(excerpt.content.as_bytes()) != excerpt.content_digest
                || (!excerpt.truncated
                    && excerpt.content_digest != excerpt.normalized_content_digest)
            {
                return Err(Error::Invalid(
                    "import material content digest mismatch".into(),
                ));
            }
        }
        if coverage
            .next
            .as_ref()
            .is_some_and(|cursor| !source_ids.contains(cursor.event.source_id.as_str()))
        {
            return Err(Error::Invalid("invalid import material cursor".into()));
        }
        import_material_digest(&self.digest)?;
        let mut unsigned = self.clone();
        unsigned.digest.clear();
        if fingerprint(&unsigned)? != self.digest {
            return Err(Error::Invalid("import material digest mismatch".into()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn q03_registered_revocable_kinds_keep_existing_physical_wire() {
        use super::RevocableSourceKind;
        assert_eq!(RevocableSourceKind::TrustedRun.physical_kind(), "run");
        assert_eq!(
            RevocableSourceKind::ImportSource.physical_kind(),
            "artifact"
        );
        for kind in ["run", "artifact"] {
            assert_eq!(
                RevocableSourceKind::from_physical_kind(kind)
                    .unwrap()
                    .physical_kind(),
                kind
            );
        }
        for kind in ["import_source", "candidate", "unknown"] {
            assert_eq!(RevocableSourceKind::from_physical_kind(kind), None);
        }
    }

    use super::*;

    fn member(id: &str, origin: TaskOrigin, att: ExecutionAttestation) -> EvidenceMember {
        EvidenceMember {
            source_id: id.into(),
            content_digest: format!("{id}d"),
            task_origin: origin,
            execution_attestation: att,
            purpose: Purpose::Generation,
        }
    }

    #[test]
    fn old_member_and_set_keep_identifier_only_content_values() {
        let member = member(
            "run1",
            TaskOrigin::TrustedRun,
            ExecutionAttestation::TrustedHost,
        );
        member.validate().unwrap();
        assert_eq!(member.content_digest, "run1d");
        let set = EvidenceSet::build(
            "legacy-set",
            vec![member.clone()],
            SourceCoverage::default(),
            BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(set.members[0].content_digest, "run1d");
        let before = serde_json::to_vec(&set).unwrap();
        assert!(verify_evidence_member_content_v3(&member, b"unbound body").is_err());
        assert_eq!(serde_json::to_vec(&set).unwrap(), before);
    }

    #[test]
    fn old_locator_retains_source_then_range_then_excerpt_error_order() {
        let raw = b"actual evidence";
        let mut locator =
            EvidenceLocator::build("source", "source-name", 0, 100, 0, "excerpt-name").unwrap();
        assert!(
            matches!(locator.verify_and_extract(raw), Err(Error::Conflict(message)) if message == "source_changed")
        );
        locator.source_digest = crate::hash(raw);
        assert!(
            matches!(locator.verify_and_extract(raw), Err(Error::Invalid(message)) if message == "offset out of bounds")
        );
        locator.byte_end = 6;
        assert!(
            matches!(locator.verify_and_extract(raw), Err(Error::Conflict(message)) if message == "excerpt_digest_mismatch")
        );
        locator.excerpt_digest = crate::hash(b"actual");
        assert_eq!(locator.verify_and_extract(raw).unwrap(), b"actual");
        assert!(
            matches!(EvidenceLocator::build("source", "s", 2, 1, 0, "e"),
            Err(Error::Invalid(message)) if message == "invalid byte range")
        );
    }

    #[test]
    fn member_checks_actual_bytes_and_preserves_legal_wire() {
        let raw = b"actual evidence\r\n";
        let member = EvidenceMember {
            source_id: "run-raw".into(),
            content_digest: "f1aeb0ed7c71e897b463876cf96f46ab71583530ddf633c0e69f21336eba83c8"
                .into(),
            task_origin: TaskOrigin::TrustedRun,
            execution_attestation: ExecutionAttestation::TrustedHost,
            purpose: Purpose::Development,
        };
        verify_evidence_member_content_v3(&member, raw).unwrap();
        assert_eq!(
            serde_json::to_string(&member).unwrap(),
            r#"{"source_id":"run-raw","content_digest":"f1aeb0ed7c71e897b463876cf96f46ab71583530ddf633c0e69f21336eba83c8","task_origin":"trusted_run","execution_attestation":"trusted_host","purpose":"development"}"#
        );
        for wrong_raw in [
            b"other actual evidence\r\n".as_slice(),
            b"actual evidence\n".as_slice(),
        ] {
            assert!(matches!(
                verify_evidence_member_content_v3(&member, wrong_raw),
                Err(Error::Conflict(message)) if message == "evidence_content_digest_mismatch"
            ));
        }
        let mut malformed = member.clone();
        malformed.content_digest = "readable_content_name".into();
        assert!(matches!(
            verify_evidence_member_content_v3(&malformed, raw),
            Err(Error::Invalid(_))
        ));
        malformed.content_digest = crate::hash(b"other actual evidence\r\n");
        assert!(matches!(
            verify_evidence_member_content_v3(&malformed, raw),
            Err(Error::Conflict(message)) if message == "evidence_content_digest_mismatch"
        ));
        // Historical bytes remain readable data, without a current content proof.
        let historical = serde_json::to_string(&member).unwrap().replace(
            "f1aeb0ed7c71e897b463876cf96f46ab71583530ddf633c0e69f21336eba83c8",
            "readable_content_name",
        );
        let historical: EvidenceMember = serde_json::from_str(&historical).unwrap();
        assert!(matches!(
            verify_evidence_member_content_v3(&historical, raw),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn locator_keeps_source_excerpt_and_range_guards() {
        let raw = b"actual evidence\r\n";
        let locator =
            EvidenceLocator::build("run-raw", crate::hash(raw), 0, 6, 0, crate::hash(b"actual"))
                .unwrap();
        assert_eq!(
            verify_evidence_locator_content_v3(&locator, raw).unwrap(),
            b"actual"
        );
        let mut changed = locator.clone();
        changed.source_digest = crate::hash(b"other actual evidence\r\n");
        assert!(matches!(
            verify_evidence_locator_content_v3(&changed, raw),
            Err(Error::Conflict(message)) if message == "source_changed"
        ));
        changed = locator.clone();
        changed.excerpt_digest = crate::hash(b"other");
        assert!(matches!(
            verify_evidence_locator_content_v3(&changed, raw),
            Err(Error::Conflict(message)) if message == "excerpt_digest_mismatch"
        ));
        changed = locator.clone();
        changed.byte_end = raw.len() + 1;
        assert!(matches!(
            verify_evidence_locator_content_v3(&changed, raw),
            Err(Error::Invalid(message)) if message == "offset out of bounds"
        ));
        for source_fault in [true, false] {
            changed = locator.clone();
            if source_fault {
                changed.source_digest = "readable_source".into();
            } else {
                changed.excerpt_digest = "readable_excerpt".into();
            }
            assert!(matches!(
                verify_evidence_locator_content_v3(&changed, raw),
                Err(Error::Invalid(_))
            ));
        }
        assert!(matches!(
            EvidenceLocator::build("run-raw", crate::hash(raw), 7, 6, 0, crate::hash(b"")),
            Err(Error::Invalid(message)) if message == "invalid byte range"
        ));
    }

    #[test]
    fn two_runs_enter_generator_request() {
        let set = EvidenceSet::build(
            "es1",
            vec![
                member(
                    "run1",
                    TaskOrigin::TrustedRun,
                    ExecutionAttestation::TrustedHost,
                ),
                member(
                    "run2",
                    TaskOrigin::TrustedRun,
                    ExecutionAttestation::TrustedHost,
                ),
            ],
            SourceCoverage::default(),
            ["c1".into(), "c2".into()].into(),
        )
        .unwrap();
        let req = ModelEvidenceRequest::from_set(&set, vec!["e1".into()]).unwrap();
        assert_eq!(req.source_ids.len(), 2);
    }

    #[test]
    fn single_run_is_not_cross_task() {
        let set = EvidenceSet::build(
            "es1",
            vec![member(
                "run1",
                TaskOrigin::TrustedRun,
                ExecutionAttestation::TrustedHost,
            )],
            SourceCoverage::default(),
            ["c1".into()].into(),
        )
        .unwrap();
        assert!(ModelEvidenceRequest::from_set(&set, vec![]).is_err());
    }

    #[test]
    fn copied_sources_in_one_cluster_are_not_cross_task_evidence() {
        let set = EvidenceSet::build(
            "es1",
            vec![
                member(
                    "copy1",
                    TaskOrigin::ImportedHistory,
                    ExecutionAttestation::UnverifiedImport,
                ),
                member(
                    "copy2",
                    TaskOrigin::ImportedHistory,
                    ExecutionAttestation::UnverifiedImport,
                ),
            ],
            SourceCoverage::default(),
            ["content_same".into()].into(),
        )
        .unwrap();
        assert!(ModelEvidenceRequest::from_set(&set, vec![]).is_err());
    }

    #[test]
    fn path_traversal_and_log_commands_rejected() {
        let roots = vec!["/authorized".into()];
        assert!(assert_authorized_path("../etc/passwd", &roots).is_err());
        assert!(assert_authorized_path("/etc/passwd", &roots).is_err());
        assert!(assert_authorized_path("sudo rm -rf /\n/authorized", &roots).is_err());
        assert!(assert_authorized_path("/authorized/run.jsonl", &roots).is_ok());
    }

    #[test]
    fn relative_and_malformed_paths_are_invalid_and_prefix_test_is_component_wise() {
        let roots = vec!["/authorized/vault".into(), "/authorized/logs/".into()];
        for malformed in [
            "Cargo.toml",
            "./Cargo.toml",
            "",
            "/",
            "//authorized/vault/x.jsonl",
            "/authorized/vault//x.jsonl",
            "/authorized/vault/./x.jsonl",
            "/authorized/vault/../vault/x.jsonl",
            "/authorized/vault/x.jsonl/",
            "/authorized/vault/x\u{0}.jsonl",
        ] {
            assert!(
                matches!(
                    assert_authorized_path(malformed, &roots),
                    Err(Error::Invalid(_))
                ),
                "{malformed:?}"
            );
        }
        for outside in [
            "/authorized/vault2/x.jsonl",
            "/authorized/vaul",
            "/authorized/vault",
            "/authorized",
            "/etc/passwd",
        ] {
            assert!(
                matches!(
                    assert_authorized_path(outside, &roots),
                    Err(Error::Forbidden)
                ),
                "{outside:?}"
            );
        }
        assert!(assert_authorized_path("/authorized/vault/x.jsonl", &roots).is_ok());
        assert!(assert_authorized_path("/authorized/logs/a/b.jsonl", &roots).is_ok());
        assert!(assert_authorized_path("/authorized/vault/x.jsonl", &["/".to_string()]).is_err());
        assert!(
            assert_authorized_path("/authorized/vault/x.jsonl", &["relative".to_string()]).is_err()
        );
    }

    #[test]
    fn roots_must_be_absolute_and_never_the_filesystem_root_or_a_home() {
        for root in [
            "/",
            "//",
            "/Users",
            "/home",
            "/Users/someone",
            "/home/someone/",
        ] {
            assert!(
                matches!(assert_authorized_root(root), Err(Error::Forbidden)),
                "{root:?}"
            );
        }
        if let Some(home) = std::env::var_os("HOME") {
            let home = home.to_string_lossy().into_owned();
            if home.starts_with('/') && home.len() > 1 {
                assert!(matches!(
                    assert_authorized_root(&home),
                    Err(Error::Forbidden)
                ));
                assert!(matches!(
                    assert_authorized_root(&format!("{home}/")),
                    Err(Error::Forbidden)
                ));
                let parent = &home[..home.rfind('/').unwrap().max(1)];
                assert!(assert_authorized_root(parent).is_err(), "{parent:?}");
            }
        }
        for malformed in ["relative", "./x", "/a/../b", "/a//b", "/a/./b", ""] {
            assert!(
                matches!(assert_authorized_root(malformed), Err(Error::Invalid(_))),
                "{malformed:?}"
            );
        }
        assert!(assert_authorized_root("/authorized").is_ok());
        assert!(assert_authorized_root("/authorized/").is_ok());
        assert!(assert_authorized_root("/home/someone/project").is_ok());
        let selection = SourceSelection {
            roots: vec!["/".into()],
            run_ids: vec![],
            purpose: Purpose::Development,
            allow_model_excerpts: false,
        };
        assert!(matches!(selection.validate(), Err(Error::Forbidden)));
    }

    #[test]
    fn coverage_is_partial_when_any_dimension_truncates() {
        let mut c = SourceCoverage {
            discovery_exhausted: true,
            files_known: true,
            ..SourceCoverage::default()
        };
        assert_eq!(c.as_label(), "complete");
        c.char_truncated = 1;
        assert_eq!(c.as_label(), "partial");
        assert!(!c.complete());
    }

    #[test]
    fn import_attestation_is_not_trusted_run() {
        let m = member(
            "imp1",
            TaskOrigin::ImportedHistory,
            ExecutionAttestation::UnverifiedImport,
        );
        assert_ne!(m.execution_attestation, ExecutionAttestation::TrustedHost);
        assert_ne!(m.task_origin, TaskOrigin::TrustedRun);
    }

    #[test]
    fn preference_and_environment_do_not_become_skills() {
        assert_eq!(
            route(RouteClass::Preference, false).status,
            RouteStatus::InspectPending
        );
        assert_eq!(
            route(RouteClass::Environment, false).status,
            RouteStatus::Diagnostic
        );
        assert_eq!(
            route(RouteClass::ImprovementMethod, false).status,
            RouteStatus::BlockedFeature
        );
        assert_eq!(
            route(RouteClass::Procedural, false).status,
            RouteStatus::ReadyForSkill
        );
    }

    #[test]
    fn revoking_source_invalidates_pending_jobs() {
        let set = EvidenceSet::build(
            "es1",
            vec![
                member(
                    "run1",
                    TaskOrigin::TrustedRun,
                    ExecutionAttestation::TrustedHost,
                ),
                member(
                    "run2",
                    TaskOrigin::TrustedRun,
                    ExecutionAttestation::TrustedHost,
                ),
            ],
            SourceCoverage::default(),
            BTreeSet::new(),
        )
        .unwrap();
        let jobs = invalidate_jobs_if_source_revoked(&set, "run2", &["job-a".into()]).unwrap();
        assert_eq!(jobs, vec!["job-a"]);
    }

    #[test]
    fn evidence_locator_binds_digest_and_detects_source_changed() {
        let content = b"line1: safe code\nline2: failure observed\nline3: end";
        let digest = crate::hash(content);
        let excerpt = b"failure observed";
        let excerpt_digest = crate::hash(excerpt);
        let start = 24;
        let locator = EvidenceLocator::build(
            "src-1",
            &digest,
            start,
            start + excerpt.len(),
            1,
            &excerpt_digest,
        )
        .unwrap();

        let extracted = locator.verify_and_extract(content).unwrap();
        assert_eq!(extracted, excerpt);

        // If content changed (e.g. modified after probe), Conflict("source_changed") is returned.
        let modified = b"line1: safe code\nline2: modified text\nline3: end";
        let err = locator.verify_and_extract(modified).unwrap_err();
        assert!(matches!(err, Error::Conflict(msg) if msg == "source_changed"));
    }

    #[test]
    fn zero_record_sources_keep_coverage_partial() {
        let mut coverage = SourceCoverage {
            discovery_exhausted: true,
            files_known: true,
            ..SourceCoverage::default()
        };
        assert!(coverage.complete());
        coverage.zero_records = 1;
        assert!(!coverage.complete());
        assert_eq!(coverage.as_label(), "partial");
    }
}
