//! Bundled / Local / Upstream seed comparison and protection.
//! Never silently activate.
use crate::capacity::{
    CapacityField, CapacityLimits, V41CapacityUsage, admit_field, unix_now_secs,
};
use crate::packages::{
    E16_STAGED_ASSET_SCHEMA, E16Envelope, E16SourceRef, MAX_FILE, PersistentPackageStore,
    StagedAssetPayload, StagedAssetState, canonical_sources, current_watermark, e16_storage_id,
    put_envelope, validate_digest, verify_sources,
};
use evo_core::{Context, Error, Result, Role, fingerprint, hash, identifier, now};
use evo_storage::{Session, Store};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeedClass {
    Unmodified,
    LocallyEdited,
    UpstreamNewer,
    BothChanged,
    IdenticalToUpstream,
    SameNameDifferentPublisher,
    MissingMarker,
    CorruptBaseline,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeedTriple {
    pub bundled: Option<String>,
    pub local: Option<String>,
    pub upstream: Option<String>,
    pub local_marked: bool,
    pub publisher_bundled: String,
    pub publisher_local: String,
    #[serde(default)]
    pub asset_id_bundled: Option<String>,
    #[serde(default)]
    pub asset_id_local: Option<String>,
    #[serde(default)]
    pub kind_bundled: Option<String>,
    #[serde(default)]
    pub kind_local: Option<String>,
}

pub fn classify(t: &SeedTriple) -> SeedClass {
    let (Some(b), Some(l), Some(u), Some(id_b), Some(id_l), Some(kind_b), Some(kind_l)) = (
        t.bundled.as_deref(),
        t.local.as_deref(),
        t.upstream.as_deref(),
        t.asset_id_bundled.as_deref(),
        t.asset_id_local.as_deref(),
        t.kind_bundled.as_deref(),
        t.kind_local.as_deref(),
    ) else {
        return SeedClass::Unknown;
    };
    // Shape checks establish comparability, never publisher trust or proof of
    // source bytes. Those remain the installation/catalog consumer's guards.
    if [(b, "baseline"), (l, "local"), (u, "upstream")]
        .into_iter()
        .any(|(value, name)| validate_digest(value, name).is_err())
        || [
            t.publisher_bundled.as_str(),
            t.publisher_local.as_str(),
            id_b,
            id_l,
        ]
        .into_iter()
        .any(|value| identifier(value).is_err())
        || !matches!(kind_b, "improver" | "skill" | "harness")
        || !matches!(kind_l, "improver" | "skill" | "harness")
    {
        return SeedClass::Unknown;
    }
    if !t.local_marked {
        return SeedClass::MissingMarker;
    }
    if t.publisher_bundled != t.publisher_local || id_b != id_l || kind_b != kind_l {
        return SeedClass::SameNameDifferentPublisher;
    }
    match (l, u, b) {
        (l, u, b) if l == u && l == b => SeedClass::Unmodified,
        (l, u, b) if l == u && l != b => SeedClass::IdenticalToUpstream,
        (l, u, b) if l == b && u != b => SeedClass::UpstreamNewer,
        (l, u, b) if l != b && u == b => SeedClass::LocallyEdited,
        (l, u, b) if l != b && u != b => SeedClass::BothChanged,
        _ => SeedClass::Unknown,
    }
}

pub fn auto_activate(class: SeedClass) -> Result<()> {
    match class {
        SeedClass::Unmodified => Err(Error::Conflict(
            "unmodified local copy still cannot auto-activate new upstream".into(),
        )),
        _ => Err(Error::Conflict(
            "seed changes require staging, evaluation, and approval".into(),
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SeedStatus {
    Prepared,
    Installed,
    Staged,
    Quarantined,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeedInstallRecord {
    pub publisher: String,
    pub asset_id: String,
    pub kind: String,
    pub baseline_digest: String,
    pub local_digest: String,
    pub upstream_digest: Option<String>,
    pub installed_at: i64,
    pub status: SeedStatus,
    pub quarantine_reason: Option<String>,
    pub revocation_watermark: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffCategory {
    NoChange,
    LocalOnlyModified,
    UpstreamOnlyModified,
    BothModifiedIdentical,
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreeWayDiff {
    pub asset_id: String,
    pub publisher: String,
    pub category: DiffCategory,
    pub baseline_digest: String,
    pub local_digest: String,
    pub upstream_digest: String,
    pub has_conflicts: bool,
    pub merged_preview: Option<String>,
    pub conflict_details: Vec<String>,
    pub requires_new_evaluation: bool,
    pub auto_activated: bool,
}

pub fn compute_three_way_diff(
    publisher: &str,
    asset_id: &str,
    baseline_content: &str,
    local_content: &str,
    upstream_content: &str,
) -> ThreeWayDiff {
    let b_dig = hash(baseline_content.as_bytes());
    let l_dig = hash(local_content.as_bytes());
    let u_dig = hash(upstream_content.as_bytes());

    if l_dig == b_dig && u_dig == b_dig {
        ThreeWayDiff {
            asset_id: asset_id.into(),
            publisher: publisher.into(),
            category: DiffCategory::NoChange,
            baseline_digest: b_dig,
            local_digest: l_dig,
            upstream_digest: u_dig,
            has_conflicts: false,
            merged_preview: Some(local_content.into()),
            conflict_details: vec![],
            requires_new_evaluation: false,
            auto_activated: false,
        }
    } else if l_dig != b_dig && u_dig == b_dig {
        ThreeWayDiff {
            asset_id: asset_id.into(),
            publisher: publisher.into(),
            category: DiffCategory::LocalOnlyModified,
            baseline_digest: b_dig,
            local_digest: l_dig,
            upstream_digest: u_dig,
            has_conflicts: false,
            merged_preview: Some(local_content.into()),
            conflict_details: vec![],
            requires_new_evaluation: false,
            auto_activated: false,
        }
    } else if l_dig == b_dig && u_dig != b_dig {
        ThreeWayDiff {
            asset_id: asset_id.into(),
            publisher: publisher.into(),
            category: DiffCategory::UpstreamOnlyModified,
            baseline_digest: b_dig,
            local_digest: l_dig,
            upstream_digest: u_dig,
            has_conflicts: false,
            merged_preview: Some(upstream_content.into()),
            conflict_details: vec![],
            requires_new_evaluation: true,
            auto_activated: false,
        }
    } else if l_dig == u_dig {
        ThreeWayDiff {
            asset_id: asset_id.into(),
            publisher: publisher.into(),
            category: DiffCategory::BothModifiedIdentical,
            baseline_digest: b_dig,
            local_digest: l_dig,
            upstream_digest: u_dig,
            has_conflicts: false,
            merged_preview: Some(local_content.into()),
            conflict_details: vec![],
            requires_new_evaluation: true,
            auto_activated: false,
        }
    } else {
        let conflict_text = format!(
            "<<<<<<< LOCAL (user modified)\n{}\n=======\n{}\n>>>>>>> UPSTREAM (new upstream)",
            local_content.trim_end(),
            upstream_content.trim_end()
        );
        ThreeWayDiff {
            asset_id: asset_id.into(),
            publisher: publisher.into(),
            category: DiffCategory::Conflict,
            baseline_digest: b_dig,
            local_digest: l_dig,
            upstream_digest: u_dig,
            has_conflicts: true,
            merged_preview: Some(conflict_text),
            conflict_details: vec![format!(
                "Conflict in asset '{asset_id}': local and upstream diverged from baseline"
            )],
            requires_new_evaluation: true,
            auto_activated: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagedReset {
    pub publisher: String,
    pub asset_id: String,
    pub target_digest: String,
    pub staged_at: i64,
    pub requires_evaluation: bool,
    pub is_active: bool,
}

pub fn safe_reset_to_baseline(
    record: &SeedInstallRecord,
    baseline_content: Option<&str>,
    is_source_revoked: impl Fn(&str) -> bool,
    current_watermark: u64,
    has_critical_regression: impl Fn(&str) -> bool,
) -> Result<StagedReset> {
    identifier(&record.publisher)?;
    identifier(&record.asset_id)?;
    // Mirror the persistent path (`stage_reset_to_baseline`): only an
    // installed record may be reset; prepared, staged, quarantined or unknown
    // records are refused before any baseline or watermark check.
    if record.status != SeedStatus::Installed {
        return Err(Error::Conflict(
            "reset_rejected: install record is not in the installed state".into(),
        ));
    }

    let content =
        baseline_content.ok_or_else(|| Error::Invalid("missing_baseline_content".into()))?;
    let actual_digest = hash(content.as_bytes());
    if actual_digest != record.baseline_digest {
        return Err(Error::Invalid(format!(
            "corrupt_baseline: expected {}, got {}",
            record.baseline_digest, actual_digest
        )));
    }

    if current_watermark < record.revocation_watermark {
        return Err(Error::Conflict(
            "stale_watermark: current watermark is older than installation".into(),
        ));
    }
    if current_watermark > record.revocation_watermark {
        return Err(Error::Conflict(
            "baseline_revoked: revocation watermark advanced since installation".into(),
        ));
    }
    if is_source_revoked(&record.baseline_digest) {
        return Err(Error::Conflict(
            "baseline_revoked: baseline source has been revoked".into(),
        ));
    }

    if has_critical_regression(&record.baseline_digest) {
        return Err(Error::Conflict(
            "regression_blocked: resetting to baseline triggers critical regression".into(),
        ));
    }

    Ok(StagedReset {
        publisher: record.publisher.clone(),
        asset_id: record.asset_id.clone(),
        target_digest: record.baseline_digest.clone(),
        staged_at: now()?,
        requires_evaluation: true,
        is_active: false,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagingSession {
    pub session_id: String,
    pub publisher: String,
    pub asset_id: String,
    pub new_digest: String,
    pub committed: bool,
    pub rolled_back: bool,
    pub active_overwritten: bool,
}

impl StagingSession {
    pub fn new(publisher: &str, asset_id: &str, new_digest: &str) -> Result<Self> {
        identifier(publisher)?;
        identifier(asset_id)?;
        Ok(Self {
            session_id: format!("stage_{}_{}", asset_id, now()?),
            publisher: publisher.into(),
            asset_id: asset_id.into(),
            new_digest: new_digest.into(),
            committed: false,
            rolled_back: false,
            active_overwritten: false,
        })
    }

    pub fn commit(mut self) -> Result<Self> {
        if self.rolled_back {
            return Err(Error::Conflict("cannot commit rolled back session".into()));
        }
        self.committed = true;
        self.active_overwritten = false;
        Ok(self)
    }

    pub fn abort(mut self) -> Self {
        self.rolled_back = true;
        self.committed = false;
        self.active_overwritten = false;
        self
    }
}

pub const E16_SEED_INSTALL_SCHEMA: &str = "rsia.e16.seed_install.v1";
pub const E16_CURRENT_SEED_INSTALL_SCHEMA: &str = "rsia.e16.seed_install.v2";
pub const BUILTIN_SEED_CATALOG_BYTES: &[u8] = include_bytes!("../builtin/seed-catalog.v1.json");
pub const BUILTIN_I0_BYTES: &[u8] = include_bytes!("../builtin/improver-i0.v2.json");
const BUILTIN_LICENSE_BYTES: &[u8] = include_bytes!("../../../LICENSE");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeedIdentity {
    pub publisher: String,
    pub asset_id: String,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuiltinSeedLicense {
    pub name: String,
    pub path: String,
    pub sha256: String,
    pub git_blob: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuiltinSeedEntry {
    pub publisher: String,
    pub asset_id: String,
    pub kind: String,
    pub version: u32,
    pub content_sha256: String,
    pub path: String,
    pub git_blob: String,
    pub license: BuiltinSeedLicense,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuiltinSeedCatalog {
    pub schema_version: String,
    pub entries: Vec<BuiltinSeedEntry>,
}

/// Audits bytes; callers cannot install a catalog as runtime authority. Production
/// always resolves the compiled-in catalog and its compiled-in original bytes.
pub fn validate_builtin_seed_catalog(
    catalog_bytes: &[u8],
    content: &[u8],
    license: &[u8],
) -> Result<BuiltinSeedCatalog> {
    let mismatch = || Error::Invalid("seed_catalog_mismatch".into());
    let catalog: BuiltinSeedCatalog =
        serde_json::from_slice(catalog_bytes).map_err(|_| mismatch())?;
    if catalog.schema_version != "rsia.builtin_seed_catalog.v1" || catalog.entries.len() != 1 {
        return Err(mismatch());
    }
    let entry = &catalog.entries[0];
    // The first release has exactly one first-party entry. These reviewed Git
    // identities bind the raw hashes below; no Git process runs in the product.
    if entry.publisher != "rsia.builtin"
        || entry.asset_id != "improver-i0"
        || entry.kind != "improver"
        || entry.version != 2
        || entry.path != "crates/evo-engine/builtin/improver-i0.v2.json"
        || entry.git_blob != "189d2461f1f8983386f774d1e6c8b5d50781ef47"
        || entry.content_sha256
            != "7f79becfa89f0e951c0fafea209956938f7e9b28804ad6255cf30b65fc9d9c2a"
        || hash(content) != entry.content_sha256
        || entry.license.name != "Source-Available"
        || entry.license.path != "LICENSE"
        || entry.license.git_blob != "64db287a4cbdecf401babab8559a1c5a7f22568a"
        || entry.license.sha256
            != "164d42969d38c372e7cd85fe0daf749b6e8409fbd28afd36d1d2b098c5e9debb"
        || hash(license) != entry.license.sha256
    {
        return Err(mismatch());
    }
    Ok(catalog)
}

pub fn builtin_seed_catalog() -> Result<BuiltinSeedCatalog> {
    validate_builtin_seed_catalog(
        BUILTIN_SEED_CATALOG_BYTES,
        BUILTIN_I0_BYTES,
        BUILTIN_LICENSE_BYTES,
    )
}

fn builtin_entry(identity: &SeedIdentity) -> Result<BuiltinSeedEntry> {
    builtin_seed_catalog()?
        .entries
        .into_iter()
        .find(|entry| {
            entry.publisher == identity.publisher
                && entry.asset_id == identity.asset_id
                && entry.kind == identity.kind
        })
        .ok_or_else(|| Error::Invalid("seed_catalog_unregistered".into()))
}

/// Select one registered builtin catalog entry by its asset id alone. The
/// publisher, kind, version, path, content digest and license are then derived
/// from the compiled-in, audited catalog: no request field can self-authorize.
pub fn builtin_entry_by_asset_id(asset_id: &str) -> Result<BuiltinSeedEntry> {
    identifier(asset_id)?;
    builtin_seed_catalog()?
        .entries
        .into_iter()
        .find(|entry| entry.asset_id == asset_id)
        .ok_or_else(|| Error::Invalid("seed_catalog_unregistered".into()))
}

pub const SEED_INSTALL_INPUT_SCHEMA: &str = "rsia.management.seed_install_input.v1";
pub const SEED_INSTALL_INPUT_SCHEMA_V2: &str = "rsia.management.seed_install_input.v2";
pub const SEED_INSTALL_INPUT_MAX_BYTES: usize = 64 * 1024;

/// Historical, namespace-scoped controlled blob of one `seed.install`
/// management request. It carries only the catalog selector, the real source
/// closure and the environment/compiler labels of the first managed copy;
/// paths, roots, publishers, roles, owners, namespaces, markers, verification
/// flags and clocks are not part of it. `source_refs` has no separate count
/// limit: the 64 KiB strict input bound is the only size limit.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeedInstallInputV1 {
    pub schema_version: String,
    pub catalog_asset_id: String,
    pub source_refs: Vec<E16SourceRef>,
    pub environment_digest: String,
    pub compiler_version: String,
}

fn seed_install_input_value(bytes: &[u8]) -> Result<serde_json::Value> {
    if bytes.is_empty() || bytes.len() > SEED_INSTALL_INPUT_MAX_BYTES {
        return Err(Error::Invalid("invalid seed install input size".into()));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| Error::Invalid("seed install input is not UTF-8".into()))?;
    evo_storage::lifecycle::parse_strict_json(text)
}

/// Historical decoding only. A v1 environment label is not an environment
/// preimage and must not be used by the managed installation worker.
pub fn decode_seed_install_input(bytes: &[u8]) -> Result<SeedInstallInputV1> {
    let mut input: SeedInstallInputV1 = serde_json::from_value(seed_install_input_value(bytes)?)
        .map_err(|_| Error::Invalid("invalid seed install input".into()))?;
    if input.schema_version != SEED_INSTALL_INPUT_SCHEMA {
        return Err(Error::Invalid(
            "unsupported seed install input schema".into(),
        ));
    }
    identifier(&input.catalog_asset_id)?;
    validate_digest(&input.environment_digest, "environment_digest")?;
    identifier(&input.compiler_version)?;
    if input.source_refs.is_empty() {
        return Err(Error::Invalid(
            "seed install input requires a source closure".into(),
        ));
    }
    input.source_refs = canonical_sources(input.source_refs)?;
    Ok(input)
}

/// The complete, declarative preimage of rsia.tool_capability_environment.v3.
/// This is a content commitment, not a grant, Host witness or freshness proof.
/// It never creates a run. Managed reset still needs a live Host snapshot.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SeedInstallEnvironment {
    system_snapshot: evo_core::contract::SystemSnapshotV3,
    host_capabilities: evo_core::contract::HostCapabilities,
}

impl SeedInstallEnvironment {
    pub(crate) fn digest(&self) -> Result<String> {
        // The capability constraints of CompleteHostPrepareConfig, without
        // manufacturing a Host registration or execution configuration.
        let caps = &self.host_capabilities;
        for capability in caps.available.iter().chain(&caps.granted) {
            identifier(capability)?;
        }
        if !caps.granted.is_subset(&caps.available) {
            return Err(Error::Invalid(
                "unavailable seed environment capability".into(),
            ));
        }
        // Validates the snapshot schema, tool source and exact tool projection.
        self.system_snapshot.environment_digest(caps)
    }
}

/// Only the controlled input blob changes version. The outer job continues
/// to commit to its exact bytes and the three catalog material digests.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SeedInstallInputV2 {
    schema_version: String,
    pub(crate) catalog_asset_id: String,
    pub(crate) source_refs: Vec<E16SourceRef>,
    pub(crate) environment: SeedInstallEnvironment,
    pub(crate) compiler_version: String,
}

pub(crate) fn decode_seed_install_input_v2(bytes: &[u8]) -> Result<SeedInstallInputV2> {
    let value = seed_install_input_value(bytes)?;
    let invalid = || Error::Invalid("invalid seed install input v2".into());
    // Nested snapshots and tool sources use their registered object wire,
    // not positional arrays that a derived Rust deserializer may also accept.
    if !value["environment"]["system_snapshot"]["tool_source"].is_object() {
        return Err(invalid());
    }
    // BTreeSet normalizes order but would silently discard duplicate entries.
    let caps = &value["environment"]["host_capabilities"];
    let available = caps["available"].as_array().ok_or_else(invalid)?.len();
    let granted = caps["granted"].as_array().ok_or_else(invalid)?.len();
    let mut input: SeedInstallInputV2 = serde_json::from_value(value).map_err(|_| invalid())?;
    if input.schema_version != SEED_INSTALL_INPUT_SCHEMA_V2
        || input.source_refs.is_empty()
        || input.environment.host_capabilities.available.len() != available
        || input.environment.host_capabilities.granted.len() != granted
    {
        return Err(invalid());
    }
    identifier(&input.catalog_asset_id)?;
    identifier(&input.compiler_version)?;
    input.source_refs = canonical_sources(input.source_refs)?;
    Ok(input)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeedInstallPayloadV1 {
    pub publisher: String,
    pub asset_id: String,
    pub kind: String,
    pub baseline_blob_digest: String,
    pub baseline_digest: String,
    pub local_blob_digest: String,
    pub local_digest: String,
    pub upstream_blob_digest: Option<String>,
    pub upstream_digest: Option<String>,
    pub environment_digest: String,
    pub status: SeedStatus,
    pub quarantine_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeedInstallPayloadV2 {
    pub publisher: String,
    pub asset_id: String,
    pub kind: String,
    pub baseline_blob_digest: String,
    pub baseline_digest: String,
    pub local_blob_digest: String,
    pub local_digest: String,
    pub upstream_blob_digest: Option<String>,
    pub upstream_digest: Option<String>,
    pub environment_digest: String,
    pub status: SeedStatus,
    pub quarantine_reason: Option<String>,
    pub local_identity: SeedIdentity,
    pub local_marked: bool,
    pub upstream_path: String,
    pub compiler_version: String,
    pub catalog_version: Option<u32>,
    pub confirmed_content_digest: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SeedUpstream {
    pub path: String,
    pub content_digest: String,
    pub bytes: Vec<u8>,
}

/// Boundary input: neither B/L identity nor an existing L marker is inferred
/// from the other side. Sources remain checked against the real stored closure.
#[derive(Debug, Clone)]
pub struct InstallCurrentSeedRequest {
    pub request_key: String,
    pub baseline_identity: Option<SeedIdentity>,
    pub local_identity: Option<SeedIdentity>,
    pub local_marked: bool,
    pub baseline_bytes: Option<Vec<u8>>,
    pub local_bytes: Option<Vec<u8>>,
    pub upstream: Option<SeedUpstream>,
    pub environment_digest: String,
    pub source_refs: Vec<E16SourceRef>,
    pub compiler_version: String,
    /// Explicitly confirmed material remains staging, never an approval.
    pub confirmed_bytes: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct SeedInstallComparison {
    pub install: E16Envelope<SeedInstallPayloadV2>,
    pub class: SeedClass,
    pub diff: ThreeWayDiff,
    pub staged: Option<E16Envelope<StagedAssetPayload>>,
}

/// The committed facts of one in-session install kernel run. The public
/// wrappers read the records back after their own commit; the management
/// handler builds its bounded result from these facts without a second read.
#[derive(Debug, Clone)]
pub(crate) struct SeedInstallSessionOutcome {
    pub install_id: String,
    pub class: SeedClass,
    pub diff: ThreeWayDiff,
    pub staged_asset_id: Option<String>,
    pub baseline_digest: String,
    pub local_digest: String,
    pub upstream_digest: Option<String>,
    /// The request replayed an already Installed immutable image; no business
    /// row was written by this run.
    pub replayed_installed: bool,
}

#[derive(Debug, Clone)]
pub struct InstallSeedRequest {
    pub request_key: String,
    pub publisher: String,
    pub asset_id: String,
    pub kind: String,
    pub baseline_bytes: Vec<u8>,
    pub local_bytes: Vec<u8>,
    pub upstream_bytes: Option<Vec<u8>>,
    pub environment_digest: String,
    pub source_refs: Vec<E16SourceRef>,
}

// One storage boundary decode, shared by Current reads, legacy reads and the
// explicit safe-B material path. The common material is never persisted anew.
struct ReadSeedInstall {
    material: E16Envelope<SeedInstallPayloadV1>,
    current: Option<E16Envelope<SeedInstallPayloadV2>>,
    raw: serde_json::Value,
}

/// Only a Current reset may recheck an older immutable image (V102.a/b).
/// Publication, ordinary reads, install/update and legacy evidence still
/// require an exact stamp. This does not replace the source digest checks.
#[derive(Clone, Copy)]
enum SeedAccess {
    Exact,
    CurrentReset,
}

impl SeedAccess {
    async fn permits_now<T>(
        self,
        ctx: &Context,
        session: &mut Session,
        record: &E16Envelope<T>,
    ) -> Result<bool> {
        let watermark = current_watermark(session, ctx).await?;
        self.permits(ctx, session, record, watermark).await
    }

    async fn permits<T>(
        self,
        ctx: &Context,
        session: &mut Session,
        record: &E16Envelope<T>,
        watermark: u64,
    ) -> Result<bool> {
        if record.revoke_watermark == watermark {
            return Ok(true);
        }
        self.revalidate(ctx, session, record, watermark).await
    }

    // Reset replay must prove the stage's own edges even when it is stamped
    // today: the installation used to derive it may have an older stamp.
    async fn revalidate<T>(
        self,
        ctx: &Context,
        session: &mut Session,
        record: &E16Envelope<T>,
        watermark: u64,
    ) -> Result<bool> {
        if !matches!(self, Self::CurrentReset)
            || record.revoke_watermark == 0
            || record.revoke_watermark > watermark
            || record.source_refs.is_empty()
        {
            return Ok(false);
        }
        // All declared sources must still participate in the physical
        // dependency graph. Also judge any additional upstream dependencies.
        let edges = session
            .dependency_edges(ctx, "artifact", &record.id)
            .await?;
        if !record.source_refs.iter().all(|source| {
            matches!(source.kind.as_str(), "artifact" | "run")
                && edges
                    .binary_search_by(|(kind, id)| (kind, id).cmp(&(&source.kind, &source.id)))
                    .is_ok()
        }) {
            return Ok(false);
        }
        session.seed_reset_artifact_live(ctx, &record.id).await
    }
}

/// The Current install as the common material the read paths and the reset
/// tail consume. Nothing is persisted: the identity, the three material
/// digests and the environment label are the Current record's own values.
fn current_as_v1(current: &E16Envelope<SeedInstallPayloadV2>) -> E16Envelope<SeedInstallPayloadV1> {
    let p = &current.payload;
    E16Envelope {
        schema_version: current.schema_version.clone(),
        id: current.id.clone(),
        namespace: current.namespace.clone(),
        owner_actor: current.owner_actor.clone(),
        request_key: current.request_key.clone(),
        input_digest: current.input_digest.clone(),
        created_at: current.created_at,
        updated_at: current.updated_at,
        source_refs: current.source_refs.clone(),
        revoke_watermark: current.revoke_watermark,
        payload: SeedInstallPayloadV1 {
            publisher: p.publisher.clone(),
            asset_id: p.asset_id.clone(),
            kind: p.kind.clone(),
            baseline_blob_digest: p.baseline_blob_digest.clone(),
            baseline_digest: p.baseline_digest.clone(),
            local_blob_digest: p.local_blob_digest.clone(),
            local_digest: p.local_digest.clone(),
            upstream_blob_digest: p.upstream_blob_digest.clone(),
            upstream_digest: p.upstream_digest.clone(),
            environment_digest: p.environment_digest.clone(),
            status: p.status,
            quarantine_reason: p.quarantine_reason.clone(),
        },
    }
}

pub struct PersistentSeedStore;

impl PersistentSeedStore {
    /// Compatibility bridge for a first managed copy of the registered I0.
    /// It establishes the marker at installation; it cannot attest an existing L.
    pub async fn install(
        ctx: &Context,
        store: &Store,
        request: InstallSeedRequest,
    ) -> Result<E16Envelope<SeedInstallPayloadV2>> {
        let identity = SeedIdentity {
            publisher: request.publisher,
            asset_id: request.asset_id,
            kind: request.kind,
        };
        let upstream = request.upstream_bytes.map(|bytes| SeedUpstream {
            path: "crates/evo-engine/builtin/improver-i0.v2.json".into(),
            content_digest: hash(&bytes),
            bytes,
        });
        Ok(Self::install_inner(
            ctx,
            store,
            InstallCurrentSeedRequest {
                request_key: request.request_key,
                baseline_identity: Some(identity.clone()),
                local_identity: Some(identity),
                local_marked: true,
                baseline_bytes: Some(request.baseline_bytes),
                local_bytes: Some(request.local_bytes),
                upstream,
                environment_digest: request.environment_digest,
                source_refs: request.source_refs,
                compiler_version: "builtin-i0-v2".into(),
                confirmed_bytes: None,
            },
            true,
        )
        .await?
        .install)
    }

    pub async fn install_current(
        ctx: &Context,
        store: &Store,
        request: InstallCurrentSeedRequest,
    ) -> Result<SeedInstallComparison> {
        Self::install_inner(ctx, store, request, false).await
    }

    async fn install_inner(
        ctx: &Context,
        store: &Store,
        request: InstallCurrentSeedRequest,
        initial_builtin: bool,
    ) -> Result<SeedInstallComparison> {
        let mut session = store.registered_blob_write_session().await?;
        let outcome = Self::install_in_session(ctx, &mut session, request, initial_builtin).await?;
        session.commit().await?;
        let install = Self::read_install(ctx, store, &outcome.install_id).await?;
        let staged = match outcome.staged_asset_id.as_deref() {
            Some(id) => Some(PersistentPackageStore::read_staged(ctx, store, id).await?),
            None => None,
        };
        Ok(SeedInstallComparison {
            install,
            class: outcome.class,
            diff: outcome.diff,
            staged,
        })
    }

    /// The one in-transaction install kernel shared by the public Current API
    /// and the `seed.install` management handler. It never commits and never
    /// reads the record back through a second session: the caller owns the
    /// single `registered_blob_write_session` transaction and commits it.
    pub(crate) async fn install_in_session(
        ctx: &Context,
        session: &mut Session,
        request: InstallCurrentSeedRequest,
        initial_builtin: bool,
    ) -> Result<SeedInstallSessionOutcome> {
        ctx.require(&[Role::Admin])?;
        identifier(&request.request_key)?;
        identifier(&request.compiler_version)?;
        validate_digest(&request.environment_digest, "environment_digest")?;
        let sources = canonical_sources(request.source_refs.clone())?;
        let watermark = current_watermark(session, ctx).await?;
        verify_sources(session, ctx, &sources).await?;
        let unknown = || Error::Invalid("seed_comparison_unknown".into());
        let (Some(b), Some(l), Some(u), Some(identity), Some(local_identity)) = (
            request.baseline_bytes.as_ref(),
            request.local_bytes.as_ref(),
            request.upstream.as_ref(),
            request.baseline_identity.as_ref(),
            request.local_identity.as_ref(),
        ) else {
            return Err(unknown());
        };
        let mut texts = Vec::with_capacity(3);
        for bytes in [b, l, &u.bytes] {
            if bytes.is_empty() || bytes.len() as u64 > MAX_FILE {
                return Err(unknown());
            }
            texts.push(std::str::from_utf8(bytes).map_err(|_| unknown())?);
        }
        if u.path.is_empty()
            || u.path.contains('\\')
            || u.path
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
            || validate_digest(&u.content_digest, "upstream_digest").is_err()
            || hash(&u.bytes) != u.content_digest
        {
            return Err(unknown());
        }
        if initial_builtin {
            let entry = builtin_entry(identity)?;
            if hash(b) != entry.content_sha256 || b != l {
                return Err(Error::Invalid("seed_catalog_mismatch".into()));
            }
        }
        let baseline_digest = hash(b);
        let local_digest = hash(l);
        let upstream_digest = hash(&u.bytes);
        let triple = SeedTriple {
            bundled: Some(baseline_digest.clone()),
            local: Some(local_digest.clone()),
            upstream: Some(upstream_digest.clone()),
            local_marked: request.local_marked,
            publisher_bundled: identity.publisher.clone(),
            publisher_local: local_identity.publisher.clone(),
            asset_id_bundled: Some(identity.asset_id.clone()),
            asset_id_local: Some(local_identity.asset_id.clone()),
            kind_bundled: Some(identity.kind.clone()),
            kind_local: Some(local_identity.kind.clone()),
        };
        let class = classify(&triple);
        match class {
            SeedClass::Unknown | SeedClass::CorruptBaseline => return Err(unknown()),
            SeedClass::MissingMarker => {
                return Err(Error::Conflict("seed_comparison_missing_marker".into()));
            }
            SeedClass::SameNameDifferentPublisher => {
                return Err(Error::Conflict("seed_comparison_identity_differs".into()));
            }
            _ => {}
        }
        let catalog = if identity.publisher == "rsia.builtin" {
            let entry = builtin_entry(identity)?;
            if u.path != entry.path || upstream_digest != entry.content_sha256 {
                return Err(Error::Invalid("seed_catalog_mismatch".into()));
            }
            Some(entry)
        } else {
            None
        };
        let confirmed_content_digest = if let Some(bytes) = &request.confirmed_bytes {
            if class != SeedClass::BothChanged || bytes.is_empty() || bytes.len() as u64 > MAX_FILE
            {
                return Err(Error::Invalid(
                    "seed_confirmation_requires_conflict_material".into(),
                ));
            }
            std::str::from_utf8(bytes)
                .map_err(|_| Error::Invalid("seed_confirmation_not_utf8".into()))?;
            Some(hash(bytes))
        } else {
            None
        };
        let diff = compute_three_way_diff(
            &identity.publisher,
            &identity.asset_id,
            texts[0],
            texts[1],
            texts[2],
        );
        let stage_bytes = if class == SeedClass::UpstreamNewer {
            Some(&u.bytes)
        } else {
            request.confirmed_bytes.as_ref()
        };
        let id = format!(
            "e16-seed-install-{}",
            fingerprint(&(E16_CURRENT_SEED_INSTALL_SCHEMA, ctx.namespace(), identity))?
        );
        let catalog_version = catalog.as_ref().map(|entry| entry.version);
        let input_digest = fingerprint(&(
            E16_CURRENT_SEED_INSTALL_SCHEMA,
            &request.request_key,
            identity,
            local_identity,
            request.local_marked,
            &baseline_digest,
            &local_digest,
            &upstream_digest,
            &u.path,
            &request.environment_digest,
            &sources,
            &request.compiler_version,
            &confirmed_content_digest,
            &catalog_version,
        ))?;
        let existing = session
            .get::<E16Envelope<SeedInstallPayloadV2>>(ctx, "artifact", &id)
            .await?;
        if let Some(existing) = &existing {
            if initial_builtin && existing.request_key != request.request_key {
                return Err(Error::Conflict(
                    "seed_initial_install_already_exists".into(),
                ));
            }
            if existing.schema_version != E16_CURRENT_SEED_INSTALL_SCHEMA
                || existing.namespace != ctx.namespace()
                || existing.owner_actor != ctx.actor()
                || existing.revoke_watermark != watermark
                || existing.payload.baseline_digest != baseline_digest
                || existing.payload.environment_digest != request.environment_digest
                || (existing.request_key == request.request_key
                    && existing.input_digest != input_digest)
                || (existing.payload.status == SeedStatus::Prepared
                    && existing.input_digest != input_digest)
            {
                return Err(Error::Conflict(
                    "seed identity or immutable baseline changed".into(),
                ));
            }
            verify_sources(session, ctx, &existing.source_refs).await?;
        } else if let Some(entry) = &catalog
            && baseline_digest != entry.content_sha256
        {
            return Err(Error::Invalid("seed_catalog_mismatch".into()));
        }
        let mut replayed_installed = false;
        if let Some(existing) = &existing {
            if existing.payload.status == SeedStatus::Installed {
                // The original immutable image is verified read-only inside
                // this same session; the caller then only adds the job terminal
                // state (management replay) or a legal staging update.
                Self::verify_installed_image_in_session(ctx, session, existing).await?;
                replayed_installed = true;
            } else if existing.payload.status != SeedStatus::Prepared {
                return Err(Error::Conflict(
                    "seed install content is not finalized".into(),
                ));
            }
        }
        let stage_id = e16_storage_id(
            "staged-asset",
            ctx.namespace(),
            ctx.actor(),
            &request.request_key,
        )?;
        let mut stage_sources = sources.clone();
        if let Some(existing) = &existing {
            for source in &existing.source_refs {
                if !stage_sources.contains(source) {
                    stage_sources.push(source.clone());
                }
            }
        }
        let stage_sources = canonical_sources(stage_sources)?;
        let stage_input = if let Some(bytes) = stage_bytes {
            verify_sources(session, ctx, &stage_sources).await?;
            Some(fingerprint(&(
                "rsia.seed.update.v1",
                &input_digest,
                &id,
                hash(bytes),
                &stage_sources,
            ))?)
        } else {
            None
        };
        let previous_stage = session
            .get::<E16Envelope<StagedAssetPayload>>(ctx, "artifact", &stage_id)
            .await?;
        if let Some(previous) = &previous_stage {
            if previous.schema_version != E16_STAGED_ASSET_SCHEMA
                || stage_input.as_ref() != Some(&previous.input_digest)
                || previous.namespace != ctx.namespace()
                || previous.owner_actor != ctx.actor()
                || previous.revoke_watermark != watermark
                || previous.source_refs != stage_sources
            {
                return Err(Error::Conflict("seed update request key changed".into()));
            }
        } else if stage_input.is_some() {
            // The actual instance count and both Prepared registrations are
            // in this one Session, before any installation/blob/audit write.
            let usage: V41CapacityUsage =
                session.capacity_usage_v41(unix_now_secs()?).await?.into();
            admit_field(
                CapacityField::StagedPackages,
                usage.staged_packages,
                &CapacityLimits::default(),
            )?;
        }
        for producer_id in [&id, &stage_id] {
            if crate::revocation_gate::judge_dependency(ctx, session, "artifact", producer_id)
                .await?
                .is_some()
            {
                return Err(Error::Forbidden);
            }
        }
        let roots: Vec<_> = stage_sources
            .iter()
            .map(|source| (source.kind.clone(), source.id.clone()))
            .collect();
        session.verify_dependency_blob_bytes(ctx, &roots).await?;
        let needs_publication = existing
            .as_ref()
            .is_none_or(|e| e.payload.status == SeedStatus::Prepared);
        if existing.is_none() {
            let timestamp = now()?;
            let envelope = E16Envelope {
                schema_version: E16_CURRENT_SEED_INSTALL_SCHEMA.into(),
                id: id.clone(),
                namespace: ctx.namespace().into(),
                owner_actor: ctx.actor().into(),
                request_key: request.request_key.clone(),
                input_digest: input_digest.clone(),
                created_at: timestamp,
                updated_at: timestamp,
                source_refs: sources.clone(),
                revoke_watermark: watermark,
                payload: SeedInstallPayloadV2 {
                    publisher: identity.publisher.clone(),
                    asset_id: identity.asset_id.clone(),
                    kind: identity.kind.clone(),
                    baseline_blob_digest: baseline_digest.clone(),
                    baseline_digest: baseline_digest.clone(),
                    local_blob_digest: local_digest.clone(),
                    local_digest: local_digest.clone(),
                    upstream_blob_digest: Some(upstream_digest.clone()),
                    upstream_digest: Some(upstream_digest.clone()),
                    environment_digest: request.environment_digest.clone(),
                    status: SeedStatus::Prepared,
                    quarantine_reason: None,
                    local_identity: local_identity.clone(),
                    local_marked: request.local_marked,
                    upstream_path: u.path.clone(),
                    compiler_version: request.compiler_version.clone(),
                    catalog_version,
                    confirmed_content_digest: confirmed_content_digest.clone(),
                },
            };
            put_envelope(session, ctx, &envelope).await?;
            session.audit(ctx, "e16.seed_install.prepare", &id).await?;
        }
        if let (Some(bytes), Some(stage_input)) = (stage_bytes, &stage_input)
            && previous_stage.is_none()
        {
            let timestamp = now()?;
            let digest = hash(bytes);
            let envelope = E16Envelope {
                schema_version: E16_STAGED_ASSET_SCHEMA.into(),
                id: stage_id.clone(),
                namespace: ctx.namespace().into(),
                owner_actor: ctx.actor().into(),
                request_key: request.request_key.clone(),
                input_digest: stage_input.clone(),
                created_at: timestamp,
                updated_at: timestamp,
                source_refs: stage_sources,
                revoke_watermark: watermark,
                payload: StagedAssetPayload {
                    publisher: identity.publisher.clone(),
                    asset_id: identity.asset_id.clone(),
                    package_kind: identity.kind.clone(),
                    manifest_digest: fingerprint(&(
                        "rsia.seed.update.v1",
                        &u.path,
                        &upstream_digest,
                        &digest,
                    ))?,
                    content_blob_digest: digest,
                    content_bytes: bytes.len() as u64,
                    baseline_digest: baseline_digest.clone(),
                    local_digest: local_digest.clone(),
                    upstream_digest: Some(upstream_digest.clone()),
                    environment_digest: request.environment_digest.clone(),
                    package_schema_version: "rsia.seed.update.v1".into(),
                    compiler_version: request.compiler_version.clone(),
                    state: StagedAssetState::Prepared,
                    quarantine_reason: None,
                    candidate_material: None,
                    candidate_ref: None,
                },
            };
            put_envelope(session, ctx, &envelope).await?;
            session
                .put_edge(ctx, "artifact", &stage_id, "artifact", &id)
                .await?;
            session
                .audit(ctx, "e16.seed_update.prepare", &stage_id)
                .await?;
        }
        if needs_publication {
            for (field, bytes) in [
                ("baseline_blob_digest", b),
                ("local_blob_digest", l),
                ("upstream_blob_digest", &u.bytes),
            ] {
                session
                    .publish_registered_blob(
                        ctx,
                        &id,
                        E16_CURRENT_SEED_INSTALL_SCHEMA,
                        field,
                        bytes,
                        MAX_FILE as usize,
                    )
                    .await?;
            }
            let mut current: E16Envelope<SeedInstallPayloadV2> =
                session.need(ctx, "artifact", &id).await?;
            if current.input_digest != input_digest
                || current.payload.status != SeedStatus::Prepared
                || current.revoke_watermark != current_watermark(session, ctx).await?
            {
                return Err(Error::Conflict(
                    "seed install changed before blob finalization".into(),
                ));
            }
            current.payload.status = SeedStatus::Installed;
            current.updated_at = now()?;
            put_envelope(session, ctx, &current).await?;
            session.audit(ctx, "e16.seed_install.finalize", &id).await?;
        }
        let has_staged = stage_bytes.is_some();
        if let (Some(bytes), Some(stage_input)) = (stage_bytes, stage_input)
            && previous_stage
                .as_ref()
                .is_none_or(|envelope| envelope.payload.state == StagedAssetState::Prepared)
        {
            session
                .publish_registered_blob(
                    ctx,
                    &stage_id,
                    E16_STAGED_ASSET_SCHEMA,
                    "content_blob_digest",
                    bytes,
                    MAX_FILE as usize,
                )
                .await?;
            let mut current: E16Envelope<StagedAssetPayload> =
                session.need(ctx, "artifact", &stage_id).await?;
            if current.input_digest != stage_input
                || current.payload.state != StagedAssetState::Prepared
                || current.revoke_watermark != current_watermark(session, ctx).await?
            {
                return Err(Error::Conflict(
                    "seed update changed before blob finalization".into(),
                ));
            }
            current.payload.state = StagedAssetState::Staged;
            current.updated_at = now()?;
            put_envelope(session, ctx, &current).await?;
            session
                .audit(ctx, "e16.seed_update.finalize", &stage_id)
                .await?;
        }
        Ok(SeedInstallSessionOutcome {
            install_id: id,
            class,
            diff,
            staged_asset_id: has_staged.then_some(stage_id),
            baseline_digest,
            local_digest,
            upstream_digest: Some(upstream_digest),
            replayed_installed,
        })
    }

    /// Verify an already Installed immutable image read-only inside the
    /// caller's write session. The payload-derived input digest, the derived
    /// id, the current watermark, the status and the upstream pairing are
    /// rechecked; the whole source closure is judged live; and the three
    /// recorded material blobs are re-read and re-hashed under the held blob
    /// lock. No row is written.
    async fn verify_installed_image_in_session(
        ctx: &Context,
        session: &mut Session,
        current: &E16Envelope<SeedInstallPayloadV2>,
    ) -> Result<()> {
        Self::verify_installed_image_for(ctx, session, current, SeedAccess::Exact).await
    }

    async fn verify_installed_image_for(
        ctx: &Context,
        session: &mut Session,
        current: &E16Envelope<SeedInstallPayloadV2>,
        access: SeedAccess,
    ) -> Result<()> {
        let invalid = || Error::Conflict("seed install is invalid".into());
        let payload = &current.payload;
        if current.schema_version != E16_CURRENT_SEED_INSTALL_SCHEMA
            || current.namespace != ctx.namespace()
            || payload.status != SeedStatus::Installed
            || payload.upstream_blob_digest.is_some() != payload.upstream_digest.is_some()
        {
            return Err(invalid());
        }
        let identity = SeedIdentity {
            publisher: payload.publisher.clone(),
            asset_id: payload.asset_id.clone(),
            kind: payload.kind.clone(),
        };
        let upstream_digest = payload.upstream_digest.as_ref().ok_or_else(invalid)?;
        let expected = fingerprint(&(
            E16_CURRENT_SEED_INSTALL_SCHEMA,
            &current.request_key,
            &identity,
            &payload.local_identity,
            payload.local_marked,
            &payload.baseline_digest,
            &payload.local_digest,
            upstream_digest,
            &payload.upstream_path,
            &payload.environment_digest,
            &current.source_refs,
            &payload.compiler_version,
            &payload.confirmed_content_digest,
            &payload.catalog_version,
        ))?;
        if expected != current.input_digest
            || current.id
                != format!(
                    "e16-seed-install-{}",
                    fingerprint(&(E16_CURRENT_SEED_INSTALL_SCHEMA, ctx.namespace(), &identity))?
                )
            || !access.permits_now(ctx, session, current).await?
        {
            return Err(invalid());
        }
        verify_sources(session, ctx, &current.source_refs).await?;
        for (blob, digest) in [
            (
                payload.baseline_blob_digest.as_str(),
                payload.baseline_digest.as_str(),
            ),
            (
                payload.local_blob_digest.as_str(),
                payload.local_digest.as_str(),
            ),
        ] {
            let bytes = session
                .reverify_blob_input(ctx, blob, MAX_FILE as usize)
                .await?;
            if hash(&bytes) != digest {
                return Err(Error::Conflict("seed blob content changed".into()));
            }
        }
        if let (Some(blob), Some(digest)) =
            (&payload.upstream_blob_digest, &payload.upstream_digest)
        {
            let bytes = session
                .reverify_blob_input(ctx, blob, MAX_FILE as usize)
                .await?;
            if hash(&bytes) != *digest {
                return Err(Error::Conflict("upstream seed blob changed".into()));
            }
        }
        Ok(())
    }

    async fn read_material(ctx: &Context, store: &Store, id: &str) -> Result<ReadSeedInstall> {
        Self::read_material_for(ctx, store, id, SeedAccess::Exact).await
    }

    async fn read_material_for(
        ctx: &Context,
        store: &Store,
        id: &str,
        access: SeedAccess,
    ) -> Result<ReadSeedInstall> {
        ctx.require(&[Role::Admin, Role::Worker])?;
        let mut session = store.session().await?;
        let raw: serde_json::Value = session.need(ctx, "artifact", id).await?;
        let current = match raw["schema_version"].as_str() {
            Some(E16_CURRENT_SEED_INSTALL_SCHEMA) => {
                let current: E16Envelope<SeedInstallPayloadV2> =
                    serde_json::from_value(raw.clone())
                        .map_err(|_| Error::Conflict("seed install is invalid".into()))?;
                let p = &current.payload;
                let identity = SeedIdentity {
                    publisher: p.publisher.clone(),
                    asset_id: p.asset_id.clone(),
                    kind: p.kind.clone(),
                };
                let expected = fingerprint(&(
                    E16_CURRENT_SEED_INSTALL_SCHEMA,
                    &current.request_key,
                    &identity,
                    &p.local_identity,
                    p.local_marked,
                    &p.baseline_digest,
                    &p.local_digest,
                    p.upstream_digest
                        .as_ref()
                        .ok_or_else(|| Error::Conflict("seed install is invalid".into()))?,
                    &p.upstream_path,
                    &p.environment_digest,
                    &current.source_refs,
                    &p.compiler_version,
                    &p.confirmed_content_digest,
                    &p.catalog_version,
                ))?;
                if expected != current.input_digest
                    || current.id
                        != format!(
                            "e16-seed-install-{}",
                            fingerprint(&(
                                E16_CURRENT_SEED_INSTALL_SCHEMA,
                                ctx.namespace(),
                                &identity
                            ))?
                        )
                {
                    return Err(Error::Conflict("seed install is invalid".into()));
                }
                Some(current)
            }
            Some(E16_SEED_INSTALL_SCHEMA) => None,
            _ => return Err(Error::Conflict("seed install is invalid".into())),
        };
        let envelope: E16Envelope<SeedInstallPayloadV1> = if let Some(current) = &current {
            current_as_v1(current)
        } else {
            serde_json::from_value(raw.clone())
                .map_err(|_| Error::Conflict("seed install is invalid".into()))?
        };
        let access = if current.is_some()
            && envelope.id == id
            && envelope.payload.status == SeedStatus::Installed
        {
            access
        } else {
            SeedAccess::Exact
        };
        if !matches!(
            envelope.schema_version.as_str(),
            E16_SEED_INSTALL_SCHEMA | E16_CURRENT_SEED_INSTALL_SCHEMA
        ) || envelope.namespace != ctx.namespace()
            || !access.permits_now(ctx, &mut session, &envelope).await?
        {
            return Err(Error::Conflict("seed install is stale or invalid".into()));
        }
        if envelope.payload.status != SeedStatus::Installed {
            return Err(Error::Conflict(
                "seed install content is not finalized".into(),
            ));
        }
        if envelope.payload.upstream_blob_digest.is_some()
            != envelope.payload.upstream_digest.is_some()
        {
            return Err(Error::Conflict(
                "seed upstream blob and digest presence differ".into(),
            ));
        }
        if ctx.role() == Role::Worker && ctx.actor() != envelope.owner_actor {
            return Err(Error::Forbidden);
        }
        verify_sources(&mut session, ctx, &envelope.source_refs).await?;
        session.commit().await?;
        for (blob, digest) in [
            (
                envelope.payload.baseline_blob_digest.as_str(),
                envelope.payload.baseline_digest.as_str(),
            ),
            (
                envelope.payload.local_blob_digest.as_str(),
                envelope.payload.local_digest.as_str(),
            ),
        ] {
            let bytes = store.read_blob(ctx, blob, MAX_FILE as usize).await?;
            if hash(&bytes) != digest {
                return Err(Error::Conflict("seed blob content changed".into()));
            }
        }
        if let (Some(blob), Some(digest)) = (
            &envelope.payload.upstream_blob_digest,
            &envelope.payload.upstream_digest,
        ) {
            let bytes = store.read_blob(ctx, blob, MAX_FILE as usize).await?;
            if hash(&bytes) != *digest {
                return Err(Error::Conflict("upstream seed blob changed".into()));
            }
        }
        let mut session = store.session().await?;
        let current_raw: serde_json::Value = session.need(ctx, "artifact", id).await?;
        if fingerprint(&current_raw)? != fingerprint(&raw)?
            || !access.permits_now(ctx, &mut session, &envelope).await?
        {
            return Err(Error::Conflict(
                "seed install changed during content read".into(),
            ));
        }
        verify_sources(&mut session, ctx, &envelope.source_refs).await?;
        session.commit().await?;
        Ok(ReadSeedInstall {
            material: envelope,
            current,
            raw,
        })
    }

    pub async fn read_install(
        ctx: &Context,
        store: &Store,
        id: &str,
    ) -> Result<E16Envelope<SeedInstallPayloadV2>> {
        Self::read_material(ctx, store, id)
            .await?
            .current
            .ok_or_else(|| Error::Conflict("seed_install_legacy".into()))
    }

    /// Historical records keep their original version and bytes. This entry
    /// confers no Current comparison, I0, approval, or active-asset authority.
    pub async fn read_legacy_install(
        ctx: &Context,
        store: &Store,
        id: &str,
    ) -> Result<E16Envelope<SeedInstallPayloadV1>> {
        let read = Self::read_material(ctx, store, id).await?;
        if read.current.is_some() {
            return Err(Error::Conflict("seed_install_is_current".into()));
        }
        Ok(read.material)
    }

    pub async fn stage_reset_to_baseline(
        ctx: &Context,
        store: &Store,
        install_id: &str,
        request_key: &str,
        environment_digest: &str,
        compiler_version: &str,
    ) -> Result<E16Envelope<StagedAssetPayload>> {
        ctx.require(&[Role::Admin])?;
        identifier(request_key)?;
        identifier(compiler_version)?;
        validate_digest(environment_digest, "environment_digest")?;
        let ReadSeedInstall {
            material: install,
            raw: install_raw,
            ..
        } = Self::read_material_for(ctx, store, install_id, SeedAccess::CurrentReset).await?;
        if install.owner_actor != ctx.actor()
            || install.payload.environment_digest != environment_digest
            || install.payload.status != SeedStatus::Installed
        {
            return Err(Error::Conflict(
                "seed reset environment/owner/status differs".into(),
            ));
        }
        let baseline = store
            .read_blob(
                ctx,
                &install.payload.baseline_blob_digest,
                MAX_FILE as usize,
            )
            .await?;
        let mut session = store.session().await?;
        let staged = Self::stage_reset_in_session(
            ctx,
            &mut session,
            &install,
            &fingerprint(&install_raw)?,
            &baseline,
            request_key,
            compiler_version,
        )
        .await?;
        session.commit().await?;
        Ok(staged)
    }

    /// The in-transaction reset kernel of the `seed.reset_stage` management
    /// handler. An administrator restoring the safe B must check the current
    /// environment, the sources and the authorization (§11.1), so nothing of
    /// the three is a parameter: the install is read in this session and must
    /// be a Current record of the caller that is Installed and still a valid
    /// image; the current environment is read from the live run the request
    /// names, in this same session, and must equal the install's own
    /// environment label. The caller owns the single registered write session
    /// and commits it; `request_key` was checked at the entry.
    pub(crate) async fn stage_reset_managed_in_session(
        ctx: &Context,
        session: &mut Session,
        install_id: &str,
        request_key: &str,
        run_id: &str,
        private_input_ref: &str,
    ) -> Result<E16Envelope<StagedAssetPayload>> {
        let raw: serde_json::Value = session.need(ctx, "artifact", install_id).await?;
        match raw["schema_version"].as_str() {
            Some(E16_CURRENT_SEED_INSTALL_SCHEMA) => {}
            Some(E16_SEED_INSTALL_SCHEMA) => {
                return Err(Error::Conflict("seed_install_legacy".into()));
            }
            _ => return Err(Error::Conflict("seed install is invalid".into())),
        }
        let install: E16Envelope<SeedInstallPayloadV2> = serde_json::from_value(raw.clone())
            .map_err(|_| Error::Conflict("seed install is invalid".into()))?;
        if install.owner_actor != ctx.actor() {
            return Err(Error::Conflict("seed reset owner differs".into()));
        }
        Self::verify_installed_image_for(ctx, session, &install, SeedAccess::CurrentReset).await?;
        if current_watermark(session, ctx).await? > install.revoke_watermark
            && (install.id != install_id
                || !session
                    .seed_reset_artifact_live(ctx, private_input_ref)
                    .await?)
        {
            return Err(Error::Conflict(
                "seed reset sources cannot be verified".into(),
            ));
        }
        let snapshot = crate::release_store::ReleaseStore::validate_run_snapshot_live_in_session(
            ctx, session, run_id,
        )
        .await?;
        // The accepted input must already depend on the snapshot it uses.
        if !session
            .dependency_edges(ctx, "artifact", private_input_ref)
            .await?
            .iter()
            .any(|(kind, id)| kind == "artifact" && id == &snapshot.id)
        {
            return Err(Error::NotFound);
        }
        if snapshot.expected_environment_digest()? != install.payload.environment_digest {
            return Err(Error::Conflict("seed reset environment differs".into()));
        }
        let baseline = session
            .reverify_blob_input(
                ctx,
                &install.payload.baseline_blob_digest,
                MAX_FILE as usize,
            )
            .await?;
        Self::stage_reset_in_session(
            ctx,
            session,
            &current_as_v1(&install),
            &fingerprint(&raw)?,
            &baseline,
            request_key,
            &install.payload.compiler_version,
        )
        .await
    }

    /// The staging tail the public API and the management handler share; it
    /// never commits. B is checked against the install and, for a builtin,
    /// against the compiled-in catalog. The staged asset id, its source
    /// closure (the install's sources and the install) and its input digest
    /// are derived; the watermark and the sources are judged in the caller's
    /// session. A replay of the request key's existing image returns that
    /// image. Only a new staging is a new derivation, and it is admitted
    /// against the instance-wide staging and Skill limits after the replay
    /// branch and before the first write (§3.3.1, §3.3.2).
    async fn stage_reset_in_session(
        ctx: &Context,
        session: &mut Session,
        install: &E16Envelope<SeedInstallPayloadV1>,
        install_digest: &str,
        baseline: &[u8],
        request_key: &str,
        compiler_version: &str,
    ) -> Result<E16Envelope<StagedAssetPayload>> {
        if hash(baseline) != install.payload.baseline_digest {
            return Err(Error::Conflict("seed baseline blob is corrupt".into()));
        }
        if install.payload.publisher == "rsia.builtin" {
            let entry = builtin_entry(&SeedIdentity {
                publisher: install.payload.publisher.clone(),
                asset_id: install.payload.asset_id.clone(),
                kind: install.payload.kind.clone(),
            })?;
            if hash(baseline) != entry.content_sha256 {
                return Err(Error::Invalid("seed_catalog_mismatch".into()));
            }
        }
        let environment_digest = install.payload.environment_digest.as_str();
        let id = e16_storage_id("staged-asset", ctx.namespace(), ctx.actor(), request_key)?;
        let mut sources = install.source_refs.clone();
        sources.push(E16SourceRef {
            kind: "artifact".into(),
            id: install.id.clone(),
            digest: install_digest.into(),
        });
        let sources = canonical_sources(sources)?;
        let input_digest = fingerprint(&(
            install.id.as_str(),
            request_key,
            environment_digest,
            compiler_version,
            install.payload.baseline_digest.as_str(),
        ))?;
        let watermark = current_watermark(session, ctx).await?;
        let access = if install.schema_version == E16_CURRENT_SEED_INSTALL_SCHEMA
            && install.payload.status == SeedStatus::Installed
        {
            SeedAccess::CurrentReset
        } else {
            SeedAccess::Exact
        };
        if !access.permits(ctx, session, install, watermark).await? {
            return Err(Error::Conflict("seed install watermark advanced".into()));
        }
        verify_sources(session, ctx, &sources).await?;
        let payload = StagedAssetPayload {
            publisher: install.payload.publisher.clone(),
            asset_id: install.payload.asset_id.clone(),
            package_kind: install.payload.kind.clone(),
            manifest_digest: fingerprint(&install.payload)?,
            content_blob_digest: install.payload.baseline_blob_digest.clone(),
            content_bytes: baseline.len() as u64,
            baseline_digest: install.payload.baseline_digest.clone(),
            local_digest: install.payload.local_digest.clone(),
            upstream_digest: install.payload.upstream_digest.clone(),
            environment_digest: environment_digest.into(),
            package_schema_version: "rsia.seed.reset.v1".into(),
            compiler_version: compiler_version.into(),
            state: StagedAssetState::Staged,
            quarantine_reason: None,
            candidate_material: None,
            candidate_ref: None,
        };
        if let Some(existing) = session
            .get::<E16Envelope<StagedAssetPayload>>(ctx, "artifact", &id)
            .await?
        {
            if existing.schema_version != E16_STAGED_ASSET_SCHEMA
                || existing.input_digest != input_digest
                || existing.namespace != ctx.namespace()
                || existing.owner_actor != ctx.actor()
                || existing.source_refs != sources
                || existing.payload.content_blob_digest != install.payload.baseline_blob_digest
                || existing.payload.content_bytes != baseline.len() as u64
                || existing.payload.environment_digest != environment_digest
                // A closed stage is not a new success. A real terminal job
                // replays its historical result before entering this kernel.
                || (matches!(access, SeedAccess::CurrentReset)
                    && existing.payload.state != StagedAssetState::Staged)
                || ((install.revoke_watermark != watermark || existing.revoke_watermark != watermark)
                    && (existing.id != id
                        || existing.request_key != request_key
                        || existing.revoke_watermark < install.revoke_watermark
                        || fingerprint(&existing.payload)? != fingerprint(&payload)?
                        || !access.revalidate(ctx, session, &existing, watermark).await?))
            {
                return Err(Error::Conflict("seed reset request key changed".into()));
            }
            verify_sources(session, ctx, &existing.source_refs).await?;
            return Ok(existing);
        }
        session
            .admit_capacity(&[
                (evo_core::capacity::CapacityItem::StagingPackage, 1),
                (
                    evo_core::capacity::CapacityItem::Skill,
                    u64::from(install.payload.kind == "skill"),
                ),
            ])
            .await?;
        let timestamp = now()?;
        let envelope = E16Envelope {
            schema_version: E16_STAGED_ASSET_SCHEMA.into(),
            id,
            namespace: ctx.namespace().into(),
            owner_actor: ctx.actor().into(),
            request_key: request_key.into(),
            input_digest,
            created_at: timestamp,
            updated_at: timestamp,
            source_refs: sources,
            revoke_watermark: watermark,
            payload,
        };
        put_envelope(session, ctx, &envelope).await?;
        session
            .put_edge(ctx, "artifact", &envelope.id, "artifact", &install.id)
            .await?;
        session
            .audit(ctx, "e16.seed_reset.stage", &envelope.id)
            .await?;
        Ok(envelope)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branches_and_no_silent_activate() {
        let t = SeedTriple {
            bundled: Some(hash(b"baseline")),
            local: Some(hash(b"baseline")),
            upstream: Some(hash(b"upstream")),
            local_marked: true,
            publisher_bundled: "p".into(),
            publisher_local: "p".into(),
            asset_id_bundled: Some("seed-identity".into()),
            asset_id_local: Some("seed-identity".into()),
            kind_bundled: Some("skill".into()),
            kind_local: Some("skill".into()),
        };
        assert_eq!(classify(&t), SeedClass::UpstreamNewer);
        assert!(auto_activate(classify(&t)).is_err());
        let mut u = t.clone();
        u.local_marked = false;
        assert_eq!(classify(&u), SeedClass::MissingMarker);
    }
}
