#!/usr/bin/env python3
"""Exact equal-repo-weighted paired cluster sign-flip descriptive statistics.

Implements version ``rsia.signflip_descriptive.v1`` (Python 3.12 standard
library only) for descriptive experiment reporting alongside v4.7 §3.4
statistical deliverables (golden vectors, zero-effect and degenerate
simulations, and skewed zero-mean boundary counterexample verification).

Mathematical summary:
- Given valid paired clusters grouped by repository, let S >= 1 be the number
  of repositories with at least one valid cluster, and n_s >= 1 be the valid
  cluster count in repository s.
- Statistic T = sum_s (1 / S) * mean_{i in s}(d_i), computed exactly with
  ``fractions.Fraction``.
- Null distribution: independent +-1 sign flips per valid cluster. Let m be
  the count of valid clusters with d_i != 0:
    * m == 0: exact p = 1/1.
    * 1 <= m <= 20: exact full enumeration over all 2^m sign assignments
      (identity included), p = #{T* >= T_obs} / 2^m.
    * m > 20: deterministic fixed-seed Monte Carlo with B = 10,000 replicates,
      p = (1 + #{T* >= T_obs}) / (1 + B).
- Paired cluster bootstrap 95% interval: B = 10,000 fixed-seed replicates,
  stratified by repository with replacement, percentile method (2.5% / 97.5%).
- The sign-flip null hypothesis is symmetry of equal-repo-weighted cluster
  differences about 0, NOT a mean-zero test.

This module is strictly for descriptive reporting and program verification.
It never issues FormalEvaluation verdicts and never emits EB-v2 interval keys.
"""
from __future__ import annotations

import argparse
from collections import Counter
from dataclasses import dataclass
from decimal import Decimal
from fractions import Fraction
import hashlib
import json
import math
from pathlib import Path
import re
import sys
from typing import Any, Mapping, Sequence

VERSION = "rsia.signflip_descriptive.v1"
OUTCOME_SCHEMA = "rsia.signflip_outcome_recompute.v1"
COUNTEREXAMPLE_SCHEMA = "rsia.signflip_skewed_counterexample.v1"
GOLDEN_SCHEMA = "rsia.signflip_descriptive_golden.v1"

EXACT_ENUM_MAX_M = 20
DEFAULT_MC_REPLICATES = 10_000
DEFAULT_BOOTSTRAP_REPLICATES = 10_000
PRNG_NAME = "splitmix64_sha256_domain_v1"

MASK64 = (1 << 64) - 1
UINT64_MAX = MASK64
_CANONICAL_UINT_RE = re.compile(r"^(?:0|[1-9][0-9]*)$")

VALID_TRUNCATION_REASONS = frozenset(
    ("none", "truncated_pilot", "truncated_main", "truncated_cost_cap")
)

SYMMETRY_NULL_HYPOTHESIS = (
    "The distribution of equal-repo-weighted cluster-level paired differences "
    "d_i is symmetric about 0. This is a symmetry null hypothesis, not a "
    "mean-zero test; finite-sample exactness requires independent clusters "
    "and exchangeable paired differences across arms (within-repository "
    "cluster correlation or cross-cluster coupling can introduce finite-sample "
    "exchangeability deviations)."
)


@dataclass(frozen=True)
class ClusterRecord:
    """Validated cluster-level paired difference observation."""

    repo: str
    cluster_id: str
    d: Fraction
    valid: bool = True
    invalid_reason: str | None = None


@dataclass(frozen=True)
class OutcomeRow:
    """Validated per-arm-run row from a descriptive experiment outcome table."""

    repo: str
    cluster_id: str
    arm: str
    run_index: int
    y: int
    truncation_reason: str
    cost: Fraction | None
    latency: Fraction | None
    invalid_reason: str | None


@dataclass(frozen=True)
class SignFlipCoreResult:
    """Exact rational core result of the equal-repo-weighted sign-flip test."""

    statistic_t: Fraction
    m: int
    p_value: Fraction
    calculation_method: str
    flips_evaluated: int
    ge_count: int
    valid_clusters: int
    active_repos: int


class SplitMix64:
    """Deterministic platform-independent 64-bit PRNG (SplitMix64)."""

    __slots__ = ("_state",)

    def __init__(self, seed: int) -> None:
        self._state = seed & MASK64

    def next_u64(self) -> int:
        self._state = (self._state + 0x9E3779B97F4A7C15) & MASK64
        z = self._state
        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK64
        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK64
        return (z ^ (z >> 31)) & MASK64

    def randbelow(self, n: int) -> int:
        """Return an unbiased uniform integer in [0, n)."""
        if n <= 0:
            raise ValueError("randbelow bound must be positive")
        if n == 1:
            return 0
        limit = (1 << 64) - ((1 << 64) % n)
        while True:
            x = self.next_u64()
            if x < limit:
                return x % n


def _derive_stream_seed(seed: int, domain: str) -> int:
    payload = f"{VERSION}\0{domain}\0{seed}".encode("utf-8")
    digest = hashlib.sha256(payload).digest()
    return int.from_bytes(digest[:8], "big")


def parse_u64_seed(seed: int | str) -> int:
    """Parse and validate a 64-bit unsigned integer seed (fail-closed)."""
    if isinstance(seed, bool):
        raise ValueError("seed must be a 64-bit unsigned integer, not bool")
    if isinstance(seed, int):
        if not (0 <= seed <= UINT64_MAX):
            raise ValueError(f"seed out of uint64 range: {seed}")
        return seed
    if isinstance(seed, str):
        if not _CANONICAL_UINT_RE.match(seed):
            raise ValueError(f"seed string must be canonical unsigned decimal: {seed!r}")
        value = int(seed)
        if not (0 <= value <= UINT64_MAX):
            raise ValueError(f"seed out of uint64 range: {seed!r}")
        return value
    raise ValueError(f"unsupported seed type: {type(seed).__name__}")


def seed_sha256(seed: int | str) -> str:
    """Compute SHA-256 of the UTF-8 canonical decimal encoding of a uint64 seed."""
    parsed = parse_u64_seed(seed)
    return hashlib.sha256(str(parsed).encode("utf-8")).hexdigest()


def parse_exact_fraction(value: Any, *, field_name: str = "d_i") -> Fraction:
    """Parse a finite rational value into ``fractions.Fraction`` without float drift."""
    if isinstance(value, bool):
        raise ValueError(f"{field_name} must be numeric or rational string, not bool")
    if isinstance(value, Fraction):
        return value
    if isinstance(value, int):
        return Fraction(value, 1)
    if isinstance(value, Decimal):
        if not value.is_finite():
            raise ValueError(f"{field_name} must be finite, got {value!r}")
        return Fraction(value)
    if isinstance(value, float):
        if not math.isfinite(value):
            raise ValueError(f"{field_name} must be finite, got {value!r}")
        return Fraction(str(value))
    if isinstance(value, str):
        if not value or value != value.strip() or "_" in value:
            raise ValueError(f"{field_name} has invalid rational string format: {value!r}")
        lowered = value.lower()
        if "nan" in lowered or "inf" in lowered:
            raise ValueError(f"{field_name} must be finite, got {value!r}")
        try:
            return Fraction(value)
        except (ValueError, ZeroDivisionError) as exc:
            raise ValueError(f"{field_name} is not a valid rational value: {value!r}") from exc
    raise ValueError(f"{field_name} has unsupported type: {type(value).__name__}")


def format_fraction(value: Fraction) -> str:
    """Format a normalized Fraction canonically as ``num/den``."""
    return f"{value.numerator}/{value.denominator}"


def rational_payload(value: Fraction) -> dict[str, Any]:
    """Serialize a Fraction with exact canonical rational text and float value."""
    return {"exact": format_fraction(value), "float": float(value)}


def _validate_positive_int(value: Any, *, field_name: str) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or value <= 0:
        raise ValueError(f"{field_name} must be a positive integer, got {value!r}")
    return value


def _validate_nonempty_str(value: Any, *, field_name: str) -> str:
    if not isinstance(value, str) or not value or value != value.strip():
        raise ValueError(f"{field_name} must be a non-empty trimmed string, got {value!r}")
    return value


def _reject_duplicate_json_keys(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    obj: dict[str, Any] = {}
    for key, val in pairs:
        if key in obj:
            raise ValueError(f"duplicate JSON key: {key!r}")
        obj[key] = val
    return obj


def _reject_json_constant(token: str) -> Any:
    raise ValueError(f"non-finite JSON constant rejected: {token!r}")


def loads_strict_json(raw: str | bytes) -> Any:
    """Parse JSON strictly: reject duplicate keys, NaN/Inf, and binary float drift."""
    text = raw.decode("utf-8") if isinstance(raw, bytes) else raw
    return json.loads(
        text,
        object_pairs_hook=_reject_duplicate_json_keys,
        parse_float=Decimal,
        parse_constant=_reject_json_constant,
    )


def _normalize_clusters(
    clusters: Sequence[ClusterRecord | Mapping[str, Any]],
) -> tuple[list[ClusterRecord], int]:
    """Validate and canonically sort clusters; return (valid_clusters, invalid_count)."""
    if not isinstance(clusters, Sequence) or isinstance(clusters, (str, bytes)):
        raise ValueError("clusters must be a sequence")
    seen_ids: set[str] = set()
    valid_records: list[ClusterRecord] = []
    invalid_count = 0

    for idx, item in enumerate(clusters):
        if isinstance(item, ClusterRecord):
            repo = _validate_nonempty_str(item.repo, field_name=f"clusters[{idx}].repo")
            cid = _validate_nonempty_str(
                item.cluster_id, field_name=f"clusters[{idx}].cluster_id"
            )
            if not isinstance(item.valid, bool):
                raise ValueError(f"clusters[{idx}].valid must be bool")
            if item.invalid_reason is not None and not isinstance(item.invalid_reason, str):
                raise ValueError(f"clusters[{idx}].invalid_reason must be str or None")
            is_valid = item.valid and not (item.invalid_reason and item.invalid_reason.strip())
            d_val = (
                parse_exact_fraction(item.d, field_name=f"clusters[{idx}].d")
                if is_valid
                else Fraction(0, 1)
            )
            record = ClusterRecord(
                repo=repo,
                cluster_id=cid,
                d=d_val,
                valid=is_valid,
                invalid_reason=item.invalid_reason,
            )
        elif isinstance(item, Mapping):
            repo = _validate_nonempty_str(item.get("repo"), field_name=f"clusters[{idx}].repo")
            raw_id = item["cluster_id"] if "cluster_id" in item else item.get("id")
            cid = _validate_nonempty_str(raw_id, field_name=f"clusters[{idx}].cluster_id")
            raw_valid = item.get("valid", True)
            if not isinstance(raw_valid, bool):
                raise ValueError(f"clusters[{idx}].valid must be bool")
            raw_reason = item.get("invalid_reason")
            if raw_reason is not None and not isinstance(raw_reason, str):
                raise ValueError(f"clusters[{idx}].invalid_reason must be str or None")
            is_valid = raw_valid and not (raw_reason and raw_reason.strip())
            if is_valid:
                if "d" in item and "d_i" in item:
                    raise ValueError(f"clusters[{idx}] specifies both 'd' and 'd_i'")
                if "d" in item:
                    raw_d = item["d"]
                elif "d_i" in item:
                    raw_d = item["d_i"]
                else:
                    raise ValueError(f"clusters[{idx}] missing required paired difference 'd'")
                d_val = parse_exact_fraction(raw_d, field_name=f"clusters[{idx}].d")
            else:
                d_val = Fraction(0, 1)
            record = ClusterRecord(
                repo=repo,
                cluster_id=cid,
                d=d_val,
                valid=is_valid,
                invalid_reason=raw_reason,
            )
        else:
            raise ValueError(f"clusters[{idx}] must be ClusterRecord or mapping")

        if record.cluster_id in seen_ids:
            raise ValueError(f"duplicate cluster_id: {record.cluster_id!r}")
        seen_ids.add(record.cluster_id)

        if record.valid:
            valid_records.append(record)
        else:
            invalid_count += 1

    if not valid_records:
        raise ValueError("at least one valid cluster is required")

    valid_records.sort(key=lambda rec: (rec.repo, rec.cluster_id))
    return valid_records, invalid_count


def _group_by_repo(
    valid_records: Sequence[ClusterRecord],
) -> list[tuple[str, list[ClusterRecord]]]:
    grouped: dict[str, list[ClusterRecord]] = {}
    for rec in valid_records:
        grouped.setdefault(rec.repo, []).append(rec)
    return [(repo, grouped[repo]) for repo in sorted(grouped)]


def _prepare_exact_scaled(
    repo_groups: Sequence[tuple[str, list[ClusterRecord]]],
) -> tuple[Fraction, int, list[list[int]], list[int], int]:
    """Scale exact cluster contributions to common-denominator Python integers.

    Returns ``(T_obs, common_denom, scaled_by_repo, nonzero_scaled, s_obs)``.
    """
    active_repos = len(repo_groups)
    repo_weighted: list[list[Fraction]] = []
    all_weighted: list[Fraction] = []
    t_obs = Fraction(0, 1)

    for _, recs in repo_groups:
        n_s = len(recs)
        weight = Fraction(1, active_repos * n_s)
        repo_x = [rec.d * weight for rec in recs]
        repo_weighted.append(repo_x)
        all_weighted.extend(repo_x)
        t_obs += sum((rec.d for rec in recs), Fraction(0, 1)) / Fraction(active_repos * n_s)

    denoms = [x.denominator for x in all_weighted]
    common_denom = math.lcm(*denoms) if denoms else 1
    scaled_by_repo = [
        [x.numerator * (common_denom // x.denominator) for x in repo_x]
        for repo_x in repo_weighted
    ]
    nonzero_scaled = [
        val for repo_vals in scaled_by_repo for val in repo_vals if val != 0
    ]
    s_obs = sum(nonzero_scaled)
    if Fraction(s_obs, common_denom) != t_obs:
        raise RuntimeError("exact integer scaling invariant violation")
    return t_obs, common_denom, scaled_by_repo, nonzero_scaled, s_obs


def _all_signed_sums(values: Sequence[int]) -> list[int]:
    """Return sorted exact integer sums over all 2^len(values) +-1 sign flips."""
    sums = [0]
    for v in values:
        sums = [s + v for s in sums] + [s - v for s in sums]
    sums.sort()
    return sums


def _exact_enum_ge_count(nonzero_scaled: Sequence[int], s_obs: int) -> int:
    """Exact count of +-1 flips with signed sum >= s_obs (identity included).

    Uses exact integer meet-in-the-middle over the two halves of nonzero_scaled,
    which is bit-identical to enumerating all 2^m assignments.
    """
    m = len(nonzero_scaled)
    if m == 0:
        return 1
    mid = m // 2
    left_sums = _all_signed_sums(nonzero_scaled[:mid])
    right_sums = _all_signed_sums(nonzero_scaled[mid:])
    right_len = len(right_sums)
    j = right_len
    ge_count = 0
    for u in left_sums:
        while j > 0 and u + right_sums[j - 1] >= s_obs:
            j -= 1
        ge_count += right_len - j
    return ge_count


def _build_byte_sign_luts(nonzero_scaled: Sequence[int]) -> list[tuple[int, list[int]]]:
    """Precompute exact signed-sum tables for 8-element chunks of nonzero_scaled."""
    chunks: list[tuple[int, list[int]]] = []
    for start in range(0, len(nonzero_scaled), 8):
        chunk = nonzero_scaled[start : start + 8]
        size = len(chunk)
        table = [0] * (1 << size)
        for mask in range(1 << size):
            total = 0
            for bit, val in enumerate(chunk):
                total += val if (mask >> bit) & 1 else -val
            table[mask] = total
        chunks.append(((1 << size) - 1, table))
    return chunks


def _monte_carlo_ge_count(
    nonzero_scaled: Sequence[int],
    s_obs: int,
    *,
    seed_u64: int,
    replicates: int,
) -> int:
    """Fixed-seed deterministic Monte Carlo count of #{T* >= T_obs}."""
    m = len(nonzero_scaled)
    chunks = _build_byte_sign_luts(nonzero_scaled)
    num_chunks = len(chunks)
    n_words = (m + 63) // 64
    word_groups: list[list[tuple[int, int, list[int]]]] = []
    for w_idx in range(n_words):
        base = w_idx * 8
        end = min(base + 8, num_chunks)
        group: list[tuple[int, int, list[int]]] = []
        for offset, c_idx in enumerate(range(base, end)):
            mask, table = chunks[c_idx]
            group.append((offset * 8, mask, table))
        word_groups.append(group)

    state = _derive_stream_seed(seed_u64, "signflip_mc") & MASK64
    ge_count = 0

    if num_chunks == 3:
        m0, t0 = chunks[0]
        m1, t1 = chunks[1]
        m2, t2 = chunks[2]
        for _ in range(replicates):
            state = (state + 0x9E3779B97F4A7C15) & MASK64
            z = state
            z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK64
            z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK64
            word = (z ^ (z >> 31)) & MASK64
            if t0[word & m0] + t1[(word >> 8) & m1] + t2[(word >> 16) & m2] >= s_obs:
                ge_count += 1
        return ge_count

    for _ in range(replicates):
        total = 0
        for group in word_groups:
            state = (state + 0x9E3779B97F4A7C15) & MASK64
            z = state
            z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK64
            z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK64
            word = (z ^ (z >> 31)) & MASK64
            for shift, mask, table in group:
                total += table[(word >> shift) & mask]
        if total >= s_obs:
            ge_count += 1
    return ge_count


def _exact_percentile(sorted_values: Sequence[Fraction], q: Fraction) -> Fraction:
    """Linearly interpolated percentile (Type 7) computed in exact Fractions."""
    count = len(sorted_values)
    if count == 0:
        raise ValueError("cannot compute percentile of empty sequence")
    if count == 1:
        return sorted_values[0]
    pos = q * Fraction(count - 1, 1)
    lo = math.floor(pos)
    hi = math.ceil(pos)
    if lo == hi:
        return sorted_values[lo]
    frac = pos - Fraction(lo, 1)
    return sorted_values[lo] * (Fraction(1, 1) - frac) + sorted_values[hi] * frac


def _exact_percentile_int_scaled(
    sorted_ints: Sequence[int], denom: int, q: Fraction
) -> Fraction:
    """Exact Type-7 percentile for scaled integer replicates ``val / denom``."""
    count = len(sorted_ints)
    if count == 0:
        raise ValueError("cannot compute percentile of empty sequence")
    if count == 1:
        return Fraction(sorted_ints[0], denom)
    pos = q * Fraction(count - 1, 1)
    lo = math.floor(pos)
    hi = math.ceil(pos)
    if lo == hi:
        return Fraction(sorted_ints[lo], denom)
    frac = pos - Fraction(lo, 1)
    interpolated = (
        Fraction(sorted_ints[lo], 1) * (Fraction(1, 1) - frac)
        + Fraction(sorted_ints[hi], 1) * frac
    )
    return interpolated / Fraction(denom, 1)


def _paired_cluster_bootstrap_t(
    scaled_by_repo: Sequence[Sequence[int]],
    common_denom: int,
    *,
    seed_u64: int,
    replicates: int,
) -> tuple[Fraction, Fraction]:
    """Stratified-by-repo paired cluster percentile bootstrap 95% interval for T."""
    repo_specs: list[tuple[Sequence[int], int, int]] = []
    for repo_vals in scaled_by_repo:
        n_s = len(repo_vals)
        limit = (1 << 64) - ((1 << 64) % n_s) if n_s > 1 else (1 << 64)
        repo_specs.append((repo_vals, n_s, limit))

    state = _derive_stream_seed(seed_u64, "bootstrap_t") & MASK64
    totals: list[int] = [0] * replicates

    for rep in range(replicates):
        total = 0
        for repo_vals, n_s, limit in repo_specs:
            if n_s == 1:
                total += repo_vals[0]
                continue
            for _ in range(n_s):
                while True:
                    state = (state + 0x9E3779B97F4A7C15) & MASK64
                    z = state
                    z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK64
                    z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK64
                    x = (z ^ (z >> 31)) & MASK64
                    if x < limit:
                        total += repo_vals[x % n_s]
                        break
        totals[rep] = total

    totals.sort()
    lower = _exact_percentile_int_scaled(totals, common_denom, Fraction(25, 1000))
    upper = _exact_percentile_int_scaled(totals, common_denom, Fraction(975, 1000))
    return lower, upper


def _compute_histogram(values: Sequence[Fraction]) -> list[dict[str, Any]]:
    counts = Counter(values)
    total = len(values)
    return [
        {
            "value": rational_payload(val),
            "count": counts[val],
            "proportion": rational_payload(Fraction(counts[val], total)),
        }
        for val in sorted(counts)
    ]


def _compute_sample_skewness(values: Sequence[Fraction]) -> dict[str, Any]:
    """Compute adjusted Fisher-Pearson sample skewness G1 using exact moments."""
    n = len(values)
    if n < 3:
        return {
            "value": None,
            "moment_skewness": None,
            "definition": "adjusted_fisher_pearson_G1",
            "n": n,
            "undefined_reason": "n_lt_3",
        }
    mean = sum(values, Fraction(0, 1)) / Fraction(n, 1)
    m2 = sum(((v - mean) ** 2 for v in values), Fraction(0, 1)) / Fraction(n, 1)
    if m2 == 0:
        return {
            "value": None,
            "moment_skewness": None,
            "definition": "adjusted_fisher_pearson_G1",
            "n": n,
            "undefined_reason": "zero_variance",
        }
    m3 = sum(((v - mean) ** 3 for v in values), Fraction(0, 1)) / Fraction(n, 1)
    g1 = float(m3) / (float(m2) ** 1.5)
    g1_adj = math.sqrt(n * (n - 1)) / (n - 2) * g1
    return {
        "value": g1_adj,
        "moment_skewness": g1,
        "definition": "adjusted_fisher_pearson_G1",
        "n": n,
        "undefined_reason": None,
    }


def compute_signflip_test(
    clusters: Sequence[ClusterRecord | Mapping[str, Any]],
    *,
    seed: int | str = 0,
    mc_replicates: int = DEFAULT_MC_REPLICATES,
) -> SignFlipCoreResult:
    """Compute exact equal-repo-weighted T and one-sided sign-flip p-value."""
    seed_u64 = parse_u64_seed(seed)
    mc_b = _validate_positive_int(mc_replicates, field_name="mc_replicates")
    valid_records, _ = _normalize_clusters(clusters)
    repo_groups = _group_by_repo(valid_records)
    t_obs, _, _, nonzero_scaled, s_obs = _prepare_exact_scaled(repo_groups)
    m = len(nonzero_scaled)

    if m == 0:
        return SignFlipCoreResult(
            statistic_t=t_obs,
            m=0,
            p_value=Fraction(1, 1),
            calculation_method="exact_enum",
            flips_evaluated=1,
            ge_count=1,
            valid_clusters=len(valid_records),
            active_repos=len(repo_groups),
        )
    if m <= EXACT_ENUM_MAX_M:
        ge_count = _exact_enum_ge_count(nonzero_scaled, s_obs)
        total_flips = 1 << m
        return SignFlipCoreResult(
            statistic_t=t_obs,
            m=m,
            p_value=Fraction(ge_count, total_flips),
            calculation_method="exact_enum",
            flips_evaluated=total_flips,
            ge_count=ge_count,
            valid_clusters=len(valid_records),
            active_repos=len(repo_groups),
        )
    ge_count = _monte_carlo_ge_count(
        nonzero_scaled, s_obs, seed_u64=seed_u64, replicates=mc_b
    )
    return SignFlipCoreResult(
        statistic_t=t_obs,
        m=m,
        p_value=Fraction(1 + ge_count, 1 + mc_b),
        calculation_method="monte_carlo",
        flips_evaluated=mc_b,
        ge_count=ge_count,
        valid_clusters=len(valid_records),
        active_repos=len(repo_groups),
    )


def signflip_descriptive(
    clusters: Sequence[ClusterRecord | Mapping[str, Any]],
    *,
    seed: int | str = 0,
    mc_replicates: int = DEFAULT_MC_REPLICATES,
    bootstrap_replicates: int = DEFAULT_BOOTSTRAP_REPLICATES,
) -> dict[str, Any]:
    """Run full ``rsia.signflip_descriptive.v1`` descriptive report computation."""
    seed_u64 = parse_u64_seed(seed)
    mc_b = _validate_positive_int(mc_replicates, field_name="mc_replicates")
    boot_b = _validate_positive_int(
        bootstrap_replicates, field_name="bootstrap_replicates"
    )
    valid_records, invalid_count = _normalize_clusters(clusters)
    repo_groups = _group_by_repo(valid_records)
    t_obs, common_denom, scaled_by_repo, nonzero_scaled, s_obs = _prepare_exact_scaled(
        repo_groups
    )
    m = len(nonzero_scaled)

    if m == 0:
        method = "exact_enum"
        ge_count = 1
        flips_evaluated = 1
        p_value = Fraction(1, 1)
    elif m <= EXACT_ENUM_MAX_M:
        method = "exact_enum"
        ge_count = _exact_enum_ge_count(nonzero_scaled, s_obs)
        flips_evaluated = 1 << m
        p_value = Fraction(ge_count, flips_evaluated)
    else:
        method = "monte_carlo"
        ge_count = _monte_carlo_ge_count(
            nonzero_scaled, s_obs, seed_u64=seed_u64, replicates=mc_b
        )
        flips_evaluated = mc_b
        p_value = Fraction(1 + ge_count, 1 + mc_b)

    ci_lower, ci_upper = _paired_cluster_bootstrap_t(
        scaled_by_repo, common_denom, seed_u64=seed_u64, replicates=boot_b
    )

    active_repos = len(repo_groups)
    repo_strata: list[dict[str, Any]] = []
    for repo_name, recs in repo_groups:
        n_s = len(recs)
        ds = [rec.d for rec in recs]
        mean_d = sum(ds, Fraction(0, 1)) / Fraction(n_s, 1)
        repo_strata.append(
            {
                "repo": repo_name,
                "valid_clusters": n_s,
                "nonzero_clusters": sum(1 for val in ds if val != 0),
                "repo_weight": rational_payload(Fraction(1, active_repos)),
                "cluster_weight": rational_payload(Fraction(1, active_repos * n_s)),
                "mean_d": rational_payload(mean_d),
                "min_d": rational_payload(min(ds)),
                "max_d": rational_payload(max(ds)),
            }
        )

    all_d = [rec.d for rec in valid_records]
    seed_str = str(seed_u64)

    return {
        "version": VERSION,
        "descriptive_only": True,
        "formal_evaluation": False,
        "mean_zero_test": False,
        "null_hypothesis": SYMMETRY_NULL_HYPOTHESIS,
        "point_estimate": rational_payload(t_obs),
        "T": rational_payload(t_obs),
        "m": m,
        "p": rational_payload(p_value),
        "calculation_method": method,
        "flips_evaluated": flips_evaluated,
        "ge_count": ge_count,
        "seed": seed_str,
        "seed_sha256": seed_sha256(seed_u64),
        "prng": PRNG_NAME,
        "cluster_ordering": "canonical_repo_then_cluster_id",
        "valid_clusters": len(valid_records),
        "invalid_clusters": invalid_count,
        "active_repos": active_repos,
        "bootstrap_ci_95": {
            "level": 0.95,
            "method": "paired_cluster_percentile",
            "resampling": "stratified_by_repo_with_replacement",
            "replicates": boot_b,
            "seed": seed_str,
            "lower_percentile": 2.5,
            "upper_percentile": 97.5,
            "lower": rational_payload(ci_lower),
            "upper": rational_payload(ci_upper),
        },
        "repo_strata": repo_strata,
        "d_histogram": _compute_histogram(all_d),
        "d_sample_skewness": _compute_sample_skewness(all_d),
    }


def nearest_rank_percentile(
    values: Sequence[Fraction | int | Decimal | float | str],
    percentile_num: int,
    percentile_den: int = 100,
) -> Fraction:
    """Compute exact nearest-rank percentile: ceil((num/den) * N)-th sorted element."""
    if not values:
        raise ValueError("nearest_rank_percentile requires at least one value")
    if (
        isinstance(percentile_num, bool)
        or not isinstance(percentile_num, int)
        or isinstance(percentile_den, bool)
        or not isinstance(percentile_den, int)
        or percentile_num <= 0
        or percentile_den <= 0
        or percentile_num > percentile_den
    ):
        raise ValueError("percentile must be positive integers with num <= den")
    parsed = [parse_exact_fraction(v, field_name=f"values[{i}]") for i, v in enumerate(values)]
    ordered = sorted(parsed)
    n = len(ordered)
    rank_1based = (percentile_num * n + percentile_den - 1) // percentile_den
    return ordered[rank_1based - 1]


def compute_cost_ratio(
    treatment_costs: Sequence[Fraction | int | Decimal | float | str],
    control_costs: Sequence[Fraction | int | Decimal | float | str],
    *,
    paired_repo_cluster_costs: Sequence[Sequence[tuple[Fraction, int, Fraction, int]]] | None = None,
    seed: int | str = 0,
    bootstrap_replicates: int = DEFAULT_BOOTSTRAP_REPLICATES,
) -> dict[str, Any]:
    """Compute R_c = mean(treatment_cost) / mean(control_cost) with zero-division guard."""
    if not treatment_costs or not control_costs:
        raise ValueError("treatment_costs and control_costs must be non-empty")
    t_costs: list[Fraction] = []
    for idx, raw_val in enumerate(treatment_costs):
        val = parse_exact_fraction(raw_val, field_name=f"treatment_costs[{idx}]")
        if val < 0:
            raise ValueError(f"treatment_costs[{idx}] must be non-negative")
        t_costs.append(val)
    c_costs: list[Fraction] = []
    for idx, raw_val in enumerate(control_costs):
        val = parse_exact_fraction(raw_val, field_name=f"control_costs[{idx}]")
        if val < 0:
            raise ValueError(f"control_costs[{idx}] must be non-negative")
        c_costs.append(val)

    seed_u64 = parse_u64_seed(seed)
    boot_b = _validate_positive_int(
        bootstrap_replicates, field_name="bootstrap_replicates"
    )
    mean_treat = sum(t_costs, Fraction(0, 1)) / Fraction(len(t_costs), 1)
    mean_ctrl = sum(c_costs, Fraction(0, 1)) / Fraction(len(c_costs), 1)

    if mean_ctrl == 0:
        return {
            "status": "uncomputable",
            "reason": "control_mean_cost_zero",
            "ratio": None,
            "treatment_mean_cost": rational_payload(mean_treat),
            "control_mean_cost": rational_payload(mean_ctrl),
            "treatment_valid_runs": len(t_costs),
            "control_valid_runs": len(c_costs),
            "bootstrap_ci_95": None,
        }

    ratio = mean_treat / mean_ctrl
    bootstrap_ci: dict[str, Any] | None = None

    if paired_repo_cluster_costs is not None:
        all_denoms = [
            val.denominator
            for repo_clusters in paired_repo_cluster_costs
            for t_c, _, c_c, _ in repo_clusters
            for val in (t_c, c_c)
        ]
        cost_denom = math.lcm(*all_denoms) if all_denoms else 1
        scaled_repos: list[tuple[list[tuple[int, int, int, int]], int, int]] = []
        for repo_clusters in paired_repo_cluster_costs:
            n_s = len(repo_clusters)
            if n_s == 0:
                raise ValueError("paired_repo_cluster_costs cannot contain an empty repo")
            scaled_items = [
                (
                    t_c.numerator * (cost_denom // t_c.denominator),
                    t_n,
                    c_c.numerator * (cost_denom // c_c.denominator),
                    c_n,
                )
                for t_c, t_n, c_c, c_n in repo_clusters
            ]
            limit = (1 << 64) - ((1 << 64) % n_s) if n_s > 1 else (1 << 64)
            scaled_repos.append((scaled_items, n_s, limit))

        state = _derive_stream_seed(seed_u64, "bootstrap_rc") & MASK64
        ratios: list[Fraction] = []
        zero_control_draws = 0
        for _ in range(boot_b):
            t_sum = 0
            t_cnt = 0
            c_sum = 0
            c_cnt = 0
            for scaled_items, n_s, limit in scaled_repos:
                if n_s == 1:
                    t_c, t_n, c_c, c_n = scaled_items[0]
                    t_sum += t_c
                    t_cnt += t_n
                    c_sum += c_c
                    c_cnt += c_n
                    continue
                for _ in range(n_s):
                    while True:
                        state = (state + 0x9E3779B97F4A7C15) & MASK64
                        z = state
                        z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK64
                        z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK64
                        x = (z ^ (z >> 31)) & MASK64
                        if x < limit:
                            t_c, t_n, c_c, c_n = scaled_items[x % n_s]
                            t_sum += t_c
                            t_cnt += t_n
                            c_sum += c_c
                            c_cnt += c_n
                            break
            if c_sum == 0 or c_cnt == 0 or t_cnt == 0:
                zero_control_draws += 1
            else:
                ratios.append(Fraction(t_sum * c_cnt, c_sum * t_cnt))

        if zero_control_draws > 0:
            bootstrap_ci = {
                "status": "uncomputable",
                "reason": "zero_control_cost_bootstrap_replicate",
                "zero_control_replicates": zero_control_draws,
                "replicates": boot_b,
                "seed": str(seed_u64),
                "lower": None,
                "upper": None,
            }
        else:
            ratios.sort()
            lower = _exact_percentile(ratios, Fraction(25, 1000))
            upper = _exact_percentile(ratios, Fraction(975, 1000))
            bootstrap_ci = {
                "status": "ok",
                "level": 0.95,
                "method": "paired_cluster_percentile",
                "resampling": "stratified_by_repo_with_replacement",
                "replicates": boot_b,
                "seed": str(seed_u64),
                "lower_percentile": 2.5,
                "upper_percentile": 97.5,
                "lower": rational_payload(lower),
                "upper": rational_payload(upper),
            }

    return {
        "status": "ok",
        "reason": None,
        "ratio": rational_payload(ratio),
        "treatment_mean_cost": rational_payload(mean_treat),
        "control_mean_cost": rational_payload(mean_ctrl),
        "treatment_valid_runs": len(treatment_costs),
        "control_valid_runs": len(control_costs),
        "bootstrap_ci_95": bootstrap_ci,
    }


def compute_p95_latency_ratio(
    treatment_latencies: Sequence[Fraction | int | Decimal | float | str],
    control_latencies: Sequence[Fraction | int | Decimal | float | str],
) -> dict[str, Any]:
    """Compute R_l = p95(treatment_latency) / p95(control_latency) with zero guard."""
    if not treatment_latencies or not control_latencies:
        raise ValueError("treatment_latencies and control_latencies must be non-empty")
    t_lat: list[Fraction] = []
    for idx, raw_val in enumerate(treatment_latencies):
        val = parse_exact_fraction(raw_val, field_name=f"treatment_latencies[{idx}]")
        if val < 0:
            raise ValueError(f"treatment_latencies[{idx}] must be non-negative")
        t_lat.append(val)
    c_lat: list[Fraction] = []
    for idx, raw_val in enumerate(control_latencies):
        val = parse_exact_fraction(raw_val, field_name=f"control_latencies[{idx}]")
        if val < 0:
            raise ValueError(f"control_latencies[{idx}] must be non-negative")
        c_lat.append(val)

    p95_treat = nearest_rank_percentile(t_lat, 95, 100)
    p95_ctrl = nearest_rank_percentile(c_lat, 95, 100)

    if p95_ctrl == 0:
        return {
            "status": "uncomputable",
            "reason": "control_p95_latency_zero",
            "ratio": None,
            "treatment_p95": rational_payload(p95_treat),
            "control_p95": rational_payload(p95_ctrl),
            "percentile_definition": "nearest_rank_ceil_0.95_N",
            "treatment_valid_runs": len(t_lat),
            "control_valid_runs": len(c_lat),
        }

    return {
        "status": "ok",
        "reason": None,
        "ratio": rational_payload(p95_treat / p95_ctrl),
        "treatment_p95": rational_payload(p95_treat),
        "control_p95": rational_payload(p95_ctrl),
        "percentile_definition": "nearest_rank_ceil_0.95_N",
        "treatment_valid_runs": len(t_lat),
        "control_valid_runs": len(c_lat),
    }


def _parse_outcome_rows(
    outcomes: Sequence[OutcomeRow | Mapping[str, Any]],
) -> list[OutcomeRow]:
    if not isinstance(outcomes, Sequence) or isinstance(outcomes, (str, bytes)) or not outcomes:
        raise ValueError("outcomes must be a non-empty sequence")

    rows: list[OutcomeRow] = []
    seen_keys: set[tuple[str, str, int]] = set()
    cluster_repo_map: dict[str, str] = {}

    for idx, item in enumerate(outcomes):
        if isinstance(item, OutcomeRow):
            repo = _validate_nonempty_str(item.repo, field_name=f"outcomes[{idx}].repo")
            cid = _validate_nonempty_str(
                item.cluster_id, field_name=f"outcomes[{idx}].cluster_id"
            )
            arm = _validate_nonempty_str(item.arm, field_name=f"outcomes[{idx}].arm")
            if (
                isinstance(item.run_index, bool)
                or not isinstance(item.run_index, int)
                or item.run_index < 0
            ):
                raise ValueError(f"outcomes[{idx}].run_index must be a non-negative int")
            if item.invalid_reason is not None and not isinstance(item.invalid_reason, str):
                raise ValueError(f"outcomes[{idx}].invalid_reason must be str or None")
            invalid_reason = (
                item.invalid_reason.strip()
                if isinstance(item.invalid_reason, str) and item.invalid_reason.strip()
                else None
            )
            if (
                not isinstance(item.truncation_reason, str)
                or item.truncation_reason not in VALID_TRUNCATION_REASONS
            ):
                raise ValueError(
                    f"outcomes[{idx}].truncation_reason must be in {sorted(VALID_TRUNCATION_REASONS)}"
                )
            if (
                isinstance(item.y, bool)
                or not isinstance(item.y, int)
                or item.y not in (0, 1)
            ):
                raise ValueError(f"outcomes[{idx}].y must be integer 0 or 1")
            if invalid_reason is None and item.truncation_reason != "none" and item.y != 0:
                raise ValueError(
                    f"outcomes[{idx}] truncated run ({item.truncation_reason}) must have y == 0"
                )
            cost_val = (
                None
                if item.cost is None
                else parse_exact_fraction(item.cost, field_name=f"outcomes[{idx}].cost")
            )
            if cost_val is not None and cost_val < 0:
                raise ValueError(f"outcomes[{idx}].cost must be non-negative")
            latency_val = (
                None
                if item.latency is None
                else parse_exact_fraction(
                    item.latency, field_name=f"outcomes[{idx}].latency"
                )
            )
            if latency_val is not None and latency_val < 0:
                raise ValueError(f"outcomes[{idx}].latency must be non-negative")
            row = OutcomeRow(
                repo=repo,
                cluster_id=cid,
                arm=arm,
                run_index=item.run_index,
                y=item.y,
                truncation_reason=item.truncation_reason,
                cost=cost_val,
                latency=latency_val,
                invalid_reason=invalid_reason,
            )
        elif isinstance(item, Mapping):
            repo = _validate_nonempty_str(item.get("repo"), field_name=f"outcomes[{idx}].repo")
            raw_cid = item["cluster_id"] if "cluster_id" in item else item.get("id")
            cid = _validate_nonempty_str(raw_cid, field_name=f"outcomes[{idx}].cluster_id")
            arm = _validate_nonempty_str(item.get("arm"), field_name=f"outcomes[{idx}].arm")
            raw_run_idx = item.get("run_index")
            if isinstance(raw_run_idx, bool) or not isinstance(raw_run_idx, int) or raw_run_idx < 0:
                raise ValueError(f"outcomes[{idx}].run_index must be a non-negative int")
            raw_valid = item.get("valid", True)
            if not isinstance(raw_valid, bool):
                raise ValueError(f"outcomes[{idx}].valid must be bool")
            raw_reason = item.get("invalid_reason")
            if raw_reason is not None and not isinstance(raw_reason, str):
                raise ValueError(f"outcomes[{idx}].invalid_reason must be str or None")
            invalid_reason = (
                raw_reason.strip()
                if isinstance(raw_reason, str) and raw_reason.strip()
                else (None if raw_valid else "marked_invalid")
            )

            trunc = item.get("truncation_reason", "none")
            if not isinstance(trunc, str) or trunc not in VALID_TRUNCATION_REASONS:
                raise ValueError(
                    f"outcomes[{idx}].truncation_reason must be in {sorted(VALID_TRUNCATION_REASONS)}"
                )

            raw_y = item.get("y")
            if invalid_reason is None:
                if isinstance(raw_y, bool) or not isinstance(raw_y, int) or raw_y not in (0, 1):
                    raise ValueError(f"outcomes[{idx}].y must be integer 0 or 1")
                if trunc != "none" and raw_y != 0:
                    raise ValueError(
                        f"outcomes[{idx}] truncated run ({trunc}) must have y == 0"
                    )
                y_val = raw_y
            else:
                if raw_y is None:
                    y_val = 0
                elif isinstance(raw_y, bool) or not isinstance(raw_y, int) or raw_y not in (0, 1):
                    raise ValueError(f"outcomes[{idx}].y must be integer 0 or 1")
                else:
                    y_val = raw_y

            raw_cost = item["cost"] if "cost" in item else item.get("cost_usd_micros")
            cost_val: Fraction | None
            if raw_cost is None:
                cost_val = None
            else:
                cost_val = parse_exact_fraction(raw_cost, field_name=f"outcomes[{idx}].cost")
                if cost_val < 0:
                    raise ValueError(f"outcomes[{idx}].cost must be non-negative")

            raw_latency = (
                item["latency"]
                if "latency" in item
                else item.get("latency_ms", item.get("latency_secs"))
            )
            latency_val: Fraction | None
            if raw_latency is None:
                latency_val = None
            else:
                latency_val = parse_exact_fraction(
                    raw_latency, field_name=f"outcomes[{idx}].latency"
                )
                if latency_val < 0:
                    raise ValueError(f"outcomes[{idx}].latency must be non-negative")

            row = OutcomeRow(
                repo=repo,
                cluster_id=cid,
                arm=arm,
                run_index=raw_run_idx,
                y=y_val,
                truncation_reason=trunc,
                cost=cost_val,
                latency=latency_val,
                invalid_reason=invalid_reason,
            )
        else:
            raise ValueError(f"outcomes[{idx}] must be OutcomeRow or mapping")

        key = (row.cluster_id, row.arm, row.run_index)
        if key in seen_keys:
            raise ValueError(f"duplicate outcome row key: {key!r}")
        seen_keys.add(key)

        prev_repo = cluster_repo_map.get(row.cluster_id)
        if prev_repo is not None and prev_repo != row.repo:
            raise ValueError(
                f"cluster {row.cluster_id!r} maps to multiple repos: {prev_repo!r} vs {row.repo!r}"
            )
        cluster_repo_map[row.cluster_id] = row.repo
        rows.append(row)

    return rows


def recompute_from_outcomes(
    outcomes: Sequence[OutcomeRow | Mapping[str, Any]],
    *,
    treatment_arm: str,
    control_arm: str,
    seed: int | str = 0,
    mc_replicates: int = DEFAULT_MC_REPLICATES,
    bootstrap_replicates: int = DEFAULT_BOOTSTRAP_REPLICATES,
) -> dict[str, Any]:
    """Recompute T, p, bootstrap CI, R_c, and R_l from a per-arm-run outcome table."""
    treat_name = _validate_nonempty_str(treatment_arm, field_name="treatment_arm")
    ctrl_name = _validate_nonempty_str(control_arm, field_name="control_arm")
    if treat_name == ctrl_name:
        raise ValueError("treatment_arm and control_arm must be distinct")

    seed_u64 = parse_u64_seed(seed)
    mc_b = _validate_positive_int(mc_replicates, field_name="mc_replicates")
    boot_b = _validate_positive_int(
        bootstrap_replicates, field_name="bootstrap_replicates"
    )
    all_rows = _parse_outcome_rows(outcomes)

    # Propagate cluster-level invalidation across all arms in the table so a
    # cluster invalidated in any arm is excluded consistently across every arm.
    global_invalid_reasons: dict[str, set[str]] = {}
    for row in all_rows:
        if row.invalid_reason is not None:
            global_invalid_reasons.setdefault(row.cluster_id, set()).add(row.invalid_reason)

    by_cluster: dict[str, list[OutcomeRow]] = {}
    for row in all_rows:
        if row.arm in (treat_name, ctrl_name):
            by_cluster.setdefault(row.cluster_id, []).append(row)

    if not by_cluster:
        raise ValueError("no outcome rows matched treatment_arm or control_arm")

    cluster_records: list[ClusterRecord] = []
    valid_treat_costs: list[Fraction] = []
    valid_ctrl_costs: list[Fraction] = []
    valid_treat_latencies: list[Fraction] = []
    valid_ctrl_latencies: list[Fraction] = []
    repo_cluster_costs: dict[str, list[tuple[Fraction, int, Fraction, int]]] = {}
    truncation_counts = {
        treat_name: Counter(),
        ctrl_name: Counter(),
    }
    invalid_clusters: list[dict[str, Any]] = []

    for cid in sorted(by_cluster):
        c_rows = by_cluster[cid]
        repo = c_rows[0].repo
        reasons = sorted(global_invalid_reasons.get(cid, set()))
        if reasons:
            cluster_records.append(
                ClusterRecord(
                    repo=repo,
                    cluster_id=cid,
                    d=Fraction(0, 1),
                    valid=False,
                    invalid_reason=";".join(reasons),
                )
            )
            invalid_clusters.append(
                {"cluster_id": cid, "repo": repo, "reasons": reasons}
            )
            continue

        t_rows = [r for r in c_rows if r.arm == treat_name]
        c_arm_rows = [r for r in c_rows if r.arm == ctrl_name]
        if not t_rows or not c_arm_rows:
            raise ValueError(
                f"valid cluster {cid!r} is missing runs for arm "
                f"{treat_name!r} or {ctrl_name!r}"
            )
        if len(t_rows) != len(c_arm_rows):
            raise ValueError(
                f"valid cluster {cid!r} has unbalanced run counts: "
                f"{len(t_rows)} vs {len(c_arm_rows)}"
            )

        k = len(t_rows)
        q_treat = Fraction(sum(r.y for r in t_rows), k)
        q_ctrl = Fraction(sum(r.y for r in c_arm_rows), k)
        cluster_records.append(
            ClusterRecord(repo=repo, cluster_id=cid, d=q_treat - q_ctrl, valid=True)
        )

        t_cost_sum = Fraction(0, 1)
        c_cost_sum = Fraction(0, 1)
        for r in t_rows:
            if r.cost is None or r.latency is None:
                raise ValueError(f"valid treatment row in cluster {cid!r} missing cost or latency")
            valid_treat_costs.append(r.cost)
            valid_treat_latencies.append(r.latency)
            t_cost_sum += r.cost
            truncation_counts[treat_name][r.truncation_reason] += 1
        for r in c_arm_rows:
            if r.cost is None or r.latency is None:
                raise ValueError(f"valid control row in cluster {cid!r} missing cost or latency")
            valid_ctrl_costs.append(r.cost)
            valid_ctrl_latencies.append(r.latency)
            c_cost_sum += r.cost
            truncation_counts[ctrl_name][r.truncation_reason] += 1

        repo_cluster_costs.setdefault(repo, []).append((t_cost_sum, k, c_cost_sum, k))

    signflip_report = signflip_descriptive(
        cluster_records,
        seed=seed_u64,
        mc_replicates=mc_b,
        bootstrap_replicates=boot_b,
    )

    ordered_repo_costs = [repo_cluster_costs[repo] for repo in sorted(repo_cluster_costs)]
    r_c = compute_cost_ratio(
        valid_treat_costs,
        valid_ctrl_costs,
        paired_repo_cluster_costs=ordered_repo_costs,
        seed=seed_u64,
        bootstrap_replicates=boot_b,
    )
    r_l = compute_p95_latency_ratio(valid_treat_latencies, valid_ctrl_latencies)

    total_clusters = len(cluster_records)
    invalid_ratio = Fraction(len(invalid_clusters), total_clusters)

    return {
        "schema": OUTCOME_SCHEMA,
        "version": VERSION,
        "descriptive_only": True,
        "formal_evaluation": False,
        "treatment_arm": treat_name,
        "control_arm": ctrl_name,
        "total_clusters": total_clusters,
        "valid_clusters": signflip_report["valid_clusters"],
        "invalid_clusters": len(invalid_clusters),
        "invalid_cluster_ratio": rational_payload(invalid_ratio),
        "invalid_cluster_details": invalid_clusters,
        "truncation_counts": {
            treat_name: dict(sorted(truncation_counts[treat_name].items())),
            ctrl_name: dict(sorted(truncation_counts[ctrl_name].items())),
        },
        "signflip": signflip_report,
        "R_c": r_c,
        "R_l": r_l,
        "any_ratio_uncomputable": (r_c["status"] != "ok" or r_l["status"] != "ok"),
    }


def exact_skewed_zero_mean_counterexample(
    *,
    n: int = 80,
    positive_value: Fraction | int | str = Fraction(1, 3),
    negative_value: Fraction | int | str = Fraction(-1, 1),
    p_positive: Fraction | str = Fraction(3, 4),
    alphas: Sequence[Fraction | str] = (Fraction(1, 20), Fraction(1, 40)),
) -> dict[str, Any]:
    """Exact discrete-enumeration Type-I error inflation under skewed zero-mean d_i.

    For i.i.d. equal-weight clusters taking ``positive_value`` with probability
    ``p_positive`` and ``negative_value`` with probability ``1 - p_positive``,
    computes the exact conditional sign-flip p-value for every count k in 0..n
    and sums exact binomial probabilities over all rejecting k.
    """
    n_val = _validate_positive_int(n, field_name="n")
    pos = parse_exact_fraction(positive_value, field_name="positive_value")
    neg = parse_exact_fraction(negative_value, field_name="negative_value")
    p_pos = parse_exact_fraction(p_positive, field_name="p_positive")

    if pos <= 0:
        raise ValueError("positive_value must be strictly positive")
    if neg >= 0:
        raise ValueError("negative_value must be strictly negative")
    if not (Fraction(0, 1) < p_pos < Fraction(1, 1)):
        raise ValueError("p_positive must lie strictly in (0, 1)")
    if not alphas:
        raise ValueError("alphas must be non-empty")

    alpha_fracs = [parse_exact_fraction(a, field_name="alpha") for a in alphas]
    for a in alpha_fracs:
        if not (Fraction(0, 1) < a < Fraction(1, 1)):
            raise ValueError(f"alpha must lie strictly in (0, 1), got {a}")

    p_neg = Fraction(1, 1) - p_pos
    exact_mean = p_pos * pos + p_neg * neg

    # Scale |pos| and |neg| to exact coprime positive integers (u, v).
    neg_mag = -neg
    scale_denom = math.lcm(pos.denominator, neg_mag.denominator)
    u_raw = pos.numerator * (scale_denom // pos.denominator)
    v_raw = neg_mag.numerator * (scale_denom // neg_mag.denominator)
    g = math.gcd(u_raw, v_raw)
    u = u_raw // g
    v = v_raw // g

    # Precompute binomial coefficients C(n, k) and conditional p-values p(k).
    # For k items of +u and m = n - k items of -v:
    #   S_obs = k*u - m*v
    #   S* = (2A - k)*u + (2B - m)*v   where A ~ Bin(k, 1/2), B ~ Bin(m, 1/2)
    #   S* >= S_obs  <=>  u*A + v*B >= u*k.
    total_flips = 1 << n_val
    cond_p: list[Fraction] = []
    binom_prob: list[Fraction] = []

    for k in range(n_val + 1):
        m_neg = n_val - k
        comb_k = [math.comb(k, a) for a in range(k + 1)]
        tail_k = [0] * (k + 2)
        for a in range(k, -1, -1):
            tail_k[a] = tail_k[a + 1] + comb_k[a]

        ge_ways = 0
        for b in range(m_neg + 1):
            rem = u * k - v * b
            if rem <= 0:
                ways_a = 1 << k
            else:
                need_a = (rem + u - 1) // u
                ways_a = tail_k[need_a] if need_a <= k else 0
            ge_ways += math.comb(m_neg, b) * ways_a

        cond_p.append(Fraction(ge_ways, total_flips))
        binom_prob.append(Fraction(math.comb(n_val, k), 1) * (p_pos**k) * (p_neg**m_neg))

    results: list[dict[str, Any]] = []
    for alpha in alpha_fracs:
        rej_prob = Fraction(0, 1)
        rejecting_ks: list[int] = []
        for k in range(n_val + 1):
            if cond_p[k] < alpha:
                rej_prob += binom_prob[k]
                rejecting_ks.append(k)
        pct_float = float(rej_prob * Fraction(100, 1))
        results.append(
            {
                "alpha": rational_payload(alpha),
                "rejection_rate": rational_payload(rej_prob),
                "rejection_rate_percent": pct_float,
                "rejection_rate_percent_4dp": f"{pct_float:.4f}%",
                "min_rejecting_k": rejecting_ks[0] if rejecting_ks else None,
                "min_rejecting_k_pvalue": (
                    rational_payload(cond_p[rejecting_ks[0]]) if rejecting_ks else None
                ),
                "rejecting_k_count": len(rejecting_ks),
            }
        )

    return {
        "schema": COUNTEREXAMPLE_SCHEMA,
        "version": VERSION,
        "descriptive_only": True,
        "formal_evaluation": False,
        "null_hypothesis": SYMMETRY_NULL_HYPOTHESIS,
        "n": n_val,
        "positive_value": rational_payload(pos),
        "negative_value": rational_payload(neg),
        "p_positive": rational_payload(p_pos),
        "p_negative": rational_payload(p_neg),
        "exact_mean": rational_payload(exact_mean),
        "nominal_levels": results,
    }


def verify_golden_file(golden_path: Path) -> tuple[bool, list[str]]:
    """Verify every deterministic vector in a signflip golden JSON file."""
    data = loads_strict_json(golden_path.read_bytes())
    errors: list[str] = []

    if not isinstance(data, Mapping) or data.get("schema") != GOLDEN_SCHEMA:
        return False, [f"unexpected golden schema: {data.get('schema') if isinstance(data, Mapping) else type(data).__name__}"]
    if data.get("version") != VERSION:
        errors.append(f"unexpected golden version: {data.get('version')!r}")

    vectors = data.get("vectors")
    if not isinstance(vectors, list) or not vectors:
        return False, ["golden file contains no vectors"]

    for vec in vectors:
        name = vec.get("name", "<unnamed>")
        actual = signflip_descriptive(
            vec["clusters"],
            seed=vec["seed"],
            mc_replicates=vec.get("mc_replicates", DEFAULT_MC_REPLICATES),
            bootstrap_replicates=vec.get(
                "bootstrap_replicates", DEFAULT_BOOTSTRAP_REPLICATES
            ),
        )
        expected = vec["expected"]
        if actual["T"]["exact"] != expected["T_exact"]:
            errors.append(f"{name}: T mismatch {actual['T']['exact']} != {expected['T_exact']}")
        if actual["p"]["exact"] != expected["p_exact"]:
            errors.append(f"{name}: p mismatch {actual['p']['exact']} != {expected['p_exact']}")
        if actual["m"] != expected["m"]:
            errors.append(f"{name}: m mismatch {actual['m']} != {expected['m']}")
        if actual["calculation_method"] != expected["calculation_method"]:
            errors.append(
                f"{name}: method mismatch {actual['calculation_method']} != {expected['calculation_method']}"
            )
        if actual["ge_count"] != expected["ge_count"]:
            errors.append(f"{name}: ge_count mismatch {actual['ge_count']} != {expected['ge_count']}")
        if actual["flips_evaluated"] != expected["flips_evaluated"]:
            errors.append(
                f"{name}: flips_evaluated mismatch {actual['flips_evaluated']} != {expected['flips_evaluated']}"
            )
        if actual["active_repos"] != expected["active_repos"]:
            errors.append(
                f"{name}: active_repos mismatch {actual['active_repos']} != {expected['active_repos']}"
            )
        if actual["valid_clusters"] != expected["valid_clusters"]:
            errors.append(
                f"{name}: valid_clusters mismatch {actual['valid_clusters']} != {expected['valid_clusters']}"
            )
        if actual["bootstrap_ci_95"]["lower"]["exact"] != expected["bootstrap_ci_95_lower_exact"]:
            errors.append(
                f"{name}: bootstrap lower mismatch "
                f"{actual['bootstrap_ci_95']['lower']['exact']} != {expected['bootstrap_ci_95_lower_exact']}"
            )
        if actual["bootstrap_ci_95"]["upper"]["exact"] != expected["bootstrap_ci_95_upper_exact"]:
            errors.append(
                f"{name}: bootstrap upper mismatch "
                f"{actual['bootstrap_ci_95']['upper']['exact']} != {expected['bootstrap_ci_95_upper_exact']}"
            )

    counterexample_spec = data.get("skewed_zero_mean_counterexample")
    if not isinstance(counterexample_spec, Mapping):
        errors.append("missing skewed_zero_mean_counterexample section")
    else:
        ce_actual = exact_skewed_zero_mean_counterexample(
            n=counterexample_spec["n"],
            positive_value=counterexample_spec["positive_value"],
            negative_value=counterexample_spec["negative_value"],
            p_positive=counterexample_spec["p_positive"],
            alphas=counterexample_spec["alphas"],
        )
        ce_expected = counterexample_spec["expected"]
        if ce_actual["exact_mean"]["exact"] != ce_expected["exact_mean"]:
            errors.append(
                f"counterexample mean mismatch: {ce_actual['exact_mean']['exact']} != {ce_expected['exact_mean']}"
            )
        actual_levels = ce_actual["nominal_levels"]
        expected_levels = ce_expected["nominal_levels"]
        if len(actual_levels) != len(expected_levels):
            errors.append(
                f"counterexample level count mismatch: {len(actual_levels)} != {len(expected_levels)}"
            )
        for idx, (act_lvl, exp_lvl) in enumerate(zip(actual_levels, expected_levels)):
            if act_lvl["alpha"]["exact"] != exp_lvl["alpha_exact"]:
                errors.append(f"counterexample[{idx}] alpha mismatch")
            if act_lvl["rejection_rate"]["exact"] != exp_lvl["rejection_rate_exact"]:
                errors.append(f"counterexample[{idx}] exact rejection_rate mismatch")
            if act_lvl["rejection_rate_percent_4dp"] != exp_lvl["rejection_rate_percent_4dp"]:
                errors.append(
                    f"counterexample[{idx}] pct mismatch: "
                    f"{act_lvl['rejection_rate_percent_4dp']} != {exp_lvl['rejection_rate_percent_4dp']}"
                )
            if act_lvl["min_rejecting_k"] != exp_lvl["min_rejecting_k"]:
                errors.append(
                    f"counterexample[{idx}] min_rejecting_k mismatch: "
                    f"{act_lvl['min_rejecting_k']} != {exp_lvl['min_rejecting_k']}"
                )

    outcome_cases = data.get("outcome_vectors", [])
    for case in outcome_cases:
        name = case.get("name", "<unnamed_outcome>")
        actual = recompute_from_outcomes(
            case["outcomes"],
            treatment_arm=case["treatment_arm"],
            control_arm=case["control_arm"],
            seed=case["seed"],
            mc_replicates=case.get("mc_replicates", DEFAULT_MC_REPLICATES),
            bootstrap_replicates=case.get(
                "bootstrap_replicates", DEFAULT_BOOTSTRAP_REPLICATES
            ),
        )
        exp = case["expected"]
        if actual["signflip"]["T"]["exact"] != exp["T_exact"]:
            errors.append(f"{name}: outcome T mismatch")
        if actual["signflip"]["p"]["exact"] != exp["p_exact"]:
            errors.append(f"{name}: outcome p mismatch")
        if actual["R_c"]["status"] != exp["R_c_status"]:
            errors.append(f"{name}: outcome R_c status mismatch")
        if exp["R_c_ratio_exact"] is None:
            if actual["R_c"]["ratio"] is not None:
                errors.append(f"{name}: expected uncomputable R_c")
        elif actual["R_c"]["ratio"]["exact"] != exp["R_c_ratio_exact"]:
            errors.append(f"{name}: outcome R_c ratio mismatch")
        if actual["R_l"]["status"] != exp["R_l_status"]:
            errors.append(f"{name}: outcome R_l status mismatch")
        if exp["R_l_ratio_exact"] is None:
            if actual["R_l"]["ratio"] is not None:
                errors.append(f"{name}: expected uncomputable R_l")
        elif actual["R_l"]["ratio"]["exact"] != exp["R_l_ratio_exact"]:
            errors.append(f"{name}: outcome R_l ratio mismatch")

    return (len(errors) == 0), errors


def _read_input_json(input_arg: str) -> Any:
    if input_arg == "-":
        return loads_strict_json(sys.stdin.read())
    return loads_strict_json(Path(input_arg).read_bytes())


def _emit_json(payload: Mapping[str, Any], *, pretty: bool) -> None:
    if pretty:
        print(json.dumps(payload, indent=2, sort_keys=True))
    else:
        print(json.dumps(payload, sort_keys=True, separators=(",", ":")))


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=(
            "Exact equal-repo-weighted cluster sign-flip descriptive statistics "
            f"({VERSION})."
        )
    )
    sub = parser.add_subparsers(dest="command")

    p_clusters = sub.add_parser(
        "clusters",
        help="Compute sign-flip T, p, bootstrap 95% CI, strata, histogram, and skewness from cluster JSON.",
    )
    p_clusters.add_argument("--input", required=True, help="JSON file path or '-' for stdin.")
    p_clusters.add_argument("--seed", default=None, help="Optional uint64 seed override.")
    p_clusters.add_argument("--pretty", action="store_true", help="Pretty-print JSON output.")

    p_outcomes = sub.add_parser(
        "outcomes",
        help="Recompute T, p, R_c, and R_l from a per-arm-run outcome table JSON.",
    )
    p_outcomes.add_argument("--input", required=True, help="JSON file path or '-' for stdin.")
    p_outcomes.add_argument("--treatment", required=True, help="Treatment arm name.")
    p_outcomes.add_argument("--control", required=True, help="Control arm name.")
    p_outcomes.add_argument("--seed", default=None, help="Optional uint64 seed override.")
    p_outcomes.add_argument("--pretty", action="store_true", help="Pretty-print JSON output.")

    p_ce = sub.add_parser(
        "counterexample",
        help="Compute exact discrete-enumeration skewed zero-mean boundary counterexample.",
    )
    p_ce.add_argument("--n", type=int, default=80)
    p_ce.add_argument("--pretty", action="store_true")

    p_golden = sub.add_parser(
        "verify-golden",
        help="Verify golden vectors JSON against exact signflip_descriptive computations.",
    )
    p_golden.add_argument(
        "--golden",
        type=Path,
        default=Path(__file__).resolve().parents[1]
        / "tests/statistics/golden/signflip_descriptive_v1.json",
    )

    # Top-level shorthand: allow ``--input <file>`` without specifying subcommand.
    parser.add_argument("--input", default=None, help="Cluster JSON path or '-' (shorthand for 'clusters').")
    parser.add_argument("--seed", default=None, help="Optional uint64 seed override.")
    parser.add_argument("--pretty", action="store_true", help="Pretty-print JSON output.")
    return parser


def main(argv: Sequence[str] | None = None) -> int:
    parser = _build_parser()
    args = parser.parse_args(argv)
    try:
        cmd = args.command
        if cmd is None:
            if args.input is None:
                parser.error("specify a subcommand (clusters/outcomes/counterexample/verify-golden) or --input")
            cmd = "clusters"

        if cmd == "clusters":
            payload = _read_input_json(args.input)
            if not isinstance(payload, Mapping) or "clusters" not in payload:
                raise ValueError("clusters input JSON must be an object containing 'clusters'")
            seed_val = args.seed if args.seed is not None else payload.get("seed")
            if seed_val is None:
                raise ValueError("seed must be provided in input JSON or via --seed")
            report = signflip_descriptive(
                payload["clusters"],
                seed=seed_val,
                mc_replicates=payload.get("mc_replicates", DEFAULT_MC_REPLICATES),
                bootstrap_replicates=payload.get(
                    "bootstrap_replicates", DEFAULT_BOOTSTRAP_REPLICATES
                ),
            )
            _emit_json(report, pretty=args.pretty)
            return 0

        if cmd == "outcomes":
            payload = _read_input_json(args.input)
            if isinstance(payload, list):
                rows = payload
                seed_val = args.seed
                mc_b = DEFAULT_MC_REPLICATES
                boot_b = DEFAULT_BOOTSTRAP_REPLICATES
            elif isinstance(payload, Mapping) and "outcomes" in payload:
                rows = payload["outcomes"]
                seed_val = args.seed if args.seed is not None else payload.get("seed")
                mc_b = payload.get("mc_replicates", DEFAULT_MC_REPLICATES)
                boot_b = payload.get("bootstrap_replicates", DEFAULT_BOOTSTRAP_REPLICATES)
            else:
                raise ValueError("outcomes input JSON must be a list or an object containing 'outcomes'")
            if seed_val is None:
                raise ValueError("seed must be provided in input JSON or via --seed")
            report = recompute_from_outcomes(
                rows,
                treatment_arm=args.treatment,
                control_arm=args.control,
                seed=seed_val,
                mc_replicates=mc_b,
                bootstrap_replicates=boot_b,
            )
            _emit_json(report, pretty=args.pretty)
            return 0

        if cmd == "counterexample":
            report = exact_skewed_zero_mean_counterexample(n=args.n)
            _emit_json(report, pretty=args.pretty)
            return 0

        if cmd == "verify-golden":
            ok, errors = verify_golden_file(args.golden)
            if not ok:
                for err in errors:
                    print(f"GOLDEN_FAIL: {err}", file=sys.stderr)
                return 1
            print(f"GOLDEN_OK: {args.golden}")
            return 0

        raise ValueError(f"unsupported command: {cmd!r}")
    except (OSError, ValueError, TypeError, KeyError, json.JSONDecodeError) as exc:
        print(f"SIGNFLIP_ERROR: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
