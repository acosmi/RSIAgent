#!/usr/bin/env python3
"""Signer registry (`governance/signers.toml`) and the only signature verification path (A0A-13, D-108).

The registry is always read from the commit that holds the object being verified, never from the
working tree. Verification uses a temporary allowed_signers file built from it, and neither the
machine's global/system git config nor its GPG keyring takes part. Everything fails closed.
"""
from __future__ import annotations

import base64
import binascii
from dataclasses import dataclass
from datetime import datetime
import hashlib
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib

SIGNERS_PATH = "governance/signers.toml"
REQUIRED_KEYS = frozenset({"name", "role", "key_type", "public_key", "fingerprint_sha256", "valid_from_utc"})
OPTIONAL_KEYS = frozenset({"revoked_at_utc"})
ROLE = "owner"
KEY_TYPE = "ed25519"
SSH_KEY_TYPE = "ssh-ed25519"
UTC_RE = re.compile(r"\A[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z\Z")
OBJECT_ID_RE = re.compile(r"\A(?:[0-9a-f]{40}|[0-9a-f]{64})\Z")


class SignerRegistryError(Exception):
    """A refusal with a stable error code."""

    def __init__(self, code: str, message: str) -> None:
        super().__init__(f"{code}: {message}")
        self.code = code
        self.message = message


@dataclass(frozen=True)
class Signer:
    name: str
    public_key: str  # "ssh-ed25519 <base64>", without a comment
    valid_from_utc: str
    revoked_at_utc: str | None


def _invalid(message: str) -> SignerRegistryError:
    return SignerRegistryError("signer_registry_invalid", message)


def _public_key(value: str, what: str) -> tuple[str, str]:
    """Return (normalized key, fingerprint) of one OpenSSH ed25519 public key line."""
    fields = value.split(" ", 2)
    if not value.isprintable() or len(fields) < 2 or fields[0] != SSH_KEY_TYPE:
        raise _invalid(f"{what}: public_key must be one '{SSH_KEY_TYPE} <base64> [comment]' line")
    try:
        blob = base64.b64decode(fields[1].encode("ascii"), validate=True)
    except (UnicodeError, binascii.Error) as exc:
        raise _invalid(f"{what}: public_key is not valid base64") from exc
    prefix = len(SSH_KEY_TYPE).to_bytes(4, "big") + SSH_KEY_TYPE.encode() + (32).to_bytes(4, "big")
    if len(blob) != len(prefix) + 32 or not blob.startswith(prefix) or base64.b64encode(blob).decode() != fields[1]:
        raise _invalid(f"{what}: public_key is not an ed25519 key")
    fingerprint = "SHA256:" + base64.b64encode(hashlib.sha256(blob).digest()).decode().rstrip("=")
    return f"{SSH_KEY_TYPE} {fields[1]}", fingerprint


def _utc(value: object, what: str) -> datetime:
    if isinstance(value, str) and UTC_RE.fullmatch(value):
        try:
            parsed = datetime.strptime(value, "%Y-%m-%dT%H:%M:%SZ")
        except ValueError:
            pass
        else:
            if parsed.year >= 1970:
                return parsed
    raise _invalid(f"{what} must be a UTC timestamp string 'YYYY-MM-DDTHH:MM:SSZ'")


def parse_signer_registry(raw: bytes) -> list[Signer]:
    try:
        data = tomllib.loads(raw.decode("utf-8"))
    except (UnicodeError, tomllib.TOMLDecodeError) as exc:
        raise _invalid(f"{SIGNERS_PATH} is not valid UTF-8 TOML: {exc}") from exc
    entries = data.get("signers")
    if set(data) != {"signers"} or not isinstance(entries, list) or not entries:
        raise _invalid(f"{SIGNERS_PATH} must hold only a non-empty [[signers]] array")
    signers: list[Signer] = []
    fingerprints: set[str] = set()
    for index, entry in enumerate(entries):
        what = f"signers[{index}]"
        if not isinstance(entry, dict):
            raise _invalid(f"{what} must be a table")
        missing = sorted(REQUIRED_KEYS - set(entry))
        unknown = sorted(set(entry) - REQUIRED_KEYS - OPTIONAL_KEYS)
        if missing or unknown:
            raise _invalid(f"{what}: missing key(s) {missing}, unknown key(s) {unknown}")
        if any(not isinstance(value, str) or not value for value in entry.values()):
            raise _invalid(f"{what}: every value must be a non-empty string")
        name = entry["name"]
        if not name.strip() or not name.isprintable():
            raise _invalid(f"{what}: name must be printable text")
        if entry["role"] != ROLE:
            raise _invalid(f"{what}: role must be {ROLE!r}")
        if entry["key_type"] != KEY_TYPE:
            raise _invalid(f"{what}: key_type must be {KEY_TYPE!r}")
        key, fingerprint = _public_key(entry["public_key"], what)
        if entry["fingerprint_sha256"] != fingerprint:
            raise SignerRegistryError(
                "signer_fingerprint_mismatch",
                f"{what}: fingerprint_sha256 differs from the fingerprint of public_key ({fingerprint})",
            )
        valid_from = _utc(entry["valid_from_utc"], f"{what} valid_from_utc")
        revoked = entry.get("revoked_at_utc")
        if revoked is not None and _utc(revoked, f"{what} revoked_at_utc") <= valid_from:
            raise _invalid(f"{what}: revoked_at_utc must be later than valid_from_utc")
        # A name may repeat (the same person rotating keys); a key may not.
        if fingerprint in fingerprints:
            raise _invalid(f"{what}: duplicate fingerprint")
        fingerprints.add(fingerprint)
        signers.append(Signer(name, key, entry["valid_from_utc"], revoked))
    if sum(signer.revoked_at_utc is None for signer in signers) > 1:
        raise _invalid("more than one entry without revoked_at_utc; there is one key in use at a time (D-108)")
    return signers


def allowed_signers_text(signers: list[Signer]) -> str:
    def stamp(value: str) -> str:
        # No 'Z' suffix (it needs OpenSSH 9.1): the times are read as local time, and verification runs with TZ=UTC.
        return value.translate(str.maketrans("", "", "-:TZ"))

    lines = []
    for index, signer in enumerate(signers):
        options = ['namespaces="git"', f'valid-after="{stamp(signer.valid_from_utc)}"']
        if signer.revoked_at_utc is not None:
            options.append(f'valid-before="{stamp(signer.revoked_at_utc)}"')
        lines.append(f"signer-{index} {','.join(options)} {signer.public_key}\n")
    return "".join(lines)


def _isolated_env(scratch: str | None = None) -> dict[str, str]:
    env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
    env.update(
        GIT_CONFIG_NOSYSTEM="1",
        GIT_CONFIG_GLOBAL=os.devnull,
        GIT_CONFIG_SYSTEM=os.devnull,
        GIT_NO_REPLACE_OBJECTS="1",
        GIT_OPTIONAL_LOCKS="0",
        GIT_TERMINAL_PROMPT="0",
        # git hands ssh-keygen the signing time in local time, and ssh-keygen reads the validity window in it.
        TZ="UTC",
    )
    if scratch is not None:
        env.update(HOME=scratch, GNUPGHOME=scratch, XDG_CONFIG_HOME=scratch)
    return env


def _git(repo_root: Path, args: list[str], env: dict[str, str]) -> subprocess.CompletedProcess[bytes]:
    return subprocess.run(
        ["git", "-C", str(repo_root), "-c", f"core.hooksPath={os.devnull}", "-c", "core.fsmonitor=false", *args],
        env=env,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        check=False,
    )


def _read_failure(message: str, result: subprocess.CompletedProcess[bytes]) -> SignerRegistryError:
    # git's own words, so that e.g. a "dubious ownership" refusal is not mistaken for an absent registry.
    detail = result.stderr.decode("utf-8", errors="replace").strip() or f"git exit {result.returncode}"
    return SignerRegistryError("signer_registry_missing", f"{message}: {detail}")


def load_signer_registry(repo_root: Path, commit: str) -> list[Signer]:
    """Read and validate the registry held by `commit`."""
    if not OBJECT_ID_RE.fullmatch(commit):
        raise _invalid(f"registry commit must be a full object id, got {commit!r}")
    env = _isolated_env()
    listing = _git(repo_root, ["ls-tree", "--full-tree", commit, "--", SIGNERS_PATH], env)
    if listing.returncode != 0:
        raise _read_failure(f"cannot read the tree of commit {commit}", listing)
    header, tab, path = listing.stdout.rstrip(b"\n").partition(b"\t")
    if not tab or path != SIGNERS_PATH.encode():
        raise SignerRegistryError("signer_registry_missing", f"{SIGNERS_PATH} does not exist at commit {commit}")
    parts = header.decode("ascii", errors="replace").split()
    if len(parts) != 3 or parts[0] not in ("100644", "100755") or parts[1] != "blob":
        raise _invalid(f"{SIGNERS_PATH} at commit {commit} is not a regular file")
    blob = _git(repo_root, ["cat-file", "blob", parts[2]], env)
    if blob.returncode != 0:
        raise _read_failure(f"cannot read {SIGNERS_PATH} at commit {commit}", blob)
    return parse_signer_registry(blob.stdout)


def verify_signature(
    repo_root: Path, command: list[str], registry_commit: str
) -> subprocess.CompletedProcess[bytes]:
    """Run `git verify-commit <oid>` or `git tag -v -- <name>` against the registry of `registry_commit`."""
    signers = load_signer_registry(repo_root, registry_commit)
    ssh_keygen = shutil.which("ssh-keygen")
    if ssh_keygen is None:
        raise SignerRegistryError("signature_tool_missing", "ssh-keygen is not on PATH")
    with tempfile.TemporaryDirectory(prefix="rsia-signers-") as scratch:
        allowed = Path(scratch) / "allowed_signers"
        allowed.write_text(allowed_signers_text(signers), encoding="utf-8")
        # Command-line -c outranks the repository's own config. Only SSH signatures can pass:
        # the OpenPGP and X.509 verifiers are pointed at a program that cannot run.
        overrides = (
            "gpg.format=ssh",
            f"gpg.ssh.allowedSignersFile={allowed}",
            f"gpg.ssh.program={ssh_keygen}",
            "gpg.ssh.revocationFile=",
            f"gpg.program={os.devnull}",
            f"gpg.openpgp.program={os.devnull}",
            f"gpg.x509.program={os.devnull}",
            "gpg.minTrustLevel=undefined",
        )
        args = [item for override in overrides for item in ("-c", override)]
        return _git(repo_root, [*args, *command], _isolated_env(scratch))
