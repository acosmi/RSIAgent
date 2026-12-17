use anyhow::{Context as _, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use evo_core::contract::{
    CapabilityLevel, HostCapabilities, HostSurfaceClassificationV2, HostSurfaceRegistrationV2,
    ReviewedHostSourceEnvelopeV1, SurfaceCoverage, SystemSnapshot,
};
use evo_core::{Context, Role, hash};
use evo_engine::data_directory_lock::DataDirectoryLock;
use evo_engine::service::{CompleteHostPrepareConfig, HostPrepareConfig, HostService};
use evo_engine::startup_gate::GateDecision;
#[cfg(test)]
use evo_engine::startup_gate::{DATA_LOCK_FILE, data_directory};
use evo_http::{AuthIdentity, AuthRegistry, DEFAULT_BIND, HttpState};
use evo_storage::Store;
use std::{
    collections::BTreeSet,
    net::SocketAddr,
    path::{Path, PathBuf},
};

const GATEWAY_HOST_ACTOR: &str = "reference-host-gateway";
#[derive(Debug, Clone, Copy)]
enum StructuralProtocol {
    Mcp,
    Http,
}
impl StructuralProtocol {
    fn host_id(self) -> &'static str {
        match self {
            Self::Mcp => "rsia-mcp-structural-gateway",
            Self::Http => "rsia-http-structural-gateway",
        }
    }
    fn surface_id(self) -> &'static str {
        match self {
            Self::Mcp => "rsia-mcp-structural-surface-v3",
            Self::Http => "rsia-http-structural-surface-v3",
        }
    }
}
fn http_prepare_config(config: &HostPrepareConfig) -> evo_core::Result<CompleteHostPrepareConfig> {
    CompleteHostPrepareConfig::from_producer(config, evo_http::typed_route_tool_source()?)
}

async fn review_client(
    kind: ReviewKindArgument,
    id: String,
    detail: ReviewDetailArgument,
    url: String,
    auth_token: String,
) -> Result<()> {
    let mut base =
        reqwest::Url::parse(&url).map_err(|_| anyhow::anyhow!("invalid review service URL"))?;
    let host = base.host_str().unwrap_or("").trim_matches(['[', ']']);
    let local = host == "localhost"
        || host.parse::<std::net::IpAddr>().is_ok_and(|ip| match ip {
            std::net::IpAddr::V4(ip) => ip.is_loopback() || ip.is_private(),
            std::net::IpAddr::V6(ip) => {
                ip.is_loopback()
                    || ip.segments()[0] & 0xfe00 == 0xfc00
                    || ip.segments()[0] & 0xffc0 == 0xfe80
            }
        });
    if !local
        || !matches!(base.scheme(), "http" | "https")
        || !base.username().is_empty()
        || base.password().is_some()
        || base.query().is_some()
        || base.fragment().is_some()
        || !matches!(base.path(), "" | "/")
    {
        bail!("review service URL must identify an authorized local or private HTTP service");
    }
    if auth_token.len() < 16 || auth_token.len() > 4096 || auth_token.chars().any(char::is_control)
    {
        bail!("invalid review authentication");
    }
    let request = evo_engine::review::ReviewRequest {
        kind: match kind {
            ReviewKindArgument::TypedCandidate => evo_engine::review::ReviewKind::TypedCandidate,
            ReviewKindArgument::StageFact => evo_engine::review::ReviewKind::StageFact,
            ReviewKindArgument::FormalReport => evo_engine::review::ReviewKind::FormalReport,
        },
        id,
        detail: match detail {
            ReviewDetailArgument::Metadata => evo_engine::review::ReviewDetail::Metadata,
            ReviewDetailArgument::Exact => evo_engine::review::ReviewDetail::Exact,
        },
    };
    // The canonical dispatch-plane route of the registered review action,
    // concat-derived from the single registry name (plan §6.1.2 L734).
    base.set_path(evo_core::management_registry::REVIEW_ROUTE);
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|_| anyhow::anyhow!("review HTTP client unavailable"))?;
    let response = client
        .post(base)
        .bearer_auth(&auth_token)
        .json(&request)
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("review HTTP request failed"))?;
    let status = response.status();
    let payload: serde_json::Value = response
        .json()
        .await
        .map_err(|_| anyhow::anyhow!("invalid review HTTP response"))?;
    println!("{}", serde_json::to_string_pretty(&payload)?);
    if !status.is_success() {
        bail!("review HTTP request was not successful");
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, ValueEnum)]
#[value(rename_all = "snake_case")]
enum ReviewKindArgument {
    TypedCandidate,
    StageFact,
    FormalReport,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
#[value(rename_all = "snake_case")]
enum ReviewDetailArgument {
    Metadata,
    Exact,
}

#[derive(Debug, Parser)]
#[command(name = "rsia", version, about = "Bounded RSIA host service")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Review stored material through the authenticated HTTP service.
    Review {
        #[arg(long, value_enum)]
        kind: ReviewKindArgument,
        #[arg(long)]
        id: String,
        #[arg(long, value_enum, default_value = "metadata")]
        detail: ReviewDetailArgument,
        #[arg(long, default_value = "http://127.0.0.1:7788")]
        url: String,
    },
    /// Serve the authenticated HTTP API. No token means every sensitive route returns 503.
    Serve {
        #[arg(long, default_value = DEFAULT_BIND)]
        bind: SocketAddr,
        #[arg(long, default_value = "rsia.sqlite3")]
        data: PathBuf,
        #[arg(long, default_value = "default")]
        namespace: String,
        #[arg(long, default_value = "http-agent")]
        actor: String,
        #[arg(long, default_value = "evaluator")]
        evaluator_actor: String,
        /// Current control-plane database that vouches for a restored data directory.
        /// Accepted only for a restored directory that has not been admitted yet.
        #[arg(long)]
        trusted_revocations_db: Option<PathBuf>,
    },
    /// Run the four MCP tools over stdio with a startup-fixed Agent identity.
    Mcp {
        #[arg(long, default_value = "rsia.sqlite3")]
        data: PathBuf,
        #[arg(long, default_value = "default")]
        namespace: String,
        #[arg(long, default_value = "stdio-agent")]
        actor: String,
        /// Current control-plane database that vouches for a restored data directory.
        /// Accepted only for a restored directory that has not been admitted yet.
        #[arg(long)]
        trusted_revocations_db: Option<PathBuf>,
    },
    /// Submit or inspect authenticated management jobs through the HTTP service.
    Manage {
        operation: String,
        #[arg(long, default_value = "http://127.0.0.1:7788")]
        url: String,
        #[arg(long)]
        request_file: Option<PathBuf>,
        #[arg(long)]
        job_id: Option<String>,
    },
}

// These names are fixed by the trusted entry point, never selected by argv.
// Do not attach them to clap: a field without `long` becomes positional.
fn environment_token(name: &str) -> Result<Option<String>> {
    let token = match std::env::var(name) {
        Ok(token) => token,
        Err(std::env::VarError::NotPresent) => return Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => {
            bail!("invalid authentication environment: {name}")
        }
    };
    if token.len() < 16 || token.len() > 4096 || token.chars().any(char::is_control) {
        bail!("invalid authentication environment: {name}");
    }
    Ok(Some(token))
}

fn required_management_token() -> Result<String> {
    environment_token("RSIA_MANAGEMENT_TOKEN")?.context("RSIA_MANAGEMENT_TOKEN is required")
}

fn main() -> Result<()> {
    evo_storage::initialize_private_process_umask()?;
    async_main()
}

#[tokio::main]
async fn async_main() -> Result<()> {
    // Parse diagnostics can contain arbitrary argv values, including a rejected
    // credential. Help/version contain only the fixed argument model.
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) if error.exit_code() == 0 => error.exit(),
        Err(_) => {
            eprintln!("error: unexpected argument or invalid command line; use --help for usage");
            std::process::exit(2);
        }
    };
    match cli.command {
        Command::Review {
            kind,
            id,
            detail,
            url,
        } => {
            let auth_token = required_management_token()?;
            review_client(kind, id, detail, url, auth_token).await?;
        }
        Command::Serve {
            bind,
            data,
            namespace,
            actor,
            evaluator_actor,
            trusted_revocations_db,
        } => {
            let auth_token = environment_token("RSIA_HTTP_TOKEN")?;
            let host_token = environment_token("RSIA_HOST_TOKEN")?;
            let admin_token = environment_token("RSIA_ADMIN_TOKEN")?;
            let evaluator_token = environment_token("RSIA_EVALUATOR_TOKEN")?;
            let (_data_lock, gate) = mount_gate(&data, trusted_revocations_db.as_deref()).await?;
            let (service, prepare_config) =
                bootstrap(&data, &namespace, StructuralProtocol::Http).await?;
            let mounted_store = service.store().clone();
            let serving: Result<()> = async {
                gate.admit()?;
                // The lock proves the previous process and its executions ended; only
                // here, before anything dispatches, may its calls be closed as such.
                let interrupted = service
                    .store()
                    .recover_interrupted_dispatches(evo_core::now()?)
                    .await?;
                eprintln!(
                    "rsia startup interrupted dispatch recovery: recovered={}",
                    interrupted.len()
                );
                let prepare_config = http_prepare_config(&prepare_config)?;
                let mut entries = Vec::new();
                if let Some(token) = auth_token {
                    entries.push((token, AuthIdentity::new(&namespace, &actor, Role::Agent)?));
                }
                if let Some(token) = host_token {
                    entries.push((
                        token,
                        AuthIdentity::new(&namespace, GATEWAY_HOST_ACTOR, Role::Host)?,
                    ));
                }
                if let Some(token) = admin_token {
                    entries.push((
                        token,
                        AuthIdentity::new(&namespace, "service-admin", Role::Admin)?,
                    ));
                }
                if let Some(token) = evaluator_token {
                    entries.push((
                        token,
                        AuthIdentity::new(&namespace, &evaluator_actor, Role::Evaluator)?,
                    ));
                }
                let auth = AuthRegistry::from_plaintext(entries)?;
                // This reference Serve has no configured paid backends. The
                // wired handler returns its fixed blocked state; bootstrap's
                // model_id=disabled is not runtime authority.
                let management =
                    evo_engine::dispatch::ManagementDispatcher::with_optimization_runtime(
                        service.store().clone(),
                        auth.management_contexts()?,
                        None,
                    )?;
                management.recover_pending().await?;
                // Settled model calls whose execution close a crash lost and that carry
                // their persisted response; those without one were closed above, through
                // the lock's evidence, so none is left open here.
                let budget = service
                    .store()
                    .recover_settled_open_executions(
                        &Context::new(&namespace, "service-admin", Role::Admin)?,
                        evo_core::now()?,
                    )
                    .await?;
                eprintln!(
                    "rsia startup budget recovery: closed={} open_without_artifact={}",
                    budget.closed.len(),
                    budget.open_without_artifact.len()
                );
                if !auth.is_configured() {
                    eprintln!("authentication is not configured; sensitive routes will return 503");
                }
                let listener = tokio::net::TcpListener::bind(bind)
                    .await
                    .with_context(|| format!("failed to bind {bind}"))?;
                eprintln!("rsia http listening on {}", listener.local_addr()?);
                let health = evo_http::HealthControl::new();
                axum::serve(
                    listener,
                    evo_http::router_with_health(
                        HttpState {
                            service,
                            prepare_config,
                            auth,
                            management,
                        },
                        health.clone(),
                    )
                    .into_make_service_with_connect_info::<SocketAddr>(),
                )
                .with_graceful_shutdown(shutdown_signal(health))
                .await?;
                Ok(())
            }
            .await;
            mounted_store.close().await;
            serving?;
        }
        Command::Mcp {
            data,
            namespace,
            actor,
            trusted_revocations_db,
        } => {
            let (_data_lock, gate) = mount_gate(&data, trusted_revocations_db.as_deref()).await?;
            let (service, prepare_config) =
                bootstrap(&data, &namespace, StructuralProtocol::Mcp).await?;
            let mounted_store = service.store().clone();
            let serving: Result<()> = async {
                gate.admit()?;
                let caller = Context::new(&namespace, &actor, Role::Agent)?;
                let server = evo_mcp::McpHost::new(service, caller, prepare_config)?;
                evo_mcp::serve_stdio(server)
                    .await
                    .map_err(|error| anyhow::anyhow!(error.to_string()))?;
                Ok(())
            }
            .await;
            mounted_store.close().await;
            serving?;
        }
        Command::Manage {
            operation,
            url,
            request_file,
            job_id,
        } => {
            let auth_token = required_management_token()?;
            let client = reqwest::Client::new();
            let base = url.trim_end_matches('/');
            let response = match operation.as_str() {
                "job.status" => {
                    let job_id = job_id.context("--job-id is required for job.status")?;
                    client
                        .get(format!("{base}/v1/manage/jobs/{job_id}"))
                        .bearer_auth(&auth_token)
                        .send()
                        .await?
                }
                "job.cancel" => {
                    let job_id = job_id.context("--job-id is required for job.cancel")?;
                    client
                        .post(format!("{base}/v1/manage/jobs/{job_id}/cancel"))
                        .bearer_auth(&auth_token)
                        .json(&serde_json::json!({}))
                        .send()
                        .await?
                }
                _ => {
                    let entry = evo_core::management_registry::lookup(&operation);
                    if entry.is_none_or(|entry| {
                        entry.plane != evo_core::management_registry::Plane::Dispatch
                    }) {
                        let reason = if entry.is_none() {
                            "unknown_management_operation"
                        } else {
                            "management_operation_plane_mismatch"
                        };
                        eprintln!(
                            "{}",
                            serde_json::json!({
                                "operation": operation,
                                "status": "unsupported",
                                "reason": reason
                            })
                        );
                        bail!("management operation refused: {reason}");
                    }
                    let path = request_file.context("--request-file is required")?;
                    let body = tokio::fs::read(path).await?;
                    client
                        .post(format!("{base}/v1/manage/{operation}"))
                        .bearer_auth(&auth_token)
                        .header("content-type", "application/json")
                        .body(body)
                        .send()
                        .await?
                }
            };
            let status = response.status();
            let body = response.text().await?;
            println!("{body}");
            if !status.is_success() {
                bail!("management request failed with HTTP {status}");
            }
        }
    }
    Ok(())
}

async fn shutdown_signal(health: evo_http::HealthControl) {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut signal) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            signal.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
    health.start_shutdown();
}

/// E16.5 startup recovery gate, then the data-directory lock.
///
/// The gate runs twice on purpose. The first evaluation happens before the lock
/// exists so that a refusal writes nothing at all (taking the lock creates
/// `.rsia.lock`); the second runs under the lock so the decision that is acted on
/// cannot be raced by another RSIA process. Only a restored directory that is
/// being verified for the first time pays for the second, database-reading pass.
/// The caller admits a verified directory with `GateDecision::admit` after the
/// store is bootstrapped and before anything recovers or serves.
async fn mount_gate(
    data: &Path,
    trusted_revocations_db: Option<&Path>,
) -> Result<(DataDirectoryLock, GateDecision)> {
    let mounted = evo_engine::data_directory_lock::mount_gate(data, trusted_revocations_db).await?;
    // stderr only: stdout is the MCP JSON-RPC channel.
    eprintln!("{}", mounted.1.startup_line());
    Ok(mounted)
}

/// The directory the data-directory lock is taken in, before it is created and
/// canonicalized. It is the startup gate's own definition of the data directory,
/// not a second computation of it: a bare file name (the `--data` default) is the
/// current directory, where the gate also looks for the restore receipt. An empty
/// parent must never reach `canonicalize`, which rejects it.
#[cfg(test)]
fn lock_directory(data: &Path) -> PathBuf {
    data_directory(data)
}

async fn bootstrap(
    data: &Path,
    namespace: &str,
    protocol: StructuralProtocol,
) -> Result<(HostService, HostPrepareConfig)> {
    let store = Store::open(data).await?;
    let initialized: Result<(HostService, HostPrepareConfig)> = async {
        let host = Context::new(namespace, GATEWAY_HOST_ACTOR, Role::Host)?;
        let admin = Context::new(namespace, "service-admin", Role::Admin)?;
        let original = serde_json::json!({"schema_version":"rsia.host_reviewed_declarations.v1","host":protocol.host_id(),"host_version":"1.0.0","declarations":[{"name":"model","value_type":"string","enum_values":[],"default":{"kind":"value","value":"disabled"}}]});
        let source = ReviewedHostSourceEnvelopeV1 {
            schema_version: "rsia.host_source_envelope.v1".into(),
            source_kind: "reviewed_fixture".into(),
            source_schema: "rsia.host_reviewed_declarations.v1".into(),
            extractor_version: "rsia.host_reviewed_declarations.extractor.v1".into(),
            original_utf8: serde_json::to_string(&original)?,
        };
        let raw_source = serde_json::to_string(&source)?;
        evo_engine::hosts::register_reviewed_host_surface_json(
            &admin, &store, protocol.surface_id(), &raw_source,
            HostSurfaceRegistrationV2 {
                adapter_version: "1.0.0".into(),
                classifications: vec![HostSurfaceClassificationV2 {
                    name: "model".into(), coverage: SurfaceCoverage::RuntimeOwned,
                    mapped_field: None, consumer: None,
                    reason: "Structural ToolOnly gateway supplies protocol materials; model execution remains runtime-owned".into(),
                    renamed_from: None,
                    test_ref: None,
                    capability: None,
                }],
                retired: vec![],
            }, None,
        ).await?;
        let prepare_config = HostPrepareConfig {
            profile_id: "default".into(),
            system_snapshot: SystemSnapshot {
                schema_version: "rsia.system_snapshot.v2".into(),
                profile_id: "default".into(),
                host_id: protocol.host_id().into(),
                host_version: "1.0.0".into(),
                model_id: "disabled".into(),
                // The actual protocol constructor supplies the complete definitions.
                tools: vec![],
                mandatory_context_digest: hash(b"reference-host-mandatory-context-v1"),
            },
            host_surface_id: protocol.surface_id().into(),
            host_capabilities: HostCapabilities {
                available: ["fs_read".into()].into_iter().collect::<BTreeSet<_>>(),
                granted: ["fs_read".into()].into_iter().collect::<BTreeSet<_>>(),
            },
            evolution_enabled: true,
            capability_level: CapabilityLevel::ToolOnly,
        };
        Ok((HostService::new(store.clone(), host)?, prepare_config))
    }
    .await;
    if initialized.is_err() {
        store.close().await;
    }
    initialized
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use evo_engine::startup_gate::{
        RESTORE_ADMISSION_FILE, RESTORE_RECEIPT_FILE, RecoveryPosture, StartupGateError,
        deployment_config,
    };

    const FORBIDDEN_SWITCHES: [&str; 5] = [
        "--allow-code-execution",
        "--sandbox",
        "--code-execution",
        "--enable-code-execution",
        "--allow-external-network",
    ];

    /// A unique scratch directory (this binary crate has no tempfile dev-dependency).
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(label: &str) -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "rsia-main-test-{label}-{}-{unique}",
                std::process::id()
            ));
            let mut directory = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt as _;
                directory.mode(0o700);
            }
            directory.create(&path).unwrap();
            Self(path.canonicalize().unwrap())
        }
        fn listing(&self) -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(&self.0)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn serve_and_mcp_accept_no_code_execution_sandbox_or_network_switch() {
        for command in ["serve", "mcp"] {
            assert!(Cli::try_parse_from(["rsia", command]).is_ok(), "{command}");
            for switch in FORBIDDEN_SWITCHES {
                assert!(
                    Cli::try_parse_from(["rsia", command, switch]).is_err(),
                    "{command} {switch}"
                );
                assert!(
                    Cli::try_parse_from(["rsia", command, switch, "true"]).is_err(),
                    "{command} {switch} true"
                );
                assert!(
                    Cli::try_parse_from(["rsia", command, &format!("{switch}=true")]).is_err(),
                    "{command} {switch}=true"
                );
            }
        }
    }

    #[test]
    fn no_serve_or_mcp_argument_or_environment_variable_can_name_code_execution() {
        let command = Cli::command();
        let mut inspected = 0;
        for subcommand in command
            .get_subcommands()
            .filter(|subcommand| matches!(subcommand.get_name(), "serve" | "mcp"))
        {
            for argument in subcommand.get_arguments() {
                inspected += 1;
                let names = [
                    argument.get_id().as_str().to_ascii_lowercase(),
                    argument.get_long().unwrap_or_default().to_ascii_lowercase(),
                    argument
                        .get_env()
                        .map(|name| name.to_string_lossy().to_ascii_lowercase())
                        .unwrap_or_default(),
                ];
                for name in names {
                    for word in ["code", "exec", "sandbox", "network"] {
                        assert!(
                            !name.contains(word),
                            "{} exposes {name:?}",
                            subcommand.get_name()
                        );
                    }
                }
            }
        }
        assert!(inspected > 8, "the serve and mcp arguments were inspected");
    }

    #[test]
    fn trusted_revocations_db_is_a_serve_and_mcp_option_only() {
        for command in ["serve", "mcp"] {
            let parsed = Cli::try_parse_from([
                "rsia",
                command,
                "--trusted-revocations-db",
                "/anchor/rsia.sqlite3",
            ])
            .unwrap_or_else(|error| panic!("{command}: {error}"));
            let anchor = match parsed.command {
                Command::Serve {
                    trusted_revocations_db,
                    ..
                }
                | Command::Mcp {
                    trusted_revocations_db,
                    ..
                } => trusted_revocations_db,
                Command::Manage { .. } | Command::Review { .. } => panic!("unexpected subcommand"),
            };
            assert_eq!(anchor, Some(PathBuf::from("/anchor/rsia.sqlite3")));
            // absent by default
            match Cli::try_parse_from(["rsia", command]).unwrap().command {
                Command::Serve {
                    trusted_revocations_db,
                    ..
                }
                | Command::Mcp {
                    trusted_revocations_db,
                    ..
                } => assert_eq!(trusted_revocations_db, None),
                Command::Manage { .. } | Command::Review { .. } => panic!("unexpected subcommand"),
            }
        }
        let manage = ["rsia", "manage", "job.status"];
        assert!(Cli::try_parse_from(manage).is_ok());
        assert!(
            Cli::try_parse_from(
                manage
                    .into_iter()
                    .chain(["--trusted-revocations-db", "/anchor/rsia.sqlite3"])
            )
            .is_err(),
            "manage is a pure HTTP client and takes no anchor"
        );
    }

    #[test]
    fn the_startup_deployment_config_never_allows_code_execution() {
        for anchor in [None, Some(Path::new("/anchor/rsia.sqlite3"))] {
            let config = deployment_config(anchor);
            assert!(!config.allow_code_execution);
            assert!(!config.sandbox_enabled);
            assert!(!config.allow_external_network);
        }
    }

    #[test]
    fn the_lock_directory_is_the_startup_gate_data_directory() {
        // (`--data` path, its data directory): a bare file name is the current directory
        for (data, directory) in [
            ("rsia.sqlite3", "."),
            ("./rsia.sqlite3", "."),
            ("dir/x.sqlite3", "dir"),
            ("a/b/x.sqlite3", "a/b"),
            ("/var/lib/rsia/rsia.sqlite3", "/var/lib/rsia"),
            ("/rsia.sqlite3", "/"),
        ] {
            let data = Path::new(data);
            assert_eq!(lock_directory(data), Path::new(directory), "{data:?}");
            // one definition: the lock cannot drift from what the startup gate reads
            assert_eq!(lock_directory(data), data_directory(data), "{data:?}");
        }
    }

    #[test]
    fn a_bare_file_name_locks_the_current_directory() {
        // `Path::parent` of a bare file name is empty and `canonicalize` rejects an
        // empty path, so the lock directory must be the resolvable current directory.
        let directory = lock_directory(Path::new("rsia.sqlite3"));
        assert_eq!(
            directory.canonicalize().unwrap(),
            std::env::current_dir().unwrap().canonicalize().unwrap()
        );
    }

    #[test]
    fn the_default_data_path_of_serve_and_mcp_locks_the_current_directory() {
        for command in ["serve", "mcp"] {
            let data = match Cli::try_parse_from(["rsia", command]).unwrap().command {
                Command::Serve { data, .. } | Command::Mcp { data, .. } => data,
                Command::Manage { .. } | Command::Review { .. } => panic!("unexpected subcommand"),
            };
            assert_eq!(data, Path::new("rsia.sqlite3"), "{command}");
            assert_eq!(lock_directory(&data), Path::new("."), "{command}");
        }
    }

    #[test]
    fn the_lock_is_taken_in_the_directory_the_startup_gate_reads() {
        let scratch = Scratch::new("lock-directory");
        // the data directory does not exist yet
        let data = scratch.0.join("nested").join("x.sqlite3");
        let lock = DataDirectoryLock::acquire(&data).unwrap();
        let directory = data_directory(&data);
        assert_eq!(directory, scratch.0.join("nested"));
        assert!(directory.join(DATA_LOCK_FILE).is_file());

        // the lock guards the directory, not one database name or one spelling of its path
        let other = directory.join(".").join("y.sqlite3");
        let error = DataDirectoryLock::acquire(&other).err().unwrap();
        assert!(
            error
                .to_string()
                .starts_with("data directory is already locked by another RSIA process: "),
            "{error}"
        );
        drop(lock);
        assert!(DataDirectoryLock::acquire(&other).is_ok());
    }

    #[tokio::test]
    async fn an_ordinary_directory_mounts_under_the_lock_and_reports_its_posture() {
        let scratch = Scratch::new("normal");
        let data = scratch.0.join("rsia.sqlite3");
        let (lock, gate) = mount_gate(&data, None).await.unwrap();
        assert_eq!(gate.posture(), RecoveryPosture::Normal);
        assert_eq!(
            gate.startup_line(),
            "rsia startup: code_execution=disabled sandbox=unavailable recovery=normal"
        );
        gate.admit().unwrap();
        assert_eq!(scratch.listing(), [DATA_LOCK_FILE]);
        assert!(
            DataDirectoryLock::acquire(&data).is_err(),
            "the mounted directory stays locked"
        );
        drop(lock);
        assert!(DataDirectoryLock::acquire(&data).is_ok());
    }

    #[tokio::test]
    async fn a_refused_startup_writes_nothing_not_even_the_lock_file() {
        // an anchor for a directory that was never restored (and does not exist)
        let scratch = Scratch::new("refused");
        let missing = scratch.0.join("never-created");
        let error = mount_gate(
            &missing.join("rsia.sqlite3"),
            Some(Path::new("/anchor/rsia.sqlite3")),
        )
        .await
        .err()
        .unwrap();
        assert!(
            matches!(
                error.downcast_ref::<StartupGateError>(),
                Some(StartupGateError::Rejected(_))
            ),
            "{error}"
        );
        assert!(error.to_string().starts_with("startup_rejected: "));
        assert!(!missing.exists());

        // a restored directory without an anchor is quarantined before any lock exists
        let restored = scratch.0.join("restored");
        let mut directory = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt as _;
            directory.mode(0o700);
        }
        directory.create(&restored).unwrap();
        for (name, bytes) in [
            (RESTORE_RECEIPT_FILE, &b"{}"[..]),
            ("rsia.sqlite3", &b"not opened"[..]),
        ] {
            use std::io::Write as _;
            let mut options = std::fs::OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt as _;
                options.mode(0o600);
            }
            options
                .open(restored.join(name))
                .unwrap()
                .write_all(bytes)
                .unwrap();
        }
        let before = std::fs::read_dir(&restored).unwrap().count();
        let error = mount_gate(&restored.join("rsia.sqlite3"), None)
            .await
            .err()
            .unwrap();
        assert!(
            error.to_string().starts_with("recovery_quarantine: ")
                && error.to_string().ends_with("; not mounting"),
            "{error}"
        );
        assert_eq!(std::fs::read_dir(&restored).unwrap().count(), before);
        assert!(!restored.join(DATA_LOCK_FILE).exists());
        assert!(!restored.join(RESTORE_ADMISSION_FILE).exists());
    }
}

#[cfg(test)]
mod ag168_complete_binding_tests {
    use super::*;
    use evo_engine::release_store::HostSurfaceRecordV2;

    struct Directory(PathBuf);
    impl Directory {
        fn new() -> Self {
            let nonce = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "rsia-ag168-bootstrap-{}-{nonce}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path.canonicalize().unwrap())
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn bootstrap_mcp_and_http_keep_distinct_structural_source_domains() {
        let directory = Directory::new();
        let data = directory.0.join("bootstrap.sqlite3");
        let admin = Context::new("bootstrap-fixture", "service-admin", Role::Admin).unwrap();
        let (http_service, http_startup) =
            bootstrap(&data, "bootstrap-fixture", StructuralProtocol::Http)
                .await
                .unwrap();
        let http = http_prepare_config(&http_startup).unwrap();
        assert_eq!(http.system_snapshot.host_id, "rsia-http-structural-gateway");
        assert_eq!(http.host_surface_id, "rsia-http-structural-surface-v3");
        assert_eq!(
            http.system_snapshot.tool_source,
            evo_http::typed_route_tool_source().unwrap()
        );
        assert_eq!(http.system_snapshot.tool_source.domain, "http_protocol");
        let mut session = http_service.store().session().await.unwrap();
        let before: HostSurfaceRecordV2 = session
            .need(&admin, "artifact", &http.host_surface_id)
            .await
            .unwrap();
        session.commit().await.unwrap();
        let original_http_surface = evo_core::fingerprint(&before).unwrap();
        http_service.store().close().await;

        let (mcp_service, mcp_startup) =
            bootstrap(&data, "bootstrap-fixture", StructuralProtocol::Mcp)
                .await
                .unwrap();
        let caller = Context::new("bootstrap-fixture", "stdio-agent", Role::Agent).unwrap();
        let actual_mcp =
            evo_mcp::McpHost::new(mcp_service.clone(), caller, mcp_startup.clone()).unwrap();
        let mcp = CompleteHostPrepareConfig::from_producer(
            &mcp_startup,
            actual_mcp.tool_source().clone(),
        )
        .unwrap();
        assert_eq!(mcp.system_snapshot.host_id, "rsia-mcp-structural-gateway");
        assert_eq!(mcp.host_surface_id, "rsia-mcp-structural-surface-v3");
        assert_eq!(mcp.system_snapshot.tool_source.domain, "mcp_protocol");
        assert_eq!(
            mcp.system_snapshot.tool_source.producer_id,
            "rmcp.ToolRouter.list_all"
        );
        assert_ne!(
            http.system_snapshot.tool_source,
            mcp.system_snapshot.tool_source
        );
        assert_ne!(
            http.system_snapshot
                .environment_digest(&http.host_capabilities)
                .unwrap(),
            mcp.system_snapshot
                .environment_digest(&mcp.host_capabilities)
                .unwrap()
        );
        let mut session = mcp_service.store().session().await.unwrap();
        for config in [&http, &mcp] {
            config.validate().unwrap();
            assert_eq!(config.system_snapshot.host_version, "1.0.0");
            assert_eq!(config.system_snapshot.model_id, "disabled");
            assert_eq!(
                config.system_snapshot.tools,
                config.system_snapshot.tool_source.names().unwrap()
            );
            assert_eq!(
                config.system_snapshot.mandatory_context_digest,
                hash(b"reference-host-mandatory-context-v1")
            );
            assert_eq!(
                config.host_capabilities.available,
                ["fs_read".into()].into_iter().collect::<BTreeSet<_>>()
            );
            assert_eq!(
                config.host_capabilities.granted,
                config.host_capabilities.available
            );
            assert_eq!(config.capability_level, CapabilityLevel::ToolOnly);
            let surface: HostSurfaceRecordV2 = session
                .need(&admin, "artifact", &config.host_surface_id)
                .await
                .unwrap();
            let original: serde_json::Value =
                serde_json::from_str(&surface.source.original_utf8).unwrap();
            assert_eq!(original["host"], config.system_snapshot.host_id);
            assert_eq!(
                original["host_version"],
                config.system_snapshot.host_version
            );
            assert_eq!(surface.manifest.host, config.system_snapshot.host_id);
            assert_eq!(
                surface.manifest.host_version,
                config.system_snapshot.host_version
            );
            assert_eq!(surface.manifest.items.len(), 1);
            let model = &surface.manifest.items[0];
            assert_eq!(model.name, "model");
            assert_eq!(model.coverage, SurfaceCoverage::RuntimeOwned);
            assert!(model.mapped_field.is_none() && model.consumer.is_none());
            assert!(model.capability.is_none() && model.test_ref.is_none());
            assert!(!model.reason.is_empty());
            assert!(!evo_core::contract::MODEL_TOOLS.contains(&model.name.as_str()));
        }
        let after: HostSurfaceRecordV2 = session
            .need(&admin, "artifact", &http.host_surface_id)
            .await
            .unwrap();
        assert_eq!(
            evo_core::fingerprint(&after).unwrap(),
            original_http_surface
        );
        session.commit().await.unwrap();
        assert_eq!(GATEWAY_HOST_ACTOR, "reference-host-gateway");
        drop(actual_mcp);
        mcp_service.store().close().await;
    }
}
