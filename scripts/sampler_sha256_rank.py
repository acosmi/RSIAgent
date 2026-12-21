#!/usr/bin/env python3
"""Deterministic SHA-256 rank sampler (rsia.sampler.sha256_rank.v1).

Implements deterministic cluster ranking, unstratified and stratified per-repo
quota sampling, cluster execution ordering, within-cluster arm ordering,
RFC 8785 JCS pool/set commitments, uint64 seed commitments and verification,
exposure filtering, and cross-repository donor permutation for RSIAgent v4.7
evaluation workflows.

Uses the Python 3.12 standard library only.
"""
from __future__ import annotations

import argparse
from collections.abc import Mapping, Sequence
from decimal import Decimal
import hashlib
import hmac
import json
import math
from pathlib import Path
import re
import sys
from typing import Any

ALGORITHM = "rsia.sampler.sha256_rank.v1"
GOLDEN_SCHEMA = "rsia.sampler.sha256_rank.golden.v1"
HASH_DOMAIN_PREFIX = b"rsia.sampler.v1\x00"
HASH_SEPARATOR = b"\x00"
EXTRA_PURPOSE_BYTES = b"extra"
ORDER_PURPOSE = "order"
ARM_ORDER_PURPOSE = "arm-order"
B0X_DONOR_PURPOSE = "b0x-donor"

MIN_CLUSTER_ID_BYTES = 1
MAX_CLUSTER_ID_BYTES = 128
MIN_PURPOSE_BYTES = 1
MAX_PURPOSE_BYTES = 32
MAX_UINT64 = (1 << 64) - 1

CANONICAL_UINT_RE = re.compile(r"0|[1-9][0-9]*")
HEX64_RE = re.compile(r"[0-9a-f]{64}")

REPO_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_GOLDEN_PATH = REPO_ROOT / "tests" / "statistics" / "golden" / "sampler_sha256_rank_v1.json"


class SamplerError(ValueError):
    """Fail-closed validation or verification error for rsia.sampler.sha256_rank.v1."""


# ---------------------------------------------------------------------------
# Strict JSON parsing and RFC 8785 JSON Canonicalization Scheme (JCS)
# ---------------------------------------------------------------------------


def _reject_duplicate_keys(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    result: dict[str, Any] = {}
    for key, value in pairs:
        if key in result:
            raise SamplerError(f"duplicate JSON object key: {key!r}")
        result[key] = value
    return result


def _reject_non_finite_constant(token: str) -> Any:
    raise SamplerError(f"non-finite JSON constant is forbidden: {token!r}")


def loads_strict_json(raw: str | bytes) -> Any:
    """Parse JSON strictly, rejecting duplicate keys and NaN/Infinity tokens."""
    if isinstance(raw, bytes):
        try:
            text = raw.decode("utf-8")
        except UnicodeDecodeError as exc:
            raise SamplerError("JSON input is not valid UTF-8") from exc
    elif type(raw) is str:
        text = raw
    else:
        raise SamplerError("JSON input must be str or bytes")
    try:
        return json.loads(
            text,
            object_pairs_hook=_reject_duplicate_keys,
            parse_constant=_reject_non_finite_constant,
        )
    except SamplerError:
        raise
    except (json.JSONDecodeError, ValueError, TypeError) as exc:
        raise SamplerError(f"invalid JSON: {exc}") from exc


def _validate_utf8_text(value: object, label: str) -> str:
    if type(value) is not str:
        raise SamplerError(f"{label} must be a string")
    try:
        value.encode("utf-8")
    except UnicodeEncodeError as exc:
        raise SamplerError(f"{label} contains invalid UTF-8 scalar value") from exc
    return value


def _jcs_encode_string(value: str) -> str:
    _validate_utf8_text(value, "JCS string")
    out = ['"']
    for ch in value:
        code = ord(ch)
        if ch == '"':
            out.append('\\"')
        elif ch == "\\":
            out.append("\\\\")
        elif code == 0x08:
            out.append("\\b")
        elif code == 0x09:
            out.append("\\t")
        elif code == 0x0A:
            out.append("\\n")
        elif code == 0x0C:
            out.append("\\f")
        elif code == 0x0D:
            out.append("\\r")
        elif code < 0x20:
            out.append(f"\\u{code:04x}")
        else:
            out.append(ch)
    out.append('"')
    return "".join(out)


def _jcs_encode_float(value: float) -> str:
    if not math.isfinite(value):
        raise SamplerError("RFC 8785 JCS forbids NaN and Infinity")
    if value == 0.0:
        return "0"
    sign = "-" if value < 0.0 else ""
    tup = Decimal(repr(abs(value))).as_tuple()
    if not isinstance(tup.exponent, int):
        raise SamplerError("RFC 8785 JCS forbids non-finite float")
    digits = list(tup.digits)
    exp = tup.exponent
    while len(digits) > 1 and digits[-1] == 0:
        digits.pop()
        exp += 1
    s_digits = "".join(str(d) for d in digits)
    k = len(s_digits)
    n = k + exp
    if k <= n <= 21:
        return sign + s_digits + ("0" * (n - k))
    if 0 < n <= 21:
        return sign + s_digits[:n] + "." + s_digits[n:]
    if -6 < n <= 0:
        return sign + "0." + ("0" * (-n)) + s_digits
    sci_exp = n - 1
    exp_sign = "+" if sci_exp >= 0 else "-"
    mantissa = s_digits if k == 1 else f"{s_digits[0]}.{s_digits[1:]}"
    return f"{sign}{mantissa}e{exp_sign}{abs(sci_exp)}"


def _jcs_write(value: Any, parts: list[str]) -> None:
    if value is None:
        parts.append("null")
        return
    if type(value) is bool:
        parts.append("true" if value else "false")
        return
    if type(value) is int:
        parts.append(str(value))
        return
    if type(value) is float:
        parts.append(_jcs_encode_float(value))
        return
    if type(value) is str:
        parts.append(_jcs_encode_string(value))
        return
    if isinstance(value, (list, tuple)):
        parts.append("[")
        for idx, item in enumerate(value):
            if idx:
                parts.append(",")
            _jcs_write(item, parts)
        parts.append("]")
        return
    if isinstance(value, dict):
        items: list[tuple[bytes, str, Any]] = []
        for key, item in value.items():
            key_str = _validate_utf8_text(key, "JCS object key")
            items.append((key_str.encode("utf-16-be"), key_str, item))
        items.sort(key=lambda entry: entry[0])
        parts.append("{")
        for idx, (_, key_str, item) in enumerate(items):
            if idx:
                parts.append(",")
            parts.append(_jcs_encode_string(key_str))
            parts.append(":")
            _jcs_write(item, parts)
        parts.append("}")
        return
    raise SamplerError(f"unsupported type for RFC 8785 JCS: {type(value).__name__}")


def jcs_dumps(value: Any) -> str:
    """Serialize a JSON value according to RFC 8785 (JCS)."""
    parts: list[str] = []
    _jcs_write(value, parts)
    return "".join(parts)


def jcs_bytes(value: Any) -> bytes:
    """Encode a JSON value to UTF-8 RFC 8785 (JCS) bytes."""
    return jcs_dumps(value).encode("utf-8")


# ---------------------------------------------------------------------------
# Fail-closed input validation
# ---------------------------------------------------------------------------


def _ensure_sequence(value: object, label: str) -> Sequence[Any]:
    if isinstance(value, (str, bytes, bytearray, Mapping)) or not isinstance(value, Sequence):
        raise SamplerError(f"{label} must be a sequence (list or tuple)")
    return value


def validate_cluster_id(cluster_id: object) -> str:
    """Validate one cluster ID: strict UTF-8, 1..128 bytes, no NUL byte."""
    text = _validate_utf8_text(cluster_id, "cluster_id")
    if "\x00" in text:
        raise SamplerError("cluster_id must not contain NUL (\\x00)")
    encoded = text.encode("utf-8")
    if not (MIN_CLUSTER_ID_BYTES <= len(encoded) <= MAX_CLUSTER_ID_BYTES):
        raise SamplerError(
            f"cluster_id UTF-8 byte length must be in {MIN_CLUSTER_ID_BYTES}..{MAX_CLUSTER_ID_BYTES}, "
            f"got {len(encoded)}"
        )
    return text


def validate_cluster_ids(clusters: object, *, label: str = "clusters") -> list[str]:
    """Validate a sequence of distinct cluster IDs."""
    seq = _ensure_sequence(clusters, label)
    seen: set[str] = set()
    validated: list[str] = []
    for item in seq:
        cid = validate_cluster_id(item)
        if cid in seen:
            raise SamplerError(f"duplicate cluster_id in {label}: {cid!r}")
        seen.add(cid)
        validated.append(cid)
    return validated


def validate_seed(seed: object, *, require_str: bool = False) -> str:
    """Validate a 64-bit unsigned integer seed and return its canonical decimal string."""
    if type(seed) is bool:
        raise SamplerError("seed must be an unsigned 64-bit integer or canonical decimal string, not bool")
    if type(seed) is str:
        if not seed.isascii() or len(seed) > 20 or not CANONICAL_UINT_RE.fullmatch(seed):
            raise SamplerError(f"seed string must be canonical ASCII decimal uint64, got {seed!r}")
        numeric = int(seed, 10)
        if numeric < 0 or numeric > MAX_UINT64:
            raise SamplerError(f"seed must be in 0..{MAX_UINT64}, got {seed!r}")
        return seed
    if require_str:
        raise SamplerError("seed must be a canonical decimal uint64 string")
    if type(seed) is int:
        if seed < 0 or seed > MAX_UINT64:
            raise SamplerError(f"seed must be in 0..{MAX_UINT64}, got {seed}")
        return str(seed)
    raise SamplerError(f"seed must be exact int or canonical decimal uint64 string, got {type(seed).__name__}")


def validate_purpose(purpose: object) -> str:
    """Validate purpose label u: ASCII, 1..32 bytes, no NUL byte."""
    text = _validate_utf8_text(purpose, "purpose")
    if not text.isascii():
        raise SamplerError(f"purpose must be ASCII, got {text!r}")
    if "\x00" in text:
        raise SamplerError("purpose must not contain NUL (\\x00)")
    if not (MIN_PURPOSE_BYTES <= len(text) <= MAX_PURPOSE_BYTES):
        raise SamplerError(
            f"purpose length must be in {MIN_PURPOSE_BYTES}..{MAX_PURPOSE_BYTES} ASCII bytes, got {len(text)}"
        )
    return text


def validate_draw_count(count: object, max_count: int) -> int:
    """Validate draw count m: exact int with 0 <= m <= max_count."""
    if type(count) is not int:
        raise SamplerError(f"draw count m must be an exact int (not bool), got {type(count).__name__}")
    if count < 0 or count > max_count:
        raise SamplerError(f"draw count m must satisfy 0 <= m <= {max_count}, got {count}")
    return count


def validate_run_index(run_index: object) -> int:
    """Validate run index r: exact int with r >= 0."""
    if type(run_index) is not int:
        raise SamplerError(f"run_index r must be an exact int (not bool), got {type(run_index).__name__}")
    if run_index < 0:
        raise SamplerError(f"run_index r must be >= 0, got {run_index}")
    return run_index


def validate_repo_url(repo_url: object) -> str:
    """Validate a repository identifier/URL: non-empty UTF-8 string without NUL."""
    text = _validate_utf8_text(repo_url, "repo_url")
    if "\x00" in text:
        raise SamplerError("repo_url must not contain NUL (\\x00)")
    if not text:
        raise SamplerError("repo_url must be non-empty")
    return text


def validate_arm_name(arm_name: object) -> str:
    """Validate an arm name: non-empty UTF-8 string without NUL."""
    text = _validate_utf8_text(arm_name, "arm_name")
    if "\x00" in text:
        raise SamplerError("arm_name must not contain NUL (\\x00)")
    if not text:
        raise SamplerError("arm_name must be non-empty")
    return text


def validate_arms(arms: object) -> list[str]:
    """Validate a non-empty sequence of distinct arm names."""
    seq = _ensure_sequence(arms, "arms")
    if not seq:
        raise SamplerError("arms must be non-empty")
    seen: set[str] = set()
    validated: list[str] = []
    for item in seq:
        name = validate_arm_name(item)
        if name in seen:
            raise SamplerError(f"duplicate arm name: {name!r}")
        seen.add(name)
        validated.append(name)
    return validated


def validate_sha256_hex(digest: object, label: str = "sha256") -> str:
    """Validate a 64-character lowercase hexadecimal SHA-256 digest."""
    if type(digest) is not str or not HEX64_RE.fullmatch(digest):
        raise SamplerError(f"{label} must be a 64-character lowercase hex SHA-256 digest")
    return digest


def _validate_clusters_by_repo(
    clusters_by_repo: object,
    *,
    repos: object = None,
    preserve_repo_order: bool = False,
) -> tuple[list[str], dict[str, list[str]]]:
    """Validate repository list and globally distinct per-repo cluster IDs."""
    if not isinstance(clusters_by_repo, Mapping):
        raise SamplerError("clusters_by_repo must be a mapping from repo_url to cluster_id list")

    explicit_repos: list[str] | None = None
    if repos is not None:
        seq = _ensure_sequence(repos, "repos")
        if not seq:
            raise SamplerError("repos must be non-empty")
        seen_repos: set[str] = set()
        explicit_repos = []
        for entry in seq:
            repo_url = validate_repo_url(entry)
            if repo_url in seen_repos:
                raise SamplerError(f"duplicate repo_url in repos: {repo_url!r}")
            seen_repos.add(repo_url)
            explicit_repos.append(repo_url)

    normalized: dict[str, list[str]] = {}
    global_seen: set[str] = set()
    for raw_repo, raw_ids in clusters_by_repo.items():
        repo_url = validate_repo_url(raw_repo)
        if explicit_repos is not None and repo_url not in explicit_repos:
            raise SamplerError(f"clusters_by_repo contains unregistered repo_url: {repo_url!r}")
        ids = validate_cluster_ids(raw_ids, label=f"clusters_by_repo[{repo_url!r}]")
        for cid in ids:
            if cid in global_seen:
                raise SamplerError(f"cluster_id appears in multiple repositories: {cid!r}")
            global_seen.add(cid)
        normalized[repo_url] = ids

    if explicit_repos is not None:
        repo_order = explicit_repos if preserve_repo_order else sorted(explicit_repos, key=lambda r: r.encode("utf-8"))
        for repo_url in repo_order:
            normalized.setdefault(repo_url, [])
    else:
        if not normalized:
            raise SamplerError("clusters_by_repo must contain at least one repository")
        keys = list(normalized.keys())
        repo_order = keys if preserve_repo_order else sorted(keys, key=lambda r: r.encode("utf-8"))

    return repo_order, {repo_url: normalized[repo_url] for repo_url in repo_order}


# ---------------------------------------------------------------------------
# Core SHA-256 hash primitives
# ---------------------------------------------------------------------------


def rank_key_bytes(cluster_id: str, seed: int | str, purpose: str) -> bytes:
    """Compute SHA-256(UTF-8('rsia.sampler.v1\\0' || u || '\\0' || decimal(s) || '\\0' || id))."""
    cid = validate_cluster_id(cluster_id)
    seed_dec = validate_seed(seed)
    u = validate_purpose(purpose)
    preimage = (
        HASH_DOMAIN_PREFIX
        + u.encode("ascii")
        + HASH_SEPARATOR
        + seed_dec.encode("ascii")
        + HASH_SEPARATOR
        + cid.encode("utf-8")
    )
    return hashlib.sha256(preimage).digest()


def rank_key_hex(cluster_id: str, seed: int | str, purpose: str) -> str:
    """Hexadecimal form of rank_key_bytes."""
    return rank_key_bytes(cluster_id, seed, purpose).hex()


def extra_repo_key_bytes(repo_url: str, seed: int | str) -> bytes:
    """Compute SHA-256(UTF-8('rsia.sampler.v1\\0extra\\0' || decimal(s) || '\\0' || repo_url))."""
    repo = validate_repo_url(repo_url)
    seed_dec = validate_seed(seed)
    preimage = (
        HASH_DOMAIN_PREFIX
        + EXTRA_PURPOSE_BYTES
        + HASH_SEPARATOR
        + seed_dec.encode("ascii")
        + HASH_SEPARATOR
        + repo.encode("utf-8")
    )
    return hashlib.sha256(preimage).digest()


def extra_repo_key_hex(repo_url: str, seed: int | str) -> str:
    """Hexadecimal form of extra_repo_key_bytes."""
    return extra_repo_key_bytes(repo_url, seed).hex()


def arm_order_key_bytes(cluster_id: str, run_index: int, arm_name: str, seed: int | str) -> bytes:
    """Compute SHA-256(UTF-8('rsia.sampler.v1\\0arm-order\\0' || decimal(s) || '\\0' || cluster_id || '\\0' || decimal(r) || '\\0' || arm_name))."""
    cid = validate_cluster_id(cluster_id)
    r = validate_run_index(run_index)
    arm = validate_arm_name(arm_name)
    seed_dec = validate_seed(seed)
    preimage = (
        HASH_DOMAIN_PREFIX
        + ARM_ORDER_PURPOSE.encode("ascii")
        + HASH_SEPARATOR
        + seed_dec.encode("ascii")
        + HASH_SEPARATOR
        + cid.encode("utf-8")
        + HASH_SEPARATOR
        + str(r).encode("ascii")
        + HASH_SEPARATOR
        + arm.encode("utf-8")
    )
    return hashlib.sha256(preimage).digest()


def arm_order_key_hex(cluster_id: str, run_index: int, arm_name: str, seed: int | str) -> str:
    """Hexadecimal form of arm_order_key_bytes."""
    return arm_order_key_bytes(cluster_id, run_index, arm_name, seed).hex()


# ---------------------------------------------------------------------------
# Commitments and seed verification
# ---------------------------------------------------------------------------


def commit_pool_jcs_bytes(clusters: Sequence[str]) -> bytes:
    """Return RFC 8785 JCS UTF-8 bytes of distinct cluster IDs sorted by UTF-8 byte order."""
    validated = validate_cluster_ids(clusters)
    sorted_ids = sorted(validated, key=lambda cid: cid.encode("utf-8"))
    return jcs_bytes(sorted_ids)


def pool_digest(clusters: Sequence[str]) -> str:
    """Compute SHA-256(JCS(sorted_ids_by_utf8_bytes)) as 64-char lowercase hex."""
    return hashlib.sha256(commit_pool_jcs_bytes(clusters)).hexdigest()


def commit_pool(clusters: Sequence[str]) -> dict[str, Any]:
    """Compute canonical pool/set commitment payload."""
    validated = validate_cluster_ids(clusters)
    sorted_ids = sorted(validated, key=lambda cid: cid.encode("utf-8"))
    jcs_raw = jcs_bytes(sorted_ids)
    return {
        "algorithm": ALGORITHM,
        "count": len(sorted_ids),
        "sha256": hashlib.sha256(jcs_raw).hexdigest(),
    }


def seed_digest(seed: int | str) -> str:
    """Compute SHA-256(UTF-8(decimal(s))) as 64-char lowercase hex."""
    seed_dec = validate_seed(seed)
    return hashlib.sha256(seed_dec.encode("utf-8")).hexdigest()


def commit_seed(seed: int | str) -> dict[str, Any]:
    """Compute canonical seed commitment payload."""
    seed_dec = validate_seed(seed)
    return {
        "algorithm": ALGORITHM,
        "seed": seed_dec,
        "sha256": hashlib.sha256(seed_dec.encode("utf-8")).hexdigest(),
    }


def verify_seeds(
    seeds_obj: object,
    *,
    expected_sampler_seed_sha256: str,
    expected_signflip_seed_sha256: str,
) -> dict[str, Any]:
    """Verify a {sampler_seed, signflip_seed} object against committed SHA-256 digests."""
    if not isinstance(seeds_obj, Mapping):
        raise SamplerError("seeds payload must be a JSON object")
    expected_keys = {"sampler_seed", "signflip_seed"}
    if set(seeds_obj.keys()) != expected_keys:
        raise SamplerError("seeds payload must contain exact keys {'sampler_seed', 'signflip_seed'}")

    sampler_seed = validate_seed(seeds_obj["sampler_seed"], require_str=True)
    signflip_seed = validate_seed(seeds_obj["signflip_seed"], require_str=True)
    expected_sampler = validate_sha256_hex(expected_sampler_seed_sha256, "expected_sampler_seed_sha256")
    expected_signflip = validate_sha256_hex(expected_signflip_seed_sha256, "expected_signflip_seed_sha256")

    actual_sampler = hashlib.sha256(sampler_seed.encode("utf-8")).hexdigest()
    actual_signflip = hashlib.sha256(signflip_seed.encode("utf-8")).hexdigest()

    if not hmac.compare_digest(actual_sampler, expected_sampler):
        raise SamplerError(
            f"sampler_seed SHA-256 mismatch: computed {actual_sampler}, expected {expected_sampler}"
        )
    if not hmac.compare_digest(actual_signflip, expected_signflip):
        raise SamplerError(
            f"signflip_seed SHA-256 mismatch: computed {actual_signflip}, expected {expected_signflip}"
        )

    return {
        "algorithm": ALGORITHM,
        "sampler_seed_sha256": actual_sampler,
        "signflip_seed_sha256": actual_signflip,
        "verified": True,
    }


# ---------------------------------------------------------------------------
# Exposure set helpers
# ---------------------------------------------------------------------------


def collect_exposure_set(records: object) -> list[str]:
    """Extract and deduplicate valid cluster IDs from exposure ledger or outcome records."""
    seq = _ensure_sequence(records, "exposure records")
    seen: set[str] = set()
    for entry in seq:
        if type(entry) is str:
            cid = validate_cluster_id(entry)
        elif isinstance(entry, Mapping):
            if "cluster_id" not in entry:
                raise SamplerError("exposure record object is missing 'cluster_id'")
            cid = validate_cluster_id(entry["cluster_id"])
        else:
            raise SamplerError("exposure record must be a cluster_id string or object with 'cluster_id'")
        seen.add(cid)
    return sorted(seen, key=lambda cid: cid.encode("utf-8"))


def filter_exposed_clusters(
    clusters: Sequence[str] | Mapping[str, Sequence[str]],
    exposed_ids: Sequence[str],
    *,
    allow_duplicate_exposed: bool = False,
) -> tuple[list[str] | dict[str, list[str]], int, str]:
    """Exclude exposed cluster IDs from a flat cluster list or per-repo cluster mapping.

    Returns (remaining_clusters, excluded_count, exposure_set_sha256).
    """
    if allow_duplicate_exposed:
        exposed_unique = collect_exposure_set(exposed_ids)
    else:
        exposed_unique = validate_cluster_ids(exposed_ids, label="exposed_ids")
    exposed_set = set(exposed_unique)
    exposure_digest = pool_digest(exposed_unique)

    if isinstance(clusters, Mapping):
        repo_order, validated_map = _validate_clusters_by_repo(clusters, preserve_repo_order=True)
        filtered_map: dict[str, list[str]] = {}
        excluded_count = 0
        for repo_url in repo_order:
            kept: list[str] = []
            for cid in validated_map[repo_url]:
                if cid in exposed_set:
                    excluded_count += 1
                else:
                    kept.append(cid)
            filtered_map[repo_url] = kept
        return filtered_map, excluded_count, exposure_digest

    validated_list = validate_cluster_ids(clusters)
    kept_list: list[str] = []
    excluded_count = 0
    for cid in validated_list:
        if cid in exposed_set:
            excluded_count += 1
        else:
            kept_list.append(cid)
    return kept_list, excluded_count, exposure_digest


# ---------------------------------------------------------------------------
# Ranking, drawing, ordering, arm ordering, and cross-repo donor permutation
# ---------------------------------------------------------------------------


def _rank_validated_ids(ids: Sequence[str], seed_dec: str, purpose: str) -> list[tuple[str, bytes]]:
    keyed = [
        (
            hashlib.sha256(
                HASH_DOMAIN_PREFIX
                + purpose.encode("ascii")
                + HASH_SEPARATOR
                + seed_dec.encode("ascii")
                + HASH_SEPARATOR
                + cid.encode("utf-8")
            ).digest(),
            cid.encode("utf-8"),
            cid,
        )
        for cid in ids
    ]
    keyed.sort(key=lambda item: (item[0], item[1]))
    return [(cid, digest) for digest, _, cid in keyed]


def rank_clusters(clusters: Sequence[str], seed: int | str, purpose: str) -> dict[str, Any]:
    """Rank distinct cluster IDs ascending by SHA-256 rank key."""
    validated = validate_cluster_ids(clusters)
    seed_dec = validate_seed(seed)
    u = validate_purpose(purpose)
    ranked = _rank_validated_ids(validated, seed_dec, u)
    return {
        "algorithm": ALGORITHM,
        "purpose": u,
        "seed": seed_dec,
        "ranked": [{"cluster_id": cid, "key_sha256": digest.hex()} for cid, digest in ranked],
    }


def draw_unstratified(
    clusters: Sequence[str],
    seed: int | str,
    purpose: str,
    count: int,
    *,
    exposed_ids: Sequence[str] | None = None,
) -> dict[str, Any]:
    """Draw the first m distinct cluster IDs in SHA-256 rank key order."""
    seed_dec = validate_seed(seed)
    u = validate_purpose(purpose)
    excluded_count: int | None = None
    exposure_digest: str | None = None

    if exposed_ids is not None:
        filtered, excluded_count, exposure_digest = filter_exposed_clusters(clusters, exposed_ids)
        assert isinstance(filtered, list)
        eligible = filtered
    else:
        eligible = validate_cluster_ids(clusters)

    m = validate_draw_count(count, len(eligible))
    ranked = _rank_validated_ids(eligible, seed_dec, u)
    selected = [cid for cid, _ in ranked[:m]]

    result: dict[str, Any] = {
        "algorithm": ALGORITHM,
        "mode": "unstratified",
        "purpose": u,
        "seed": seed_dec,
        "count": m,
        "clusters": selected,
        "clusters_sha256": pool_digest(selected),
    }
    if exposed_ids is not None:
        result["excluded_count"] = excluded_count
        result["exposure_set_sha256"] = exposure_digest
    return result


def compute_repo_quotas(
    repos: Sequence[str],
    seed: int | str,
    count: int,
) -> tuple[list[str], dict[str, int]]:
    """Compute per-repo quotas and extra-slot repository rank order."""
    seq = _ensure_sequence(repos, "repos")
    if not seq:
        raise SamplerError("repos must be non-empty")
    seen: set[str] = set()
    validated_repos: list[str] = []
    for item in seq:
        repo_url = validate_repo_url(item)
        if repo_url in seen:
            raise SamplerError(f"duplicate repo_url: {repo_url!r}")
        seen.add(repo_url)
        validated_repos.append(repo_url)

    seed_dec = validate_seed(seed)
    if type(count) is not int or count < 0:
        raise SamplerError("draw count m must be a non-negative exact int")

    num_repos = len(validated_repos)
    base_quota = count // num_repos
    remainder = count % num_repos

    extra_ranked = [
        (extra_repo_key_bytes(repo_url, seed_dec), repo_url.encode("utf-8"), repo_url)
        for repo_url in validated_repos
    ]
    extra_ranked.sort(key=lambda item: (item[0], item[1]))
    extra_repo_order = [repo_url for _, _, repo_url in extra_ranked]

    quotas: dict[str, int] = {}
    for idx, repo_url in enumerate(extra_repo_order):
        quotas[repo_url] = base_quota + (1 if idx < remainder else 0)

    ordered_quotas = {repo_url: quotas[repo_url] for repo_url in sorted(validated_repos, key=lambda r: r.encode("utf-8"))}
    return extra_repo_order, ordered_quotas


def draw_stratified(
    clusters_by_repo: Mapping[str, Sequence[str]],
    seed: int | str,
    purpose: str,
    count: int,
    *,
    repos: Sequence[str] | None = None,
    exposed_ids: Sequence[str] | None = None,
) -> dict[str, Any]:
    """Draw m clusters with equal per-repo quotas plus deterministic extra-slot assignment."""
    seed_dec = validate_seed(seed)
    u = validate_purpose(purpose)
    repo_order, validated_map = _validate_clusters_by_repo(clusters_by_repo, repos=repos, preserve_repo_order=False)

    excluded_count: int | None = None
    exposure_digest: str | None = None
    if exposed_ids is not None:
        filtered, excluded_count, exposure_digest = filter_exposed_clusters(validated_map, exposed_ids)
        assert isinstance(filtered, dict)
        eligible_map = filtered
    else:
        eligible_map = validated_map

    total_eligible = sum(len(ids) for ids in eligible_map.values())
    m = validate_draw_count(count, total_eligible)

    extra_repo_order, quotas = compute_repo_quotas(repo_order, seed_dec, m)

    per_repo_selected: dict[str, list[str]] = {}
    combined_keyed: list[tuple[bytes, bytes, str]] = []
    for repo_url in repo_order:
        quota = quotas[repo_url]
        candidates = eligible_map[repo_url]
        if len(candidates) < quota:
            raise SamplerError(
                f"insufficient eligible clusters in repo {repo_url!r}: "
                f"available={len(candidates)}, required_quota={quota}"
            )
        ranked = _rank_validated_ids(candidates, seed_dec, u)
        chosen = ranked[:quota]
        per_repo_selected[repo_url] = [cid for cid, _ in chosen]
        for cid, digest in chosen:
            combined_keyed.append((digest, cid.encode("utf-8"), cid))

    combined_keyed.sort(key=lambda item: (item[0], item[1]))
    selected = [cid for _, _, cid in combined_keyed]

    result: dict[str, Any] = {
        "algorithm": ALGORITHM,
        "mode": "stratified",
        "purpose": u,
        "seed": seed_dec,
        "count": m,
        "extra_repo_order": extra_repo_order,
        "quotas": quotas,
        "per_repo": per_repo_selected,
        "clusters": selected,
        "clusters_sha256": pool_digest(selected),
    }
    if exposed_ids is not None:
        result["excluded_count"] = excluded_count
        result["exposure_set_sha256"] = exposure_digest
    return result


def order_clusters(clusters: Sequence[str], seed: int | str) -> dict[str, Any]:
    """Compute deterministic cluster execution order using purpose='order'."""
    validated = validate_cluster_ids(clusters)
    seed_dec = validate_seed(seed)
    ranked = _rank_validated_ids(validated, seed_dec, ORDER_PURPOSE)
    return {
        "algorithm": ALGORITHM,
        "purpose": ORDER_PURPOSE,
        "seed": seed_dec,
        "clusters": [cid for cid, _ in ranked],
    }


def arm_order(
    cluster_id: str,
    run_index: int,
    arms: Sequence[str],
    seed: int | str,
) -> dict[str, Any]:
    """Compute within-cluster arm execution order for (cluster_id, run_index)."""
    cid = validate_cluster_id(cluster_id)
    r = validate_run_index(run_index)
    validated_arms = validate_arms(arms)
    seed_dec = validate_seed(seed)

    keyed = [
        (arm_order_key_bytes(cid, r, arm, seed_dec), arm.encode("utf-8"), arm)
        for arm in validated_arms
    ]
    keyed.sort(key=lambda item: (item[0], item[1]))

    return {
        "algorithm": ALGORITHM,
        "purpose": ARM_ORDER_PURPOSE,
        "seed": seed_dec,
        "cluster_id": cid,
        "run_index": r,
        "arms": [arm for _, _, arm in keyed],
        "keys": [{"arm": arm, "key_sha256": digest.hex()} for digest, _, arm in keyed],
    }


def b0x_donors(
    holdout_repositories: Sequence[str],
    valid_clusters_by_repo: Mapping[str, Sequence[str]],
    seed: int | str,
) -> dict[str, Any]:
    """Construct cross-repository B0x donor permutation.

    Segments valid clusters in exact holdout_repositories order, sorts each
    segment ascending by key(id) with purpose='b0x-donor', concatenates into L,
    and maps L[p] -> L[(p + h) mod |L|] where h is the maximum per-repo count.
    Fails closed when |L| == 0 or |L| < 2h.
    """
    seed_dec = validate_seed(seed)
    repo_order, validated_map = _validate_clusters_by_repo(
        valid_clusters_by_repo,
        repos=holdout_repositories,
        preserve_repo_order=True,
    )

    ordered_entries: list[tuple[str, str]] = []
    max_repo_count = 0
    for repo_url in repo_order:
        ranked = _rank_validated_ids(validated_map[repo_url], seed_dec, B0X_DONOR_PURPOSE)
        if len(ranked) > max_repo_count:
            max_repo_count = len(ranked)
        for cid, _ in ranked:
            ordered_entries.append((cid, repo_url))

    total = len(ordered_entries)
    if total == 0 or max_repo_count == 0:
        raise SamplerError("cannot construct b0x-donor permutation from 0 valid clusters")
    if total < 2 * max_repo_count:
        raise SamplerError(
            f"cannot construct cross-repo b0x-donor permutation: |L|={total} < 2h={2 * max_repo_count} "
            f"(max_repo_count={max_repo_count})"
        )

    donors: list[dict[str, str]] = []
    seen_donors: set[str] = set()
    for idx, (target_id, target_repo) in enumerate(ordered_entries):
        donor_id, donor_repo = ordered_entries[(idx + max_repo_count) % total]
        if donor_id == target_id or donor_repo == target_repo:
            raise SamplerError("b0x-donor permutation invariant violated")
        seen_donors.add(donor_id)
        donors.append(
            {
                "cluster_id": target_id,
                "repo_url": target_repo,
                "donor_cluster_id": donor_id,
                "donor_repo_url": donor_repo,
            }
        )

    if len(seen_donors) != total:
        raise SamplerError("b0x-donor mapping is not a bijection")

    return {
        "algorithm": ALGORITHM,
        "purpose": B0X_DONOR_PURPOSE,
        "seed": seed_dec,
        "total_clusters": total,
        "max_repo_count": max_repo_count,
        "ordered_list": [cid for cid, _ in ordered_entries],
        "donors": donors,
    }


# ---------------------------------------------------------------------------
# Pool & input normalization helpers for CLI and golden vectors
# ---------------------------------------------------------------------------


def _extract_repo_urls(raw_repos: object) -> list[str]:
    seq = _ensure_sequence(raw_repos, "repositories")
    out: list[str] = []
    for item in seq:
        if type(item) is str:
            out.append(validate_repo_url(item))
        elif isinstance(item, Mapping) and "repo_url" in item:
            out.append(validate_repo_url(item["repo_url"]))
        else:
            raise SamplerError("repository entry must be a repo_url string or object with 'repo_url'")
    return out


def _extract_cluster_list(raw: object) -> list[str]:
    if isinstance(raw, Mapping):
        if "clusters" not in raw:
            raise SamplerError("cluster container object must contain 'clusters'")
        items = raw["clusters"]
    else:
        items = raw
    seq = _ensure_sequence(items, "clusters")
    out: list[str] = []
    for item in seq:
        if type(item) is str:
            out.append(item)
        elif isinstance(item, Mapping) and "cluster_id" in item:
            out.append(item["cluster_id"])
        else:
            raise SamplerError("cluster entry must be a cluster_id string or object with 'cluster_id'")
    return validate_cluster_ids(out)


def _extract_clusters_by_repo(raw: object) -> dict[str, list[str]]:
    if isinstance(raw, Mapping):
        if (
            "clusters" in raw
            and isinstance(raw["clusters"], Sequence)
            and not isinstance(raw["clusters"], (str, bytes, bytearray))
            and (
                "schema" in raw
                or (len(raw["clusters"]) > 0 and isinstance(raw["clusters"][0], Mapping))
            )
        ):
            # Cluster pool schema object: {schema?, pool_id?, kind?, clusters: [{cluster_id, repo_url, ...}]}
            items = raw["clusters"]
        else:
            result: dict[str, list[str]] = {}
            for repo_url, cids in raw.items():
                result[validate_repo_url(repo_url)] = validate_cluster_ids(cids, label=f"repo[{repo_url!r}]")
            return result
    else:
        items = raw

    seq = _ensure_sequence(items, "clusters")
    grouped: dict[str, list[str]] = {}
    seen: set[str] = set()
    for entry in seq:
        if not isinstance(entry, Mapping) or "cluster_id" not in entry or "repo_url" not in entry:
            raise SamplerError("cluster record must be an object with 'cluster_id' and 'repo_url'")
        cid = validate_cluster_id(entry["cluster_id"])
        repo_url = validate_repo_url(entry["repo_url"])
        if cid in seen:
            raise SamplerError(f"duplicate cluster_id in pool: {cid!r}")
        seen.add(cid)
        grouped.setdefault(repo_url, []).append(cid)
    return grouped


def _parse_cli_non_negative_int(raw: str, label: str) -> int:
    if not raw.isascii() or len(raw) > 20 or not CANONICAL_UINT_RE.fullmatch(raw):
        raise SamplerError(f"{label} must be a canonical non-negative decimal integer, got {raw!r}")
    return int(raw, 10)


def _require_key(doc: Mapping[str, Any], key: str, context: str) -> Any:
    if key not in doc:
        raise SamplerError(f"{context} missing required key {key!r}")
    return doc[key]


def _read_json_arg(path_str: str) -> Any:
    if path_str == "-":
        raw = sys.stdin.buffer.read()
    else:
        path = Path(path_str)
        try:
            raw = path.read_bytes()
        except OSError as exc:
            raise SamplerError(f"failed to read {path_str}: {exc}") from exc
    return loads_strict_json(raw)


# ---------------------------------------------------------------------------
# Golden vector evaluation & verification
# ---------------------------------------------------------------------------


def evaluate_golden_vector(vector: Mapping[str, Any]) -> tuple[dict[str, Any], bytes | None]:
    """Evaluate a single golden vector and return (result_obj, optional_pool_jcs_bytes)."""
    if not isinstance(vector, Mapping):
        raise SamplerError("golden vector must be a JSON object")
    op = vector.get("operation")
    inp = vector.get("input")
    if not isinstance(inp, Mapping):
        raise SamplerError(f"golden vector {vector.get('id')!r} input must be an object")

    if op == "rank":
        return rank_clusters(inp["clusters"], inp["seed"], inp["purpose"]), None
    if op == "draw_unstratified":
        return (
            draw_unstratified(
                inp["clusters"],
                inp["seed"],
                inp["purpose"],
                inp["count"],
                exposed_ids=inp.get("exposed_ids"),
            ),
            None,
        )
    if op == "draw_stratified":
        return (
            draw_stratified(
                inp["clusters_by_repo"],
                inp["seed"],
                inp["purpose"],
                inp["count"],
                repos=inp.get("repos"),
                exposed_ids=inp.get("exposed_ids"),
            ),
            None,
        )
    if op == "order":
        return order_clusters(inp["clusters"], inp["seed"]), None
    if op == "arm_order":
        return arm_order(inp["cluster_id"], inp["run_index"], inp["arms"], inp["seed"]), None
    if op == "commit_pool":
        return commit_pool(inp["clusters"]), commit_pool_jcs_bytes(inp["clusters"])
    if op == "commit_seed":
        return commit_seed(inp["seed"]), None
    if op == "verify_seeds":
        return (
            verify_seeds(
                inp["seeds"],
                expected_sampler_seed_sha256=inp["expected_sampler_seed_sha256"],
                expected_signflip_seed_sha256=inp["expected_signflip_seed_sha256"],
            ),
            None,
        )
    if op == "b0x_donors":
        return b0x_donors(inp["holdout_repositories"], inp["clusters_by_repo"], inp["seed"]), None
    raise SamplerError(f"unknown golden vector operation: {op!r}")


def verify_golden_file(golden_path: Path = DEFAULT_GOLDEN_PATH) -> dict[str, Any]:
    """Verify every vector in a golden vector file with byte-exact equality."""
    try:
        raw = golden_path.read_bytes()
    except OSError as exc:
        raise SamplerError(f"failed to read golden file {golden_path}: {exc}") from exc

    doc = loads_strict_json(raw)
    if not isinstance(doc, Mapping):
        raise SamplerError("golden file root must be a JSON object")
    if doc.get("schema") != GOLDEN_SCHEMA:
        raise SamplerError(f"golden schema mismatch: expected {GOLDEN_SCHEMA!r}, got {doc.get('schema')!r}")
    if doc.get("algorithm") != ALGORITHM:
        raise SamplerError(f"golden algorithm mismatch: expected {ALGORITHM!r}, got {doc.get('algorithm')!r}")

    vectors = doc.get("vectors")
    if not isinstance(vectors, list) or not vectors:
        raise SamplerError("golden file must contain a non-empty 'vectors' array")

    seen_ids: set[str] = set()
    for idx, vec in enumerate(vectors):
        if not isinstance(vec, Mapping):
            raise SamplerError(f"golden vector #{idx} must be an object")
        vid = vec.get("id")
        if type(vid) is not str or not vid:
            raise SamplerError(f"golden vector #{idx} must have a non-empty string 'id'")
        if vid in seen_ids:
            raise SamplerError(f"duplicate golden vector id: {vid!r}")
        seen_ids.add(vid)

        if "expected" not in vec or "expected_canonical_json" not in vec:
            raise SamplerError(f"golden vector {vid!r} must include 'expected' and 'expected_canonical_json'")
        expected_canonical = _validate_utf8_text(
            vec["expected_canonical_json"], f"vector[{vid!r}].expected_canonical_json"
        )
        expected_bytes = expected_canonical.encode("utf-8")
        expected_obj_bytes = jcs_bytes(vec["expected"])
        if expected_obj_bytes != expected_bytes:
            raise SamplerError(
                f"golden vector {vid!r} has internal mismatch between 'expected' and 'expected_canonical_json'"
            )

        actual_obj, actual_pool_jcs = evaluate_golden_vector(vec)
        actual_bytes = jcs_bytes(actual_obj)
        if actual_bytes != expected_bytes:
            raise SamplerError(
                f"golden vector {vid!r} byte mismatch:\n"
                f"  actual:   {actual_bytes.decode('utf-8')}\n"
                f"  expected: {expected_canonical}"
            )
        if actual_pool_jcs is not None:
            if "expected_pool_jcs" not in vec:
                raise SamplerError(f"commit_pool vector {vid!r} must include 'expected_pool_jcs'")
            expected_pool_jcs = _validate_utf8_text(
                vec["expected_pool_jcs"], f"vector[{vid!r}].expected_pool_jcs"
            ).encode("utf-8")
            if actual_pool_jcs != expected_pool_jcs:
                raise SamplerError(
                    f"commit_pool vector {vid!r} JCS byte mismatch:\n"
                    f"  actual:   {actual_pool_jcs!r}\n"
                    f"  expected: {expected_pool_jcs!r}"
                )

    try:
        display_path = golden_path.resolve().relative_to(REPO_ROOT.resolve()).as_posix()
    except ValueError:
        display_path = str(golden_path)

    return {
        "algorithm": ALGORITHM,
        "golden_path": display_path,
        "status": "ok",
        "vectors_verified": len(vectors),
    }


# ---------------------------------------------------------------------------
# CLI entrypoints
# ---------------------------------------------------------------------------


def _cmd_rank(args: argparse.Namespace) -> dict[str, Any]:
    if args.input is not None:
        doc = _read_json_arg(args.input)
        if not isinstance(doc, Mapping):
            raise SamplerError("rank --input must be a JSON object")
        return rank_clusters(
            _extract_cluster_list(_require_key(doc, "clusters", "rank input")),
            _require_key(doc, "seed", "rank input"),
            _require_key(doc, "purpose", "rank input"),
        )
    if args.seed is None or args.purpose is None:
        raise SamplerError("rank requires --seed and --purpose (or --input)")
    if args.clusters_file is not None and args.cluster:
        raise SamplerError("rank accepts either --clusters-file or --cluster, not both")
    if args.clusters_file is not None:
        clusters = _extract_cluster_list(_read_json_arg(args.clusters_file))
    else:
        clusters = list(args.cluster or [])
    return rank_clusters(clusters, args.seed, args.purpose)


def _cmd_draw(args: argparse.Namespace) -> dict[str, Any]:
    if args.input is not None:
        doc = _read_json_arg(args.input)
        if not isinstance(doc, Mapping):
            raise SamplerError("draw --input must be a JSON object")
        seed = _require_key(doc, "seed", "draw input")
        purpose = _require_key(doc, "purpose", "draw input")
        count = _require_key(doc, "count", "draw input")
        exposed = doc.get("exposed_ids")
        if exposed is None and "exposed" in doc:
            exposed = doc["exposed"]
        mode = doc.get("mode")
        if mode is None:
            if "clusters_by_repo" in doc or "repos" in doc or isinstance(doc.get("clusters"), Mapping):
                mode = "stratified"
            else:
                mode = "unstratified"
        if mode == "stratified":
            raw_clusters = doc["clusters_by_repo"] if "clusters_by_repo" in doc else _require_key(doc, "clusters", "draw input")
            by_repo = _extract_clusters_by_repo(raw_clusters)
            repos = _extract_repo_urls(doc["repos"]) if doc.get("repos") is not None else None
            return draw_stratified(by_repo, seed, purpose, count, repos=repos, exposed_ids=exposed)
        if mode == "unstratified":
            return draw_unstratified(
                _extract_cluster_list(_require_key(doc, "clusters", "draw input")),
                seed,
                purpose,
                count,
                exposed_ids=exposed,
            )
        raise SamplerError(f"unsupported draw mode: {mode!r}")

    if args.seed is None or args.purpose is None or args.count is None or args.pool is None:
        raise SamplerError("draw requires --seed, --purpose, --count, and --pool (or --input)")
    if args.stratified and args.unstratified:
        raise SamplerError("draw accepts at most one of --stratified or --unstratified")
    count = _parse_cli_non_negative_int(args.count, "count")
    pool_doc = _read_json_arg(args.pool)
    exposed_ids: list[str] | None = None
    if args.exclude_file is not None:
        exposed_raw = _read_json_arg(args.exclude_file)
        if args.deduplicate_exposure:
            exposed_ids = collect_exposure_set(exposed_raw)
        else:
            exposed_ids = validate_cluster_ids(exposed_raw, label="exclude_file")
    repos: list[str] | None = None
    if args.repos_file is not None:
        repos = _extract_repo_urls(_read_json_arg(args.repos_file))

    if args.unstratified:
        if repos is not None:
            raise SamplerError("draw --unstratified cannot be combined with --repos-file")
        return draw_unstratified(_extract_cluster_list(pool_doc), args.seed, args.purpose, count, exposed_ids=exposed_ids)

    stratified = bool(args.stratified or repos is not None or isinstance(pool_doc, Mapping))
    if stratified:
        by_repo = _extract_clusters_by_repo(pool_doc)
        return draw_stratified(by_repo, args.seed, args.purpose, count, repos=repos, exposed_ids=exposed_ids)
    return draw_unstratified(_extract_cluster_list(pool_doc), args.seed, args.purpose, count, exposed_ids=exposed_ids)


def _cmd_order(args: argparse.Namespace) -> dict[str, Any]:
    if args.input is not None:
        doc = _read_json_arg(args.input)
        if not isinstance(doc, Mapping):
            raise SamplerError("order --input must be a JSON object")
        return order_clusters(
            _extract_cluster_list(_require_key(doc, "clusters", "order input")),
            _require_key(doc, "seed", "order input"),
        )
    if args.seed is None:
        raise SamplerError("order requires --seed (or --input)")
    if args.clusters_file is not None and args.cluster:
        raise SamplerError("order accepts either --clusters-file or --cluster, not both")
    if args.clusters_file is not None:
        clusters = _extract_cluster_list(_read_json_arg(args.clusters_file))
    else:
        clusters = list(args.cluster or [])
    return order_clusters(clusters, args.seed)


def _cmd_arm_order(args: argparse.Namespace) -> dict[str, Any]:
    if args.input is not None:
        doc = _read_json_arg(args.input)
        if not isinstance(doc, Mapping):
            raise SamplerError("arm-order --input must be a JSON object")
        return arm_order(
            _require_key(doc, "cluster_id", "arm-order input"),
            _require_key(doc, "run_index", "arm-order input"),
            _require_key(doc, "arms", "arm-order input"),
            _require_key(doc, "seed", "arm-order input"),
        )
    if args.seed is None or args.cluster_id is None or args.run_index is None:
        raise SamplerError("arm-order requires --seed, --cluster-id, --run-index, and --arm/--arms-file (or --input)")
    if args.arms_file is not None and args.arm:
        raise SamplerError("arm-order accepts either --arms-file or --arm, not both")
    if args.arms_file is not None:
        arms = _read_json_arg(args.arms_file)
    else:
        arms = list(args.arm or [])
    r = _parse_cli_non_negative_int(args.run_index, "run_index")
    return arm_order(args.cluster_id, r, arms, args.seed)


def _cmd_commit_pool(args: argparse.Namespace) -> dict[str, Any]:
    if args.input is not None and args.cluster:
        raise SamplerError("commit-pool accepts either --input or --cluster, not both")
    if args.input is not None:
        doc = _read_json_arg(args.input)
        if args.deduplicate_exposure:
            clusters = collect_exposure_set(doc)
        else:
            clusters = _extract_cluster_list(doc)
    else:
        clusters = list(args.cluster or [])
    return commit_pool(clusters)


def _cmd_commit_seed(args: argparse.Namespace) -> dict[str, Any]:
    if args.input is not None and args.seed is not None:
        raise SamplerError("commit-seed accepts either --input or --seed, not both")
    if args.input is not None:
        doc = _read_json_arg(args.input)
        if not isinstance(doc, Mapping) or "seed" not in doc:
            raise SamplerError("commit-seed --input must be a JSON object containing 'seed'")
        return commit_seed(doc["seed"])
    if args.seed is None:
        raise SamplerError("commit-seed requires --seed or --input")
    return commit_seed(args.seed)


def _cmd_verify_seeds(args: argparse.Namespace) -> dict[str, Any]:
    if args.input is not None:
        doc = _read_json_arg(args.input)
        if not isinstance(doc, Mapping):
            raise SamplerError("verify-seeds --input must be a JSON object")
        return verify_seeds(
            _require_key(doc, "seeds", "verify-seeds input"),
            expected_sampler_seed_sha256=_require_key(doc, "expected_sampler_seed_sha256", "verify-seeds input"),
            expected_signflip_seed_sha256=_require_key(doc, "expected_signflip_seed_sha256", "verify-seeds input"),
        )
    if args.seeds_file is None:
        raise SamplerError("verify-seeds requires --seeds-file (or --input)")
    seeds_obj = _read_json_arg(args.seeds_file)
    if args.registration is not None:
        if args.sampler_seed_sha256 is not None or args.signflip_seed_sha256 is not None:
            raise SamplerError("verify-seeds accepts either --registration or explicit digest flags, not both")
        reg = _read_json_arg(args.registration)
        if not isinstance(reg, Mapping):
            raise SamplerError("registration must be a JSON object")
        commitment = reg.get("sampler_commitment")
        if not isinstance(commitment, Mapping):
            raise SamplerError("registration missing 'sampler_commitment' object")
        if commitment.get("algorithm") != ALGORITHM:
            raise SamplerError(
                f"registration sampler_commitment.algorithm must be {ALGORITHM!r}, got {commitment.get('algorithm')!r}"
            )
        expected_sampler = commitment.get("seed_sha256")
        expected_signflip = reg.get("signflip_seed_sha256")
    else:
        if args.sampler_seed_sha256 is None or args.signflip_seed_sha256 is None:
            raise SamplerError(
                "verify-seeds requires --registration or both --sampler-seed-sha256 and --signflip-seed-sha256"
            )
        expected_sampler = args.sampler_seed_sha256
        expected_signflip = args.signflip_seed_sha256

    return verify_seeds(
        seeds_obj,
        expected_sampler_seed_sha256=expected_sampler,
        expected_signflip_seed_sha256=expected_signflip,
    )


def _cmd_b0x_donors(args: argparse.Namespace) -> dict[str, Any]:
    if args.input is not None:
        doc = _read_json_arg(args.input)
        if not isinstance(doc, Mapping):
            raise SamplerError("b0x-donors --input must be a JSON object")
        repos = _extract_repo_urls(_require_key(doc, "holdout_repositories", "b0x-donors input"))
        by_repo = _extract_clusters_by_repo(_require_key(doc, "clusters_by_repo", "b0x-donors input"))
        return b0x_donors(repos, by_repo, _require_key(doc, "seed", "b0x-donors input"))
    if args.seed is None or args.repos_file is None or args.clusters_file is None:
        raise SamplerError("b0x-donors requires --seed, --repos-file, and --clusters-file (or --input)")
    repos = _extract_repo_urls(_read_json_arg(args.repos_file))
    by_repo = _extract_clusters_by_repo(_read_json_arg(args.clusters_file))
    return b0x_donors(repos, by_repo, args.seed)


def _cmd_verify_golden(args: argparse.Namespace) -> dict[str, Any]:
    golden_path = Path(args.golden) if args.golden is not None else DEFAULT_GOLDEN_PATH
    return verify_golden_file(golden_path)


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="sampler_sha256_rank.py",
        description="Deterministic SHA-256 rank sampler (rsia.sampler.sha256_rank.v1).",
    )
    sub = parser.add_subparsers(dest="command", required=True)

    p_rank = sub.add_parser("rank", help="Rank distinct cluster IDs by SHA-256 rank key.")
    p_rank.add_argument("--input", help="JSON input file (or '-' for stdin).")
    p_rank.add_argument("--seed", help="Unsigned 64-bit integer seed (canonical decimal string).")
    p_rank.add_argument("--purpose", help="ASCII purpose label (1..32 bytes).")
    p_rank.add_argument("--clusters-file", help="JSON file of cluster IDs or cluster pool object.")
    p_rank.add_argument("--cluster", action="append", help="Cluster ID (repeatable).")
    p_rank.set_defaults(handler=_cmd_rank)

    p_draw = sub.add_parser("draw", help="Draw m cluster IDs (unstratified or stratified by repo).")
    p_draw.add_argument("--input", help="JSON input file (or '-' for stdin).")
    p_draw.add_argument("--seed", help="Unsigned 64-bit integer seed (canonical decimal string).")
    p_draw.add_argument("--purpose", help="ASCII purpose label (1..32 bytes).")
    p_draw.add_argument("--count", help="Number of clusters m to draw.")
    p_draw.add_argument("--pool", help="JSON file containing cluster IDs, {repo: [ids]}, or cluster pool object.")
    p_draw.add_argument("--repos-file", help="JSON file of repository URLs or repository entries.")
    p_draw.add_argument("--stratified", action="store_true", help="Force stratified per-repo quota draw.")
    p_draw.add_argument("--unstratified", action="store_true", help="Force unstratified flat draw.")
    p_draw.add_argument("--exclude-file", help="JSON file of exposed cluster IDs to exclude before drawing.")
    p_draw.add_argument(
        "--deduplicate-exposure",
        action="store_true",
        help="Deduplicate raw exposure ledger records in --exclude-file.",
    )
    p_draw.set_defaults(handler=_cmd_draw)

    p_order = sub.add_parser("order", help="Compute cluster execution order (purpose='order').")
    p_order.add_argument("--input", help="JSON input file (or '-' for stdin).")
    p_order.add_argument("--seed", help="Unsigned 64-bit integer seed (canonical decimal string).")
    p_order.add_argument("--clusters-file", help="JSON file of cluster IDs or cluster pool object.")
    p_order.add_argument("--cluster", action="append", help="Cluster ID (repeatable).")
    p_order.set_defaults(handler=_cmd_order)

    p_arm = sub.add_parser("arm-order", help="Compute within-cluster arm execution order.")
    p_arm.add_argument("--input", help="JSON input file (or '-' for stdin).")
    p_arm.add_argument("--seed", help="Unsigned 64-bit integer seed (canonical decimal string).")
    p_arm.add_argument("--cluster-id", help="Cluster ID.")
    p_arm.add_argument("--run-index", help="Non-negative integer run index r.")
    p_arm.add_argument("--arms-file", help="JSON array of arm names.")
    p_arm.add_argument("--arm", action="append", help="Arm name (repeatable).")
    p_arm.set_defaults(handler=_cmd_arm_order)

    p_cpool = sub.add_parser("commit-pool", help="Compute RFC 8785 JCS SHA-256 commitment for a cluster set.")
    p_cpool.add_argument("--input", help="JSON file (or '-' for stdin) of cluster IDs or cluster pool object.")
    p_cpool.add_argument("--cluster", action="append", help="Cluster ID (repeatable).")
    p_cpool.add_argument(
        "--deduplicate-exposure",
        action="store_true",
        help="Deduplicate raw exposure ledger records from --input before computing digest.",
    )
    p_cpool.set_defaults(handler=_cmd_commit_pool)

    p_cseed = sub.add_parser("commit-seed", help="Compute SHA-256 commitment for a uint64 seed.")
    p_cseed.add_argument("--input", help="JSON input file (or '-' for stdin) containing {'seed': ...}.")
    p_cseed.add_argument("--seed", help="Unsigned 64-bit integer seed (canonical decimal string).")
    p_cseed.set_defaults(handler=_cmd_commit_seed)

    p_vseeds = sub.add_parser("verify-seeds", help="Verify seeds.json against committed SHA-256 digests.")
    p_vseeds.add_argument("--input", help="JSON input file (or '-' for stdin).")
    p_vseeds.add_argument("--seeds-file", help="Path to seeds JSON file ({sampler_seed, signflip_seed}).")
    p_vseeds.add_argument("--registration", help="Path to registration JSON file containing seed digests.")
    p_vseeds.add_argument("--sampler-seed-sha256", help="Expected SHA-256 hex digest of sampler_seed.")
    p_vseeds.add_argument("--signflip-seed-sha256", help="Expected SHA-256 hex digest of signflip_seed.")
    p_vseeds.set_defaults(handler=_cmd_verify_seeds)

    p_b0x = sub.add_parser("b0x-donors", help="Construct cross-repository B0x donor permutation.")
    p_b0x.add_argument("--input", help="JSON input file (or '-' for stdin).")
    p_b0x.add_argument("--seed", help="Unsigned 64-bit integer seed (canonical decimal string).")
    p_b0x.add_argument("--repos-file", help="JSON file of holdout_repositories in registration order.")
    p_b0x.add_argument("--clusters-file", help="JSON file of valid B0 clusters grouped by repo or cluster records.")
    p_b0x.set_defaults(handler=_cmd_b0x_donors)

    p_gold = sub.add_parser("verify-golden", help="Verify all golden vectors with byte-exact equality.")
    p_gold.add_argument("--golden", help="Path to golden vector JSON file.")
    p_gold.set_defaults(handler=_cmd_verify_golden)

    return parser


def main(argv: Sequence[str] | None = None) -> int:
    parser = build_parser()
    try:
        args = parser.parse_args(argv)
        result = args.handler(args)
    except SystemExit as exc:
        return int(exc.code) if isinstance(exc.code, int) else 2
    except (SamplerError, KeyError, TypeError, ValueError) as exc:
        print(f"SAMPLER_ERROR: {exc}", file=sys.stderr)
        return 1
    sys.stdout.buffer.write(jcs_bytes(result) + b"\n")
    sys.stdout.buffer.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
