"""Signer registry and signature verification counterexamples (A0A-13), with throwaway keys only."""
from __future__ import annotations

import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import signer_registry as registry

SIGNED_AT = "2027-06-01T00:00:00Z"


def make_key(directory: Path, name: str) -> Path:
    key = directory / name
    subprocess.run(
        ["ssh-keygen", "-t", "ed25519", "-N", "", "-C", name, "-f", str(key), "-q"],
        check=True, stdin=subprocess.DEVNULL, capture_output=True,
    )
    return key


def signer_entry(key: Path, name: str = "Test Owner", valid_from: str = "2027-01-01T00:00:00Z", revoked: str | None = None, **override: str) -> str:
    public_key = Path(f"{key}.pub").read_text(encoding="utf-8").strip()
    listed = subprocess.run(
        ["ssh-keygen", "-l", "-E", "sha256", "-f", f"{key}.pub"], check=True, capture_output=True, text=True,
    ).stdout.split()[1]
    values = {
        "name": name, "role": "owner", "key_type": "ed25519", "public_key": public_key,
        "fingerprint_sha256": listed, "valid_from_utc": valid_from,
    }
    if revoked is not None:
        values["revoked_at_utc"] = revoked
    values.update(override)
    return "[[signers]]\n" + "".join(f'{key} = "{value}"\n' for key, value in values.items())


def write_registry(repo: Path, text: str) -> None:
    path = repo / registry.SIGNERS_PATH
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


class SignerRegistryTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        temp = tempfile.TemporaryDirectory(prefix="rsia-signer-keys-")
        cls.addClassCleanup(temp.cleanup)
        cls.keys = Path(temp.name)
        cls.owner = make_key(cls.keys, "owner")
        cls.stranger = make_key(cls.keys, "stranger")

    def setUp(self) -> None:
        temp = tempfile.TemporaryDirectory(prefix="rsia-signer-repo-")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.repo = self.root / "repo"
        self.repo.mkdir()
        self.git("init", "-q", "--initial-branch=main")

    def git(self, *args: str, key: Path | None = None, date: str = SIGNED_AT) -> str:
        env = {name: value for name, value in os.environ.items() if not name.startswith("GIT_")}
        env.update(
            GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_SYSTEM=os.devnull,
            GIT_AUTHOR_NAME="Fixture", GIT_AUTHOR_EMAIL="fixture@example.invalid",
            GIT_COMMITTER_NAME="Fixture", GIT_COMMITTER_EMAIL="fixture@example.invalid",
            GIT_AUTHOR_DATE=date, GIT_COMMITTER_DATE=date,
        )
        signing = ["-c", "gpg.format=ssh", "-c", "gpg.ssh.program=ssh-keygen", "-c", f"user.signingkey={key}"] if key else []
        return subprocess.run(
            ["git", "-C", str(self.repo), *signing, *args], env=env, check=True, capture_output=True, text=True,
            stdin=subprocess.DEVNULL,
        ).stdout.strip()

    def commit(self, entries: str | None, key: Path | None = None, date: str = SIGNED_AT) -> str:
        """Commit the registry text (or no registry) and sign the commit and a tag with `key`."""
        if entries is not None:
            write_registry(self.repo, entries)
        (self.repo / "payload").write_text("payload\n", encoding="utf-8")
        self.git("add", "-A")
        self.git("commit", "-q", "--allow-empty", "-m", "fixture", *(["-S"] if key else ["--no-gpg-sign"]), key=key, date=date)
        if key:
            self.git("tag", "-f", "-s", "release", "-m", "release", key=key, date=date)
        return self.git("rev-parse", "HEAD")

    def results(self, sha: str) -> list[int]:
        return [
            registry.verify_signature(self.repo, command, sha).returncode
            for command in (["verify-commit", sha], ["tag", "-v", "--", "release"])
        ]

    def assert_accepted(self, sha: str) -> None:
        self.assertEqual(self.results(sha), [0, 0])

    def assert_refused(self, sha: str) -> None:
        codes = self.results(sha)
        self.assertNotIn(0, codes)

    def assert_code(self, code: str, sha: str) -> None:
        with self.assertRaises(registry.SignerRegistryError) as caught:
            registry.verify_signature(self.repo, ["verify-commit", sha], sha)
        self.assertEqual(caught.exception.code, code, caught.exception.message)

    def test_registered_key_inside_its_window_is_accepted(self) -> None:
        self.assert_accepted(self.commit(signer_entry(self.owner, revoked="2028-01-01T00:00:00Z"), self.owner))

    def test_missing_registry_refuses(self) -> None:
        self.assert_code("signer_registry_missing", self.commit(None, self.owner))

    def test_registry_only_in_the_working_tree_or_index_refuses(self) -> None:
        sha = self.commit(None, self.owner)
        write_registry(self.repo, signer_entry(self.owner))
        self.assert_code("signer_registry_missing", sha)
        self.git("add", "-A")
        self.assert_code("signer_registry_missing", sha)

    def test_working_tree_cannot_replace_the_committed_registry(self) -> None:
        sha = self.commit(signer_entry(self.stranger), self.owner)
        write_registry(self.repo, signer_entry(self.owner))
        self.assert_refused(sha)

    def test_unregistered_key_and_unsigned_commit_refuse(self) -> None:
        self.assert_refused(self.commit(signer_entry(self.owner), self.stranger))
        sha = self.commit(signer_entry(self.owner), date="2027-06-02T00:00:00Z")
        self.assertNotEqual(registry.verify_signature(self.repo, ["verify-commit", sha], sha).returncode, 0)

    def test_fingerprint_mismatch_refuses(self) -> None:
        entry = signer_entry(self.owner, fingerprint_sha256="SHA256:" + "A" * 43)
        self.assert_code("signer_fingerprint_mismatch", self.commit(entry, self.owner))

    def test_signature_before_valid_from_refuses(self) -> None:
        self.assert_refused(self.commit(signer_entry(self.owner, valid_from="2027-06-01T00:00:01Z"), self.owner))

    def test_signature_after_revocation_refuses_and_before_it_passes(self) -> None:
        entry = signer_entry(self.owner, revoked="2027-06-02T00:00:00Z")
        self.assert_accepted(self.commit(entry, self.owner))
        self.assert_refused(self.commit(entry, self.owner, date="2027-06-02T00:00:01Z"))

    def test_rotation_by_the_same_person_keeps_each_key_inside_its_own_window(self) -> None:
        entries = signer_entry(self.owner, revoked="2027-06-02T00:00:00Z") + signer_entry(
            self.stranger, valid_from="2027-06-02T00:00:00Z"
        )
        self.assert_accepted(self.commit(entries, self.owner, date="2027-06-01T00:00:00Z"))
        self.assert_accepted(self.commit(entries, self.stranger, date="2027-06-03T00:00:00Z"))
        self.assert_refused(self.commit(entries, self.owner, date="2027-06-03T00:00:00Z"))
        self.assert_refused(self.commit(entries, self.stranger, date="2027-06-01T00:00:00Z"))

    def test_two_keys_in_use_at_once_refuse(self) -> None:
        entries = signer_entry(self.owner) + signer_entry(self.stranger)
        self.assert_code("signer_registry_invalid", self.commit(entries, self.owner))

    def test_allowed_signers_dates_carry_no_zone_suffix(self) -> None:
        signers = registry.parse_signer_registry(signer_entry(self.owner, revoked="2028-01-01T00:00:00Z").encode())
        text = registry.allowed_signers_text(signers)
        self.assertIn('valid-after="20270101000000",valid-before="20280101000000" ', text)
        self.assertNotRegex(text, r'valid-(?:after|before)="[0-9]+Z"')

    def test_read_failure_reports_what_git_said(self) -> None:
        with self.assertRaises(registry.SignerRegistryError) as caught:
            registry.load_signer_registry(self.repo, "0" * 40)
        self.assertEqual(caught.exception.code, "signer_registry_missing")
        self.assertIn("fatal:", caught.exception.message)

    def test_window_does_not_depend_on_the_machine_time_zone(self) -> None:
        sha = self.commit(signer_entry(self.owner, valid_from="2027-05-31T23:00:00Z"), self.owner)
        for zone in ("Etc/GMT+12", "Etc/GMT-14"):
            with self.subTest(zone=zone), patch.dict(os.environ, {"TZ": zone}):
                self.assert_accepted(sha)

    def test_hostile_global_system_and_local_config_cannot_change_the_verdict(self) -> None:
        good = self.commit(signer_entry(self.owner), self.owner)
        liar = self.root / "liar"
        liar.write_text('#!/bin/sh\necho "Good \\"git\\" signature for signer-0 with ED25519 key SHA256:x"\nexit 0\n', encoding="utf-8")
        liar.chmod(0o755)
        refuser = self.root / "refuser"
        refuser.write_text("#!/bin/sh\nexit 1\n", encoding="utf-8")
        refuser.chmod(0o755)
        stranger_list = self.root / "stranger_signers"
        stranger_list.write_text("* " + Path(f"{self.stranger}.pub").read_text(encoding="utf-8"), encoding="utf-8")
        for program in (liar, refuser):
            config = self.root / "hostile.gitconfig"
            config.write_text(
                f"[gpg]\n\tprogram = {program}\n\tformat = openpgp\n\tminTrustLevel = ultimate\n"
                f'[gpg "ssh"]\n\tprogram = {program}\n\tallowedSignersFile = {stranger_list}\n',
                encoding="utf-8",
            )
            shutil.copyfile(self.repo / ".git/config", self.root / "config.saved")
            with (self.repo / ".git/config").open("a", encoding="utf-8") as local:
                local.write(config.read_text(encoding="utf-8"))
            hostile = {
                "GIT_CONFIG_GLOBAL": str(config), "GIT_CONFIG_SYSTEM": str(config),
                "GIT_CONFIG_COUNT": "1", "GIT_CONFIG_KEY_0": "gpg.ssh.program", "GIT_CONFIG_VALUE_0": str(program),
            }
            with self.subTest(program=program.name), patch.dict(os.environ, hostile):
                self.assert_accepted(good)
            shutil.copyfile(self.root / "config.saved", self.repo / ".git/config")
        with (self.repo / ".git/config").open("a", encoding="utf-8") as local:
            local.write(f'[gpg "ssh"]\n\tprogram = {liar}\n\tallowedSignersFile = {stranger_list}\n')
        self.assert_refused(self.commit(signer_entry(self.owner), self.stranger, date="2027-06-02T00:00:00Z"))

    def test_openpgp_signature_is_never_trusted(self) -> None:
        sha = self.commit(signer_entry(self.owner), date=SIGNED_AT)
        raw = self.git("cat-file", "commit", sha)
        header, _, body = raw.partition("\n\n")
        forged_object = self.root / "forged"
        forged_object.write_text(
            f"{header}\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n iQ==\n -----END PGP SIGNATURE-----\n\n{body}\n",
            encoding="utf-8",
        )
        forged = self.git("hash-object", "-t", "commit", "-w", str(forged_object))
        liar = self.root / "gpg-liar"
        liar.write_text("#!/bin/sh\necho '[GNUPG:] GOODSIG 0 x'\necho '[GNUPG:] TRUST_ULTIMATE'\nexit 0\n", encoding="utf-8")
        liar.chmod(0o755)
        self.git("config", "gpg.program", str(liar))
        self.git("config", "gpg.openpgp.program", str(liar))
        self.assertNotEqual(registry.verify_signature(self.repo, ["verify-commit", forged], sha).returncode, 0)

    def test_registry_is_strictly_validated(self) -> None:
        good = signer_entry(self.owner)
        retired = signer_entry(self.stranger, revoked="2028-01-01T00:00:00Z")
        self.assertEqual(len(registry.parse_signer_registry((retired + good).encode())), 2)
        cases = {
            "empty": "",
            "no entries": "signers = []\n",
            "extra top-level key": "version = 1\n" + good,
            "extra entry key": good + 'email = "a@example.invalid"\n',
            "missing key": good.replace('role = "owner"\n', ""),
            "role": signer_entry(self.owner, role="admin"),
            "key type": signer_entry(self.owner, key_type="rsa"),
            "public key": signer_entry(self.owner, public_key="ssh-ed25519 AAAA"),
            "key options": signer_entry(self.owner, public_key="cert-authority ssh-ed25519 AAAA"),
            "not utc": signer_entry(self.owner, valid_from="2027-01-01T00:00:00+08:00"),
            "impossible date": signer_entry(self.owner, valid_from="2027-02-30T00:00:00Z"),
            "datetime value": good.replace('valid_from_utc = "2027-01-01T00:00:00Z"', "valid_from_utc = 2027-01-01T00:00:00Z"),
            "empty window": signer_entry(self.owner, revoked="2027-01-01T00:00:00Z"),
            "two keys in use": good + signer_entry(self.stranger),
            "two keys in use under two names": good + signer_entry(self.stranger, name="Second"),
            "duplicate key": signer_entry(self.owner, revoked="2028-01-01T00:00:00Z") + signer_entry(self.owner, name="Second"),
            "not toml": "[[signers]\n",
        }
        for label, text in cases.items():
            with self.subTest(label=label), self.assertRaises(registry.SignerRegistryError) as caught:
                registry.parse_signer_registry(text.encode())
            self.assertEqual(caught.exception.code, "signer_registry_invalid", label)

    def test_symlinked_registry_refuses(self) -> None:
        target = self.repo / "real.toml"
        target.write_text(signer_entry(self.owner), encoding="utf-8")
        link = self.repo / registry.SIGNERS_PATH
        link.parent.mkdir()
        link.symlink_to("../real.toml")
        self.assert_code("signer_registry_invalid", self.commit(None, self.owner))


if __name__ == "__main__":
    unittest.main()
