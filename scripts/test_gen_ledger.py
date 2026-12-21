"""Unit tests for deterministic machine ledger generation & drift checks (01 §2.2.1)."""
from __future__ import annotations

import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import gen_ledger as gl

REPO_ROOT = Path(__file__).resolve().parents[1]


def _copy_fixture(dest: Path) -> Path:
    for rel in (
        "LICENSE",
        "governance/decisions.toml",
        "reports/support-scope.json",
    ):
        src = REPO_ROOT / rel
        dst = dest / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(src, dst)
    mig_src = REPO_ROOT / "crates" / "evo-storage" / "migrations"
    mig_dst = dest / "crates" / "evo-storage" / "migrations"
    shutil.copytree(mig_src, mig_dst)
    return dest


class GenLedgerTests(unittest.TestCase):
    def test_live_repository_ledger_is_deterministic_and_check_passes(self) -> None:
        ledger = gl.build_ledger(REPO_ROOT)
        self.assertEqual(ledger["schema_version"], gl.LEDGER_SCHEMA)
        self.assertEqual(
            ledger["machine_states"],
            [
                "unimplemented",
                "implemented_unverified",
                "partial_local",
                "verified_local",
                "verified_real_host",
                "blocked_or_waived",
            ],
        )
        self.assertEqual(ledger["release"]["guarantee_tier"], "default_local_single_tenant")
        self.assertEqual(ledger["release"]["host_claims"], "none (reference_host_structural_only)")
        self.assertEqual(ledger["release"]["review_independence"], "ci_isolated_single_author")
        self.assertEqual(ledger["stage_a0a_gates"]["frozen_migration_count"], 7)
        self.assertEqual(ledger["stage_a0a_gates"]["pending_recheck_count"], 0)
        self.assertEqual(ledger["stage_a0a_gates"]["open_pr_record_count"], 0)
        self.assertEqual(ledger["stage_a0a_gates"]["v123_machine_state"], "partial_local")
        # No verified_real_host when host_claims is none.
        for axis in ("decisions", "e_tasks", "hs_borrowings", "v_scenarios"):
            self.assertEqual(ledger["summaries"][axis]["verified_real_host"], 0, axis)
        # Non-verified support-scope entries must never map to verified_local across E/HS/V axes.
        self.assertEqual(ledger["summaries"]["e_tasks"]["verified_local"], 0)
        self.assertEqual(ledger["summaries"]["e_tasks"]["partial_local"], 19)
        self.assertEqual(ledger["summaries"]["e_tasks"]["implemented_unverified"], 1)
        self.assertEqual(ledger["summaries"]["hs_borrowings"]["verified_local"], 0)
        self.assertEqual(ledger["summaries"]["hs_borrowings"]["partial_local"], 6)
        self.assertEqual(ledger["summaries"]["v_scenarios"]["verified_local"], 0)
        self.assertEqual(ledger["summaries"]["v_scenarios"]["partial_local"], 99)
        non_verified_promoted = [
            item["id"]
            for item in ledger["e_tasks"]
            if item["support_scope_status"] != "verified" and item["state"] == "verified_local"
        ] + [
            item["id"]
            for item in ledger["hs_borrowings"]
            if (
                item["support_scope_implementation_status"] != "verified"
                or item["support_scope_verification_status"] != "verified"
            )
            and item["state"] == "verified_local"
        ] + [
            item["id"]
            for item in ledger["v121_v123"]
            if item["support_scope_status"] != "verified" and item["state"] == "verified_local"
        ]
        self.assertEqual(non_verified_promoted, [])
        # Every emitted state strictly within the 6-state vocabulary.
        for item in ledger["decisions"]:
            self.assertIn(item["status"], gl.MACHINE_STATE_SET)
        for item in ledger["e_tasks"] + ledger["hs_borrowings"] + ledger["v121_v123"]:
            self.assertIn(item["state"], gl.MACHINE_STATE_SET)
        rendered_md = gl.render_markdown(ledger)
        self.assertIn("## 3. Six-State Rollup Summary", rendered_md)
        self.assertIn("| `partial_local` |", rendered_md)
        self.assertIn("## 7. E-Task Six-State Table (`E00–E18`)", rendered_md)
        # Committed outputs match fresh generation byte-for-byte.
        self.assertEqual(gl.main(["--repo-root", str(REPO_ROOT), "--check"]), 0)

    def test_status_mapping_covers_all_values_and_only_verified_maps_to_verified_local(self) -> None:
        expected_matrix = {
            ("blocked", False, True): "blocked_or_waived",
            ("blocked", True, True): "blocked_or_waived",
            ("blocked", False, False): "blocked_or_waived",
            ("blocked", True, False): "blocked_or_waived",
            ("explicitly_out_of_scope", False, True): "blocked_or_waived",
            ("explicitly_out_of_scope", True, True): "blocked_or_waived",
            ("explicitly_out_of_scope", False, False): "blocked_or_waived",
            ("explicitly_out_of_scope", True, False): "blocked_or_waived",
            ("planned", False, True): "unimplemented",
            ("planned", True, True): "unimplemented",
            ("planned", False, False): "unimplemented",
            ("planned", True, False): "unimplemented",
            ("in_progress", False, True): "implemented_unverified",
            ("in_progress", True, True): "partial_local",
            ("in_progress", False, False): "implemented_unverified",
            ("in_progress", True, False): "partial_local",
            ("implemented_not_verified", False, True): "implemented_unverified",
            ("implemented_not_verified", True, True): "partial_local",
            ("implemented_not_verified", False, False): "implemented_unverified",
            ("implemented_not_verified", True, False): "partial_local",
            ("verified", False, True): "verified_local",
            ("verified", True, True): "verified_local",
            ("verified", False, False): "verified_real_host",
            ("verified", True, False): "verified_real_host",
        }
        self.assertEqual({k[0] for k in expected_matrix}, set(gl.SUPPORT_SCOPE_STATUSES))
        non_verified_mapped_verified = 0
        for (raw_status, has_evidence, no_real_host), expected in expected_matrix.items():
            actual = gl._map_status_to_machine_state(
                raw_status,
                has_active_local_evidence=has_evidence,
                no_real_host=no_real_host,
            )
            self.assertEqual(actual, expected, (raw_status, has_evidence, no_real_host))
            self.assertIn(actual, gl.MACHINE_STATE_SET)
            if raw_status != "verified" and actual in {"verified_local", "verified_real_host"}:
                non_verified_mapped_verified += 1
        self.assertEqual(non_verified_mapped_verified, 0)
        with self.assertRaises(gl.LedgerError):
            gl._map_status_to_machine_state("unknown_status", has_active_local_evidence=True, no_real_host=True)

    def test_axes_enforce_six_state_mapping_across_e_hs_and_v(self) -> None:
        with tempfile.TemporaryDirectory(prefix="rsia-ledger-axes-") as tmp:
            root = _copy_fixture(Path(tmp))
            support_path = root / "reports" / "support-scope.json"
            manifest = json.loads(support_path.read_text(encoding="utf-8"))

            # Exercise all status values on E, HS, and V axes.
            manifest["e_scopes"]["E00"]["status"] = "implemented_not_verified"
            manifest["e_scopes"]["E02"]["status"] = "in_progress"
            manifest["e_scopes"]["E03"]["status"] = "verified"
            manifest["e_scopes"]["E15"]["status"] = "planned"
            manifest["e_scopes"]["E16"]["status"] = "in_progress"
            manifest["e_scopes"]["E16"]["verified_subscopes"] = []

            hs_by_id = {item["id"]: item for item in manifest["traceability"]["hs_borrowings"]}
            hs_by_id["HS01"]["implementation_status"] = "verified"
            hs_by_id["HS01"]["verification_status"] = "verified"
            # Implementation verified while verification_status is still not verified -> must NOT become verified_local.
            hs_by_id["HS02"]["implementation_status"] = "verified"
            hs_by_id["HS02"]["verification_status"] = "implemented_not_verified"
            hs_by_id["HS03"]["implementation_status"] = "in_progress"
            hs_by_id["HS03"]["verification_status"] = "in_progress"
            hs_by_id["HS04"]["implementation_status"] = "in_progress"
            hs_by_id["HS04"]["verification_status"] = "in_progress"
            hs_by_id["HS04"]["related_evidence_refs"] = []
            hs_by_id["HS07"]["implementation_status"] = "planned"
            hs_by_id["HS07"]["verification_status"] = "planned"

            v_by_id = {item["id"]: item for item in manifest["traceability"]["v_scenarios"]}
            v_by_id["V121"]["status"] = "verified"
            v_by_id["V121"]["verification_status"] = "verified"
            v_by_id["V122"]["status"] = "in_progress"
            v_by_id["V122"]["verification_status"] = "in_progress"
            v_by_id["V123"]["status"] = "implemented_not_verified"
            v_by_id["V123"]["verification_status"] = "implemented_not_verified"
            v_by_id["V001"]["status"] = "verified"
            v_by_id["V001"]["verification_status"] = "implemented_not_verified"
            v_by_id["V002"]["status"] = "implemented_not_verified"
            v_by_id["V002"]["verification_status"] = "implemented_not_verified"
            v_by_id["V002"]["related_evidence_refs"] = []

            support_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")

            # Also verify decisions.toml accepts partial_local.
            dec_path = root / "governance" / "decisions.toml"
            dec_text = dec_path.read_text(encoding="utf-8")
            dec_path.write_text(dec_text.replace('status = "verified_local"', 'status = "partial_local"', 1), encoding="utf-8")

            ledger = gl.build_ledger(root)
            e_map = {item["id"]: item["state"] for item in ledger["e_tasks"]}
            hs_map = {item["id"]: item["state"] for item in ledger["hs_borrowings"]}
            v121_map = {item["id"]: item["state"] for item in ledger["v121_v123"]}

            self.assertEqual(e_map["E00"], "partial_local")
            self.assertEqual(e_map["E02"], "partial_local")
            self.assertEqual(e_map["E03"], "verified_local")
            self.assertEqual(e_map["E15"], "unimplemented")
            self.assertEqual(e_map["E16"], "implemented_unverified")
            self.assertEqual(e_map["E01"], "blocked_or_waived")
            self.assertEqual(ledger["summaries"]["e_tasks"]["verified_local"], 1)

            self.assertEqual(hs_map["HS01"], "verified_local")
            self.assertEqual(hs_map["HS02"], "partial_local")
            self.assertEqual(hs_map["HS03"], "partial_local")
            self.assertEqual(hs_map["HS04"], "implemented_unverified")
            self.assertEqual(hs_map["HS05"], "blocked_or_waived")
            self.assertEqual(hs_map["HS07"], "unimplemented")
            self.assertEqual(ledger["summaries"]["hs_borrowings"]["verified_local"], 1)

            self.assertEqual(v121_map["V121"], "verified_local")
            self.assertEqual(v121_map["V122"], "partial_local")
            self.assertEqual(v121_map["V123"], "partial_local")
            self.assertEqual(ledger["stage_a0a_gates"]["v123_machine_state"], "partial_local")
            # Only V121 has both status and verification_status == verified.
            self.assertEqual(ledger["summaries"]["v_scenarios"]["verified_local"], 1)
            self.assertEqual(ledger["summaries"]["v_scenarios"]["implemented_unverified"], 1)
            self.assertEqual(ledger["summaries"]["decisions"]["partial_local"], 1)

    def test_drift_check_fails_on_manual_edit(self) -> None:
        with tempfile.TemporaryDirectory(prefix="rsia-ledger-drift-") as tmp:
            root = _copy_fixture(Path(tmp))
            self.assertEqual(gl.main(["--repo-root", str(root)]), 0)
            self.assertEqual(gl.main(["--repo-root", str(root), "--check"]), 0)
            md_path = root / "docs" / "generated-ledger.md"
            md_path.write_text(md_path.read_text(encoding="utf-8") + "\n<!-- manual edit -->\n", encoding="utf-8")
            self.assertNotEqual(gl.main(["--repo-root", str(root), "--check"]), 0)
            # Re-generating restores clean state.
            self.assertEqual(gl.main(["--repo-root", str(root)]), 0)
            self.assertEqual(gl.main(["--repo-root", str(root), "--check"]), 0)

    def test_rejects_illegal_state_real_host_overclaim_and_unknown_evidence_ref(self) -> None:
        with tempfile.TemporaryDirectory(prefix="rsia-ledger-neg-") as tmp:
            root = _copy_fixture(Path(tmp))
            dec = root / "governance" / "decisions.toml"
            original = dec.read_text(encoding="utf-8")

            # 1. Illegal state string rejected.
            dec.write_text(original.replace('status = "verified_local"', 'status = "maybe_ok"', 1), encoding="utf-8")
            with self.assertRaises(gl.LedgerError):
                gl.build_ledger(root)

            # 2. Claiming verified_real_host under host_claims=none rejected.
            dec.write_text(original.replace('status = "verified_local"', 'status = "verified_real_host"', 1), encoding="utf-8")
            with self.assertRaises(gl.LedgerError):
                gl.build_ledger(root)

            # 3. Unknown evidence_ref rejected.
            dec.write_text(
                original.replace(
                    'evidence_refs = ["E06.ag169_local_fail_closed_boundary_v47"]',
                    'evidence_refs = ["E06.nonexistent_record"]',
                    1,
                ),
                encoding="utf-8",
            )
            with self.assertRaises(gl.LedgerError):
                gl.build_ledger(root)

            # 4. Missing required field (rfc_ref) rejected.
            lines = [ln for ln in original.splitlines() if not ln.startswith("rfc_ref = ")]
            dec.write_text("\n".join(lines) + "\n", encoding="utf-8")
            with self.assertRaises(gl.LedgerError):
                gl.build_ledger(root)

    def test_rejects_migration_drift_or_0003_or_0009(self) -> None:
        with tempfile.TemporaryDirectory(prefix="rsia-ledger-mig-") as tmp:
            root = _copy_fixture(Path(tmp))
            mig_dir = root / "crates" / "evo-storage" / "migrations"
            # Adding Phase-2 0009 fails closed.
            (mig_dir / "0009_memory_substrate.sql").write_text("-- illegal in A-0a\n", encoding="utf-8")
            with self.assertRaises(gl.LedgerError):
                gl.build_ledger(root)
            (mig_dir / "0009_memory_substrate.sql").unlink()
            # Modifying frozen 0001 fails closed.
            m1 = mig_dir / "0001_runtime.sql"
            m1.write_text(m1.read_text(encoding="utf-8") + "\n-- tamper\n", encoding="utf-8")
            with self.assertRaises(gl.LedgerError):
                gl.build_ledger(root)


if __name__ == "__main__":
    unittest.main()
