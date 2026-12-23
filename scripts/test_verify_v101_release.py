#!/usr/bin/env python3
"""Offline unit tests for scripts/verify_v101_release.py.

Exercises real Git signed annotated tag verification (`git tag -v` via ephemeral
Ed25519 SSH signing keys) and full `--phase tag` / `--phase complete` positive and
negative scenarios with zero network calls.
"""
from __future__ import annotations

import copy
import hashlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

SCRIPTS_DIR = Path(__file__).resolve().parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import check_support_scope as css
import verify_v101_release as v101
from test_signer_registry import signer_entry, write_registry

REPO_ROOT = Path(__file__).resolve().parents[1]
TAG_NAME = v101.DEFAULT_TAG
RUN_ID = 987654321


def _sha256_bytes(raw: bytes) -> str:
    return hashlib.sha256(raw).hexdigest()


def _git(repo: Path, *args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
    env = v101._sanitized_git_env()
    return subprocess.run(
        ["git", "-C", str(repo), *args],
        env=env,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        check=check,
    )


def _generate_ssh_key(path: Path) -> str:
    subprocess.run(
        ["ssh-keygen", "-t", "ed25519", "-N", "", "-f", str(path)],
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        check=True,
    )
    return path.with_suffix(".pub").read_text(encoding="utf-8").strip()


def _write_json(path: Path, data: object) -> bytes:
    raw = (json.dumps(data, indent=2, ensure_ascii=False) + "\n").encode("utf-8")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(raw)
    return raw


class VerifyV101ReleaseTests(unittest.TestCase):
    """Comprehensive offline test suite for signed release & completion verification."""

    @classmethod
    def setUpClass(cls) -> None:
        cls._base_temp = tempfile.TemporaryDirectory(prefix="rsia-v101-test-base-")
        cls._base_dir = Path(cls._base_temp.name).resolve()

        cls.ssh_keygen = shutil.which("ssh-keygen")
        if cls.ssh_keygen is None:
            raise unittest.SkipTest("ssh-keygen is required for offline SSH-signed git tag tests")

        cls.trusted_key = cls._base_dir / "trusted_ed25519"
        cls.untrusted_key = cls._base_dir / "untrusted_ed25519"
        _generate_ssh_key(cls.trusted_key)
        _generate_ssh_key(cls.untrusted_key)

        # Build reusable template repository with commit S, signed tag on S, and valid completion commit S'.
        cls.template_repo = cls._base_dir / "template-repo"
        cls.template_repo.mkdir()
        _git(cls.template_repo, "init", "-b", "main")
        _git(cls.template_repo, "config", "user.name", "Release Test")
        _git(cls.template_repo, "config", "user.email", "release-signer@example.test")
        _git(cls.template_repo, "config", "commit.gpgsign", "false")
        _git(cls.template_repo, "config", "tag.gpgsign", "false")
        _git(cls.template_repo, "config", "gpg.format", "ssh")
        _git(cls.template_repo, "config", "gpg.ssh.program", cls.ssh_keygen)
        _git(cls.template_repo, "config", "user.signingkey", str(cls.trusted_key))
        # The tag is signed at the current time, so the window opens in the past.
        write_registry(cls.template_repo, signer_entry(cls.trusted_key, valid_from="2020-01-01T00:00:00Z"))

        # Copy workspace manifests, real support-scope.json, real evidence-missing.json, and stub test targets.
        shutil.copyfile(REPO_ROOT / "Cargo.toml", cls.template_repo / "Cargo.toml")
        for member in css.PROJECT_LICENSE_MEMBERS:
            dst = cls.template_repo / member / "Cargo.toml"
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(REPO_ROOT / member / "Cargo.toml", dst)

        (cls.template_repo / "reports").mkdir(parents=True, exist_ok=True)
        shutil.copyfile(REPO_ROOT / v101.SUPPORT_SCOPE_REL, cls.template_repo / v101.SUPPORT_SCOPE_REL)
        shutil.copyfile(REPO_ROOT / v101.EVIDENCE_MISSING_REL, cls.template_repo / v101.EVIDENCE_MISSING_REL)
        (cls.template_repo / "docs").mkdir(parents=True, exist_ok=True)
        (cls.template_repo / "docs" / "v101-record-source.md").write_text("release record source\n", encoding="utf-8")

        manifest_s = json.loads((cls.template_repo / v101.SUPPORT_SCOPE_REL).read_text(encoding="utf-8"))
        records_s, _ = v101._collect_records(manifest_s, "template S")
        _, r24_sup_s = v101._extract_r24(records_s)
        assert len(r24_sup_s) == 17, f"expected 17 supersedes records, got {len(r24_sup_s)}"
        cls.orig_supersedes = {rid: (task, copy.deepcopy(rec)) for rid, (task, rec) in sorted(r24_sup_s.items())}

        for _, (_, rec) in cls.orig_supersedes.items():
            target = cls.template_repo / rec["test_entry"]
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text("// stub test entry for offline fixture\n", encoding="utf-8")

        _git(cls.template_repo, "add", ".")
        _git(cls.template_repo, "commit", "-m", "Base release commit S")
        cls.commit_s = _git(cls.template_repo, "rev-parse", "HEAD").stdout.strip()

        # Create 17 per-record log assets + 1 shared build-inputs asset in template assets dir.
        cls.template_assets_dir = cls._base_dir / "template-assets"
        cls.template_assets_dir.mkdir()
        cls.asset_digests: dict[str, str] = {}
        cls.asset_sizes: dict[str, int] = {}
        cls.orig_to_log_asset: dict[str, str] = {}

        shared_input_name = "v101-build-inputs.json"
        shared_input_bytes = json.dumps(
            {"commit": cls.commit_s, "tag": TAG_NAME, "kind": "v101_ci_inputs"},
            sort_keys=True,
        ).encode("utf-8")
        (cls.template_assets_dir / shared_input_name).write_bytes(shared_input_bytes)
        cls.asset_digests[shared_input_name] = _sha256_bytes(shared_input_bytes)
        cls.asset_sizes[shared_input_name] = len(shared_input_bytes)
        cls.shared_input_name = shared_input_name

        for idx, (orig_id, _) in enumerate(cls.orig_supersedes.items(), start=1):
            safe_slug = orig_id.replace(".", "_")
            asset_name = f"{idx:02d}_{safe_slug}.log"
            payload = f"ci rerun log for {orig_id} at {cls.commit_s}: ok\n".encode("utf-8")
            (cls.template_assets_dir / asset_name).write_bytes(payload)
            cls.asset_digests[asset_name] = _sha256_bytes(payload)
            cls.asset_sizes[asset_name] = len(payload)
            cls.orig_to_log_asset[orig_id] = asset_name

        # Create signed annotated tag on commit S.
        annotation_lines = [
            f"Release {TAG_NAME}",
            "",
            f"ci_run {RUN_ID} head_sha {cls.commit_s}",
        ]
        for name in sorted(cls.asset_digests):
            annotation_lines.append(f"asset {name} sha256 {cls.asset_digests[name]}")
        cls.valid_annotation = "\n".join(annotation_lines) + "\n"
        _git(cls.template_repo, "tag", "-s", TAG_NAME, "-m", cls.valid_annotation, cls.commit_s)

        # Build valid S' commit with all 17 complete-schema rerun records & matching evidence-missing.json.
        manifest_sp = copy.deepcopy(manifest_s)
        missing_sp = json.loads((cls.template_repo / v101.EVIDENCE_MISSING_REL).read_text(encoding="utf-8"))
        plan_version = manifest_sp["plan_version"]
        plan_sha256 = manifest_sp["plan_sha256"]

        for idx, (orig_id, (orig_task, orig_rec)) in enumerate(cls.orig_supersedes.items()):
            rerun_id = f"{orig_id}{v101.RERUN_ID_SUFFIX}"
            log_asset = cls.orig_to_log_asset[orig_id]
            log_path = f"{v101.RERUN_LOG_PREFIX}{log_asset}"

            # Exercise both input_ref == log_path (even indices) and shared annotated asset (odd indices),
            # and both out/a0a-v101/ record_source and tracked docs/ record_source.
            if idx % 2 == 0:
                input_asset = log_asset
                input_ref = log_path
                record_source = "docs/v101-record-source.md"
            else:
                input_asset = shared_input_name
                input_ref = f"{v101.RERUN_LOG_PREFIX}{shared_input_name}"
                record_source = f"{v101.RERUN_LOG_PREFIX}{shared_input_name}"

            rerun_rec = {
                "id": rerun_id,
                "description": f"Protected CI rerun on {TAG_NAME} completing {orig_id}.",
                "plan_version": plan_version,
                "plan_sha256": plan_sha256,
                "plan_recheck": "not_affected",
                "source_sha": cls.commit_s,
                "pr": "https://github.com/acosmi/RSIAgent/pull/301",
                "merged_sha": None,
                "pr_state": "open",
                "test_entry": orig_rec["test_entry"],
                "command": orig_rec["command"],
                "input_digest": cls.asset_digests[input_asset],
                "exit_code": 0,
                "log_path": log_path,
                "actual_result": f"CI rerun passed on commit {cls.commit_s} with exit code 0.",
                "scope": orig_rec["scope"],
                "risk": orig_rec["risk"],
                "rollback": "Revert the completion ledger commit while preserving signed release assets.",
                "record_source": record_source,
                "input_ref": input_ref,
                "execution": {
                    "runner": "other",
                    "command": f"gh-actions-verify {orig_rec['command']}",
                    "scope": "single_target",
                    "exit_code": 0,
                    "evidence": log_path,
                },
                "production_consumer": orig_rec.get("production_consumer", "wired"),
                "completes": [orig_id],
            }
            manifest_sp["e_scopes"][orig_task]["verified_subscopes"].append(rerun_rec)

            missing_sp["entries"].append(
                {
                    "path": log_path,
                    "record_id": rerun_id,
                    "field": "log_path",
                    "expected_bytes": cls.asset_sizes[log_asset],
                    "expected_sha256": cls.asset_digests[log_asset],
                    "missing_window": "unknown",
                    "group": "v101_release_rerun_assets",
                    "availability": f"release_asset:{TAG_NAME}",
                }
            )
            missing_sp["entries"].append(
                {
                    "path": input_ref,
                    "record_id": rerun_id,
                    "field": "input_ref",
                    "expected_bytes": cls.asset_sizes[input_asset],
                    "expected_sha256": cls.asset_digests[input_asset],
                    "missing_window": "unknown",
                    "group": "v101_release_rerun_assets",
                    "availability": f"release_asset:{TAG_NAME}",
                }
            )
            if record_source.startswith(v101.RERUN_LOG_PREFIX):
                missing_sp["entries"].append(
                    {
                        "path": record_source,
                        "record_id": rerun_id,
                        "field": "record_source",
                        "expected_bytes": cls.asset_sizes[shared_input_name],
                        "expected_sha256": cls.asset_digests[shared_input_name],
                        "missing_window": "unknown",
                        "group": "v101_release_rerun_assets",
                        "availability": f"release_asset:{TAG_NAME}",
                    }
                )

        raw_missing_sp = _write_json(cls.template_repo / v101.EVIDENCE_MISSING_REL, missing_sp)
        manifest_sp["evidence_missing_register"]["sha256"] = _sha256_bytes(raw_missing_sp)
        _write_json(cls.template_repo / v101.SUPPORT_SCOPE_REL, manifest_sp)

        _git(cls.template_repo, "add", v101.SUPPORT_SCOPE_REL, v101.EVIDENCE_MISSING_REL)
        _git(cls.template_repo, "commit", "-m", "Add 17 v1.0.1 completion rerun records")
        cls.commit_sp = _git(cls.template_repo, "rev-parse", "HEAD").stdout.strip()

        # Reusable valid CI run JSON and release manifest JSON.
        cls.valid_ci_run = {
            "id": RUN_ID,
            "head_sha": cls.commit_s,
            "status": "completed",
            "conclusion": "success",
            "jobs": [
                {
                    "name": "verify",
                    "status": "completed",
                    "conclusion": "success",
                    "steps": [
                        {"name": "Checkout", "status": "completed", "conclusion": "success"},
                        {"name": "Quality gate", "status": "completed", "conclusion": "success"},
                    ],
                }
            ],
        }
        cls.valid_release_manifest = {
            "tag_name": TAG_NAME,
            "draft": False,
            "assets": [
                {"name": name, "sha256": cls.asset_digests[name], "size": cls.asset_sizes[name]}
                for name in sorted(cls.asset_digests)
            ],
        }

    @classmethod
    def tearDownClass(cls) -> None:
        if hasattr(cls, "_base_temp"):
            cls._base_temp.cleanup()

    def _clone_fixture(self) -> tuple[Path, Path, Path, Path]:
        temp = tempfile.TemporaryDirectory(prefix="rsia-v101-case-")
        self.addCleanup(temp.cleanup)
        case_dir = Path(temp.name).resolve()
        repo = case_dir / "repo"
        assets = case_dir / "assets"
        shutil.copytree(self.template_repo, repo)
        shutil.copytree(self.template_assets_dir, assets)
        ci_json = case_dir / "ci_run.json"
        rel_manifest = case_dir / "release_manifest.json"
        _write_json(ci_json, self.valid_ci_run)
        _write_json(rel_manifest, self.valid_release_manifest)
        return repo, assets, ci_json, rel_manifest

    def _commit_manifest_mutation(
        self,
        repo: Path,
        *,
        mutate_manifest=None,
        mutate_missing=None,
        sync_missing_sha: bool = True,
    ) -> str:
        manifest_path = repo / v101.SUPPORT_SCOPE_REL
        missing_path = repo / v101.EVIDENCE_MISSING_REL
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        missing = json.loads(missing_path.read_text(encoding="utf-8"))
        if mutate_missing is not None:
            mutate_missing(missing)
        raw_missing = _write_json(missing_path, missing)
        if sync_missing_sha:
            manifest["evidence_missing_register"]["sha256"] = _sha256_bytes(raw_missing)
        if mutate_manifest is not None:
            mutate_manifest(manifest)
        _write_json(manifest_path, manifest)
        _git(repo, "add", v101.SUPPORT_SCOPE_REL, v101.EVIDENCE_MISSING_REL)
        _git(repo, "commit", "-m", "Mutate completion fixture")
        return _git(repo, "rev-parse", "HEAD").stdout.strip()

    def _first_rerun(self, manifest: dict) -> tuple[str, dict]:
        first_orig = next(iter(self.orig_supersedes))
        orig_task = self.orig_supersedes[first_orig][0]
        target_id = f"{first_orig}{v101.RERUN_ID_SUFFIX}"
        for rec in manifest["e_scopes"][orig_task]["verified_subscopes"]:
            if rec["id"] == target_id:
                return target_id, rec
        raise AssertionError(f"missing {target_id}")

    # ---- --phase tag tests ----

    def test_phase_tag_passes_with_assets_dir_and_cli(self) -> None:
        repo, assets, ci_json, _ = self._clone_fixture()
        buf = io.StringIO()
        with redirect_stdout(buf):
            code = v101.main([
                "--phase", "tag",
                "--repo-root", str(repo),
                "--tag", TAG_NAME,
                "--commit", self.commit_s,
                "--ci-run-json", str(ci_json),
                "--release-assets-dir", str(assets),
            ])
        self.assertEqual(code, 0, buf.getvalue())
        payload = json.loads(buf.getvalue())
        self.assertTrue(payload["valid"])
        self.assertEqual(payload["phase"], "tag")
        self.assertEqual(payload["tag_commit"], self.commit_s)
        self.assertEqual(payload["ci_run"]["verify_job_conclusion"], "success")
        self.assertEqual(payload["ci_run"]["quality_gate_conclusion"], "success")
        self.assertEqual(payload["assets"]["verified_count"], 18)
        self.assertEqual(payload["errors"], [])

    def test_phase_tag_passes_with_release_manifest_and_no_jobs(self) -> None:
        repo, _, ci_json, rel_manifest = self._clone_fixture()
        ci_no_jobs = {k: v for k, v in self.valid_ci_run.items() if k != "jobs"}
        _write_json(ci_json, ci_no_jobs)
        report = v101.verify_release(
            phase="tag",
            repo_root=repo,
            tag=TAG_NAME,
            ci_run_json=ci_json,
            release_manifest_json=rel_manifest,
        )
        self.assertTrue(report.valid, report.errors)
        self.assertIsNone(report.ci_run["verify_job_conclusion"])
        self.assertEqual(report.assets["source"], "manifest")

    def test_phase_tag_live_gh_path_hashes_downloaded_assets_offline(self) -> None:
        repo, assets, _, _ = self._clone_fixture()
        api_assets = [
            {"name": name, "size": self.asset_sizes[name]}
            for name in sorted(self.asset_digests)
        ]

        def fake_gh(args: list[str], *, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
            if args[:1] == ["api"] and args[1].endswith(f"/actions/runs/{RUN_ID}"):
                run_only = {k: v for k, v in self.valid_ci_run.items() if k != "jobs"}
                return subprocess.CompletedProcess(["gh", *args], 0, json.dumps(run_only), "")
            if args[:1] == ["api"] and "/jobs?per_page=100&page=1" in args[1]:
                return subprocess.CompletedProcess(
                    ["gh", *args],
                    0,
                    json.dumps({"total_count": 1, "jobs": self.valid_ci_run["jobs"]}),
                    "",
                )
            if args[:1] == ["api"] and args[1].endswith(f"/releases/tags/{TAG_NAME}"):
                return subprocess.CompletedProcess(
                    ["gh", *args],
                    0,
                    json.dumps({"id": 77, "tag_name": TAG_NAME, "draft": False}),
                    "",
                )
            if args[:1] == ["api"] and "/releases/77/assets?per_page=100&page=1" in args[1]:
                return subprocess.CompletedProcess(["gh", *args], 0, json.dumps(api_assets), "")
            if args[:2] == ["release", "download"]:
                dir_idx = args.index("--dir")
                dst = Path(args[dir_idx + 1])
                for item in assets.iterdir():
                    shutil.copyfile(item, dst / item.name)
                return subprocess.CompletedProcess(["gh", *args], 0, "", "")
            raise AssertionError(f"unexpected gh invocation: {args}")

        with patch.object(v101, "_run_gh", side_effect=fake_gh):
            report = v101.verify_release(phase="tag", repo_root=repo, tag=TAG_NAME)
        self.assertTrue(report.valid, report.errors)
        self.assertEqual(report.ci_run["source"], "gh")
        self.assertEqual(report.assets["source"], "gh")
        self.assertEqual(report.assets["verified_count"], 18)

    def test_phase_tag_fails_on_unsigned_lightweight_untrusted_and_renamed_tags(self) -> None:
        # 1. Unsigned annotated tag
        repo, assets, ci_json, _ = self._clone_fixture()
        _git(repo, "tag", "-d", TAG_NAME)
        _git(repo, "tag", "-a", TAG_NAME, "-m", self.valid_annotation, self.commit_s)
        report = v101.verify_release(
            phase="tag", repo_root=repo, tag=TAG_NAME, ci_run_json=ci_json, release_assets_dir=assets
        )
        self.assertFalse(report.valid)
        self.assertTrue(any("git tag -v" in e for e in report.errors), report.errors)

        # 2. Lightweight tag
        _git(repo, "tag", "-d", TAG_NAME)
        _git(repo, "tag", TAG_NAME, self.commit_s)
        report = v101.verify_release(
            phase="tag", repo_root=repo, tag=TAG_NAME, ci_run_json=ci_json, release_assets_dir=assets
        )
        self.assertFalse(report.valid)
        self.assertTrue(any("not a signed annotated tag" in e for e in report.errors), report.errors)

        # 3. Signed with untrusted key
        _git(repo, "tag", "-d", TAG_NAME)
        _git(repo, "config", "user.signingkey", str(self.untrusted_key))
        _git(repo, "tag", "-s", TAG_NAME, "-m", self.valid_annotation, self.commit_s)
        report = v101.verify_release(
            phase="tag", repo_root=repo, tag=TAG_NAME, ci_run_json=ci_json, release_assets_dir=assets
        )
        self.assertFalse(report.valid)
        self.assertTrue(any("git tag -v" in e for e in report.errors), report.errors)

        # 4. Valid signed tag object copied to a spoofed ref name
        repo2, assets2, ci_json2, _ = self._clone_fixture()
        _git(repo2, "tag", "-s", "other-tag", "-m", self.valid_annotation, self.commit_s)
        other_oid = _git(repo2, "rev-parse", "refs/tags/other-tag").stdout.strip()
        _git(repo2, "update-ref", f"refs/tags/{TAG_NAME}", other_oid)
        report = v101.verify_release(
            phase="tag", repo_root=repo2, tag=TAG_NAME, ci_run_json=ci_json2, release_assets_dir=assets2
        )
        self.assertFalse(report.valid)
        self.assertTrue(any("does not match ref name" in e for e in report.errors), report.errors)

    def test_phase_tag_reads_the_signer_registry_from_the_tagged_commit(self) -> None:
        repo, assets, ci_json, _ = self._clone_fixture()
        _git(repo, "checkout", "-q", self.commit_s)
        _git(repo, "rm", "-q", "governance/signers.toml")
        _git(repo, "commit", "-q", "-m", "Commit without a signer registry")
        _git(repo, "tag", "-f", "-s", TAG_NAME, "-m", self.valid_annotation, "HEAD")
        # A registry in the working tree is not the tagged commit's registry.
        write_registry(repo, signer_entry(self.trusted_key, valid_from="2020-01-01T00:00:00Z"))
        report = v101.verify_release(
            phase="tag", repo_root=repo, tag=TAG_NAME, ci_run_json=ci_json, release_assets_dir=assets
        )
        self.assertFalse(report.valid)
        self.assertTrue(any("signer_registry_missing" in e for e in report.errors), report.errors)

    def test_default_github_repository_is_the_canonical_one(self) -> None:
        self.assertEqual(v101.DEFAULT_GITHUB_REPO, "openwrok/RSIAgent")

    def test_phase_tag_fails_on_ci_run_mismatches_and_failed_gates(self) -> None:
        # 1. Annotation ci_run head_sha != S
        repo, assets, ci_json, _ = self._clone_fixture()
        bad_ann = self.valid_annotation.replace(self.commit_s, "0" * 40)
        _git(repo, "tag", "-f", "-s", TAG_NAME, "-m", bad_ann, self.commit_s)
        report = v101.verify_release(
            phase="tag", repo_root=repo, tag=TAG_NAME, ci_run_json=ci_json, release_assets_dir=assets
        )
        self.assertFalse(report.valid)
        self.assertTrue(any("head_sha" in e for e in report.errors), report.errors)

        # 2. CI JSON mutations
        cases = [
            ("wrong_head_sha", lambda d: d.update(head_sha="f" * 40)),
            ("wrong_run_id", lambda d: d.update(id=RUN_ID + 1)),
            ("bool_run_id", lambda d: d.update(id=True)),
            ("failed_conclusion", lambda d: d.update(conclusion="failure")),
            ("in_progress_status", lambda d: d.update(status="in_progress")),
            ("verify_job_failed", lambda d: d["jobs"][0].update(conclusion="failure")),
            ("quality_gate_failed", lambda d: d["jobs"][0]["steps"][1].update(conclusion="failure")),
            ("missing_verify_job", lambda d: d.update(jobs=[{"name": "lint", "status": "completed", "conclusion": "success"}])),
        ]
        for label, mutate in cases:
            with self.subTest(case=label):
                repo_c, assets_c, ci_c, _ = self._clone_fixture()
                data = copy.deepcopy(self.valid_ci_run)
                mutate(data)
                _write_json(ci_c, data)
                rep = v101.verify_release(
                    phase="tag", repo_root=repo_c, tag=TAG_NAME, ci_run_json=ci_c, release_assets_dir=assets_c
                )
                self.assertFalse(rep.valid, f"{label} unexpectedly passed")

    def test_phase_tag_fails_on_malformed_annotations(self) -> None:
        bad_annotations = {
            "missing_ci_run": f"asset a.log sha256 {'a'*64}\n",
            "duplicate_ci_run": (
                f"ci_run {RUN_ID} head_sha {self.commit_s}\n"
                f"ci_run {RUN_ID} head_sha {self.commit_s}\n"
                f"asset a.log sha256 {'a'*64}\n"
            ),
            "malformed_ci_run": f"ci_run abc head_sha {self.commit_s}\nasset a.log sha256 {'a'*64}\n",
            "no_assets": f"ci_run {RUN_ID} head_sha {self.commit_s}\n",
            "malformed_asset": f"ci_run {RUN_ID} head_sha {self.commit_s}\nasset a.log sha256 NOTHEX\n",
            "traversal_asset": f"ci_run {RUN_ID} head_sha {self.commit_s}\nasset ../a.log sha256 {'a'*64}\n",
            "hidden_asset": f"ci_run {RUN_ID} head_sha {self.commit_s}\nasset .secret sha256 {'a'*64}\n",
            "duplicate_asset": (
                f"ci_run {RUN_ID} head_sha {self.commit_s}\n"
                f"asset a.log sha256 {'a'*64}\n"
                f"asset a.log sha256 {'a'*64}\n"
            ),
        }
        for label, ann in bad_annotations.items():
            with self.subTest(case=label):
                repo, assets, ci_json, _ = self._clone_fixture()
                _git(repo, "tag", "-f", "-s", TAG_NAME, "-m", ann, self.commit_s)
                rep = v101.verify_release(
                    phase="tag", repo_root=repo, tag=TAG_NAME, ci_run_json=ci_json, release_assets_dir=assets
                )
                self.assertFalse(rep.valid, f"{label} unexpectedly passed")

    def test_phase_tag_fails_on_tampered_missing_extra_and_symlink_assets(self) -> None:
        first_asset = next(iter(self.orig_to_log_asset.values()))

        # 1. Tampered asset bytes in dir
        repo, assets, ci_json, _ = self._clone_fixture()
        (assets / first_asset).write_bytes(b"tampered bytes\n")
        rep = v101.verify_release(
            phase="tag", repo_root=repo, tag=TAG_NAME, ci_run_json=ci_json, release_assets_dir=assets
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("SHA-256 mismatch" in e for e in rep.errors), rep.errors)

        # 2. Missing asset in dir
        repo, assets, ci_json, _ = self._clone_fixture()
        (assets / first_asset).unlink()
        rep = v101.verify_release(
            phase="tag", repo_root=repo, tag=TAG_NAME, ci_run_json=ci_json, release_assets_dir=assets
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("missing annotated asset" in e for e in rep.errors), rep.errors)

        # 3. Extra unannotated asset in dir
        repo, assets, ci_json, _ = self._clone_fixture()
        (assets / "unannotated.log").write_bytes(b"sneaky\n")
        rep = v101.verify_release(
            phase="tag", repo_root=repo, tag=TAG_NAME, ci_run_json=ci_json, release_assets_dir=assets
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("unannotated extra asset" in e for e in rep.errors), rep.errors)

        # 4. Symlink inside assets dir
        repo, assets, ci_json, _ = self._clone_fixture()
        outside = assets.parent / "outside.log"
        outside.write_bytes((assets / first_asset).read_bytes())
        (assets / first_asset).unlink()
        (assets / first_asset).symlink_to(outside)
        rep = v101.verify_release(
            phase="tag", repo_root=repo, tag=TAG_NAME, ci_run_json=ci_json, release_assets_dir=assets
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("symlink" in e for e in rep.errors), rep.errors)

        # 5. Tampered / draft / wrong-tag release manifest JSON
        manifest_cases = [
            ("tampered_sha", lambda d: d["assets"][0].update(sha256="0" * 64)),
            ("missing_asset", lambda d: d["assets"].pop()),
            ("extra_asset", lambda d: d["assets"].append({"name": "extra.log", "sha256": "b" * 64, "size": 1})),
            ("draft_release", lambda d: d.update(draft=True)),
            ("wrong_tag_name", lambda d: d.update(tag_name="rsia-v1.0.0-other")),
        ]
        for label, mutate in manifest_cases:
            with self.subTest(manifest_case=label):
                repo_m, _, ci_m, rel_m = self._clone_fixture()
                data = copy.deepcopy(self.valid_release_manifest)
                mutate(data)
                _write_json(rel_m, data)
                rep = v101.verify_release(
                    phase="tag", repo_root=repo_m, tag=TAG_NAME, ci_run_json=ci_m, release_manifest_json=rel_m
                )
                self.assertFalse(rep.valid, f"{label} unexpectedly passed")

    def test_phase_tag_rejects_commit_mismatch_and_complete_commit_flag(self) -> None:
        repo, assets, ci_json, _ = self._clone_fixture()
        rep = v101.verify_release(
            phase="tag",
            repo_root=repo,
            tag=TAG_NAME,
            expected_tag_commit=self.commit_sp,
            ci_run_json=ci_json,
            release_assets_dir=assets,
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("--commit" in e for e in rep.errors), rep.errors)

        rep2 = v101.verify_release(
            phase="tag",
            repo_root=repo,
            tag=TAG_NAME,
            complete_commit_ref=self.commit_sp,
            ci_run_json=ci_json,
            release_assets_dir=assets,
        )
        self.assertFalse(rep2.valid)
        self.assertTrue(any("--complete-commit" in e for e in rep2.errors), rep2.errors)

    # ---- --phase complete tests ----

    def test_phase_complete_passes_on_valid_s_prime_and_explicit_complete_commit(self) -> None:
        repo, assets, ci_json, rel_manifest = self._clone_fixture()
        buf = io.StringIO()
        with redirect_stdout(buf):
            code = v101.main([
                "--phase", "complete",
                "--repo-root", str(repo),
                "--tag", TAG_NAME,
                "--ci-run-json", str(ci_json),
                "--release-assets-dir", str(assets),
            ])
        self.assertEqual(code, 0, buf.getvalue())
        payload = json.loads(buf.getvalue())
        self.assertTrue(payload["valid"])
        self.assertEqual(payload["tag_commit"], self.commit_s)
        self.assertEqual(payload["complete_commit"], self.commit_sp)
        self.assertEqual(payload["complete_checks"]["r24_count"], 24)
        self.assertEqual(payload["complete_checks"]["r24_supersedes_count"], 17)
        self.assertEqual(payload["complete_checks"]["validated_rerun_count"], 17)

        # Also passes via release manifest + explicit --complete-commit after HEAD moves ahead.
        (repo / "README.tmp").write_text("later commit\n", encoding="utf-8")
        _git(repo, "add", "README.tmp")
        _git(repo, "commit", "-m", "Follow-up commit")
        rep = v101.verify_release(
            phase="complete",
            repo_root=repo,
            tag=TAG_NAME,
            complete_commit_ref=self.commit_sp,
            ci_run_json=ci_json,
            release_manifest_json=rel_manifest,
        )
        self.assertTrue(rep.valid, rep.errors)

    def test_phase_complete_fails_on_commit_alignment_and_working_tree_drift(self) -> None:
        # 1. S' == S
        repo, assets, ci_json, _ = self._clone_fixture()
        rep = v101.verify_release(
            phase="complete",
            repo_root=repo,
            tag=TAG_NAME,
            complete_commit_ref=self.commit_s,
            ci_run_json=ci_json,
            release_assets_dir=assets,
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("strictly after tag commit S" in e for e in rep.errors), rep.errors)

        # 2. S is not an ancestor of S' (divergent orphan/side branch)
        _git(repo, "checkout", "--orphan", "divergent")
        _git(repo, "commit", "-m", "Divergent commit with copied tree")
        divergent_sha = _git(repo, "rev-parse", "HEAD").stdout.strip()
        rep = v101.verify_release(
            phase="complete",
            repo_root=repo,
            tag=TAG_NAME,
            complete_commit_ref=divergent_sha,
            ci_run_json=ci_json,
            release_assets_dir=assets,
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("not a strict ancestor" in e for e in rep.errors), rep.errors)

        # 3. Rerun source_sha != S
        repo2, assets2, ci_json2, _ = self._clone_fixture()

        def mutate_source_sha(manifest: dict) -> None:
            _, rec = self._first_rerun(manifest)
            rec["source_sha"] = self.commit_sp

        self._commit_manifest_mutation(repo2, mutate_manifest=mutate_source_sha)
        rep = v101.verify_release(
            phase="complete", repo_root=repo2, tag=TAG_NAME, ci_run_json=ci_json2, release_assets_dir=assets2
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("source_sha must equal tag commit" in e for e in rep.errors), rep.errors)

        # 4. Uncommitted working tree drift when checking default HEAD
        repo3, assets3, ci_json3, _ = self._clone_fixture()
        (repo3 / v101.SUPPORT_SCOPE_REL).write_text("{\"dirty\": true}\n", encoding="utf-8")
        rep = v101.verify_release(
            phase="complete", repo_root=repo3, tag=TAG_NAME, ci_run_json=ci_json3, release_assets_dir=assets3
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("working tree" in e for e in rep.errors), rep.errors)

    def test_phase_complete_fails_on_missing_extra_or_modified_original_records(self) -> None:
        # 1. Missing 1 rerun record (16/17)
        repo, assets, ci_json, _ = self._clone_fixture()
        first_orig = next(iter(self.orig_supersedes))
        first_task = self.orig_supersedes[first_orig][0]
        first_rerun_id = f"{first_orig}{v101.RERUN_ID_SUFFIX}"

        def drop_one_rerun(manifest: dict) -> None:
            manifest["e_scopes"][first_task]["verified_subscopes"] = [
                r for r in manifest["e_scopes"][first_task]["verified_subscopes"] if r["id"] != first_rerun_id
            ]

        self._commit_manifest_mutation(repo, mutate_manifest=drop_one_rerun)
        rep = v101.verify_release(
            phase="complete", repo_root=repo, tag=TAG_NAME, ci_run_json=ci_json, release_assets_dir=assets
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("missing 1 rerun record" in e for e in rep.errors), rep.errors)

        # 2. Extra rerun record (18/17)
        repo2, assets2, ci_json2, _ = self._clone_fixture()

        def add_extra_rerun(manifest: dict) -> None:
            _, rec = self._first_rerun(manifest)
            extra = copy.deepcopy(rec)
            extra["id"] = f"{first_task}.extra_bogus{v101.RERUN_ID_SUFFIX}"
            manifest["e_scopes"][first_task]["verified_subscopes"].append(extra)

        self._commit_manifest_mutation(repo2, mutate_manifest=add_extra_rerun)
        rep = v101.verify_release(
            phase="complete", repo_root=repo2, tag=TAG_NAME, ci_run_json=ci_json2, release_assets_dir=assets2
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("unexpected extra rerun record" in e for e in rep.errors), rep.errors)

        # 3. Original R24 record mutated between S and S'
        repo3, assets3, ci_json3, _ = self._clone_fixture()

        def mutate_original(manifest: dict) -> None:
            for r in manifest["e_scopes"][first_task]["verified_subscopes"]:
                if r["id"] == first_orig:
                    r["description"] = "mutated original"

        self._commit_manifest_mutation(repo3, mutate_manifest=mutate_original)
        rep = v101.verify_release(
            phase="complete", repo_root=repo3, tag=TAG_NAME, ci_run_json=ci_json3, release_assets_dir=assets3
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("was modified or moved" in e for e in rep.errors), rep.errors)

    def test_phase_complete_fails_on_note_substitution_and_schema_violations(self) -> None:
        mutations = {
            "drop_actual_result_add_note": lambda rec: (rec.pop("actual_result"), rec.update(note="see release")),
            "drop_risk_add_note": lambda rec: (rec.pop("risk"), rec.update(note="no risk")),
            "drop_execution_add_note": lambda rec: (rec.pop("execution"), rec.update(note="ran in ci")),
            "drop_merged_sha_key": lambda rec: rec.pop("merged_sha"),
            "exit_code_nonzero": lambda rec: rec.update(exit_code=1),
            "exit_code_bool_false": lambda rec: rec.update(exit_code=False),
            "plan_recheck_required": lambda rec: rec.update(plan_recheck="required"),
            "command_mismatch": lambda rec: rec.update(command="cargo test --locked --offline -p evo-core --test other"),
            "unknown_key_supersedes_evidence_ref": lambda rec: rec.update(
                supersedes_evidence_ref=rec["completes"][0]
            ),
            "forbidden_supersedes_key": lambda rec: rec.update(supersedes=[rec["completes"][0]]),
            "missing_completes_only_note": lambda rec: (rec.pop("completes"), rec.update(note="completes original")),
            "completes_extra_id": lambda rec: rec.update(completes=[rec["completes"][0], "E00.other"]),
            "execution_copies_declared_cmd": lambda rec: rec["execution"].update(command=rec["command"]),
            "execution_nonzero": lambda rec: rec["execution"].update(exit_code=1),
        }
        for label, mutate in mutations.items():
            with self.subTest(case=label):
                repo, assets, ci_json, _ = self._clone_fixture()

                def apply(manifest: dict, fn=mutate) -> None:
                    _, rec = self._first_rerun(manifest)
                    fn(rec)

                self._commit_manifest_mutation(repo, mutate_manifest=apply)
                rep = v101.verify_release(
                    phase="complete", repo_root=repo, tag=TAG_NAME, ci_run_json=ci_json, release_assets_dir=assets
                )
                self.assertFalse(rep.valid, f"{label} unexpectedly passed")

    def test_phase_complete_fails_on_digest_and_evidence_missing_mismatches(self) -> None:
        first_orig = next(iter(self.orig_supersedes))
        first_rerun_id = f"{first_orig}{v101.RERUN_ID_SUFFIX}"

        # 1. input_digest not in tag annotation
        repo, assets, ci_json, _ = self._clone_fixture()
        self._commit_manifest_mutation(
            repo, mutate_manifest=lambda m: self._first_rerun(m)[1].update(input_digest="e" * 64)
        )
        rep = v101.verify_release(
            phase="complete", repo_root=repo, tag=TAG_NAME, ci_run_json=ci_json, release_assets_dir=assets
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("input_digest" in e for e in rep.errors), rep.errors)

        # 2. input_digest is in tag annotation (another asset) but does not match input_ref's asset
        repo, assets, ci_json, _ = self._clone_fixture()
        other_digest = self.asset_digests[self.shared_input_name]
        self._commit_manifest_mutation(
            repo, mutate_manifest=lambda m: self._first_rerun(m)[1].update(input_digest=other_digest)
        )
        rep = v101.verify_release(
            phase="complete", repo_root=repo, tag=TAG_NAME, ci_run_json=ci_json, release_assets_dir=assets
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("does not match annotated digest" in e for e in rep.errors), rep.errors)

        # 3. Missing evidence-missing.json log_path entry
        repo, assets, ci_json, _ = self._clone_fixture()
        self._commit_manifest_mutation(
            repo,
            mutate_missing=lambda reg: reg.update(
                entries=[e for e in reg["entries"] if not (e["record_id"] == first_rerun_id and e["field"] == "log_path")]
            ),
        )
        rep = v101.verify_release(
            phase="complete", repo_root=repo, tag=TAG_NAME, ci_run_json=ci_json, release_assets_dir=assets
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("missing from reports/evidence-missing.json" in e for e in rep.errors), rep.errors)

        # 4. Mismatched availability / sha256 / bytes / unknown_reason in evidence-missing.json
        entry_mutations = {
            "wrong_availability": lambda e: e.update(availability="author_local_only"),
            "wrong_tag_availability": lambda e: e.update(availability="release_asset:rsia-v1.0.0-other"),
            "wrong_sha256": lambda e: e.update(expected_sha256="c" * 64),
            "wrong_bytes": lambda e: e.update(expected_bytes=e["expected_bytes"] + 1),
            "unknown_bytes": lambda e: e.update(expected_bytes="unknown", unknown_reason="lost"),
            "forbidden_unknown_reason": lambda e: e.update(unknown_reason="should not be here"),
        }
        for label, mutate_entry in entry_mutations.items():
            with self.subTest(entry_case=label):
                repo_e, assets_e, ci_e, _ = self._clone_fixture()

                def mut_reg(reg: dict, fn=mutate_entry) -> None:
                    for entry in reg["entries"]:
                        if entry["record_id"] == first_rerun_id and entry["field"] == "log_path":
                            fn(entry)
                            return
                    raise AssertionError("log_path entry not found")

                self._commit_manifest_mutation(repo_e, mutate_missing=mut_reg)
                rep = v101.verify_release(
                    phase="complete", repo_root=repo_e, tag=TAG_NAME, ci_run_json=ci_e, release_assets_dir=assets_e
                )
                self.assertFalse(rep.valid, f"{label} unexpectedly passed")

        # 5. Stale evidence_missing_register.sha256 pointer in support-scope.json
        repo_s, assets_s, ci_s, _ = self._clone_fixture()
        self._commit_manifest_mutation(
            repo_s,
            mutate_missing=lambda reg: reg.update(basis=reg["basis"] + " "),
            sync_missing_sha=False,
        )
        rep = v101.verify_release(
            phase="complete", repo_root=repo_s, tag=TAG_NAME, ci_run_json=ci_s, release_assets_dir=assets_s
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("evidence_missing_register pointer" in e for e in rep.errors), rep.errors)

    def test_phase_complete_edge_cases_duplicate_log_wrong_task_and_tracked_input_ref(self) -> None:
        orig_ids = list(self.orig_supersedes)
        first_orig, second_orig = orig_ids[0], orig_ids[1]
        first_task = self.orig_supersedes[first_orig][0]
        second_task = self.orig_supersedes[second_orig][0]
        first_rerun_id = f"{first_orig}{v101.RERUN_ID_SUFFIX}"
        second_rerun_id = f"{second_orig}{v101.RERUN_ID_SUFFIX}"

        # 1. Duplicate log_path across two rerun records
        repo, assets, ci_json, _ = self._clone_fixture()
        first_log = f"{v101.RERUN_LOG_PREFIX}{self.orig_to_log_asset[first_orig]}"

        def dup_log_path(manifest: dict) -> None:
            for r in manifest["e_scopes"][second_task]["verified_subscopes"]:
                if r["id"] == second_rerun_id:
                    r["log_path"] = first_log

        self._commit_manifest_mutation(repo, mutate_manifest=dup_log_path)
        rep = v101.verify_release(
            phase="complete", repo_root=repo, tag=TAG_NAME, ci_run_json=ci_json, release_assets_dir=assets
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("shared by multiple records" in e for e in rep.errors), rep.errors)

        # 2. Rerun record registered under wrong E-task
        repo2, assets2, ci_json2, _ = self._clone_fixture()

        def move_wrong_task(manifest: dict) -> None:
            moved = None
            kept = []
            for r in manifest["e_scopes"][first_task]["verified_subscopes"]:
                if r["id"] == first_rerun_id:
                    moved = r
                else:
                    kept.append(r)
            assert moved is not None
            manifest["e_scopes"][first_task]["verified_subscopes"] = kept
            manifest["e_scopes"][second_task]["verified_subscopes"].append(moved)

        self._commit_manifest_mutation(repo2, mutate_manifest=move_wrong_task)
        rep = v101.verify_release(
            phase="complete", repo_root=repo2, tag=TAG_NAME, ci_run_json=ci_json2, release_assets_dir=assets2
        )
        self.assertFalse(rep.valid)
        self.assertTrue(any("registered under task" in e for e in rep.errors), rep.errors)

        # 3. Missing evidence-missing.json entry for out/a0a-v101/ input_ref and record_source
        for target_field in ("input_ref", "record_source"):
            with self.subTest(missing_field=target_field):
                repo_f, assets_f, ci_f, _ = self._clone_fixture()
                self._commit_manifest_mutation(
                    repo_f,
                    mutate_missing=lambda reg, fld=target_field: reg.update(
                        entries=[
                            e for e in reg["entries"] if not (e["record_id"] == second_rerun_id and e["field"] == fld)
                        ]
                    ),
                )
                rep = v101.verify_release(
                    phase="complete", repo_root=repo_f, tag=TAG_NAME, ci_run_json=ci_f, release_assets_dir=assets_f
                )
                self.assertFalse(rep.valid)
                self.assertTrue(any(f"{target_field}" in e for e in rep.errors), rep.errors)

        # 4. Tracked input_ref outside out/ passes when SHA-256 matches annotated digest, fails on mismatch
        repo_t, assets_t, ci_t, _ = self._clone_fixture()
        tracked_input = repo_t / "docs" / "v101-tracked-input.json"
        tracked_input.write_bytes((assets_t / self.shared_input_name).read_bytes())
        _git(repo_t, "add", "docs/v101-tracked-input.json")

        def use_tracked_input(manifest: dict) -> None:
            _, rec = self._first_rerun(manifest)
            rec["input_ref"] = "docs/v101-tracked-input.json"
            rec["input_digest"] = self.asset_digests[self.shared_input_name]

        self._commit_manifest_mutation(
            repo_t,
            mutate_manifest=use_tracked_input,
            mutate_missing=lambda reg: reg.update(
                entries=[e for e in reg["entries"] if not (e["record_id"] == first_rerun_id and e["field"] == "input_ref")]
            ),
        )
        rep_ok = v101.verify_release(
            phase="complete", repo_root=repo_t, tag=TAG_NAME, ci_run_json=ci_t, release_assets_dir=assets_t
        )
        self.assertTrue(rep_ok.valid, rep_ok.errors)

        # Now mutate tracked file contents so its SHA-256 diverges from input_digest -> must fail closed.
        tracked_input.write_bytes(b"{\"tampered\": true}\n")
        _git(repo_t, "add", "docs/v101-tracked-input.json")
        _git(repo_t, "commit", "-m", "Tamper tracked input_ref")
        rep_bad = v101.verify_release(
            phase="complete", repo_root=repo_t, tag=TAG_NAME, ci_run_json=ci_t, release_assets_dir=assets_t
        )
        self.assertFalse(rep_bad.valid)
        self.assertTrue(any("input_ref" in e and "SHA-256" in e for e in rep_bad.errors), rep_bad.errors)

    def test_phase_tag_live_gh_rejects_tampered_download_and_cli_failure(self) -> None:
        repo, assets, _, _ = self._clone_fixture()
        api_assets = [
            {"name": name, "size": self.asset_sizes[name]}
            for name in sorted(self.asset_digests)
        ]
        first_asset = next(iter(self.orig_to_log_asset.values()))

        def fake_gh_tampered(args: list[str], *, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
            if args[:1] == ["api"] and args[1].endswith(f"/actions/runs/{RUN_ID}"):
                return subprocess.CompletedProcess(["gh", *args], 0, json.dumps({k: v for k, v in self.valid_ci_run.items() if k != "jobs"}), "")
            if args[:1] == ["api"] and "/jobs?per_page=100&page=1" in args[1]:
                return subprocess.CompletedProcess(["gh", *args], 0, json.dumps({"total_count": 1, "jobs": self.valid_ci_run["jobs"]}), "")
            if args[:1] == ["api"] and args[1].endswith(f"/releases/tags/{TAG_NAME}"):
                return subprocess.CompletedProcess(["gh", *args], 0, json.dumps({"id": 77, "tag_name": TAG_NAME, "draft": False}), "")
            if args[:1] == ["api"] and "/releases/77/assets?per_page=100&page=1" in args[1]:
                return subprocess.CompletedProcess(["gh", *args], 0, json.dumps(api_assets), "")
            if args[:2] == ["release", "download"]:
                dst = Path(args[args.index("--dir") + 1])
                for item in assets.iterdir():
                    shutil.copyfile(item, dst / item.name)
                # Tamper one downloaded byte while keeping file size identical!
                raw = bytearray((dst / first_asset).read_bytes())
                raw[0] ^= 0xFF
                (dst / first_asset).write_bytes(bytes(raw))
                return subprocess.CompletedProcess(["gh", *args], 0, "", "")
            raise AssertionError(f"unexpected gh invocation: {args}")

        with patch.object(v101, "_run_gh", side_effect=fake_gh_tampered):
            rep = v101.verify_release(phase="tag", repo_root=repo, tag=TAG_NAME)
        self.assertFalse(rep.valid)
        self.assertTrue(any("SHA-256 mismatch" in e for e in rep.errors), rep.errors)

        def fake_gh_error(args: list[str], *, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
            return subprocess.CompletedProcess(["gh", *args], 1, "", "HTTP 404 Not Found")

        with patch.object(v101, "_run_gh", side_effect=fake_gh_error):
            rep_err = v101.verify_release(phase="tag", repo_root=repo, tag=TAG_NAME)
        self.assertFalse(rep_err.valid)
        self.assertTrue(any("gh api failed" in e for e in rep_err.errors), rep_err.errors)


if __name__ == "__main__":
    unittest.main()
