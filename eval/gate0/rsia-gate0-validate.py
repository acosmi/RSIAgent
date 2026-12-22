#!/usr/bin/env python3
"""Gate 0 registration validator for schema ``rsia.gate0_registration.v1``.

Implements the deterministic 3-layer validation contract (v4.7):
  - Layer 1 (R-1 only; immediate exit if triggered): strict JSON syntax, no
    duplicate keys, no NaN/Infinity, exact closed object keys, required keys,
    basic JSON types (rejecting bool for int), and structural invariants outside
    R-2..R-17.
  - Layer 2 (R-3 only; immediate exit if triggered): ``exec_profile`` basic
    field formats excluding fields owned by R-4, R-6, and R-7.
  - Layer 3 (R-2, R-4..R-17; evaluate all independently and emit every triggered
    rejection class in canonical order): semantic, compliance, allowlist,
    pool/exposure, budget authorization, pilot-tag M-consistency, and grader
    tree checks bound to a Git commit.

Python 3.12 standard library only; read-only and self-contained.
"""

from __future__ import annotations

import argparse
from datetime import datetime
from decimal import Decimal
import hashlib
import ipaddress
import json
import math
import os
from pathlib import Path, PurePosixPath
import re
import subprocess
import sys
from typing import Any
import urllib.parse

SCHEMA_ID = "rsia.gate0_registration.v1"
VALIDATION_RESULT_SCHEMA = "rsia.gate0_validation_result.v1"
SAMPLER_ALGORITHM = "rsia.sampler.sha256_rank.v1"
CLUSTER_POOL_SCHEMA = "rsia.cluster_pool.v1"

REQUIRED_PROFILE = "quality_gain"
REQUIRED_ARMS = ["no_mem_matched", "mem_min"]
REQUIRED_CREDENTIAL_INJECTION = "egress_proxy"
REQUIRED_N = 80
REQUIRED_K_MAIN = 3
REQUIRED_K_PILOT = 2
REQUIRED_PILOT_CLUSTERS = 25
MIN_DEV_REPOSITORIES = 2
REQUIRED_HOLDOUT_REPOSITORIES = 4
REQUIRED_CANARY_PROBES = 20
REQUIRED_CANARY_K = 3
MAX_DELETION_DUE_DAYS = 7

MAX_PILOT_SPEND_USD_MICROS = 120_000_000
MAX_PILOT_INPUT_TOKENS = 400_000
MAX_PILOT_OUTPUT_TOKENS = 80_000

MIN_GRADER_TIMEOUT_SECS = 1
MAX_GRADER_TIMEOUT_SECS = 3_600

ALLOWED_MAX_ATTEMPTS = frozenset({1, 2, 3})
RESTRICTED_HOST_CLASSES = frozenset({"codex", "antigravity"})
ALLOWED_ENDPOINT_CREDENTIAL_PAIRS = frozenset(
    {
        ("api", "console_api_key"),
        ("cloud", "cloud_provider"),
        ("loopback", "local_loopback"),
    }
)
ALLOWED_ENDPOINT_CLASSES = frozenset({"api", "cloud", "loopback"})
ALLOWED_CREDENTIAL_KINDS = frozenset(
    {"console_api_key", "cloud_provider", "local_loopback"}
)
ALLOWED_COST_KINDS = frozenset({"usd", "shadow_usd"})
ALLOWED_LOOPBACK_IPS = frozenset({"127.0.0.1", "::1"})

TOP_LEVEL_KEYS = frozenset(
    {
        "schema",
        "registration_id",
        "attempt_index",
        "max_attempts_M",
        "exploratory",
        "profile",
        "exec_profile",
        "grader",
        "decision_config",
        "cost_metric",
        "terms_snapshot",
        "dev_repositories",
        "holdout_repositories",
        "n",
        "k_main",
        "k_pilot",
        "pilot_clusters",
        "sampler_commitment",
        "canary",
        "signflip_seed_sha256",
        "pilot_caps",
        "budget_authorization_sha256",
        "network_allowlist",
        "credential_injection",
        "eval_root",
        "deletion_due_days",
        "arms",
    }
)

EXEC_PROFILE_KEYS = frozenset(
    {
        "harness",
        "host_class",
        "model_version_string",
        "endpoint_class",
        "credential_kind",
        "effort",
        "sampling",
        "toolset_digest",
        "context_management",
        "max_output_tokens",
        "endpoint",
        "loopback",
    }
)
HARNESS_KEYS = frozenset({"name", "version_exact"})
SAMPLING_ALLOWED_KEYS = frozenset({"mode", "params"})
LOOPBACK_KEYS = frozenset(
    {
        "weights_digest",
        "runtime_digest",
        "shadow_input_micros_per_mtok",
        "shadow_output_micros_per_mtok",
    }
)
GRADER_KEYS = frozenset({"dir", "tree_sha", "timeout_secs"})
DECISION_CONFIG_KEYS = frozenset({"host_class", "model_version_string"})
COST_METRIC_ALLOWED_KEYS = frozenset({"kind", "price_snapshot"})
PRICE_SNAPSHOT_KEYS = frozenset(
    {
        "source_url",
        "retrieved_at_utc",
        "sha256",
        "input_micros_per_mtok",
        "output_micros_per_mtok",
        "usage_fields",
        "other_categories",
        "subset_fields",
    }
)
USAGE_FIELDS_KEYS = frozenset({"input", "output"})
OTHER_CATEGORY_KEYS = frozenset({"usage_field", "kind", "micros_per_mtok"})
TERMS_ENTRY_KEYS = frozenset(
    {"vendor", "url", "retrieved_at_utc", "sha256", "source_grade"}
)
REPO_ENTRY_KEYS = frozenset({"repo_url", "base_commit"})
SAMPLER_COMMITMENT_KEYS = frozenset(
    {
        "algorithm",
        "dev_pool_sha256",
        "holdout_pool_sha256",
        "exposure_set_sha256",
        "seed_sha256",
    }
)
CANARY_KEYS = frozenset({"probe_set_sha256", "probes", "k"})
PILOT_CAPS_KEYS = frozenset(
    {"spend_usd_micros", "input_tokens", "output_tokens"}
)
CLUSTER_POOL_KEYS = frozenset({"schema", "pool_id", "kind", "clusters"})
CLUSTER_ENTRY_KEYS = frozenset(
    {
        "cluster_id",
        "repo_url",
        "base_commit",
        "parent_template",
        "source",
        "exposure_status",
        "content_sha256",
        "dedup_group",
        "subtasks",
    }
)

RE_HEX64 = re.compile(r"^[0-9a-f]{64}$", re.ASCII)
RE_HEX40 = re.compile(r"^[0-9a-f]{40}$", re.ASCII)
RE_HOST_CLASS = re.compile(r"^[a-z0-9-]{1,32}$", re.ASCII)
RE_REGISTRATION_ID = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$", re.ASCII)
RE_UTC_ISO8601 = re.compile(
    r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$", re.ASCII
)
RE_LOOPBACK_NETLOC = re.compile(
    r"^(127\.0\.0\.1|\[::1\]):([1-9][0-9]{0,4})$", re.ASCII
)
RE_DNS_LABEL = re.compile(r"^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$", re.ASCII)
RE_DNS_TLD = re.compile(r"^(?:[a-z]{2,63}|xn--[a-z0-9-]{1,59})$", re.ASCII)
RE_PORT_DECIMAL = re.compile(r"^[1-9][0-9]{0,4}$", re.ASCII)
VERSION_FORBIDDEN_CHARS = set("*^~><=|,?[]{}()")
PILOT_TAG_PREFIX = "eval-config-gate0-"
PILOT_TAG_SUFFIX = "-pilot"

CANONICAL_CLASS_ORDER = tuple(f"R-{i}" for i in range(1, 18))
CLASS_RANK = {cls: idx for idx, cls in enumerate(CANONICAL_CLASS_ORDER)}


class StrictJsonError(ValueError):
    """Raised when input fails strict JSON parsing."""


def is_exact_int(value: Any) -> bool:
    """Return True iff value is an exact int (rejecting bool and float)."""
    return type(value) is int


def is_exact_bool(value: Any) -> bool:
    """Return True iff value is an exact bool."""
    return type(value) is bool


def _reject_constant(token: str) -> Any:
    raise StrictJsonError(f"non-standard JSON constant forbidden: {token}")


def _unique_object_pairs(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    out: dict[str, Any] = {}
    for key, val in pairs:
        if key in out:
            raise StrictJsonError(f"duplicate JSON object key: {key!r}")
        out[key] = val
    return out


def loads_strict_json(raw: str | bytes) -> Any:
    """Parse strict UTF-8 JSON rejecting duplicate keys and NaN/Infinity."""
    if isinstance(raw, bytes):
        try:
            text = raw.decode("utf-8", errors="strict")
        except UnicodeDecodeError as exc:
            raise StrictJsonError(f"invalid UTF-8 encoding: {exc}") from exc
    elif isinstance(raw, str):
        text = raw
    else:
        raise StrictJsonError("JSON input must be str or bytes")
    try:
        return json.loads(
            text,
            object_pairs_hook=_unique_object_pairs,
            parse_constant=_reject_constant,
        )
    except StrictJsonError:
        raise
    except (ValueError, TypeError) as exc:
        raise StrictJsonError(f"invalid JSON syntax: {exc}") from exc


def _jcs_escape_string(value: str) -> str:
    out: list[str] = ['"']
    for ch in value:
        code = ord(ch)
        if 0xD800 <= code <= 0xDFFF:
            raise ValueError("lone surrogate code point is invalid in JCS")
        if ch == '"':
            out.append('\\"')
        elif ch == "\\":
            out.append("\\\\")
        elif ch == "\b":
            out.append("\\b")
        elif ch == "\f":
            out.append("\\f")
        elif ch == "\n":
            out.append("\\n")
        elif ch == "\r":
            out.append("\\r")
        elif ch == "\t":
            out.append("\\t")
        elif code < 0x20:
            out.append(f"\\u{code:04x}")
        else:
            out.append(ch)
    out.append('"')
    return "".join(out)


def _jcs_format_float(value: float) -> str:
    if not math.isfinite(value):
        raise ValueError("non-finite float is invalid in JCS")
    if value == 0.0:
        return "0"
    dec = Decimal(repr(value)).normalize()
    sign, digits, exponent = dec.as_tuple()
    if not isinstance(exponent, int):
        raise ValueError("non-finite decimal exponent")
    digit_str = "".join(str(d) for d in digits).rstrip("0") or "0"
    if digit_str == "0":
        return "0"
    trailing_stripped = len(digits) - len(digit_str)
    adj_exp = exponent + trailing_stripped
    n = len(digit_str)
    k = n + adj_exp
    if n <= k <= 21:
        body = digit_str + ("0" * (k - n))
    elif 0 < k < n:
        body = f"{digit_str[:k]}.{digit_str[k:]}"
    elif -6 < k <= 0:
        body = f"0.{'0' * (-k)}{digit_str}"
    else:
        mantissa = digit_str if n == 1 else f"{digit_str[0]}.{digit_str[1:]}"
        sci_exp = k - 1
        exp_sign = "+" if sci_exp > 0 else "-"
        body = f"{mantissa}e{exp_sign}{abs(sci_exp)}"
    return f"-{body}" if sign else body


def jcs_dumps(value: Any) -> str:
    """Serialize a JSON data structure according to RFC 8785 (JCS)."""
    if value is None:
        return "null"
    if type(value) is bool:
        return "true" if value else "false"
    if type(value) is int:
        return str(value)
    if type(value) is float:
        return _jcs_format_float(value)
    if isinstance(value, str):
        return _jcs_escape_string(value)
    if isinstance(value, list):
        return "[" + ",".join(jcs_dumps(item) for item in value) + "]"
    if isinstance(value, dict):
        items: list[tuple[bytes, str, Any]] = []
        for k, v in value.items():
            if not isinstance(k, str):
                raise ValueError("JCS object keys must be strings")
            try:
                sort_key = k.encode("utf-16-be", errors="strict")
            except UnicodeEncodeError as exc:
                raise ValueError("invalid surrogate in JCS object key") from exc
            items.append((sort_key, k, v))
        items.sort(key=lambda item: item[0])
        return (
            "{"
            + ",".join(
                f"{_jcs_escape_string(k)}:{jcs_dumps(v)}" for _, k, v in items
            )
            + "}"
        )
    raise ValueError(f"unsupported JCS value type: {type(value).__name__}")


def jcs_bytes(value: Any) -> bytes:
    """Return UTF-8 bytes of RFC 8785 JCS serialization."""
    return jcs_dumps(value).encode("utf-8", errors="strict")


def jcs_sha256(value: Any) -> str:
    """Return lowercase hex SHA-256 of RFC 8785 JCS serialization."""
    return hashlib.sha256(jcs_bytes(value)).hexdigest()


def pool_digest(cluster_ids: list[str] | set[str]) -> str:
    """Compute SHA-256(JCS(sorted_ids_by_utf8_bytes)) per sampler contract."""
    encoded: list[tuple[bytes, str]] = []
    for cid in cluster_ids:
        if not isinstance(cid, str):
            raise ValueError("cluster_id must be str")
        try:
            raw = cid.encode("utf-8", errors="strict")
        except UnicodeEncodeError as exc:
            raise ValueError("cluster_id must be valid UTF-8") from exc
        encoded.append((raw, cid))
    encoded.sort(key=lambda pair: pair[0])
    sorted_ids = [cid for _, cid in encoded]
    return jcs_sha256(sorted_ids)


def _has_control_or_nul(value: str) -> bool:
    return any(ord(ch) < 0x20 or ord(ch) == 0x7F for ch in value)


def _is_valid_utf8_no_surrogates(value: str) -> bool:
    try:
        value.encode("utf-8", errors="strict")
    except UnicodeEncodeError:
        return False
    return True


def _is_valid_trimmed_text(
    value: str, *, min_bytes: int = 1, max_bytes: int
) -> bool:
    if not isinstance(value, str):
        return False
    if not _is_valid_utf8_no_surrogates(value):
        return False
    if value != value.strip() or _has_control_or_nul(value):
        return False
    byte_len = len(value.encode("utf-8"))
    return min_bytes <= byte_len <= max_bytes


def _is_valid_cluster_id(value: Any) -> bool:
    if not isinstance(value, str):
        return False
    if "\x00" in value or not _is_valid_utf8_no_surrogates(value):
        return False
    byte_len = len(value.encode("utf-8"))
    return 1 <= byte_len <= 128


def _is_valid_registration_id(value: str) -> bool:
    if not RE_REGISTRATION_ID.fullmatch(value):
        return False
    if ".." in value or value.endswith(".") or value.endswith(".lock"):
        return False
    return True


def _is_valid_utc_timestamp(value: str) -> bool:
    if not RE_UTC_ISO8601.fullmatch(value):
        return False
    try:
        datetime.strptime(value, "%Y-%m-%dT%H:%M:%SZ")
    except ValueError:
        return False
    return True


def _is_valid_dns_hostname(host: str, *, require_lowercase: bool = False) -> bool:
    if not host or len(host) > 253:
        return False
    if require_lowercase and host != host.lower():
        return False
    candidate = host.lower()
    if "." not in candidate:
        return False
    labels = candidate.split(".")
    if any(not RE_DNS_LABEL.fullmatch(lbl) for lbl in labels):
        return False
    if not RE_DNS_TLD.fullmatch(labels[-1]):
        return False
    return True


def _parse_https_url(url: str) -> tuple[str | None, str | None]:
    """Validate an https:// URL (no userinfo, no fragment, valid host/port).

    Returns ``(normalized_host, error_reason)``.
    """
    if not isinstance(url, str) or not url:
        return None, "must be a non-empty https:// URL"
    if url != url.strip() or any(
        ord(ch) <= 0x20 or ord(ch) == 0x7F for ch in url
    ):
        return None, "URL must not contain whitespace or control characters"
    parsed = urllib.parse.urlsplit(url)
    if parsed.scheme != "https":
        return None, f"expected https:// scheme, got {parsed.scheme!r}"
    if parsed.fragment:
        return None, "URL fragment is not allowed"
    if (
        "@" in parsed.netloc
        or parsed.username is not None
        or parsed.password is not None
    ):
        return None, "URL userinfo is forbidden"
    netloc = parsed.netloc
    if not netloc:
        return None, "URL host is missing"
    if "[" in netloc or "]" in netloc:
        return None, "IPv6 literal host is not allowed for https:// endpoint"
    if ":" in netloc:
        host_part, port_part = netloc.rsplit(":", 1)
        if ":" in host_part or not RE_PORT_DECIMAL.fullmatch(port_part):
            return None, "invalid port syntax in https:// URL"
        port_num = int(port_part)
        if not (1 <= port_num <= 65535):
            return None, "port must be in 1..65535"
    else:
        host_part = netloc
    try:
        ipaddress.ip_address(host_part)
    except ValueError:
        pass
    else:
        return None, "IP address literal is not allowed in https:// URL"
    if not _is_valid_dns_hostname(host_part, require_lowercase=False):
        return None, f"invalid DNS hostname {host_part!r} in https:// URL"
    return host_part.lower(), None


def _parse_loopback_endpoint(url: str) -> tuple[str | None, str | None]:
    """Validate http://127.0.0.1:<port>/... or http://[::1]:<port>/... endpoint."""
    if not isinstance(url, str) or not url:
        return None, "loopback endpoint must be a non-empty http:// URL"
    if url != url.strip() or any(
        ord(ch) <= 0x20 or ord(ch) == 0x7F for ch in url
    ):
        return (
            None,
            "loopback endpoint must not contain whitespace or control characters",
        )
    parsed = urllib.parse.urlsplit(url)
    if parsed.scheme != "http":
        return (
            None,
            f"loopback endpoint must use http:// scheme, got {parsed.scheme!r}",
        )
    if parsed.fragment:
        return None, "loopback endpoint must not contain a fragment"
    if (
        "@" in parsed.netloc
        or parsed.username is not None
        or parsed.password is not None
    ):
        return None, "loopback endpoint must not contain userinfo"
    match = RE_LOOPBACK_NETLOC.fullmatch(parsed.netloc)
    if not match:
        return (
            None,
            "loopback endpoint must target http://127.0.0.1:<port>/... or http://[::1]:<port>/...",
        )
    host_token, port_str = match.group(1), match.group(2)
    port_num = int(port_str)
    if not (1 <= port_num <= 65535):
        return None, "loopback endpoint port must be in 1..65535"
    if not parsed.path.startswith("/"):
        return None, "loopback endpoint must include a leading '/' path"
    normalized_host = "::1" if host_token == "[::1]" else "127.0.0.1"
    return normalized_host, None


def _is_valid_eval_root(eval_root: str, repo_root: Path) -> str | None:
    if not eval_root or not _is_valid_utf8_no_surrogates(eval_root):
        return "eval_root must be a non-empty UTF-8 path"
    if eval_root != eval_root.strip() or _has_control_or_nul(eval_root):
        return "eval_root must not contain leading/trailing whitespace or control characters"
    if "\\" in eval_root:
        return "eval_root must be a POSIX path"
    if not eval_root.startswith("/") or eval_root == "/":
        return "eval_root must be a non-root POSIX absolute path"
    parts = PurePosixPath(eval_root).parts
    if any(part == ".." for part in parts):
        return "eval_root must not contain '..' segments"
    eval_resolved = Path(os.path.realpath(eval_root))
    repo_resolved = Path(os.path.realpath(str(repo_root)))
    if (
        eval_resolved == repo_resolved
        or repo_resolved in eval_resolved.parents
        or eval_resolved in repo_resolved.parents
    ):
        return "eval_root must be strictly outside the repository root"
    return None


def _is_valid_canonical_rel_posix_path(path_str: str) -> list[str] | None:
    """Validate a canonical relative POSIX path with no leading/trailing '/' or '..'."""
    if not isinstance(path_str, str) or not path_str:
        return None
    if path_str != path_str.strip() or _has_control_or_nul(path_str):
        return None
    if path_str.startswith("/") or path_str.endswith("/") or "\\" in path_str:
        return None
    parts = PurePosixPath(path_str).parts
    if not parts or any(p in ("", ".", "..") for p in parts):
        return None
    if "/".join(parts) != path_str:
        return None
    return list(parts)


def _sanitized_git_env() -> dict[str, str]:
    env = {
        key: val
        for key, val in os.environ.items()
        if not key.startswith("GIT_")
    }
    env.update(
        GIT_CONFIG_NOSYSTEM="1",
        GIT_CONFIG_GLOBAL=os.devnull,
        GIT_CONFIG_SYSTEM=os.devnull,
        GIT_OPTIONAL_LOCKS="0",
        GIT_NO_REPLACE_OBJECTS="1",
    )
    return env


def _run_git(
    repo_root: Path, args: list[str]
) -> subprocess.CompletedProcess[bytes]:
    argv = [
        "git",
        "-c",
        "core.hooksPath=" + os.devnull,
        "-c",
        "core.fsmonitor=false",
        *args,
    ]
    return subprocess.run(
        argv,
        cwd=str(repo_root),
        env=_sanitized_git_env(),
        stdin=subprocess.DEVNULL,
        capture_output=True,
        check=False,
    )


class _GitCommitReader:
    """Read-only Git commit/tree/tag accessor with fail-closed semantics."""

    def __init__(self, repo_root: Path, commit_ref: str) -> None:
        self.repo_root = repo_root
        self.commit_ref = commit_ref
        self.commit_sha: str | None = None
        self.root_tree_sha: str | None = None
        self.error: str | None = None
        self._tree_cache: dict[str, dict[str, tuple[str, str, str]]] = {}
        self._resolve_commit()

    def _resolve_commit(self) -> None:
        res = _run_git(
            self.repo_root,
            ["rev-parse", "--verify", "--quiet", f"{self.commit_ref}^{{commit}}"],
        )
        if res.returncode != 0:
            stderr = res.stderr.decode("utf-8", errors="replace").strip()
            self.error = (
                f"unable to resolve Git commit {self.commit_ref!r} in "
                f"{self.repo_root}: {stderr or 'git rev-parse failed'}"
            )
            return
        sha = res.stdout.decode("ascii", errors="replace").strip()
        if not RE_HEX40.fullmatch(sha):
            self.error = f"unexpected commit SHA format: {sha!r}"
            return
        tree_res = _run_git(
            self.repo_root,
            ["rev-parse", "--verify", "--quiet", f"{sha}^{{tree}}"],
        )
        if tree_res.returncode != 0:
            self.error = f"unable to resolve root tree for commit {sha}"
            return
        tree_sha = tree_res.stdout.decode("ascii", errors="replace").strip()
        if not RE_HEX40.fullmatch(tree_sha):
            self.error = f"unexpected tree SHA format: {tree_sha!r}"
            return
        self.commit_sha = sha
        self.root_tree_sha = tree_sha

    def list_tree(
        self, tree_sha: str
    ) -> dict[str, tuple[str, str, str]] | None:
        """Return mapping name -> (mode, obj_type, oid) for direct children of tree_sha."""
        if tree_sha in self._tree_cache:
            return self._tree_cache[tree_sha]
        res = _run_git(self.repo_root, ["ls-tree", "-z", tree_sha])
        if res.returncode != 0:
            return None
        entries: dict[str, tuple[str, str, str]] = {}
        raw = res.stdout
        if raw:
            for record in raw.split(b"\x00"):
                if not record:
                    continue
                tab_idx = record.find(b"\t")
                if tab_idx <= 0:
                    return None
                header = record[:tab_idx].decode("ascii", errors="replace")
                name = record[tab_idx + 1 :].decode("utf-8", errors="strict")
                parts = header.split(" ")
                if len(parts) != 3:
                    return None
                mode, obj_type, oid = parts
                entries[name] = (mode, obj_type, oid)
        self._tree_cache[tree_sha] = entries
        return entries

    def resolve_path(
        self, rel_parts: list[str], *, root_tree_sha: str | None = None
    ) -> tuple[str, str, str] | None:
        """Walk rel_parts strictly through real Git trees (no symlinks).

        Returns ``(mode, obj_type, oid)`` of the final target, or ``None``.
        """
        tree_sha = root_tree_sha if root_tree_sha is not None else self.root_tree_sha
        if tree_sha is None or not rel_parts:
            return None
        current_tree = tree_sha
        for idx, part in enumerate(rel_parts):
            entries = self.list_tree(current_tree)
            if entries is None or part not in entries:
                return None
            mode, obj_type, oid = entries[part]
            is_last = idx == len(rel_parts) - 1
            if is_last:
                return mode, obj_type, oid
            if mode != "040000" or obj_type != "tree":
                return None
            current_tree = oid
        return None

    def read_blob(self, oid: str) -> bytes | None:
        res = _run_git(self.repo_root, ["cat-file", "blob", oid])
        if res.returncode != 0:
            return None
        return res.stdout

    def list_pilot_tags(self) -> list[tuple[int, str]] | None:
        """Return sorted list of ``(timestamp_unix, tag_name)`` for Gate 0 pilot tags."""
        res = _run_git(
            self.repo_root,
            [
                "for-each-ref",
                "--format=%(refname:short)\t%(taggerdate:unix)\t%(creatordate:unix)",
                f"refs/tags/{PILOT_TAG_PREFIX}*{PILOT_TAG_SUFFIX}",
            ],
        )
        if res.returncode != 0:
            return None
        tags: list[tuple[int, str]] = []
        text = res.stdout.decode("utf-8", errors="replace")
        for line in text.splitlines():
            if not line:
                continue
            fields = line.split("\t")
            if len(fields) != 3:
                return None
            tag_name, tagger_ts, creator_ts = fields
            if not (
                tag_name.startswith(PILOT_TAG_PREFIX)
                and tag_name.endswith(PILOT_TAG_SUFFIX)
            ):
                continue
            ts_str = tagger_ts.strip() or creator_ts.strip()
            if not ts_str:
                return None
            try:
                ts = int(ts_str)
            except ValueError:
                return None
            tags.append((ts, tag_name))
        tags.sort(key=lambda item: (item[0], item[1]))
        return tags

    def resolve_tag_tree(self, tag_name: str) -> str | None:
        commit_res = _run_git(
            self.repo_root,
            [
                "rev-parse",
                "--verify",
                "--quiet",
                f"refs/tags/{tag_name}^{{commit}}",
            ],
        )
        if commit_res.returncode != 0:
            return None
        commit_sha = commit_res.stdout.decode("ascii", errors="replace").strip()
        if not RE_HEX40.fullmatch(commit_sha):
            return None
        tree_res = _run_git(
            self.repo_root,
            [
                "rev-parse",
                "--verify",
                "--quiet",
                f"{commit_sha}^{{tree}}",
            ],
        )
        if tree_res.returncode != 0:
            return None
        sha = tree_res.stdout.decode("ascii", errors="replace").strip()
        return sha if RE_HEX40.fullmatch(sha) else None


def _add_error(
    errors: list[dict[str, str]], cls: str, field: str, message: str
) -> None:
    errors.append({"class": cls, "field": field, "message": message})


def _check_closed_keys(
    obj: dict[str, Any],
    expected: frozenset[str],
    field: str,
    errors: list[dict[str, str]],
    *,
    optional: frozenset[str] = frozenset(),
) -> bool:
    actual = set(obj.keys())
    required = expected - optional
    missing = sorted(required - actual)
    unknown = sorted(actual - expected)
    ok = True
    if missing:
        _add_error(
            errors, "R-1", field, f"missing required keys: {', '.join(missing)}"
        )
        ok = False
    if unknown:
        _add_error(
            errors, "R-1", field, f"unknown keys forbidden: {', '.join(unknown)}"
        )
        ok = False
    return ok


def _validate_layer1(
    doc: Any, repo_root: Path, errors: list[dict[str, str]]
) -> None:
    """Layer 1 (R-1): strict closed structure, basic JSON types, and non-R-2..R-17 invariants."""
    if not isinstance(doc, dict):
        _add_error(errors, "R-1", "$", "top-level JSON value must be an object")
        return

    keys_ok = _check_closed_keys(doc, TOP_LEVEL_KEYS, "$", errors)
    if not keys_ok:
        return

    # Basic JSON types for top-level scalar fields
    if not isinstance(doc["schema"], str):
        _add_error(errors, "R-1", "schema", "must be a string")
    elif doc["schema"] != SCHEMA_ID:
        _add_error(
            errors,
            "R-1",
            "schema",
            f"expected {SCHEMA_ID!r}, got {doc['schema']!r}",
        )

    if not isinstance(doc["registration_id"], str):
        _add_error(errors, "R-1", "registration_id", "must be a string")
    elif not _is_valid_registration_id(doc["registration_id"]):
        _add_error(
            errors,
            "R-1",
            "registration_id",
            "invalid path-safe registration_id format",
        )

    if not is_exact_int(doc["attempt_index"]):
        _add_error(errors, "R-1", "attempt_index", "must be an exact integer")
    if not is_exact_int(doc["max_attempts_M"]):
        _add_error(errors, "R-1", "max_attempts_M", "must be an exact integer")
    if not is_exact_bool(doc["exploratory"]):
        _add_error(errors, "R-1", "exploratory", "must be a boolean")
    if not isinstance(doc["profile"], str):
        _add_error(errors, "R-1", "profile", "must be a string")

    for int_field in ("n", "k_main", "k_pilot", "pilot_clusters"):
        if not is_exact_int(doc[int_field]):
            _add_error(errors, "R-1", int_field, "must be an exact integer")

    if not isinstance(doc["signflip_seed_sha256"], str):
        _add_error(errors, "R-1", "signflip_seed_sha256", "must be a string")
    elif not RE_HEX64.fullmatch(doc["signflip_seed_sha256"]):
        _add_error(
            errors,
            "R-1",
            "signflip_seed_sha256",
            "must be 64-character lowercase hex",
        )

    if not isinstance(doc["budget_authorization_sha256"], str):
        _add_error(
            errors, "R-1", "budget_authorization_sha256", "must be a string"
        )

    if not isinstance(doc["credential_injection"], str):
        _add_error(errors, "R-1", "credential_injection", "must be a string")
    elif doc["credential_injection"] != REQUIRED_CREDENTIAL_INJECTION:
        _add_error(
            errors,
            "R-1",
            "credential_injection",
            f"must equal {REQUIRED_CREDENTIAL_INJECTION!r}",
        )

    if not isinstance(doc["eval_root"], str):
        _add_error(errors, "R-1", "eval_root", "must be a string")
    else:
        eval_root_err = _is_valid_eval_root(doc["eval_root"], repo_root)
        if eval_root_err is not None:
            _add_error(errors, "R-1", "eval_root", eval_root_err)

    if not is_exact_int(doc["deletion_due_days"]):
        _add_error(
            errors, "R-1", "deletion_due_days", "must be an exact integer"
        )
    elif not (1 <= doc["deletion_due_days"] <= MAX_DELETION_DUE_DAYS):
        _add_error(
            errors,
            "R-1",
            "deletion_due_days",
            f"must be in 1..{MAX_DELETION_DUE_DAYS}",
        )

    # exec_profile (12 keys; loopback checked as dict | None only here)
    ep = doc["exec_profile"]
    if not isinstance(ep, dict):
        _add_error(errors, "R-1", "exec_profile", "must be an object")
    elif _check_closed_keys(ep, EXEC_PROFILE_KEYS, "exec_profile", errors):
        harness = ep["harness"]
        if not isinstance(harness, dict):
            _add_error(
                errors, "R-1", "exec_profile.harness", "must be an object"
            )
        elif _check_closed_keys(
            harness, HARNESS_KEYS, "exec_profile.harness", errors
        ):
            if not isinstance(harness["name"], str):
                _add_error(
                    errors,
                    "R-1",
                    "exec_profile.harness.name",
                    "must be a string",
                )
            if not isinstance(harness["version_exact"], str):
                _add_error(
                    errors,
                    "R-1",
                    "exec_profile.harness.version_exact",
                    "must be a string",
                )

        for str_key in (
            "host_class",
            "model_version_string",
            "endpoint_class",
            "credential_kind",
            "effort",
            "toolset_digest",
            "context_management",
            "endpoint",
        ):
            if not isinstance(ep[str_key], str):
                _add_error(
                    errors, "R-1", f"exec_profile.{str_key}", "must be a string"
                )

        if not is_exact_int(ep["max_output_tokens"]):
            _add_error(
                errors,
                "R-1",
                "exec_profile.max_output_tokens",
                "must be an exact integer",
            )

        sampling = ep["sampling"]
        if not isinstance(sampling, dict):
            _add_error(
                errors, "R-1", "exec_profile.sampling", "must be an object"
            )
        elif _check_closed_keys(
            sampling,
            SAMPLING_ALLOWED_KEYS,
            "exec_profile.sampling",
            errors,
            optional=frozenset({"params"}),
        ):
            if not isinstance(sampling["mode"], str):
                _add_error(
                    errors,
                    "R-1",
                    "exec_profile.sampling.mode",
                    "must be a string",
                )
            if "params" in sampling and not isinstance(
                sampling["params"], dict
            ):
                _add_error(
                    errors,
                    "R-1",
                    "exec_profile.sampling.params",
                    "must be an object",
                )

        loopback = ep["loopback"]
        if loopback is not None and not isinstance(loopback, dict):
            _add_error(
                errors,
                "R-1",
                "exec_profile.loopback",
                "must be an object or null",
            )

    # grader (3 keys; value/range/git checks belong in R-17)
    grader = doc["grader"]
    if not isinstance(grader, dict):
        _add_error(errors, "R-1", "grader", "must be an object")
    elif _check_closed_keys(grader, GRADER_KEYS, "grader", errors):
        if not isinstance(grader["dir"], str):
            _add_error(errors, "R-1", "grader.dir", "must be a string")
        if not isinstance(grader["tree_sha"], str):
            _add_error(errors, "R-1", "grader.tree_sha", "must be a string")
        if not is_exact_int(grader["timeout_secs"]):
            _add_error(
                errors, "R-1", "grader.timeout_secs", "must be an exact integer"
            )

    # decision_config (2 keys)
    dc = doc["decision_config"]
    if not isinstance(dc, dict):
        _add_error(errors, "R-1", "decision_config", "must be an object")
    elif _check_closed_keys(
        dc, DECISION_CONFIG_KEYS, "decision_config", errors
    ):
        if not isinstance(dc["host_class"], str):
            _add_error(
                errors, "R-1", "decision_config.host_class", "must be a string"
            )
        if not isinstance(dc["model_version_string"], str):
            _add_error(
                errors,
                "R-1",
                "decision_config.model_version_string",
                "must be a string",
            )

    # cost_metric (kind required, price_snapshot optional dict | None)
    cm = doc["cost_metric"]
    if not isinstance(cm, dict):
        _add_error(errors, "R-1", "cost_metric", "must be an object")
    elif _check_closed_keys(
        cm,
        COST_METRIC_ALLOWED_KEYS,
        "cost_metric",
        errors,
        optional=frozenset({"price_snapshot"}),
    ):
        if not isinstance(cm["kind"], str):
            _add_error(errors, "R-1", "cost_metric.kind", "must be a string")
        if "price_snapshot" in cm and cm["price_snapshot"] is not None:
            ps = cm["price_snapshot"]
            if not isinstance(ps, dict):
                _add_error(
                    errors,
                    "R-1",
                    "cost_metric.price_snapshot",
                    "must be an object or null",
                )
            elif _check_closed_keys(
                ps, PRICE_SNAPSHOT_KEYS, "cost_metric.price_snapshot", errors
            ):
                for str_k in ("source_url", "retrieved_at_utc", "sha256"):
                    if not isinstance(ps[str_k], str):
                        _add_error(
                            errors,
                            "R-1",
                            f"cost_metric.price_snapshot.{str_k}",
                            "must be a string",
                        )
                for int_k in (
                    "input_micros_per_mtok",
                    "output_micros_per_mtok",
                ):
                    if not is_exact_int(ps[int_k]):
                        _add_error(
                            errors,
                            "R-1",
                            f"cost_metric.price_snapshot.{int_k}",
                            "must be an exact integer",
                        )
                uf = ps["usage_fields"]
                if not isinstance(uf, dict):
                    _add_error(
                        errors,
                        "R-1",
                        "cost_metric.price_snapshot.usage_fields",
                        "must be an object",
                    )
                elif _check_closed_keys(
                    uf,
                    USAGE_FIELDS_KEYS,
                    "cost_metric.price_snapshot.usage_fields",
                    errors,
                ):
                    if not isinstance(uf["input"], str):
                        _add_error(
                            errors,
                            "R-1",
                            "cost_metric.price_snapshot.usage_fields.input",
                            "must be a string",
                        )
                    if not isinstance(uf["output"], str):
                        _add_error(
                            errors,
                            "R-1",
                            "cost_metric.price_snapshot.usage_fields.output",
                            "must be a string",
                        )
                oc = ps["other_categories"]
                if not isinstance(oc, list):
                    _add_error(
                        errors,
                        "R-1",
                        "cost_metric.price_snapshot.other_categories",
                        "must be a list",
                    )
                else:
                    for idx, item in enumerate(oc):
                        loc = f"cost_metric.price_snapshot.other_categories[{idx}]"
                        if not isinstance(item, dict):
                            _add_error(errors, "R-1", loc, "must be an object")
                        elif _check_closed_keys(
                            item, OTHER_CATEGORY_KEYS, loc, errors
                        ):
                            if not isinstance(item["usage_field"], str):
                                _add_error(
                                    errors,
                                    "R-1",
                                    f"{loc}.usage_field",
                                    "must be a string",
                                )
                            if not isinstance(item["kind"], str):
                                _add_error(
                                    errors,
                                    "R-1",
                                    f"{loc}.kind",
                                    "must be a string",
                                )
                            if not is_exact_int(item["micros_per_mtok"]):
                                _add_error(
                                    errors,
                                    "R-1",
                                    f"{loc}.micros_per_mtok",
                                    "must be an exact integer",
                                )
                sf = ps["subset_fields"]
                if not isinstance(sf, list):
                    _add_error(
                        errors,
                        "R-1",
                        "cost_metric.price_snapshot.subset_fields",
                        "must be a list",
                    )
                else:
                    for idx, item in enumerate(sf):
                        if not isinstance(item, str):
                            _add_error(
                                errors,
                                "R-1",
                                f"cost_metric.price_snapshot.subset_fields[{idx}]",
                                "must be a string",
                            )

    # terms_snapshot (list of 5-key objects)
    ts = doc["terms_snapshot"]
    if not isinstance(ts, list):
        _add_error(errors, "R-1", "terms_snapshot", "must be a list")
    else:
        for idx, entry in enumerate(ts):
            loc = f"terms_snapshot[{idx}]"
            if not isinstance(entry, dict):
                _add_error(errors, "R-1", loc, "must be an object")
            elif _check_closed_keys(entry, TERMS_ENTRY_KEYS, loc, errors):
                for key in TERMS_ENTRY_KEYS:
                    if not isinstance(entry[key], str):
                        _add_error(
                            errors, "R-1", f"{loc}.{key}", "must be a string"
                        )

    # dev_repositories and holdout_repositories
    for repo_list_key in ("dev_repositories", "holdout_repositories"):
        repos = doc[repo_list_key]
        if not isinstance(repos, list):
            _add_error(errors, "R-1", repo_list_key, "must be a list")
        else:
            for idx, entry in enumerate(repos):
                loc = f"{repo_list_key}[{idx}]"
                if not isinstance(entry, dict):
                    _add_error(errors, "R-1", loc, "must be an object")
                elif _check_closed_keys(entry, REPO_ENTRY_KEYS, loc, errors):
                    if not isinstance(entry["repo_url"], str):
                        _add_error(
                            errors,
                            "R-1",
                            f"{loc}.repo_url",
                            "must be a string",
                        )
                    if not isinstance(entry["base_commit"], str):
                        _add_error(
                            errors,
                            "R-1",
                            f"{loc}.base_commit",
                            "must be a string",
                        )

    # sampler_commitment (5 keys; pool/exposure hashes validated in R-12)
    sc = doc["sampler_commitment"]
    if not isinstance(sc, dict):
        _add_error(errors, "R-1", "sampler_commitment", "must be an object")
    elif _check_closed_keys(
        sc, SAMPLER_COMMITMENT_KEYS, "sampler_commitment", errors
    ):
        for key in SAMPLER_COMMITMENT_KEYS:
            if not isinstance(sc[key], str):
                _add_error(
                    errors,
                    "R-1",
                    f"sampler_commitment.{key}",
                    "must be a string",
                )
        if isinstance(sc["algorithm"], str) and sc["algorithm"] != SAMPLER_ALGORITHM:
            _add_error(
                errors,
                "R-1",
                "sampler_commitment.algorithm",
                f"expected {SAMPLER_ALGORITHM!r}",
            )
        if isinstance(sc["seed_sha256"], str) and not RE_HEX64.fullmatch(
            sc["seed_sha256"]
        ):
            _add_error(
                errors,
                "R-1",
                "sampler_commitment.seed_sha256",
                "must be 64-character lowercase hex",
            )

    # canary (3 keys)
    canary = doc["canary"]
    if not isinstance(canary, dict):
        _add_error(errors, "R-1", "canary", "must be an object")
    elif _check_closed_keys(canary, CANARY_KEYS, "canary", errors):
        if not isinstance(canary["probe_set_sha256"], str):
            _add_error(
                errors, "R-1", "canary.probe_set_sha256", "must be a string"
            )
        elif not RE_HEX64.fullmatch(canary["probe_set_sha256"]):
            _add_error(
                errors,
                "R-1",
                "canary.probe_set_sha256",
                "must be 64-character lowercase hex",
            )
        if not is_exact_int(canary["probes"]):
            _add_error(
                errors, "R-1", "canary.probes", "must be an exact integer"
            )
        elif canary["probes"] != REQUIRED_CANARY_PROBES:
            _add_error(
                errors,
                "R-1",
                "canary.probes",
                f"must equal {REQUIRED_CANARY_PROBES}",
            )
        if not is_exact_int(canary["k"]):
            _add_error(errors, "R-1", "canary.k", "must be an exact integer")
        elif canary["k"] != REQUIRED_CANARY_K:
            _add_error(
                errors, "R-1", "canary.k", f"must equal {REQUIRED_CANARY_K}"
            )

    # pilot_caps (positive ints in R-1; upper caps in R-13)
    pc = doc["pilot_caps"]
    if not isinstance(pc, dict):
        _add_error(errors, "R-1", "pilot_caps", "must be an object")
    elif _check_closed_keys(pc, PILOT_CAPS_KEYS, "pilot_caps", errors):
        for key in ("spend_usd_micros", "input_tokens", "output_tokens"):
            if not is_exact_int(pc[key]):
                _add_error(
                    errors,
                    "R-1",
                    f"pilot_caps.{key}",
                    "must be an exact integer",
                )
            elif pc[key] < 1:
                _add_error(
                    errors,
                    "R-1",
                    f"pilot_caps.{key}",
                    "must be a positive integer >= 1",
                )

    # network_allowlist & arms basic list-of-str types
    for list_key in ("network_allowlist", "arms"):
        lst = doc[list_key]
        if not isinstance(lst, list):
            _add_error(errors, "R-1", list_key, "must be a list")
        else:
            for idx, item in enumerate(lst):
                if not isinstance(item, str):
                    _add_error(
                        errors, "R-1", f"{list_key}[{idx}]", "must be a string"
                    )


def _is_valid_exact_version(version: str) -> bool:
    if not version or version != version.strip():
        return False
    if not version.isascii() or _has_control_or_nul(version):
        return False
    if any(ch.isspace() for ch in version):
        return False
    if len(version) > 64:
        return False
    if version.lower() in {"latest", "any", "current", "stable", "nightly"}:
        return False
    if any(ch in VERSION_FORBIDDEN_CHARS for ch in version):
        return False
    if not any(ch.isdigit() for ch in version):
        return False
    segments = version.split(".")
    if any(seg == "" or seg.lower() == "x" for seg in segments):
        return False
    return True


def _validate_layer2_r3(
    doc: dict[str, Any], errors: list[dict[str, str]]
) -> None:
    """Layer 2 (R-3): exec_profile basic formats excluding R-4/R-6/R-7 fields."""
    ep = doc["exec_profile"]
    harness = ep["harness"]

    h_name = harness["name"]
    if (
        not h_name
        or h_name != h_name.strip()
        or not h_name.isascii()
        or _has_control_or_nul(h_name)
        or len(h_name) > 64
    ):
        _add_error(
            errors,
            "R-3",
            "exec_profile.harness.name",
            "must be non-empty trimmed ASCII (1..64 bytes)",
        )

    h_ver = harness["version_exact"]
    if not _is_valid_exact_version(h_ver):
        _add_error(
            errors,
            "R-3",
            "exec_profile.harness.version_exact",
            f"must be an exact pinned version (ranges/wildcards/'latest' forbidden): {h_ver!r}",
        )

    if not RE_HOST_CLASS.fullmatch(ep["host_class"]):
        _add_error(
            errors,
            "R-3",
            "exec_profile.host_class",
            "must match ^[a-z0-9-]{1,32}$",
        )

    if not _is_valid_trimmed_text(ep["model_version_string"], max_bytes=128):
        _add_error(
            errors,
            "R-3",
            "exec_profile.model_version_string",
            "must be trimmed non-empty UTF-8 (1..128 bytes, no control chars)",
        )

    effort = ep["effort"]
    if effort != "vendor_default" and not _is_valid_trimmed_text(
        effort, max_bytes=32
    ):
        _add_error(
            errors,
            "R-3",
            "exec_profile.effort",
            "must be 'vendor_default' or a trimmed 1..32-byte tier name",
        )

    sampling = ep["sampling"]
    mode = sampling["mode"]
    if mode == "vendor_default":
        if "params" in sampling:
            _add_error(
                errors,
                "R-3",
                "exec_profile.sampling",
                "mode='vendor_default' must not include 'params'",
            )
    elif mode == "explicit":
        if "params" not in sampling or not sampling["params"]:
            _add_error(
                errors,
                "R-3",
                "exec_profile.sampling.params",
                "mode='explicit' requires a non-empty 'params' object",
            )
    else:
        _add_error(
            errors,
            "R-3",
            "exec_profile.sampling.mode",
            f"must be 'vendor_default' or 'explicit', got {mode!r}",
        )

    if not RE_HEX64.fullmatch(ep["toolset_digest"]):
        _add_error(
            errors,
            "R-3",
            "exec_profile.toolset_digest",
            "must be 64-character lowercase hex",
        )

    if not _is_valid_trimmed_text(ep["context_management"], max_bytes=64):
        _add_error(
            errors,
            "R-3",
            "exec_profile.context_management",
            "must be trimmed non-empty UTF-8 (1..64 bytes, no control chars)",
        )

    if ep["max_output_tokens"] < 1:
        _add_error(
            errors,
            "R-3",
            "exec_profile.max_output_tokens",
            "must be >= 1",
        )


def _check_r2(doc: dict[str, Any], errors: list[dict[str, str]]) -> None:
    if doc["profile"] != REQUIRED_PROFILE:
        _add_error(
            errors,
            "R-2",
            "profile",
            f"expected {REQUIRED_PROFILE!r}, got {doc['profile']!r}",
        )


def _check_r4(doc: dict[str, Any], errors: list[dict[str, str]]) -> None:
    ep = doc["exec_profile"]
    endpoint_class = ep["endpoint_class"]
    credential_kind = ep["credential_kind"]
    if credential_kind not in ALLOWED_CREDENTIAL_KINDS:
        _add_error(
            errors,
            "R-4",
            "exec_profile.credential_kind",
            f"credential_kind {credential_kind!r} is not in allowed set {sorted(ALLOWED_CREDENTIAL_KINDS)}",
        )
        return
    if endpoint_class not in ALLOWED_ENDPOINT_CLASSES:
        _add_error(
            errors,
            "R-4",
            "exec_profile.endpoint_class",
            f"endpoint_class {endpoint_class!r} is not in allowed set {sorted(ALLOWED_ENDPOINT_CLASSES)}",
        )
        return
    if (endpoint_class, credential_kind) not in ALLOWED_ENDPOINT_CREDENTIAL_PAIRS:
        _add_error(
            errors,
            "R-4",
            "exec_profile.credential_kind",
            f"credential_kind {credential_kind!r} does not match endpoint_class {endpoint_class!r}",
        )


def _check_r5(doc: dict[str, Any], errors: list[dict[str, str]]) -> None:
    entries = doc["terms_snapshot"]
    if len(entries) < 2:
        _add_error(
            errors,
            "R-5",
            "terms_snapshot",
            "must contain at least 2 entries covering model and harness vendors",
        )
    seen_pairs: set[tuple[str, str]] = set()
    for idx, entry in enumerate(entries):
        loc = f"terms_snapshot[{idx}]"
        if not _is_valid_trimmed_text(entry["vendor"], max_bytes=128):
            _add_error(
                errors,
                "R-5",
                f"{loc}.vendor",
                "must be non-empty trimmed UTF-8 (1..128 bytes)",
            )
        _, url_err = _parse_https_url(entry["url"])
        if url_err is not None:
            _add_error(errors, "R-5", f"{loc}.url", url_err)
        if not _is_valid_utc_timestamp(entry["retrieved_at_utc"]):
            _add_error(
                errors,
                "R-5",
                f"{loc}.retrieved_at_utc",
                "must be calendar-valid ISO-8601 UTC (YYYY-MM-DDTHH:MM:SSZ)",
            )
        if not RE_HEX64.fullmatch(entry["sha256"]):
            _add_error(
                errors,
                "R-5",
                f"{loc}.sha256",
                "must be 64-character lowercase hex",
            )
        if entry["source_grade"] != "first_hand":
            _add_error(
                errors,
                "R-5",
                f"{loc}.source_grade",
                f"expected 'first_hand', got {entry['source_grade']!r}",
            )
        pair = (entry["vendor"], entry["url"])
        if pair in seen_pairs:
            _add_error(
                errors,
                "R-5",
                loc,
                f"duplicate (vendor, url) entry: {pair!r}",
            )
        seen_pairs.add(pair)
    if len(entries) >= 2 and len(seen_pairs) < 2:
        _add_error(
            errors,
            "R-5",
            "terms_snapshot",
            "must include at least 2 distinct (vendor, url) entries",
        )


def _check_r6(doc: dict[str, Any], errors: list[dict[str, str]]) -> None:
    host_class = doc["exec_profile"]["host_class"]
    if host_class in RESTRICTED_HOST_CLASSES:
        _add_error(
            errors,
            "R-6",
            "exec_profile.host_class",
            f"host_class {host_class!r} is restricted",
        )


def _check_r7(doc: dict[str, Any], errors: list[dict[str, str]]) -> None:
    ep = doc["exec_profile"]
    endpoint_class = ep["endpoint_class"]
    loopback = ep["loopback"]
    endpoint = ep["endpoint"]
    allowlist = doc["network_allowlist"]

    if endpoint_class == "loopback":
        if not isinstance(loopback, dict):
            _add_error(
                errors,
                "R-7",
                "exec_profile.loopback",
                "endpoint_class='loopback' requires a 4-key loopback object",
            )
        else:
            actual = set(loopback.keys())
            missing = sorted(LOOPBACK_KEYS - actual)
            unknown = sorted(actual - LOOPBACK_KEYS)
            if missing:
                _add_error(
                    errors,
                    "R-7",
                    "exec_profile.loopback",
                    f"missing loopback keys: {', '.join(missing)}",
                )
            if unknown:
                _add_error(
                    errors,
                    "R-7",
                    "exec_profile.loopback",
                    f"unknown loopback keys: {', '.join(unknown)}",
                )
            if not missing and not unknown:
                for dk in ("weights_digest", "runtime_digest"):
                    val = loopback[dk]
                    if not isinstance(val, str) or not RE_HEX64.fullmatch(val):
                        _add_error(
                            errors,
                            "R-7",
                            f"exec_profile.loopback.{dk}",
                            "must be 64-character lowercase hex",
                        )
                for pk in (
                    "shadow_input_micros_per_mtok",
                    "shadow_output_micros_per_mtok",
                ):
                    val = loopback[pk]
                    if not is_exact_int(val) or val < 1:
                        _add_error(
                            errors,
                            "R-7",
                            f"exec_profile.loopback.{pk}",
                            "must be a positive exact integer >= 1",
                        )
        endpoint_host, ep_err = _parse_loopback_endpoint(endpoint)
        if ep_err is not None:
            _add_error(errors, "R-7", "exec_profile.endpoint", ep_err)
    else:
        if loopback is not None:
            _add_error(
                errors,
                "R-7",
                "exec_profile.loopback",
                f"endpoint_class={endpoint_class!r} requires loopback=null",
            )
        endpoint_host, ep_err = _parse_https_url(endpoint)
        if ep_err is not None:
            _add_error(errors, "R-7", "exec_profile.endpoint", ep_err)

    # Check endpoint host membership in network_allowlist when allowlist is
    # non-empty (an empty network_allowlist is owned by R-15).
    if endpoint_host is not None and allowlist:
        normalized_allowlist = {
            entry if entry in ALLOWED_LOOPBACK_IPS else entry.lower()
            for entry in allowlist
        }
        if endpoint_host not in normalized_allowlist:
            _add_error(
                errors,
                "R-7",
                "exec_profile.endpoint",
                f"endpoint host {endpoint_host!r} is not in network_allowlist",
            )


def _check_r8(doc: dict[str, Any], errors: list[dict[str, str]]) -> None:
    ep = doc["exec_profile"]
    dc = doc["decision_config"]
    if dc["host_class"] != ep["host_class"]:
        _add_error(
            errors,
            "R-8",
            "decision_config.host_class",
            f"decision_config.host_class ({dc['host_class']!r}) != exec_profile.host_class ({ep['host_class']!r})",
        )
    if dc["model_version_string"] != ep["model_version_string"]:
        _add_error(
            errors,
            "R-8",
            "decision_config.model_version_string",
            "decision_config.model_version_string != exec_profile.model_version_string",
        )


def _check_r9(
    doc: dict[str, Any],
    git_reader: _GitCommitReader,
    errors: list[dict[str, str]],
) -> None:
    attempt_index = doc["attempt_index"]
    max_attempts = doc["max_attempts_M"]
    exploratory = doc["exploratory"]

    if max_attempts not in ALLOWED_MAX_ATTEMPTS:
        _add_error(
            errors,
            "R-9",
            "max_attempts_M",
            f"must be in {{1, 2, 3}}, got {max_attempts}",
        )
    if attempt_index < 1:
        _add_error(
            errors,
            "R-9",
            "attempt_index",
            f"must be >= 1, got {attempt_index}",
        )
    if not exploratory and attempt_index > max_attempts:
        _add_error(
            errors,
            "R-9",
            "attempt_index",
            f"attempt_index ({attempt_index}) > max_attempts_M ({max_attempts}) with exploratory=false",
        )

    pilot_tags = git_reader.list_pilot_tags()
    if pilot_tags is None:
        _add_error(
            errors,
            "R-9",
            "max_attempts_M",
            "unable to inspect eval-config-gate0-*-pilot Git tags",
        )
        return
    if not pilot_tags:
        return

    _, earliest_tag = pilot_tags[0]
    earliest_reg = earliest_tag[
        len(PILOT_TAG_PREFIX) : -len(PILOT_TAG_SUFFIX)
    ]
    if not _is_valid_registration_id(earliest_reg):
        _add_error(
            errors,
            "R-9",
            "max_attempts_M",
            f"earliest pilot tag {earliest_tag!r} has invalid registration_id",
        )
        return
    tag_tree = git_reader.resolve_tag_tree(earliest_tag)
    if tag_tree is None:
        _add_error(
            errors,
            "R-9",
            "max_attempts_M",
            f"unable to resolve tree for earliest pilot tag {earliest_tag!r}",
        )
        return
    reg_entry = git_reader.resolve_path(
        ["eval", "gate0", earliest_reg, "registration.json"],
        root_tree_sha=tag_tree,
    )
    if reg_entry is None:
        _add_error(
            errors,
            "R-9",
            "max_attempts_M",
            f"earliest pilot tag {earliest_tag!r} missing eval/gate0/{earliest_reg}/registration.json",
        )
        return
    mode, obj_type, oid = reg_entry
    if mode not in ("100644", "100755") or obj_type != "blob":
        _add_error(
            errors,
            "R-9",
            "max_attempts_M",
            f"earliest pilot tag {earliest_tag!r} registration is not a regular file",
        )
        return
    raw_blob = git_reader.read_blob(oid)
    if raw_blob is None:
        _add_error(
            errors,
            "R-9",
            "max_attempts_M",
            f"unable to read registration blob from earliest pilot tag {earliest_tag!r}",
        )
        return
    try:
        earliest_doc = loads_strict_json(raw_blob)
    except StrictJsonError as exc:
        _add_error(
            errors,
            "R-9",
            "max_attempts_M",
            f"earliest pilot tag {earliest_tag!r} registration invalid JSON: {exc}",
        )
        return
    if (
        not isinstance(earliest_doc, dict)
        or not is_exact_int(earliest_doc.get("max_attempts_M"))
        or earliest_doc["max_attempts_M"] not in ALLOWED_MAX_ATTEMPTS
    ):
        _add_error(
            errors,
            "R-9",
            "max_attempts_M",
            f"earliest pilot tag {earliest_tag!r} has invalid max_attempts_M",
        )
        return
    earliest_m = earliest_doc["max_attempts_M"]
    if max_attempts != earliest_m:
        _add_error(
            errors,
            "R-9",
            "max_attempts_M",
            f"max_attempts_M ({max_attempts}) differs from earliest pilot tag {earliest_tag!r} ({earliest_m})",
        )


def _check_r10(doc: dict[str, Any], errors: list[dict[str, str]]) -> None:
    cm = doc["cost_metric"]
    kind = cm["kind"]
    ps = cm.get("price_snapshot")
    endpoint_class = doc["exec_profile"]["endpoint_class"]

    if kind not in ALLOWED_COST_KINDS:
        _add_error(
            errors,
            "R-10",
            "cost_metric.kind",
            f"expected one of {sorted(ALLOWED_COST_KINDS)}, got {kind!r}",
        )
        return

    if kind == "shadow_usd":
        if endpoint_class != "loopback":
            _add_error(
                errors,
                "R-10",
                "cost_metric.kind",
                f"cost_metric.kind='shadow_usd' is only permitted with endpoint_class='loopback' (got {endpoint_class!r})",
            )
        if ps is not None:
            _add_error(
                errors,
                "R-10",
                "cost_metric.price_snapshot",
                "cost_metric.kind='shadow_usd' requires price_snapshot=null (or omitted)",
            )
        return

    # kind == "usd"
    if ps is None:
        _add_error(
            errors,
            "R-10",
            "cost_metric.price_snapshot",
            "cost_metric.kind='usd' requires a non-null price_snapshot",
        )
        return

    _, url_err = _parse_https_url(ps["source_url"])
    if url_err is not None:
        _add_error(
            errors, "R-10", "cost_metric.price_snapshot.source_url", url_err
        )
    if not _is_valid_utc_timestamp(ps["retrieved_at_utc"]):
        _add_error(
            errors,
            "R-10",
            "cost_metric.price_snapshot.retrieved_at_utc",
            "must be calendar-valid ISO-8601 UTC (YYYY-MM-DDTHH:MM:SSZ)",
        )
    if not RE_HEX64.fullmatch(ps["sha256"]):
        _add_error(
            errors,
            "R-10",
            "cost_metric.price_snapshot.sha256",
            "must be 64-character lowercase hex",
        )
    if ps["input_micros_per_mtok"] <= 0:
        _add_error(
            errors,
            "R-10",
            "cost_metric.price_snapshot.input_micros_per_mtok",
            "must be > 0",
        )
    if ps["output_micros_per_mtok"] <= 0:
        _add_error(
            errors,
            "R-10",
            "cost_metric.price_snapshot.output_micros_per_mtok",
            "must be > 0",
        )

    uf = ps["usage_fields"]
    uf_in = uf["input"]
    uf_out = uf["output"]
    for label, val in (("input", uf_in), ("output", uf_out)):
        if (
            not val
            or val != val.strip()
            or any(ch.isspace() for ch in val)
            or _has_control_or_nul(val)
        ):
            _add_error(
                errors,
                "R-10",
                f"cost_metric.price_snapshot.usage_fields.{label}",
                "must be a non-empty field path without whitespace or control chars",
            )
    if uf_in == uf_out:
        _add_error(
            errors,
            "R-10",
            "cost_metric.price_snapshot.usage_fields",
            "input and output usage_fields must be distinct",
        )

    category_fields = {uf_in, uf_out}
    for idx, cat in enumerate(ps["other_categories"]):
        loc = f"cost_metric.price_snapshot.other_categories[{idx}]"
        c_field = cat["usage_field"]
        if (
            not c_field
            or c_field != c_field.strip()
            or any(ch.isspace() for ch in c_field)
            or _has_control_or_nul(c_field)
        ):
            _add_error(
                errors,
                "R-10",
                f"{loc}.usage_field",
                "must be a non-empty field path without whitespace or control chars",
            )
        elif c_field in category_fields:
            _add_error(
                errors,
                "R-10",
                f"{loc}.usage_field",
                f"duplicate usage_field {c_field!r}",
            )
        category_fields.add(c_field)
        if cat["kind"] not in ("input", "output"):
            _add_error(
                errors,
                "R-10",
                f"{loc}.kind",
                f"must be 'input' or 'output', got {cat['kind']!r}",
            )
        if cat["micros_per_mtok"] <= 0:
            _add_error(
                errors,
                "R-10",
                f"{loc}.micros_per_mtok",
                "must be > 0",
            )

    seen_subsets: set[str] = set()
    for idx, s_field in enumerate(ps["subset_fields"]):
        loc = f"cost_metric.price_snapshot.subset_fields[{idx}]"
        if (
            not s_field
            or s_field != s_field.strip()
            or any(ch.isspace() for ch in s_field)
            or _has_control_or_nul(s_field)
        ):
            _add_error(
                errors,
                "R-10",
                loc,
                "must be a non-empty field path without whitespace or control chars",
            )
        elif s_field in seen_subsets:
            _add_error(
                errors, "R-10", loc, f"duplicate subset_field {s_field!r}"
            )
        elif s_field in category_fields:
            _add_error(
                errors,
                "R-10",
                loc,
                f"subset_field {s_field!r} collides with a billed usage_field",
            )
        seen_subsets.add(s_field)


def _check_r11(doc: dict[str, Any], errors: list[dict[str, str]]) -> None:
    if doc["n"] != REQUIRED_N:
        _add_error(
            errors, "R-11", "n", f"expected {REQUIRED_N}, got {doc['n']}"
        )
    if doc["k_main"] != REQUIRED_K_MAIN:
        _add_error(
            errors,
            "R-11",
            "k_main",
            f"expected {REQUIRED_K_MAIN}, got {doc['k_main']}",
        )
    if doc["k_pilot"] != REQUIRED_K_PILOT:
        _add_error(
            errors,
            "R-11",
            "k_pilot",
            f"expected {REQUIRED_K_PILOT}, got {doc['k_pilot']}",
        )
    if doc["pilot_clusters"] != REQUIRED_PILOT_CLUSTERS:
        _add_error(
            errors,
            "R-11",
            "pilot_clusters",
            f"expected {REQUIRED_PILOT_CLUSTERS}, got {doc['pilot_clusters']}",
        )

    dev_repos = doc["dev_repositories"]
    holdout_repos = doc["holdout_repositories"]

    if len(dev_repos) < MIN_DEV_REPOSITORIES:
        _add_error(
            errors,
            "R-11",
            "dev_repositories",
            f"must contain at least {MIN_DEV_REPOSITORIES} repositories, got {len(dev_repos)}",
        )
    if len(holdout_repos) != REQUIRED_HOLDOUT_REPOSITORIES:
        _add_error(
            errors,
            "R-11",
            "holdout_repositories",
            f"must contain exactly {REQUIRED_HOLDOUT_REPOSITORIES} repositories, got {len(holdout_repos)}",
        )

    dev_urls: set[str] = set()
    for idx, entry in enumerate(dev_repos):
        loc = f"dev_repositories[{idx}]"
        url = entry["repo_url"]
        if (
            not url
            or url != url.strip()
            or any(ch.isspace() for ch in url)
            or _has_control_or_nul(url)
        ):
            _add_error(
                errors, "R-11", f"{loc}.repo_url", "must be a non-empty URL"
            )
        elif url in dev_urls:
            _add_error(
                errors,
                "R-11",
                f"{loc}.repo_url",
                f"duplicate repo_url in dev_repositories: {url!r}",
            )
        dev_urls.add(url)
        if not RE_HEX40.fullmatch(entry["base_commit"]):
            _add_error(
                errors,
                "R-11",
                f"{loc}.base_commit",
                "must be 40-character lowercase hex commit SHA",
            )

    holdout_urls: set[str] = set()
    for idx, entry in enumerate(holdout_repos):
        loc = f"holdout_repositories[{idx}]"
        url = entry["repo_url"]
        if (
            not url
            or url != url.strip()
            or any(ch.isspace() for ch in url)
            or _has_control_or_nul(url)
        ):
            _add_error(
                errors, "R-11", f"{loc}.repo_url", "must be a non-empty URL"
            )
        elif url in holdout_urls:
            _add_error(
                errors,
                "R-11",
                f"{loc}.repo_url",
                f"duplicate repo_url in holdout_repositories: {url!r}",
            )
        holdout_urls.add(url)
        if not RE_HEX40.fullmatch(entry["base_commit"]):
            _add_error(
                errors,
                "R-11",
                f"{loc}.base_commit",
                "must be 40-character lowercase hex commit SHA",
            )

    overlap = sorted(dev_urls & holdout_urls)
    if overlap:
        _add_error(
            errors,
            "R-11",
            "dev_repositories",
            f"dev_repositories and holdout_repositories overlap on repo_url: {overlap}",
        )


def _parse_cluster_pool(
    raw_bytes: bytes, path_label: str
) -> tuple[dict[str, Any] | None, str | None]:
    try:
        parsed = loads_strict_json(raw_bytes)
    except StrictJsonError as exc:
        return None, f"{path_label}: invalid strict JSON: {exc}"
    if not isinstance(parsed, dict):
        return None, f"{path_label}: pool root must be a JSON object"
    if set(parsed.keys()) != CLUSTER_POOL_KEYS:
        return (
            None,
            f"{path_label}: pool keys must be {sorted(CLUSTER_POOL_KEYS)}",
        )
    if parsed["schema"] != CLUSTER_POOL_SCHEMA:
        return (
            None,
            f"{path_label}: expected schema {CLUSTER_POOL_SCHEMA!r}",
        )
    if not isinstance(parsed["pool_id"], str) or not _is_valid_trimmed_text(
        parsed["pool_id"], max_bytes=128
    ):
        return None, f"{path_label}: invalid pool_id"
    if parsed["kind"] not in ("dev", "holdout"):
        return None, f"{path_label}: kind must be 'dev' or 'holdout'"
    clusters = parsed["clusters"]
    if not isinstance(clusters, list) or not clusters:
        return None, f"{path_label}: clusters must be a non-empty list"

    seen_ids: set[str] = set()
    for idx, cluster in enumerate(clusters):
        if not isinstance(cluster, dict):
            return None, f"{path_label}: clusters[{idx}] must be an object"
        if set(cluster.keys()) != CLUSTER_ENTRY_KEYS:
            return (
                None,
                f"{path_label}: clusters[{idx}] keys mismatch",
            )
        cid = cluster["cluster_id"]
        if not _is_valid_cluster_id(cid):
            return None, f"{path_label}: clusters[{idx}].cluster_id invalid"
        if cid in seen_ids:
            return (
                None,
                f"{path_label}: duplicate cluster_id {cid!r}",
            )
        seen_ids.add(cid)
        if not isinstance(cluster["repo_url"], str) or not cluster["repo_url"].strip():
            return None, f"{path_label}: clusters[{idx}].repo_url invalid"
        if not isinstance(cluster["base_commit"], str) or not RE_HEX40.fullmatch(
            cluster["base_commit"]
        ):
            return None, f"{path_label}: clusters[{idx}].base_commit invalid"
        for text_key in (
            "parent_template",
            "source",
            "exposure_status",
            "dedup_group",
        ):
            val = cluster[text_key]
            if not isinstance(val, str) or not _is_valid_trimmed_text(
                val, max_bytes=256
            ):
                return (
                    None,
                    f"{path_label}: clusters[{idx}].{text_key} invalid",
                )
        if not isinstance(
            cluster["content_sha256"], str
        ) or not RE_HEX64.fullmatch(cluster["content_sha256"]):
            return (
                None,
                f"{path_label}: clusters[{idx}].content_sha256 invalid",
            )
        subtasks = cluster["subtasks"]
        if not isinstance(subtasks, list) or len(subtasks) != 3:
            return (
                None,
                f"{path_label}: clusters[{idx}].subtasks must have length 3",
            )
        if any(
            not isinstance(st, str) or not _is_valid_trimmed_text(st, max_bytes=128)
            for st in subtasks
        ) or len(set(subtasks)) != 3:
            return (
                None,
                f"{path_label}: clusters[{idx}].subtasks must be 3 distinct non-empty strings",
            )
    return parsed, None


def _collect_exposure_ids(
    git_reader: _GitCommitReader, errors: list[dict[str, str]]
) -> set[str] | None:
    """Collect union of exposed cluster_ids from eval/exposure/*.json and reports/gate0/*/outcomes.json(l)."""
    exposed: set[str] = set()
    failed = False

    # 1. eval/exposure/*.json
    exp_dir = git_reader.resolve_path(["eval", "exposure"])
    if exp_dir is not None:
        exp_mode, exp_type, exp_oid = exp_dir
        if exp_mode != "040000" or exp_type != "tree":
            _add_error(
                errors,
                "R-12",
                "sampler_commitment.exposure_set_sha256",
                "eval/exposure is not a regular Git tree",
            )
            failed = True
        else:
            entries = git_reader.list_tree(exp_oid)
            if entries is None:
                _add_error(
                    errors,
                    "R-12",
                    "sampler_commitment.exposure_set_sha256",
                    "unable to list eval/exposure tree",
                )
                failed = True
            else:
                for name in sorted(entries):
                    if not name.endswith(".json"):
                        continue
                    mode, obj_type, oid = entries[name]
                    if mode not in ("100644", "100755") or obj_type != "blob":
                        _add_error(
                            errors,
                            "R-12",
                            "sampler_commitment.exposure_set_sha256",
                            f"eval/exposure/{name} is not a regular file",
                        )
                        failed = True
                        continue
                    raw = git_reader.read_blob(oid)
                    if raw is None:
                        _add_error(
                            errors,
                            "R-12",
                            "sampler_commitment.exposure_set_sha256",
                            f"unable to read eval/exposure/{name}",
                        )
                        failed = True
                        continue
                    try:
                        parsed = loads_strict_json(raw)
                    except StrictJsonError as exc:
                        _add_error(
                            errors,
                            "R-12",
                            "sampler_commitment.exposure_set_sha256",
                            f"eval/exposure/{name} invalid JSON: {exc}",
                        )
                        failed = True
                        continue
                    if not isinstance(parsed, list):
                        _add_error(
                            errors,
                            "R-12",
                            "sampler_commitment.exposure_set_sha256",
                            f"eval/exposure/{name} must be a JSON array",
                        )
                        failed = True
                        continue
                    for idx, item in enumerate(parsed):
                        if not isinstance(item, dict) or not _is_valid_cluster_id(
                            item.get("cluster_id")
                        ):
                            _add_error(
                                errors,
                                "R-12",
                                "sampler_commitment.exposure_set_sha256",
                                f"eval/exposure/{name}[{idx}] missing valid cluster_id",
                            )
                            failed = True
                            continue
                        exposed.add(item["cluster_id"])

    # 2. reports/gate0/<reg>/outcomes.json and outcomes.jsonl
    gate0_reports = git_reader.resolve_path(["reports", "gate0"])
    if gate0_reports is not None:
        rep_mode, rep_type, rep_oid = gate0_reports
        if rep_mode != "040000" or rep_type != "tree":
            _add_error(
                errors,
                "R-12",
                "sampler_commitment.exposure_set_sha256",
                "reports/gate0 is not a regular Git tree",
            )
            failed = True
        else:
            reg_dirs = git_reader.list_tree(rep_oid)
            if reg_dirs is None:
                _add_error(
                    errors,
                    "R-12",
                    "sampler_commitment.exposure_set_sha256",
                    "unable to list reports/gate0 tree",
                )
                failed = True
            else:
                for reg_name in sorted(reg_dirs):
                    d_mode, d_type, d_oid = reg_dirs[reg_name]
                    if d_mode != "040000" or d_type != "tree":
                        continue
                    files = git_reader.list_tree(d_oid)
                    if files is None:
                        _add_error(
                            errors,
                            "R-12",
                            "sampler_commitment.exposure_set_sha256",
                            f"unable to list reports/gate0/{reg_name}",
                        )
                        failed = True
                        continue
                    for fname in ("outcomes.json", "outcomes.jsonl"):
                        if fname not in files:
                            continue
                        f_mode, f_type, f_oid = files[fname]
                        rel_label = f"reports/gate0/{reg_name}/{fname}"
                        if f_mode not in ("100644", "100755") or f_type != "blob":
                            _add_error(
                                errors,
                                "R-12",
                                "sampler_commitment.exposure_set_sha256",
                                f"{rel_label} is not a regular file",
                            )
                            failed = True
                            continue
                        raw = git_reader.read_blob(f_oid)
                        if raw is None:
                            _add_error(
                                errors,
                                "R-12",
                                "sampler_commitment.exposure_set_sha256",
                                f"unable to read {rel_label}",
                            )
                            failed = True
                            continue
                        if fname == "outcomes.json":
                            try:
                                parsed = loads_strict_json(raw)
                            except StrictJsonError as exc:
                                _add_error(
                                    errors,
                                    "R-12",
                                    "sampler_commitment.exposure_set_sha256",
                                    f"{rel_label} invalid JSON: {exc}",
                                )
                                failed = True
                                continue
                            if isinstance(parsed, dict) and isinstance(
                                parsed.get("outcomes"), list
                            ):
                                rows = parsed["outcomes"]
                            elif isinstance(parsed, list):
                                rows = parsed
                            else:
                                _add_error(
                                    errors,
                                    "R-12",
                                    "sampler_commitment.exposure_set_sha256",
                                    f"{rel_label} must be an array or {{'outcomes': [...]}}",
                                )
                                failed = True
                                continue
                            for idx, row in enumerate(rows):
                                if not isinstance(
                                    row, dict
                                ) or not _is_valid_cluster_id(
                                    row.get("cluster_id")
                                ):
                                    _add_error(
                                        errors,
                                        "R-12",
                                        "sampler_commitment.exposure_set_sha256",
                                        f"{rel_label}[{idx}] missing valid cluster_id",
                                    )
                                    failed = True
                                    continue
                                exposed.add(row["cluster_id"])
                        else:
                            try:
                                text = raw.decode("utf-8", errors="strict")
                            except UnicodeDecodeError as exc:
                                _add_error(
                                    errors,
                                    "R-12",
                                    "sampler_commitment.exposure_set_sha256",
                                    f"{rel_label} invalid UTF-8: {exc}",
                                )
                                failed = True
                                continue
                            for lineno, line in enumerate(
                                text.splitlines(), start=1
                            ):
                                if not line.strip():
                                    continue
                                try:
                                    row = loads_strict_json(line)
                                except StrictJsonError as exc:
                                    _add_error(
                                        errors,
                                        "R-12",
                                        "sampler_commitment.exposure_set_sha256",
                                        f"{rel_label}:{lineno} invalid JSON: {exc}",
                                    )
                                    failed = True
                                    continue
                                if not isinstance(
                                    row, dict
                                ) or not _is_valid_cluster_id(
                                    row.get("cluster_id")
                                ):
                                    _add_error(
                                        errors,
                                        "R-12",
                                        "sampler_commitment.exposure_set_sha256",
                                        f"{rel_label}:{lineno} missing valid cluster_id",
                                    )
                                    failed = True
                                    continue
                                exposed.add(row["cluster_id"])

    return None if failed else exposed


def _check_r12(
    doc: dict[str, Any],
    git_reader: _GitCommitReader,
    errors: list[dict[str, str]],
) -> None:
    sc = doc["sampler_commitment"]
    dev_sha = sc["dev_pool_sha256"]
    holdout_sha = sc["holdout_pool_sha256"]
    exposure_sha = sc["exposure_set_sha256"]

    hashes_valid = True
    for key, val in (
        ("dev_pool_sha256", dev_sha),
        ("holdout_pool_sha256", holdout_sha),
        ("exposure_set_sha256", exposure_sha),
    ):
        if not RE_HEX64.fullmatch(val):
            _add_error(
                errors,
                "R-12",
                f"sampler_commitment.{key}",
                "must be 64-character lowercase hex",
            )
            hashes_valid = False

    if git_reader.error is not None:
        _add_error(errors, "R-12", "sampler_commitment", git_reader.error)
        return

    # 1. Scan eval/pools/*.json at commit
    pools_dir = git_reader.resolve_path(["eval", "pools"])
    matched_dev: list[tuple[str, dict[str, Any]]] = []
    matched_holdout: list[tuple[str, dict[str, Any]]] = []

    if pools_dir is None:
        _add_error(
            errors,
            "R-12",
            "sampler_commitment",
            "eval/pools directory is missing at registration commit",
        )
    else:
        p_mode, p_type, p_oid = pools_dir
        if p_mode != "040000" or p_type != "tree":
            _add_error(
                errors,
                "R-12",
                "sampler_commitment",
                "eval/pools is not a regular Git tree",
            )
        else:
            entries = git_reader.list_tree(p_oid)
            if entries is None:
                _add_error(
                    errors,
                    "R-12",
                    "sampler_commitment",
                    "unable to list eval/pools tree",
                )
            else:
                for name in sorted(entries):
                    if not name.endswith(".json"):
                        continue
                    mode, obj_type, oid = entries[name]
                    if mode not in ("100644", "100755") or obj_type != "blob":
                        continue
                    raw = git_reader.read_blob(oid)
                    if raw is None:
                        continue
                    parsed_pool, parse_err = _parse_cluster_pool(
                        raw, f"eval/pools/{name}"
                    )
                    if parse_err is not None or parsed_pool is None:
                        continue
                    digest = pool_digest(
                        [c["cluster_id"] for c in parsed_pool["clusters"]]
                    )
                    if parsed_pool["kind"] == "dev" and digest == dev_sha:
                        matched_dev.append((name, parsed_pool))
                    elif (
                        parsed_pool["kind"] == "holdout"
                        and digest == holdout_sha
                    ):
                        matched_holdout.append((name, parsed_pool))

        dev_pool: dict[str, Any] | None = None
        holdout_pool: dict[str, Any] | None = None

        if len(matched_dev) == 0:
            _add_error(
                errors,
                "R-12",
                "sampler_commitment.dev_pool_sha256",
                f"no valid kind='dev' pool in eval/pools/ matches digest {dev_sha!r}",
            )
        elif len(matched_dev) > 1:
            _add_error(
                errors,
                "R-12",
                "sampler_commitment.dev_pool_sha256",
                f"ambiguous multiple kind='dev' pools match digest {dev_sha!r}: {[n for n, _ in matched_dev]}",
            )
        else:
            dev_pool = matched_dev[0][1]

        if len(matched_holdout) == 0:
            _add_error(
                errors,
                "R-12",
                "sampler_commitment.holdout_pool_sha256",
                f"no valid kind='holdout' pool in eval/pools/ matches digest {holdout_sha!r}",
            )
        elif len(matched_holdout) > 1:
            _add_error(
                errors,
                "R-12",
                "sampler_commitment.holdout_pool_sha256",
                f"ambiguous multiple kind='holdout' pools match digest {holdout_sha!r}: {[n for n, _ in matched_holdout]}",
            )
        else:
            holdout_pool = matched_holdout[0][1]

        dev_repo_map = {
            r["repo_url"]: r["base_commit"] for r in doc["dev_repositories"]
        }
        holdout_repo_map = {
            r["repo_url"]: r["base_commit"] for r in doc["holdout_repositories"]
        }

        if dev_pool is not None:
            pool_dev_repos = {c["repo_url"] for c in dev_pool["clusters"]}
            if pool_dev_repos != set(dev_repo_map.keys()):
                _add_error(
                    errors,
                    "R-12",
                    "sampler_commitment.dev_pool_sha256",
                    f"dev pool repositories {sorted(pool_dev_repos)} do not match registered dev_repositories {sorted(dev_repo_map.keys())}",
                )
            else:
                for cluster in dev_pool["clusters"]:
                    expected_commit = dev_repo_map[cluster["repo_url"]]
                    if cluster["base_commit"] != expected_commit:
                        _add_error(
                            errors,
                            "R-12",
                            "sampler_commitment.dev_pool_sha256",
                            f"dev pool cluster {cluster['cluster_id']!r} base_commit mismatch for {cluster['repo_url']!r}",
                        )
                        break

        if holdout_pool is not None:
            pool_holdout_repos = {
                c["repo_url"] for c in holdout_pool["clusters"]
            }
            if pool_holdout_repos != set(holdout_repo_map.keys()):
                _add_error(
                    errors,
                    "R-12",
                    "sampler_commitment.holdout_pool_sha256",
                    f"holdout pool repositories {sorted(pool_holdout_repos)} do not match registered holdout_repositories {sorted(holdout_repo_map.keys())}",
                )
            else:
                for cluster in holdout_pool["clusters"]:
                    expected_commit = holdout_repo_map[cluster["repo_url"]]
                    if cluster["base_commit"] != expected_commit:
                        _add_error(
                            errors,
                            "R-12",
                            "sampler_commitment.holdout_pool_sha256",
                            f"holdout pool cluster {cluster['cluster_id']!r} base_commit mismatch for {cluster['repo_url']!r}",
                        )
                        break

        if dev_pool is not None and holdout_pool is not None:
            dev_cids = {c["cluster_id"] for c in dev_pool["clusters"]}
            holdout_cids = {c["cluster_id"] for c in holdout_pool["clusters"]}
            cid_overlap = sorted(dev_cids & holdout_cids)
            if cid_overlap:
                _add_error(
                    errors,
                    "R-12",
                    "sampler_commitment",
                    f"dev and holdout pools overlap on cluster_id: {cid_overlap[:5]}",
                )
            dev_rurls = {c["repo_url"] for c in dev_pool["clusters"]}
            holdout_rurls = {c["repo_url"] for c in holdout_pool["clusters"]}
            rurl_overlap = sorted(dev_rurls & holdout_rurls)
            if rurl_overlap:
                _add_error(
                    errors,
                    "R-12",
                    "sampler_commitment",
                    f"dev and holdout pools overlap on repo_url: {rurl_overlap}",
                )
            dev_dedup = {c["dedup_group"] for c in dev_pool["clusters"]}
            holdout_dedup = {c["dedup_group"] for c in holdout_pool["clusters"]}
            dedup_overlap = sorted(dev_dedup & holdout_dedup)
            if dedup_overlap:
                _add_error(
                    errors,
                    "R-12",
                    "sampler_commitment",
                    f"dev and holdout pools overlap on dedup_group: {dedup_overlap[:5]}",
                )

    # 2. Exposure set digest at registration commit
    exposed = _collect_exposure_ids(git_reader, errors)
    if exposed is not None and RE_HEX64.fullmatch(exposure_sha):
        actual_exp_sha = pool_digest(exposed)
        if actual_exp_sha != exposure_sha:
            _add_error(
                errors,
                "R-12",
                "sampler_commitment.exposure_set_sha256",
                f"exposure_set_sha256 ({exposure_sha}) != actual exposure set digest ({actual_exp_sha})",
            )


def _check_r13(doc: dict[str, Any], errors: list[dict[str, str]]) -> None:
    pc = doc["pilot_caps"]
    if pc["spend_usd_micros"] > MAX_PILOT_SPEND_USD_MICROS:
        _add_error(
            errors,
            "R-13",
            "pilot_caps.spend_usd_micros",
            f"{pc['spend_usd_micros']} exceeds maximum {MAX_PILOT_SPEND_USD_MICROS}",
        )
    if pc["input_tokens"] > MAX_PILOT_INPUT_TOKENS:
        _add_error(
            errors,
            "R-13",
            "pilot_caps.input_tokens",
            f"{pc['input_tokens']} exceeds maximum {MAX_PILOT_INPUT_TOKENS}",
        )
    if pc["output_tokens"] > MAX_PILOT_OUTPUT_TOKENS:
        _add_error(
            errors,
            "R-13",
            "pilot_caps.output_tokens",
            f"{pc['output_tokens']} exceeds maximum {MAX_PILOT_OUTPUT_TOKENS}",
        )


def _check_r14(
    doc: dict[str, Any],
    git_reader: _GitCommitReader,
    errors: list[dict[str, str]],
) -> None:
    expected_sha = doc["budget_authorization_sha256"]
    if not RE_HEX64.fullmatch(expected_sha):
        _add_error(
            errors,
            "R-14",
            "budget_authorization_sha256",
            "must be 64-character lowercase hex",
        )
        return
    if git_reader.error is not None:
        _add_error(
            errors, "R-14", "budget_authorization_sha256", git_reader.error
        )
        return
    reg_id = doc["registration_id"]
    rel_parts = ["eval", "gate0", reg_id, f"budget-auth-gate0-{reg_id}.json"]
    rel_path = "/".join(rel_parts)
    entry = git_reader.resolve_path(rel_parts)
    if entry is None:
        _add_error(
            errors,
            "R-14",
            "budget_authorization_sha256",
            f"budget authorization file missing at commit: {rel_path}",
        )
        return
    mode, obj_type, oid = entry
    if mode not in ("100644", "100755") or obj_type != "blob":
        _add_error(
            errors,
            "R-14",
            "budget_authorization_sha256",
            f"budget authorization path is not a regular file: {rel_path}",
        )
        return
    raw_bytes = git_reader.read_blob(oid)
    if raw_bytes is None:
        _add_error(
            errors,
            "R-14",
            "budget_authorization_sha256",
            f"unable to read budget authorization blob: {rel_path}",
        )
        return
    actual_sha = hashlib.sha256(raw_bytes).hexdigest()
    if actual_sha != expected_sha:
        _add_error(
            errors,
            "R-14",
            "budget_authorization_sha256",
            f"budget_authorization_sha256 ({expected_sha}) != SHA-256 of {rel_path} ({actual_sha})",
        )


def _check_r15(doc: dict[str, Any], errors: list[dict[str, str]]) -> None:
    allowlist = doc["network_allowlist"]
    endpoint_class = doc["exec_profile"]["endpoint_class"]

    if not allowlist:
        _add_error(
            errors,
            "R-15",
            "network_allowlist",
            "network_allowlist must be non-empty",
        )
        return

    seen: set[str] = set()
    for idx, entry in enumerate(allowlist):
        loc = f"network_allowlist[{idx}]"
        if (
            not entry
            or entry != entry.strip()
            or any(ch.isspace() for ch in entry)
            or _has_control_or_nul(entry)
        ):
            _add_error(
                errors,
                "R-15",
                loc,
                "entry must be a non-empty host without whitespace or control chars",
            )
            continue
        if "*" in entry or "?" in entry:
            _add_error(
                errors,
                "R-15",
                loc,
                f"wildcards are forbidden in network_allowlist: {entry!r}",
            )
            continue
        if any(ch in entry for ch in ("/", "[", "]", "@", "#")):
            _add_error(
                errors,
                "R-15",
                loc,
                f"CIDR, brackets, paths, or URL syntax forbidden in network_allowlist: {entry!r}",
            )
            continue

        # Check IP literals (bare IPv4 or bare IPv6)
        is_ip = False
        try:
            ipaddress.ip_address(entry)
            is_ip = True
        except ValueError:
            is_ip = False

        if is_ip:
            if entry in ALLOWED_LOOPBACK_IPS:
                if endpoint_class != "loopback":
                    _add_error(
                        errors,
                        "R-15",
                        loc,
                        f"loopback IP {entry!r} is only permitted when endpoint_class=='loopback'",
                    )
                else:
                    if entry in seen:
                        _add_error(
                            errors,
                            "R-15",
                            loc,
                            f"duplicate network_allowlist entry: {entry!r}",
                        )
                    seen.add(entry)
            else:
                _add_error(
                    errors,
                    "R-15",
                    loc,
                    f"IP address {entry!r} is forbidden in network_allowlist",
                )
            continue

        if ":" in entry:
            _add_error(
                errors,
                "R-15",
                loc,
                f"ports or malformed IPv6 are forbidden in network_allowlist: {entry!r}",
            )
            continue

        if not _is_valid_dns_hostname(entry, require_lowercase=True):
            _add_error(
                errors,
                "R-15",
                loc,
                f"invalid lowercase DNS hostname in network_allowlist: {entry!r}",
            )
            continue

        if entry in seen:
            _add_error(
                errors,
                "R-15",
                loc,
                f"duplicate network_allowlist entry: {entry!r}",
            )
        seen.add(entry)


def _check_r16(doc: dict[str, Any], errors: list[dict[str, str]]) -> None:
    if doc["arms"] != REQUIRED_ARMS:
        _add_error(
            errors,
            "R-16",
            "arms",
            f"expected exact arms {REQUIRED_ARMS!r}, got {doc['arms']!r}",
        )


def _check_r17(
    doc: dict[str, Any],
    git_reader: _GitCommitReader,
    errors: list[dict[str, str]],
) -> None:
    grader = doc["grader"]
    timeout_secs = grader["timeout_secs"]
    if not (MIN_GRADER_TIMEOUT_SECS <= timeout_secs <= MAX_GRADER_TIMEOUT_SECS):
        _add_error(
            errors,
            "R-17",
            "grader.timeout_secs",
            f"must be in {MIN_GRADER_TIMEOUT_SECS}..{MAX_GRADER_TIMEOUT_SECS}, got {timeout_secs}",
        )

    expected_tree_sha = grader["tree_sha"]
    if not RE_HEX40.fullmatch(expected_tree_sha):
        _add_error(
            errors,
            "R-17",
            "grader.tree_sha",
            "must be 40-character lowercase hex Git tree SHA",
        )

    rel_parts = _is_valid_canonical_rel_posix_path(grader["dir"])
    if rel_parts is None:
        _add_error(
            errors,
            "R-17",
            "grader.dir",
            f"must be a canonical relative POSIX directory path without '..': {grader['dir']!r}",
        )
        return

    if git_reader.error is not None:
        _add_error(errors, "R-17", "grader.tree_sha", git_reader.error)
        return

    entry = git_reader.resolve_path(rel_parts)
    if entry is None:
        _add_error(
            errors,
            "R-17",
            "grader.dir",
            f"grader.dir {grader['dir']!r} does not exist as a tree at registration commit",
        )
        return
    mode, obj_type, actual_tree_sha = entry
    if mode != "040000" or obj_type != "tree":
        _add_error(
            errors,
            "R-17",
            "grader.dir",
            f"grader.dir {grader['dir']!r} is not a Git tree (mode={mode}, type={obj_type})",
        )
        return
    if RE_HEX40.fullmatch(expected_tree_sha) and actual_tree_sha != expected_tree_sha:
        _add_error(
            errors,
            "R-17",
            "grader.tree_sha",
            f"grader.tree_sha ({expected_tree_sha}) != Git tree SHA of {grader['dir']!r} ({actual_tree_sha})",
        )


def _finalize_result(
    errors: list[dict[str, str]],
    *,
    exec_profile_sha256: str | None,
    registration_sha256: str | None,
    registration_path: str | None,
    repo_root: Path,
    commit: str | None,
) -> dict[str, Any]:
    classes = sorted(
        {err["class"] for err in errors}, key=lambda c: CLASS_RANK[c]
    )
    return {
        "schema_version": VALIDATION_RESULT_SCHEMA,
        "valid": len(classes) == 0,
        "rejected_classes": classes,
        "errors": errors,
        "exec_profile_sha256": exec_profile_sha256,
        "registration_sha256": registration_sha256,
        "registration_path": registration_path,
        "repo_root": str(repo_root),
        "commit": commit,
    }


def validate_registration_bytes(
    raw: bytes | str,
    *,
    repo_root: Path | str = ".",
    commit: str = "HEAD",
    registration_path: str | None = None,
) -> dict[str, Any]:
    """Validate raw registration JSON bytes/str against 3-layer R-1..R-17 contract."""
    resolved_repo = Path(repo_root).resolve()
    errors: list[dict[str, str]] = []

    try:
        doc = loads_strict_json(raw)
    except StrictJsonError as exc:
        _add_error(errors, "R-1", "$", str(exc))
        return _finalize_result(
            errors,
            exec_profile_sha256=None,
            registration_sha256=None,
            registration_path=registration_path,
            repo_root=resolved_repo,
            commit=None,
        )

    reg_sha: str | None = None
    ep_sha: str | None = None
    if isinstance(doc, dict):
        try:
            reg_sha = jcs_sha256(doc)
        except ValueError:
            reg_sha = None
        if isinstance(doc.get("exec_profile"), dict):
            try:
                ep_sha = jcs_sha256(doc["exec_profile"])
            except ValueError:
                ep_sha = None

    # Layer 1 (R-1 ONLY; exit immediately if triggered)
    _validate_layer1(doc, resolved_repo, errors)
    if errors:
        return _finalize_result(
            errors,
            exec_profile_sha256=ep_sha,
            registration_sha256=reg_sha,
            registration_path=registration_path,
            repo_root=resolved_repo,
            commit=None,
        )

    # Layer 2 (R-3 ONLY; exit immediately if triggered)
    _validate_layer2_r3(doc, errors)
    if errors:
        return _finalize_result(
            errors,
            exec_profile_sha256=ep_sha,
            registration_sha256=reg_sha,
            registration_path=registration_path,
            repo_root=resolved_repo,
            commit=None,
        )

    # Layer 3 (R-2, R-4..R-17 evaluated independently; report all triggered classes)
    git_reader = _GitCommitReader(resolved_repo, commit)
    _check_r2(doc, errors)
    _check_r4(doc, errors)
    _check_r5(doc, errors)
    _check_r6(doc, errors)
    _check_r7(doc, errors)
    _check_r8(doc, errors)
    _check_r9(doc, git_reader, errors)
    _check_r10(doc, errors)
    _check_r11(doc, errors)
    _check_r12(doc, git_reader, errors)
    _check_r13(doc, errors)
    _check_r14(doc, git_reader, errors)
    _check_r15(doc, errors)
    _check_r16(doc, errors)
    _check_r17(doc, git_reader, errors)

    return _finalize_result(
        errors,
        exec_profile_sha256=ep_sha,
        registration_sha256=reg_sha,
        registration_path=registration_path,
        repo_root=resolved_repo,
        commit=git_reader.commit_sha,
    )


def validate_registration_file(
    path: Path | str,
    *,
    repo_root: Path | str = ".",
    commit: str = "HEAD",
) -> dict[str, Any]:
    """Read and validate a registration JSON file from disk."""
    target = Path(path)
    resolved_repo = Path(repo_root).resolve()
    try:
        raw = target.read_bytes()
    except OSError as exc:
        errors = [
            {
                "class": "R-1",
                "field": "$",
                "message": f"unable to read registration file {target}: {exc}",
            }
        ]
        return _finalize_result(
            errors,
            exec_profile_sha256=None,
            registration_sha256=None,
            registration_path=str(target),
            repo_root=resolved_repo,
            commit=None,
        )
    return validate_registration_bytes(
        raw,
        repo_root=resolved_repo,
        commit=commit,
        registration_path=str(target),
    )


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Validate a Gate 0 registration JSON file (rsia.gate0_registration.v1) against R-1..R-17."
    )
    parser.add_argument(
        "registration",
        help="Path to the Gate 0 registration JSON file to validate",
    )
    parser.add_argument(
        "--repo-root",
        default=".",
        help="Path to the Git repository root (default: current directory)",
    )
    parser.add_argument(
        "--commit",
        default="HEAD",
        help="Git commit/ref used to verify pools, exposure set, budget auth, and grader tree (default: HEAD)",
    )
    args = parser.parse_args(argv)
    result = validate_registration_file(
        args.registration, repo_root=args.repo_root, commit=args.commit
    )
    print(json.dumps(result, indent=2, sort_keys=True, ensure_ascii=False))
    return 0 if result["valid"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
