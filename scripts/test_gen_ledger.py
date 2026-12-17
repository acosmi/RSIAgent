"""Unit tests for deterministic machine ledger generation & drift checks (01 §2.2.1)."""
from __future__ import annotations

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
        self.assertEqual(ledger["release"]["guarantee_tier"], "default_local_single_tenant")
        self.assertEqual(ledger["release"]["host_claims"], "none (reference_host_structural_only)")
        self.assertEqual(ledger["release"]["review_independence"], "ci_isolated_single_author")
        self.assertEqual(ledger["stage_a0a_gates"]["frozen_migration_count"], 7)
        self.assertEqual(ledger["stage_a0a_gates"]["pending_recheck_count"], 0)
        self.assertEqual(ledger["stage_a0a_gates"]["open_pr_record_count"], 0)
        self.assertEqual(ledger["stage_a0a_gates"]["v123_machine_state"], "verified_local")
        # No verified_real_host when host_claims is none.
        for axis in ("decisions", "e_tasks", "hs_borrowings", "v_scenarios"):
            self.assertEqual(ledger["summaries"][axis]["verified_real_host"], 0, axis)
        # Every emitted state strictly within the 5-state vocabulary.
        for item in ledger["decisions"]:
            self.assertIn(item["status"], gl.MACHINE_STATE_SET)
        for item in ledger["e_tasks"] + ledger["hs_borrowings"] + ledger["v121_v123"]:
            self.assertIn(item["state"], gl.MACHINE_STATE_SET)
        # Committed outputs match fresh generation byte-for-byte.
        self.assertEqual(gl.main(["--repo-root", str(REPO_ROOT), "--check"]), 0)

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
