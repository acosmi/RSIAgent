#!/usr/bin/env python3
"""Transparent, fail-closed RustSec vulnerability gate (Arbiter Ruling #6).

Reads the unfiltered `cargo audit --json` artifact (`audit-report/rustsec.json`)
and verifies:
  1. The scan report is structurally complete, non-empty (`dependency-count > 0`,
     `advisory-count > 0`), and ran unfiltered (`settings.ignore == []`).
  2. Every waived `(advisory_id, package, version)` triple in `WAIVED_ADVISORIES`
     is explicitly recorded in `governance/decisions.toml` with
     `status = "blocked_or_waived"`.
  3. Every vulnerability reported in `vulnerabilities.list` matches an exact
     `(advisory_id, package, version)` entry in `WAIVED_ADVISORIES`; any new
     advisory or version drift fails closed with exit code 1.
"""
from __future__ import annotations

import argparse
import json
import sys
import tomllib
from pathlib import Path
from typing import Any

# Exact (advisory_id, package_name, package_version) -> governance/decisions.toml clause_id.
WAIVED_ADVISORIES: dict[tuple[str, str, str], str] = {
    (
        "RUSTSEC-2026-0459",
        "libsqlite3-sys",
        "0.30.1",
    ): "§16.7/RUSTSEC-2026-0459.libsqlite3_sys_bundled_3_46_0",
    (
        "RUSTSEC-2023-0071",
        "rsa",
        "0.9.10",
    ): "§16.7/RUSTSEC-2023-0071.rsa_uncompiled_sqlx_mysql",
}


def _nonempty_str(value: Any) -> bool:
    return isinstance(value, str) and bool(value.strip())


def evaluate_gate(report_path: Path, decisions_path: Path) -> tuple[list[str], dict[str, Any]]:
    errors: list[str] = []
    summary: dict[str, Any] = {
        "dependency_count": 0,
        "advisory_db_count": 0,
        "total_vulns": 0,
        "waived_matched": [],
        "unwaived": [],
    }

    # 1. Load and validate governance/decisions.toml bindings for every waived triple.
    try:
        decisions_doc = tomllib.loads(decisions_path.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, tomllib.TOMLDecodeError) as exc:
        errors.append(f"decisions.toml unreadable or invalid TOML ({decisions_path}): {exc}")
        decisions_doc = {}

    decisions_by_id: dict[str, dict[str, Any]] = {}
    raw_decisions = decisions_doc.get("decisions")
    if isinstance(raw_decisions, list):
        for row in raw_decisions:
            if isinstance(row, dict) and _nonempty_str(row.get("clause_id")):
                decisions_by_id[row["clause_id"]] = row
    elif not errors:
        errors.append("decisions.toml missing [[decisions]] table array")

    for (adv_id, pkg, ver), clause_id in sorted(WAIVED_ADVISORIES.items()):
        row = decisions_by_id.get(clause_id)
        if row is None:
            errors.append(
                f"missing required governance decision for waived {adv_id} ({pkg}@{ver}): expected clause_id={clause_id!r}"
            )
            continue
        if adv_id not in clause_id:
            errors.append(f"waived clause_id {clause_id!r} must name advisory {adv_id}")
        if row.get("status") != "blocked_or_waived":
            errors.append(
                f"waived decision {clause_id!r} for {adv_id} ({pkg}@{ver}) must have status='blocked_or_waived', got {row.get('status')!r}"
            )
        for req in ("rationale", "owner", "date", "rfc_ref"):
            if not _nonempty_str(row.get(req)):
                errors.append(f"waived decision {clause_id!r} missing required field {req!r}")

    # 2. Load and strictly validate the unfiltered cargo-audit JSON report.
    try:
        raw_text = report_path.read_text(encoding="utf-8")
        if not raw_text.strip():
            raise ValueError("empty report file")
        report = json.loads(raw_text)
    except (OSError, UnicodeDecodeError, ValueError) as exc:
        errors.append(f"rustsec report unreadable or invalid JSON ({report_path}): {exc}")
        return errors, summary

    if not isinstance(report, dict):
        errors.append("rustsec report root must be a JSON object")
        return errors, summary

    database = report.get("database")
    if not isinstance(database, dict):
        errors.append("rustsec report missing database object")
    else:
        advisory_count = database.get("advisory-count")
        last_commit = database.get("last-commit")
        if not isinstance(advisory_count, int) or isinstance(advisory_count, bool) or advisory_count <= 0:
            errors.append(f"rustsec report invalid database.advisory-count: {advisory_count!r}")
        else:
            summary["advisory_db_count"] = advisory_count
        if not _nonempty_str(last_commit):
            errors.append("rustsec report missing database.last-commit")

    lockfile = report.get("lockfile")
    if not isinstance(lockfile, dict):
        errors.append("rustsec report missing lockfile object")
    else:
        dep_count = lockfile.get("dependency-count")
        if not isinstance(dep_count, int) or isinstance(dep_count, bool) or dep_count <= 0:
            errors.append(f"rustsec report invalid lockfile.dependency-count: {dep_count!r}")
        else:
            summary["dependency_count"] = dep_count

    settings = report.get("settings")
    if not isinstance(settings, dict):
        errors.append("rustsec report missing settings object")
    else:
        ignored = settings.get("ignore")
        if not isinstance(ignored, list) or len(ignored) != 0:
            errors.append(f"cargo audit must run unfiltered (settings.ignore must be empty, got {ignored!r})")

    vulns = report.get("vulnerabilities")
    if not isinstance(vulns, dict):
        errors.append("rustsec report missing vulnerabilities object")
        return errors, summary

    vuln_list = vulns.get("list")
    vuln_count = vulns.get("count")
    vuln_found = vulns.get("found")
    if not isinstance(vuln_list, list):
        errors.append("rustsec report vulnerabilities.list must be an array")
        return errors, summary
    if vuln_count != len(vuln_list) or vuln_found != bool(vuln_list):
        errors.append(
            f"rustsec report vulnerabilities count/found mismatch: count={vuln_count!r}, found={vuln_found!r}, len={len(vuln_list)}"
        )

    summary["total_vulns"] = len(vuln_list)
    for idx, entry in enumerate(vuln_list):
        if not isinstance(entry, dict):
            errors.append(f"vulnerabilities.list[{idx}] is not an object")
            continue
        adv = entry.get("advisory")
        pkg = entry.get("package")
        adv_id = adv.get("id") if isinstance(adv, dict) else None
        pkg_name = pkg.get("name") if isinstance(pkg, dict) else None
        pkg_ver = pkg.get("version") if isinstance(pkg, dict) else None
        if not (_nonempty_str(adv_id) and _nonempty_str(pkg_name) and _nonempty_str(pkg_ver)):
            errors.append(f"vulnerabilities.list[{idx}] missing advisory.id or package.name/version")
            continue
        triple = (adv_id, pkg_name, pkg_ver)
        label = f"{adv_id}:{pkg_name}@{pkg_ver}"
        if triple in WAIVED_ADVISORIES:
            summary["waived_matched"].append(label)
        else:
            summary["unwaived"].append(label)
            errors.append(f"unwaived vulnerability: {adv_id} in {pkg_name}@{pkg_ver}")

    return errors, summary


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path, required=True, help="Path to unfiltered cargo audit --json output")
    parser.add_argument("--decisions", type=Path, required=True, help="Path to governance/decisions.toml")
    args = parser.parse_args(argv)

    errors, summary = evaluate_gate(args.report, args.decisions)
    if errors:
        for err in errors:
            print(f"RUSTSEC_GATE_FAIL: {err}", file=sys.stderr)
        return 1

    waived_str = ",".join(sorted(summary["waived_matched"])) or "none"
    print(
        f"RUSTSEC_GATE_OK dependencies={summary['dependency_count']} "
        f"advisories_db={summary['advisory_db_count']} "
        f"total_vulns={summary['total_vulns']} "
        f"waived={waived_str} unwaived=0"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
