//! AG-213-R: a namespace watermark is not a seed revocation (§11.3.1, V102.a/b).
//! Only reset and its matching replay may revalidate an older Current install.
#[path = "support/seed_reset.rs"]
mod seed_reset;

use evo_core::{Context, Error, Role};
use evo_engine::packages::{E16Envelope, StagedAssetPayload, StagedAssetState};
use evo_engine::seeds::{E16_SEED_INSTALL_SCHEMA, PersistentSeedStore};
use evo_storage::Store;
use seed_reset::{COMPILER_VERSION, Fixture, RUN_ID, reset_payload, staged_id};
use serde_json::json;

async fn revoke_unrelated(f: &Fixture, id: &str) -> u64 {
    f.put("run", id, &json!({"id":id})).await;
    f.revoke_run(id).await.watermark_seq
}

async fn public_reset(f: &Fixture, key: &str) -> Result<E16Envelope<StagedAssetPayload>, Error> {
    PersistentSeedStore::stage_reset_to_baseline(
        &f.admin,
        &f.store,
        &f.install_id,
        key,
        &f.run_environment_digest,
        COMPILER_VERSION,
    )
    .await
}

async fn link(f: &Fixture, kind: &str, id: &str, upstream: &str) {
    let mut session = f.store.session().await.unwrap();
    session
        .put_edge(&f.admin, kind, id, "run", upstream)
        .await
        .unwrap();
    session.commit().await.unwrap();
}

#[tokio::test]
async fn unrelated_revocation_allows_managed_reset_with_current_stamp_and_immutable_replay() {
    let f = Fixture::new().await;
    let install = f.raw_body("artifact", &f.install_id).await;
    // A revoked run which shares the id of a non-source artifact does
    // not revoke that artifact (V102.a). The install depends on another run.
    let stamp = revoke_unrelated(&f, &f.install_id).await;
    let payload = reset_payload("managed-reset", &f.install_id, RUN_ID);
    let job = f.run_job("seed.reset_stage", payload.clone()).await;
    assert_eq!(job["state"], "succeeded", "{job}");
    let id = staged_id("managed-reset");
    let stage = f.get("artifact", &id).await.unwrap();
    assert_eq!(stage["revoke_watermark"], stamp);
    assert_eq!(stage["payload"]["state"], "staged");
    assert_eq!(stage["payload"]["baseline_digest"], f.baseline_digest);
    assert_eq!(f.raw_body("artifact", &f.install_id).await, install);
    assert_eq!(f.audit_count("e16.seed_reset.stage", &id), 1);

    revoke_unrelated(&f, "another-run").await;
    let before = f.business_shape().await;
    let replay = f.run_job("seed.reset_stage", payload).await;
    assert_eq!(replay["id"], job["id"]);
    assert_eq!(replay["result"], job["result"]);
    assert_eq!(f.business_shape().await, before);
    f.store.close().await;
}

#[tokio::test]
async fn public_reset_revalidates_an_older_stage_without_restamping_it_or_reopening_reads() {
    let f = Fixture::new().await;
    let original = public_reset(&f, "old").await.unwrap();
    let stamp = revoke_unrelated(&f, "unrelated").await;
    assert!(stamp > original.revoke_watermark);
    let before = f.business_shape().await;
    let replay = public_reset(&f, "old").await.unwrap();
    assert_eq!(replay.id, original.id);
    assert_eq!(replay.revoke_watermark, original.revoke_watermark);
    assert_eq!(f.business_shape().await, before);
    assert!(
        PersistentSeedStore::read_install(&f.admin, &f.store, &f.install_id)
            .await
            .is_err()
    );

    let fresh = public_reset(&f, "new").await.unwrap();
    assert_eq!(fresh.revoke_watermark, stamp);
    assert_eq!(fresh.payload.state, StagedAssetState::Staged);
    assert_eq!(fresh.payload.content_blob_digest, f.baseline_blob_digest);
    assert_eq!(f.staged_packages().await, 2);
    f.store.close().await;
}

#[tokio::test]
async fn a_revoked_transitive_source_blocks_new_reset_and_matching_public_replay() {
    let f = Fixture::new().await;
    f.put("run", "ancestor", &json!({"id":"ancestor"})).await;
    link(&f, "run", "seed-source", "ancestor").await;
    public_reset(&f, "old").await.unwrap();
    f.revoke_run("ancestor").await;
    let before = f.business_shape().await;
    let jobs = f.job_count().await;
    assert!(public_reset(&f, "old").await.is_err());
    assert!(public_reset(&f, "new").await.is_err());
    let error = f
        .submit(
            "seed.reset_stage",
            reset_payload("managed", &f.install_id, RUN_ID),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(error, Error::Conflict(ref message) if message.contains("ancestor")),
        "{error:?}"
    );
    assert_eq!(f.job_count().await, jobs);
    assert_eq!(f.business_shape().await, before);
    f.store.close().await;
}

#[tokio::test]
async fn an_old_stage_cannot_replay_if_its_own_upstream_was_revoked() {
    let f = Fixture::new().await;
    let stage = public_reset(&f, "old").await.unwrap();
    f.put("run", "stage-only", &json!({"id":"stage-only"}))
        .await;
    link(&f, "artifact", &stage.id, "stage-only").await;
    f.revoke_run("stage-only").await;
    let before = f.business_shape().await;
    assert!(public_reset(&f, "old").await.is_err());
    assert_eq!(f.business_shape().await, before);
    // The install itself remains valid; only that staged image is blocked.
    public_reset(&f, "different").await.unwrap();
    f.store.close().await;
}

#[tokio::test]
async fn a_different_staged_image_is_not_a_matching_reset_replay() {
    let f = Fixture::new().await;
    let stage = public_reset(&f, "old").await.unwrap();
    let mut image = f.get("artifact", &stage.id).await.unwrap();
    image["payload"]["compiler_version"] = json!("different-compiler");
    f.put("artifact", &stage.id, &image).await;
    revoke_unrelated(&f, "other-run").await;
    let before = f.business_shape().await;
    assert!(public_reset(&f, "old").await.is_err());
    assert_eq!(f.business_shape().await, before);
    f.store.close().await;
}

#[tokio::test]
async fn an_advanced_watermark_never_confers_legacy_or_future_install_authority() {
    let f = Fixture::new().await;
    let current = f.get("artifact", &f.install_id).await.unwrap();
    let stamp = revoke_unrelated(&f, "independent").await;
    let mut future = current.clone();
    future["revoke_watermark"] = json!(stamp + 1);
    f.put("artifact", &f.install_id, &future).await;
    let before = f.business_shape().await;
    assert!(public_reset(&f, "future").await.is_err());
    let status = f
        .run_job(
            "seed.reset_stage",
            reset_payload("future", &f.install_id, RUN_ID),
        )
        .await;
    assert_eq!(status["state"], "failed");
    assert_eq!(f.business_shape().await, before);

    let mut legacy = current;
    legacy["schema_version"] = json!(E16_SEED_INSTALL_SCHEMA);
    let payload = legacy["payload"].as_object_mut().unwrap();
    for field in [
        "local_identity",
        "local_marked",
        "upstream_path",
        "compiler_version",
        "confirmed_content_digest",
        "catalog_version",
    ] {
        payload.remove(field);
    }
    f.put("artifact", &f.install_id, &legacy).await;
    let before = f.business_shape().await;
    assert!(
        matches!(public_reset(&f, "legacy").await, Err(Error::Conflict(ref reason)) if reason.contains("stale or invalid"))
    );
    assert_eq!(f.business_shape().await, before);
    f.store.close().await;
}

#[tokio::test]
async fn unverifiable_closures_stay_closed_even_if_the_watermark_advanced_elsewhere() {
    for case in ["missing", "foreign", "redacted", "unreadable"] {
        let f = Fixture::new().await;
        let root = "unverified-ancestor";
        match case {
            "missing" => {}
            "foreign" => {
                let other = Context::new("another-tenant", "admin", Role::Admin).unwrap();
                let mut session = f.store.session().await.unwrap();
                session
                    .put(&other, "run", root, other.actor(), &json!({"id": root}))
                    .await
                    .unwrap();
                session.commit().await.unwrap();
            }
            "redacted" => {
                f.put(
                    "run",
                    root,
                    &json!({"schema_version":"rsia.redacted.v1","id":root}),
                )
                .await
            }
            "unreadable" => {
                f.put("run", root, &json!({"id":root})).await;
                f.put(
                    "tombstone",
                    root,
                    &json!({"id":root,"source_kind":"unknown"}),
                )
                .await;
            }
            _ => unreachable!(),
        }
        link(&f, "run", "seed-source", root).await;
        revoke_unrelated(&f, "other-run").await;
        let before = f.business_shape().await;
        assert!(public_reset(&f, case).await.is_err(), "{case}");
        let payload = reset_payload(case, &f.install_id, RUN_ID);
        if case == "unreadable" {
            let jobs = f.job_count().await;
            assert!(matches!(
                f.submit("seed.reset_stage", payload).await,
                Err(Error::Conflict(_))
            ));
            assert_eq!(f.job_count().await, jobs);
        } else {
            let job = f.run_job("seed.reset_stage", payload).await;
            assert_eq!(job["state"], "failed", "{case}: {job}");
            assert_eq!(job["committed_side_effects"], json!([]));
        }
        assert_eq!(f.business_shape().await, before, "{case}");
        f.store.close().await;
    }
}

#[tokio::test]
async fn a_missing_watermark_cannot_be_inferred_from_the_install() {
    let f = Fixture::new().await;
    let isolated = tempfile::tempdir().unwrap();
    let store = Store::open(&isolated.path().join("no-watermark.sqlite3"))
        .await
        .unwrap();
    let current = f.get("artifact", &f.install_id).await.unwrap();
    let mut session = store.session().await.unwrap();
    session
        .put(
            &f.admin,
            "artifact",
            &f.install_id,
            f.admin.actor(),
            &current,
        )
        .await
        .unwrap();
    assert!(session.watermark(&f.admin).await.unwrap().is_none());
    session.commit().await.unwrap();
    let result = PersistentSeedStore::stage_reset_to_baseline(
        &f.admin,
        &store,
        &f.install_id,
        "no-watermark",
        &f.run_environment_digest,
        COMPILER_VERSION,
    )
    .await;
    assert!(
        matches!(result, Err(Error::Conflict(ref reason)) if reason.contains("missing current revocation watermark"))
    );
    store.close().await;
    f.store.close().await;
}

#[tokio::test]
async fn a_sequence_increment_without_a_valid_watermark_digest_is_not_proof() {
    let f = Fixture::new().await;
    let mut session = f.store.session().await.unwrap();
    session
        .bump_watermark(&f.admin, "unverified")
        .await
        .unwrap();
    session.commit().await.unwrap();
    let before = f.business_shape().await;
    assert!(public_reset(&f, "unverified").await.is_err());
    let status = f
        .run_job(
            "seed.reset_stage",
            reset_payload("unverified", &f.install_id, RUN_ID),
        )
        .await;
    assert_eq!(status["state"], "failed");
    assert_eq!(f.business_shape().await, before);
    f.store.close().await;
}

#[tokio::test]
async fn an_incomplete_environment_closure_cannot_authorize_a_managed_reset_after_advance() {
    let f = Fixture::new().await;
    let snapshot = f.link_environment_source().await;
    link(&f, "artifact", &snapshot, "missing-environment-input").await;
    revoke_unrelated(&f, "other-run").await;
    let before = f.business_shape().await;
    let status = f
        .run_job(
            "seed.reset_stage",
            reset_payload("missing-env", &f.install_id, RUN_ID),
        )
        .await;
    assert_eq!(status["state"], "failed", "{status}");
    assert_eq!(status["committed_side_effects"], json!([]));
    assert_eq!(f.business_shape().await, before);
    f.store.close().await;
}
