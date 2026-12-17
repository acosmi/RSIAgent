//! Authenticated HTTP adapter for the shared `HostService`.
//!
//! Tokens are hashed at trusted startup and map to an immutable Context.
//! Request headers and bodies cannot select namespace, actor or role.

use axum::{
    Json, Router,
    body::Bytes,
    extract::{ConnectInfo, FromRef, Path, State},
    http::{Extensions, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use evo_core::{
    Context, Error, Feedback, Inspect, Prepare, Proposal, Role, Validate, hash, identifier,
};
use evo_engine::evidence::StoredTraceAuthority;
use evo_engine::release_store::{AppliedRequestMaterial, TrustedHostExecutionEvidence};
use evo_engine::review::{ReviewRequest, ReviewResponse};
use evo_engine::service::{CompleteHostPrepareConfig, HostService};
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{DeserializeOwned, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Number, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    net::{IpAddr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use tower_http::limit::RequestBodyLimitLayer;

pub const DEFAULT_BIND: &str = "127.0.0.1:7788";
pub const MAX_HTTP_BODY_BYTES: usize = 64 * 1024;
pub const GUARANTEE_TIER: &str = "default_local_single_tenant";
pub const HOST_CLAIMS: &str = "none (reference_host_structural_only)";
const IDENTITY_HEADERS: [&str; 3] = ["x-role", "x-namespace", "x-actor"];
/// The routes and their complete source use these same production paths.
pub const TOOL_ROUTE_PATHS: [&str; 4] = [
    "/v1/tools/prepare",
    "/v1/tools/feedback",
    "/v1/tools/propose",
    "/v1/tools/inspect",
];

pub fn typed_route_tool_source() -> evo_core::Result<evo_core::contract::ToolSourceV1> {
    let schemas = [
        serde_json::to_value(rmcp::schemars::schema_for!(Prepare)),
        serde_json::to_value(rmcp::schemars::schema_for!(Feedback)),
        serde_json::to_value(rmcp::schemars::schema_for!(Proposal)),
        serde_json::to_value(rmcp::schemars::schema_for!(Inspect)),
    ];
    let definitions = evo_core::contract::MODEL_TOOLS
        .into_iter()
        .zip(TOOL_ROUTE_PATHS)
        .zip(schemas)
        .map(|((name, path), schema)| {
            let input_schema = schema.map_err(|_| Error::Internal)?;
            Ok(json!({"name":name,"path":path,"method":"POST","input_schema":input_schema}))
        })
        .collect::<evo_core::Result<Vec<_>>>()?;
    let source = evo_core::contract::ToolSourceV1 {
        schema_version: evo_core::contract::TOOL_SOURCE_SCHEMA.into(),
        domain: "http_protocol".into(),
        producer_id: "evo-http.typed_routes".into(),
        producer_version: "rsia.http_typed_routes.v1".into(),
        definitions,
    };
    source.validate()?;
    Ok(source)
}

#[derive(Debug, Clone)]
pub struct AuthIdentity {
    namespace: String,
    actor: String,
    role: Role,
}

impl AuthIdentity {
    pub fn new(namespace: &str, actor: &str, role: Role) -> evo_core::Result<Self> {
        let context = Context::new(namespace, actor, role)?;
        Ok(Self {
            namespace: context.namespace().into(),
            actor: context.actor().into(),
            role: context.role(),
        })
    }

    fn context(&self) -> evo_core::Result<Context> {
        Context::new(&self.namespace, &self.actor, self.role)
    }
}

#[derive(Debug, Clone, Default)]
pub struct AuthRegistry {
    identities: Arc<BTreeMap<String, AuthIdentity>>,
}

impl AuthRegistry {
    pub fn from_plaintext(entries: Vec<(String, AuthIdentity)>) -> evo_core::Result<Self> {
        let mut identities = BTreeMap::new();
        for (token, identity) in entries {
            if token.len() < 16 || token.len() > 4096 || token.contains(['\0', '\n', '\r']) {
                return Err(Error::Invalid(
                    "auth token must be 16..=4096 bytes without control separators".into(),
                ));
            }
            let digest = hash(token.as_bytes());
            if identities.insert(digest, identity).is_some() {
                return Err(Error::Conflict("duplicate auth token".into()));
            }
        }
        Ok(Self {
            identities: Arc::new(identities),
        })
    }

    pub fn is_configured(&self) -> bool {
        !self.identities.is_empty()
    }

    pub fn management_contexts(&self) -> evo_core::Result<Vec<Context>> {
        self.identities
            .values()
            .filter(|identity| matches!(identity.role, Role::Admin | Role::Evaluator))
            .map(AuthIdentity::context)
            .collect()
    }

    fn authenticate(&self, headers: &HeaderMap) -> std::result::Result<Context, HttpError> {
        if !self.is_configured() {
            return Err(HttpError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "authentication_not_configured",
            ));
        }
        reject_identity_headers(headers)?;
        let raw = headers
            .get("authorization")
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| HttpError::new(StatusCode::UNAUTHORIZED, "bearer_token_required"))?;
        let token = raw
            .strip_prefix("Bearer ")
            .filter(|token| !token.is_empty())
            .ok_or_else(|| HttpError::new(StatusCode::UNAUTHORIZED, "bearer_token_required"))?;
        let identity = self
            .identities
            .get(&hash(token.as_bytes()))
            .ok_or_else(|| HttpError::new(StatusCode::UNAUTHORIZED, "invalid_bearer_token"))?;
        identity.context().map_err(HttpError::from)
    }
}

#[derive(Clone)]
pub struct HttpState {
    pub service: HostService,
    pub prepare_config: CompleteHostPrepareConfig,
    pub auth: AuthRegistry,
    pub management: evo_engine::dispatch::ManagementDispatcher,
}

/// Process-lifetime shutdown signal exposed to `GET /healthz` so loopback
/// probes observe `503 {"error":{"code":"shutting_down"}}` during graceful
/// drain without changing `HttpState`'s public fields (01 §3.4).
#[derive(Debug, Clone, Default)]
pub struct HealthControl {
    shutting_down: Arc<AtomicBool>,
}

impl HealthControl {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn start_shutdown(&self) {
        self.shutting_down.store(true, Ordering::SeqCst);
    }

    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::SeqCst)
    }
}

/// Authenticated `GET /v1/health` response payload (01 §1.2, §1.3, §3.4).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HealthResponseV1 {
    pub version: String,
    pub git_sha: String,
    pub schema_digests: BTreeMap<String, String>,
    pub guarantee_tier: String,
    pub capability_level: evo_core::contract::CapabilityLevel,
    pub host_claims: String,
    pub bank_epoch_id: Option<String>,
    pub enabled_capabilities: Vec<String>,
}

#[derive(Clone)]
struct AppState {
    http: HttpState,
    health: HealthControl,
}

impl FromRef<AppState> for HttpState {
    fn from_ref(state: &AppState) -> Self {
        state.http.clone()
    }
}

impl FromRef<AppState> for HealthControl {
    fn from_ref(state: &AppState) -> Self {
        state.health.clone()
    }
}

pub fn router(state: HttpState) -> Router {
    router_with_health(state, HealthControl::default())
}

pub fn router_with_health(state: HttpState, health: HealthControl) -> Router {
    // The typed routes and this state's configuration are fixed once the
    // server is built, so their complete sources are compared once here.
    let typed_routes_match = typed_route_tool_source()
        .is_ok_and(|source| source == state.prepare_config.system_snapshot.tool_source);
    Router::new()
        .route("/healthz", get(healthz))
        .route("/v1/health", get(v1_health))
        .route(
            TOOL_ROUTE_PATHS[0],
            post(
                move |state: State<HttpState>, headers: HeaderMap, body: Bytes| {
                    prepare(state, headers, body, typed_routes_match)
                },
            ),
        )
        .route(TOOL_ROUTE_PATHS[1], post(feedback))
        .route(TOOL_ROUTE_PATHS[2], post(propose))
        .route(TOOL_ROUTE_PATHS[3], post(inspect))
        .route("/v1/host/trace", post(record_trace))
        .route("/v1/host/snapshot", post(read_snapshot))
        .route("/v1/host/application", post(record_application))
        // The registered synchronous read-only review view lives on the
        // dispatch plane at its concat-derived route (plan §6.1.2 L734,
        // §6.5 L863). This explicit static segment takes precedence over the
        // `/v1/manage/{operation}` wildcard below (axum/matchit static-over-
        // param priority), so control.review never reaches the async job
        // dispatcher and never creates a job, private input, audit or call.
        .route(evo_core::management_registry::REVIEW_ROUTE, post(review))
        .route("/v1/manage/{operation}", post(management))
        .route("/v1/manage/jobs/{job_id}", get(management_status))
        .route("/v1/manage/jobs/{job_id}/cancel", post(management_cancel))
        .layer(RequestBodyLimitLayer::new(MAX_HTTP_BODY_BYTES))
        .with_state(AppState {
            http: state,
            health,
        })
}

fn reject_identity_headers(headers: &HeaderMap) -> std::result::Result<(), HttpError> {
    for forbidden in IDENTITY_HEADERS {
        if headers.contains_key(forbidden) {
            return Err(HttpError::new(
                StatusCode::FORBIDDEN,
                "identity_headers_forbidden",
            ));
        }
    }
    Ok(())
}

fn is_loopback_peer(peer: Option<ConnectInfo<SocketAddr>>) -> bool {
    let Some(ConnectInfo(addr)) = peer else {
        return false;
    };
    match addr.ip() {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}

fn require_empty_body(headers: &HeaderMap, body: &Bytes) -> std::result::Result<(), HttpError> {
    if !body.is_empty() {
        return Err(HttpError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "payload_too_large",
        ));
    }
    if let Some(raw_len) = headers.get("content-length") {
        let parsed = raw_len
            .to_str()
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok());
        if parsed != Some(0) {
            return Err(HttpError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
            ));
        }
    }
    Ok(())
}

/// Unauthenticated loopback-only zero-side-effect health probe (01 §3.4).
/// Fails closed with `403 forbidden` whenever `ConnectInfo<SocketAddr>` is
/// missing or non-loopback; never trusts proxy forwarding or `Host` headers.
async fn healthz(
    State(health): State<HealthControl>,
    extensions: Extensions,
    headers: HeaderMap,
    body: Bytes,
) -> std::result::Result<Json<Value>, HttpError> {
    let peer = extensions.get::<ConnectInfo<SocketAddr>>().copied();
    if !is_loopback_peer(peer) {
        return Err(HttpError::new(StatusCode::FORBIDDEN, "forbidden"));
    }
    reject_identity_headers(&headers)?;
    require_empty_body(&headers, &body)?;
    if health.is_shutting_down() {
        return Err(HttpError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "shutting_down",
        ));
    }
    Ok(Json(json!({"status": "ok"})))
}

/// Authenticated zero-side-effect metadata health endpoint (01 §1.2, §1.3, §3.4).
async fn v1_health(
    State(state): State<HttpState>,
    headers: HeaderMap,
    body: Bytes,
) -> std::result::Result<Json<HealthResponseV1>, HttpError> {
    let caller = state.auth.authenticate(&headers)?;
    caller.require(&[Role::Agent, Role::Host, Role::Admin, Role::Evaluator])?;
    require_empty_body(&headers, &body)?;

    let mut capabilities = BTreeSet::from([
        "host_surface_v3".to_string(),
        "management_dispatch".to_string(),
        "v1_tools".to_string(),
    ]);
    if state.prepare_config.evolution_enabled {
        capabilities.insert("evolution".to_string());
    }
    if state
        .service
        .store()
        .probe_compose_enabled_readonly(caller.namespace())
        .await?
    {
        capabilities.insert("probe_compose".to_string());
    }

    Ok(Json(HealthResponseV1 {
        version: env!("CARGO_PKG_VERSION").to_string(),
        git_sha: env!("RSIA_BUILD_GIT_SHA").to_string(),
        schema_digests: evo_storage::schema_digests(),
        guarantee_tier: GUARANTEE_TIER.to_string(),
        capability_level: state.prepare_config.capability_level,
        host_claims: HOST_CLAIMS.to_string(),
        bank_epoch_id: None,
        enabled_capabilities: capabilities.into_iter().collect(),
    }))
}

async fn prepare(
    State(state): State<HttpState>,
    headers: HeaderMap,
    body: Bytes,
    typed_routes_match: bool,
) -> std::result::Result<Json<Value>, HttpError> {
    let caller = state.auth.authenticate(&headers)?;
    let request: Prepare = strict_typed(&body, "invalid_prepare_payload")?;
    if !typed_routes_match {
        // The service is never reached; refuse with its caller/request/config
        // priority before reporting the differing actual route source.
        caller.require(&[Role::Agent])?;
        if caller.namespace() != state.service.trusted_namespace() {
            return Err(Error::Forbidden.into());
        }
        request.validate()?;
        state.prepare_config.validate()?;
        return Err(Error::Conflict(
            "HTTP complete source differs from actual typed routes".into(),
        )
        .into());
    }
    let result = state
        .service
        .prepare_complete(&caller, request, &state.prepare_config)
        .await?;
    to_json(result)
}

async fn feedback(
    State(state): State<HttpState>,
    headers: HeaderMap,
    body: Bytes,
) -> std::result::Result<Json<Value>, HttpError> {
    let caller = state.auth.authenticate(&headers)?;
    let request: Feedback = strict_typed(&body, "invalid_feedback_payload")?;
    to_json(state.service.feedback(&caller, request).await?)
}

async fn propose(
    State(state): State<HttpState>,
    headers: HeaderMap,
    body: Bytes,
) -> std::result::Result<Json<Value>, HttpError> {
    let caller = state.auth.authenticate(&headers)?;
    let request: Proposal = strict_typed(&body, "invalid_proposal_payload")?;
    to_json(state.service.propose(&caller, request).await?)
}

async fn inspect(
    State(state): State<HttpState>,
    headers: HeaderMap,
    body: Bytes,
) -> std::result::Result<Json<Value>, HttpError> {
    let caller = state.auth.authenticate(&headers)?;
    let request: Inspect = strict_typed(&body, "invalid_inspect_payload")?;
    Ok(Json(state.service.inspect(&caller, request).await?))
}

async fn review(
    State(state): State<HttpState>,
    headers: HeaderMap,
    body: Bytes,
) -> std::result::Result<Json<ReviewResponse>, HttpError> {
    let caller = state.auth.authenticate(&headers)?;
    state
        .service
        .authorize_review(&caller)
        .map_err(|_| HttpError::new(StatusCode::NOT_FOUND, "review_unavailable"))?;
    let value = parse_unique_value(&body, "invalid_review_payload")?;
    let request: ReviewRequest = serde_json::from_value(value)
        .map_err(|_| HttpError::new(StatusCode::BAD_REQUEST, "invalid_review_payload"))?;
    let response = state
        .service
        .review(&caller, request)
        .await
        .map_err(|error| match error {
            Error::Forbidden | Error::NotFound => {
                HttpError::new(StatusCode::NOT_FOUND, "review_unavailable")
            }
            Error::Invalid(_) => HttpError::new(StatusCode::BAD_REQUEST, "invalid_review_payload"),
            _ => HttpError::new(StatusCode::INTERNAL_SERVER_ERROR, "review_internal_error"),
        })?;
    Ok(Json(response))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostApplicationInput {
    pub run_id: String,
    pub actual_request_material: AppliedRequestMaterial,
    pub environment_digest: String,
    pub host_surface_digest: String,
    pub host_capabilities_digest: String,
    #[serde(default)]
    pub offered: Vec<String>,
    #[serde(default)]
    pub attached: Vec<String>,
    #[serde(default)]
    pub used: Vec<String>,
    pub execution_receipt_id: Option<String>,
    pub truncated: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HostSnapshotInput {
    run_id: String,
}

async fn read_snapshot(
    State(state): State<HttpState>,
    headers: HeaderMap,
    body: Bytes,
) -> std::result::Result<Json<Value>, HttpError> {
    let caller = state.auth.authenticate(&headers)?;
    let input: HostSnapshotInput = strict_typed(&body, "invalid_snapshot_payload")?;
    to_json(
        state
            .service
            .read_run_snapshot(&caller, &input.run_id)
            .await?,
    )
}

async fn record_trace(
    State(state): State<HttpState>,
    headers: HeaderMap,
    body: Bytes,
) -> std::result::Result<Json<Value>, HttpError> {
    let caller = state.auth.authenticate(&headers)?;
    let authority: StoredTraceAuthority = strict_typed(&body, "invalid_trace_payload")?;
    state.service.record_trace(&caller, &authority).await?;
    Ok(Json(json!({"id":authority.record.id,"stored":true})))
}

async fn record_application(
    State(state): State<HttpState>,
    headers: HeaderMap,
    body: Bytes,
) -> std::result::Result<Json<Value>, HttpError> {
    let caller = state.auth.authenticate(&headers)?;
    let input: HostApplicationInput = strict_typed(&body, "invalid_application_payload")?;
    identifier(&input.run_id)?;
    let result = state
        .service
        .record_application(
            &caller,
            &input.run_id,
            TrustedHostExecutionEvidence {
                actual_request_material: input.actual_request_material,
                environment_digest: input.environment_digest,
                host_surface_digest: input.host_surface_digest,
                host_capabilities_digest: input.host_capabilities_digest,
                offered: input.offered,
                attached: input.attached,
                used: input.used,
                execution_receipt_id: input.execution_receipt_id,
                truncated: input.truncated,
            },
        )
        .await?;
    to_json(result)
}

async fn management(
    State(state): State<HttpState>,
    Path(operation): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> std::result::Result<Json<Value>, HttpError> {
    let caller = state.auth.authenticate(&headers)?;
    if matches!(
        operation.as_str(),
        "backup.create"
            | "budget.root.authorize"
            | "budget.stage_plan.bind"
            | "budget.calls.list_open"
            | "budget.call.reconcile"
    ) {
        caller.require(&[Role::Admin])?;
    }
    let body = parse_unique_value(&body, "invalid_management_payload")?;
    reject_body_identity(&body)?;
    let result = state
        .management
        .submit_status_view(&caller, &operation, body)
        .await
        .map_err(|error| match error {
            Error::Invalid(message) if message == "unknown_management_operation" => {
                HttpError::new(StatusCode::BAD_REQUEST, "unknown_management_operation")
            }
            Error::Invalid(message) if message == "management_operation_plane_mismatch" => {
                HttpError::new(
                    StatusCode::BAD_REQUEST,
                    "management_operation_plane_mismatch",
                )
            }
            Error::Invalid(message) if message == "management_operation_not_wired" => {
                HttpError::new(StatusCode::BAD_REQUEST, "management_operation_not_wired")
            }
            error => error.into(),
        })?;
    to_json(result)
}

async fn management_status(
    State(state): State<HttpState>,
    Path(job_id): Path<String>,
    headers: HeaderMap,
) -> std::result::Result<Json<Value>, HttpError> {
    let caller = state.auth.authenticate(&headers)?;
    to_json(state.management.status_view(&caller, &job_id).await?)
}

async fn management_cancel(
    State(state): State<HttpState>,
    Path(job_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> std::result::Result<Json<Value>, HttpError> {
    let caller = state.auth.authenticate(&headers)?;
    let value = parse_unique_value(&body, "invalid_management_cancel_payload")?;
    reject_body_identity(&value)?;
    if value != json!({}) {
        return Err(HttpError::new(
            StatusCode::BAD_REQUEST,
            "invalid_management_cancel_payload",
        ));
    }
    state.management.cancel(&caller, &job_id).await?;
    to_json(state.management.status_view(&caller, &job_id).await?)
}

fn reject_body_identity(body: &Value) -> std::result::Result<(), HttpError> {
    for key in ["actor", "role", "namespace"] {
        if body.get(key).is_some() {
            return Err(HttpError::new(
                StatusCode::FORBIDDEN,
                "body_identity_forbidden",
            ));
        }
    }
    Ok(())
}

fn strict_typed<T>(body: &[u8], code: &'static str) -> std::result::Result<T, HttpError>
where
    T: DeserializeOwned,
{
    let value = parse_unique_value(body, code)?;
    reject_body_identity(&value)?;
    serde_json::from_slice(body).map_err(|_| HttpError::new(StatusCode::BAD_REQUEST, code))
}

fn parse_unique_value(body: &[u8], code: &'static str) -> std::result::Result<Value, HttpError> {
    let mut deserializer = serde_json::Deserializer::from_slice(body);
    let value = UniqueValue::deserialize(&mut deserializer)
        .map_err(|_| HttpError::new(StatusCode::BAD_REQUEST, code))?;
    deserializer
        .end()
        .map_err(|_| HttpError::new(StatusCode::BAD_REQUEST, code))?;
    Ok(value.0)
}

struct UniqueValue(Value);

impl<'de> Deserialize<'de> for UniqueValue {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(UniqueValueVisitor)
    }
}

struct UniqueValueVisitor;

impl<'de> Visitor<'de> for UniqueValueVisitor {
    type Value = UniqueValue;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("JSON with unique object keys")
    }

    fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
        Ok(UniqueValue(Value::Null))
    }

    fn visit_none<E>(self) -> std::result::Result<Self::Value, E> {
        Ok(UniqueValue(Value::Null))
    }

    fn visit_bool<E>(self, value: bool) -> std::result::Result<Self::Value, E> {
        Ok(UniqueValue(Value::Bool(value)))
    }

    fn visit_i64<E>(self, value: i64) -> std::result::Result<Self::Value, E> {
        Ok(UniqueValue(Value::Number(value.into())))
    }

    fn visit_u64<E>(self, value: u64) -> std::result::Result<Self::Value, E> {
        Ok(UniqueValue(Value::Number(value.into())))
    }

    fn visit_f64<E>(self, value: f64) -> std::result::Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        Number::from_f64(value)
            .map(Value::Number)
            .map(UniqueValue)
            .ok_or_else(|| E::custom("non-finite JSON number"))
    }

    fn visit_str<E>(self, value: &str) -> std::result::Result<Self::Value, E> {
        Ok(UniqueValue(Value::String(value.into())))
    }

    fn visit_string<E>(self, value: String) -> std::result::Result<Self::Value, E> {
        Ok(UniqueValue(Value::String(value)))
    }

    fn visit_seq<A>(self, mut sequence: A) -> std::result::Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut values = Vec::new();
        while let Some(value) = sequence.next_element::<UniqueValue>()? {
            values.push(value.0);
        }
        Ok(UniqueValue(Value::Array(values)))
    }

    fn visit_map<A>(self, mut object: A) -> std::result::Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut keys = BTreeSet::new();
        let mut values = Map::new();
        while let Some(key) = object.next_key::<String>()? {
            if !keys.insert(key.clone()) {
                return Err(serde::de::Error::custom(format!(
                    "duplicate JSON key: {key}"
                )));
            }
            let value = object.next_value::<UniqueValue>()?;
            values.insert(key, value.0);
        }
        Ok(UniqueValue(Value::Object(values)))
    }
}

fn to_json<T: Serialize>(value: T) -> std::result::Result<Json<Value>, HttpError> {
    serde_json::to_value(value)
        .map(Json)
        .map_err(|_| HttpError::from(Error::Internal))
}

#[derive(Debug)]
struct HttpError {
    status: StatusCode,
    code: &'static str,
    details: Option<evo_core::capacity::CapacityConflict>,
}

impl HttpError {
    fn new(status: StatusCode, code: &'static str) -> Self {
        Self {
            status,
            code,
            details: None,
        }
    }
}

impl From<Error> for HttpError {
    fn from(error: Error) -> Self {
        match error {
            Error::Invalid(_) => Self::new(StatusCode::BAD_REQUEST, "invalid_input"),
            Error::Forbidden => Self::new(StatusCode::FORBIDDEN, "forbidden"),
            Error::NotFound => Self::new(StatusCode::NOT_FOUND, "not_found"),
            Error::Conflict(_) => Self::new(StatusCode::CONFLICT, "conflict"),
            Error::Capacity(details) => Self {
                status: StatusCode::CONFLICT,
                code: "conflict",
                details: Some(details),
            },
            Error::Budget => Self::new(StatusCode::TOO_MANY_REQUESTS, "budget_unavailable"),
            Error::Cancelled => Self::new(StatusCode::CONFLICT, "cancelled"),
            Error::ClockRegressed => Self::new(StatusCode::CONFLICT, "clock_regressed"),
            Error::OccurrenceTimeColumnInvalid => {
                Self::new(StatusCode::CONFLICT, "occurrence_time_column_invalid")
            }
            Error::Internal => Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal_error"),
        }
    }
}

impl IntoResponse for HttpError {
    fn into_response(self) -> Response {
        let mut body = json!({"error":{"code":self.code}});
        if let Some(details) = self.details {
            body["error"]["details"] = json!(details);
        }
        (self.status, Json(body)).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_hashes_tokens_and_rejects_short_secrets() {
        let identity = AuthIdentity::new("n", "a", Role::Agent).unwrap();
        assert!(AuthRegistry::from_plaintext(vec![("short".into(), identity.clone())]).is_err());
        let registry =
            AuthRegistry::from_plaintext(vec![("0123456789abcdef".into(), identity)]).unwrap();
        assert!(registry.is_configured());
        assert!(!registry.identities.contains_key("0123456789abcdef"));
    }

    #[test]
    fn body_cannot_mint_admin() {
        assert!(reject_body_identity(&json!({"actor":"root","role":"admin"})).is_err());
        assert!(reject_body_identity(&json!({"goal":"x"})).is_ok());
    }
    #[tokio::test]
    async fn clock_regression_is_a_409_with_only_its_public_code() {
        let response = HttpError::from(Error::ClockRegressed).into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let bytes = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
            json!({"error":{"code":"clock_regressed"}})
        );
    }
    #[tokio::test]
    async fn capacity_conflict_keeps_http_409_and_typed_details() {
        let detail = evo_core::capacity::CapacityConflict {
            item: evo_core::capacity::CapacityItem::Skill,
            used: 1000,
            limit: 1000,
            delta: 1,
        };
        let response = HttpError::from(Error::Capacity(detail.clone())).into_response();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let bytes = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap(),
            json!({"error":{"code":"conflict","details":detail}})
        );
        let old = HttpError::from(Error::Conflict("private conflict".into())).into_response();
        assert_eq!(old.status(), StatusCode::CONFLICT);
        let bytes = axum::body::to_bytes(old.into_body(), 1024).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap(),
            json!({"error":{"code":"conflict"}})
        );
    }
}
