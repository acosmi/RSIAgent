//! AG-214: an environment commitment for first install is not a Host witness.
//! Both probes use only pre-change APIs and the actual management dispatcher.
use super::{Fixture, seed_install_material};
use evo_core::{Error, hash};
use evo_engine::dispatch::{ManagementDispatcher, ManagementJobState};
use evo_engine::seeds::{PersistentSeedStore, decode_seed_install_input};
use serde_json::{Value, json};

fn current(f: &Fixture) -> Value {
    json!({
        "schema_version": "rsia.management.seed_install_input.v2",
        "catalog_asset_id": "improver-i0",
        "source_refs": f.sources,
        "environment": seed_install_material::environment(),
        "compiler_version": f.compiler_version,
    })
}

async fn blob(f: &Fixture, bytes: &[u8]) -> String {
    let id = f
        .store
        .put_blob_bounded(&f.admin, bytes, 64 * 1024)
        .await
        .unwrap();
    assert_eq!(id, hash(bytes));
    id
}

#[tokio::test]
async fn old_input_remains_readable_but_cannot_authorize_a_new_install() {
    let f = Fixture::new().await;
    let dispatcher = ManagementDispatcher::new(f.store.clone(), vec![f.admin.clone()]).unwrap();
    let mut legacy = current(&f);
    legacy["schema_version"] = json!("rsia.management.seed_install_input.v1");
    legacy.as_object_mut().unwrap().remove("environment");
    // Even the right SHA-256 doesn't provide the preimage.
    let (snapshot, caps) = seed_install_material::material();
    let digest = snapshot.environment_digest(&caps).unwrap();
    legacy["environment_digest"] = json!(digest);
    let bytes = serde_json::to_vec(&legacy).unwrap();
    assert_eq!(
        decode_seed_install_input(&bytes)
            .unwrap()
            .environment_digest,
        digest
    );
    let id = blob(&f, &bytes).await;
    let payload = f.payload("legacy-only", &id);
    let status = f.done(&dispatcher, payload.clone()).await;
    assert_eq!(
        status.state,
        ManagementJobState::Failed,
        "unbound v1 input installed"
    );
    assert_eq!(status.error_code.as_deref(), Some("invalid_input"));
    assert!(status.result.is_none());
    assert!(f.seed_records(&f.admin).await.is_empty());
    assert_eq!(f.done(&dispatcher, payload).await.id, status.id);
    assert_eq!(
        f.store.read_blob(&f.admin, &id, 64 * 1024).await.unwrap(),
        bytes
    );
    f.store.close().await;
}

#[tokio::test]
async fn cold_install_commits_the_bound_environment_not_a_host_run() {
    let f = Fixture::new().await;
    let dispatcher = ManagementDispatcher::new(f.store.clone(), vec![f.admin.clone()]).unwrap();
    let mut input = current(&f);
    input["environment"]["host_capabilities"] =
        json!({"available":["read","inspect"],"granted":["read"]});
    let bytes = serde_json::to_vec(&input).unwrap();
    let id = blob(&f, &bytes).await;
    let payload = f.payload("cold-install", &id);
    let status = f.done(&dispatcher, payload.clone()).await;
    assert_eq!(status.state, ManagementJobState::Succeeded, "{status:?}");
    let stored = PersistentSeedStore::read_install(&f.admin, &f.store, &f.install_id())
        .await
        .unwrap();
    let (snapshot, mut caps) = seed_install_material::material();
    let empty = snapshot.environment_digest(&caps).unwrap();
    caps.available.extend(["read".into(), "inspect".into()]);
    caps.granted.insert("read".into());
    let expected = snapshot.environment_digest(&caps).unwrap();
    assert_ne!(expected, empty);
    assert_eq!(stored.payload.environment_digest, expected);
    assert_eq!(stored.source_refs, f.sources);
    assert_eq!(stored.owner_actor, f.admin.actor());
    let mut session = f.store.session().await.unwrap();
    let private = session
        .object_row(&f.admin, "artifact", &status.private_input_ref)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(private.owner, f.admin.actor());
    let edges = session
        .dependency_edges(&f.admin, "artifact", &status.private_input_ref)
        .await
        .unwrap();
    assert!(edges.contains(&("blob".into(), id.clone())));
    assert!(
        session
            .list::<Value>(&f.admin, "run")
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        session
            .list::<Value>(&f.admin, "artifact")
            .await
            .unwrap()
            .iter()
            .all(|row| !row["schema_version"]
                .as_str()
                .unwrap_or_default()
                .starts_with("rsia.run_application."))
    );
    session.commit().await.unwrap();
    assert_eq!(
        f.store.read_blob(&f.admin, &id, 64 * 1024).await.unwrap(),
        bytes
    );
    let public = serde_json::to_string(&status).unwrap();
    for private in [
        expected.as_str(),
        "seed-install-host",
        "mandatory_context_digest",
        "host_capabilities",
    ] {
        assert!(!public.contains(private));
    }
    assert_eq!(f.done(&dispatcher, payload).await.id, status.id);
    // Even a semantically equal JSON preimage with new bytes is a different intent.
    let alternate = blob(&f, &serde_json::to_vec_pretty(&input).unwrap()).await;
    assert_ne!(id, alternate);
    let before = f.shape().await;
    let result = dispatcher
        .submit(
            &f.admin,
            "seed.install",
            f.payload("cold-install", &alternate),
        )
        .await;
    assert!(matches!(result, Err(Error::Conflict(_))));
    assert_eq!(f.shape().await, before);
    f.store.close().await;
}

#[tokio::test]
async fn malformed_or_self_attested_inputs_leave_no_install_or_staging() {
    let f = Fixture::new().await;
    let dispatcher = ManagementDispatcher::new(f.store.clone(), vec![f.admin.clone()]).unwrap();
    let base = current(&f);
    let mut malformed = Vec::new();
    let mut bare = base.clone();
    bare.as_object_mut().unwrap().remove("environment");
    bare["environment_digest"] = json!(hash(b"bare"));
    malformed.push(bare);
    for (pointer, value) in [
        (
            "",
            json!({"schema_version": "rsia.management.seed_install_input.v1"}),
        ),
        ("", json!({"environment_digest": hash(b"caller")})),
        ("/environment", json!({"verified":true})),
        ("/environment", json!({"run_id":"not-a-witness"})),
        (
            "/environment/system_snapshot",
            json!({"schema_version":"rsia.system_snapshot.v1"}),
        ),
        ("/environment/system_snapshot", json!({"tools":[]})),
        (
            "/environment/system_snapshot",
            json!({"mandatory_context_digest":"not-a-digest"}),
        ),
        (
            "/environment/system_snapshot/tool_source",
            json!({"producer_id":"wrong-producer"}),
        ),
        (
            "/environment/host_capabilities",
            json!({"granted":["unavailable"]}),
        ),
        (
            "/environment/host_capabilities",
            json!({"available":["bad/id"]}),
        ),
        (
            "/environment/host_capabilities",
            json!({"available":["read","read"]}),
        ),
    ] {
        let mut input = base.clone();
        input
            .pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .extend(value.as_object().unwrap().clone());
        malformed.push(input);
    }
    let mut cases: Vec<Vec<u8>> = malformed
        .iter()
        .map(|v| serde_json::to_vec(v).unwrap())
        .collect();
    let duplicate = base.to_string().replacen(
        "\"model_id\":",
        "\"model_id\":\"model-v1\",\"model_id\":",
        1,
    );
    assert_ne!(duplicate, base.to_string());
    cases.push(duplicate.into_bytes());
    for (i, bytes) in cases.iter().enumerate() {
        let id = blob(&f, bytes).await;
        let files_before = super::blob_files(f.dir.path());
        let status = f
            .done(&dispatcher, f.payload(&format!("invalid-{i}"), &id))
            .await;
        assert_eq!(
            status.state,
            ManagementJobState::Failed,
            "case {i}: {status:?}"
        );
        assert!(status.result.is_none());
        assert!(
            status
                .committed_side_effects
                .as_ref()
                .is_some_and(Vec::is_empty)
        );
        assert!(f.seed_records(&f.admin).await.is_empty());
        assert_eq!(super::blob_files(f.dir.path()), files_before);
    }
    f.store.close().await;
}

#[path = "trusted_compiler_inputs.rs"]
mod trusted_compiler_inputs;

#[tokio::test]
async fn cold_install_does_not_replace_the_live_host_check_at_reset() {
    use evo_core::contract::{CapabilityLevel, HostSurfaceManifest, SurfaceCoverage, SurfaceItem};
    use evo_core::{Context, Role};
    use evo_engine::release_store::{CompletePrepareRunRequest, ReleaseStore};

    let f = Fixture::new().await;
    let dispatcher = ManagementDispatcher::new(f.store.clone(), vec![f.admin.clone()]).unwrap();
    let id = blob(&f, &serde_json::to_vec(&current(&f)).unwrap()).await;
    let install = f.done(&dispatcher, f.payload("before-host", &id)).await;
    assert_eq!(install.state, ManagementJobState::Succeeded, "{install:?}");
    let installed = f.seed_records(&f.admin).await;
    assert_eq!(installed.len(), 1);
    let reset = |key: &str, run: &str| {
        json!({
            "schema_version":"rsia.management.seed_reset_stage.v1",
            "request_key":key,
            "install_id": f.install_id(),
            "run_id":run
        })
    };
    let missing = dispatcher
        .submit(
            &f.admin,
            "seed.reset_stage",
            reset("missing-host", "absent"),
        )
        .await
        .unwrap();
    let status = f.terminal(&dispatcher, missing.identity().id).await;
    assert_eq!(status.state, ManagementJobState::Failed, "{status:?}");
    assert_eq!(status.error_code.as_deref(), Some("not_found"));
    assert_eq!(f.seed_records(&f.admin).await, installed);

    let (snapshot, caps) = seed_install_material::material();
    let host = Context::new(f.admin.namespace(), "host", Role::Host).unwrap();
    trusted_compiler_inputs::register_fixture_host_surface(
        &f.admin,
        &f.store,
        "surface",
        HostSurfaceManifest {
            schema_version: "rsia.host_surface.v1".into(),
            host: snapshot.host_id.clone(),
            host_version: snapshot.host_version.clone(),
            adapter_version: "adapter-v1".into(),
            source_digest: hash(b"seed-install-surface-source"),
            items: vec![SurfaceItem {
                name: "model".into(),
                coverage: SurfaceCoverage::RuntimeOwned,
                mapped_field: None,
                consumer: None,
                reason: "fixture projection".into(),
            }],
        },
        vec!["model".into()],
    )
    .await
    .unwrap();
    for (run, matches) in [
        ("different-host-environment", false),
        ("matching-host-environment", true),
    ] {
        let mut system = snapshot.clone();
        if !matches {
            system.model_id = "other-model".into();
        }
        let checked = ReleaseStore::prepare_complete_run(
            &host,
            &f.store,
            CompletePrepareRunRequest {
                run_id: run.into(),
                profile_id: system.profile_id.clone(),
                system_snapshot: system,
                host_surface_id: "surface".into(),
                host_capabilities: caps.clone(),
                task_input_digest: hash(b"seed-install-task"),
                evolution_enabled: true,
                capability_level: CapabilityLevel::ToolOnly,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            checked.environment_digest
                == installed[0]["payload"]["environment_digest"]
                    .as_str()
                    .unwrap(),
            matches
        );
        let queued = dispatcher
            .submit(&f.admin, "seed.reset_stage", reset(run, run))
            .await
            .unwrap();
        let status = f.terminal(&dispatcher, queued.identity().id).await;
        if matches {
            assert_eq!(status.state, ManagementJobState::Succeeded, "{status:?}");
            assert_eq!(status.step, "seed_reset_staged");
            let records = f.seed_records(&f.admin).await;
            assert_eq!(records.len(), 2);
            assert!(records.contains(&installed[0]));
        } else {
            assert_eq!(status.state, ManagementJobState::Failed, "{status:?}");
            assert_eq!(status.error_code.as_deref(), Some("conflict"));
            assert_eq!(f.seed_records(&f.admin).await, installed);
        }
    }
    f.store.close().await;
}
