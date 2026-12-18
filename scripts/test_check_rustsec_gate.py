"""Unit tests for the transparent fail-closed RustSec vulnerability gate (Arbiter Ruling #6)."""
from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_rustsec_gate as gate

REPO_ROOT = Path(__file__).resolve().parents[1]
LIVE_DECISIONS = REPO_ROOT / "governance" / "decisions.toml"


def _make_vuln(advisory_id: str, package: str, version: str) -> dict:
    return {
        "advisory": {"id": advisory_id, "package": package, "title": f"test {advisory_id}"},
        "package": {"name": package, "version": version},
        "versions": {"patched": [">=99.0.0"]},
    }


def _make_report(
    vulns: list[dict],
    *,
    dep_count: int = 316,
    advisory_count: int = 1659,
    ignore: list[str] | None = None,
) -> dict:
    return {
        "database": {
            "advisory-count": advisory_count,
            "last-commit": "79da0be5562ad9d0ef2455b2ec0144c376375db4",
            "last-updated": "2026-12-17T06:23:43-07:00",
        },
        "lockfile": {"dependency-count": dep_count},
        "settings": {
            "target_arch": [],
            "target_os": [],
            "severity": None,
            "ignore": [] if ignore is None else ignore,
            "informational_warnings": ["unmaintained", "unsound", "notice"],
        },
        "vulnerabilities": {
            "found": bool(vulns),
            "count": len(vulns),
            "list": vulns,
        },
        "warnings": {},
    }


class RustSecGateTests(unittest.TestCase):
    def _run_with_report(self, report_obj: object, decisions_text: str | None = None) -> tuple[int, list[str]]:
        with tempfile.TemporaryDirectory(prefix="rsia-rustsec-gate-") as tmp:
            root = Path(tmp)
            report_path = root / "rustsec.json"
            if isinstance(report_obj, str):
                report_path.write_text(report_obj, encoding="utf-8")
            else:
                report_path.write_text(json.dumps(report_obj), encoding="utf-8")
            if decisions_text is None:
                decisions_path = LIVE_DECISIONS
            else:
                decisions_path = root / "decisions.toml"
                decisions_path.write_text(decisions_text, encoding="utf-8")
            errors, _ = gate.evaluate_gate(report_path, decisions_path)
            return (0 if not errors else 1), errors

    def test_passes_with_zero_vulns_or_exact_waived_pair(self) -> None:
        rc, errors = self._run_with_report(_make_report([]))
        self.assertEqual(rc, 0, errors)

        waived_only = [
            _make_vuln("RUSTSEC-2026-0459", "libsqlite3-sys", "0.30.1"),
            _make_vuln("RUSTSEC-2023-0071", "rsa", "0.9.10"),
        ]
        rc, errors = self._run_with_report(_make_report(waived_only))
        self.assertEqual(rc, 0, errors)

    def test_fails_closed_on_unwaived_advisory_or_version_drift(self) -> None:
        # Unwaived serde_json CVE must fail.
        rc, errors = self._run_with_report(
            _make_report([_make_vuln("RUSTSEC-2026-0650", "serde_json", "1.0.151")])
        )
        self.assertEqual(rc, 1)
        self.assertTrue(any("RUSTSEC-2026-0650" in e for e in errors), errors)

        # Same advisory on a different package version must fail (exact triple binding).
        rc, errors = self._run_with_report(
            _make_report([_make_vuln("RUSTSEC-2026-0459", "libsqlite3-sys", "0.31.0")])
        )
        self.assertEqual(rc, 1)
        self.assertTrue(any("libsqlite3-sys@0.31.0" in e for e in errors), errors)

    def test_fails_closed_on_corrupt_empty_or_filtered_report(self) -> None:
        for bad in (
            "",
            "{not-json",
            _make_report([], dep_count=0),
            _make_report([], advisory_count=0),
            _make_report([], ignore=["RUSTSEC-2026-0459"]),
        ):
            rc, errors = self._run_with_report(bad)
            self.assertEqual(rc, 1, f"expected fail-closed for {bad!r}")
            self.assertTrue(errors)

        # Missing report file fails closed.
        with tempfile.TemporaryDirectory(prefix="rsia-rustsec-missing-") as tmp:
            errors, _ = gate.evaluate_gate(Path(tmp) / "missing.json", LIVE_DECISIONS)
            self.assertTrue(errors)

    def test_fails_closed_when_decision_record_missing_or_wrong_status(self) -> None:
        original = LIVE_DECISIONS.read_text(encoding="utf-8")
        # 1. Remove libsqlite3-sys waiver from decisions.toml -> fail closed.
        without_sqlite = original.replace(
            "§16.7/RUSTSEC-2026-0459.libsqlite3_sys_bundled_3_46_0",
            "§16.7/OTHER.unrelated",
        )
        rc, errors = self._run_with_report(_make_report([]), decisions_text=without_sqlite)
        self.assertEqual(rc, 1)
        self.assertTrue(any("RUSTSEC-2026-0459" in e for e in errors), errors)

        # 2. Change rsa waiver status from blocked_or_waived to verified_local -> fail closed.
        marker = 'clause_id = "§16.7/RUSTSEC-2023-0071.rsa_uncompiled_sqlx_mysql"\nstatus = "blocked_or_waived"'
        self.assertIn(marker, original)
        wrong_status = original.replace(
            marker,
            'clause_id = "§16.7/RUSTSEC-2023-0071.rsa_uncompiled_sqlx_mysql"\nstatus = "verified_local"',
            1,
        )
        rc, errors = self._run_with_report(_make_report([]), decisions_text=wrong_status)
        self.assertEqual(rc, 1)
        self.assertTrue(any("RUSTSEC-2023-0071" in e for e in errors), errors)


if __name__ == "__main__":
    unittest.main()
