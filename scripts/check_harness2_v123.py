#!/usr/bin/env python3
"""Executable automated V123.a / V123.b / V123.c checker (plan §2.8, §2.9, §13.5, §16.8).

Read-only validator: never executes subprocesses, never accesses the network,
and never writes repository files. Exit 0 means all three V123 sub-assertions
passed on the inspected repository/artifacts; any violation returns exit 1 with
machine-readable JSON errors.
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

PROJECT_LICENSE_SHA256 = "164d42969d38c372e7cd85fe0daf749b6e8409fbd28afd36d1d2b098c5e9debb"
HARNESS2_REPO = "https://github.com/google-research/harness2"
HARNESS2_COMMIT = "1cfe254e8d25b15f37048c3730134686abe60335"
HARNESS2_TREE = "edc756a4d03a2826a248115482084a176e60e751"
HARNESS2_LICENSE_BLOB = "d645695673349e3947e8e5ae42332d0ac3164cd7"
HSP01_PATH = "arXiv:2610.14224v1，Section 2.2.1与Appendix F"
DEFAULT_V123_GLOBS_REL = "governance/v123-globs.txt"

EXPECTED_HSF: dict[str, tuple[str, str]] = {
    "HSF01": ("README.md", "a5e91206948cd3d5bbed30c2a951923020e780d2"),
    "HSF02": ("LICENSE", HARNESS2_LICENSE_BLOB),
    "HSF03": ("docs/EXPERIMENTS.md", "bd52e1506037d172a03c128427881d5342bbace7"),
    "HSF04": ("harness2/core/recursion.py", "dda6b98cd5af100b8941f33cbb079462299c5280"),
    "HSF05": ("harness2/core/selection.py", "2cf04f50e35fd82d7abaea279a83b4a7eb4c2193"),
    "HSF06": ("harness2/core/prompts.py", "9ccacf23b64ac15b06a1939f26224960f56d757c"),
    "HSF07": ("harness2/core/library.py", "39e50684b4044e483a3c16a447958044d4b5e6de"),
    "HSF08": ("harness2/core/context.py", "72f2868b06c13e30c031cb91c0f04dcd80293ec9"),
    "HSF09": ("harness2/core/schedule.py", "f91f450b1d01011982069f4b41e6e3a77abcc9cc"),
    "HSF10": ("harness2/substrate/opencode.py", "ad0a2ea4d59bda362838c76912e43b6f7c333254"),
    "HSF11": ("harness2/core/report.py", "b7ecf6e42a1061218b0eb8cde9c441c136e28e72"),
    "HSF12": ("harness2/core/ledger.py", "319a6697758d05294dab9f42e8f8700759d7e6f6"),
    "HSF13": ("harness2/core/tree.py", "c9bf1341226aac448f6ec82038cb6d3896799412"),
    "HSF14": ("harness2/core/proposer.py", "4a235075cae72059fa701001f31bf4505cbbc3ba"),
    "HSF15": ("harness2/demo.py", "487de02d44941754d955ad8a4b0a9e0e6f841db5"),
    "HSF16": ("harness2/cli/run_sweep.py", "0876f4e68f3b92a4cf9d6838223c00e2ef960d27"),
}

EXPECTED_HS_IDS = [f"HS{i:02d}" for i in range(1, 9)]
EXPECTED_WORKSPACE_MEMBERS = [
    "apps/rsia",
    "crates/evo-core",
    "crates/evo-engine",
    "crates/evo-http",
    "crates/evo-mcp",
    "crates/evo-storage",
]

# Patterns that must NEVER appear inside evidence refs, thresholds, plan
# parameters, or effect reports (V123.c: paper, README numbers, or unauthorized
# upstream demo execution outputs).
FORBIDDEN_EVIDENCE_PATTERNS: list[tuple[str, re.Pattern[str]]] = [
    ("upstream_paper_arxiv", re.compile(r"arxiv[:/\s]*2610\.14224|HSP01", re.IGNORECASE)),
    ("upstream_demo_script", re.compile(r"harness2/demo\.py|harness2_demo|scripted_editor_32", re.IGNORECASE)),
    ("upstream_readme_metric", re.compile(r"harness2[_\s-]*readme[_\s-]*(?:score|gain|metric|benchmark|threshold)", re.IGNORECASE)),
    ("unauthorized_demo_counts", re.compile(r"28\s*次本地执行|32\s*次脚本化编辑器|unauthorized_research_action", re.IGNORECASE)),
]


def _load_json_strict(path: Path) -> Any:
    def reject_dups(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
        out: dict[str, Any] = {}
        for k, v in pairs:
            if k in out:
                raise ValueError(f"duplicate JSON key {k!r} in {path}")
            out[k] = v
        return out

    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=reject_dups)


def check_v123a(
    manifest: dict[str, Any],
    ledger_text: str,
    redistribution_manifest: dict[str, Any] | None,
    errors: list[str],
) -> None:
    """V123.a: HS01-HS08 -> HSF01-HSF16 pinned commit/path/blob_sha/license/read_range."""
    trace = manifest.get("traceability")
    if not isinstance(trace, dict):
        errors.append("V123.a: traceability object missing in support-scope.json")
        return
    hsf_list = trace.get("hsf_sources")
    hs_list = trace.get("hs_borrowings")
    if not isinstance(hsf_list, list) or not isinstance(hs_list, list):
        errors.append("V123.a: traceability.hsf_sources and hs_borrowings must be lists")
        return

    hsf_by_id: dict[str, dict[str, Any]] = {}
    for entry in hsf_list:
        if not isinstance(entry, dict) or not isinstance(entry.get("id"), str):
            errors.append("V123.a: malformed hsf_sources entry")
            continue
        eid = entry["id"]
        if eid in hsf_by_id:
            errors.append(f"V123.a: duplicate hsf_sources id {eid}")
        hsf_by_id[eid] = entry

    expected_keys = set(EXPECTED_HSF) | {"HSP01"}
    if set(hsf_by_id) != expected_keys:
        errors.append(
            f"V123.a: hsf_sources ids mismatch: missing={sorted(expected_keys - set(hsf_by_id))} "
            f"extra={sorted(set(hsf_by_id) - expected_keys)}"
        )

    for hsf_id, (expected_path, expected_blob) in EXPECTED_HSF.items():
        entry = hsf_by_id.get(hsf_id)
        if not entry:
            continue
        if entry.get("repository") != HARNESS2_REPO:
            errors.append(f"V123.a: {hsf_id} repository drifted: {entry.get('repository')!r}")
        if entry.get("commit") != HARNESS2_COMMIT:
            errors.append(f"V123.a: {hsf_id} commit drifted: {entry.get('commit')!r}")
        if entry.get("tree") != HARNESS2_TREE:
            errors.append(f"V123.a: {hsf_id} tree drifted: {entry.get('tree')!r}")
        if entry.get("path") != expected_path:
            errors.append(f"V123.a: {hsf_id} path drifted: {entry.get('path')!r}")
        if entry.get("blob_sha") != expected_blob:
            errors.append(
                f"V123.a: {hsf_id} blob_sha mismatch: expected {expected_blob}, got {entry.get('blob_sha')!r}"
            )
        if entry.get("license") != "Apache-2.0":
            errors.append(f"V123.a: {hsf_id} missing or wrong license declaration: {entry.get('license')!r}")
        read_range = entry.get("read_range")
        if not isinstance(read_range, str) or not read_range.strip():
            errors.append(f"V123.a: {hsf_id} missing read_range")
        elif read_range != "ledger":
            errors.append(f"V123.a: {hsf_id} read_range must be 'ledger' pointing to §16.8 record, got {read_range!r}")

    hsp01 = hsf_by_id.get("HSP01")
    if hsp01:
        if hsp01.get("path") != HSP01_PATH:
            errors.append(f"V123.a: HSP01 path drifted: {hsp01.get('path')!r}")
        for null_field in ("repository", "commit", "tree", "blob_sha", "license"):
            if hsp01.get(null_field) is not None:
                errors.append(f"V123.a: HSP01.{null_field} must be null, got {hsp01.get(null_field)!r}")
        if hsp01.get("read_range") != "ledger":
            errors.append(f"V123.a: HSP01 read_range must be 'ledger', got {hsp01.get('read_range')!r}")

    # Verify HS01-HS08 all bind strictly to pinned HSF01-HSF16 (never HSP01 or unknown).
    hs_by_id: dict[str, dict[str, Any]] = {}
    for entry in hs_list:
        if isinstance(entry, dict) and isinstance(entry.get("id"), str):
            hs_by_id[entry["id"]] = entry
    if set(hs_by_id) != set(EXPECTED_HS_IDS):
        errors.append(f"V123.a: hs_borrowings must be exactly HS01-HS08, got {sorted(hs_by_id)}")
    for hs_id in EXPECTED_HS_IDS:
        entry = hs_by_id.get(hs_id)
        if not entry:
            continue
        refs = entry.get("hsf_refs")
        if not isinstance(refs, list) or not refs:
            errors.append(f"V123.a: {hs_id} must bind at least one HSF source")
            continue
        for ref in refs:
            if ref == "HSP01":
                errors.append(f"V123.a: {hs_id} must not cite paper HSP01 as an upstream code source")
            elif ref not in EXPECTED_HSF:
                errors.append(f"V123.a: {hs_id} cites unpinned or unread upstream source {ref!r}")

    # Ledger must document the §16.8 read-range registration for 1cfe254.
    if "§16.8" not in ledger_text or "1cfe254" not in ledger_text:
        errors.append("V123.a: docs/implementation-ledger.md missing §16.8 read-range registration for commit 1cfe254")

    # Optional redistribution/copy fixture: check every claimed copied/reviewed path.
    if redistribution_manifest is not None:
        sources = redistribution_manifest.get("copied_or_reviewed_sources", [])
        if not isinstance(sources, list):
            errors.append("V123.a: redistribution manifest copied_or_reviewed_sources must be a list")
        else:
            known_paths = {path: blob for path, blob in EXPECTED_HSF.values()}
            for item in sources:
                if not isinstance(item, dict):
                    errors.append("V123.a: malformed copied_or_reviewed_sources item")
                    continue
                path = item.get("path")
                reviewed = bool(item.get("marked_reviewed"))
                read_range = item.get("read_range")
                blob_sha = item.get("blob_sha")
                license_name = item.get("license")
                if reviewed and (not isinstance(read_range, str) or not read_range.strip() or read_range == "unread"):
                    errors.append(f"V123.a: unread path {path!r} cannot be marked reviewed")
                if path not in known_paths:
                    errors.append(f"V123.a: unpinned upstream path {path!r} is not in §16.8 HSF01-HSF16")
                elif blob_sha != known_paths[path]:
                    errors.append(f"V123.a: copied/reviewed path {path!r} blob_sha mismatch: expected {known_paths[path]}, got {blob_sha!r}")
                if not isinstance(license_name, str) or not license_name.strip():
                    errors.append(f"V123.a: copied/reviewed path {path!r} missing license declaration")


def check_v123b(
    repo_root: Path,
    manifest: dict[str, Any],
    redistribution_manifest: dict[str, Any] | None,
    errors: list[str],
) -> None:
    """V123.b: License, Apache-2.0 redistribution, NOTICE check, third_party & root LICENSE SHA-256."""
    license_path = repo_root / "LICENSE"
    if not license_path.is_file():
        errors.append("V123.b: root LICENSE file is missing")
    else:
        actual_sha = hashlib.sha256(license_path.read_bytes()).hexdigest()
        if actual_sha != PROJECT_LICENSE_SHA256:
            errors.append(
                f"V123.b: root LICENSE SHA-256 drifted: expected {PROJECT_LICENSE_SHA256}, got {actual_sha}"
            )

    proj_lic = manifest.get("project_license")
    if not isinstance(proj_lic, dict):
        errors.append("V123.b: project_license missing from support-scope.json")
    else:
        if proj_lic.get("status") != "source_available_personal_noncommercial_free":
            errors.append(
                f"V123.b: project_license.status drifted: {proj_lic.get('status')!r}"
            )
        if proj_lic.get("path") != "LICENSE":
            errors.append(f"V123.b: project_license.path drifted: {proj_lic.get('path')!r}")
        if proj_lic.get("sha256") != PROJECT_LICENSE_SHA256:
            errors.append(
                f"V123.b: support-scope.json project_license.sha256 drifted: {proj_lic.get('sha256')!r}"
            )

    # Verify root workspace Cargo.toml and all members stay publish = false.
    root_cargo = repo_root / "Cargo.toml"
    workspace_publish_false = False
    if not root_cargo.is_file():
        errors.append("V123.b: root Cargo.toml is missing")
    else:
        root_parsed = tomllib.loads(root_cargo.read_text(encoding="utf-8"))
        ws_pkg = root_parsed.get("workspace", {}).get("package", {})
        workspace_publish_false = ws_pkg.get("publish") is False
        if not workspace_publish_false:
            errors.append("V123.b: root Cargo.toml [workspace.package] publish must be false")
        if ws_pkg.get("license-file") != "LICENSE":
            errors.append("V123.b: root Cargo.toml [workspace.package] license-file must be 'LICENSE'")

    for member in EXPECTED_WORKSPACE_MEMBERS:
        toml_path = repo_root / member / "Cargo.toml"
        if not toml_path.is_file():
            errors.append(f"V123.b: workspace member Cargo.toml missing: {member}")
            continue
        parsed = tomllib.loads(toml_path.read_text(encoding="utf-8"))
        pub = parsed.get("package", {}).get("publish")
        inherited_false = isinstance(pub, dict) and pub.get("workspace") is True and workspace_publish_false
        if pub is not False and not inherited_false:
            errors.append(f"V123.b: {member}/Cargo.toml package.publish must be false (or inherit false from workspace)")

    # Verify any real or fixture redistribution/adaptation material complies with Apache-2.0 & NOTICE.
    if redistribution_manifest is not None:
        upstream_commit = redistribution_manifest.get("upstream_commit")
        notice_record = redistribution_manifest.get("notice_check")
        if not isinstance(notice_record, dict):
            errors.append("V123.b: redistribution manifest missing notice_check record")
        else:
            checked_commit = notice_record.get("checked_commit")
            has_notice = notice_record.get("has_notice_file")
            if checked_commit != upstream_commit:
                errors.append(
                    f"V123.b: upstream commit changed to {upstream_commit!r} without re-checking NOTICE "
                    f"(last checked commit {checked_commit!r})"
                )
            if upstream_commit == HARNESS2_COMMIT and has_notice is not False:
                errors.append(
                    "V123.b: pinned commit 1cfe254e8d25b15f37048c3730134686abe60335 has no NOTICE file; "
                    "notice_check.has_notice_file must be false"
                )
            if has_notice and not notice_record.get("notice_retained"):
                errors.append("V123.b: upstream NOTICE file present but not retained")

        if not redistribution_manifest.get("apache_2_0_license_included"):
            errors.append("V123.b: Apache-2.0 license copy missing from redistributed/adapted fixture")
        if not redistribution_manifest.get("attribution_preserved"):
            errors.append("V123.b: copyright/patent/trademark/attribution notices not preserved")

        for mod in redistribution_manifest.get("modified_files", []):
            if not isinstance(mod, dict):
                errors.append("V123.b: malformed modified_files entry")
                continue
            if not mod.get("modification_notice"):
                errors.append(f"V123.b: modified file {mod.get('path')!r} missing Apache-2.0 modification notice")
            for req in ("commit", "upstream_path", "blob_sha"):
                if not mod.get(req):
                    errors.append(f"V123.b: modified file {mod.get('path')!r} missing third-party notice field {req}")

        for tp in redistribution_manifest.get("third_party_entries", []):
            if not isinstance(tp, dict):
                errors.append("V123.b: malformed third_party_entries item")
                continue
            if not tp.get("license") or not tp.get("notice_recorded"):
                errors.append(f"V123.b: third_party entry {tp.get('path')!r} missing license or notice record")


def _scan_value_for_forbidden(value: Any, location: str, errors: list[str]) -> None:
    if isinstance(value, str):
        for label, pattern in FORBIDDEN_EVIDENCE_PATTERNS:
            if pattern.search(value):
                errors.append(f"V123.c: forbidden upstream/demo/paper evidence ({label}) found at {location}")
    elif isinstance(value, list):
        for idx, item in enumerate(value):
            _scan_value_for_forbidden(item, f"{location}[{idx}]", errors)
    elif isinstance(value, dict):
        for k, v in value.items():
            _scan_value_for_forbidden(v, f"{location}.{k}", errors)


def _load_v123_globs(repo_root: Path, globs_rel: str, errors: list[str]) -> list[str]:
    globs_path = repo_root / globs_rel
    resolved_root = repo_root.resolve()
    if globs_path.is_symlink() or not globs_path.is_file():
        errors.append(f"V123.c: missing default scan glob register: {globs_rel}")
        return []
    try:
        globs_path.resolve(strict=True).relative_to(resolved_root)
    except (OSError, ValueError):
        errors.append(f"V123.c: default scan glob register escapes repository: {globs_rel}")
        return []
    patterns: list[str] = []
    for lineno, raw_line in enumerate(globs_path.read_text(encoding="utf-8").splitlines(), 1):
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        if (
            line.startswith(("/", "\\"))
            or re.match(r"^[A-Za-z]:", line)
            or "\\" in line
            or ".." in line.split("/")
        ):
            errors.append(f"V123.c: invalid relative glob pattern at {globs_rel}:{lineno}: {line!r}")
            continue
        patterns.append(line)
    if not patterns:
        errors.append(f"V123.c: default scan glob register {globs_rel} contains no glob patterns")
    return patterns


def _has_symlink_component(root: Path, candidate: Path) -> bool:
    try:
        rel_parts = candidate.relative_to(root).parts
    except ValueError:
        return True
    current = root
    for part in rel_parts:
        current = current / part
        if current.is_symlink():
            return True
    return False


def _discover_default_scan_paths(repo_root: Path, globs_rel: str, errors: list[str]) -> list[Path]:
    patterns = _load_v123_globs(repo_root, globs_rel, errors)
    if not patterns:
        return []
    resolved_root = repo_root.resolve()
    discovered: dict[str, Path] = {}
    for pattern in patterns:
        for candidate in repo_root.glob(pattern):
            if _has_symlink_component(repo_root, candidate) or not candidate.is_file():
                continue
            try:
                resolved = candidate.resolve(strict=True)
                rel = resolved.relative_to(resolved_root).as_posix()
            except (OSError, ValueError):
                continue
            discovered[rel] = candidate
    return [discovered[rel] for rel in sorted(discovered)]


def check_v123c(
    repo_root: Path,
    manifest: dict[str, Any],
    ledger_text: str,
    extra_artifact_paths: list[Path],
    errors: list[str],
    globs_rel: str = DEFAULT_V123_GLOBS_REL,
) -> list[str]:
    """V123.c: Paper, README, pure-fn probe, and demo outputs excluded from evidence/thresholds/plans."""
    # 1. Scan support-scope.json evidence records, commitments, HS borrowings, and V scenarios.
    e_scopes = manifest.get("e_scopes", {})
    if isinstance(e_scopes, dict):
        for task_id, scope in e_scopes.items():
            if not isinstance(scope, dict):
                continue
            for idx, rec in enumerate(scope.get("verified_subscopes", [])):
                _scan_value_for_forbidden(rec, f"e_scopes.{task_id}.verified_subscopes[{idx}]", errors)
            _scan_value_for_forbidden(
                scope.get("completion_evidence_refs", []),
                f"e_scopes.{task_id}.completion_evidence_refs",
                errors,
            )

    trace = manifest.get("traceability", {})
    if isinstance(trace, dict):
        for group_name in ("b_commitments", "u_commitments", "k_commitments", "v_scenarios", "hs_borrowings"):
            items = trace.get(group_name, [])
            if not isinstance(items, list):
                continue
            for entry in items:
                if not isinstance(entry, dict):
                    continue
                eid = entry.get("id", "?")
                for ref_field in ("related_evidence_refs", "completion_evidence_refs"):
                    _scan_value_for_forbidden(
                        entry.get(ref_field, []),
                        f"traceability.{group_name}[{eid}].{ref_field}",
                        errors,
                    )
                if group_name == "hs_borrowings":
                    if entry.get("effect_status") != "not_claimed":
                        errors.append(f"V123.c: {eid}.effect_status must be 'not_claimed'")
                    for ref in entry.get("hsf_refs", []):
                        if ref in ("HSP01", "HSF01", "HSF15"):
                            errors.append(f"V123.c: {eid} must not cite paper/README/demo {ref} in hsf_refs")

    # 2. Historical unauthorized research run must be explicitly marked in the ledger
    #    ONLY as 授权外研究动作 (unauthorized_research_action), never as verified evidence.
    has_demo_entry = "harness2/demo.py" in ledger_text
    has_unauth_marker = "授权外研究动作" in ledger_text
    if not (has_demo_entry and has_unauth_marker):
        errors.append(
            "V123.c: docs/implementation-ledger.md must record the historical harness2/demo.py run "
            "explicitly as 授权外研究动作 (unauthorized_research_action)"
        )
    else:
        for lineno, line in enumerate(ledger_text.splitlines(), 1):
            if "harness2/demo.py" in line and "授权外研究动作" not in line and "HSF15" not in line:
                errors.append(
                    f"V123.c: docs/implementation-ledger.md:{lineno} cites harness2/demo.py outside "
                    "an explicit 授权外研究动作 / HSF15 positioning entry"
                )

    # 3. Scan default glob-registered artifacts (fail-closed if empty when no
    #    --artifact is supplied) plus any explicitly supplied artifact paths.
    if extra_artifact_paths:
        scan_paths: list[Path] = list(extra_artifact_paths)
        if (repo_root / globs_rel).is_file():
            seen = {p.resolve() for p in scan_paths if p.exists()}
            for candidate in _discover_default_scan_paths(repo_root, globs_rel, errors):
                resolved = candidate.resolve()
                if resolved not in seen:
                    seen.add(resolved)
                    scan_paths.append(candidate)
    else:
        prior_error_count = len(errors)
        scan_paths = _discover_default_scan_paths(repo_root, globs_rel, errors)
        if not scan_paths and len(errors) == prior_error_count:
            errors.append(
                f"V123.c: default scan matched 0 files from {globs_rel}; fail-closed on empty scan set"
            )

    resolved_root = repo_root.resolve()
    scanned_artifacts: list[str] = []
    for artifact in scan_paths:
        if not artifact.is_file():
            errors.append(f"V123.c: artifact path not found: {artifact}")
            continue
        try:
            display_path = artifact.resolve(strict=True).relative_to(resolved_root).as_posix()
        except (OSError, ValueError):
            display_path = str(artifact)
        scanned_artifacts.append(display_path)
        if artifact.suffix == ".json":
            try:
                parsed = _load_json_strict(artifact)
            except Exception as exc:
                errors.append(f"V123.c: invalid JSON artifact {artifact}: {exc}")
                continue
            _scan_value_for_forbidden(parsed, str(artifact), errors)
        else:
            raw = artifact.read_text(encoding="utf-8", errors="replace")
            _scan_value_for_forbidden(raw, str(artifact), errors)

    return scanned_artifacts


def run_v123_check(
    repo_root: Path,
    manifest_rel: str = "reports/support-scope.json",
    ledger_rel: str = "docs/implementation-ledger.md",
    redistribution_manifest_path: Path | None = None,
    extra_artifact_paths: list[Path] | None = None,
) -> dict[str, Any]:
    errors: list[str] = []
    manifest_path = repo_root / manifest_rel
    ledger_path = repo_root / ledger_rel
    if not manifest_path.is_file():
        return {"v123_valid": False, "errors": [f"missing manifest {manifest_path}"]}
    if not ledger_path.is_file():
        return {"v123_valid": False, "errors": [f"missing ledger {ledger_path}"]}
    try:
        manifest = _load_json_strict(manifest_path)
    except Exception as exc:
        return {"v123_valid": False, "errors": [f"invalid manifest JSON: {exc}"]}
    ledger_text = ledger_path.read_text(encoding="utf-8")

    redistribution_manifest: dict[str, Any] | None = None
    if redistribution_manifest_path is not None:
        if not redistribution_manifest_path.is_file():
            errors.append(f"V123.b: redistribution manifest not found: {redistribution_manifest_path}")
        else:
            try:
                redistribution_manifest = _load_json_strict(redistribution_manifest_path)
            except Exception as exc:
                errors.append(f"V123.b: invalid redistribution manifest JSON: {exc}")

    check_v123a(manifest, ledger_text, redistribution_manifest, errors)
    check_v123b(repo_root, manifest, redistribution_manifest, errors)
    scanned_artifacts = check_v123c(repo_root, manifest, ledger_text, extra_artifact_paths or [], errors)
    return {
        "v123_valid": len(errors) == 0,
        "harness2_commit": HARNESS2_COMMIT,
        "project_license_sha256": PROJECT_LICENSE_SHA256,
        "hs_count": len(EXPECTED_HS_IDS),
        "hsf_count": len(EXPECTED_HSF) + 1,
        "scanned_artifact_count": len(scanned_artifacts),
        "scanned_artifacts": scanned_artifacts,
        "errors": errors,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Validate V123.a / V123.b / V123.c Harness² provenance, license, and evidence boundaries.")
    parser.add_argument("--repo-root", default=".", help="Repository root directory")
    parser.add_argument("--manifest", default="reports/support-scope.json", help="Relative manifest path")
    parser.add_argument("--ledger", default="docs/implementation-ledger.md", help="Relative ledger path")
    parser.add_argument("--redistribution-manifest", default=None, help="Optional JSON manifest of copied/adapted files and NOTICE checks")
    parser.add_argument("--artifact", action="append", default=[], help="Optional extra eval/threshold/report artifact to scan for V123.c")
    args = parser.parse_args(argv)
    result = run_v123_check(
        Path(args.repo_root).resolve(),
        manifest_rel=args.manifest,
        ledger_rel=args.ledger,
        redistribution_manifest_path=Path(args.redistribution_manifest).resolve() if args.redistribution_manifest else None,
        extra_artifact_paths=[Path(p).resolve() for p in args.artifact],
    )
    print(json.dumps(result, indent=2, ensure_ascii=False))
    return 0 if result["v123_valid"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
