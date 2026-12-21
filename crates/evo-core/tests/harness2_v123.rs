//! Executable V123.a / V123.b / V123.c automated test suite (plan §2.8, §2.9,
//! §13.5, §16.8; Stage A-0a exit blocker).
//!
//! Covers both native Rust invariants over the live repository and negative
//! injection probes verified via `scripts/check_harness2_v123.py`.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

const HARNESS2_COMMIT: &str = "1cfe254e8d25b15f37048c3730134686abe60335";
const HARNESS2_TREE: &str = "edc756a4d03a2826a248115482084a176e60e751";
const PROJECT_LICENSE_SHA256: &str =
    "164d42969d38c372e7cd85fe0daf749b6e8409fbd28afd36d1d2b098c5e9debb";

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct TempFixtureDir(PathBuf);

impl TempFixtureDir {
    fn new(label: &str) -> Self {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("rsia-v123-{label}-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFixtureDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn copy_fixture_repo(dst: &Path) {
    let src = repo_root();
    std::fs::create_dir_all(dst.join("reports/longitudinal")).unwrap();
    std::fs::create_dir_all(dst.join("docs")).unwrap();
    std::fs::create_dir_all(dst.join("governance")).unwrap();
    std::fs::copy(src.join("LICENSE"), dst.join("LICENSE")).unwrap();
    std::fs::copy(src.join("Cargo.toml"), dst.join("Cargo.toml")).unwrap();
    std::fs::copy(
        src.join("reports/support-scope.json"),
        dst.join("reports/support-scope.json"),
    )
    .unwrap();
    std::fs::copy(
        src.join("reports/longitudinal/README.md"),
        dst.join("reports/longitudinal/README.md"),
    )
    .unwrap();
    std::fs::copy(
        src.join("governance/v123-globs.txt"),
        dst.join("governance/v123-globs.txt"),
    )
    .unwrap();
    std::fs::copy(
        src.join("docs/implementation-ledger.md"),
        dst.join("docs/implementation-ledger.md"),
    )
    .unwrap();
    for member in [
        "apps/rsia",
        "crates/evo-core",
        "crates/evo-engine",
        "crates/evo-http",
        "crates/evo-mcp",
        "crates/evo-storage",
    ] {
        std::fs::create_dir_all(dst.join(member)).unwrap();
        std::fs::copy(
            src.join(member).join("Cargo.toml"),
            dst.join(member).join("Cargo.toml"),
        )
        .unwrap();
    }
}

fn run_v123_script(root: &Path, extra_args: &[&str]) -> std::process::Output {
    let script = repo_root().join("scripts/check_harness2_v123.py");
    Command::new("python3")
        .arg(&script)
        .arg("--repo-root")
        .arg(root)
        .args(extra_args)
        .output()
        .expect("python3 must run scripts/check_harness2_v123.py")
}

#[test]
fn v123_live_repository_passes_all_three_sub_assertions() {
    let root = repo_root();
    let license_bytes = std::fs::read(root.join("LICENSE")).unwrap();
    assert_eq!(evo_core::hash(&license_bytes), PROJECT_LICENSE_SHA256);

    let manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("reports/support-scope.json")).unwrap(),
    )
    .unwrap();
    let hsf = manifest["traceability"]["hsf_sources"].as_array().unwrap();
    assert_eq!(hsf.len(), 17);
    for entry in hsf {
        let id = entry["id"].as_str().unwrap();
        if id == "HSP01" {
            assert!(entry["commit"].is_null());
            assert!(entry["blob_sha"].is_null());
            assert!(entry["license"].is_null());
        } else {
            assert_eq!(entry["commit"].as_str(), Some(HARNESS2_COMMIT), "{id}");
            assert_eq!(entry["tree"].as_str(), Some(HARNESS2_TREE), "{id}");
            assert_eq!(entry["license"].as_str(), Some("Apache-2.0"), "{id}");
            assert_eq!(entry["read_range"].as_str(), Some("ledger"), "{id}");
            assert_eq!(entry["blob_sha"].as_str().unwrap().len(), 40, "{id}");
        }
    }

    let output = run_v123_script(&root, &[]);
    assert!(
        output.status.success(),
        "V123 checker failed on live repo:\nstdout={}\nstderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn v123a_rejects_tampered_blob_missing_license_and_unread_reviewed_path() {
    let dir = TempFixtureDir::new("v123a");

    // 1. Tampered blob_sha -> nonzero exit.
    let blob_repo = dir.path().join("blob");
    copy_fixture_repo(&blob_repo);
    let mut manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(blob_repo.join("reports/support-scope.json")).unwrap(),
    )
    .unwrap();
    for entry in manifest["traceability"]["hsf_sources"]
        .as_array_mut()
        .unwrap()
    {
        if entry["id"] == "HSF04" {
            entry["blob_sha"] = json!("deadbeef".repeat(5));
        }
    }
    std::fs::write(
        blob_repo.join("reports/support-scope.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    let out = run_v123_script(&blob_repo, &[]);
    assert!(!out.status.success(), "tampered blob_sha must fail");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("blob_sha mismatch"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );

    // 2. Missing license -> nonzero exit.
    let lic_repo = dir.path().join("lic");
    copy_fixture_repo(&lic_repo);
    let mut manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(lic_repo.join("reports/support-scope.json")).unwrap(),
    )
    .unwrap();
    for entry in manifest["traceability"]["hsf_sources"]
        .as_array_mut()
        .unwrap()
    {
        if entry["id"] == "HSF06" {
            entry["license"] = json!(null);
        }
    }
    std::fs::write(
        lic_repo.join("reports/support-scope.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    let out = run_v123_script(&lic_repo, &[]);
    assert!(!out.status.success(), "missing license must fail");

    // 3. Unread path marked reviewed -> nonzero exit.
    let unread_repo = dir.path().join("unread");
    copy_fixture_repo(&unread_repo);
    let redist_path = unread_repo.join("redist.json");
    std::fs::write(
        &redist_path,
        serde_json::to_string_pretty(&json!({
            "upstream_commit": HARNESS2_COMMIT,
            "apache_2_0_license_included": true,
            "attribution_preserved": true,
            "notice_check": {
                "checked_commit": HARNESS2_COMMIT,
                "has_notice_file": false,
                "notice_retained": false
            },
            "copied_or_reviewed_sources": [{
                "path": "harness2/core/recursion.py",
                "blob_sha": "dda6b98cd5af100b8941f33cbb079462299c5280",
                "license": "Apache-2.0",
                "read_range": "unread",
                "marked_reviewed": true
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let out = run_v123_script(
        &unread_repo,
        &["--redistribution-manifest", redist_path.to_str().unwrap()],
    );
    assert!(
        !out.status.success(),
        "unread path marked reviewed must fail"
    );
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("unread path"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn v123b_rejects_commit_bump_without_notice_recheck_and_license_drift() {
    let dir = TempFixtureDir::new("v123a");
    let repo = dir.path().join("notice");
    copy_fixture_repo(&repo);
    let redist_path = repo.join("redist.json");
    std::fs::write(
        &redist_path,
        serde_json::to_string_pretty(&json!({
            "upstream_commit": "2".repeat(40),
            "apache_2_0_license_included": true,
            "attribution_preserved": true,
            "notice_check": {
                "checked_commit": HARNESS2_COMMIT,
                "has_notice_file": false,
                "notice_retained": false
            },
            "modified_files": [{
                "path": "adapted/sample.rs",
                "commit": HARNESS2_COMMIT,
                "upstream_path": "harness2/core/recursion.py",
                "blob_sha": "dda6b98cd5af100b8941f33cbb079462299c5280",
                "modification_notice": ""
            }],
            "third_party_entries": [{
                "path": "third_party/dep",
                "license": "",
                "notice_recorded": false
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let out = run_v123_script(
        &repo,
        &["--redistribution-manifest", redist_path.to_str().unwrap()],
    );
    assert!(!out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("without re-checking NOTICE"), "{stdout}");
    assert!(stdout.contains("modification notice"), "{stdout}");
    assert!(stdout.contains("third_party entry"), "{stdout}");

    // Root LICENSE SHA-256 drift -> fail.
    let drift_repo = dir.path().join("drift");
    copy_fixture_repo(&drift_repo);
    std::fs::write(drift_repo.join("LICENSE"), "drifted\n").unwrap();
    let out = run_v123_script(&drift_repo, &[]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("root LICENSE SHA-256 drifted"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}

#[test]
fn v123c_rejects_paper_readme_and_demo_outputs_in_thresholds_or_evidence_refs() {
    let dir = TempFixtureDir::new("v123a");

    // 1. Paper/README metric in eval threshold file -> fail.
    let eval_repo = dir.path().join("eval");
    copy_fixture_repo(&eval_repo);
    std::fs::create_dir_all(eval_repo.join("eval")).unwrap();
    std::fs::write(
        eval_repo.join("eval/plan_thresholds.json"),
        serde_json::to_string_pretty(&json!({
            "min_gain": 0.08,
            "basis": "harness2_readme_benchmark_gain from arXiv:2610.14224v1"
        }))
        .unwrap(),
    )
    .unwrap();
    let out = run_v123_script(&eval_repo, &[]);
    assert!(!out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("V123.c"), "{stdout}");

    // 2. Unauthorized demo run injected into support-scope related_evidence_refs -> fail.
    let ref_repo = dir.path().join("ref");
    copy_fixture_repo(&ref_repo);
    let mut manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(ref_repo.join("reports/support-scope.json")).unwrap(),
    )
    .unwrap();
    for entry in manifest["traceability"]["hs_borrowings"]
        .as_array_mut()
        .unwrap()
    {
        if entry["id"] == "HS01" {
            entry["related_evidence_refs"]
                .as_array_mut()
                .unwrap()
                .push(json!("harness2/demo.py#local_run"));
        }
    }
    std::fs::write(
        ref_repo.join("reports/support-scope.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    let out = run_v123_script(&ref_repo, &[]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("upstream_demo_script"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
}
