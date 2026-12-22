#!/usr/bin/env python3
"""Deterministic machine-generated ledger for Stage A-0a (01 §2.2.1).

Human edits live exclusively in `governance/decisions.toml`.
This script deterministically generates:
  - `reports/generated-ledger.json`
  - `docs/generated-ledger.md`
using strictly the six machine-judgable states:
  unimplemented | implemented_unverified | partial_local | verified_local | verified_real_host | blocked_or_waived

CI runs `python3 scripts/gen_ledger.py` followed by `git diff --exit-code`
(or `python3 scripts/gen_ledger.py --check`) to reject any manual drift.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import tomllib
from pathlib import Path
from typing import Any

LEDGER_SCHEMA = "rsia.generated_ledger.v1"
DECISIONS_SCHEMA = "rsia.governance_decisions.v1"

MACHINE_STATES = (
    "unimplemented",
    "implemented_unverified",
    "partial_local",
    "verified_local",
    "verified_real_host",
    "blocked_or_waived",
)
MACHINE_STATE_SET = frozenset(MACHINE_STATES)

SUPPORT_SCOPE_STATUSES = frozenset(
    {
        "planned",
        "in_progress",
        "blocked",
        "implemented_not_verified",
        "verified",
        "explicitly_out_of_scope",
    }
)

ALLOWED_REVIEW_INDEPENDENCE = frozenset(
    {
        "ci_isolated_single_author",
        "external_peer_reviewed",
        "independent_broker_audited",
    }
)

FROZEN_MIGRATIONS = {
    "0001_runtime.sql": "a2ccef4eba4411a4a5f83aa6b32525345edd7e0cd5e3aaff54b8bc8ef672e684",
    "0002_revoke_graph.sql": "1695a07425e95a13338a349887c98ba3e4a90ed9cfff35a2f46f49c488c1e057",
    "0004_replay_worlds.sql": "528d50b397f49021c65484b26c2d4e9f0cfdadf4074648af55c19af843f47fb9",
    "0005_root_budget.sql": "c7bd918e6a2d123ce1548769f138b71d08140ef314736be7f1bee8e8bb385329",
    "0006_revoke_cleanup.sql": "2cb41c47cc872cbd5438e0d351f022966a150de879818bd8ac7df5967d3e0610",
    "0007_formal_parent_kind.sql": "edb992c10210f3a86fea9ca3f26f1ba90b552b94083f84a2b87dca011ddc6d51",
    "0008_root_stage_plan.sql": "6c343799beefa45f504a01d399b656624986ce01a97c36507f45175c44c09422",
}

EXPECTED_LICENSE_SHA256 = "164d42969d38c372e7cd85fe0daf749b6e8409fbd28afd36d1d2b098c5e9debb"
DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")

DECISION_REQUIRED_KEYS = frozenset({"clause_id", "status", "rationale", "owner", "date", "rfc_ref"})
DECISION_OPTIONAL_KEYS = frozenset({"sub_label", "evidence_refs"})
DECISION_ALLOWED_KEYS = DECISION_REQUIRED_KEYS | DECISION_OPTIONAL_KEYS

RELEASE_REQUIRED_KEYS = frozenset(
    {
        "release_target",
        "stage",
        "plan_version",
        "plan_sha256",
        "guarantee_tier",
        "host_claims",
        "review_independence",
    }
)


class LedgerError(ValueError):
    """Fail-closed validation error during ledger generation."""


def _sha256_bytes(raw: bytes) -> str:
    return hashlib.sha256(raw).hexdigest()


def _nonempty_str(value: Any, label: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise LedgerError(f"{label} must be a non-empty string")
    return value.strip()


def _load_frozen_migrations(repo_root: Path) -> dict[str, str]:
    mig_dir = repo_root / "crates" / "evo-storage" / "migrations"
    if not mig_dir.is_dir():
        raise LedgerError(f"migrations directory missing: {mig_dir}")
    actual: dict[str, str] = {}
    for path in sorted(mig_dir.glob("*.sql")):
        actual[path.name] = _sha256_bytes(path.read_bytes())
    if set(actual) != set(FROZEN_MIGRATIONS):
        missing = sorted(set(FROZEN_MIGRATIONS) - set(actual))
        extra = sorted(set(actual) - set(FROZEN_MIGRATIONS))
        raise LedgerError(f"frozen migration set drift: missing={missing} extra={extra}")
    for name, expected in FROZEN_MIGRATIONS.items():
        if actual[name] != expected:
            raise LedgerError(f"frozen migration checksum mismatch for {name}: {actual[name]} != {expected}")
    return actual


def _load_decisions(repo_root: Path, active_evidence_ids: set[str]) -> tuple[dict[str, Any], list[dict[str, Any]], str]:
    decisions_path = repo_root / "governance" / "decisions.toml"
    if not decisions_path.is_file():
        raise LedgerError(f"missing governance adjudication table: {decisions_path}")
    raw = decisions_path.read_bytes()
    digest = _sha256_bytes(raw)
    try:
        parsed = tomllib.loads(raw.decode("utf-8"))
    except Exception as exc:  # noqa: BLE001
        raise LedgerError(f"invalid TOML in governance/decisions.toml: {exc}") from exc

    if parsed.get("schema_version") != DECISIONS_SCHEMA:
        raise LedgerError(f"unsupported decisions schema_version: {parsed.get('schema_version')!r}")
    if set(parsed.keys()) != {"schema_version", "release", "decisions"}:
        raise LedgerError(f"unexpected top-level keys in governance/decisions.toml: {sorted(parsed.keys())}")

    release = parsed["release"]
    if not isinstance(release, dict) or set(release.keys()) != RELEASE_REQUIRED_KEYS:
        raise LedgerError("governance/decisions.toml [release] keys differ from required contract")
    release_clean = {key: _nonempty_str(release[key], f"release.{key}") for key in sorted(RELEASE_REQUIRED_KEYS)}
    if release_clean["guarantee_tier"] != "default_local_single_tenant":
        raise LedgerError(f"invalid guarantee_tier: {release_clean['guarantee_tier']!r}")
    if release_clean["review_independence"] not in ALLOWED_REVIEW_INDEPENDENCE:
        raise LedgerError(f"invalid review_independence: {release_clean['review_independence']!r}")
    no_real_host = release_clean["host_claims"].startswith("none")

    raw_decisions = parsed["decisions"]
    if not isinstance(raw_decisions, list) or not raw_decisions:
        raise LedgerError("governance/decisions.toml must define non-empty [[decisions]] entries")

    seen_clauses: set[str] = set()
    decisions: list[dict[str, Any]] = []
    for idx, entry in enumerate(raw_decisions):
        if not isinstance(entry, dict):
            raise LedgerError(f"decisions[{idx}] must be a table")
        keys = set(entry.keys())
        missing = DECISION_REQUIRED_KEYS - keys
        extra = keys - DECISION_ALLOWED_KEYS
        if missing or extra:
            raise LedgerError(f"decisions[{idx}] key mismatch: missing={sorted(missing)} extra={sorted(extra)}")
        clause_id = _nonempty_str(entry["clause_id"], f"decisions[{idx}].clause_id")
        if clause_id in seen_clauses:
            raise LedgerError(f"duplicate clause_id in governance/decisions.toml: {clause_id}")
        seen_clauses.add(clause_id)

        status = _nonempty_str(entry["status"], f"{clause_id}.status")
        if status not in MACHINE_STATE_SET:
            raise LedgerError(f"{clause_id}: illegal machine state {status!r} (allowed: {list(MACHINE_STATES)})")
        if no_real_host and status == "verified_real_host":
            raise LedgerError(f"{clause_id}: cannot claim verified_real_host when host_claims={release_clean['host_claims']!r}")

        date = _nonempty_str(entry["date"], f"{clause_id}.date")
        if not DATE_RE.fullmatch(date):
            raise LedgerError(f"{clause_id}: date must be YYYY-MM-DD, got {date!r}")

        rationale = _nonempty_str(entry["rationale"], f"{clause_id}.rationale")
        owner = _nonempty_str(entry["owner"], f"{clause_id}.owner")
        rfc_ref = _nonempty_str(entry["rfc_ref"], f"{clause_id}.rfc_ref")

        evidence_refs = entry.get("evidence_refs", [])
        if not isinstance(evidence_refs, list) or not all(isinstance(r, str) and r.strip() for r in evidence_refs):
            raise LedgerError(f"{clause_id}: evidence_refs must be a list of non-empty strings")
        for ref in evidence_refs:
            if ref not in active_evidence_ids:
                raise LedgerError(f"{clause_id}: evidence_ref {ref!r} does not exist in reports/support-scope.json")

        item: dict[str, Any] = {
            "clause_id": clause_id,
            "status": status,
            "rationale": rationale,
            "owner": owner,
            "date": date,
            "rfc_ref": rfc_ref,
            "evidence_refs": sorted(set(evidence_refs)),
        }
        if "sub_label" in entry:
            item["sub_label"] = _nonempty_str(entry["sub_label"], f"{clause_id}.sub_label")
        decisions.append(item)

    decisions.sort(key=lambda d: d["clause_id"])
    return release_clean, decisions, digest


def _effective_dual_axis_status(primary_status: str, verification_status: str | None) -> str:
    if primary_status not in SUPPORT_SCOPE_STATUSES:
        raise LedgerError(f"unrecognized support-scope status: {primary_status!r}")
    if verification_status is None:
        return primary_status
    if verification_status not in SUPPORT_SCOPE_STATUSES:
        raise LedgerError(f"unrecognized support-scope verification_status: {verification_status!r}")
    if primary_status in {"blocked", "explicitly_out_of_scope"} or verification_status in {
        "blocked",
        "explicitly_out_of_scope",
    }:
        return "blocked" if "blocked" in (primary_status, verification_status) else "explicitly_out_of_scope"
    if primary_status == "planned":
        return "planned"
    if primary_status == "verified" and verification_status == "verified":
        return "verified"
    if primary_status == "verified":
        return "implemented_not_verified"
    return primary_status


def _map_status_to_machine_state(
    raw_status: str,
    *,
    has_active_local_evidence: bool,
    no_real_host: bool,
) -> str:
    if raw_status in {"blocked", "explicitly_out_of_scope"}:
        return "blocked_or_waived"
    if raw_status == "planned":
        return "unimplemented"
    if raw_status in {"implemented_not_verified", "in_progress"}:
        return "partial_local" if has_active_local_evidence else "implemented_unverified"
    if raw_status == "verified":
        return "verified_local" if no_real_host else "verified_real_host"
    raise LedgerError(f"unrecognized support-scope status: {raw_status!r}")


def _state_histogram(items: list[dict[str, Any]], key: str = "state") -> dict[str, int]:
    counts = {state: 0 for state in MACHINE_STATES}
    for item in items:
        state = item[key]
        if state not in MACHINE_STATE_SET:
            raise LedgerError(f"illegal machine state emitted: {state!r}")
        counts[state] += 1
    return counts


def build_ledger(repo_root: Path) -> dict[str, Any]:
    support_path = repo_root / "reports" / "support-scope.json"
    if not support_path.is_file():
        raise LedgerError(f"missing support-scope manifest: {support_path}")
    support_raw = support_path.read_bytes()
    support_sha256 = _sha256_bytes(support_raw)
    manifest = json.loads(support_raw.decode("utf-8"))

    license_path = repo_root / "LICENSE"
    if not license_path.is_file():
        raise LedgerError("missing LICENSE file")
    license_sha256 = _sha256_bytes(license_path.read_bytes())
    if license_sha256 != EXPECTED_LICENSE_SHA256:
        raise LedgerError(f"LICENSE SHA-256 drift: {license_sha256} != {EXPECTED_LICENSE_SHA256}")

    migrations = _load_frozen_migrations(repo_root)

    active_records: dict[str, dict[str, Any]] = {}
    open_pr_records: list[str] = []
    for eid, eobj in manifest["e_scopes"].items():
        for rec in eobj.get("verified_subscopes", []):
            rid = rec["id"]
            active_records[rid] = rec
            if rec.get("pr_state") != "merged" or rec.get("merged_sha") is None:
                open_pr_records.append(rid)

    release, decisions, decisions_sha256 = _load_decisions(repo_root, set(active_records))

    if manifest.get("plan_version") != release["plan_version"] or manifest.get("plan_sha256") != release["plan_sha256"]:
        raise LedgerError("plan_version/plan_sha256 mismatch between governance/decisions.toml and reports/support-scope.json")

    no_real_host = release["host_claims"].startswith("none")

    withdrawn = manifest.get("withdrawn_records", [])
    pending_recheck_ids = sorted(w["id"] for w in withdrawn if w.get("status") == "pending_recheck")

    e_tasks: list[dict[str, Any]] = []
    for eid in sorted(manifest["e_scopes"].keys()):
        eobj = manifest["e_scopes"][eid]
        recs = eobj.get("verified_subscopes", [])
        state = _map_status_to_machine_state(
            eobj["status"],
            has_active_local_evidence=bool(recs),
            no_real_host=no_real_host,
        )
        e_tasks.append(
            {
                "id": eid,
                "state": state,
                "support_scope_status": eobj["status"],
                "active_evidence_count": len(recs),
            }
        )

    hs_items: list[dict[str, Any]] = []
    for item in sorted(manifest["traceability"]["hs_borrowings"], key=lambda x: x["id"]):
        refs = sorted(item.get("related_evidence_refs", []))
        effective_status = _effective_dual_axis_status(
            item["implementation_status"],
            item.get("verification_status"),
        )
        state = _map_status_to_machine_state(
            effective_status,
            has_active_local_evidence=bool(refs),
            no_real_host=no_real_host,
        )
        hs_items.append(
            {
                "id": item["id"],
                "adoption": item["adoption"],
                "state": state,
                "support_scope_implementation_status": item["implementation_status"],
                "support_scope_verification_status": item["verification_status"],
                "related_evidence_refs": refs,
            }
        )

    v_items: list[dict[str, Any]] = []
    for item in sorted(manifest["traceability"]["v_scenarios"], key=lambda x: x["id"]):
        refs = sorted(item.get("related_evidence_refs", []))
        effective_status = _effective_dual_axis_status(
            item["status"],
            item.get("verification_status"),
        )
        state = _map_status_to_machine_state(
            effective_status,
            has_active_local_evidence=bool(refs),
            no_real_host=no_real_host,
        )
        v_items.append(
            {
                "id": item["id"],
                "state": state,
                "support_scope_status": item["status"],
                "related_evidence_refs": refs,
            }
        )

    v121_v123 = [v for v in v_items if v["id"] in {"V121", "V122", "V123"}]

    return {
        "schema_version": LEDGER_SCHEMA,
        "machine_states": list(MACHINE_STATES),
        "release": release,
        "inputs": {
            "decisions_toml_sha256": decisions_sha256,
            "support_scope_json_sha256": support_sha256,
            "license_sha256": license_sha256,
            "frozen_migrations": migrations,
        },
        "stage_a0a_gates": {
            "frozen_migration_count": len(migrations),
            "pending_recheck_count": len(pending_recheck_ids),
            "pending_recheck_ids": pending_recheck_ids,
            "open_pr_record_count": len(open_pr_records),
            "open_pr_record_ids": sorted(open_pr_records),
            "active_evidence_record_count": len(active_records),
            "withdrawn_record_count": len(withdrawn),
            "v123_machine_state": next(v["state"] for v in v121_v123 if v["id"] == "V123"),
        },
        "summaries": {
            "decisions": _state_histogram(decisions, key="status"),
            "e_tasks": _state_histogram(e_tasks),
            "hs_borrowings": _state_histogram(hs_items),
            "v_scenarios": _state_histogram(v_items),
        },
        "decisions": decisions,
        "hs_borrowings": hs_items,
        "v121_v123": v121_v123,
        "e_tasks": e_tasks,
    }


def render_json(ledger: dict[str, Any]) -> str:
    return json.dumps(ledger, ensure_ascii=False, indent=2, sort_keys=False) + "\n"


def render_markdown(ledger: dict[str, Any]) -> str:
    rel = ledger["release"]
    gates = ledger["stage_a0a_gates"]
    inp = ledger["inputs"]
    lines = [
        "# RSIAgent Machine-Generated Verification Ledger",
        "",
        "> **DO NOT HAND-EDIT THIS FILE.** Deterministically generated by `scripts/gen_ledger.py` from `governance/decisions.toml`, `reports/support-scope.json`, and frozen migrations `crates/evo-storage/migrations/*.sql`. Verified in CI by `ledger-drift-check` (`git diff --exit-code`).",
        "",
        "## 1. Release & Trust Boundary Declarations",
        "",
        "| Field | Value |",
        "| --- | --- |",
        f"| `release_target` | `{rel['release_target']}` |",
        f"| `stage` | `{rel['stage']}` |",
        f"| `plan_version` | `{rel['plan_version']}` |",
        f"| `plan_sha256` | `{rel['plan_sha256']}` |",
        f"| `guarantee_tier` | `{rel['guarantee_tier']}` |",
        f"| `host_claims` | `{rel['host_claims']}` |",
        f"| `review_independence` | `{rel['review_independence']}` |",
        f"| `license_sha256` | `{inp['license_sha256']}` |",
        f"| `decisions_toml_sha256` | `{inp['decisions_toml_sha256']}` |",
        f"| `support_scope_json_sha256` | `{inp['support_scope_json_sha256']}` |",
        "",
        "## 2. Stage A-0a Hard Exit Gate Counters",
        "",
        "| Gate | Value |",
        "| --- | --- |",
        f"| Frozen migrations (`0001..0008`, no `0003`, no `0009`) | `{gates['frozen_migration_count']}` |",
        f"| `pending_recheck_count` | `{gates['pending_recheck_count']}` |",
        f"| `open_pr_record_count` | `{gates['open_pr_record_count']}` |",
        f"| `active_evidence_record_count` | `{gates['active_evidence_record_count']}` |",
        f"| `withdrawn_record_count` | `{gates['withdrawn_record_count']}` |",
        f"| `V123` machine state | `{gates['v123_machine_state']}` |",
        "",
        "## 3. Six-State Rollup Summary",
        "",
        "| Axis | `unimplemented` | `implemented_unverified` | `partial_local` | `verified_local` | `verified_real_host` | `blocked_or_waived` |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for axis in ("decisions", "e_tasks", "hs_borrowings", "v_scenarios"):
        counts = ledger["summaries"][axis]
        lines.append(
            f"| `{axis}` | {counts['unimplemented']} | {counts['implemented_unverified']} | "
            f"{counts['partial_local']} | {counts['verified_local']} | "
            f"{counts['verified_real_host']} | {counts['blocked_or_waived']} |"
        )

    lines.extend(
        [
            "",
            "## 4. Frozen SQL Migrations (`crates/evo-storage/migrations/`)",
            "",
            "| File | SHA-256 |",
            "| --- | --- |",
        ]
    )
    for name, digest in inp["frozen_migrations"].items():
        lines.append(f"| `{name}` | `{digest}` |")

    lines.extend(
        [
            "",
            "## 5. Human Adjudications (`governance/decisions.toml`)",
            "",
            "| `clause_id` | Machine State | Label | Owner | Date | RFC Ref |",
            "| --- | --- | --- | --- | --- | --- |",
        ]
    )
    for d in ledger["decisions"]:
        label = d.get("sub_label", d["status"])
        lines.append(
            f"| `{d['clause_id']}` | `{d['status']}` | `{label}` | `{d['owner']}` | `{d['date']}` | {d['rfc_ref']} |"
        )

    lines.extend(
        [
            "",
            "## 6. Harness² (`HS01–HS08`) & `V121–V123`",
            "",
            "| ID | Machine State | Support-Scope Status | Evidence Refs |",
            "| --- | --- | --- | --- |",
        ]
    )
    for hs in ledger["hs_borrowings"]:
        refs = ", ".join(f"`{r}`" for r in hs["related_evidence_refs"]) or "*(none)*"
        lines.append(
            f"| `{hs['id']}` | `{hs['state']}` | `{hs['support_scope_implementation_status']} / {hs['support_scope_verification_status']}` | {refs} |"
        )
    for v in ledger["v121_v123"]:
        refs = ", ".join(f"`{r}`" for r in v["related_evidence_refs"]) or "*(none)*"
        lines.append(f"| `{v['id']}` | `{v['state']}` | `{v['support_scope_status']}` | {refs} |")

    lines.extend(
        [
            "",
            "## 7. E-Task Six-State Table (`E00–E18`)",
            "",
            "| Task | Machine State | Support-Scope Status | Active Local Evidence |",
            "| --- | --- | --- | ---: |",
        ]
    )
    for e in ledger["e_tasks"]:
        lines.append(
            f"| `{e['id']}` | `{e['state']}` | `{e['support_scope_status']}` | {e['active_evidence_count']} |"
        )

    lines.append("")
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Generate or verify deterministic RSIAgent machine ledger.")
    parser.add_argument("--repo-root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--check", action="store_true", help="Fail if generated ledger files differ or are missing.")
    args = parser.parse_args(argv)

    repo_root = args.repo_root.resolve()
    try:
        ledger = build_ledger(repo_root)
    except LedgerError as exc:
        print(f"ERROR: {exc}", file=sys.stderr)
        return 1

    json_text = render_json(ledger)
    md_text = render_markdown(ledger)

    json_path = repo_root / "reports" / "generated-ledger.json"
    md_path = repo_root / "docs" / "generated-ledger.md"

    if args.check:
        drifts = []
        for path, expected in ((json_path, json_text), (md_path, md_text)):
            if not path.is_file():
                drifts.append(f"missing {path.relative_to(repo_root)}")
            elif path.read_text(encoding="utf-8") != expected:
                drifts.append(f"drift detected in {path.relative_to(repo_root)}")
        if drifts:
            for msg in drifts:
                print(f"DRIFT: {msg}", file=sys.stderr)
            return 1
        print("LEDGER_CHECK_OK")
        return 0

    json_path.parent.mkdir(parents=True, exist_ok=True)
    md_path.parent.mkdir(parents=True, exist_ok=True)
    json_path.write_text(json_text, encoding="utf-8")
    md_path.write_text(md_text, encoding="utf-8")
    print(f"LEDGER_GENERATED {json_path.relative_to(repo_root)} {md_path.relative_to(repo_root)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
