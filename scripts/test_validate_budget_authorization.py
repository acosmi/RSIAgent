"""Unit and adversarial tests for scripts/validate_budget_authorization.py."""
from __future__ import annotations

from contextlib import redirect_stderr, redirect_stdout
import copy
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))

import validate_budget_authorization as vba
from test_signer_registry import signer_entry, write_registry

REPO_ROOT = Path(__file__).resolve().parents[1]
HEX_A = "a" * 64
HEX_B = "b" * 64
DEFAULT_TS = "2027-06-01T00:00:00Z"


def make_valid_doc(line: str, /, **overrides) -> dict:
    """Build a valid rsia.budget_authorization.v1 document for any of the 12 monetary lines."""
    base_by_line = {
        "B-01": {
            "schema": vba.SCHEMA_VERSION,
            "budget_line": "B-01",
            "registration_id": "g0-20270115-a",
            "attempt": 1,
            "limit_usd_micros": 720_000_000,
            "parts": [
                {"part": "smoke", "limit_usd_micros": 15_000_000},
                {"part": "pilot", "limit_usd_micros": 120_000_000},
                {"part": "canary", "limit_usd_micros": 13_440_000},
                {"part": "main", "limit_usd_micros": 571_560_000},
            ],
            "exec_profile_sha256": HEX_A,
            "price_snapshot_sha256": HEX_B,
            "billing_scope": None,
            "authorized_at_utc": DEFAULT_TS,
            "approval_presence": "unenforced",
        },
        "B-02": {
            "schema": vba.SCHEMA_VERSION,
            "budget_line": "B-02",
            "registration_id": None,
            "attempt": None,
            "limit_usd_micros": 150_000_000,
            "parts": [
                {"part": "a0b", "limit_usd_micros": 100_000_000},
                {"part": "m2", "limit_usd_micros": 50_000_000},
            ],
            "exec_profile_sha256": HEX_A,
            "price_snapshot_sha256": HEX_B,
            "billing_scope": None,
            "authorized_at_utc": DEFAULT_TS,
            "approval_presence": "enforced",
        },
        "B-03": {
            "schema": vba.SCHEMA_VERSION,
            "budget_line": "B-03",
            "registration_id": None,
            "attempt": None,
            "limit_usd_micros": 100_000_000,
            "parts": [],
            "exec_profile_sha256": HEX_A,
            "price_snapshot_sha256": HEX_B,
            "billing_scope": None,
            "authorized_at_utc": DEFAULT_TS,
            "approval_presence": "unenforced",
        },
        "B-04": {
            "schema": vba.SCHEMA_VERSION,
            "budget_line": "B-04",
            "registration_id": None,
            "attempt": None,
            "limit_usd_micros": 100_000_000,
            "parts": [],
            "exec_profile_sha256": HEX_A,
            "price_snapshot_sha256": HEX_B,
            "billing_scope": None,
            "authorized_at_utc": DEFAULT_TS,
            "approval_presence": "unenforced",
        },
        "B-05": {
            "schema": vba.SCHEMA_VERSION,
            "budget_line": "B-05",
            "registration_id": None,
            "attempt": None,
            "limit_usd_micros": 120_000_000,
            "parts": [],
            "exec_profile_sha256": HEX_A,
            "price_snapshot_sha256": HEX_B,
            "billing_scope": None,
            "authorized_at_utc": DEFAULT_TS,
            "approval_presence": "enforced",
        },
        "B-06": {
            "schema": vba.SCHEMA_VERSION,
            "budget_line": "B-06",
            "registration_id": "a2-l1-20270520-a",
            "attempt": None,
            "limit_usd_micros": 200_000_000,
            "parts": [],
            "exec_profile_sha256": HEX_A,
            "price_snapshot_sha256": HEX_B,
            "billing_scope": None,
            "authorized_at_utc": DEFAULT_TS,
            "approval_presence": "unenforced",
        },
        "B-07": {
            "schema": vba.SCHEMA_VERSION,
            "budget_line": "B-07",
            "registration_id": "a2-l2-20270601-a",
            "attempt": None,
            "limit_usd_micros": 1_080_000_000,
            "parts": [
                {"part": "canary", "limit_usd_micros": 13_440_000},
                {"part": "arms", "limit_usd_micros": 1_066_560_000},
            ],
            "exec_profile_sha256": HEX_A,
            "price_snapshot_sha256": HEX_B,
            "billing_scope": None,
            "authorized_at_utc": DEFAULT_TS,
            "approval_presence": "unenforced",
        },
        "B-08": {
            "schema": vba.SCHEMA_VERSION,
            "budget_line": "B-08",
            "registration_id": "a3-l1-20270701-a",
            "attempt": None,
            "limit_usd_micros": 200_000_000,
            "parts": [],
            "exec_profile_sha256": HEX_A,
            "price_snapshot_sha256": HEX_B,
            "billing_scope": None,
            "authorized_at_utc": DEFAULT_TS,
            "approval_presence": "unenforced",
        },
        "B-09": {
            "schema": vba.SCHEMA_VERSION,
            "budget_line": "B-09",
            "registration_id": "a3-l2-20270715-a",
            "attempt": None,
            "limit_usd_micros": 1_080_000_000,
            "parts": [
                {"part": "canary", "limit_usd_micros": 13_440_000},
                {"part": "arms", "limit_usd_micros": 1_066_560_000},
            ],
            "exec_profile_sha256": HEX_A,
            "price_snapshot_sha256": HEX_B,
            "billing_scope": None,
            "authorized_at_utc": DEFAULT_TS,
            "approval_presence": "enforced",
        },
        "B-10": {
            "schema": vba.SCHEMA_VERSION,
            "budget_line": "B-10",
            "registration_id": None,
            "attempt": None,
            "limit_usd_micros": 300_000_000,
            "parts": [],
            "exec_profile_sha256": None,
            "price_snapshot_sha256": None,
            "billing_scope": "a3:engine-main_1.0",
            "authorized_at_utc": DEFAULT_TS,
            "approval_presence": "enforced",
        },
        "B-12": {
            "schema": vba.SCHEMA_VERSION,
            "budget_line": "B-12",
            "registration_id": "g0-20270201-b",
            "attempt": 2,
            "limit_usd_micros": 720_000_000,
            "parts": [
                {"part": "smoke", "limit_usd_micros": 15_000_000},
                {"part": "pilot", "limit_usd_micros": 120_000_000},
                {"part": "canary", "limit_usd_micros": 13_440_000},
                {"part": "main", "limit_usd_micros": 571_560_000},
            ],
            "exec_profile_sha256": HEX_A,
            "price_snapshot_sha256": HEX_B,
            "billing_scope": None,
            "authorized_at_utc": DEFAULT_TS,
            "approval_presence": "unenforced",
        },
        "B-13": {
            "schema": vba.SCHEMA_VERSION,
            "budget_line": "B-13",
            "registration_id": None,
            "attempt": None,
            "limit_usd_micros": 50_000_000,
            "parts": [],
            "exec_profile_sha256": None,
            "price_snapshot_sha256": None,
            "billing_scope": "a3:first-promotion_1.0",
            "authorized_at_utc": DEFAULT_TS,
            "approval_presence": "enforced",
        },
    }
    doc = copy.deepcopy(base_by_line[line])
    doc.update(overrides)
    return doc


def write_json(path: Path, obj: object) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(obj, indent=2) + "\n", encoding="utf-8")
    return path


def error_codes(errors: list[dict]) -> set[str]:
    return {item["code"] for item in errors}


class BudgetAuthorizationValidatorTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory(prefix="rsia-budget-auth-test-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve()

    def run_cli(self, *args: str) -> tuple[int, str, str]:
        stdout = io.StringIO()
        stderr = io.StringIO()
        with redirect_stdout(stdout), redirect_stderr(stderr):
            try:
                code = vba.main(list(args))
            except SystemExit as exc:
                code = exc.code if isinstance(exc.code, int) else 1
        return code, stdout.getvalue(), stderr.getvalue()

    # ------------------------------------------------------------------
    # Positive tests: all 12 monetary lines, tightening, permutations, series
    # ------------------------------------------------------------------
    def test_all_twelve_monetary_budget_lines_pass(self) -> None:
        expected_lines = {
            "B-01",
            "B-02",
            "B-03",
            "B-04",
            "B-05",
            "B-06",
            "B-07",
            "B-08",
            "B-09",
            "B-10",
            "B-12",
            "B-13",
        }
        self.assertEqual(set(vba.BUDGET_LINE_CAPS), expected_lines)
        self.assertNotIn("B-11", vba.BUDGET_LINE_CAPS)
        self.assertEqual(vba.PARTED_BUDGET_LINES, {"B-01", "B-02", "B-07", "B-09", "B-12"})
        self.assertEqual(
            vba.NON_PARTED_BUDGET_LINES,
            {"B-03", "B-04", "B-05", "B-06", "B-08", "B-10", "B-13"},
        )
        for line in sorted(expected_lines):
            with self.subTest(budget_line=line):
                doc = make_valid_doc(line)
                errs = vba.validate_authorization_document(doc)
                self.assertEqual(errs, [], f"{line} unexpectedly failed: {errs}")

    def test_tighter_budgets_and_permuted_part_order_pass(self) -> None:
        b01_tight = make_valid_doc(
            "B-01",
            limit_usd_micros=500_000_000,
            parts=[
                {"part": "main", "limit_usd_micros": 376_560_000},
                {"part": "canary", "limit_usd_micros": 13_440_000},
                {"part": "pilot", "limit_usd_micros": 100_000_000},
                {"part": "smoke", "limit_usd_micros": 10_000_000},
            ],
            authorized_at_utc="2028-02-29T23:59:59Z",
        )
        self.assertEqual(vba.validate_authorization_document(b01_tight), [])

        b02_tight = make_valid_doc(
            "B-02",
            limit_usd_micros=120_000_000,
            parts=[
                {"part": "m2", "limit_usd_micros": 40_000_000},
                {"part": "a0b", "limit_usd_micros": 80_000_000},
            ],
        )
        self.assertEqual(vba.validate_authorization_document(b02_tight), [])

        b07_reordered = make_valid_doc(
            "B-07",
            limit_usd_micros=900_000_000,
            parts=[
                {"part": "arms", "limit_usd_micros": 886_560_000},
                {"part": "canary", "limit_usd_micros": 13_440_000},
            ],
        )
        self.assertEqual(vba.validate_authorization_document(b07_reordered), [])

    def test_gate0_series_attempts_1_and_1_2_and_1_2_3_pass(self) -> None:
        a1 = make_valid_doc("B-01", registration_id="g0-a1", attempt=1)
        a2 = make_valid_doc("B-12", registration_id="g0-a2", attempt=2)
        a3 = make_valid_doc("B-12", registration_id="g0-a3", attempt=3)

        r1 = vba.validate_authorization_collection([a1], max_attempts_m=1)
        self.assertTrue(r1["valid"], r1)

        r2 = vba.validate_authorization_collection([a1, a2], max_attempts_m=2)
        self.assertTrue(r2["valid"], r2)

        r3 = vba.validate_authorization_collection([a1, a2, a3], max_attempts_m=3)
        self.assertTrue(r3["valid"], r3)

        # Full 12-line collection with 3 Gate 0 attempts (13 files total) passes.
        all_docs = [a1, a2, a3] + [
            make_valid_doc(line)
            for line in (
                "B-02",
                "B-03",
                "B-04",
                "B-05",
                "B-06",
                "B-07",
                "B-08",
                "B-09",
                "B-10",
                "B-13",
            )
        ]
        full = vba.validate_authorization_collection(all_docs, max_attempts_m=3)
        self.assertTrue(full["valid"], full)
        self.assertEqual(full["files_checked"], 13)

    def test_repository_scan_validates_all_committed_authorizations(self) -> None:
        code, stdout, stderr = self.run_cli("--repo-root", str(REPO_ROOT))
        self.assertEqual(code, 0, stderr or stdout)
        report = json.loads(stdout)
        self.assertEqual(report["schema_version"], vba.RESULT_SCHEMA_VERSION)
        self.assertTrue(report["valid"])
        self.assertTrue(report["paths_checked"])
        self.assertTrue(report["series_checked"])
        self.assertEqual(report["collection_errors"], [])

    def test_repo_root_discovers_all_canonical_files_and_ignores_non_auth_gate0_files(self) -> None:
        docs = [
            make_valid_doc("B-01", registration_id="g0-r1", attempt=1),
            make_valid_doc("B-12", registration_id="g0-r2", attempt=2),
            make_valid_doc("B-12", registration_id="g0-r3", attempt=3),
            make_valid_doc("B-02"),
            make_valid_doc("B-03"),
            make_valid_doc("B-04"),
            make_valid_doc("B-05"),
            make_valid_doc("B-06"),
            make_valid_doc("B-07"),
            make_valid_doc("B-08"),
            make_valid_doc("B-09"),
            make_valid_doc("B-10"),
            make_valid_doc("B-13"),
        ]
        for doc in docs:
            rel = vba.canonical_relative_path(doc["budget_line"], doc["registration_id"])
            write_json(self.root / rel, doc)

        # Non-budget-auth JSON files under eval/gate0/ must be ignored by discovery.
        write_json(self.root / "eval/gate0/schema/template.registration.json", {"ignored": True})
        write_json(self.root / "eval/gate0/g0-r1/registration.json", {"ignored": True})
        write_json(self.root / "eval/gate0/g0-r1/gate0-authorization.json", {"ignored": True})
        write_json(self.root / "eval/gate0/g0-r1/seeds.json", {"ignored": True})

        report = vba.validate_repo(self.root)
        self.assertTrue(report["valid"], report)
        self.assertEqual(report["files_checked"], 13)

    # ------------------------------------------------------------------
    # Counterexamples: JSON parsing, schema keys, budget_line, limit_usd_micros
    # ------------------------------------------------------------------
    def test_strict_json_rejects_duplicate_keys_nan_infinity_and_non_object(self) -> None:
        dup_path = self.root / "dup.json"
        dup_path.write_text(
            '{"schema": "rsia.budget_authorization.v1", "schema": "rsia.budget_authorization.v1"}',
            encoding="utf-8",
        )
        res = vba.validate_files([dup_path], check_series=False)
        self.assertFalse(res["valid"])
        self.assertIn("invalid_json", error_codes(res["files"][0]["errors"]))

        for bad_const in ("NaN", "Infinity", "-Infinity"):
            with self.subTest(constant=bad_const):
                path = self.root / f"const_{bad_const}.json"
                path.write_text(f'{{"limit_usd_micros": {bad_const}}}', encoding="utf-8")
                res = vba.validate_files([path], check_series=False)
                self.assertFalse(res["valid"])
                self.assertIn("invalid_json", error_codes(res["files"][0]["errors"]))

        arr_path = self.root / "arr.json"
        arr_path.write_text("[]", encoding="utf-8")
        res = vba.validate_files([arr_path], check_series=False)
        self.assertFalse(res["valid"])
        self.assertIn("top_level_not_object", error_codes(res["files"][0]["errors"]))

    def test_unknown_missing_and_invalid_schema_keys_rejected(self) -> None:
        unknown = make_valid_doc("B-03")
        unknown["extra_key"] = 1
        self.assertIn("unknown_keys", error_codes(vba.validate_authorization_document(unknown)))

        missing = make_valid_doc("B-03")
        del missing["approval_presence"]
        self.assertIn("missing_keys", error_codes(vba.validate_authorization_document(missing)))

        bad_schema = make_valid_doc("B-03", schema="rsia.budget_authorization.v2")
        self.assertIn("invalid_schema", error_codes(vba.validate_authorization_document(bad_schema)))

    def test_b11_and_unknown_budget_lines_rejected(self) -> None:
        b11 = make_valid_doc("B-03", budget_line="B-11")
        self.assertIn(
            "non_monetary_budget_line",
            error_codes(vba.validate_authorization_document(b11)),
        )

        for bad_line in ("B-00", "B-14", "b-01", "", None, 1):
            with self.subTest(budget_line=bad_line):
                doc = make_valid_doc("B-03", budget_line=bad_line)
                self.assertIn(
                    "unknown_budget_line",
                    error_codes(vba.validate_authorization_document(doc)),
                )

    def test_limit_usd_micros_bounds_and_types_rejected(self) -> None:
        for line, cap in vba.BUDGET_LINE_CAPS.items():
            with self.subTest(budget_line=line):
                over = make_valid_doc(line, limit_usd_micros=cap + 1)
                self.assertIn(
                    "limit_exceeds_line_cap",
                    error_codes(vba.validate_authorization_document(over)),
                )

        for non_pos in (0, -1, -100_000):
            with self.subTest(limit=non_pos):
                doc = make_valid_doc("B-03", limit_usd_micros=non_pos)
                self.assertIn(
                    "limit_non_positive",
                    error_codes(vba.validate_authorization_document(doc)),
                )

        for bad_type in (True, False, 100_000_000.0, "100000000", None):
            with self.subTest(limit=bad_type):
                doc = make_valid_doc("B-03", limit_usd_micros=bad_type)
                self.assertIn(
                    "invalid_limit_type",
                    error_codes(vba.validate_authorization_document(doc)),
                )

    # ------------------------------------------------------------------
    # Counterexamples: parted vs non-parted conservation & part caps
    # ------------------------------------------------------------------
    def test_parted_lines_reject_empty_short_mismatch_missing_extra_duplicate_and_bad_part_limits(
        self,
    ) -> None:
        for line in sorted(vba.PARTED_BUDGET_LINES):
            with self.subTest(case="empty_parts", line=line):
                doc = make_valid_doc(line, parts=[])
                codes = error_codes(vba.validate_authorization_document(doc))
                self.assertIn("parted_line_too_few_parts", codes)
                self.assertIn("missing_parts", codes)

        single_part = make_valid_doc(
            "B-07",
            parts=[{"part": "canary", "limit_usd_micros": 1_080_000_000}],
        )
        codes = error_codes(vba.validate_authorization_document(single_part))
        self.assertIn("parted_line_too_few_parts", codes)
        self.assertIn("missing_parts", codes)

        sum_mismatch = make_valid_doc(
            "B-07",
            parts=[
                {"part": "canary", "limit_usd_micros": 13_440_000},
                {"part": "arms", "limit_usd_micros": 1_066_559_999},
            ],
        )
        self.assertIn(
            "parts_sum_mismatch",
            error_codes(vba.validate_authorization_document(sum_mismatch)),
        )

        b01_missing = make_valid_doc(
            "B-01",
            parts=[
                {"part": "smoke", "limit_usd_micros": 15_000_000},
                {"part": "pilot", "limit_usd_micros": 120_000_000},
                {"part": "main", "limit_usd_micros": 585_000_000},
            ],
        )
        self.assertIn(
            "missing_parts",
            error_codes(vba.validate_authorization_document(b01_missing)),
        )

        extra_part = make_valid_doc(
            "B-02",
            parts=[
                {"part": "a0b", "limit_usd_micros": 90_000_000},
                {"part": "m2", "limit_usd_micros": 50_000_000},
                {"part": "bonus", "limit_usd_micros": 10_000_000},
            ],
        )
        self.assertIn(
            "unexpected_part",
            error_codes(vba.validate_authorization_document(extra_part)),
        )

        dup_part = make_valid_doc(
            "B-02",
            parts=[
                {"part": "a0b", "limit_usd_micros": 75_000_000},
                {"part": "a0b", "limit_usd_micros": 75_000_000},
            ],
        )
        dup_codes = error_codes(vba.validate_authorization_document(dup_part))
        self.assertIn("duplicate_part", dup_codes)
        self.assertIn("missing_parts", dup_codes)

        for bad_part_limit, expected_code in (
            (0, "part_limit_non_positive"),
            (-5, "part_limit_non_positive"),
            (True, "invalid_part_limit_type"),
            (False, "invalid_part_limit_type"),
            (10.5, "invalid_part_limit_type"),
            ("10", "invalid_part_limit_type"),
        ):
            with self.subTest(part_limit=bad_part_limit):
                doc = make_valid_doc(
                    "B-07",
                    parts=[
                        {"part": "canary", "limit_usd_micros": bad_part_limit},
                        {"part": "arms", "limit_usd_micros": 1_000_000},
                    ],
                )
                self.assertIn(
                    expected_code,
                    error_codes(vba.validate_authorization_document(doc)),
                )

        # Part item closed keys & type checks.
        unknown_part_key = make_valid_doc(
            "B-02",
            parts=[
                {"part": "a0b", "limit_usd_micros": 100_000_000, "extra": 1},
                {"part": "m2", "limit_usd_micros": 50_000_000},
            ],
        )
        self.assertIn(
            "invalid_part_entry",
            error_codes(vba.validate_authorization_document(unknown_part_key)),
        )

        # Part cap upper bounds on B-01, B-12, and B-02.
        b01_over_smoke = make_valid_doc(
            "B-01",
            parts=[
                {"part": "smoke", "limit_usd_micros": 15_000_001},
                {"part": "pilot", "limit_usd_micros": 120_000_000},
                {"part": "canary", "limit_usd_micros": 13_440_000},
                {"part": "main", "limit_usd_micros": 571_559_999},
            ],
        )
        self.assertIn(
            "part_limit_exceeds_cap",
            error_codes(vba.validate_authorization_document(b01_over_smoke)),
        )

        b12_over_pilot = make_valid_doc(
            "B-12",
            parts=[
                {"part": "smoke", "limit_usd_micros": 15_000_000},
                {"part": "pilot", "limit_usd_micros": 120_000_001},
                {"part": "canary", "limit_usd_micros": 13_440_000},
                {"part": "main", "limit_usd_micros": 571_559_999},
            ],
        )
        self.assertIn(
            "part_limit_exceeds_cap",
            error_codes(vba.validate_authorization_document(b12_over_pilot)),
        )

        b02_over_a0b = make_valid_doc(
            "B-02",
            parts=[
                {"part": "a0b", "limit_usd_micros": 100_000_001},
                {"part": "m2", "limit_usd_micros": 49_999_999},
            ],
        )
        self.assertIn(
            "part_limit_exceeds_cap",
            error_codes(vba.validate_authorization_document(b02_over_a0b)),
        )

        b02_over_m2 = make_valid_doc(
            "B-02",
            parts=[
                {"part": "a0b", "limit_usd_micros": 99_999_999},
                {"part": "m2", "limit_usd_micros": 50_000_001},
            ],
        )
        self.assertIn(
            "part_limit_exceeds_cap",
            error_codes(vba.validate_authorization_document(b02_over_m2)),
        )

    def test_non_parted_lines_reject_non_empty_parts_and_bad_parts_type(self) -> None:
        for line in sorted(vba.NON_PARTED_BUDGET_LINES):
            with self.subTest(line=line):
                doc = make_valid_doc(
                    line,
                    parts=[{"part": "all", "limit_usd_micros": vba.BUDGET_LINE_CAPS[line]}],
                )
                self.assertIn(
                    "non_parted_line_has_parts",
                    error_codes(vba.validate_authorization_document(doc)),
                )

        bad_parts_type = make_valid_doc("B-03", parts=None)
        self.assertIn(
            "invalid_parts_type",
            error_codes(vba.validate_authorization_document(bad_parts_type)),
        )

    # ------------------------------------------------------------------
    # Counterexamples: registration_id, attempt, hashes, billing_scope, timestamp, presence
    # ------------------------------------------------------------------
    def test_registration_id_rules_and_path_safety(self) -> None:
        for bad_reg in (
            None,
            "",
            "../escape",
            "a..b",
            "reg.",
            "reg.lock",
            "-leading",
            "bad/slash",
            "bad:colon",
            "bad space",
            "a" * 129,
            123,
        ):
            with self.subTest(bad_reg=bad_reg):
                doc = make_valid_doc("B-01", registration_id=bad_reg)
                self.assertIn(
                    "invalid_registration_id",
                    error_codes(vba.validate_authorization_document(doc)),
                )

        for line in ("B-02", "B-03", "B-04", "B-05", "B-10", "B-13"):
            with self.subTest(forbidden_reg_on=line):
                doc = make_valid_doc(line, registration_id="unexpected-reg")
                self.assertIn(
                    "invalid_registration_id",
                    error_codes(vba.validate_authorization_document(doc)),
                )

    def test_attempt_rules(self) -> None:
        for bad_b01 in (None, 0, 2, 3, True, False, "1"):
            with self.subTest(b01_attempt=bad_b01):
                doc = make_valid_doc("B-01", attempt=bad_b01)
                self.assertIn(
                    "invalid_attempt",
                    error_codes(vba.validate_authorization_document(doc)),
                )

        for bad_b12 in (None, 0, 1, 4, -2, True, "2"):
            with self.subTest(b12_attempt=bad_b12):
                doc = make_valid_doc("B-12", attempt=bad_b12)
                self.assertIn(
                    "invalid_attempt",
                    error_codes(vba.validate_authorization_document(doc)),
                )

        # B-12 attempt=3 rejected when max_attempts_m=2.
        b12_a3 = make_valid_doc("B-12", attempt=3)
        self.assertEqual(vba.validate_authorization_document(b12_a3, max_attempts_m=3), [])
        self.assertIn(
            "invalid_attempt",
            error_codes(vba.validate_authorization_document(b12_a3, max_attempts_m=2)),
        )

        # Non-Gate-0 lines reject non-null attempt.
        for line in ("B-02", "B-03", "B-06", "B-07", "B-10", "B-13"):
            with self.subTest(non_gate0_line=line):
                doc = make_valid_doc(line, attempt=1)
                self.assertIn(
                    "invalid_attempt",
                    error_codes(vba.validate_authorization_document(doc)),
                )

    def test_x_plane_hashes_and_billing_scope_rules(self) -> None:
        for bad_sha in (None, "", "A" * 64, "a" * 63, "a" * 65, "g" * 64, HEX_A + "\n", 123):
            with self.subTest(bad_sha=bad_sha):
                doc_ep = make_valid_doc("B-01", exec_profile_sha256=bad_sha)
                self.assertIn(
                    "invalid_exec_profile_sha256",
                    error_codes(vba.validate_authorization_document(doc_ep)),
                )
                doc_ps = make_valid_doc("B-07", price_snapshot_sha256=bad_sha)
                self.assertIn(
                    "invalid_price_snapshot_sha256",
                    error_codes(vba.validate_authorization_document(doc_ps)),
                )

        for line in ("B-10", "B-13"):
            with self.subTest(e_plane_line=line):
                self.assertIn(
                    "invalid_exec_profile_sha256",
                    error_codes(
                        vba.validate_authorization_document(
                            make_valid_doc(line, exec_profile_sha256=HEX_A)
                        )
                    ),
                )
                self.assertIn(
                    "invalid_price_snapshot_sha256",
                    error_codes(
                        vba.validate_authorization_document(
                            make_valid_doc(line, price_snapshot_sha256=HEX_B)
                        )
                    ),
                )

        for bad_scope in (
            None,
            "",
            "smoke:svc1:0123456789abcdef",
            "smoke:",
            "bad scope",
            "bad/scope",
            "bad@scope",
            "a" * 129,
            "scope\n",
            42,
        ):
            with self.subTest(bad_scope=bad_scope):
                doc = make_valid_doc("B-10", billing_scope=bad_scope)
                self.assertIn(
                    "invalid_billing_scope",
                    error_codes(vba.validate_authorization_document(doc)),
                )

        for line in ("B-01", "B-02", "B-05", "B-07", "B-12"):
            with self.subTest(x_plane_with_scope=line):
                doc = make_valid_doc(line, billing_scope="unexpected-scope")
                self.assertIn(
                    "invalid_billing_scope",
                    error_codes(vba.validate_authorization_document(doc)),
                )

    def test_authorized_at_utc_and_approval_presence_rules(self) -> None:
        for bad_ts in (
            None,
            "",
            "2027-02-29T00:00:00Z",  # 2027 is not a leap year
            "2027-04-31T00:00:00Z",
            "2027-06-01T24:00:00Z",
            "2027-06-01T00:00:60Z",
            "2027-06-01T00:00:00+00:00",
            "2027-06-01T00:00:00.000Z",
            "2027-06-01t00:00:00z",
            "2027-06-01 00:00:00Z",
            "2027-06-01T00:00:00Z\n",
            "\uff12\uff10\uff12\uff17-06-01T00:00:00Z",
            1700000000,
        ):
            with self.subTest(bad_ts=bad_ts):
                doc = make_valid_doc("B-03", authorized_at_utc=bad_ts)
                self.assertIn(
                    "invalid_authorized_at_utc",
                    error_codes(vba.validate_authorization_document(doc)),
                )

        for bad_presence in (None, "", "ENFORCED", "optional", True, 1):
            with self.subTest(bad_presence=bad_presence):
                doc = make_valid_doc("B-03", approval_presence=bad_presence)
                self.assertIn(
                    "invalid_approval_presence",
                    error_codes(vba.validate_authorization_document(doc)),
                )

    # ------------------------------------------------------------------
    # Counterexamples: collection / series conservation
    # ------------------------------------------------------------------
    def test_collection_conservation_counterexamples(self) -> None:
        # 1. Duplicate Gate 0 attempt (two attempt=2 B-12 files).
        a1 = make_valid_doc("B-01", registration_id="g0-1", attempt=1)
        a2a = make_valid_doc("B-12", registration_id="g0-2a", attempt=2)
        a2b = make_valid_doc("B-12", registration_id="g0-2b", attempt=2)
        res_dup_attempt = vba.validate_authorization_collection([a1, a2a, a2b])
        self.assertFalse(res_dup_attempt["valid"])
        self.assertIn("duplicate_gate0_attempt", error_codes(res_dup_attempt["collection_errors"]))

        # Two attempt=1 B-01 files trigger both duplicate_budget_line and duplicate_gate0_attempt.
        a1b = make_valid_doc("B-01", registration_id="g0-1b", attempt=1)
        res_dup_b01 = vba.validate_authorization_collection([a1, a1b])
        self.assertFalse(res_dup_b01["valid"])
        dup_b01_codes = error_codes(res_dup_b01["collection_errors"])
        self.assertIn("duplicate_gate0_attempt", dup_b01_codes)
        self.assertIn("duplicate_budget_line", dup_b01_codes)

        # 2. Non-contiguous Gate 0 attempts: [1, 3] and [2].
        a3 = make_valid_doc("B-12", registration_id="g0-3", attempt=3)
        res_gap_1_3 = vba.validate_authorization_collection([a1, a3])
        self.assertFalse(res_gap_1_3["valid"])
        self.assertIn(
            "non_contiguous_gate0_attempts",
            error_codes(res_gap_1_3["collection_errors"]),
        )

        res_only_2 = vba.validate_authorization_collection([a2a])
        self.assertFalse(res_only_2["valid"])
        self.assertIn(
            "non_contiguous_gate0_attempts",
            error_codes(res_only_2["collection_errors"]),
        )

        # 3. Duplicate registration_id across Gate 0 and across non-Gate-0 lines.
        a2_same_reg = make_valid_doc("B-12", registration_id="g0-1", attempt=2)
        res_dup_reg_g0 = vba.validate_authorization_collection([a1, a2_same_reg])
        self.assertFalse(res_dup_reg_g0["valid"])
        self.assertIn(
            "duplicate_registration_id",
            error_codes(res_dup_reg_g0["collection_errors"]),
        )

        b06 = make_valid_doc("B-06", registration_id="shared-reg")
        b07 = make_valid_doc("B-07", registration_id="shared-reg")
        res_dup_reg_funnel = vba.validate_authorization_collection([b06, b07])
        self.assertFalse(res_dup_reg_funnel["valid"])
        self.assertIn(
            "duplicate_registration_id",
            error_codes(res_dup_reg_funnel["collection_errors"]),
        )

        # 4. Duplicate non-attempt budget line (e.g. two B-05 authorizations).
        res_dup_line = vba.validate_authorization_collection(
            [make_valid_doc("B-05"), make_valid_doc("B-05")]
        )
        self.assertFalse(res_dup_line["valid"])
        self.assertIn(
            "duplicate_budget_line",
            error_codes(res_dup_line["collection_errors"]),
        )

        # 5. Duplicate billing_scope across B-10 and B-13.
        b10 = make_valid_doc("B-10", billing_scope="shared-scope")
        b13 = make_valid_doc("B-13", billing_scope="shared-scope")
        res_dup_scope = vba.validate_authorization_collection([b10, b13])
        self.assertFalse(res_dup_scope["valid"])
        self.assertIn(
            "duplicate_billing_scope",
            error_codes(res_dup_scope["collection_errors"]),
        )

        # 6. Series exceeding max_attempts_m=2.
        res_exceeds_m = vba.validate_authorization_collection(
            [a1, a2a, a3], max_attempts_m=2
        )
        self.assertFalse(res_exceeds_m["valid"])
        self.assertIn(
            "gate0_attempts_exceed_max",
            error_codes(res_exceeds_m["collection_errors"]),
        )

    # ------------------------------------------------------------------
    # Canary exact integer ceiling arithmetic & price snapshot cross-check
    # ------------------------------------------------------------------
    def test_canary_exact_integer_ceiling_and_price_snapshot_crosscheck(self) -> None:
        # $4/Mtok input, $20/Mtok output -> exact $13.44 = 13,440,000 micros.
        self.assertEqual(
            vba.compute_canary_limit_usd_micros(4_000_000, 20_000_000),
            13_440_000,
        )
        # Non-divisible numerator rounds UP strictly (no float rounding).
        # 240 * (4000 * 1 + 2000 * 1) = 1,440,000 -> ceil(1.44) = 2.
        self.assertEqual(vba.compute_canary_limit_usd_micros(1, 1), 2)
        # Exact divisibility boundary: 240 * (4000 * 125 + 2000 * 250) = 240,000,000 -> exact 240.
        self.assertEqual(vba.compute_canary_limit_usd_micros(125, 250), 240)
        # Rejects bool / zero / negative inputs.
        for bad_in, bad_out in ((0, 1), (-1, 1), (True, 1), (1, False), (1.0, 1)):
            with self.subTest(p_in=bad_in, p_out=bad_out):
                with self.assertRaises(ValueError):
                    vba.compute_canary_limit_usd_micros(bad_in, bad_out)

        snap_path = write_json(
            self.root / "price_snapshot.json",
            {
                "input_micros_per_mtok": 4_000_000,
                "output_micros_per_mtok": 20_000_000,
                "sha256": HEX_B,
            },
        )
        b07_ok = write_json(self.root / "b07.json", make_valid_doc("B-07"))
        code, stdout, _ = self.run_cli("--price-snapshot", str(snap_path), str(b07_ok))
        self.assertEqual(code, 0, stdout)
        self.assertTrue(json.loads(stdout)["valid"])

        # Wrong canary part value fails cross-check.
        b07_bad_canary = write_json(
            self.root / "b07_bad_canary.json",
            make_valid_doc(
                "B-07",
                parts=[
                    {"part": "canary", "limit_usd_micros": 13_440_001},
                    {"part": "arms", "limit_usd_micros": 1_066_559_999},
                ],
            ),
        )
        code, stdout, _ = self.run_cli(
            "--price-snapshot", str(snap_path), str(b07_bad_canary)
        )
        self.assertEqual(code, 1)
        self.assertIn(
            "canary_part_mismatch",
            error_codes(json.loads(stdout)["files"][0]["errors"]),
        )

        # Wrong price_snapshot_sha256 fails cross-check.
        b07_bad_sha = write_json(
            self.root / "b07_bad_sha.json",
            make_valid_doc("B-07", price_snapshot_sha256="c" * 64),
        )
        code, stdout, _ = self.run_cli(
            "--price-snapshot", str(snap_path), str(b07_bad_sha)
        )
        self.assertEqual(code, 1)
        self.assertIn(
            "price_snapshot_sha256_mismatch",
            error_codes(json.loads(stdout)["files"][0]["errors"]),
        )

    # ------------------------------------------------------------------
    # Canonical paths, symlinks, CLI modes & exit codes
    # ------------------------------------------------------------------
    def test_canonical_path_checks_and_symlink_refusals(self) -> None:
        good_b05 = write_json(
            self.root / "eval/budget/budget-auth-a1-gold.json",
            make_valid_doc("B-05"),
        )
        code, stdout, _ = self.run_cli(
            "--repo-root", str(self.root), "--check-paths", str(good_b05)
        )
        self.assertEqual(code, 0, stdout)

        wrong_b05 = write_json(
            self.root / "eval/budget/wrong-name.json",
            make_valid_doc("B-05"),
        )
        code, stdout, _ = self.run_cli(
            "--repo-root", str(self.root), "--check-paths", str(wrong_b05)
        )
        self.assertEqual(code, 1)
        self.assertIn(
            "non_canonical_path",
            error_codes(json.loads(stdout)["files"][0]["errors"]),
        )

        # Misplaced Gate 0 file caught by --repo-root discovery.
        wrong_b05.unlink()
        good_b05.unlink()
        write_json(
            self.root / "eval/gate0/other-dir/budget-auth-gate0-g0-20270115-a.json",
            make_valid_doc("B-01", registration_id="g0-20270115-a"),
        )
        repo_res = vba.validate_repo(self.root)
        self.assertFalse(repo_res["valid"])
        self.assertIn("non_canonical_path", error_codes(repo_res["files"][0]["errors"]))

        # Symlink file refused.
        outside = write_json(self.root / "outside.json", make_valid_doc("B-05"))
        sym_path = self.root / "eval/budget/budget-auth-a1-gold.json"
        sym_path.parent.mkdir(parents=True, exist_ok=True)
        sym_path.symlink_to(outside)
        sym_res = vba.validate_files([sym_path], repo_root=self.root, check_paths=True)
        self.assertFalse(sym_res["valid"])
        self.assertIn("unsafe_path", error_codes(sym_res["files"][0]["errors"]))

        # Repo discovery refuses symlinked eval/budget file.
        repo_sym = vba.validate_repo(self.root)
        self.assertFalse(repo_sym["valid"])
        self.assertIn("unsafe_path", error_codes(repo_sym["collection_errors"]))

    def test_cli_exit_codes_and_single_vs_series_modes(self) -> None:
        b12_path = write_json(self.root / "b12.json", make_valid_doc("B-12", attempt=2))

        # Single positional B-12 validates the standalone document (series_checked=False).
        code, stdout, _ = self.run_cli(str(b12_path))
        self.assertEqual(code, 0, stdout)
        parsed = json.loads(stdout)
        self.assertTrue(parsed["valid"])
        self.assertFalse(parsed["series_checked"])
        self.assertEqual(
            parsed["files"][0]["sha256"],
            hashlib.sha256(b12_path.read_bytes()).hexdigest(),
        )

        # Explicit --check-series catches non-contiguous [2] on CLI with exit code 1.
        code, stdout, _ = self.run_cli("--check-series", str(b12_path))
        self.assertEqual(code, 1)
        parsed = json.loads(stdout)
        self.assertFalse(parsed["valid"])
        self.assertIn("non_contiguous_gate0_attempts", error_codes(parsed["collection_errors"]))

        # --repo-root with only B-12 (attempt=2) also fails series conservation.
        only_b12_repo = self.root / "only-b12-repo"
        doc_b12 = make_valid_doc("B-12", registration_id="g0-only2", attempt=2)
        write_json(
            only_b12_repo / vba.canonical_relative_path("B-12", "g0-only2"),
            doc_b12,
        )
        code, stdout, _ = self.run_cli("--repo-root", str(only_b12_repo))
        self.assertEqual(code, 1)
        self.assertIn(
            "non_contiguous_gate0_attempts",
            error_codes(json.loads(stdout)["collection_errors"]),
        )

        # Missing arguments returns exit code 2.
        code, _, _ = self.run_cli()
        self.assertEqual(code, 2)

        # --commit without --verify-git-commit returns exit code 2.
        code, _, _ = self.run_cli("--commit", "HEAD", str(b12_path))
        self.assertEqual(code, 2)

        # Real subprocess CLI invocation verifies script entrypoint directly.
        proc = subprocess.run(
            [
                sys.executable,
                str(REPO_ROOT / "scripts/validate_budget_authorization.py"),
                "--repo-root",
                str(REPO_ROOT),
            ],
            cwd=str(REPO_ROOT),
            text=True,
            capture_output=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertTrue(json.loads(proc.stdout)["valid"])

    # ------------------------------------------------------------------
    # Signed Git commit & timestamp verification (--verify-git-commit)
    # ------------------------------------------------------------------
    def _git(self, repo: Path, *args: str, env_extra: dict[str, str] | None = None) -> subprocess.CompletedProcess:
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        env.update(
            GIT_CONFIG_NOSYSTEM="1",
            GIT_CONFIG_GLOBAL=os.devnull,
            GIT_CONFIG_SYSTEM=os.devnull,
        )
        if env_extra:
            env.update(env_extra)
        return subprocess.run(
            ["git", *args],
            cwd=str(repo),
            env=env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            check=True,
        )

    def _init_ssh_signed_repo(self) -> Path:
        repo = self.root / "git-signed-repo"
        repo.mkdir()
        self._git(repo, "init")
        self._git(repo, "config", "user.name", "RSIA Test Signer")
        self._git(repo, "config", "user.email", "signer@example.test")

        key_path = self.root / "test_signing_key"
        subprocess.run(
            ["ssh-keygen", "-t", "ed25519", "-N", "", "-f", str(key_path), "-q"],
            check=True,
            stdin=subprocess.DEVNULL,
            capture_output=True,
        )
        write_registry(repo, signer_entry(key_path))
        self._git(repo, "add", "governance/signers.toml")

        self._git(repo, "config", "gpg.format", "ssh")
        self._git(repo, "config", "user.signingkey", str(key_path))
        self._git(repo, "config", "gpg.ssh.program", "ssh-keygen")
        return repo

    def test_verify_git_commit_signed_timestamp_drift_unsigned_and_env_isolation(self) -> None:
        repo = self._init_ssh_signed_repo()
        auth_rel = vba.canonical_relative_path("B-05")
        auth_path = write_json(
            repo / auth_rel,
            make_valid_doc("B-05", authorized_at_utc="2027-06-01T00:00:00Z"),
        )
        self._git(repo, "add", auth_rel)
        # Signed commit at exact timestamp >= authorized_at_utc.
        self._git(
            repo,
            "commit",
            "-S",
            "-m",
            "Signed budget authorization",
            env_extra={
                "GIT_AUTHOR_DATE": "2027-06-01T00:00:00Z",
                "GIT_COMMITTER_DATE": "2027-06-01T00:00:00Z",
            },
        )

        # Passes even when hostile GIT_* redirect variables exist in os.environ.
        with patch.dict(
            os.environ,
            {
                "GIT_DIR": "/nonexistent/evil-git-dir",
                "GIT_WORK_TREE": "/nonexistent/evil-worktree",
                "GIT_CONFIG_COUNT": "1",
                "GIT_CONFIG_KEY_0": "core.hooksPath",
                "GIT_CONFIG_VALUE_0": "/nonexistent/evil-hooks",
            },
        ):
            code, stdout, _ = self.run_cli(
                "--repo-root", str(repo), "--verify-git-commit"
            )
        self.assertEqual(code, 0, stdout)
        report = json.loads(stdout)
        self.assertTrue(report["valid"])
        self.assertTrue(report["files"][0]["git_commit"]["signature_verified"])
        self.assertEqual(
            report["files"][0]["git_commit"]["committer_timestamp_utc"],
            "2027-06-01T00:00:00Z",
        )

        # Working-tree drift fails closed.
        original_bytes = auth_path.read_bytes()
        auth_path.write_bytes(original_bytes + b"\n")
        code, stdout, _ = self.run_cli("--repo-root", str(repo), "--verify-git-commit")
        self.assertEqual(code, 1)
        self.assertIn(
            "git_working_tree_drift",
            error_codes(json.loads(stdout)["files"][0]["errors"]),
        )
        auth_path.write_bytes(original_bytes)

        # Untracked file fails closed.
        untracked_rel = vba.canonical_relative_path("B-03")
        write_json(repo / untracked_rel, make_valid_doc("B-03"))
        code, stdout, _ = self.run_cli("--repo-root", str(repo), "--verify-git-commit")
        self.assertEqual(code, 1)
        by_path = {entry["path"]: entry for entry in json.loads(stdout)["files"]}
        self.assertIn("git_untracked_file", error_codes(by_path[untracked_rel]["errors"]))

        # Commit unsigned file -> fails with git_commit_signature_invalid.
        self._git(repo, "add", untracked_rel)
        self._git(
            repo,
            "commit",
            "--no-gpg-sign",
            "-m",
            "Unsigned authorization",
            env_extra={
                "GIT_AUTHOR_DATE": "2027-06-02T00:00:00Z",
                "GIT_COMMITTER_DATE": "2027-06-02T00:00:00Z",
            },
        )
        code, stdout, _ = self.run_cli("--repo-root", str(repo), "--verify-git-commit")
        self.assertEqual(code, 1)
        by_path = {entry["path"]: entry for entry in json.loads(stdout)["files"]}
        self.assertIn(
            "git_commit_signature_invalid",
            error_codes(by_path[untracked_rel]["errors"]),
        )
        # Meanwhile B-05's modifying commit is still signed, so B-05 itself passes when checking HEAD.
        self.assertTrue(by_path[auth_rel]["valid"])

        # Explicit --commit pointing to unsigned HEAD fails even for B-05.
        head_sha = self._git(repo, "rev-parse", "HEAD").stdout.strip()
        code, stdout, _ = self.run_cli(
            "--repo-root",
            str(repo),
            "--verify-git-commit",
            "--commit",
            head_sha,
            str(auth_path),
        )
        self.assertEqual(code, 1)
        self.assertIn(
            "git_commit_signature_invalid",
            error_codes(json.loads(stdout)["files"][0]["errors"]),
        )

        # Signed commit whose committer timestamp is EARLIER than authorized_at_utc fails closed.
        future_rel = vba.canonical_relative_path("B-04")
        write_json(
            repo / future_rel,
            make_valid_doc("B-04", authorized_at_utc="2027-06-05T00:00:01Z"),
        )
        self._git(repo, "add", future_rel)
        self._git(
            repo,
            "commit",
            "-S",
            "-m",
            "Signed commit earlier than authorized_at_utc",
            env_extra={
                "GIT_AUTHOR_DATE": "2027-06-05T00:00:00Z",
                "GIT_COMMITTER_DATE": "2027-06-05T00:00:00Z",
            },
        )
        code, stdout, _ = self.run_cli(
            "--repo-root",
            str(repo),
            "--verify-git-commit",
            str(repo / future_rel),
        )
        self.assertEqual(code, 1)
        self.assertIn(
            "authorized_at_after_commit",
            error_codes(json.loads(stdout)["files"][0]["errors"]),
        )

        # Staged index drift (index != HEAD while working tree == HEAD) fails closed.
        auth_bytes = auth_path.read_bytes()
        auth_path.write_bytes(auth_bytes + b"\n")
        self._git(repo, "add", auth_rel)
        auth_path.write_bytes(auth_bytes)
        code, stdout, _ = self.run_cli(
            "--repo-root",
            str(repo),
            "--verify-git-commit",
            str(auth_path),
        )
        self.assertEqual(code, 1)
        self.assertIn(
            "git_working_tree_drift",
            error_codes(json.loads(stdout)["files"][0]["errors"]),
        )

    def test_verify_git_commit_trusts_only_the_registry_committed_with_the_commit(self) -> None:
        repo = self._init_ssh_signed_repo()
        self._git(repo, "rm", "-q", "--cached", "governance/signers.toml")
        auth_rel = vba.canonical_relative_path("B-05")
        write_json(repo / auth_rel, make_valid_doc("B-05", authorized_at_utc="2027-06-01T00:00:00Z"))
        self._git(repo, "add", auth_rel)
        when = {"GIT_AUTHOR_DATE": "2027-06-01T00:00:00Z", "GIT_COMMITTER_DATE": "2027-06-01T00:00:00Z"}
        self._git(repo, "commit", "-S", "-m", "Authorization without a signer registry", env_extra=when)

        # The registry still sits in the working tree, which is not evidence.
        self.assertTrue((repo / "governance/signers.toml").is_file())
        code, stdout, _ = self.run_cli("--repo-root", str(repo), "--verify-git-commit")
        self.assertEqual(code, 1)
        entry = json.loads(stdout)["files"][0]
        self.assertIn("signer_registry_missing", error_codes(entry["errors"]))
        self.assertFalse(entry["git_commit"]["signature_verified"])

    def test_additional_edge_cases_paths_snapshots_and_malformed_parts(self) -> None:
        # Canonical path helper covers all 12 lines accurately and rejects B-11.
        self.assertEqual(
            vba.canonical_relative_path("B-01", "g0-1"),
            "eval/gate0/g0-1/budget-auth-gate0-g0-1.json",
        )
        self.assertEqual(
            vba.canonical_relative_path("B-12", "g0-2"),
            "eval/gate0/g0-2/budget-auth-gate0-g0-2.json",
        )
        self.assertEqual(
            vba.canonical_relative_path("B-10"),
            "eval/budget/budget-auth-a3-engine.json",
        )
        self.assertEqual(
            vba.canonical_relative_path("B-13"),
            "eval/budget/budget-auth-a3-first-promotion.json",
        )
        with self.assertRaises(ValueError):
            vba.canonical_relative_path("B-11")

        # File outside --repo-root fails with path_outside_root under --check-paths.
        sub_repo = self.root / "sub-repo"
        sub_repo.mkdir()
        outside_file = write_json(self.root / "outside_b05.json", make_valid_doc("B-05"))
        res_out = vba.validate_files([outside_file], repo_root=sub_repo, check_paths=True)
        self.assertFalse(res_out["valid"])
        self.assertIn("path_outside_root", error_codes(res_out["files"][0]["errors"]))

        # Nested cost_metric.price_snapshot format works, and malformed snapshot fails closed.
        nested_reg = write_json(
            self.root / "reg_with_price.json",
            {
                "cost_metric": {
                    "price_snapshot": {
                        "input_micros_per_mtok": 4_000_000,
                        "output_micros_per_mtok": 20_000_000,
                        "sha256": HEX_B,
                    }
                }
            },
        )
        b01_file = write_json(self.root / "b01_ok.json", make_valid_doc("B-01"))
        code, stdout, _ = self.run_cli("--price-snapshot", str(nested_reg), str(b01_file))
        self.assertEqual(code, 0, stdout)
        code, stdout, _ = self.run_cli("--expected-canary-micros", "13440000", str(b01_file))
        self.assertEqual(code, 0, stdout)
        code, stdout, _ = self.run_cli("--expected-canary-micros", "13440001", str(b01_file))
        self.assertEqual(code, 1)
        self.assertIn(
            "canary_part_mismatch",
            error_codes(json.loads(stdout)["files"][0]["errors"]),
        )

        bad_snap = self.root / "bad_snap.json"
        bad_snap.write_text('{"input_micros_per_mtok": true, "output_micros_per_mtok": 1}', encoding="utf-8")
        code, stdout, _ = self.run_cli("--price-snapshot", str(bad_snap), str(b01_file))
        self.assertEqual(code, 1)
        self.assertIn("invalid_price_snapshot", error_codes(json.loads(stdout)["collection_errors"]))

        # Invalid --max-attempts rejected by CLI parser (exit code 2).
        for bad_m in ("0", "4", "-1", "abc"):
            code, _, _ = self.run_cli("--max-attempts", bad_m, str(b01_file))
            self.assertEqual(code, 2)

        # Non-dict part entries and empty part name rejected cleanly without crashing.
        bad_parts_entries = make_valid_doc("B-02", parts=["a0b", {"part": "", "limit_usd_micros": 1}])
        codes = error_codes(vba.validate_authorization_document(bad_parts_entries))
        self.assertIn("invalid_part_entry", codes)
        self.assertIn("invalid_part_name", codes)

        # Non-git directory under --verify-git-commit fails closed with git_repo_error.
        non_git = self.root / "not-a-git-repo"
        non_git_file = write_json(
            non_git / vba.canonical_relative_path("B-05"),
            make_valid_doc("B-05"),
        )
        code, stdout, _ = self.run_cli(
            "--repo-root", str(non_git), "--verify-git-commit", str(non_git_file)
        )
        self.assertEqual(code, 1)
        self.assertIn("git_repo_error", error_codes(json.loads(stdout)["files"][0]["errors"]))

        # Symlinked directory inside eval/gate0/ refused by validate_repo.
        sym_repo = self.root / "sym-dir-repo"
        real_dir = self.root / "real_outside_dir"
        write_json(real_dir / "budget-auth-gate0-g0-1.json", make_valid_doc("B-01", registration_id="g0-1"))
        (sym_repo / "eval/gate0").mkdir(parents=True)
        (sym_repo / "eval/gate0/g0-1").symlink_to(real_dir)
        sym_report = vba.validate_repo(sym_repo)
        self.assertFalse(sym_report["valid"])
        self.assertIn("unsafe_path", error_codes(sym_report["collection_errors"]))


if __name__ == "__main__":
    unittest.main()
