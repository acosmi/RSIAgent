#!/usr/bin/env python3
"""Fail-closed verifier for the signed rsia-v1.0.1-kernel release and completion ledger.

Implements two verification phases for plan v4.7 §18.10 release-bound re-verification:
  - --phase tag:
      (1) Verify the signed annotated Git tag with real `git tag -v`, confirm the tag
          object headers match the requested tag name and commit S, and extract the
          signed annotation text.
      (2) Verify the tag annotation carries exactly one `ci_run <id> head_sha <S>` line
          matching S and that the corresponding CI run succeeded on head_sha == S
          (including the `verify` job and `Quality gate` step when job metadata is present).
      (3) Verify the tag annotation carries at least one `asset <filename> sha256 <hex>`
          line with unique safe basenames and that the GitHub Release (or supplied offline
          assets directory / release manifest) contains the exact same asset set with
          byte-for-byte SHA-256 equality.
  - --phase complete:
      Runs all `--phase tag` checks, plus:
      (4) Verify tag commit S is a strict ancestor of completion commit S' (default HEAD).
      (5) Verify `reports/support-scope.json` and `reports/evidence-missing.json` at S':
          - The 24 historical records from the 5 immutable first-parent merge commits
            (17 carrying `supersedes`) remain present and unchanged relative to commit S.
          - Exactly 17 complete-schema `<orig_id>_rerun_v101` records exist (0 missing,
            0 extra), conforming to the closed rsia.support_scope.v2 key set, linked via
            `completes: ["<orig_id>"]`, bound to `source_sha == S`, `exit_code == 0`,
            `plan_recheck == "not_affected"`, verified tag assets, and matching
            `release_asset:<tag>` entries in `reports/evidence-missing.json`.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import tomllib
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

try:
    import check_support_scope as css
    import signer_registry
except ImportError:  # pragma: no cover - when imported as scripts.verify_v101_release
    from scripts import check_support_scope as css
    from scripts import signer_registry

REPORT_SCHEMA_VERSION = "rsia.v101_release_verification.v1"
DEFAULT_TAG = "rsia-v1.0.1-kernel"
DEFAULT_GITHUB_REPO = "openwrok/RSIAgent"
SUPPORT_SCOPE_REL = "reports/support-scope.json"
EVIDENCE_MISSING_REL = "reports/evidence-missing.json"
RERUN_LOG_PREFIX = "out/a0a-v101/"
RERUN_ID_SUFFIX = "_rerun_v101"

# Exact 5 immutable first-parent merge commits defining the 24-record cohort (17 carrying supersedes).
R24_MERGE_COMMITS = frozenset({
    "4f4dc6a2bd6a202e527b51bd5de3d629cca41b4b",
    "d8849117c9c22f92bf7e3230600a176e55584046",
    "b88367b6a6e4c7fe8ab3feb05f27c0b7835c8207",
    "dd5907f2d824e132c4348ec388bf47a87b69050a",
    "1d3e466051f8524b0cf8fcaebed6dd1c74d27a70",
})
EXPECTED_R24_COUNT = 24
EXPECTED_R24_SUPERSEDES_COUNT = 17

TAG_NAME_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*$")
GITHUB_REPO_RE = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$")
ASSET_BASENAME_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*$")
CI_RUN_PREFIX_RE = re.compile(r"^ci_run(?:\s|$|:)", re.IGNORECASE)
ASSET_PREFIX_RE = re.compile(r"^asset(?:\s|$|:)", re.IGNORECASE)
CI_RUN_LINE_RE = re.compile(r"^ci_run\s+([1-9][0-9]*)\s+head_sha\s+([0-9a-f]{40})$")
ASSET_LINE_RE = re.compile(r"^asset\s+(\S+)\s+sha256\s+([0-9a-f]{64})$")
AVAILABILITY_RELEASE_ASSET_RE = re.compile(r"^release_asset:[A-Za-z0-9._-]+$")
EVIDENCE_ID_RE = re.compile(r"^[A-Za-z0-9_.-]+$")

MISSING_ENTRY_KEYS_ALLOWED = frozenset(css.MISSING_ENTRY_KEYS) | {"availability"}
MISSING_ENTRY_REQUIRED = MISSING_ENTRY_KEYS_ALLOWED - {"unknown_reason", "availability"}
REQUIRED_RERUN_TEXT_FIELDS = ("description", "actual_result", "scope", "risk", "rollback")
GIT_REDIRECT_ENV_VARS = frozenset({
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_SUPER_PREFIX",
})


class VerificationError(Exception):
    """Fail-closed verification error."""


@dataclass
class VerificationReport:
    phase: str
    tag: str
    valid: bool = True
    tag_commit: str | None = None
    complete_commit: str | None = None
    ci_run: dict[str, Any] | None = None
    assets: dict[str, Any] | None = None
    complete_checks: dict[str, Any] | None = None
    errors: list[str] = field(default_factory=list)

    def fail(self, message: str) -> None:
        self.valid = False
        self.errors.append(message)

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": REPORT_SCHEMA_VERSION,
            "valid": self.valid and not self.errors,
            "phase": self.phase,
            "tag": self.tag,
            "tag_commit": self.tag_commit,
            "complete_commit": self.complete_commit,
            "ci_run": self.ci_run,
            "assets": self.assets,
            "complete_checks": self.complete_checks,
            "errors": self.errors,
        }


def _sanitized_git_env() -> dict[str, str]:
    env = {k: v for k, v in os.environ.items() if k not in GIT_REDIRECT_ENV_VARS}
    env["GIT_TERMINAL_PROMPT"] = "0"
    env["GIT_OPTIONAL_LOCKS"] = "0"
    env["GIT_NO_REPLACE_OBJECTS"] = "1"
    return env


def _run_git(repo_root: Path, args: list[str], *, text: bool = True) -> subprocess.CompletedProcess[Any]:
    try:
        return subprocess.run(
            ["git", "-C", str(repo_root), *args],
            env=_sanitized_git_env(),
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=text,
            check=False,
        )
    except OSError as exc:
        raise VerificationError(f"failed to execute git {' '.join(args)}: {exc}") from exc


def _run_gh(args: list[str], *, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
    try:
        return subprocess.run(
            ["gh", *args],
            cwd=str(cwd) if cwd is not None else None,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            check=False,
        )
    except OSError as exc:
        raise VerificationError(f"failed to execute gh {' '.join(args)}: {exc}") from exc


def _sha256_bytes(raw: bytes) -> str:
    return hashlib.sha256(raw).hexdigest()


def _sha256_file(path: Path) -> tuple[str, int]:
    digest = hashlib.sha256()
    total = 0
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
            total += len(chunk)
    return digest.hexdigest(), total


def _read_regular_file_bytes(path: Path, what: str) -> bytes:
    if path.is_symlink() or not path.exists() or not path.is_file():
        raise VerificationError(f"{what} must be an existing regular non-symlink file: {path}")
    try:
        return path.read_bytes()
    except OSError as exc:
        raise VerificationError(f"unable to read {what} {path}: {exc}") from exc


def _load_strict_json_bytes(raw: bytes, what: str) -> Any:
    try:
        return css.load_json_strict(raw.decode("utf-8"))
    except (UnicodeError, css.CheckerError) as exc:
        raise VerificationError(f"{what}: {exc}") from exc


def _validate_tag_name(tag: str) -> str:
    if not isinstance(tag, str) or not TAG_NAME_RE.fullmatch(tag) or ".." in tag:
        raise VerificationError(f"invalid tag name: {tag!r}")
    return tag


def _validate_github_repo(github_repo: str) -> str:
    if not isinstance(github_repo, str) or not GITHUB_REPO_RE.fullmatch(github_repo) or ".." in github_repo:
        raise VerificationError(f"invalid GitHub repository slug: {github_repo!r}")
    return github_repo


def _validate_asset_basename(name: Any, what: str) -> str:
    if not isinstance(name, str) or not ASSET_BASENAME_RE.fullmatch(name) or ".." in name:
        raise VerificationError(f"{what}: invalid asset basename {name!r}")
    return name


def _is_exact_int(value: Any) -> bool:
    return type(value) is int


def _resolve_commit(repo_root: Path, ref: str, what: str) -> str:
    if not isinstance(ref, str) or not ref or ref.startswith("-"):
        raise VerificationError(f"{what}: invalid git commit ref {ref!r}")
    proc = _run_git(repo_root, ["rev-parse", "--verify", f"{ref}^{{commit}}"])
    if proc.returncode != 0:
        detail = proc.stderr.strip() or proc.stdout.strip() or f"exit {proc.returncode}"
        raise VerificationError(f"{what}: unable to resolve commit {ref!r}: {detail}")
    sha = proc.stdout.strip()
    if not css.HEX40.fullmatch(sha):
        raise VerificationError(f"{what}: resolved non-40-hex commit {sha!r}")
    return sha


def _git_ls_tree_mode(repo_root: Path, commit: str, rel_path: str) -> str | None:
    proc = _run_git(repo_root, ["ls-tree", commit, "--", rel_path])
    if proc.returncode != 0:
        detail = proc.stderr.strip() or f"exit {proc.returncode}"
        raise VerificationError(f"git ls-tree failed for {commit}:{rel_path}: {detail}")
    lines = [line for line in proc.stdout.splitlines() if line]
    if not lines:
        return None
    if len(lines) != 1:
        raise VerificationError(f"unexpected multi-entry ls-tree output for {commit}:{rel_path}")
    header, _, path_part = lines[0].partition("\t")
    if path_part != rel_path:
        return None
    parts = header.split()
    if len(parts) != 3 or parts[1] != "blob":
        return None
    return parts[0]


def _git_read_regular_blob(repo_root: Path, commit: str, rel_path: str, what: str) -> bytes:
    try:
        norm = css.safe_relative(rel_path, what)
    except css.CheckerError as exc:
        raise VerificationError(str(exc)) from exc
    mode = _git_ls_tree_mode(repo_root, commit, norm)
    if mode not in ("100644", "100755"):
        raise VerificationError(f"{what}: {norm!r} is missing or not a regular file blob at commit {commit}")
    proc = _run_git(repo_root, ["show", f"{commit}:{norm}"], text=False)
    if proc.returncode != 0:
        detail = proc.stderr.decode("utf-8", errors="replace").strip() or f"exit {proc.returncode}"
        raise VerificationError(f"{what}: git show {commit}:{norm} failed: {detail}")
    return proc.stdout


def _verify_signed_tag(repo_root: Path, tag: str) -> tuple[str, str]:
    """Verify signed annotated tag with real `git tag -v` and return (tag_commit_S, annotation_text)."""
    ref = f"refs/tags/{tag}"
    type_proc = _run_git(repo_root, ["cat-file", "-t", ref])
    if type_proc.returncode != 0:
        detail = type_proc.stderr.strip() or f"exit {type_proc.returncode}"
        raise VerificationError(f"tag {tag!r} does not exist: {detail}")
    obj_type = type_proc.stdout.strip()
    if obj_type != "tag":
        raise VerificationError(f"tag {tag!r} is a {obj_type!r} object, not a signed annotated tag")

    # Production fail-closed signature check: always execute real `git tag -v`, trusting only the
    # signer registry committed at the tagged commit.
    tag_commit = _resolve_commit(repo_root, ref, f"tag {tag!r}")
    try:
        verify_proc = signer_registry.verify_signature(repo_root, ["tag", "-v", "--", tag], tag_commit)
    except signer_registry.SignerRegistryError as exc:
        raise VerificationError(f"git tag -v {tag!r} refused: {exc}") from exc
    if verify_proc.returncode != 0:
        detail = (verify_proc.stderr or verify_proc.stdout).decode("utf-8", errors="replace").strip()
        raise VerificationError(f"git tag -v {tag!r} failed: {detail or f'exit {verify_proc.returncode}'}")

    sig_proc = _run_git(repo_root, ["for-each-ref", "--format=%(contents:signature)", ref])
    if sig_proc.returncode != 0:
        detail = sig_proc.stderr.strip() or f"exit {sig_proc.returncode}"
        raise VerificationError(f"failed to inspect tag signature for {tag!r}: {detail}")
    sig_raw = sig_proc.stdout
    if sig_raw.endswith("\n"):
        sig_raw = sig_raw[:-1]
    if not sig_raw.strip():
        raise VerificationError(f"tag {tag!r} carries no cryptographic signature payload")

    raw_proc = _run_git(repo_root, ["cat-file", "tag", ref])
    if raw_proc.returncode != 0:
        detail = raw_proc.stderr.strip() or f"exit {raw_proc.returncode}"
        raise VerificationError(f"git cat-file tag {tag!r} failed: {detail}")
    raw_tag = raw_proc.stdout
    header_block, sep, body_with_sig = raw_tag.partition("\n\n")
    if not sep:
        raise VerificationError(f"tag {tag!r} object has no annotation body")

    headers: dict[str, str] = {}
    for line in header_block.splitlines():
        key, space, value = line.partition(" ")
        if not space:
            raise VerificationError(f"tag {tag!r} contains malformed header line: {line!r}")
        if key in headers:
            raise VerificationError(f"tag {tag!r} contains duplicate header {key!r}")
        headers[key] = value

    if headers.get("type") != "commit":
        raise VerificationError(f"tag {tag!r} target header type must be 'commit', got {headers.get('type')!r}")
    if headers.get("object") != tag_commit:
        raise VerificationError(
            f"tag {tag!r} target header object {headers.get('object')!r} differs from resolved commit {tag_commit!r}"
        )
    if headers.get("tag") != tag:
        raise VerificationError(
            f"tag {tag!r} signed object header tag {headers.get('tag')!r} does not match ref name {tag!r}"
        )

    sig_suffix = sig_raw.rstrip("\n") + "\n"
    sig_bare = sig_raw.rstrip("\n")
    if body_with_sig.endswith(sig_raw):
        annotation = body_with_sig[: len(body_with_sig) - len(sig_raw)]
    elif body_with_sig.endswith(sig_suffix):
        annotation = body_with_sig[: len(body_with_sig) - len(sig_suffix)]
    elif body_with_sig.endswith(sig_bare):
        annotation = body_with_sig[: len(body_with_sig) - len(sig_bare)]
    else:
        raise VerificationError(f"tag {tag!r} signature payload does not match trailing signed tag bytes")
    return tag_commit, annotation


def parse_tag_annotation(annotation: str) -> tuple[int, str, dict[str, str]]:
    """Parse `ci_run <id> head_sha <sha>` and `asset <filename> sha256 <hex>` directives strictly."""
    ci_runs: list[tuple[int, str]] = []
    assets: dict[str, str] = {}
    errors: list[str] = []

    for lineno, raw_line in enumerate(annotation.splitlines(), start=1):
        stripped = raw_line.strip()
        if not stripped:
            continue
        if CI_RUN_PREFIX_RE.match(stripped):
            match = CI_RUN_LINE_RE.fullmatch(stripped)
            if match is None:
                errors.append(
                    f"tag annotation line {lineno}: malformed ci_run directive {raw_line!r}; "
                    "expected 'ci_run <positive-int-id> head_sha <40-lower-hex>'"
                )
                continue
            ci_runs.append((int(match.group(1)), match.group(2)))
        elif ASSET_PREFIX_RE.match(stripped):
            match = ASSET_LINE_RE.fullmatch(stripped)
            if match is None:
                errors.append(
                    f"tag annotation line {lineno}: malformed asset directive {raw_line!r}; "
                    "expected 'asset <safe-basename> sha256 <64-lower-hex>'"
                )
                continue
            filename, digest = match.group(1), match.group(2)
            try:
                _validate_asset_basename(filename, f"tag annotation line {lineno}")
            except VerificationError as exc:
                errors.append(str(exc))
                continue
            if filename in assets:
                errors.append(f"tag annotation line {lineno}: duplicate asset {filename!r}")
                continue
            assets[filename] = digest

    if len(ci_runs) == 0:
        errors.append("tag annotation is missing required 'ci_run <id> head_sha <sha>' line")
    elif len(ci_runs) > 1:
        errors.append(f"tag annotation must contain exactly one ci_run line, found {len(ci_runs)}")

    if not assets:
        errors.append("tag annotation must list at least one 'asset <filename> sha256 <hex>' line")

    if errors:
        raise VerificationError("; ".join(errors))

    return ci_runs[0][0], ci_runs[0][1], assets


def _fetch_live_ci_run(github_repo: str, run_id: int) -> dict[str, Any]:
    run_proc = _run_gh(["api", f"repos/{github_repo}/actions/runs/{run_id}"])
    if run_proc.returncode != 0:
        detail = run_proc.stderr.strip() or run_proc.stdout.strip() or f"exit {run_proc.returncode}"
        raise VerificationError(f"gh api failed fetching CI run {run_id}: {detail}")
    run_data = _load_strict_json_bytes(run_proc.stdout.encode("utf-8"), f"CI run {run_id} response")
    if not isinstance(run_data, dict):
        raise VerificationError(f"CI run {run_id} API response must be a JSON object")

    jobs: list[dict[str, Any]] = []
    page = 1
    while True:
        jobs_proc = _run_gh(["api", f"repos/{github_repo}/actions/runs/{run_id}/jobs?per_page=100&page={page}"])
        if jobs_proc.returncode != 0:
            detail = jobs_proc.stderr.strip() or jobs_proc.stdout.strip() or f"exit {jobs_proc.returncode}"
            raise VerificationError(f"gh api failed fetching jobs for CI run {run_id} page {page}: {detail}")
        payload = _load_strict_json_bytes(jobs_proc.stdout.encode("utf-8"), f"CI run {run_id} jobs page {page}")
        if not isinstance(payload, dict) or not isinstance(payload.get("jobs"), list):
            raise VerificationError(f"CI run {run_id} jobs API response has invalid structure")
        page_jobs = payload["jobs"]
        jobs.extend(page_jobs)
        total_count = payload.get("total_count")
        if not page_jobs or (type(total_count) is int and len(jobs) >= total_count) or len(page_jobs) < 100:
            break
        page += 1

    merged = dict(run_data)
    merged["jobs"] = jobs
    return merged


def _verify_ci_run(
    *,
    expected_run_id: int,
    expected_head_sha: str,
    ci_run_json: Path | None,
    github_repo: str,
) -> dict[str, Any]:
    if ci_run_json is not None:
        raw = _read_regular_file_bytes(ci_run_json, "CI run metadata JSON")
        data = _load_strict_json_bytes(raw, "CI run metadata JSON")
        source = "file"
    else:
        data = _fetch_live_ci_run(github_repo, expected_run_id)
        source = "gh"

    if not isinstance(data, dict):
        raise VerificationError("CI run metadata must be a JSON object")

    run_id = data.get("id")
    if not _is_exact_int(run_id) or run_id != expected_run_id:
        raise VerificationError(f"CI run id mismatch: expected {expected_run_id}, got {run_id!r}")

    head_sha = data.get("head_sha")
    if not isinstance(head_sha, str) or not css.HEX40.fullmatch(head_sha):
        raise VerificationError(f"CI run head_sha must be lowercase 40-hex, got {head_sha!r}")
    if head_sha != expected_head_sha:
        raise VerificationError(f"CI run head_sha {head_sha} does not match tag commit {expected_head_sha}")

    status = data.get("status")
    conclusion = data.get("conclusion")
    if status != "completed":
        raise VerificationError(f"CI run {run_id} status must be 'completed', got {status!r}")
    if conclusion != "success":
        raise VerificationError(f"CI run {run_id} conclusion must be 'success', got {conclusion!r}")

    verify_job_conclusion: str | None = None
    quality_gate_conclusion: str | None = None
    if "jobs" in data:
        jobs = data["jobs"]
        if not isinstance(jobs, list) or not jobs or any(not isinstance(item, dict) for item in jobs):
            raise VerificationError(f"CI run {run_id} jobs metadata must be a non-empty array of job objects")
        verify_jobs = [job for job in jobs if job.get("name") == "verify"]
        if len(verify_jobs) != 1:
            raise VerificationError(f"CI run {run_id} must contain exactly one 'verify' job, found {len(verify_jobs)}")
        verify_job = verify_jobs[0]
        if verify_job.get("status") != "completed":
            raise VerificationError(
                f"CI run {run_id} 'verify' job status must be 'completed', got {verify_job.get('status')!r}"
            )
        verify_job_conclusion = verify_job.get("conclusion")
        if verify_job_conclusion != "success":
            raise VerificationError(
                f"CI run {run_id} 'verify' job conclusion must be 'success', got {verify_job_conclusion!r}"
            )
        if "steps" in verify_job:
            steps = verify_job["steps"]
            if not isinstance(steps, list) or not steps or any(not isinstance(item, dict) for item in steps):
                raise VerificationError(f"CI run {run_id} 'verify' job steps must be a non-empty array of step objects")
            qg_steps = [step for step in steps if step.get("name") == "Quality gate"]
            if len(qg_steps) != 1:
                raise VerificationError(
                    f"CI run {run_id} 'verify' job must contain exactly one 'Quality gate' step, found {len(qg_steps)}"
                )
            qg_step = qg_steps[0]
            if qg_step.get("status") != "completed":
                raise VerificationError(
                    f"CI run {run_id} 'Quality gate' step status must be 'completed', got {qg_step.get('status')!r}"
                )
            quality_gate_conclusion = qg_step.get("conclusion")
            if quality_gate_conclusion != "success":
                raise VerificationError(
                    f"CI run {run_id} 'Quality gate' step conclusion must be 'success', got {quality_gate_conclusion!r}"
                )

    return {
        "id": run_id,
        "head_sha": head_sha,
        "status": status,
        "conclusion": conclusion,
        "verify_job_conclusion": verify_job_conclusion,
        "quality_gate_conclusion": quality_gate_conclusion,
        "source": source,
    }


def _verify_assets_from_dir(assets_dir: Path, annotated_assets: dict[str, str]) -> dict[str, int]:
    if assets_dir.is_symlink() or not assets_dir.exists() or not assets_dir.is_dir():
        raise VerificationError(f"release assets directory must be an existing non-symlink directory: {assets_dir}")

    observed_digests: dict[str, str] = {}
    observed_sizes: dict[str, int] = {}
    for entry in sorted(assets_dir.iterdir(), key=lambda p: p.name):
        if entry.is_symlink() or not entry.is_file():
            raise VerificationError(f"release assets directory contains symlink or non-regular entry: {entry.name!r}")
        name = _validate_asset_basename(entry.name, "release assets directory")
        digest, size = _sha256_file(entry)
        observed_digests[name] = digest
        observed_sizes[name] = size

    _assert_asset_sets_match(annotated_assets, observed_digests, "release assets directory")
    return observed_sizes


def _verify_assets_from_manifest(
    manifest_path: Path,
    tag: str,
    annotated_assets: dict[str, str],
) -> dict[str, int]:
    raw = _read_regular_file_bytes(manifest_path, "release manifest JSON")
    data = _load_strict_json_bytes(raw, "release manifest JSON")
    if not isinstance(data, dict):
        raise VerificationError("release manifest JSON must be an object")
    if "tag_name" in data and data["tag_name"] != tag:
        raise VerificationError(f"release manifest tag_name {data['tag_name']!r} differs from expected tag {tag!r}")
    if "draft" in data and data["draft"] is not False:
        raise VerificationError(f"release manifest draft must be false, got {data['draft']!r}")
    assets = data.get("assets")
    if not isinstance(assets, list):
        raise VerificationError("release manifest JSON must contain an 'assets' array")

    observed_digests: dict[str, str] = {}
    observed_sizes: dict[str, int] = {}
    for index, item in enumerate(assets):
        what = f"release manifest assets[{index}]"
        if not isinstance(item, dict):
            raise VerificationError(f"{what} must be an object")
        name = _validate_asset_basename(item.get("name"), what)
        if name in observed_digests:
            raise VerificationError(f"{what}: duplicate asset name {name!r}")
        digest = item.get("sha256")
        if not isinstance(digest, str) or not css.HEX64.fullmatch(digest):
            raise VerificationError(f"{what}: sha256 must be lowercase 64-hex, got {digest!r}")
        size = item.get("size")
        if not _is_exact_int(size) or size < 0:
            raise VerificationError(f"{what}: size must be a non-negative integer, got {size!r}")
        observed_digests[name] = digest
        observed_sizes[name] = size

    _assert_asset_sets_match(annotated_assets, observed_digests, "release manifest")
    return observed_sizes


def _verify_assets_from_gh(github_repo: str, tag: str, annotated_assets: dict[str, str]) -> dict[str, int]:
    rel_proc = _run_gh(["api", f"repos/{github_repo}/releases/tags/{tag}"])
    if rel_proc.returncode != 0:
        detail = rel_proc.stderr.strip() or rel_proc.stdout.strip() or f"exit {rel_proc.returncode}"
        raise VerificationError(f"gh api failed fetching release for tag {tag!r}: {detail}")
    release = _load_strict_json_bytes(rel_proc.stdout.encode("utf-8"), f"GitHub release {tag}")
    if not isinstance(release, dict):
        raise VerificationError(f"GitHub release {tag!r} response must be a JSON object")
    if release.get("tag_name") != tag:
        raise VerificationError(f"GitHub release tag_name {release.get('tag_name')!r} differs from {tag!r}")
    if release.get("draft") is not False:
        raise VerificationError(f"GitHub release {tag!r} must be published (draft=false), got {release.get('draft')!r}")
    release_id = release.get("id")
    if not _is_exact_int(release_id):
        raise VerificationError(f"GitHub release {tag!r} has invalid id {release_id!r}")

    api_assets: list[dict[str, Any]] = []
    page = 1
    while True:
        assets_proc = _run_gh(["api", f"repos/{github_repo}/releases/{release_id}/assets?per_page=100&page={page}"])
        if assets_proc.returncode != 0:
            detail = assets_proc.stderr.strip() or assets_proc.stdout.strip() or f"exit {assets_proc.returncode}"
            raise VerificationError(f"gh api failed fetching release assets page {page}: {detail}")
        page_items = _load_strict_json_bytes(assets_proc.stdout.encode("utf-8"), f"GitHub release assets page {page}")
        if not isinstance(page_items, list):
            raise VerificationError("GitHub release assets response must be an array")
        api_assets.extend(page_items)
        if len(page_items) < 100:
            break
        page += 1

    api_sizes: dict[str, int] = {}
    for index, item in enumerate(api_assets):
        what = f"GitHub release assets[{index}]"
        if not isinstance(item, dict):
            raise VerificationError(f"{what} must be an object")
        name = _validate_asset_basename(item.get("name"), what)
        if name in api_sizes:
            raise VerificationError(f"{what}: duplicate release asset {name!r}")
        size = item.get("size")
        if not _is_exact_int(size) or size < 0:
            raise VerificationError(f"{what}: invalid asset size {size!r}")
        api_sizes[name] = size

    missing_api = sorted(set(annotated_assets) - set(api_sizes))
    extra_api = sorted(set(api_sizes) - set(annotated_assets))
    if missing_api or extra_api:
        raise VerificationError(
            f"GitHub release assets mismatch tag annotation: missing={missing_api} extra={extra_api}"
        )

    with tempfile.TemporaryDirectory(prefix="rsia-v101-release-assets-") as tmp:
        tmp_dir = Path(tmp)
        dl_proc = _run_gh(["release", "download", tag, "--repo", github_repo, "--dir", str(tmp_dir)])
        if dl_proc.returncode != 0:
            detail = dl_proc.stderr.strip() or dl_proc.stdout.strip() or f"exit {dl_proc.returncode}"
            raise VerificationError(f"gh release download {tag!r} failed: {detail}")
        downloaded_sizes = _verify_assets_from_dir(tmp_dir, annotated_assets)
        for name, size in downloaded_sizes.items():
            if size != api_sizes[name]:
                raise VerificationError(
                    f"downloaded asset {name!r} byte length {size} differs from GitHub API size {api_sizes[name]}"
                )
        return downloaded_sizes


def _assert_asset_sets_match(
    annotated_assets: dict[str, str],
    observed_digests: dict[str, str],
    source_label: str,
) -> None:
    missing = sorted(set(annotated_assets) - set(observed_digests))
    extra = sorted(set(observed_digests) - set(annotated_assets))
    errors: list[str] = []
    if missing:
        errors.append(f"{source_label} is missing annotated asset(s): {missing}")
    if extra:
        errors.append(f"{source_label} has unannotated extra asset(s): {extra}")
    for name in sorted(set(annotated_assets) & set(observed_digests)):
        if observed_digests[name] != annotated_assets[name]:
            errors.append(
                f"{source_label} asset {name!r} SHA-256 mismatch: "
                f"expected={annotated_assets[name]} actual={observed_digests[name]}"
            )
    if errors:
        raise VerificationError("; ".join(errors))


def _workspace_packages_at_commit(repo_root: Path, commit: str) -> dict[str, tuple[Path, dict[str, Any]]]:
    raw_root = _git_read_regular_blob(repo_root, commit, "Cargo.toml", "workspace Cargo.toml")
    try:
        workspace = tomllib.loads(raw_root.decode("utf-8"))
    except (UnicodeError, tomllib.TOMLDecodeError) as exc:
        raise VerificationError(f"workspace Cargo.toml at {commit} is invalid: {exc}") from exc
    table = workspace.get("workspace")
    if not isinstance(table, dict):
        raise VerificationError(f"workspace Cargo.toml at {commit} has no workspace table")
    members = table.get("members")
    if not isinstance(members, list) or not members:
        raise VerificationError(f"workspace Cargo.toml at {commit} has no explicit members")
    result: dict[str, tuple[Path, dict[str, Any]]] = {}
    seen: set[str] = set()
    for member in members:
        try:
            rel = css.safe_relative(member, "workspace member")
        except css.CheckerError as exc:
            raise VerificationError(str(exc)) from exc
        if rel in seen:
            raise VerificationError(f"workspace Cargo.toml at {commit} has duplicate member {rel!r}")
        seen.add(rel)
        raw_member = _git_read_regular_blob(repo_root, commit, f"{rel}/Cargo.toml", f"member Cargo.toml {rel}")
        try:
            data = tomllib.loads(raw_member.decode("utf-8"))
        except (UnicodeError, tomllib.TOMLDecodeError) as exc:
            raise VerificationError(f"member Cargo.toml {rel} at {commit} is invalid: {exc}") from exc
        package = data.get("package")
        name = package.get("name") if isinstance(package, dict) else None
        if not isinstance(name, str) or not css.IDENT_RE.fullmatch(name) or name in result:
            raise VerificationError(f"invalid or duplicate package name in {rel}/Cargo.toml at {commit}")
        result[name] = (Path(rel), data)
    return result


def _resolve_cargo_target_at_commit(
    repo_root: Path,
    commit: str,
    command: Any,
    packages: dict[str, tuple[Path, dict[str, Any]]],
) -> str:
    if not isinstance(command, str):
        raise VerificationError("command must be a string")
    tokens = command.split()
    if len(tokens) != 8 or tokens[:5] != ["cargo", "test", "--locked", "--offline", "-p"]:
        raise VerificationError(f"command is outside single-target cargo test grammar: {command!r}")
    package, mode, target = tokens[5], tokens[6], tokens[7]
    if package not in packages:
        raise VerificationError(f"command names undeclared workspace package {package!r}")
    member, cargo = packages[package]
    if mode == "--test":
        if not css.IDENT_RE.fullmatch(target):
            raise VerificationError(f"integration target name is invalid: {target!r}")
        explicit = {
            item.get("name"): item.get("path", f"tests/{item.get('name')}.rs")
            for item in cargo.get("test", [])
            if isinstance(item, dict)
        }
        if cargo.get("package", {}).get("autotests", True):
            rel = explicit.get(target, f"tests/{target}.rs")
        elif target in explicit:
            rel = explicit[target]
        else:
            raise VerificationError(f"integration target {target!r} is not declared")
        try:
            full = (member / css.safe_relative(rel, "test target path")).as_posix()
        except css.CheckerError as exc:
            raise VerificationError(str(exc)) from exc
    elif mode == "--lib":
        if not target.endswith("::tests"):
            raise VerificationError("--lib filter must end in ::tests")
        module = target[:-7]
        if not module or any(not css.IDENT_RE.fullmatch(part) for part in module.split("::")):
            raise VerificationError("--lib module filter is invalid")
        lib_rel = cargo.get("lib", {}).get("path", "src/lib.rs")
        try:
            lib_path = (member / css.safe_relative(lib_rel, "lib target path")).as_posix()
        except css.CheckerError as exc:
            raise VerificationError(str(exc)) from exc
        lib_text = _git_read_regular_blob(repo_root, commit, lib_path, "crate lib target").decode("utf-8")
        first = module.split("::", 1)[0]
        if f"mod {first};" not in lib_text:
            raise VerificationError(f"module {first!r} is not declared by {package}")
        full = (member / "src" / (module.replace("::", "/") + ".rs")).as_posix()
    else:
        raise VerificationError("command must contain exactly one --test or --lib target")

    if _git_ls_tree_mode(repo_root, commit, full) not in ("100644", "100755"):
        raise VerificationError(f"resolved cargo test target {full!r} does not exist at commit {commit}")
    return full


def _collect_records(manifest: Any, what: str) -> tuple[dict[str, tuple[str, dict[str, Any]]], dict[str, list[str]]]:
    if not isinstance(manifest, dict):
        raise VerificationError(f"{what}: manifest root must be a JSON object")
    e_scopes = manifest.get("e_scopes")
    if not isinstance(e_scopes, dict):
        raise VerificationError(f"{what}: e_scopes must be a JSON object")
    by_id: dict[str, tuple[str, dict[str, Any]]] = {}
    log_owners: dict[str, list[str]] = {}
    for task, scope_entry in e_scopes.items():
        if not isinstance(task, str) or not isinstance(scope_entry, dict):
            raise VerificationError(f"{what}: invalid e_scopes entry {task!r}")
        records = scope_entry.get("verified_subscopes")
        if not isinstance(records, list):
            raise VerificationError(f"{what}: {task}.verified_subscopes must be a list")
        for idx, rec in enumerate(records):
            if not isinstance(rec, dict):
                raise VerificationError(f"{what}: {task}.verified_subscopes[{idx}] must be an object")
            rid = rec.get("id")
            if not isinstance(rid, str) or not rid.strip():
                raise VerificationError(f"{what}: {task}.verified_subscopes[{idx}] missing non-empty id")
            if rid in by_id:
                raise VerificationError(f"{what}: duplicate evidence record id {rid!r}")
            by_id[rid] = (task, rec)
            log_path = rec.get("log_path")
            if isinstance(log_path, str):
                log_owners.setdefault(log_path, []).append(rid)
    return by_id, log_owners


def _extract_r24(records_by_id: dict[str, tuple[str, dict[str, Any]]]) -> tuple[dict[str, tuple[str, dict[str, Any]]], dict[str, tuple[str, dict[str, Any]]]]:
    r24: dict[str, tuple[str, dict[str, Any]]] = {}
    r24_supersedes: dict[str, tuple[str, dict[str, Any]]] = {}
    for rid, (task, rec) in records_by_id.items():
        if rec.get("merged_sha") in R24_MERGE_COMMITS:
            r24[rid] = (task, rec)
            supersedes = rec.get("supersedes")
            if isinstance(supersedes, list) and len(supersedes) > 0:
                r24_supersedes[rid] = (task, rec)
    return r24, r24_supersedes


def _parse_missing_register(raw: bytes, what: str) -> dict[tuple[str, str], dict[str, Any]]:
    data = _load_strict_json_bytes(raw, what)
    if not isinstance(data, dict):
        raise VerificationError(f"{what}: root must be an object")
    unknown_top = sorted(set(data) - set(css.MISSING_REGISTER_KEYS))
    if unknown_top:
        raise VerificationError(f"{what}: unknown top-level key(s) {unknown_top}")
    if data.get("schema_version") != css.MISSING_SCHEMA_VERSION:
        raise VerificationError(f"{what}: schema_version must be {css.MISSING_SCHEMA_VERSION!r}")
    basis = data.get("basis")
    if not isinstance(basis, str) or not basis.strip():
        raise VerificationError(f"{what}: basis must be a non-empty string")
    entries = data.get("entries")
    if not isinstance(entries, list):
        raise VerificationError(f"{what}: entries must be an array")

    indexed: dict[tuple[str, str], dict[str, Any]] = {}
    for idx, entry in enumerate(entries):
        entry_what = f"{what} entries[{idx}]"
        if not isinstance(entry, dict):
            raise VerificationError(f"{entry_what} must be an object")
        record_id = entry.get("record_id")
        field_name = entry.get("field")
        if not isinstance(record_id, str) or not record_id.strip():
            raise VerificationError(f"{entry_what}: missing non-empty record_id")
        if not isinstance(field_name, str) or field_name not in css.EVIDENCE_PATH_FIELDS:
            raise VerificationError(f"{entry_what}: invalid field {field_name!r}")
        key = (record_id, field_name)
        if key in indexed:
            raise VerificationError(f"{entry_what}: duplicate entry for ({record_id!r}, {field_name!r})")
        indexed[key] = entry
    return indexed


def _validate_missing_entry(
    entry: dict[str, Any],
    *,
    expected_record_id: str,
    expected_field: str,
    expected_path: str,
    expected_availability: str | None = None,
    expected_sha256: str | None = None,
    expected_bytes: int | None = None,
) -> list[str]:
    errs: list[str] = []
    what = f"evidence-missing ({expected_record_id}, {expected_field})"

    unknown = sorted(set(entry) - MISSING_ENTRY_KEYS_ALLOWED)
    if unknown:
        errs.append(f"{what}: unknown key(s) {unknown}")
    missing = sorted(MISSING_ENTRY_REQUIRED - set(entry))
    if missing:
        errs.append(f"{what}: missing required key(s) {missing}")

    if entry.get("record_id") != expected_record_id:
        errs.append(f"{what}: record_id mismatch {entry.get('record_id')!r}")
    if entry.get("field") != expected_field:
        errs.append(f"{what}: field mismatch {entry.get('field')!r}")
    if entry.get("path") != expected_path:
        errs.append(f"{what}: path {entry.get('path')!r} != {expected_path!r}")

    group = entry.get("group")
    if not isinstance(group, str) or not group.strip():
        errs.append(f"{what}: group must be a non-empty string")

    window = entry.get("missing_window")
    if window != css.UNKNOWN:
        if not isinstance(window, dict) or set(window) != set(css.MISSING_WINDOW_KEYS):
            errs.append(f"{what}: missing_window must be 'unknown' or {{after, before}}")
        else:
            for bound in ("after", "before"):
                val = window[bound]
                if val != css.UNKNOWN and (not isinstance(val, str) or not css.ISO_UTC.fullmatch(val)):
                    errs.append(f"{what}: missing_window.{bound} must be ISO-8601 UTC or 'unknown'")

    availability = entry.get("availability")
    has_availability = "availability" in entry
    if has_availability:
        if not isinstance(availability, str) or (
            availability != "author_local_only" and not AVAILABILITY_RELEASE_ASSET_RE.fullmatch(availability)
        ):
            errs.append(f"{what}: invalid availability {availability!r}")
    if expected_availability is not None and availability != expected_availability:
        errs.append(f"{what}: availability must be {expected_availability!r}, got {availability!r}")

    size = entry.get("expected_bytes")
    digest = entry.get("expected_sha256")
    size_valid = size == css.UNKNOWN or (_is_exact_int(size) and size >= 0)
    digest_valid = digest == css.UNKNOWN or (isinstance(digest, str) and bool(css.HEX64.fullmatch(digest)))
    if not size_valid:
        errs.append(f"{what}: expected_bytes must be a non-negative integer or 'unknown', got {size!r}")
    if not digest_valid:
        errs.append(f"{what}: expected_sha256 must be lowercase 64-hex or 'unknown', got {digest!r}")

    incomplete = size == css.UNKNOWN or digest == css.UNKNOWN
    if has_availability or expected_availability is not None:
        if incomplete or not _is_exact_int(size) or not isinstance(digest, str) or not css.HEX64.fullmatch(digest):
            errs.append(f"{what}: availability requires known non-negative int expected_bytes and 64-hex expected_sha256")
        if "unknown_reason" in entry:
            errs.append(f"{what}: unknown_reason is forbidden when expected identity is known")
    else:
        if incomplete:
            reason = entry.get("unknown_reason")
            if not isinstance(reason, str) or not reason.strip():
                errs.append(f"{what}: unknown_reason must be non-empty when expected_bytes or expected_sha256 is unknown")
        elif "unknown_reason" in entry:
            errs.append(f"{what}: unknown_reason is forbidden when expected identity is known")

    if expected_sha256 is not None and digest != expected_sha256:
        errs.append(f"{what}: expected_sha256 {digest!r} != {expected_sha256!r}")
    if expected_bytes is not None and (not _is_exact_int(size) or size != expected_bytes):
        errs.append(f"{what}: expected_bytes {size!r} != {expected_bytes!r}")

    return errs


def _validate_rerun_record(
    *,
    rerun_id: str,
    rerun_task: str,
    rec: dict[str, Any],
    orig_id: str,
    orig_task: str,
    orig_rec: dict[str, Any],
    implementation_files: list[str],
    manifest_plan_version: str,
    manifest_plan_sha256: str,
    tag: str,
    tag_commit: str,
    complete_commit: str,
    check_working_tree: bool,
    repo_root: Path,
    packages: dict[str, tuple[Path, dict[str, Any]]],
    annotated_assets: dict[str, str],
    verified_asset_sizes: dict[str, int],
    annotated_digest_set: set[str],
    log_owners: dict[str, list[str]],
    missing_entries: dict[tuple[str, str], dict[str, Any]],
) -> list[str]:
    errs: list[str] = []

    if rerun_task != orig_task:
        errs.append(f"{rerun_id}: registered under task {rerun_task!r}, expected {orig_task!r}")

    unknown_keys = sorted(set(rec) - set(css.EVIDENCE_KEYS))
    if unknown_keys:
        errs.append(f"{rerun_id}: unknown key(s) outside closed rsia.support_scope.v2 schema: {unknown_keys}")

    if "supersedes" in rec:
        errs.append(f"{rerun_id}: rerun of active record must not carry 'supersedes'; use 'completes'")

    completes = rec.get("completes")
    if completes != [orig_id]:
        errs.append(f"{rerun_id}: 'completes' must equal [{orig_id!r}], got {completes!r}")

    if "note" in rec:
        note = rec["note"]
        if not isinstance(note, str) or not note.strip():
            errs.append(f"{rerun_id}: note must be a non-empty string when present")

    for text_field in REQUIRED_RERUN_TEXT_FIELDS:
        val = rec.get(text_field)
        if not isinstance(val, str) or not val.strip():
            errs.append(f"{rerun_id}: required field {text_field!r} must be a non-empty string")

    plan_version = rec.get("plan_version")
    plan_sha256 = rec.get("plan_sha256")
    if not isinstance(plan_version, str) or plan_version not in css.PLAN_LINEAGE or plan_version != manifest_plan_version:
        errs.append(
            f"{rerun_id}: plan_version must equal manifest plan_version {manifest_plan_version!r} "
            f"(in PLAN_LINEAGE), got {plan_version!r}"
        )
    if not isinstance(plan_sha256, str) or not css.HEX64.fullmatch(plan_sha256) or plan_sha256 != manifest_plan_sha256:
        errs.append(
            f"{rerun_id}: plan_sha256 must equal manifest plan_sha256 {manifest_plan_sha256!r}, got {plan_sha256!r}"
        )
    if "plan_recheck" not in rec or rec["plan_recheck"] != "not_affected":
        errs.append(f"{rerun_id}: plan_recheck must be explicitly 'not_affected', got {rec.get('plan_recheck')!r}")

    source_sha = rec.get("source_sha")
    if not isinstance(source_sha, str) or not css.HEX40.fullmatch(source_sha) or source_sha != tag_commit:
        errs.append(f"{rerun_id}: source_sha must equal tag commit {tag_commit!r}, got {source_sha!r}")

    pr_val = rec.get("pr")
    pr_match = css.PR_RE.fullmatch(pr_val) if isinstance(pr_val, str) else None
    pr_ref: tuple[str, int] | None = None
    if pr_match is None:
        errs.append(f"{rerun_id}: pr must match repository PR URL grammar, got {pr_val!r}")
    else:
        pr_ref = css.pr_ref(pr_match)

    if "merged_sha" not in rec:
        errs.append(f"{rerun_id}: required key 'merged_sha' is missing (use null if unmerged)")
    else:
        merged_sha = rec["merged_sha"]
        if merged_sha is not None:
            if not isinstance(merged_sha, str) or not css.HEX40.fullmatch(merged_sha):
                errs.append(f"{rerun_id}: merged_sha must be null or lowercase 40-hex, got {merged_sha!r}")
            elif merged_sha == tag_commit:
                errs.append(f"{rerun_id}: merged_sha must differ from source_sha {tag_commit!r}")
        pr_state = rec.get("pr_state")
        if pr_state is not None:
            if not isinstance(pr_state, str) or pr_state not in css.PR_STATES:
                errs.append(f"{rerun_id}: pr_state must be one of {sorted(css.PR_STATES)}, got {pr_state!r}")
            elif pr_state == "merged" and merged_sha is None:
                errs.append(f"{rerun_id}: pr_state is 'merged' but merged_sha is null")
            elif pr_state != "merged" and merged_sha is not None:
                errs.append(f"{rerun_id}: merged_sha is set but pr_state is {pr_state!r}, not 'merged'")

    exit_code = rec.get("exit_code")
    if not _is_exact_int(exit_code) or exit_code != 0:
        errs.append(f"{rerun_id}: exit_code must be integer 0, got {exit_code!r}")

    # test_entry & command must match the original record and resolve cleanly at S'.
    test_entry = rec.get("test_entry")
    orig_test_entry = orig_rec.get("test_entry")
    test_entry_norm: str | None = None
    try:
        test_entry_norm = css.safe_relative(test_entry, f"{rerun_id} test_entry")
    except css.CheckerError as exc:
        errs.append(str(exc))
    else:
        if test_entry_norm != orig_test_entry:
            errs.append(f"{rerun_id}: test_entry {test_entry_norm!r} differs from original {orig_test_entry!r}")
        if _git_ls_tree_mode(repo_root, complete_commit, test_entry_norm) not in ("100644", "100755"):
            errs.append(f"{rerun_id}: test_entry {test_entry_norm!r} is missing or not a regular blob at {complete_commit}")
        elif check_working_tree:
            try:
                css.inspect_relative(repo_root, test_entry_norm, f"{rerun_id} test_entry", True)
            except css.CheckerError as exc:
                errs.append(str(exc))

    command = rec.get("command")
    orig_command = orig_rec.get("command")
    if not isinstance(command, str) or not command.strip():
        errs.append(f"{rerun_id}: command must be a non-empty string")
    else:
        if command != orig_command:
            errs.append(f"{rerun_id}: command {command!r} differs from original {orig_command!r}")
        try:
            resolved_target = _resolve_cargo_target_at_commit(repo_root, complete_commit, command, packages)
            if test_entry_norm is not None and resolved_target != test_entry_norm:
                errs.append(f"{rerun_id}: command resolves to {resolved_target!r}, not test_entry {test_entry_norm!r}")
            package = command.split()[5]
            member_prefix = packages[package][0].as_posix() + "/"
            if test_entry_norm is not None and not any(
                f == test_entry_norm or f.startswith(member_prefix) for f in implementation_files
            ):
                errs.append(
                    f"{rerun_id}: test_entry {test_entry_norm!r} (package {package}) is not covered by {rerun_task} implementation_files"
                )
        except VerificationError as exc:
            errs.append(f"{rerun_id}: {exc}")

    # execution object validation (required for PR > 141, validated whenever present).
    if "execution" not in rec:
        if pr_ref is not None and css.execution_required(pr_ref):
            errs.append(f"{rerun_id}: {css.execution_required_reason(pr_ref)} and requires an 'execution' object")
    else:
        execution = rec["execution"]
        if not isinstance(execution, dict):
            errs.append(f"{rerun_id}: execution must be an object")
        else:
            exec_unknown = sorted(set(execution) - set(css.EXECUTION_KEYS))
            exec_missing = sorted(set(css.EXECUTION_KEYS) - set(execution))
            if exec_unknown:
                errs.append(f"{rerun_id}: execution has unknown key(s) {exec_unknown}")
            if exec_missing:
                errs.append(f"{rerun_id}: execution is missing key(s) {exec_missing}")
            if not exec_unknown and not exec_missing:
                if not isinstance(execution["runner"], str) or execution["runner"] not in css.EXECUTION_RUNNERS:
                    errs.append(f"{rerun_id}: execution.runner invalid: {execution['runner']!r}")
                if not isinstance(execution["scope"], str) or execution["scope"] not in css.EXECUTION_SCOPES:
                    errs.append(f"{rerun_id}: execution.scope invalid: {execution['scope']!r}")
                exec_cmd = execution["command"]
                if not isinstance(exec_cmd, str) or not exec_cmd.strip():
                    errs.append(f"{rerun_id}: execution.command must be a non-empty string")
                elif " ".join(exec_cmd.split()).startswith(css.DECLARED_COMMAND_PREFIX):
                    errs.append(
                        f"{rerun_id}: execution.command must record the literally executed command, "
                        f"not the declared prefix {css.DECLARED_COMMAND_PREFIX!r}"
                    )
                if not _is_exact_int(execution["exit_code"]) or execution["exit_code"] != 0:
                    errs.append(f"{rerun_id}: execution.exit_code must be integer 0, got {execution['exit_code']!r}")
                if not isinstance(execution["evidence"], str) or not execution["evidence"].strip():
                    errs.append(f"{rerun_id}: execution.evidence must be a non-empty string")

    if "production_consumer" in rec:
        pc = rec["production_consumer"]
        if not isinstance(pc, str) or pc not in css.PRODUCTION_CONSUMER_VALUES:
            errs.append(f"{rerun_id}: invalid production_consumer {pc!r}")

    # Evidence path & digest bindings.
    expected_avail = f"release_asset:{tag}"

    log_path = rec.get("log_path")
    log_asset: str | None = None
    try:
        log_path_norm = css.safe_relative(log_path, f"{rerun_id} log_path")
    except css.CheckerError as exc:
        errs.append(str(exc))
    else:
        if len(log_owners.get(log_path_norm, [])) > 1:
            errs.append(f"{rerun_id}: log_path {log_path_norm!r} is shared by multiple records {log_owners[log_path_norm]}")
        if not log_path_norm.startswith(RERUN_LOG_PREFIX):
            errs.append(f"{rerun_id}: log_path must start with {RERUN_LOG_PREFIX!r}, got {log_path_norm!r}")
        else:
            candidate_asset = log_path_norm[len(RERUN_LOG_PREFIX) :]
            if "/" in candidate_asset or not ASSET_BASENAME_RE.fullmatch(candidate_asset):
                errs.append(f"{rerun_id}: log_path asset filename is invalid: {candidate_asset!r}")
            elif candidate_asset not in annotated_assets:
                errs.append(f"{rerun_id}: log_path asset {candidate_asset!r} is not listed in signed tag annotation")
            else:
                log_asset = candidate_asset
                log_missing_entry = missing_entries.get((rerun_id, "log_path"))
                if log_missing_entry is None:
                    errs.append(
                        f"{rerun_id}: log_path {log_path_norm!r} is missing from {EVIDENCE_MISSING_REL}"
                    )
                else:
                    errs.extend(
                        _validate_missing_entry(
                            log_missing_entry,
                            expected_record_id=rerun_id,
                            expected_field="log_path",
                            expected_path=log_path_norm,
                            expected_availability=expected_avail,
                            expected_sha256=annotated_assets[log_asset],
                            expected_bytes=verified_asset_sizes[log_asset],
                        )
                    )

    input_digest = rec.get("input_digest")
    input_digest_ok = isinstance(input_digest, str) and bool(css.HEX64.fullmatch(input_digest))
    if not input_digest_ok:
        errs.append(f"{rerun_id}: input_digest must be lowercase 64-hex, got {input_digest!r}")
    elif input_digest not in annotated_digest_set:
        errs.append(f"{rerun_id}: input_digest {input_digest!r} is not in signed tag annotation asset digests")

    # Validate input_ref and its consistency with input_digest and evidence-missing.json.
    input_ref = rec.get("input_ref")
    try:
        input_ref_norm = css.safe_relative(input_ref, f"{rerun_id} input_ref")
    except css.CheckerError as exc:
        errs.append(str(exc))
    else:
        if input_ref_norm.startswith(RERUN_LOG_PREFIX):
            input_asset = input_ref_norm[len(RERUN_LOG_PREFIX) :]
            if "/" in input_asset or not ASSET_BASENAME_RE.fullmatch(input_asset):
                errs.append(f"{rerun_id}: input_ref asset filename is invalid: {input_asset!r}")
            elif input_asset not in annotated_assets:
                errs.append(f"{rerun_id}: input_ref asset {input_asset!r} is not listed in signed tag annotation")
            else:
                if input_digest_ok and input_digest != annotated_assets[input_asset]:
                    errs.append(
                        f"{rerun_id}: input_digest {input_digest!r} does not match annotated digest "
                        f"{annotated_assets[input_asset]!r} of input_ref asset {input_asset!r}"
                    )
                ref_entry = missing_entries.get((rerun_id, "input_ref"))
                if ref_entry is None:
                    errs.append(f"{rerun_id}: input_ref {input_ref_norm!r} is missing from {EVIDENCE_MISSING_REL}")
                else:
                    errs.extend(
                        _validate_missing_entry(
                            ref_entry,
                            expected_record_id=rerun_id,
                            expected_field="input_ref",
                            expected_path=input_ref_norm,
                            expected_availability=expected_avail,
                            expected_sha256=annotated_assets[input_asset],
                            expected_bytes=verified_asset_sizes[input_asset],
                        )
                    )
        elif input_ref_norm.split("/", 1)[0] == css.LOCAL_EVIDENCE_STORE:
            ref_entry = missing_entries.get((rerun_id, "input_ref"))
            if ref_entry is None:
                errs.append(f"{rerun_id}: out/ input_ref {input_ref_norm!r} is missing from {EVIDENCE_MISSING_REL}")
            else:
                errs.extend(
                    _validate_missing_entry(
                        ref_entry,
                        expected_record_id=rerun_id,
                        expected_field="input_ref",
                        expected_path=input_ref_norm,
                        expected_sha256=input_digest if input_digest_ok else None,
                    )
                )
        else:
            try:
                blob = _git_read_regular_blob(repo_root, complete_commit, input_ref_norm, f"{rerun_id} input_ref")
                if check_working_tree:
                    disk_path = css.inspect_relative(repo_root, input_ref_norm, f"{rerun_id} input_ref", True)
                    assert disk_path is not None
                    if disk_path.read_bytes() != blob:
                        errs.append(f"{rerun_id}: working tree input_ref {input_ref_norm!r} differs from commit {complete_commit}")
                actual_ref_sha = _sha256_bytes(blob)
                if input_digest_ok and actual_ref_sha != input_digest:
                    errs.append(
                        f"{rerun_id}: input_ref {input_ref_norm!r} SHA-256 {actual_ref_sha!r} != input_digest {input_digest!r}"
                    )
            except (VerificationError, css.CheckerError, OSError) as exc:
                errs.append(f"{rerun_id}: {exc}")

    # Validate record_source (either registered under out/ or present as regular repo file).
    record_source = rec.get("record_source")
    try:
        record_source_norm = css.safe_relative(record_source, f"{rerun_id} record_source")
    except css.CheckerError as exc:
        errs.append(str(exc))
    else:
        if record_source_norm.startswith(RERUN_LOG_PREFIX):
            src_asset = record_source_norm[len(RERUN_LOG_PREFIX) :]
            if "/" in src_asset or not ASSET_BASENAME_RE.fullmatch(src_asset):
                errs.append(f"{rerun_id}: record_source asset filename is invalid: {src_asset!r}")
            elif src_asset not in annotated_assets:
                errs.append(f"{rerun_id}: record_source asset {src_asset!r} is not listed in signed tag annotation")
            else:
                src_entry = missing_entries.get((rerun_id, "record_source"))
                if src_entry is None:
                    errs.append(
                        f"{rerun_id}: record_source {record_source_norm!r} is missing from {EVIDENCE_MISSING_REL}"
                    )
                else:
                    errs.extend(
                        _validate_missing_entry(
                            src_entry,
                            expected_record_id=rerun_id,
                            expected_field="record_source",
                            expected_path=record_source_norm,
                            expected_availability=expected_avail,
                            expected_sha256=annotated_assets[src_asset],
                            expected_bytes=verified_asset_sizes[src_asset],
                        )
                    )
        elif record_source_norm.split("/", 1)[0] == css.LOCAL_EVIDENCE_STORE:
            src_entry = missing_entries.get((rerun_id, "record_source"))
            if src_entry is None:
                errs.append(
                    f"{rerun_id}: out/ record_source {record_source_norm!r} is missing from {EVIDENCE_MISSING_REL}"
                )
            else:
                errs.extend(
                    _validate_missing_entry(
                        src_entry,
                        expected_record_id=rerun_id,
                        expected_field="record_source",
                        expected_path=record_source_norm,
                    )
                )
        else:
            if _git_ls_tree_mode(repo_root, complete_commit, record_source_norm) not in ("100644", "100755"):
                errs.append(
                    f"{rerun_id}: record_source {record_source_norm!r} is missing or not a regular blob at {complete_commit}"
                )
            elif check_working_tree:
                try:
                    css.inspect_relative(repo_root, record_source_norm, f"{rerun_id} record_source", True)
                except css.CheckerError as exc:
                    errs.append(str(exc))

    return errs


def verify_release(
    *,
    phase: str,
    repo_root: Path,
    tag: str = DEFAULT_TAG,
    expected_tag_commit: str | None = None,
    complete_commit_ref: str | None = None,
    github_repo: str = DEFAULT_GITHUB_REPO,
    ci_run_json: Path | None = None,
    release_assets_dir: Path | None = None,
    release_manifest_json: Path | None = None,
) -> VerificationReport:
    report = VerificationReport(phase=phase, tag=tag)

    if phase not in ("tag", "complete"):
        report.fail(f"unsupported phase {phase!r}; expected 'tag' or 'complete'")
        return report
    if release_assets_dir is not None and release_manifest_json is not None:
        report.fail("--release-assets-dir and --release-manifest-json are mutually exclusive")
        return report
    if phase == "tag" and complete_commit_ref is not None:
        report.fail("--complete-commit is only valid with --phase complete")
        return report

    try:
        _validate_tag_name(tag)
        _validate_github_repo(github_repo)
    except VerificationError as exc:
        report.fail(str(exc))
        return report

    repo_root = repo_root.resolve()
    if not repo_root.is_dir():
        report.fail(f"repo root does not exist or is not a directory: {repo_root}")
        return report

    top_proc = _run_git(repo_root, ["rev-parse", "--show-toplevel"])
    if top_proc.returncode != 0:
        detail = top_proc.stderr.strip() or f"exit {top_proc.returncode}"
        report.fail(f"repo root is not a Git repository: {repo_root} ({detail})")
        return report
    if Path(top_proc.stdout.strip()).resolve() != repo_root:
        report.fail(f"repo root {repo_root} does not match Git top-level {top_proc.stdout.strip()}")
        return report

    # (1) Signed annotated tag verification (always real `git tag -v`).
    try:
        tag_commit, annotation = _verify_signed_tag(repo_root, tag)
        report.tag_commit = tag_commit
    except VerificationError as exc:
        report.fail(str(exc))
        return report

    if expected_tag_commit is not None:
        try:
            resolved_expected = _resolve_commit(repo_root, expected_tag_commit, "--commit")
            if resolved_expected != tag_commit:
                report.fail(f"--commit {resolved_expected} does not match signed tag commit {tag_commit}")
        except VerificationError as exc:
            report.fail(str(exc))

    # Parse tag annotation directives (ci_run + asset lines).
    try:
        annotated_run_id, annotated_head_sha, annotated_assets = parse_tag_annotation(annotation)
    except VerificationError as exc:
        report.fail(str(exc))
        return report

    if annotated_head_sha != tag_commit:
        report.fail(
            f"tag annotation ci_run head_sha {annotated_head_sha} does not match tag target commit {tag_commit}"
        )

    # (2) Verify CI run metadata matches S and succeeded.
    try:
        report.ci_run = _verify_ci_run(
            expected_run_id=annotated_run_id,
            expected_head_sha=tag_commit,
            ci_run_json=ci_run_json,
            github_repo=github_repo,
        )
    except VerificationError as exc:
        report.fail(str(exc))

    # (3) Verify Release assets match tag annotation exactly (no missing/extra/tampered assets).
    verified_asset_sizes: dict[str, int] | None = None
    asset_source = "dir" if release_assets_dir is not None else ("manifest" if release_manifest_json is not None else "gh")
    try:
        if release_assets_dir is not None:
            verified_asset_sizes = _verify_assets_from_dir(release_assets_dir, annotated_assets)
        elif release_manifest_json is not None:
            verified_asset_sizes = _verify_assets_from_manifest(release_manifest_json, tag, annotated_assets)
        else:
            verified_asset_sizes = _verify_assets_from_gh(github_repo, tag, annotated_assets)
        report.assets = {
            "annotated_count": len(annotated_assets),
            "verified_count": len(verified_asset_sizes),
            "source": asset_source,
            "digests": dict(sorted(annotated_assets.items())),
            "sizes": dict(sorted(verified_asset_sizes.items())),
        }
    except VerificationError as exc:
        report.assets = {
            "annotated_count": len(annotated_assets),
            "verified_count": 0,
            "source": asset_source,
            "digests": dict(sorted(annotated_assets.items())),
            "sizes": {},
        }
        report.fail(str(exc))

    if phase == "tag":
        return report

    # (4) --phase complete: verify S is a strict ancestor of S'.
    check_working_tree = complete_commit_ref is None
    target_ref = complete_commit_ref if complete_commit_ref is not None else "HEAD"
    try:
        complete_commit = _resolve_commit(repo_root, target_ref, "--complete-commit")
        report.complete_commit = complete_commit
    except VerificationError as exc:
        report.fail(str(exc))
        return report

    if complete_commit == tag_commit:
        report.fail(f"completion commit S' ({complete_commit}) must be strictly after tag commit S ({tag_commit})")
    else:
        anc_proc = _run_git(repo_root, ["merge-base", "--is-ancestor", tag_commit, complete_commit])
        if anc_proc.returncode != 0:
            detail = anc_proc.stderr.strip() or f"exit {anc_proc.returncode}"
            report.fail(
                f"tag commit S ({tag_commit}) is not a strict ancestor of completion commit S' ({complete_commit}): {detail}"
            )

    if verified_asset_sizes is None:
        # Cannot reliably cross-check release asset sizes if asset verification failed above.
        return report

    # (5) Load and verify reports/support-scope.json and reports/evidence-missing.json at S'.
    try:
        raw_manifest_s = _git_read_regular_blob(repo_root, tag_commit, SUPPORT_SCOPE_REL, f"{SUPPORT_SCOPE_REL} at S")
        raw_manifest_sp = _git_read_regular_blob(
            repo_root, complete_commit, SUPPORT_SCOPE_REL, f"{SUPPORT_SCOPE_REL} at S'"
        )
        raw_missing_sp = _git_read_regular_blob(
            repo_root, complete_commit, EVIDENCE_MISSING_REL, f"{EVIDENCE_MISSING_REL} at S'"
        )
    except VerificationError as exc:
        report.fail(str(exc))
        return report

    if check_working_tree:
        for rel_path, expected_bytes_blob in (
            (SUPPORT_SCOPE_REL, raw_manifest_sp),
            (EVIDENCE_MISSING_REL, raw_missing_sp),
        ):
            try:
                disk_path = css.inspect_relative(repo_root, rel_path, f"working tree {rel_path}", True)
                assert disk_path is not None
                if disk_path.read_bytes() != expected_bytes_blob:
                    report.fail(
                        f"working tree {rel_path} differs from HEAD commit {complete_commit}; commit changes before verifying"
                    )
            except (css.CheckerError, OSError) as exc:
                report.fail(f"working tree {rel_path} check failed: {exc}")

    try:
        manifest_s = _load_strict_json_bytes(raw_manifest_s, f"{SUPPORT_SCOPE_REL} at S")
        manifest_sp = _load_strict_json_bytes(raw_manifest_sp, f"{SUPPORT_SCOPE_REL} at S'")
        missing_entries = _parse_missing_register(raw_missing_sp, f"{EVIDENCE_MISSING_REL} at S'")
        packages = _workspace_packages_at_commit(repo_root, complete_commit)
    except VerificationError as exc:
        report.fail(str(exc))
        return report

    # Validate top-level manifest binding & evidence_missing_register SHA-256 consistency at S'.
    if not isinstance(manifest_sp, dict):
        report.fail(f"{SUPPORT_SCOPE_REL} at S' must be a JSON object")
        return report
    if manifest_sp.get("schema_version") != css.SCHEMA_VERSION:
        report.fail(
            f"{SUPPORT_SCOPE_REL} schema_version must be {css.SCHEMA_VERSION!r}, got {manifest_sp.get('schema_version')!r}"
        )
    manifest_plan_version = manifest_sp.get("plan_version")
    manifest_plan_sha256 = manifest_sp.get("plan_sha256")
    lineage = css.PLAN_LINEAGE.get(manifest_plan_version) if isinstance(manifest_plan_version, str) else None
    if lineage is None or manifest_plan_sha256 != lineage["sha256"]:
        report.fail(
            f"{SUPPORT_SCOPE_REL} top-level plan_version/plan_sha256 ({manifest_plan_version!r}, {manifest_plan_sha256!r}) "
            "is not a registered PLAN_LINEAGE pair"
        )
        return report

    emr_ptr = manifest_sp.get("evidence_missing_register")
    actual_missing_sha = _sha256_bytes(raw_missing_sp)
    if (
        not isinstance(emr_ptr, dict)
        or set(emr_ptr) != set(css.REGISTER_POINTER_KEYS)
        or emr_ptr.get("path") != EVIDENCE_MISSING_REL
        or emr_ptr.get("sha256") != actual_missing_sha
    ):
        report.fail(
            f"{SUPPORT_SCOPE_REL} evidence_missing_register pointer does not match {EVIDENCE_MISSING_REL} "
            f"SHA-256 {actual_missing_sha}"
        )

    try:
        records_s, _ = _collect_records(manifest_s, f"{SUPPORT_SCOPE_REL} at S")
        records_sp, log_owners_sp = _collect_records(manifest_sp, f"{SUPPORT_SCOPE_REL} at S'")
    except VerificationError as exc:
        report.fail(str(exc))
        return report

    r24_s, r24_sup_s = _extract_r24(records_s)
    r24_sp, r24_sup_sp = _extract_r24(records_sp)

    if len(r24_s) != EXPECTED_R24_COUNT:
        report.fail(f"expected {EXPECTED_R24_COUNT} R24 records at S, found {len(r24_s)}")
    if len(r24_sup_s) != EXPECTED_R24_SUPERSEDES_COUNT:
        report.fail(f"expected {EXPECTED_R24_SUPERSEDES_COUNT} R24 supersedes records at S, found {len(r24_sup_s)}")
    if len(r24_sp) != EXPECTED_R24_COUNT:
        report.fail(f"expected {EXPECTED_R24_COUNT} R24 records at S', found {len(r24_sp)}")
    if len(r24_sup_sp) != EXPECTED_R24_SUPERSEDES_COUNT:
        report.fail(f"expected {EXPECTED_R24_SUPERSEDES_COUNT} R24 supersedes records at S', found {len(r24_sup_sp)}")

    # Verify all 24 R24 records (including all 17 supersedes records) are present and unchanged at S'.
    missing_r24 = sorted(set(r24_s) - set(r24_sp))
    extra_r24 = sorted(set(r24_sp) - set(r24_s))
    if missing_r24:
        report.fail(f"original R24 record(s) missing at S': {missing_r24}")
    if extra_r24:
        report.fail(f"unexpected R24 record(s) added at S': {extra_r24}")
    for orig_id in sorted(set(r24_s) & set(r24_sp)):
        if r24_sp[orig_id] != r24_s[orig_id]:
            report.fail(f"original R24 record {orig_id!r} was modified or moved between S and S'")

    # Identify and validate the exact 17 <orig_id>_rerun_v101 records.
    expected_reruns = {f"{orig_id}{RERUN_ID_SUFFIX}": (orig_id, orig_task, orig_rec) for orig_id, (orig_task, orig_rec) in r24_sup_s.items()}
    found_reruns = {
        rid: (task, rec)
        for rid, (task, rec) in records_sp.items()
        if rid.endswith(RERUN_ID_SUFFIX) or RERUN_ID_SUFFIX in rid
    }

    missing_reruns = sorted(set(expected_reruns) - set(found_reruns))
    extra_reruns = sorted(set(found_reruns) - set(expected_reruns))
    if missing_reruns:
        report.fail(f"missing {len(missing_reruns)} rerun record(s) at S': {missing_reruns}")
    if extra_reruns:
        report.fail(f"unexpected extra rerun record(s) at S': {extra_reruns}")

    annotated_digest_set = set(annotated_assets.values())
    validated_reruns = 0
    for rerun_id in sorted(set(expected_reruns) & set(found_reruns)):
        orig_id, orig_task, orig_rec = expected_reruns[rerun_id]
        rerun_task, rerun_rec = found_reruns[rerun_id]
        raw_impl_files = manifest_sp["e_scopes"][rerun_task].get("implementation_files")
        impl_files = (
            [item for item in raw_impl_files if isinstance(item, str)]
            if isinstance(raw_impl_files, list)
            else []
        )
        rec_errs = _validate_rerun_record(
            rerun_id=rerun_id,
            rerun_task=rerun_task,
            rec=rerun_rec,
            orig_id=orig_id,
            orig_task=orig_task,
            orig_rec=orig_rec,
            implementation_files=impl_files,
            manifest_plan_version=manifest_plan_version,
            manifest_plan_sha256=manifest_plan_sha256,
            tag=tag,
            tag_commit=tag_commit,
            complete_commit=complete_commit,
            check_working_tree=check_working_tree,
            repo_root=repo_root,
            packages=packages,
            annotated_assets=annotated_assets,
            verified_asset_sizes=verified_asset_sizes,
            annotated_digest_set=annotated_digest_set,
            log_owners=log_owners_sp,
            missing_entries=missing_entries,
        )
        if rec_errs:
            for err in rec_errs:
                report.fail(err)
        else:
            validated_reruns += 1

    report.complete_checks = {
        "r24_count": len(r24_sp),
        "r24_supersedes_count": len(r24_sup_sp),
        "expected_rerun_count": len(expected_reruns),
        "found_rerun_count": len(found_reruns),
        "validated_rerun_count": validated_reruns,
    }
    return report


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Verify signed rsia-v1.0.1-kernel release tag, CI run, Release assets, and completion records."
    )
    parser.add_argument(
        "--phase",
        required=True,
        choices=("tag", "complete"),
        help="Verification phase: 'tag' checks signed tag + CI run + Release assets; 'complete' also verifies S' ledger records.",
    )
    parser.add_argument(
        "--repo-root",
        type=Path,
        default=Path("."),
        help="Path to the target Git repository root (default: '.').",
    )
    parser.add_argument(
        "--tag",
        default=DEFAULT_TAG,
        help=f"Signed annotated release tag name (default: {DEFAULT_TAG}).",
    )
    parser.add_argument(
        "--commit",
        default=None,
        help="Optional expected tag target commit S (verified against the resolved signed tag commit).",
    )
    parser.add_argument(
        "--complete-commit",
        default=None,
        help="Optional target completion commit S' for --phase complete (default: HEAD).",
    )
    parser.add_argument(
        "--github-repo",
        default=DEFAULT_GITHUB_REPO,
        help=f"GitHub owner/repo for live gh API queries (default: {DEFAULT_GITHUB_REPO}).",
    )
    parser.add_argument(
        "--ci-run-json",
        type=Path,
        default=None,
        help="Offline JSON file containing GitHub Actions run metadata (and optional jobs/steps).",
    )
    asset_source = parser.add_mutually_exclusive_group()
    asset_source.add_argument(
        "--release-assets-dir",
        type=Path,
        default=None,
        help="Offline directory containing exact Release asset files to hash and compare.",
    )
    asset_source.add_argument(
        "--release-manifest-json",
        type=Path,
        default=None,
        help="Offline JSON manifest listing Release assets with name, sha256, and size.",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)
    report = verify_release(
        phase=args.phase,
        repo_root=args.repo_root,
        tag=args.tag,
        expected_tag_commit=args.commit,
        complete_commit_ref=args.complete_commit,
        github_repo=args.github_repo,
        ci_run_json=args.ci_run_json,
        release_assets_dir=args.release_assets_dir,
        release_manifest_json=args.release_manifest_json,
    )
    payload = report.to_dict()
    print(json.dumps(payload, indent=2, sort_keys=True))
    return 0 if payload["valid"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
