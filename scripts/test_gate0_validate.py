#!/usr/bin/env python3
"""Unit and CLI tests for eval/gate0/rsia-gate0-validate.py (rsia.gate0_registration.v1)."""

from __future__ import annotations

import copy
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest
from typing import Any

SCRIPT_DIR = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPT_DIR))

REPO_ROOT = SCRIPT_DIR.parent
VALIDATOR_PATH = REPO_ROOT / "eval" / "gate0" / "rsia-gate0-validate.py"
SCHEMA_PATH = (
    REPO_ROOT / "eval" / "gate0" / "schema" / "rsia.gate0_registration.v1.json"
)
TEMPLATE_PATH = (
    REPO_ROOT / "eval" / "gate0" / "schema" / "template.registration.json"
)


def _load_validator():
    spec = importlib.util.spec_from_file_location(
        "rsia_gate0_validate", VALIDATOR_PATH
    )
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


gv = _load_validator()

TEMPLATE_GRADER_PY = (
    '#!/usr/bin/env python3\n'
    '"""Deterministic Gate 0 template grader fixture."""\n'
    "\n\n"
    "def grade() -> int:\n"
    "    return 0\n"
)


def _git_env(*, timestamp: str = "1736899200 +0000") -> dict[str, str]:
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(
        GIT_CONFIG_NOSYSTEM="1",
        GIT_CONFIG_GLOBAL=os.devnull,
        GIT_CONFIG_SYSTEM=os.devnull,
        GIT_AUTHOR_NAME="Gate0 Fixture",
        GIT_AUTHOR_EMAIL="fixture@example.org",
        GIT_COMMITTER_NAME="Gate0 Fixture",
        GIT_COMMITTER_EMAIL="fixture@example.org",
        GIT_AUTHOR_DATE=timestamp,
        GIT_COMMITTER_DATE=timestamp,
    )
    return env


def _git(repo: Path, args: list[str], *, timestamp: str = "1736899200 +0000") -> str:
    res = subprocess.run(
        [
            "git",
            "-c",
            "core.hooksPath=" + os.devnull,
            "-c",
            "core.fsmonitor=false",
            *args,
        ],
        cwd=str(repo),
        env=_git_env(timestamp=timestamp),
        stdin=subprocess.DEVNULL,
        capture_output=True,
        check=False,
    )
    if res.returncode != 0:
        raise RuntimeError(
            f"git {' '.join(args)} failed ({res.returncode}): "
            f"{res.stderr.decode('utf-8', errors='replace')}"
        )
    return res.stdout.decode("utf-8", errors="replace").strip()


def _make_cluster(
    cluster_id: str,
    repo_url: str,
    base_commit: str,
    *,
    dedup_group: str | None = None,
    template_name: str = "template-v1",
) -> dict[str, Any]:
    return {
        "cluster_id": cluster_id,
        "repo_url": repo_url,
        "base_commit": base_commit,
        "parent_template": template_name,
        "source": "public_repo_fixture",
        "exposure_status": "public_pretraining_unverified",
        "content_sha256": hashlib.sha256(
            f"{cluster_id}:content".encode("utf-8")
        ).hexdigest(),
        "dedup_group": dedup_group or f"dg-{cluster_id}",
        "subtasks": [
            f"{cluster_id}-s1",
            f"{cluster_id}-s2",
            f"{cluster_id}-s3",
        ],
    }


def _build_template_pools() -> tuple[dict[str, Any], dict[str, Any]]:
    dev_repos = [
        ("https://example.org/dev-r1.git", "1" * 40),
        ("https://example.org/dev-r2.git", "2" * 40),
    ]
    holdout_repos = [
        ("https://example.org/holdout-r1.git", "3" * 40),
        ("https://example.org/holdout-r2.git", "4" * 40),
        ("https://example.org/holdout-r3.git", "5" * 40),
        ("https://example.org/holdout-r4.git", "6" * 40),
    ]
    dev_clusters = [
        _make_cluster(
            f"dev-r{ri}-c{ci:02d}",
            repo_url,
            base_commit,
            template_name="template-dev-v1",
        )
        for ri, (repo_url, base_commit) in enumerate(dev_repos, start=1)
        for ci in range(1, 14)
    ]
    holdout_clusters = [
        _make_cluster(
            f"holdout-r{ri}-c{ci:02d}",
            repo_url,
            base_commit,
            template_name="template-holdout-v1",
        )
        for ri, (repo_url, base_commit) in enumerate(holdout_repos, start=1)
        for ci in range(1, 21)
    ]
    dev_pool = {
        "schema": "rsia.cluster_pool.v1",
        "pool_id": "pool-dev-template-v1",
        "kind": "dev",
        "clusters": dev_clusters,
    }
    holdout_pool = {
        "schema": "rsia.cluster_pool.v1",
        "pool_id": "pool-holdout-template-v1",
        "kind": "holdout",
        "clusters": holdout_clusters,
    }
    return dev_pool, holdout_pool


def _build_template_budget_auth(exec_profile: dict[str, Any]) -> bytes:
    auth = {
        "schema": "rsia.budget_authorization.v1",
        "budget_line": "B-01",
        "registration_id": "g0-20270115-a",
        "attempt": 1,
        "limit_usd_micros": 720000000,
        "parts": [
            {"part": "smoke", "limit_usd_micros": 15000000},
            {"part": "pilot", "limit_usd_micros": 120000000},
            {"part": "canary", "limit_usd_micros": 13440000},
            {"part": "main", "limit_usd_micros": 571560000},
        ],
        "exec_profile_sha256": gv.jcs_sha256(exec_profile),
        "price_snapshot_sha256": "2" * 64,
        "billing_scope": None,
        "authorized_at_utc": "2027-01-15T00:00:00Z",
        "approval_presence": "unenforced",
    }
    return (json.dumps(auth, indent=2) + "\n").encode("utf-8")


def _write_json(path: Path, data: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")


def _build_companion_fixture_repo(repo_dir: Path) -> dict[str, Any]:
    """Create a deterministic Git fixture repo matching eval/gate0/schema/template.registration.json."""
    template_doc = gv.loads_strict_json(TEMPLATE_PATH.read_bytes())
    _git(repo_dir, ["init", "-q"])

    # 1. Grader tree
    grader_file = repo_dir / "eval" / "grader" / "grade.py"
    grader_file.parent.mkdir(parents=True, exist_ok=True)
    grader_file.write_text(TEMPLATE_GRADER_PY, encoding="utf-8")

    # 2. Disjoint dev and holdout cluster pools
    dev_pool, holdout_pool = _build_template_pools()
    _write_json(repo_dir / "eval" / "pools" / "pool-dev-template-v1.json", dev_pool)
    _write_json(
        repo_dir / "eval" / "pools" / "pool-holdout-template-v1.json", holdout_pool
    )

    # 3. Budget authorization file matching template budget_authorization_sha256
    reg_id = template_doc["registration_id"]
    auth_path = (
        repo_dir / "eval" / "gate0" / reg_id / f"budget-auth-gate0-{reg_id}.json"
    )
    auth_path.parent.mkdir(parents=True, exist_ok=True)
    auth_path.write_bytes(_build_template_budget_auth(template_doc["exec_profile"]))

    _git(repo_dir, ["add", "."])
    _git(repo_dir, ["commit", "-q", "-m", "fixture baseline"])
    return template_doc


def _run_cli(
    reg_path: Path, repo_root: Path, commit: str = "HEAD"
) -> tuple[int, dict[str, Any]]:
    res = subprocess.run(
        [
            sys.executable,
            str(VALIDATOR_PATH),
            str(reg_path),
            "--repo-root",
            str(repo_root),
            "--commit",
            commit,
        ],
        capture_output=True,
        text=True,
        check=False,
    )
    parsed = gv.loads_strict_json(res.stdout)
    return res.returncode, parsed


class Gate0ValidatorTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self._tmp.name) / "repo"
        self.repo.mkdir()
        self.template = _build_companion_fixture_repo(self.repo)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def _validate(
        self, doc: dict[str, Any], *, repo: Path | None = None, commit: str = "HEAD"
    ) -> dict[str, Any]:
        raw = (json.dumps(doc, indent=2) + "\n").encode("utf-8")
        return gv.validate_registration_bytes(
            raw, repo_root=repo or self.repo, commit=commit
        )

    def _assert_single_class_hit(
        self,
        expected_class: str,
        payload: dict[str, Any] | bytes,
        *,
        repo: Path | None = None,
        check_cli: bool = False,
    ) -> dict[str, Any]:
        target_repo = repo or self.repo
        raw = (
            payload
            if isinstance(payload, bytes)
            else (json.dumps(payload, indent=2) + "\n").encode("utf-8")
        )
        result = gv.validate_registration_bytes(raw, repo_root=target_repo)
        self.assertFalse(
            result["valid"],
            f"expected {expected_class} rejection, got valid=True",
        )
        self.assertEqual(
            result["rejected_classes"],
            [expected_class],
            f"expected sole class [{expected_class}], got {result['rejected_classes']}: {result['errors']}",
        )
        if check_cli:
            reg_file = Path(self._tmp.name) / f"defect_{expected_class}.json"
            reg_file.write_bytes(raw)
            rc, cli_res = _run_cli(reg_file, target_repo)
            self.assertNotEqual(rc, 0)
            self.assertFalse(cli_res["valid"])
            self.assertEqual(cli_res["rejected_classes"], [expected_class])
        return result

    def _make_loopback_doc(
        self, *, host: str = "127.0.0.1", port: int = 8080, omit_ps: bool = False
    ) -> dict[str, Any]:
        doc = copy.deepcopy(self.template)
        ep = doc["exec_profile"]
        ep["endpoint_class"] = "loopback"
        ep["credential_kind"] = "local_loopback"
        netloc = f"[{host}]:{port}" if ":" in host else f"{host}:{port}"
        ep["endpoint"] = f"http://{netloc}/v1/messages"
        ep["loopback"] = {
            "weights_digest": "a" * 64,
            "runtime_digest": "b" * 64,
            "shadow_input_micros_per_mtok": 1000000,
            "shadow_output_micros_per_mtok": 5000000,
        }
        doc["cost_metric"] = (
            {"kind": "shadow_usd"}
            if omit_ps
            else {"kind": "shadow_usd", "price_snapshot": None}
        )
        doc["network_allowlist"] = [host]
        return doc

    def test_template_registration_placeholder_free_and_passes_directly(self) -> None:
        raw_text = TEMPLATE_PATH.read_text(encoding="utf-8")
        self.assertNotRegex(raw_text, r"<[^>]+>")
        self.assertNotIn("TODO", raw_text)
        self.assertNotIn("TBD", raw_text)

        api_result = gv.validate_registration_file(
            TEMPLATE_PATH, repo_root=self.repo
        )
        self.assertTrue(api_result["valid"], api_result["errors"])
        self.assertEqual(api_result["rejected_classes"], [])
        self.assertEqual(api_result["errors"], [])
        self.assertEqual(
            api_result["exec_profile_sha256"],
            gv.jcs_sha256(self.template["exec_profile"]),
        )
        self.assertEqual(
            api_result["registration_sha256"], gv.jcs_sha256(self.template)
        )

        rc, cli_res = _run_cli(TEMPLATE_PATH, self.repo)
        self.assertEqual(rc, 0)
        self.assertTrue(cli_res["valid"])
        self.assertEqual(cli_res["rejected_classes"], [])
        self.assertEqual(
            cli_res["exec_profile_sha256"], api_result["exec_profile_sha256"]
        )
        self.assertEqual(
            cli_res["registration_sha256"], api_result["registration_sha256"]
        )

    def test_schema_file_matches_top_level_contract(self) -> None:
        schema = gv.loads_strict_json(SCHEMA_PATH.read_bytes())
        self.assertEqual(set(schema["required"]), set(gv.TOP_LEVEL_KEYS))
        self.assertFalse(schema["additionalProperties"])
        self.assertEqual(
            schema["properties"]["schema"]["const"], "rsia.gate0_registration.v1"
        )

    def test_cloud_usd_and_explicit_sampling_and_dual_same_vendor_terms_pass(
        self,
    ) -> None:
        doc = copy.deepcopy(self.template)
        doc["exec_profile"]["endpoint_class"] = "cloud"
        doc["exec_profile"]["credential_kind"] = "cloud_provider"
        doc["exec_profile"]["effort"] = "high"
        doc["exec_profile"]["sampling"] = {
            "mode": "explicit",
            "params": {"temperature": 0, "top_p": 1.0},
        }
        doc["terms_snapshot"] = [
            {
                "vendor": "same-vendor-example",
                "url": "https://vendor.example.com/model-terms",
                "retrieved_at_utc": "2027-01-15T00:00:00Z",
                "sha256": "3" * 64,
                "source_grade": "first_hand",
            },
            {
                "vendor": "same-vendor-example",
                "url": "https://vendor.example.com/harness-terms",
                "retrieved_at_utc": "2027-01-15T00:00:00Z",
                "sha256": "4" * 64,
                "source_grade": "first_hand",
            },
        ]
        doc["attempt_index"] = 3
        doc["exploratory"] = True
        doc["deletion_due_days"] = 3
        res = self._validate(doc)
        self.assertTrue(res["valid"], res["errors"])

    def test_loopback_shadow_usd_ipv4_and_ipv6_pass(self) -> None:
        for host, port, omit_ps in (
            ("127.0.0.1", 8080, False),
            ("::1", 11434, True),
        ):
            with self.subTest(host=host, omit_ps=omit_ps):
                doc = self._make_loopback_doc(
                    host=host, port=port, omit_ps=omit_ps
                )
                res = self._validate(doc)
                self.assertTrue(res["valid"], res["errors"])

    def test_exposure_set_union_across_exposure_files_and_gate0_outcomes(self) -> None:
        # Add eval/exposure/*.json, reports/gate0/*/outcomes.json, outcomes.jsonl,
        # plus non-outcome files that must be ignored.
        _write_json(
            self.repo / "eval" / "exposure" / "a2-l1-20270201-a.json",
            [
                {
                    "cluster_id": "exp-c01",
                    "registration_id": "a2-l1-20270201-a",
                    "level": "l1",
                    "arm": "A",
                    "candidate_id": None,
                    "run_index": 1,
                    "arm_run_id": "0" * 32,
                    "recorded_at_utc": "2027-02-01T00:00:00Z",
                }
            ],
        )
        _write_json(
            self.repo / "reports" / "gate0" / "g0-20270101-a" / "outcomes.json",
            {"outcomes": [{"cluster_id": "exp-c02"}, {"cluster_id": "exp-c01"}]},
        )
        _write_json(
            self.repo / "reports" / "gate0" / "g0-20270103-a" / "outcomes.json",
            [{"cluster_id": "exp-c04"}],
        )
        jsonl_path = (
            self.repo / "reports" / "gate0" / "g0-20270102-a" / "outcomes.jsonl"
        )
        jsonl_path.parent.mkdir(parents=True, exist_ok=True)
        jsonl_path.write_text(
            '{"cluster_id": "exp-c03"}\n\n{"cluster_id": "exp-c02"}\n',
            encoding="utf-8",
        )
        _write_json(
            self.repo / "reports" / "gate0" / "g0-20270101-a" / "deletion-receipt.json",
            {"registration_id": "g0-20270101-a", "cluster_id": "must-be-ignored"},
        )
        _git(self.repo, ["add", "."])
        _git(self.repo, ["commit", "-q", "-m", "add exposure and outcomes"])

        doc = copy.deepcopy(self.template)
        # Old empty exposure digest must now fail solely with R-12
        self._assert_single_class_hit("R-12", doc)

        # Updating exposure_set_sha256 to the exact 4-element union digest must pass
        doc["sampler_commitment"]["exposure_set_sha256"] = gv.pool_digest(
            ["exp-c03", "exp-c01", "exp-c04", "exp-c02"]
        )
        res = self._validate(doc)
        self.assertTrue(res["valid"], res["errors"])

    def test_all_17_rejection_classes_strictly_single_class_hit(self) -> None:
        """Every class R-1..R-17 has a dedicated defect fixture hitting ONLY [R-k] via API and CLI."""
        # R-1: duplicate key in raw JSON
        r1_raw = b'{"schema": "rsia.gate0_registration.v1", "schema": "rsia.gate0_registration.v1"}'
        self._assert_single_class_hit("R-1", r1_raw, check_cli=True)

        # R-2: profile != quality_gain
        r2 = copy.deepcopy(self.template)
        r2["profile"] = "noninferior_savings"
        self._assert_single_class_hit("R-2", r2, check_cli=True)

        # R-3: exec_profile basic format (harness.version_exact == "latest")
        r3 = copy.deepcopy(self.template)
        r3["exec_profile"]["harness"]["version_exact"] = "latest"
        self._assert_single_class_hit("R-3", r3, check_cli=True)

        # R-4: credential_kind disallowed / mismatched
        r4 = copy.deepcopy(self.template)
        r4["exec_profile"]["credential_kind"] = "oauth_session"
        self._assert_single_class_hit("R-4", r4, check_cli=True)

        # R-5: terms_snapshot source_grade != first_hand
        r5 = copy.deepcopy(self.template)
        r5["terms_snapshot"][1]["source_grade"] = "second_hand"
        self._assert_single_class_hit("R-5", r5, check_cli=True)

        # R-6: restricted host_class (codex), keeping decision_config matched so R-8 does not trigger
        r6 = copy.deepcopy(self.template)
        r6["exec_profile"]["host_class"] = "codex"
        r6["decision_config"]["host_class"] = "codex"
        self._assert_single_class_hit("R-6", r6, check_cli=True)

        # R-7: non-loopback http:// endpoint (host still in allowlist)
        r7 = copy.deepcopy(self.template)
        r7["exec_profile"]["endpoint"] = "http://api.example.com/v1/messages"
        self._assert_single_class_hit("R-7", r7, check_cli=True)

        # R-8: decision_config != exec_profile
        r8 = copy.deepcopy(self.template)
        r8["decision_config"]["model_version_string"] = "other-model-2027"
        self._assert_single_class_hit("R-8", r8, check_cli=True)

        # R-9: attempt_index > max_attempts_M while exploratory == false
        r9 = copy.deepcopy(self.template)
        r9["attempt_index"] = 3
        r9["exploratory"] = False
        self._assert_single_class_hit("R-9", r9, check_cli=True)

        # R-10: usd with null price_snapshot
        r10 = copy.deepcopy(self.template)
        r10["cost_metric"] = {"kind": "usd", "price_snapshot": None}
        self._assert_single_class_hit("R-10", r10, check_cli=True)

        # R-11: n != 80
        r11 = copy.deepcopy(self.template)
        r11["n"] = 40
        self._assert_single_class_hit("R-11", r11, check_cli=True)

        # R-12: dev_pool_sha256 mismatch
        r12 = copy.deepcopy(self.template)
        r12["sampler_commitment"]["dev_pool_sha256"] = "0" * 64
        self._assert_single_class_hit("R-12", r12, check_cli=True)

        # R-13: pilot_caps exceeds initial cap
        r13 = copy.deepcopy(self.template)
        r13["pilot_caps"]["spend_usd_micros"] = 120_000_001
        self._assert_single_class_hit("R-13", r13, check_cli=True)

        # R-14: budget_authorization_sha256 mismatch
        r14 = copy.deepcopy(self.template)
        r14["budget_authorization_sha256"] = "f" * 64
        self._assert_single_class_hit("R-14", r14, check_cli=True)

        # R-15: wildcard in network_allowlist (keeping endpoint host present)
        r15 = copy.deepcopy(self.template)
        r15["network_allowlist"] = ["api.example.com", "*.example.com"]
        self._assert_single_class_hit("R-15", r15, check_cli=True)

        # R-16: arms != ["no_mem_matched", "mem_min"]
        r16 = copy.deepcopy(self.template)
        r16["arms"] = ["mem_min", "no_mem_matched"]
        self._assert_single_class_hit("R-16", r16, check_cli=True)

        # R-17: grader.tree_sha mismatch
        r17 = copy.deepcopy(self.template)
        r17["grader"]["tree_sha"] = "0" * 40
        self._assert_single_class_hit("R-17", r17, check_cli=True)

    def test_r1_additional_structural_and_type_defects(self) -> None:
        # Invalid JSON syntax
        self._assert_single_class_hit("R-1", b"{not json")
        # NaN / Infinity
        nan_doc = json.dumps(self.template).replace("32000", "NaN").encode("utf-8")
        self._assert_single_class_hit("R-1", nan_doc)
        inf_doc = json.dumps(self.template).replace("32000", "Infinity").encode("utf-8")
        self._assert_single_class_hit("R-1", inf_doc)

        # Unknown key
        doc = copy.deepcopy(self.template)
        doc["unexpected_key"] = 1
        self._assert_single_class_hit("R-1", doc)

        # Missing required key
        doc = copy.deepcopy(self.template)
        del doc["arms"]
        self._assert_single_class_hit("R-1", doc)

        # bool passed for int
        for field in ("n", "deletion_due_days", "attempt_index"):
            doc = copy.deepcopy(self.template)
            doc[field] = True
            self._assert_single_class_hit("R-1", doc)

        doc = copy.deepcopy(self.template)
        doc["exec_profile"]["max_output_tokens"] = True
        self._assert_single_class_hit("R-1", doc)

        doc = copy.deepcopy(self.template)
        doc["grader"]["timeout_secs"] = False
        self._assert_single_class_hit("R-1", doc)

        # float passed for int
        doc = copy.deepcopy(self.template)
        doc["n"] = 80.0
        self._assert_single_class_hit("R-1", doc)

        # Non-object/non-null loopback
        doc = copy.deepcopy(self.template)
        doc["exec_profile"]["loopback"] = "invalid"
        self._assert_single_class_hit("R-1", doc)

        # Wrong schema / bad registration_id / bad algorithm / bad canary / bad eval_root / bad pilot_caps <= 0
        mutations: list[tuple[str, Any]] = [
            ("schema", "rsia.gate0_registration.v2"),
            ("registration_id", "../escape"),
            ("registration_id", "g0-bad.lock"),
            ("credential_injection", "env_var"),
            ("eval_root", "relative/path"),
            ("eval_root", str(self.repo / "runs")),
            ("deletion_due_days", 0),
            ("deletion_due_days", 8),
            ("signflip_seed_sha256", "not-a-hex-digest"),
        ]
        for key, value in mutations:
            with self.subTest(key=key, value=value):
                doc = copy.deepcopy(self.template)
                doc[key] = value
                self._assert_single_class_hit("R-1", doc)

        doc = copy.deepcopy(self.template)
        doc["sampler_commitment"]["algorithm"] = "rsia.sampler.other.v1"
        self._assert_single_class_hit("R-1", doc)

        doc = copy.deepcopy(self.template)
        doc["canary"]["probes"] = 10
        self._assert_single_class_hit("R-1", doc)

        doc = copy.deepcopy(self.template)
        doc["pilot_caps"]["output_tokens"] = 0
        self._assert_single_class_hit("R-1", doc)

    def test_r3_exec_profile_format_defects(self) -> None:
        cases: list[tuple[str, Any]] = [
            ("range_caret", lambda ep: ep["harness"].__setitem__("version_exact", "^2.1.0")),
            ("range_tilde", lambda ep: ep["harness"].__setitem__("version_exact", "~2.1.12")),
            ("range_gte", lambda ep: ep["harness"].__setitem__("version_exact", ">=2.0.0")),
            ("wildcard_star", lambda ep: ep["harness"].__setitem__("version_exact", "2.1.*")),
            ("wildcard_x", lambda ep: ep["harness"].__setitem__("version_exact", "2.1.x")),
            ("empty_harness_name", lambda ep: ep["harness"].__setitem__("name", "  ")),
            ("bad_host_class_chars", lambda ep: ep.__setitem__("host_class", "Claude_Code")),
            ("empty_model", lambda ep: ep.__setitem__("model_version_string", "")),
            ("effort_over_32_bytes", lambda ep: ep.__setitem__("effort", "e" * 33)),
            (
                "vendor_default_with_params",
                lambda ep: ep.__setitem__(
                    "sampling", {"mode": "vendor_default", "params": {"temperature": 0}}
                ),
            ),
            (
                "explicit_empty_params",
                lambda ep: ep.__setitem__("sampling", {"mode": "explicit", "params": {}}),
            ),
            (
                "explicit_missing_params",
                lambda ep: ep.__setitem__("sampling", {"mode": "explicit"}),
            ),
            (
                "unknown_sampling_mode",
                lambda ep: ep.__setitem__("sampling", {"mode": "auto"}),
            ),
            ("bad_toolset_digest", lambda ep: ep.__setitem__("toolset_digest", "A" * 64)),
            ("empty_context_mgmt", lambda ep: ep.__setitem__("context_management", "")),
            ("zero_max_output_tokens", lambda ep: ep.__setitem__("max_output_tokens", 0)),
        ]
        for name, mutate in cases:
            with self.subTest(case=name):
                doc = copy.deepcopy(self.template)
                mutate(doc["exec_profile"])
                self._assert_single_class_hit("R-3", doc)

    def test_r4_r5_r6_r7_r8_edge_cases(self) -> None:
        # R-4: mismatched allowed credential_kind
        doc = copy.deepcopy(self.template)
        doc["exec_profile"]["credential_kind"] = "cloud_provider"
        self._assert_single_class_hit("R-4", doc)

        # R-5: fewer than 2 entries, duplicate (vendor, url), bad calendar date
        doc = copy.deepcopy(self.template)
        doc["terms_snapshot"] = doc["terms_snapshot"][:1]
        self._assert_single_class_hit("R-5", doc)

        doc = copy.deepcopy(self.template)
        doc["terms_snapshot"][1] = copy.deepcopy(doc["terms_snapshot"][0])
        self._assert_single_class_hit("R-5", doc)

        doc = copy.deepcopy(self.template)
        doc["terms_snapshot"][0]["retrieved_at_utc"] = "2027-02-30T00:00:00Z"
        self._assert_single_class_hit("R-5", doc)

        # R-6: antigravity
        doc = copy.deepcopy(self.template)
        doc["exec_profile"]["host_class"] = "antigravity"
        doc["decision_config"]["host_class"] = "antigravity"
        self._assert_single_class_hit("R-6", doc)

        # R-7: non-null loopback on api
        doc = copy.deepcopy(self.template)
        doc["exec_profile"]["loopback"] = {
            "weights_digest": "a" * 64,
            "runtime_digest": "b" * 64,
            "shadow_input_micros_per_mtok": 1000,
            "shadow_output_micros_per_mtok": 2000,
        }
        self._assert_single_class_hit("R-7", doc)

        # R-7: loopback=null when endpoint_class=='loopback'
        doc = self._make_loopback_doc()
        doc["exec_profile"]["loopback"] = None
        self._assert_single_class_hit("R-7", doc)

        # R-7: incomplete loopback object when endpoint_class=='loopback'
        doc = self._make_loopback_doc()
        del doc["exec_profile"]["loopback"]["runtime_digest"]
        self._assert_single_class_hit("R-7", doc)

        # R-7: loopback endpoint missing port
        doc = self._make_loopback_doc()
        doc["exec_profile"]["endpoint"] = "http://127.0.0.1/v1/messages"
        self._assert_single_class_hit("R-7", doc)

        # R-7: endpoint host not in network_allowlist
        doc = copy.deepcopy(self.template)
        doc["network_allowlist"] = ["registry.npmjs.org"]
        self._assert_single_class_hit("R-7", doc)

        # R-7: loopback ::1 endpoint not in ["127.0.0.1"] allowlist
        doc = self._make_loopback_doc(host="::1")
        doc["network_allowlist"] = ["127.0.0.1"]
        self._assert_single_class_hit("R-7", doc)

        # R-8: host_class mismatch
        doc = copy.deepcopy(self.template)
        doc["decision_config"]["host_class"] = "other-host"
        self._assert_single_class_hit("R-8", doc)

    def test_r9_earliest_pilot_tag_consistency_and_bounds(self) -> None:
        # Invalid max_attempts_M = 4
        doc = copy.deepcopy(self.template)
        doc["max_attempts_M"] = 4
        self._assert_single_class_hit("R-9", doc)

        # attempt_index = 0
        doc = copy.deepcopy(self.template)
        doc["attempt_index"] = 0
        self._assert_single_class_hit("R-9", doc)

        # Create two annotated pilot tags with distinct tagger timestamps:
        # earliest (t=1700000100) has max_attempts_M=3; later (t=1700000200) has max_attempts_M=2.
        reg1 = copy.deepcopy(self.template)
        reg1["registration_id"] = "g0-20270101-a"
        reg1["max_attempts_M"] = 3
        _write_json(
            self.repo / "eval" / "gate0" / "g0-20270101-a" / "registration.json",
            reg1,
        )
        _git(self.repo, ["add", "."], timestamp="1700000100 +0000")
        _git(
            self.repo,
            ["commit", "-q", "-m", "earliest pilot reg"],
            timestamp="1700000100 +0000",
        )
        _git(
            self.repo,
            [
                "tag",
                "-a",
                "eval-config-gate0-g0-20270101-a-pilot",
                "-m",
                "pilot 1",
            ],
            timestamp="1700000100 +0000",
        )

        reg2 = copy.deepcopy(self.template)
        reg2["registration_id"] = "g0-20270102-a"
        reg2["max_attempts_M"] = 2
        _write_json(
            self.repo / "eval" / "gate0" / "g0-20270102-a" / "registration.json",
            reg2,
        )
        _git(self.repo, ["add", "."], timestamp="1700000200 +0000")
        _git(
            self.repo,
            ["commit", "-q", "-m", "later pilot reg"],
            timestamp="1700000200 +0000",
        )
        _git(
            self.repo,
            [
                "tag",
                "-a",
                "eval-config-gate0-g0-20270102-a-pilot",
                "-m",
                "pilot 2",
            ],
            timestamp="1700000200 +0000",
        )

        # Template declares max_attempts_M=2 != earliest pilot tag's 3 -> solely R-9
        self._assert_single_class_hit("R-9", self.template)

        # Matching earliest pilot tag's M=3 passes
        aligned = copy.deepcopy(self.template)
        aligned["max_attempts_M"] = 3
        res = self._validate(aligned)
        self.assertTrue(res["valid"], res["errors"])

    def test_r10_cost_metric_edge_cases(self) -> None:
        # Unknown kind
        doc = copy.deepcopy(self.template)
        doc["cost_metric"] = {"kind": "eur", "price_snapshot": None}
        self._assert_single_class_hit("R-10", doc)

        # usd with omitted price_snapshot
        doc = copy.deepcopy(self.template)
        doc["cost_metric"] = {"kind": "usd"}
        self._assert_single_class_hit("R-10", doc)

        # Non-positive unit prices
        for key in ("input_micros_per_mtok", "output_micros_per_mtok"):
            doc = copy.deepcopy(self.template)
            doc["cost_metric"]["price_snapshot"][key] = 0
            self._assert_single_class_hit("R-10", doc)

        doc = copy.deepcopy(self.template)
        doc["cost_metric"]["price_snapshot"]["other_categories"][0][
            "micros_per_mtok"
        ] = 0
        self._assert_single_class_hit("R-10", doc)

        # shadow_usd on non-loopback endpoint
        doc = copy.deepcopy(self.template)
        doc["cost_metric"] = {"kind": "shadow_usd", "price_snapshot": None}
        self._assert_single_class_hit("R-10", doc)

        # shadow_usd with non-null price_snapshot on loopback endpoint
        doc = self._make_loopback_doc()
        doc["cost_metric"] = {
            "kind": "shadow_usd",
            "price_snapshot": copy.deepcopy(
                self.template["cost_metric"]["price_snapshot"]
            ),
        }
        self._assert_single_class_hit("R-10", doc)

    def test_r11_and_r12_repository_and_pool_edge_cases(self) -> None:
        # R-11 scalar counts
        for field, bad_val in (
            ("k_main", 2),
            ("k_pilot", 1),
            ("pilot_clusters", 20),
        ):
            doc = copy.deepcopy(self.template)
            doc[field] = bad_val
            self._assert_single_class_hit("R-11", doc)

        # R-11: fewer than 2 dev_repositories (with matching 1-repo dev pool so ONLY R-11 fires)
        one_dev_pool = {
            "schema": "rsia.cluster_pool.v1",
            "pool_id": "pool-dev-one-v1",
            "kind": "dev",
            "clusters": [
                _make_cluster("dev-one-c01", "https://example.org/dev-r1.git", "1" * 40)
            ],
        }
        _write_json(self.repo / "eval" / "pools" / "pool-dev-one-v1.json", one_dev_pool)
        _git(self.repo, ["add", "."])
        _git(self.repo, ["commit", "-q", "-m", "add 1-repo dev pool"])

        doc = copy.deepcopy(self.template)
        doc["dev_repositories"] = [doc["dev_repositories"][0]]
        doc["sampler_commitment"]["dev_pool_sha256"] = gv.pool_digest(["dev-one-c01"])
        self._assert_single_class_hit("R-11", doc)

        # R-11: duplicate dev_repositories with matching 1-repo pool -> ONLY R-11
        doc_dup = copy.deepcopy(doc)
        doc_dup["dev_repositories"] = [
            self.template["dev_repositories"][0],
            self.template["dev_repositories"][0],
        ]
        self._assert_single_class_hit("R-11", doc_dup)

        # R-11: 3 holdout_repositories with matching 3-repo holdout pool -> ONLY R-11
        three_holdout = {
            "schema": "rsia.cluster_pool.v1",
            "pool_id": "pool-holdout-three-v1",
            "kind": "holdout",
            "clusters": [
                _make_cluster(
                    f"h3-r{i}-c01",
                    f"https://example.org/holdout-r{i}.git",
                    str(i + 2) * 40,
                )
                for i in (1, 2, 3)
            ],
        }
        _write_json(
            self.repo / "eval" / "pools" / "pool-holdout-three-v1.json",
            three_holdout,
        )
        _git(self.repo, ["add", "."])
        _git(self.repo, ["commit", "-q", "-m", "add 3-repo holdout pool"])

        doc_h3 = copy.deepcopy(self.template)
        doc_h3["holdout_repositories"] = doc_h3["holdout_repositories"][:3]
        doc_h3["sampler_commitment"]["holdout_pool_sha256"] = gv.pool_digest(
            ["h3-r1-c01", "h3-r2-c01", "h3-r3-c01"]
        )
        self._assert_single_class_hit("R-11", doc_h3)

        # R-11: dev/holdout repo intersection triggers R-11
        doc_overlap = copy.deepcopy(self.template)
        doc_overlap["dev_repositories"][1] = copy.deepcopy(
            doc_overlap["holdout_repositories"][0]
        )
        res_overlap = self._validate(doc_overlap)
        self.assertIn("R-11", res_overlap["rejected_classes"])

        # R-12: dev & holdout pools sharing a cluster_id -> ONLY R-12
        cid_overlap_dev = {
            "schema": "rsia.cluster_pool.v1",
            "pool_id": "pool-dev-cid-overlap",
            "kind": "dev",
            "clusters": [
                _make_cluster(
                    "holdout-r1-c01",
                    "https://example.org/dev-r1.git",
                    "1" * 40,
                    dedup_group="dg-unique-dev-1",
                ),
                _make_cluster(
                    "dev-r2-unique",
                    "https://example.org/dev-r2.git",
                    "2" * 40,
                    dedup_group="dg-unique-dev-2",
                ),
            ],
        }
        _write_json(
            self.repo / "eval" / "pools" / "pool-dev-cid-overlap.json",
            cid_overlap_dev,
        )
        # R-12: dev & holdout pools sharing a dedup_group -> ONLY R-12
        dg_overlap_dev = {
            "schema": "rsia.cluster_pool.v1",
            "pool_id": "pool-dev-dg-overlap",
            "kind": "dev",
            "clusters": [
                _make_cluster(
                    "dev-r1-dg-hit",
                    "https://example.org/dev-r1.git",
                    "1" * 40,
                    dedup_group="dg-holdout-r1-c01",
                ),
                _make_cluster(
                    "dev-r2-dg-clean",
                    "https://example.org/dev-r2.git",
                    "2" * 40,
                    dedup_group="dg-unique-dev-3",
                ),
            ],
        }
        _write_json(
            self.repo / "eval" / "pools" / "pool-dev-dg-overlap.json",
            dg_overlap_dev,
        )
        # R-12: dev pool with wrong repo_url -> ONLY R-12
        wrong_repo_dev = {
            "schema": "rsia.cluster_pool.v1",
            "pool_id": "pool-dev-wrong-repo",
            "kind": "dev",
            "clusters": [
                _make_cluster(
                    "dev-wrong-c01",
                    "https://example.org/dev-r1.git",
                    "1" * 40,
                ),
                _make_cluster(
                    "dev-wrong-c02",
                    "https://example.org/dev-unknown.git",
                    "9" * 40,
                ),
            ],
        }
        _write_json(
            self.repo / "eval" / "pools" / "pool-dev-wrong-repo.json",
            wrong_repo_dev,
        )
        _git(self.repo, ["add", "."])
        _git(self.repo, ["commit", "-q", "-m", "add R-12 overlap pools"])

        for cids in (
            ["holdout-r1-c01", "dev-r2-unique"],
            ["dev-r1-dg-hit", "dev-r2-dg-clean"],
            ["dev-wrong-c01", "dev-wrong-c02"],
        ):
            doc_r12 = copy.deepcopy(self.template)
            doc_r12["sampler_commitment"]["dev_pool_sha256"] = gv.pool_digest(cids)
            self._assert_single_class_hit("R-12", doc_r12)

    def test_r13_r14_r15_r16_r17_edge_cases(self) -> None:
        # R-13: input_tokens and output_tokens exceeding caps
        for key, bad_val in (("input_tokens", 400_001), ("output_tokens", 80_001)):
            doc = copy.deepcopy(self.template)
            doc["pilot_caps"][key] = bad_val
            self._assert_single_class_hit("R-13", doc)

        # R-14: missing budget authorization file (distinct registration_id)
        doc = copy.deepcopy(self.template)
        doc["registration_id"] = "g0-20270116-missing"
        self._assert_single_class_hit("R-14", doc)

        # R-14: symlinked budget authorization file rejected
        sym_reg = "g0-20270117-symlink"
        sym_dir = self.repo / "eval" / "gate0" / sym_reg
        sym_dir.mkdir(parents=True, exist_ok=True)
        os.symlink(
            "../g0-20270115-a/budget-auth-gate0-g0-20270115-a.json",
            sym_dir / f"budget-auth-gate0-{sym_reg}.json",
        )
        # R-17: symlinked grader directory rejected
        os.symlink("grader", self.repo / "eval" / "grader-link")
        _git(self.repo, ["add", "."])
        _git(self.repo, ["commit", "-q", "-m", "add symlink fixtures"])

        doc_sym_auth = copy.deepcopy(self.template)
        doc_sym_auth["registration_id"] = sym_reg
        self._assert_single_class_hit("R-14", doc_sym_auth)

        # R-15: empty allowlist, loopback IP on non-loopback, non-loopback IP on loopback, bracketed IPv6, CIDR
        doc_empty_al = copy.deepcopy(self.template)
        doc_empty_al["network_allowlist"] = []
        self._assert_single_class_hit("R-15", doc_empty_al)

        for bad_ip in ("127.0.0.1", "::1", "10.0.0.1", "192.0.2.1"):
            doc = copy.deepcopy(self.template)
            doc["network_allowlist"] = ["api.example.com", bad_ip]
            self._assert_single_class_hit("R-15", doc)

        for bad_loop_entry in ("10.0.0.1", "127.0.0.2", "[::1]", "127.0.0.1/32", "0:0:0:0:0:0:0:1"):
            doc = self._make_loopback_doc(host="127.0.0.1")
            doc["network_allowlist"] = ["127.0.0.1", bad_loop_entry]
            self._assert_single_class_hit("R-15", doc)

        # R-16: wrong arm names/length
        for bad_arms in (["no_mem_matched"], ["A", "B0"]):
            doc = copy.deepcopy(self.template)
            doc["arms"] = bad_arms
            self._assert_single_class_hit("R-16", doc)

        # R-17: timeout out of range, missing dir, traversal dir, symlinked dir
        for bad_timeout in (0, 3601):
            doc = copy.deepcopy(self.template)
            doc["grader"]["timeout_secs"] = bad_timeout
            self._assert_single_class_hit("R-17", doc)

        for bad_dir in ("eval/missing", "../eval/grader", "/eval/grader", "eval/grader-link"):
            doc = copy.deepcopy(self.template)
            doc["grader"]["dir"] = bad_dir
            self._assert_single_class_hit("R-17", doc)

    def test_three_layer_priority_and_layer3_aggregation(self) -> None:
        # Layer 1 (R-1) short-circuits Layer 2 (R-3) and Layer 3 (R-2, R-16)
        doc_l1 = copy.deepcopy(self.template)
        doc_l1["extra_unknown"] = True
        doc_l1["exec_profile"]["max_output_tokens"] = 0
        doc_l1["profile"] = "noninferior_savings"
        doc_l1["arms"] = ["wrong"]
        self._assert_single_class_hit("R-1", doc_l1)

        # Layer 2 (R-3) short-circuits Layer 3 (R-2, R-16)
        doc_l2 = copy.deepcopy(self.template)
        doc_l2["exec_profile"]["harness"]["version_exact"] = "latest"
        doc_l2["profile"] = "noninferior_savings"
        doc_l2["arms"] = ["wrong"]
        self._assert_single_class_hit("R-3", doc_l2)

        # Layer 3 reports ALL triggered classes in canonical numeric order
        doc_l3 = copy.deepcopy(self.template)
        doc_l3["profile"] = "noninferior_savings"
        doc_l3["pilot_caps"]["output_tokens"] = 80_001
        doc_l3["arms"] = ["mem_min", "no_mem_matched"]
        res = self._validate(doc_l3)
        self.assertFalse(res["valid"])
        self.assertEqual(res["rejected_classes"], ["R-2", "R-13", "R-16"])

    def test_jcs_and_pool_digest_determinism(self) -> None:
        # RFC 8785 §3.2.2.3 float normalization
        self.assertEqual(gv.jcs_dumps(-0.0), "0")
        self.assertEqual(gv.jcs_dumps(1.0), "1")
        self.assertEqual(gv.jcs_dumps(1e20), "100000000000000000000")
        self.assertEqual(gv.jcs_dumps(1e21), "1e+21")
        self.assertEqual(gv.jcs_dumps(1e-6), "0.000001")
        self.assertEqual(gv.jcs_dumps(1e-7), "1e-7")

        # RFC 8785 §3.2.3 UTF-16-BE key ordering: U+1F600 (0xD83D 0xDE00) < U+E000 (0xE000)
        obj_jcs = gv.jcs_dumps({"\ue000": 1, "\U0001f600": 2})
        self.assertEqual(obj_jcs, '{"\U0001f600":2,"\ue000":1}')

        # Pool digest sorts array by UTF-8 bytes: U+E000 (0xEE ...) < U+1F600 (0xF0 ...)
        expected_pool_sha = hashlib.sha256(
            '["\ue000","\U0001f600"]'.encode("utf-8")
        ).hexdigest()
        self.assertEqual(
            gv.pool_digest(["\U0001f600", "\ue000"]), expected_pool_sha
        )
        # Empty exposure set digest matches SHA-256(b"[]")
        self.assertEqual(
            gv.pool_digest([]),
            "4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945",
        )

    def test_missing_file_and_invalid_commit_fail_closed(self) -> None:
        missing = Path(self._tmp.name) / "does_not_exist.json"
        rc, cli_res = _run_cli(missing, self.repo)
        self.assertNotEqual(rc, 0)
        self.assertFalse(cli_res["valid"])
        self.assertEqual(cli_res["rejected_classes"], ["R-1"])

        rc_bad_commit, bad_res = _run_cli(
            TEMPLATE_PATH, self.repo, commit="nonexistent-ref-xyz"
        )
        self.assertNotEqual(rc_bad_commit, 0)
        self.assertFalse(bad_res["valid"])
        self.assertEqual(bad_res["rejected_classes"], ["R-12", "R-14", "R-17"])


if __name__ == "__main__":
    unittest.main()
