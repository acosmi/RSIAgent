#!/usr/bin/env python3
"""Strict validator for rsia.budget_authorization.v1 files and collections.

Validates single budget authorization documents, multi-file series conservation
rules, canonical repository paths, optional canary price-snapshot arithmetic,
and optional signed Git commit timestamp bindings using only the Python
standard library.
"""
from __future__ import annotations

import argparse
from dataclasses import dataclass
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import stat
import subprocess
import sys
from types import MappingProxyType
from typing import Any, Mapping, Sequence

try:
    import signer_registry
except ImportError:  # pragma: no cover - when imported as scripts.validate_budget_authorization
    from scripts import signer_registry

SCHEMA_VERSION = "rsia.budget_authorization.v1"
RESULT_SCHEMA_VERSION = "rsia.budget_authorization_validation.v1"

TOP_LEVEL_KEYS = frozenset(
    {
        "schema",
        "budget_line",
        "registration_id",
        "attempt",
        "limit_usd_micros",
        "parts",
        "exec_profile_sha256",
        "price_snapshot_sha256",
        "billing_scope",
        "authorized_at_utc",
        "approval_presence",
    }
)
PART_KEYS = frozenset({"part", "limit_usd_micros"})
APPROVAL_PRESENCE_VALUES = frozenset({"enforced", "unenforced"})

MAX_GATE0_ATTEMPTS = 3
NON_MONETARY_BUDGET_LINES = frozenset({"B-11"})

CANARY_TOTAL_CALLS = 240
CANARY_INPUT_TOKENS_PER_CALL = 4_000
CANARY_OUTPUT_TOKENS_PER_CALL = 2_000
MICROS_PER_MTOK_DIVISOR = 1_000_000

SHA256_RE = re.compile(r"\A[0-9a-f]{64}\Z")
COMMIT_SHA_RE = re.compile(r"\A[0-9a-f]{40}\Z")
ISO_UTC_RE = re.compile(
    r"\A[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z\Z"
)
# Exact parity with evo_core::identifier() (ASCII alphanumeric and -_.:, 1..=128 bytes).
BILLING_SCOPE_RE = re.compile(r"\A[A-Za-z0-9_.:\-]{1,128}\Z")
# Safe single filesystem & Git tag segment, subset of evo_core::identifier().
REGISTRATION_ID_RE = re.compile(r"\A[A-Za-z0-9][A-Za-z0-9._-]{0,127}\Z")


@dataclass(frozen=True)
class BudgetLineRule:
    line: str
    cap_usd_micros: int
    parted: bool
    required_parts: frozenset[str]
    part_caps: Mapping[str, int]
    requires_registration_id: bool
    attempt_mode: str  # "one", "retry", or "null"
    requires_x_plane_hashes: bool
    requires_billing_scope: bool
    canonical_filename: str | None


def _rule(
    line: str,
    cap_usd_micros: int,
    *,
    parted: bool,
    required_parts: Sequence[str] = (),
    part_caps: Mapping[str, int] | None = None,
    requires_registration_id: bool,
    attempt_mode: str,
    requires_x_plane_hashes: bool,
    requires_billing_scope: bool,
    canonical_filename: str | None,
) -> BudgetLineRule:
    return BudgetLineRule(
        line=line,
        cap_usd_micros=cap_usd_micros,
        parted=parted,
        required_parts=frozenset(required_parts),
        part_caps=MappingProxyType(dict(part_caps or {})),
        requires_registration_id=requires_registration_id,
        attempt_mode=attempt_mode,
        requires_x_plane_hashes=requires_x_plane_hashes,
        requires_billing_scope=requires_billing_scope,
        canonical_filename=canonical_filename,
    )


BUDGET_LINE_RULES: Mapping[str, BudgetLineRule] = MappingProxyType(
    {
        "B-01": _rule(
            "B-01",
            720_000_000,
            parted=True,
            required_parts=("smoke", "pilot", "canary", "main"),
            part_caps={"smoke": 15_000_000, "pilot": 120_000_000},
            requires_registration_id=True,
            attempt_mode="one",
            requires_x_plane_hashes=True,
            requires_billing_scope=False,
            canonical_filename=None,
        ),
        "B-02": _rule(
            "B-02",
            150_000_000,
            parted=True,
            required_parts=("a0b", "m2"),
            part_caps={"a0b": 100_000_000, "m2": 50_000_000},
            requires_registration_id=False,
            attempt_mode="null",
            requires_x_plane_hashes=True,
            requires_billing_scope=False,
            canonical_filename="budget-auth-a0b-claude-code.json",
        ),
        "B-03": _rule(
            "B-03",
            100_000_000,
            parted=False,
            requires_registration_id=False,
            attempt_mode="null",
            requires_x_plane_hashes=True,
            requires_billing_scope=False,
            canonical_filename="budget-auth-a0b-codex.json",
        ),
        "B-04": _rule(
            "B-04",
            100_000_000,
            parted=False,
            requires_registration_id=False,
            attempt_mode="null",
            requires_x_plane_hashes=True,
            requires_billing_scope=False,
            canonical_filename="budget-auth-a0b-antigravity.json",
        ),
        "B-05": _rule(
            "B-05",
            120_000_000,
            parted=False,
            requires_registration_id=False,
            attempt_mode="null",
            requires_x_plane_hashes=True,
            requires_billing_scope=False,
            canonical_filename="budget-auth-a1-gold.json",
        ),
        "B-06": _rule(
            "B-06",
            200_000_000,
            parted=False,
            requires_registration_id=True,
            attempt_mode="null",
            requires_x_plane_hashes=True,
            requires_billing_scope=False,
            canonical_filename="budget-auth-a2-l1.json",
        ),
        "B-07": _rule(
            "B-07",
            1_080_000_000,
            parted=True,
            required_parts=("canary", "arms"),
            requires_registration_id=True,
            attempt_mode="null",
            requires_x_plane_hashes=True,
            requires_billing_scope=False,
            canonical_filename="budget-auth-a2-l2.json",
        ),
        "B-08": _rule(
            "B-08",
            200_000_000,
            parted=False,
            requires_registration_id=True,
            attempt_mode="null",
            requires_x_plane_hashes=True,
            requires_billing_scope=False,
            canonical_filename="budget-auth-a3-l1.json",
        ),
        "B-09": _rule(
            "B-09",
            1_080_000_000,
            parted=True,
            required_parts=("canary", "arms"),
            requires_registration_id=True,
            attempt_mode="null",
            requires_x_plane_hashes=True,
            requires_billing_scope=False,
            canonical_filename="budget-auth-a3-l2.json",
        ),
        "B-10": _rule(
            "B-10",
            300_000_000,
            parted=False,
            requires_registration_id=False,
            attempt_mode="null",
            requires_x_plane_hashes=False,
            requires_billing_scope=True,
            canonical_filename="budget-auth-a3-engine.json",
        ),
        "B-12": _rule(
            "B-12",
            720_000_000,
            parted=True,
            required_parts=("smoke", "pilot", "canary", "main"),
            part_caps={"smoke": 15_000_000, "pilot": 120_000_000},
            requires_registration_id=True,
            attempt_mode="retry",
            requires_x_plane_hashes=True,
            requires_billing_scope=False,
            canonical_filename=None,
        ),
        "B-13": _rule(
            "B-13",
            50_000_000,
            parted=False,
            requires_registration_id=False,
            attempt_mode="null",
            requires_x_plane_hashes=False,
            requires_billing_scope=True,
            canonical_filename="budget-auth-a3-first-promotion.json",
        ),
    }
)

BUDGET_LINE_CAPS: Mapping[str, int] = MappingProxyType(
    {line: rule.cap_usd_micros for line, rule in BUDGET_LINE_RULES.items()}
)
PARTED_BUDGET_LINES = frozenset(
    line for line, rule in BUDGET_LINE_RULES.items() if rule.parted
)
NON_PARTED_BUDGET_LINES = frozenset(
    line for line, rule in BUDGET_LINE_RULES.items() if not rule.parted
)
GATE0_BUDGET_LINES = frozenset({"B-01", "B-12"})


def _error(
    code: str,
    message: str,
    *,
    field: str | None = None,
    source: str | None = None,
) -> dict[str, Any]:
    return {
        "code": code,
        "field": field,
        "message": message,
        "source": source,
    }


def is_exact_int(value: Any) -> bool:
    return type(value) is int


def is_valid_sha256(value: Any) -> bool:
    return type(value) is str and SHA256_RE.fullmatch(value) is not None


def is_valid_registration_id(value: Any) -> bool:
    if type(value) is not str:
        return False
    if REGISTRATION_ID_RE.fullmatch(value) is None:
        return False
    if ".." in value or value.endswith(".") or value.endswith(".lock"):
        return False
    return True


def is_valid_billing_scope(value: Any) -> bool:
    if type(value) is not str:
        return False
    if BILLING_SCOPE_RE.fullmatch(value) is None:
        return False
    if value.startswith("smoke:"):
        return False
    return True


def parse_iso_utc(value: Any) -> datetime | None:
    if type(value) is not str or ISO_UTC_RE.fullmatch(value) is None:
        return None
    try:
        parsed = datetime.strptime(value, "%Y-%m-%dT%H:%M:%SZ").replace(
            tzinfo=timezone.utc
        )
    except ValueError:
        return None
    if parsed.strftime("%Y-%m-%dT%H:%M:%SZ") != value:
        return None
    return parsed


def _reject_duplicate_keys(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    obj: dict[str, Any] = {}
    for key, value in pairs:
        if key in obj:
            raise ValueError(f"duplicate JSON key: {key!r}")
        obj[key] = value
    return obj


def _reject_json_constant(token: str) -> Any:
    raise ValueError(f"non-standard JSON constant not allowed: {token!r}")


def parse_strict_json(raw: bytes | str) -> Any:
    if isinstance(raw, bytes):
        text = raw.decode("utf-8")
    elif isinstance(raw, str):
        text = raw
    else:
        raise TypeError("expected bytes or str for JSON input")
    return json.loads(
        text,
        object_pairs_hook=_reject_duplicate_keys,
        parse_constant=_reject_json_constant,
    )


def compute_canary_limit_usd_micros(
    input_micros_per_mtok: int,
    output_micros_per_mtok: int,
) -> int:
    """Compute ceil(240 * (4000 * p_in + 2000 * p_out) / 10^6) in exact integers."""
    if not is_exact_int(input_micros_per_mtok) or input_micros_per_mtok <= 0:
        raise ValueError("input_micros_per_mtok must be a positive integer")
    if not is_exact_int(output_micros_per_mtok) or output_micros_per_mtok <= 0:
        raise ValueError("output_micros_per_mtok must be a positive integer")
    numerator = CANARY_TOTAL_CALLS * (
        CANARY_INPUT_TOKENS_PER_CALL * input_micros_per_mtok
        + CANARY_OUTPUT_TOKENS_PER_CALL * output_micros_per_mtok
    )
    return (numerator + MICROS_PER_MTOK_DIVISOR - 1) // MICROS_PER_MTOK_DIVISOR


def load_price_snapshot_canary_spec(path: Path | str) -> tuple[int, str | None]:
    """Load a price snapshot JSON (or registration JSON containing cost_metric.price_snapshot).

    Returns (expected_canary_usd_micros, optional_price_snapshot_sha256).
    """
    raw = _read_regular_file(Path(path))
    data = parse_strict_json(raw)
    if not isinstance(data, dict):
        raise ValueError("price snapshot JSON must be an object")
    snapshot: Any = data
    if (
        "input_micros_per_mtok" not in data
        and "cost_metric" in data
        and isinstance(data["cost_metric"], dict)
        and isinstance(data["cost_metric"].get("price_snapshot"), dict)
    ):
        snapshot = data["cost_metric"]["price_snapshot"]
    if not isinstance(snapshot, dict):
        raise ValueError("price snapshot entry must be an object")
    if "input_micros_per_mtok" not in snapshot or "output_micros_per_mtok" not in snapshot:
        raise ValueError(
            "price snapshot must include input_micros_per_mtok and output_micros_per_mtok"
        )
    expected_canary = compute_canary_limit_usd_micros(
        snapshot["input_micros_per_mtok"],
        snapshot["output_micros_per_mtok"],
    )
    snapshot_sha: str | None = None
    if "sha256" in snapshot:
        if not is_valid_sha256(snapshot["sha256"]):
            raise ValueError("price snapshot sha256 must be 64 lowercase hex characters")
        snapshot_sha = snapshot["sha256"]
    return expected_canary, snapshot_sha


def canonical_relative_path(
    budget_line: str,
    registration_id: str | None = None,
) -> str:
    rule = BUDGET_LINE_RULES.get(budget_line)
    if rule is None:
        raise ValueError(f"unsupported or non-monetary budget_line: {budget_line!r}")
    if rule.canonical_filename is not None:
        return f"eval/budget/{rule.canonical_filename}"
    if not is_valid_registration_id(registration_id):
        raise ValueError(
            f"valid registration_id is required to build canonical path for {budget_line}"
        )
    return f"eval/gate0/{registration_id}/budget-auth-gate0-{registration_id}.json"


def _validate_max_attempts_m(max_attempts_m: int) -> None:
    if not is_exact_int(max_attempts_m) or not (1 <= max_attempts_m <= MAX_GATE0_ATTEMPTS):
        raise ValueError(
            f"max_attempts_m must be an integer between 1 and {MAX_GATE0_ATTEMPTS}"
        )


def validate_authorization_document(
    doc: Any,
    *,
    source: str | None = None,
    max_attempts_m: int = MAX_GATE0_ATTEMPTS,
    expected_canary_micros: int | None = None,
    expected_price_snapshot_sha256: str | None = None,
) -> list[dict[str, Any]]:
    """Validate a single parsed rsia.budget_authorization.v1 document."""
    _validate_max_attempts_m(max_attempts_m)
    if expected_canary_micros is not None and (
        not is_exact_int(expected_canary_micros) or expected_canary_micros <= 0
    ):
        raise ValueError("expected_canary_micros must be a positive integer")
    if expected_price_snapshot_sha256 is not None and not is_valid_sha256(
        expected_price_snapshot_sha256
    ):
        raise ValueError("expected_price_snapshot_sha256 must be 64 lowercase hex characters")

    errors: list[dict[str, Any]] = []
    if not isinstance(doc, dict):
        errors.append(
            _error(
                "top_level_not_object",
                "authorization document must be a JSON object",
                source=source,
            )
        )
        return errors

    actual_keys = set(doc.keys())
    missing = sorted(TOP_LEVEL_KEYS - actual_keys)
    unknown = sorted(actual_keys - TOP_LEVEL_KEYS)
    if missing:
        errors.append(
            _error(
                "missing_keys",
                f"missing required top-level keys: {', '.join(missing)}",
                source=source,
            )
        )
    if unknown:
        errors.append(
            _error(
                "unknown_keys",
                f"unknown top-level keys not permitted: {', '.join(unknown)}",
                source=source,
            )
        )

    if "schema" in doc and doc["schema"] != SCHEMA_VERSION:
        errors.append(
            _error(
                "invalid_schema",
                f"schema must equal {SCHEMA_VERSION!r}",
                field="schema",
                source=source,
            )
        )

    if "authorized_at_utc" in doc and parse_iso_utc(doc["authorized_at_utc"]) is None:
        errors.append(
            _error(
                "invalid_authorized_at_utc",
                "authorized_at_utc must be a valid UTC timestamp in YYYY-MM-DDTHH:MM:SSZ format",
                field="authorized_at_utc",
                source=source,
            )
        )

    if "approval_presence" in doc and (
        type(doc["approval_presence"]) is not str
        or doc["approval_presence"] not in APPROVAL_PRESENCE_VALUES
    ):
        errors.append(
            _error(
                "invalid_approval_presence",
                "approval_presence must be 'enforced' or 'unenforced'",
                field="approval_presence",
                source=source,
            )
        )

    if "budget_line" not in doc:
        return errors

    budget_line = doc["budget_line"]
    if type(budget_line) is not str:
        errors.append(
            _error(
                "unknown_budget_line",
                "budget_line must be a string naming one of the 12 monetary budget lines",
                field="budget_line",
                source=source,
            )
        )
        return errors
    if budget_line in NON_MONETARY_BUDGET_LINES:
        errors.append(
            _error(
                "non_monetary_budget_line",
                f"budget_line {budget_line!r} is non-monetary (labor hours) and forbids authorization files",
                field="budget_line",
                source=source,
            )
        )
        return errors
    rule = BUDGET_LINE_RULES.get(budget_line)
    if rule is None:
        errors.append(
            _error(
                "unknown_budget_line",
                f"unknown budget_line {budget_line!r}",
                field="budget_line",
                source=source,
            )
        )
        return errors

    limit_value: int | None = None
    if "limit_usd_micros" in doc:
        raw_limit = doc["limit_usd_micros"]
        if not is_exact_int(raw_limit):
            errors.append(
                _error(
                    "invalid_limit_type",
                    "limit_usd_micros must be an exact integer (booleans and floats rejected)",
                    field="limit_usd_micros",
                    source=source,
                )
            )
        elif raw_limit <= 0:
            errors.append(
                _error(
                    "limit_non_positive",
                    "limit_usd_micros must be >= 1",
                    field="limit_usd_micros",
                    source=source,
                )
            )
        elif raw_limit > rule.cap_usd_micros:
            errors.append(
                _error(
                    "limit_exceeds_line_cap",
                    f"limit_usd_micros ({raw_limit}) exceeds cap ({rule.cap_usd_micros}) for {rule.line}",
                    field="limit_usd_micros",
                    source=source,
                )
            )
        else:
            limit_value = raw_limit

    if "registration_id" in doc:
        reg_id = doc["registration_id"]
        if rule.requires_registration_id:
            if not is_valid_registration_id(reg_id):
                errors.append(
                    _error(
                        "invalid_registration_id",
                        f"{rule.line} requires a path-safe registration_id matching [A-Za-z0-9][A-Za-z0-9._-]{{0,127}} without '..' or trailing '.'/'.lock'",
                        field="registration_id",
                        source=source,
                    )
                )
        else:
            if reg_id is not None:
                errors.append(
                    _error(
                        "invalid_registration_id",
                        f"{rule.line} requires registration_id to be null",
                        field="registration_id",
                        source=source,
                    )
                )

    if "attempt" in doc:
        attempt = doc["attempt"]
        if rule.attempt_mode == "one":
            if not is_exact_int(attempt) or attempt != 1:
                errors.append(
                    _error(
                        "invalid_attempt",
                        f"{rule.line} requires attempt to be exact integer 1",
                        field="attempt",
                        source=source,
                    )
                )
        elif rule.attempt_mode == "retry":
            if not is_exact_int(attempt) or not (2 <= attempt <= max_attempts_m):
                errors.append(
                    _error(
                        "invalid_attempt",
                        f"{rule.line} requires attempt to be an exact integer in 2..={max_attempts_m}",
                        field="attempt",
                        source=source,
                    )
                )
        else:
            if attempt is not None:
                errors.append(
                    _error(
                        "invalid_attempt",
                        f"{rule.line} requires attempt to be null",
                        field="attempt",
                        source=source,
                    )
                )

    for hash_field, err_code in (
        ("exec_profile_sha256", "invalid_exec_profile_sha256"),
        ("price_snapshot_sha256", "invalid_price_snapshot_sha256"),
    ):
        if hash_field not in doc:
            continue
        val = doc[hash_field]
        if rule.requires_x_plane_hashes:
            if not is_valid_sha256(val):
                errors.append(
                    _error(
                        err_code,
                        f"{rule.line} requires {hash_field} to be a 64-character lowercase hex SHA-256",
                        field=hash_field,
                        source=source,
                    )
                )
        else:
            if val is not None:
                errors.append(
                    _error(
                        err_code,
                        f"{rule.line} requires {hash_field} to be null",
                        field=hash_field,
                        source=source,
                    )
                )

    if (
        expected_price_snapshot_sha256 is not None
        and rule.requires_x_plane_hashes
        and is_valid_sha256(doc.get("price_snapshot_sha256"))
        and doc["price_snapshot_sha256"] != expected_price_snapshot_sha256
    ):
        errors.append(
            _error(
                "price_snapshot_sha256_mismatch",
                f"price_snapshot_sha256 does not match expected snapshot digest {expected_price_snapshot_sha256}",
                field="price_snapshot_sha256",
                source=source,
            )
        )

    if "billing_scope" in doc:
        scope = doc["billing_scope"]
        if rule.requires_billing_scope:
            if not is_valid_billing_scope(scope):
                errors.append(
                    _error(
                        "invalid_billing_scope",
                        f"{rule.line} requires billing_scope to match [A-Za-z0-9_.:-]{{1,128}} and must not start with 'smoke:'",
                        field="billing_scope",
                        source=source,
                    )
                )
        else:
            if scope is not None:
                errors.append(
                    _error(
                        "invalid_billing_scope",
                        f"{rule.line} requires billing_scope to be null",
                        field="billing_scope",
                        source=source,
                    )
                )

    if "parts" in doc:
        _validate_parts(
            doc["parts"],
            rule=rule,
            limit_value=limit_value,
            expected_canary_micros=expected_canary_micros,
            errors=errors,
            source=source,
        )

    return errors


def _validate_parts(
    parts: Any,
    *,
    rule: BudgetLineRule,
    limit_value: int | None,
    expected_canary_micros: int | None,
    errors: list[dict[str, Any]],
    source: str | None,
) -> None:
    if not isinstance(parts, list):
        errors.append(
            _error(
                "invalid_parts_type",
                "parts must be a JSON array",
                field="parts",
                source=source,
            )
        )
        return

    if not rule.parted:
        if len(parts) != 0:
            errors.append(
                _error(
                    "non_parted_line_has_parts",
                    f"non-parted budget line {rule.line} requires parts == []",
                    field="parts",
                    source=source,
                )
            )
        return

    if len(parts) < 2:
        errors.append(
            _error(
                "parted_line_too_few_parts",
                f"parted budget line {rule.line} requires at least 2 parts (expected {sorted(rule.required_parts)})",
                field="parts",
                source=source,
            )
        )

    seen_parts: dict[str, int] = {}
    all_part_limits_valid = True
    parts_total = 0

    for idx, entry in enumerate(parts):
        entry_field = f"parts[{idx}]"
        if not isinstance(entry, dict):
            all_part_limits_valid = False
            errors.append(
                _error(
                    "invalid_part_entry",
                    f"{entry_field} must be a JSON object",
                    field=entry_field,
                    source=source,
                )
            )
            continue

        entry_keys = set(entry.keys())
        missing_p = sorted(PART_KEYS - entry_keys)
        unknown_p = sorted(entry_keys - PART_KEYS)
        if missing_p or unknown_p:
            all_part_limits_valid = False
            detail_parts = []
            if missing_p:
                detail_parts.append(f"missing {', '.join(missing_p)}")
            if unknown_p:
                detail_parts.append(f"unknown {', '.join(unknown_p)}")
            errors.append(
                _error(
                    "invalid_part_entry",
                    f"{entry_field} must have exact keys {{'part', 'limit_usd_micros'}} ({'; '.join(detail_parts)})",
                    field=entry_field,
                    source=source,
                )
            )

        part_name = entry.get("part")
        valid_name = False
        if "part" in entry:
            if type(part_name) is not str or not part_name:
                errors.append(
                    _error(
                        "invalid_part_name",
                        f"{entry_field}.part must be a non-empty string",
                        field=f"{entry_field}.part",
                        source=source,
                    )
                )
            elif part_name not in rule.required_parts:
                errors.append(
                    _error(
                        "unexpected_part",
                        f"unexpected part {part_name!r} for {rule.line}; expected one of {sorted(rule.required_parts)}",
                        field=f"{entry_field}.part",
                        source=source,
                    )
                )
            elif part_name in seen_parts:
                errors.append(
                    _error(
                        "duplicate_part",
                        f"duplicate part {part_name!r} in {rule.line}",
                        field=f"{entry_field}.part",
                        source=source,
                    )
                )
            else:
                valid_name = True

        part_limit = entry.get("limit_usd_micros")
        valid_limit = False
        if "limit_usd_micros" in entry:
            if not is_exact_int(part_limit):
                all_part_limits_valid = False
                errors.append(
                    _error(
                        "invalid_part_limit_type",
                        f"{entry_field}.limit_usd_micros must be an exact integer",
                        field=f"{entry_field}.limit_usd_micros",
                        source=source,
                    )
                )
            elif part_limit <= 0:
                all_part_limits_valid = False
                errors.append(
                    _error(
                        "part_limit_non_positive",
                        f"{entry_field}.limit_usd_micros must be >= 1",
                        field=f"{entry_field}.limit_usd_micros",
                        source=source,
                    )
                )
            else:
                valid_limit = True
                parts_total += part_limit
                if valid_name and part_name in rule.part_caps:
                    part_cap = rule.part_caps[part_name]
                    if part_limit > part_cap:
                        errors.append(
                            _error(
                                "part_limit_exceeds_cap",
                                f"part {part_name!r} limit_usd_micros ({part_limit}) exceeds cap ({part_cap}) for {rule.line}",
                                field=f"{entry_field}.limit_usd_micros",
                                source=source,
                            )
                        )
        else:
            all_part_limits_valid = False

        if valid_name:
            seen_parts[part_name] = part_limit if valid_limit else -1

    missing_parts = sorted(rule.required_parts - set(seen_parts.keys()))
    if missing_parts:
        errors.append(
            _error(
                "missing_parts",
                f"missing required parts for {rule.line}: {', '.join(missing_parts)}",
                field="parts",
                source=source,
            )
        )

    if len(parts) >= 2 and all_part_limits_valid and limit_value is not None:
        if parts_total != limit_value:
            errors.append(
                _error(
                    "parts_sum_mismatch",
                    f"sum of parts.limit_usd_micros ({parts_total}) does not equal limit_usd_micros ({limit_value})",
                    field="parts",
                    source=source,
                )
            )

    if (
        expected_canary_micros is not None
        and "canary" in rule.required_parts
        and "canary" in seen_parts
        and seen_parts["canary"] > 0
        and seen_parts["canary"] != expected_canary_micros
    ):
        errors.append(
            _error(
                "canary_part_mismatch",
                f"canary part limit_usd_micros ({seen_parts['canary']}) does not equal expected canary bound ({expected_canary_micros})",
                field="parts",
                source=source,
            )
        )


def validate_collection_conservation(
    entries: Sequence[tuple[str, Any]],
    *,
    max_attempts_m: int = MAX_GATE0_ATTEMPTS,
) -> list[dict[str, Any]]:
    """Validate cross-file conservation invariants over a sequence of (source, doc) pairs."""
    _validate_max_attempts_m(max_attempts_m)
    errors: list[dict[str, Any]] = []

    by_line: dict[str, list[str]] = {}
    by_registration_id: dict[str, list[str]] = {}
    by_billing_scope: dict[str, list[str]] = {}
    gate0_by_attempt: dict[int, list[str]] = {}

    for source, doc in entries:
        if not isinstance(doc, dict):
            continue
        budget_line = doc.get("budget_line")
        if type(budget_line) is str and budget_line in BUDGET_LINE_RULES:
            by_line.setdefault(budget_line, []).append(source)

        reg_id = doc.get("registration_id")
        if type(reg_id) is str and reg_id:
            by_registration_id.setdefault(reg_id, []).append(source)

        scope = doc.get("billing_scope")
        if type(scope) is str and scope:
            by_billing_scope.setdefault(scope, []).append(source)

        if budget_line in GATE0_BUDGET_LINES:
            attempt = doc.get("attempt")
            if is_exact_int(attempt):
                gate0_by_attempt.setdefault(attempt, []).append(source)

    # 1. Per-line uniqueness for all non-B-12 lines (B-01..B-10, B-13).
    for line in sorted(by_line):
        if line == "B-12":
            continue
        sources = by_line[line]
        if len(sources) > 1:
            errors.append(
                _error(
                    "duplicate_budget_line",
                    f"budget_line {line} appears {len(sources)} times ({', '.join(sources)}); at most 1 authorization is allowed",
                    field="budget_line",
                )
            )

    # 2. Global registration_id uniqueness across all lines carrying registration_id.
    for reg_id in sorted(by_registration_id):
        sources = by_registration_id[reg_id]
        if len(sources) > 1:
            errors.append(
                _error(
                    "duplicate_registration_id",
                    f"registration_id {reg_id!r} appears in multiple authorizations: {', '.join(sources)}",
                    field="registration_id",
                )
            )

    # 3. billing_scope uniqueness across B-10 / B-13.
    for scope in sorted(by_billing_scope):
        sources = by_billing_scope[scope]
        if len(sources) > 1:
            errors.append(
                _error(
                    "duplicate_billing_scope",
                    f"billing_scope {scope!r} appears in multiple authorizations: {', '.join(sources)}",
                    field="billing_scope",
                )
            )

    # 4. Gate 0 attempt series conservation (unique, contiguous 1..=k, k <= max_attempts_m <= 3).
    if gate0_by_attempt:
        for attempt in sorted(gate0_by_attempt):
            sources = gate0_by_attempt[attempt]
            if len(sources) > 1:
                errors.append(
                    _error(
                        "duplicate_gate0_attempt",
                        f"duplicate Gate 0 attempt {attempt} across authorizations: {', '.join(sources)}",
                        field="attempt",
                    )
                )

        unique_attempts = sorted(gate0_by_attempt)
        expected_attempts = list(range(1, len(unique_attempts) + 1))
        if unique_attempts != expected_attempts:
            errors.append(
                _error(
                    "non_contiguous_gate0_attempts",
                    f"Gate 0 attempts {unique_attempts} must form a contiguous 1..=k sequence starting at 1",
                    field="attempt",
                )
            )
        if len(unique_attempts) > max_attempts_m or max(unique_attempts) > max_attempts_m:
            errors.append(
                _error(
                    "gate0_attempts_exceed_max",
                    f"Gate 0 attempts {unique_attempts} exceed max_attempts_m ({max_attempts_m})",
                    field="attempt",
                )
            )

    return errors


def validate_authorization_collection(
    documents: Sequence[tuple[str, Any]] | Sequence[Mapping[str, Any]],
    *,
    max_attempts_m: int = MAX_GATE0_ATTEMPTS,
    expected_canary_micros: int | None = None,
    expected_price_snapshot_sha256: str | None = None,
) -> dict[str, Any]:
    """Validate a collection of authorization documents (per-doc + series conservation)."""
    _validate_max_attempts_m(max_attempts_m)
    labeled: list[tuple[str, Any]] = []
    for idx, item in enumerate(documents):
        if isinstance(item, tuple) and len(item) == 2 and type(item[0]) is str:
            labeled.append((item[0], item[1]))
        else:
            labeled.append((f"item[{idx}]", item))

    file_results: list[dict[str, Any]] = []
    for label, doc in labeled:
        doc_errors = validate_authorization_document(
            doc,
            source=label,
            max_attempts_m=max_attempts_m,
            expected_canary_micros=expected_canary_micros,
            expected_price_snapshot_sha256=expected_price_snapshot_sha256,
        )
        file_results.append(
            _build_entry_summary(
                path_label=label,
                doc=doc,
                sha256_hex=None,
                errors=doc_errors,
                git_info=None,
            )
        )

    collection_errors = validate_collection_conservation(
        labeled,
        max_attempts_m=max_attempts_m,
    )
    overall_valid = not collection_errors and all(item["valid"] for item in file_results)
    return {
        "schema_version": RESULT_SCHEMA_VERSION,
        "valid": overall_valid,
        "files_checked": len(file_results),
        "paths_checked": False,
        "series_checked": True,
        "max_attempts_m": max_attempts_m,
        "files": file_results,
        "collection_errors": collection_errors,
    }


class _PathOutsideRootError(ValueError):
    """Raised when a target path does not reside inside the expected root."""


class _UnsafePathError(ValueError):
    """Raised when a symlink or non-regular path component is encountered."""


def _read_regular_file(path: Path) -> bytes:
    try:
        info = path.lstat()
    except OSError as exc:
        raise OSError(f"cannot stat {path}: {exc}") from exc
    if stat.S_ISLNK(info.st_mode):
        raise _UnsafePathError(f"symlink not permitted: {path}")
    if not stat.S_ISREG(info.st_mode):
        raise _UnsafePathError(f"not a regular file: {path}")
    return path.read_bytes()


def _verify_no_symlinks_under(root: Path, target: Path) -> str:
    """Verify target is strictly under root with zero symlink path components beneath root."""
    root_resolved = root.resolve()
    target_abs = Path(os.path.abspath(os.fspath(target)))

    rel: Path | None = None
    for ancestor in target_abs.parents:
        try:
            if ancestor.resolve() == root_resolved:
                rel = target_abs.relative_to(ancestor)
                break
        except OSError:
            continue
    if rel is None:
        raise _PathOutsideRootError(f"path {target} is outside root {root}")

    parts = PurePosixPath(rel.as_posix()).parts
    if not parts or any(part in ("", ".", "..") for part in parts):
        raise _UnsafePathError(f"unsafe relative path: {rel}")

    current = root_resolved
    for part in parts[:-1]:
        current = current / part
        info = current.lstat()
        if stat.S_ISLNK(info.st_mode) or not stat.S_ISDIR(info.st_mode):
            raise _UnsafePathError(f"non-directory or symlink component under root: {current}")
    leaf = current / parts[-1]
    leaf_info = leaf.lstat()
    if stat.S_ISLNK(leaf_info.st_mode) or not stat.S_ISREG(leaf_info.st_mode):
        raise _UnsafePathError(f"non-regular or symlink file under root: {leaf}")
    return "/".join(parts)


def discover_repo_authorization_files(repo_root: Path | str) -> list[Path]:
    """Discover all authorization JSON files under eval/budget/ and eval/gate0/."""
    root = Path(repo_root)
    if not root.exists():
        raise ValueError(f"repo_root does not exist: {root}")
    root_resolved = root.resolve()
    if not stat.S_ISDIR(root_resolved.lstat().st_mode):
        raise ValueError(f"repo_root is not a directory: {root}")

    eval_dir = root_resolved / "eval"
    if not eval_dir.exists() and not eval_dir.is_symlink():
        return []
    eval_stat = eval_dir.lstat()
    if stat.S_ISLNK(eval_stat.st_mode) or not stat.S_ISDIR(eval_stat.st_mode):
        raise ValueError(f"eval/ is a symlink or not a directory: {eval_dir}")

    discovered: list[tuple[str, Path]] = []

    budget_dir = eval_dir / "budget"
    if budget_dir.exists() or budget_dir.is_symlink():
        budget_stat = budget_dir.lstat()
        if stat.S_ISLNK(budget_stat.st_mode) or not stat.S_ISDIR(budget_stat.st_mode):
            raise ValueError(f"eval/budget/ is a symlink or not a directory: {budget_dir}")
        for dirpath, dirnames, filenames in os.walk(budget_dir, followlinks=False):
            dirnames.sort()
            filenames.sort()
            base = Path(dirpath)
            for dname in dirnames:
                dpath = base / dname
                if stat.S_ISLNK(dpath.lstat().st_mode):
                    raise ValueError(f"symlink directory under eval/budget/: {dpath}")
            for fname in filenames:
                if not fname.endswith(".json"):
                    continue
                fpath = base / fname
                rel = _verify_no_symlinks_under(root_resolved, fpath)
                discovered.append((rel, fpath))

    gate0_dir = eval_dir / "gate0"
    if gate0_dir.exists() or gate0_dir.is_symlink():
        gate0_stat = gate0_dir.lstat()
        if stat.S_ISLNK(gate0_stat.st_mode) or not stat.S_ISDIR(gate0_stat.st_mode):
            raise ValueError(f"eval/gate0/ is a symlink or not a directory: {gate0_dir}")
        for dirpath, dirnames, filenames in os.walk(gate0_dir, followlinks=False):
            dirnames.sort()
            filenames.sort()
            base = Path(dirpath)
            for dname in dirnames:
                dpath = base / dname
                if stat.S_ISLNK(dpath.lstat().st_mode):
                    raise ValueError(f"symlink directory under eval/gate0/: {dpath}")
            for fname in filenames:
                if not (fname.startswith("budget-auth-") and fname.endswith(".json")):
                    continue
                fpath = base / fname
                rel = _verify_no_symlinks_under(root_resolved, fpath)
                discovered.append((rel, fpath))

    discovered.sort(key=lambda item: item[0])
    return [item[1] for item in discovered]


def _sanitized_git_env() -> dict[str, str]:
    """Strip all GIT_* redirect/config environment variables and disable replace objects."""
    env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
    env["GIT_NO_REPLACE_OBJECTS"] = "1"
    env["GIT_OPTIONAL_LOCKS"] = "0"
    return env


def _run_git(
    cwd: Path,
    args: Sequence[str],
    *,
    env: Mapping[str, str] | None = None,
) -> subprocess.CompletedProcess[bytes]:
    argv = [
        "git",
        "-c",
        f"core.hooksPath={os.devnull}",
        "-c",
        "core.fsmonitor=false",
        *args,
    ]
    return subprocess.run(
        argv,
        cwd=str(cwd),
        env=dict(_sanitized_git_env() if env is None else env),
        stdin=subprocess.DEVNULL,
        capture_output=True,
        check=False,
    )


def verify_file_git_commit(
    file_path: Path,
    raw_bytes: bytes,
    authorized_at_utc: str,
    *,
    repo_root: Path | None = None,
    commit_ref: str = "HEAD",
    explicit_commit: bool = False,
    source: str | None = None,
) -> tuple[dict[str, Any] | None, list[dict[str, Any]]]:
    """Verify commit tracking, zero drift, commit signature, and timestamp <= committer time."""
    errors: list[dict[str, Any]] = []
    if not commit_ref or commit_ref.startswith("-"):
        errors.append(
            _error(
                "git_commit_not_found",
                f"invalid commit reference: {commit_ref!r}",
                source=source,
            )
        )
        return None, errors

    auth_dt = parse_iso_utc(authorized_at_utc)
    if auth_dt is None:
        # Schema validation already records invalid_authorized_at_utc; still fail closed.
        errors.append(
            _error(
                "authorized_at_after_commit",
                "cannot verify commit timestamp without a valid authorized_at_utc",
                field="authorized_at_utc",
                source=source,
            )
        )
        return None, errors

    probe_dir = (repo_root if repo_root is not None else file_path.parent).resolve()
    env = _sanitized_git_env()

    top_proc = _run_git(probe_dir, ["rev-parse", "--show-toplevel"], env=env)
    if top_proc.returncode != 0:
        errors.append(
            _error(
                "git_repo_error",
                "unable to locate Git repository root for commit verification",
                source=source,
            )
        )
        return None, errors

    git_root = Path(top_proc.stdout.decode("utf-8", errors="replace").strip()).resolve()
    if repo_root is not None and git_root != repo_root.resolve():
        errors.append(
            _error(
                "git_repo_error",
                f"repo_root ({repo_root.resolve()}) differs from Git toplevel ({git_root})",
                source=source,
            )
        )
        return None, errors

    try:
        rel_posix = _verify_no_symlinks_under(git_root, file_path)
    except _PathOutsideRootError as exc:
        errors.append(_error("path_outside_root", str(exc), source=source))
        return None, errors
    except (OSError, _UnsafePathError, ValueError) as exc:
        errors.append(_error("unsafe_path", str(exc), source=source))
        return None, errors

    rev_proc = _run_git(git_root, ["rev-parse", "--verify", f"{commit_ref}^{{commit}}"], env=env)
    if rev_proc.returncode != 0:
        errors.append(
            _error(
                "git_commit_not_found",
                f"unable to resolve Git commit {commit_ref!r}",
                source=source,
            )
        )
        return None, errors
    target_commit = rev_proc.stdout.decode("ascii", errors="replace").strip()
    if COMMIT_SHA_RE.fullmatch(target_commit) is None:
        errors.append(
            _error(
                "git_commit_not_found",
                f"resolved commit reference is not a valid 40-hex SHA: {target_commit!r}",
                source=source,
            )
        )
        return None, errors

    show_proc = _run_git(git_root, ["show", f"{target_commit}:{rel_posix}"], env=env)
    if show_proc.returncode != 0:
        errors.append(
            _error(
                "git_untracked_file",
                f"file {rel_posix} is not tracked at commit {target_commit}",
                source=source,
            )
        )
        return None, errors

    committed_bytes = show_proc.stdout
    if committed_bytes != raw_bytes:
        errors.append(
            _error(
                "git_working_tree_drift",
                f"working-tree bytes of {rel_posix} differ from committed blob at {target_commit}",
                source=source,
            )
        )

    if commit_ref == "HEAD":
        index_proc = _run_git(git_root, ["show", f":{rel_posix}"], env=env)
        if index_proc.returncode != 0 or index_proc.stdout != committed_bytes:
            errors.append(
                _error(
                    "git_working_tree_drift",
                    f"staged index bytes of {rel_posix} differ from HEAD:{rel_posix}",
                    source=source,
                )
            )

    log_proc = _run_git(
        git_root,
        ["log", "-n", "1", "--format=%H%n%ct", target_commit, "--", rel_posix],
        env=env,
    )
    if log_proc.returncode != 0:
        errors.append(
            _error(
                "git_commit_not_found",
                f"unable to resolve latest modifying commit for {rel_posix}",
                source=source,
            )
        )
        return None, errors
    lines = log_proc.stdout.decode("ascii", errors="replace").strip().splitlines()
    if len(lines) != 2 or COMMIT_SHA_RE.fullmatch(lines[0]) is None:
        errors.append(
            _error(
                "git_commit_not_found",
                f"no modifying commit found for {rel_posix} at/before {target_commit}",
                source=source,
            )
        )
        return None, errors

    modifying_commit = lines[0]
    try:
        committer_unix = int(lines[1])
    except ValueError:
        errors.append(
            _error(
                "git_commit_not_found",
                f"invalid committer timestamp for commit {modifying_commit}",
                source=source,
            )
        )
        return None, errors

    signed_commits = [("modifying", modifying_commit)]
    if explicit_commit and target_commit != modifying_commit:
        signed_commits.append(("target", target_commit))
    signature_errors = []
    for label, sha in signed_commits:
        # Each commit is judged by the signer registry that commit itself holds.
        try:
            verified = signer_registry.verify_signature(git_root, ["verify-commit", sha], sha)
        except signer_registry.SignerRegistryError as exc:
            signature_errors.append(_error(exc.code, f"{label} commit {sha}: {exc.message}", source=source))
            continue
        if verified.returncode != 0:
            signature_errors.append(
                _error(
                    "git_commit_signature_invalid",
                    f"git verify-commit failed for {label} commit {sha}",
                    source=source,
                )
            )
    errors.extend(signature_errors)

    committer_dt = datetime.fromtimestamp(committer_unix, tz=timezone.utc)
    committer_iso = committer_dt.strftime("%Y-%m-%dT%H:%M:%SZ")
    if auth_dt > committer_dt:
        errors.append(
            _error(
                "authorized_at_after_commit",
                f"authorized_at_utc ({authorized_at_utc}) is later than commit timestamp ({committer_iso}) on {modifying_commit}",
                field="authorized_at_utc",
                source=source,
            )
        )

    git_info = {
        "target_commit": target_commit,
        "modifying_commit": modifying_commit,
        "committer_timestamp_utc": committer_iso,
        "signature_verified": not signature_errors,
    }
    return git_info, errors


def _build_entry_summary(
    *,
    path_label: str,
    doc: Any,
    sha256_hex: str | None,
    errors: list[dict[str, Any]],
    git_info: dict[str, Any] | None,
) -> dict[str, Any]:
    budget_line = doc.get("budget_line") if isinstance(doc, dict) else None
    registration_id = doc.get("registration_id") if isinstance(doc, dict) else None
    attempt = doc.get("attempt") if isinstance(doc, dict) else None
    limit_val = doc.get("limit_usd_micros") if isinstance(doc, dict) else None

    canonical: str | None = None
    if type(budget_line) is str and budget_line in BUDGET_LINE_RULES:
        try:
            canonical = canonical_relative_path(
                budget_line,
                registration_id if type(registration_id) is str else None,
            )
        except ValueError:
            canonical = None

    return {
        "path": path_label,
        "sha256": sha256_hex,
        "budget_line": budget_line if type(budget_line) is str else None,
        "registration_id": registration_id if type(registration_id) is str else None,
        "attempt": attempt if is_exact_int(attempt) else None,
        "limit_usd_micros": limit_val if is_exact_int(limit_val) else None,
        "canonical_path": canonical,
        "git_commit": git_info,
        "valid": len(errors) == 0,
        "errors": errors,
    }


def validate_files(
    paths: Sequence[Path | str],
    *,
    repo_root: Path | str | None = None,
    check_paths: bool = False,
    check_series: bool = True,
    max_attempts_m: int = MAX_GATE0_ATTEMPTS,
    expected_canary_micros: int | None = None,
    expected_price_snapshot_sha256: str | None = None,
    verify_git_commit: bool = False,
    commit_ref: str = "HEAD",
    explicit_commit: bool = False,
) -> dict[str, Any]:
    """Validate one or more authorization JSON files on disk."""
    _validate_max_attempts_m(max_attempts_m)
    base_root = Path(repo_root).resolve() if repo_root is not None else Path.cwd().resolve()

    file_results: list[dict[str, Any]] = []
    parsed_entries: list[tuple[str, Any]] = []

    for raw_path in paths:
        fpath = Path(raw_path)
        label = str(fpath)
        rel_posix: str | None = None
        if repo_root is not None:
            try:
                rel_posix = fpath.resolve().relative_to(base_root).as_posix()
                label = rel_posix
            except ValueError:
                rel_posix = None

        errors: list[dict[str, Any]] = []
        raw_bytes: bytes | None = None
        sha256_hex: str | None = None
        doc: Any = None
        git_info: dict[str, Any] | None = None

        try:
            if check_paths or repo_root is not None:
                try:
                    rel_posix = _verify_no_symlinks_under(base_root, fpath)
                    label = rel_posix
                except _PathOutsideRootError as exc:
                    if check_paths:
                        errors.append(_error("path_outside_root", str(exc), source=label))
                except _UnsafePathError as exc:
                    errors.append(_error("unsafe_path", str(exc), source=label))
            if not any(err["code"] == "unsafe_path" for err in errors):
                raw_bytes = _read_regular_file(fpath)
                sha256_hex = hashlib.sha256(raw_bytes).hexdigest()
        except _UnsafePathError as exc:
            errors.append(_error("unsafe_path", str(exc), source=label))
        except OSError as exc:
            errors.append(_error("file_read_error", str(exc), source=label))

        if raw_bytes is not None:
            try:
                doc = parse_strict_json(raw_bytes)
            except (UnicodeDecodeError, ValueError, TypeError) as exc:
                errors.append(_error("invalid_json", str(exc), source=label))

        if doc is not None:
            errors.extend(
                validate_authorization_document(
                    doc,
                    source=label,
                    max_attempts_m=max_attempts_m,
                    expected_canary_micros=expected_canary_micros,
                    expected_price_snapshot_sha256=expected_price_snapshot_sha256,
                )
            )
            parsed_entries.append((label, doc))

            if check_paths:
                if rel_posix is None:
                    try:
                        rel_posix = _verify_no_symlinks_under(base_root, fpath)
                    except (OSError, ValueError) as exc:
                        if not any(err["code"] in ("unsafe_path", "path_outside_root") for err in errors):
                            errors.append(_error("path_outside_root", str(exc), source=label))
                if rel_posix is not None and isinstance(doc, dict):
                    bline = doc.get("budget_line")
                    reg_id = doc.get("registration_id")
                    if type(bline) is str and bline in BUDGET_LINE_RULES:
                        try:
                            expected_rel = canonical_relative_path(
                                bline,
                                reg_id if type(reg_id) is str else None,
                            )
                        except ValueError:
                            expected_rel = None
                        if expected_rel is not None and rel_posix != expected_rel:
                            errors.append(
                                _error(
                                    "non_canonical_path",
                                    f"expected canonical path {expected_rel!r}, got {rel_posix!r}",
                                    source=label,
                                )
                            )

            if verify_git_commit and isinstance(doc, dict):
                auth_utc = doc.get("authorized_at_utc")
                git_info, git_errors = verify_file_git_commit(
                    fpath,
                    raw_bytes,
                    auth_utc if type(auth_utc) is str else "",
                    repo_root=Path(repo_root) if repo_root is not None else None,
                    commit_ref=commit_ref,
                    explicit_commit=explicit_commit,
                    source=label,
                )
                errors.extend(git_errors)

        file_results.append(
            _build_entry_summary(
                path_label=label,
                doc=doc,
                sha256_hex=sha256_hex,
                errors=errors,
                git_info=git_info,
            )
        )

    collection_errors: list[dict[str, Any]] = []
    if check_series:
        collection_errors = validate_collection_conservation(
            parsed_entries,
            max_attempts_m=max_attempts_m,
        )

    overall_valid = not collection_errors and all(item["valid"] for item in file_results)
    return {
        "schema_version": RESULT_SCHEMA_VERSION,
        "valid": overall_valid,
        "files_checked": len(file_results),
        "paths_checked": check_paths,
        "series_checked": check_series,
        "max_attempts_m": max_attempts_m,
        "files": file_results,
        "collection_errors": collection_errors,
    }


def validate_repo(
    repo_root: Path | str,
    *,
    max_attempts_m: int = MAX_GATE0_ATTEMPTS,
    expected_canary_micros: int | None = None,
    expected_price_snapshot_sha256: str | None = None,
    verify_git_commit: bool = False,
    commit_ref: str = "HEAD",
    explicit_commit: bool = False,
) -> dict[str, Any]:
    """Discover and validate all committed authorization files under repo_root."""
    _validate_max_attempts_m(max_attempts_m)
    try:
        files = discover_repo_authorization_files(repo_root)
    except (OSError, ValueError) as exc:
        return {
            "schema_version": RESULT_SCHEMA_VERSION,
            "valid": False,
            "files_checked": 0,
            "paths_checked": True,
            "series_checked": True,
            "max_attempts_m": max_attempts_m,
            "files": [],
            "collection_errors": [_error("unsafe_path", str(exc))],
        }
    return validate_files(
        files,
        repo_root=repo_root,
        check_paths=True,
        check_series=True,
        max_attempts_m=max_attempts_m,
        expected_canary_micros=expected_canary_micros,
        expected_price_snapshot_sha256=expected_price_snapshot_sha256,
        verify_git_commit=verify_git_commit,
        commit_ref=commit_ref,
        explicit_commit=explicit_commit,
    )


def _positive_int_arg(raw: str) -> int:
    try:
        val = int(raw, 10)
    except ValueError as exc:
        raise argparse.ArgumentTypeError(f"invalid integer: {raw!r}") from exc
    if val <= 0:
        raise argparse.ArgumentTypeError("value must be a positive integer")
    return val


def _max_attempts_arg(raw: str) -> int:
    val = _positive_int_arg(raw)
    if not (1 <= val <= MAX_GATE0_ATTEMPTS):
        raise argparse.ArgumentTypeError(
            f"max-attempts must be between 1 and {MAX_GATE0_ATTEMPTS}"
        )
    return val


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=(
            "Validate rsia.budget_authorization.v1 JSON files, series conservation "
            "rules, canonical repository paths, and optional signed Git commit bindings."
        )
    )
    parser.add_argument(
        "files",
        nargs="*",
        help="One or more budget authorization JSON files to validate.",
    )
    parser.add_argument(
        "--repo-root",
        default=None,
        help=(
            "Repository root directory. Without positional files, discovers and "
            "validates all authorization files under eval/budget/ and eval/gate0/ "
            "with canonical path and series checks enabled."
        ),
    )
    parser.add_argument(
        "--check-paths",
        action="store_true",
        help="Enforce canonical relative file paths under --repo-root (or current directory).",
    )
    parser.add_argument(
        "--check-series",
        action="store_true",
        help=(
            "Enforce cross-file series conservation checks even for a single positional file "
            "(always enabled for --repo-root discovery and multi-file invocations)."
        ),
    )
    parser.add_argument(
        "--max-attempts",
        type=_max_attempts_arg,
        default=MAX_GATE0_ATTEMPTS,
        help=f"Declared Gate 0 max_attempts_M bound (1..={MAX_GATE0_ATTEMPTS}, default {MAX_GATE0_ATTEMPTS}).",
    )
    canary_group = parser.add_mutually_exclusive_group()
    canary_group.add_argument(
        "--expected-canary-micros",
        type=_positive_int_arg,
        default=None,
        help="Expected canary part limit_usd_micros for canary-bearing lines (B-01, B-07, B-09, B-12).",
    )
    canary_group.add_argument(
        "--price-snapshot",
        default=None,
        help="Path to a price snapshot JSON (or registration JSON) to derive expected canary micros and verify price_snapshot_sha256.",
    )
    parser.add_argument(
        "--verify-git-commit",
        action="store_true",
        help="Fail-closed check that each file is cleanly tracked in a signed Git commit with authorized_at_utc <= commit timestamp.",
    )
    parser.add_argument(
        "--commit",
        default=None,
        help="Git commit reference to verify against when --verify-git-commit is enabled (default: HEAD).",
    )
    return parser


def main(argv: Sequence[str] | None = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)

    if not args.files and args.repo_root is None:
        parser.error("provide at least one authorization file or --repo-root")

    if args.commit is not None and not args.verify_git_commit:
        parser.error("--commit requires --verify-git-commit")

    expected_canary = args.expected_canary_micros
    expected_price_sha: str | None = None
    if args.price_snapshot is not None:
        try:
            expected_canary, expected_price_sha = load_price_snapshot_canary_spec(
                args.price_snapshot
            )
        except (OSError, ValueError, TypeError) as exc:
            report = {
                "schema_version": RESULT_SCHEMA_VERSION,
                "valid": False,
                "files_checked": 0,
                "paths_checked": bool(args.check_paths or (args.repo_root and not args.files)),
                "series_checked": bool(
                    args.check_series or (args.repo_root and not args.files) or len(args.files) > 1
                ),
                "max_attempts_m": args.max_attempts,
                "files": [],
                "collection_errors": [
                    _error("invalid_price_snapshot", str(exc), source=str(args.price_snapshot))
                ],
            }
            print(json.dumps(report, indent=2, sort_keys=True))
            return 1

    commit_ref = args.commit if args.commit is not None else "HEAD"
    explicit_commit = args.commit is not None

    if args.repo_root is not None and not args.files:
        report = validate_repo(
            args.repo_root,
            max_attempts_m=args.max_attempts,
            expected_canary_micros=expected_canary,
            expected_price_snapshot_sha256=expected_price_sha,
            verify_git_commit=args.verify_git_commit,
            commit_ref=commit_ref,
            explicit_commit=explicit_commit,
        )
    else:
        check_series = bool(args.check_series or len(args.files) > 1)
        report = validate_files(
            args.files,
            repo_root=args.repo_root,
            check_paths=args.check_paths,
            check_series=check_series,
            max_attempts_m=args.max_attempts,
            expected_canary_micros=expected_canary,
            expected_price_snapshot_sha256=expected_price_sha,
            verify_git_commit=args.verify_git_commit,
            commit_ref=commit_ref,
            explicit_commit=explicit_commit,
        )

    print(json.dumps(report, indent=2, sort_keys=True))
    return 0 if report["valid"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
