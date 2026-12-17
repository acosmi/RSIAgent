#!/usr/bin/env python3
"""Automated unit + negative-injection tests for V123.a / V123.b / V123.c."""
from __future__ import annotations

import copy
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO_ROOT / "scripts"))
import check_harness2_v123 as v123  # noqa: E402


def _make_fixture_repo(tmp: Path) -> Path:
    root = tmp / "repo"
    (root / "reports").mkdir(parents=True)
    (root / "docs").mkdir(parents=True)
    shutil.copy2(REPO_ROOT / "LICENSE", root / "LICENSE")
    shutil.copy2(REPO_ROOT / "Cargo.toml", root / "Cargo.toml")
    shutil.copy2(REPO_ROOT / "reports/support-scope.json", root / "reports/support-scope.json")
    shutil.copy2(REPO_ROOT / "docs/implementation-ledger.md", root / "docs/implementation-ledger.md")
    for member in v123.EXPECTED_WORKSPACE_MEMBERS:
        dst = root / member
        dst.mkdir(parents=True, exist_ok=True)
        shutil.copy2(REPO_ROOT / member / "Cargo.toml", dst / "Cargo.toml")
    return root


def _valid_redistribution_manifest() -> dict:
    return {
        "upstream_commit": v123.HARNESS2_COMMIT,
        "apache_2_0_license_included": True,
        "attribution_preserved": True,
        "notice_check": {
            "checked_commit": v123.HARNESS2_COMMIT,
            "has_notice_file": False,
            "notice_retained": False,
        },
        "copied_or_reviewed_sources": [
            {
                "path": "harness2/core/recursion.py",
                "blob_sha": v123.EXPECTED_HSF["HSF04"][1],
                "license": "Apache-2.0",
                "read_range": "L1-L240",
                "marked_reviewed": True,
            }
        ],
        "modified_files": [
            {
                "path": "adapted/probe_compose_note.txt",
                "commit": v123.HARNESS2_COMMIT,
                "upstream_path": "harness2/core/recursion.py",
                "blob_sha": v123.EXPECTED_HSF["HSF04"][1],
                "modification_notice": "Adapted for RSIAgent §6.7.5 fixed method.",
            }
        ],
        "third_party_entries": [
            {
                "path": "third_party/example_dep",
                "license": "MIT",
                "notice_recorded": True,
            }
        ],
    }


class TestHarness2V123(unittest.TestCase):
    def test_real_repository_passes_v123_cli_and_library(self):
        result = v123.run_v123_check(REPO_ROOT)
        self.assertTrue(result["v123_valid"], result["errors"])
        self.assertEqual(result["hs_count"], 8)
        self.assertEqual(result["hsf_count"], 17)
        proc = subprocess.run(
            [sys.executable, str(REPO_ROOT / "scripts/check_harness2_v123.py"), "--repo-root", str(REPO_ROOT)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)

    def test_v123a_negative_injections_return_nonzero(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            # 1. Tampered blob_sha -> fail (exit 1).
            root = _make_fixture_repo(Path(tmpdir) / "blob")
            manifest_path = root / "reports/support-scope.json"
            data = json.loads(manifest_path.read_text(encoding="utf-8"))
            hsf04 = next(x for x in data["traceability"]["hsf_sources"] if x["id"] == "HSF04")
            hsf04["blob_sha"] = "0" * 40
            manifest_path.write_text(json.dumps(data, indent=2), encoding="utf-8")
            proc = subprocess.run(
                [sys.executable, str(REPO_ROOT / "scripts/check_harness2_v123.py"), "--repo-root", str(root)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(proc.returncode, 0)
            self.assertIn("blob_sha mismatch", proc.stdout)

            # 2. Missing license declaration -> fail (exit 1).
            root = _make_fixture_repo(Path(tmpdir) / "license")
            manifest_path = root / "reports/support-scope.json"
            data = json.loads(manifest_path.read_text(encoding="utf-8"))
            hsf05 = next(x for x in data["traceability"]["hsf_sources"] if x["id"] == "HSF05")
            hsf05["license"] = ""
            manifest_path.write_text(json.dumps(data, indent=2), encoding="utf-8")
            res = v123.run_v123_check(root)
            self.assertFalse(res["v123_valid"])
            self.assertTrue(any("missing or wrong license" in e for e in res["errors"]), res["errors"])

            # 3. Unread path marked reviewed / HSP01 cited as reviewed code source -> fail (exit 1).
            root = _make_fixture_repo(Path(tmpdir) / "unread")
            redist = _valid_redistribution_manifest()
            redist["copied_or_reviewed_sources"].append(
                {
                    "path": "harness2/core/recursion.py",
                    "blob_sha": v123.EXPECTED_HSF["HSF04"][1],
                    "license": "Apache-2.0",
                    "read_range": "unread",
                    "marked_reviewed": True,
                }
            )
            redist_path = root / "redist.json"
            redist_path.write_text(json.dumps(redist, indent=2), encoding="utf-8")
            proc = subprocess.run(
                [
                    sys.executable,
                    str(REPO_ROOT / "scripts/check_harness2_v123.py"),
                    "--repo-root",
                    str(root),
                    "--redistribution-manifest",
                    str(redist_path),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertNotEqual(proc.returncode, 0)
            self.assertIn("unread path", proc.stdout)

    def test_v123b_negative_injections_return_nonzero(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            # Valid baseline redistribution fixture passes.
            root = _make_fixture_repo(Path(tmpdir) / "ok")
            redist_path = root / "redist.json"
            redist_path.write_text(json.dumps(_valid_redistribution_manifest(), indent=2), encoding="utf-8")
            res = v123.run_v123_check(root, redistribution_manifest_path=redist_path)
            self.assertTrue(res["v123_valid"], res["errors"])

            # 1. Commit bumped without re-checking NOTICE -> fail.
            changed = copy.deepcopy(_valid_redistribution_manifest())
            changed["upstream_commit"] = "2" * 40
            redist_path.write_text(json.dumps(changed, indent=2), encoding="utf-8")
            res = v123.run_v123_check(root, redistribution_manifest_path=redist_path)
            self.assertFalse(res["v123_valid"])
            self.assertTrue(any("without re-checking NOTICE" in e for e in res["errors"]), res["errors"])

            # 2. Missing Apache-2.0 license copy / modification notice / third_party license -> fail.
            missing_ap2 = copy.deepcopy(_valid_redistribution_manifest())
            missing_ap2["apache_2_0_license_included"] = False
            missing_ap2["modified_files"][0]["modification_notice"] = ""
            missing_ap2["third_party_entries"][0]["license"] = ""
            redist_path.write_text(json.dumps(missing_ap2, indent=2), encoding="utf-8")
            res = v123.run_v123_check(root, redistribution_manifest_path=redist_path)
            self.assertFalse(res["v123_valid"])
            self.assertTrue(any("Apache-2.0 license copy missing" in e for e in res["errors"]), res["errors"])
            self.assertTrue(any("modification notice" in e for e in res["errors"]), res["errors"])
            self.assertTrue(any("third_party entry" in e for e in res["errors"]), res["errors"])

            # 3. Root LICENSE SHA-256 drift -> fail.
            root_drift = _make_fixture_repo(Path(tmpdir) / "lic_drift")
            (root_drift / "LICENSE").write_text("tampered license\n", encoding="utf-8")
            res = v123.run_v123_check(root_drift)
            self.assertFalse(res["v123_valid"])
            self.assertTrue(any("root LICENSE SHA-256 drifted" in e for e in res["errors"]), res["errors"])

    def test_v123c_negative_injections_return_nonzero(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            # 1. Inject paper metric / arXiv reference into eval threshold config -> fail.
            root = _make_fixture_repo(Path(tmpdir) / "paper_threshold")
            eval_dir = root / "eval"
            eval_dir.mkdir()
            (eval_dir / "thresholds.json").write_text(
                json.dumps({"target_gain": 0.05, "source": "arXiv:2610.14224v1 Table 1"}),
                encoding="utf-8",
            )
            res = v123.run_v123_check(root)
            self.assertFalse(res["v123_valid"])
            self.assertTrue(any("upstream_paper_arxiv" in e for e in res["errors"]), res["errors"])

            # 2. Inject README metric or demo output into related_evidence_refs -> fail.
            root2 = _make_fixture_repo(Path(tmpdir) / "readme_demo_ref")
            manifest_path = root2 / "reports/support-scope.json"
            data = json.loads(manifest_path.read_text(encoding="utf-8"))
            hs01 = next(x for x in data["traceability"]["hs_borrowings"] if x["id"] == "HS01")
            hs01["related_evidence_refs"].append("harness2/demo.py:run1")
            manifest_path.write_text(json.dumps(data, indent=2), encoding="utf-8")
            res = v123.run_v123_check(root2)
            self.assertFalse(res["v123_valid"])
            self.assertTrue(any("upstream_demo_script" in e for e in res["errors"]), res["errors"])

            # 3. Removing 授权外研究动作 label from ledger entry citing harness2/demo.py -> fail.
            root3 = _make_fixture_repo(Path(tmpdir) / "ledger_unmarked")
            ledger_path = root3 / "docs/implementation-ledger.md"
            text = ledger_path.read_text(encoding="utf-8").replace("授权外研究动作", "一般参考记录")
            ledger_path.write_text(text, encoding="utf-8")
            res = v123.run_v123_check(root3)
            self.assertFalse(res["v123_valid"])
            self.assertTrue(any("授权外研究动作" in e for e in res["errors"]), res["errors"])


if __name__ == "__main__":
    unittest.main()
