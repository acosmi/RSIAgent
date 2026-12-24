"""Build-input counterexamples use isolated Git/FS fixtures, never Cargo/rustup."""
from __future__ import annotations

import ast
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from check_build_inputs import ACTIONS, LOCK_GATE, TOOLCHAIN, _parse_workflow, inspect_tree, workflow_inputs

ROOT = Path(__file__).resolve().parents[1]

# A stand-in for the removed merge notification (A0A-13): any workflow under that name is refused.
REMOVED_NOTIFY_WORKFLOW = "name: notify-merge\non:\n  pull_request:\n    types: [closed]\njobs:\n  notify:\n    if: github.event.pull_request.merged == true\n    runs-on: ubuntu-latest\n    steps:\n      - run: curl -sf -X POST https://notify.invalid/hook --data-binary @\"$GITHUB_EVENT_PATH\"\n"


class BuildInputsTest(unittest.TestCase):
    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory(prefix="rsia-build-input-test-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        (self.root / ".github/workflows").mkdir(parents=True)
        from non_rust_delivery import FRONTEND_PATHS, PYTHON_PATHS, CI_PATHS
        for path in ["Cargo.lock", "rust-toolchain.toml", *FRONTEND_PATHS, *PYTHON_PATHS, *CI_PATHS]:
            (self.root / path).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / path, self.root / path)
        self.env = os.environ.copy()
        self.env.update(GIT_AUTHOR_NAME="Build fixture", GIT_AUTHOR_EMAIL="fixture@example.invalid", GIT_COMMITTER_NAME="Build fixture", GIT_COMMITTER_EMAIL="fixture@example.invalid")
        self.git("init", "-q", "--template=", "--initial-branch=main")
        blob = self.git("hash-object", "-w", "--stdin", data=(self.root / "Cargo.lock").read_bytes()).strip()
        tree = self.git("mktree", data=b"100644 blob " + blob + b"\tCargo.lock\n").strip()
        commit = self.git("-c", "commit.gpgsign=false", "commit-tree", tree.decode(), data=b"isolated lock fixture\n").strip()
        self.git("update-ref", "HEAD", commit.decode())
        self.environment = patch.dict(os.environ, {"RUSTUP_TOOLCHAIN": TOOLCHAIN})
        self.environment.start()
        self.addCleanup(self.environment.stop)

    def git(self, *args: str, data: bytes | None = None) -> bytes:
        proc = subprocess.run(["git", "-C", str(self.root), *args], input=data, capture_output=True, env=self.env, check=False)
        self.assertEqual(proc.returncode, 0, proc.stderr)
        return proc.stdout

    def errors(self) -> list[str]:
        return inspect_tree(self.root)[0]

    def mutate_ci(self, old: str, new: str) -> None:
        path = self.root / ".github/workflows/ci.yml"
        text = path.read_text()
        self.assertIn(old, text)
        path.write_text(text.replace(old, new, 1))

    def test_committed_lock_and_exact_inputs_are_read_only(self) -> None:
        before = {str(p.relative_to(self.root)): p.read_bytes() for p in self.root.rglob("*") if p.is_file() and ".git" not in p.parts}
        self.assertEqual(self.errors(), [])
        after = {str(p.relative_to(self.root)): p.read_bytes() for p in self.root.rglob("*") if p.is_file() and ".git" not in p.parts}
        self.assertEqual(after, before)

    def test_missing_lock_is_not_created(self) -> None:
        lock = self.root / "Cargo.lock"
        lock.unlink()
        self.assertTrue(self.errors())
        self.assertFalse(lock.exists())

    def test_symlink_lock_is_refused_without_following_it(self) -> None:
        lock = self.root / "Cargo.lock"
        original = lock.read_bytes()
        outside = self.root / "outside-lock"
        outside.write_bytes(original)
        lock.unlink()
        lock.symlink_to(outside)
        self.assertTrue(any("not a regular file" in x for x in self.errors()))
        self.assertEqual(outside.read_bytes(), original)

    def test_valid_comment_drift_is_refused_against_head(self) -> None:
        lock = self.root / "Cargo.lock"
        original = lock.read_bytes()
        lock.write_bytes(original + b"\n# unapproved working-tree drift\n")
        self.assertTrue(any("differs from the pinned source HEAD" in x for x in self.errors()))
        self.assertEqual(self.git("show", "HEAD:Cargo.lock"), original)

    def test_uncommitted_lock_cannot_replace_missing_git_lock(self) -> None:
        tree = self.git("mktree", data=b"").strip()
        commit = self.git("-c", "commit.gpgsign=false", "commit-tree", tree.decode(), data=b"no committed lock\n").strip()
        self.git("update-ref", "HEAD", commit.decode())
        self.assertTrue(any("committed ordinary file" in x for x in self.errors()))

    def test_floating_and_wrong_toolchain_versions_refuse(self) -> None:
        path = self.root / "rust-toolchain.toml"
        source = path.read_text()
        for value in ["stable", "beta", "nightly", "1.98", "1.98.0"]:
            with self.subTest(value=value):
                path.write_text(source.replace(TOOLCHAIN, value))
                self.assertTrue(any("toolchain must be exact" in x for x in self.errors()))
        path.write_text(source)

    def test_component_loss_and_duplicate_toml_refuse(self) -> None:
        path = self.root / "rust-toolchain.toml"
        source = path.read_text()
        path.write_text(source.replace('["rustfmt", "clippy"]', '["rustfmt"]'))
        self.assertTrue(any("retain rustfmt and clippy" in x for x in self.errors()))
        path.write_text(source + '\nchannel = "stable"\n')
        self.assertTrue(self.errors())

    def test_ambient_toolchain_cannot_override_source(self) -> None:
        with patch.dict(os.environ, {"RUSTUP_TOOLCHAIN": "stable"}):
            self.assertTrue(any("overrides the pinned toolchain" in x for x in self.errors()))

    def test_mutable_wrong_repository_and_dynamic_action_refuse(self) -> None:
        path = self.root / ".github/workflows/ci.yml"
        source = path.read_text()
        exact = "actions/checkout@" + ACTIONS["actions/checkout"]
        for value in ["actions/checkout@v4", "actions/checkout@" + "f" * 40, "other/checkout@" + ACTIONS["actions/checkout"], '"${{ inputs.action }}"', "actions/checkout@" + "a" * 39]:
            with self.subTest(value=value):
                path.write_text(source.replace(exact, value, 1))
                self.assertTrue(self.errors())
        path.write_text(source)

    def test_unsupported_quoted_flow_alias_and_folded_forms_refuse(self) -> None:
        path = self.root / ".github/workflows/ci.yml"
        source = path.read_text()
        exact = "uses: actions/checkout@" + ACTIONS["actions/checkout"]
        for value in ['"uses": "actions/checkout@v4"', '{uses: "actions/checkout@v4"}', 'uses: *hidden', 'uses: >\n          actions/checkout@v4']:
            with self.subTest(value=value):
                path.write_text(source.replace(exact, value, 1))
                self.assertTrue(any("unsupported" in x for x in self.errors()))
        path.write_text(source + '\n  hidden:\n    steps: [{"uses": "actions/checkout@v4"}]\n')
        self.assertTrue(any("unsupported" in x for x in self.errors()))

    def test_literal_quoted_action_value_keeps_immutable_identity(self) -> None:
        exact = "actions/checkout@" + ACTIONS["actions/checkout"]
        self.mutate_ci(exact, '"' + exact + '"')
        self.assertEqual(self.errors(), [])

    def test_ci_checkout_fetches_full_history_only_in_the_reviewed_form(self) -> None:
        path = self.root / ".github/workflows/ci.yml"
        source = path.read_text()
        action = "      - uses: actions/checkout@" + ACTIONS["actions/checkout"]
        reviewed = "        with:\n          fetch-depth: 0\n"
        self.assertEqual(source.count(reviewed), 1)
        for value in [
            "",
            "        with:\n          fetch-depth: 1\n",
            "        with:\n          fetch-depth: 0\n          ref: main\n",
            "        with:\n          fetch-tags: true\n",
        ]:
            with self.subTest(value=value):
                path.write_text(source.replace(reviewed, value, 1))
                self.assertTrue(any("critical step" in x for x in self.errors()))
        path.write_text(source)
        for name in ["dependency-audit.yml", "offline-build-kit.yml"]:
            with self.subTest(name=name):
                other = self.root / ".github/workflows" / name
                original = other.read_text()
                self.assertIn(action, original)
                lines = original.split("\n")
                index = next(i for i, line in enumerate(lines) if line.startswith(action))
                lines.insert(index + 1, reviewed.rstrip("\n"))
                other.write_text("\n".join(lines))
                self.assertTrue(any("critical step" in x for x in self.errors()))
                other.write_text(original)
        self.assertEqual(self.errors(), [])

    def test_ancestry_check_and_its_quality_gate_line_cannot_be_weakened(self) -> None:
        path = self.root / ".github/workflows/ci.yml"
        source = path.read_text()
        for old, new, gate in [
            ("--verify-git-ancestry HEAD", "--verify-git-ancestry HEAD~1", "Ancestry check"),
            ('          test "$ANCESTRY_CHECK" = success\n', "", "Quality gate"),
        ]:
            with self.subTest(gate=gate):
                self.assertIn(old, source)
                path.write_text(source.replace(old, new, 1))
                self.assertTrue(any(f"required {gate}" in x for x in self.errors()))
        start = source.index("      - name: Ancestry check\n")
        end = source.index("      - name: CLI smoke\n")
        path.write_text(source[:start] + source[end:])
        self.assertTrue(any("required Ancestry check" in x for x in self.errors()))

    def test_dependency_commands_must_be_locked(self) -> None:
        for name in ["ci.yml", "dependency-audit.yml", "offline-build-kit.yml"]:
            path = self.root / ".github/workflows" / name
            source = path.read_text()
            with self.subTest(name=name):
                path.write_text(source.replace("cargo fetch --locked", "cargo fetch", 1))
                self.assertTrue(any("requires --locked" in x for x in self.errors()))
                path.write_text(source)

    def test_automatic_generation_and_gate_omission_refuse(self) -> None:
        path = self.root / ".github/workflows/ci.yml"
        source = path.read_text()
        path.write_text(source.replace("cargo fetch --locked", "cargo generate-lockfile", 1))
        self.assertTrue(any("automatic lock generation" in x for x in self.errors()))
        path.write_text(source.replace("          test -f Cargo.lock\n", "", 1))
        self.assertTrue(any("first run step" in x for x in self.errors()))

    def test_real_workflow_missing_lock_gate_stops_before_cargo(self) -> None:
        for name in ["ci.yml", "dependency-audit.yml", "offline-build-kit.yml"]:
            _, runs = workflow_inputs((self.root / ".github/workflows" / name).read_text())
            self.assertEqual(runs[0], LOCK_GATE)
            directory = self.root / ("missing-" + name)
            directory.mkdir()
            marker = directory / "called"
            fake = directory / "cargo"
            fake.write_text('#!/bin/sh\nprintf called > "$MARKER"\n')
            fake.chmod(0o700)
            env = self.env.copy()
            env.update(PATH=str(directory) + ":" + env.get("PATH", ""), MARKER=str(marker))
            result = subprocess.run(["/bin/bash", "-e", "-c", runs[0] + "\ncargo generate-lockfile"], cwd=directory, env=env, capture_output=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertFalse(marker.exists())
            self.assertFalse((directory / "Cargo.lock").exists())

    def test_missing_workflow_is_not_ignored(self) -> None:
        (self.root / ".github/workflows/offline-build-kit.yml").unlink()
        self.assertTrue(any("workflow missing" in x for x in self.errors()))

    def test_offline_lock_digest_is_bound_to_committed_source(self) -> None:
        errors, info = inspect_tree(self.root)
        self.assertEqual(errors, [])
        info["rustc"] = {"release": TOOLCHAIN, "commit-hash": "a" * 40, "host": "fixture-linux"}
        kit = self.root / "kit"
        kit.mkdir()
        (kit / "Cargo.lock").write_bytes((self.root / "Cargo.lock").read_bytes())
        manifest = kit / "build-inputs.json"
        manifest.write_text(json.dumps(info))
        self.assertEqual(inspect_tree(self.root, kit=kit)[0], [])
        with (kit / "Cargo.lock").open("ab") as stream:
            stream.write(b"\n# package changed\n")
        self.assertTrue(any("offline Cargo.lock differs" in x for x in inspect_tree(self.root, kit=kit)[0]))

    def test_offline_source_schema_and_duplicate_keys_refuse(self) -> None:
        _, info = inspect_tree(self.root)
        info["rustc"] = {"release": TOOLCHAIN, "commit-hash": "a" * 40, "host": "fixture-linux"}
        kit = self.root / "kit"
        kit.mkdir()
        (kit / "Cargo.lock").write_bytes((self.root / "Cargo.lock").read_bytes())
        p = kit / "build-inputs.json"
        for key, value in [("source_sha", "f" * 40), ("toolchain", "stable"), ("schema_version", "other")]:
            changed = dict(info)
            changed[key] = value
            p.write_text(json.dumps(changed))
            self.assertTrue(inspect_tree(self.root, kit=kit)[0])
        p.write_text(json.dumps(info)[:-1] + ',"toolchain":"1.98.1"}')
        self.assertTrue(any("duplicate" in x for x in inspect_tree(self.root, kit=kit)[0]))
        p.write_text('[]')
        self.assertTrue(any("manifest shape" in x for x in inspect_tree(self.root, kit=kit)[0]))


    def test_missing_exact_runtime_is_refused_without_installing(self) -> None:
        original = subprocess.run
        calls = []
        def observed(argv, **kwargs):
            if argv[0] == "rustup":
                calls.append(argv)
                return subprocess.CompletedProcess(argv, 1, stdout="", stderr="fixture: toolchain not installed")
            return original(argv, **kwargs)
        with patch("check_build_inputs.subprocess.run", side_effect=observed):
            self.assertTrue(any("runtime not verified" in x for x in inspect_tree(self.root, runtime=True)[0]))
        self.assertEqual(calls, [["rustup", "run", TOOLCHAIN, "rustc", "--version", "--verbose"]])
        self.assertNotIn("--install", calls[0])

    def test_offline_compiler_identity_matches_runtime_not_only_version(self) -> None:
        _, info = inspect_tree(self.root)
        info["rustc"] = {"release": TOOLCHAIN, "commit-hash": "a" * 40, "host": "fixture-linux"}
        kit = self.root / "kit"
        kit.mkdir()
        (kit / "Cargo.lock").write_bytes((self.root / "Cargo.lock").read_bytes())
        (kit / "build-inputs.json").write_text(json.dumps(info))
        original = subprocess.run
        def observed(argv, **kwargs):
            if argv[0] == "rustup":
                stdout = f"rustc {TOOLCHAIN}\nrelease: {TOOLCHAIN}\ncommit-hash: {'b' * 40}\nhost: fixture-linux\n"
                return subprocess.CompletedProcess(argv, 0, stdout=stdout, stderr="")
            return original(argv, **kwargs)
        with patch("check_build_inputs.subprocess.run", side_effect=observed):
            self.assertTrue(any("identity differs" in x for x in inspect_tree(self.root, runtime=True, kit=kit)[0]))


    def test_extra_job_cannot_hide_behind_first_jobs_gate(self) -> None:
        p = self.root / ".github/workflows/ci.yml"
        p.write_text(p.read_text() + "\n  hidden:\n    steps:\n      - run: cargo build --locked\n")
        self.assertTrue(any("job structure" in x for x in self.errors()))

    def test_step_or_duplicate_toolchain_environment_is_not_a_pin(self) -> None:
        p = self.root / ".github/workflows/ci.yml"
        source = p.read_text()
        for value in ["      RUSTUP_TOOLCHAIN: stable\n", '      "RUSTUP_TOOLCHAIN": stable\n']:
            with self.subTest(value=value):
                p.write_text(source.replace("      RUSTUP_TOOLCHAIN: '1.98.1'\n", "      RUSTUP_TOOLCHAIN: '1.98.1'\n" + value, 1))
                self.assertTrue(any("toolchain override" in x for x in self.errors()))


    def test_root_fixed_inline_run_generation_is_enumerated_and_refused(self) -> None:
        p = self.root / ".github/workflows/ci.yml"
        p.write_text(p.read_text() + "      - run: cargo generate-lockfile\n")
        self.assertTrue(any("automatic lock generation" in x for x in self.errors()))

    def test_root_fixed_step_environment_override_is_refused(self) -> None:
        p = self.root / ".github/workflows/ci.yml"
        p.write_text(p.read_text() + "      - name: Override exact toolchain\n        env:\n          RUSTUP_TOOLCHAIN: stable\n        run: cargo check --locked\n")
        self.assertTrue(any("toolchain override" in x for x in self.errors()))

    def test_command_selectors_cannot_replace_exact_job_toolchain(self) -> None:
        p = self.root / ".github/workflows/ci.yml"
        source = p.read_text()
        for command in ["cargo +stable check --locked", "cargo +${TOOLCHAIN} check --locked", "rustup run stable cargo check --locked", "rustup run ${TOOLCHAIN} cargo check --locked", "RUSTUP_TOOLCHAIN=stable cargo check --locked"]:
            with self.subTest(command=command):
                p.write_text(source + "      - run: " + command + "\n")
                self.assertTrue(any("toolchain" in x for x in self.errors()))
        for command in ["cargo +1.98.1 check --locked", "rustup run 1.98.1 cargo check --locked"]:
            with self.subTest(command=command):
                p.write_text(source + "      - run: " + command + "\n")
                self.assertEqual(self.errors(), [])


    def test_flow_and_quoted_environment_cannot_hide_toolchain_override(self) -> None:
        p = self.root / ".github/workflows/ci.yml"
        source = p.read_text()
        for env in ["env: {RUSTUP_TOOLCHAIN: stable}", '"env": {RUSTUP_TOOLCHAIN: stable}']:
            with self.subTest(env=env):
                p.write_text(source + "      - name: Flow environment override\n        " + env + "\n        run: cargo check --locked\n")
                self.assertTrue(any("unsupported" in x for x in self.errors()))


    def test_staged_lock_comment_is_refused_at_first_gate_and_checker(self) -> None:
        lock = self.root / "Cargo.lock"
        with lock.open("ab") as stream:
            stream.write(b"\n# staged drift\n")
        self.git("add", "Cargo.lock")
        result = subprocess.run(["/bin/bash", "-e", "-c", LOCK_GATE], cwd=self.root, env=self.env, capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertTrue(any("differs from the pinned source HEAD" in x for x in self.errors()))


    def test_dependency_stages_keep_input_fetch_primary_order(self) -> None:
        self.assertEqual(self.errors(), [])
        for name in ["ci.yml", "dependency-audit.yml", "offline-build-kit.yml"]:
            with self.subTest(workflow=name):
                steps = _parse_workflow((self.root / ".github/workflows" / name).read_text())[1]
                self.assertEqual(steps[5], {"name": "Dependency register inputs", "id": "dependency_inputs", "run": "python3 scripts/check_dependency_register.py --input-only"})
                self.assertIn("cargo fetch --locked", steps[6]["run"].splitlines())
                self.assertEqual(steps[7], {"name": "Dependency primary evidence", "id": "dependency_primary", "run": "python3 scripts/check_dependency_register.py"})

    def test_dependency_stages_cannot_be_omitted_or_duplicated(self) -> None:
        self.assertEqual(self.errors(), [])
        for name in ["ci.yml", "dependency-audit.yml", "offline-build-kit.yml"]:
            path = self.root / ".github/workflows" / name
            source = path.read_text()
            for title, step_id, command in [("Dependency register inputs", "dependency_inputs", "python3 scripts/check_dependency_register.py --input-only"), ("Dependency primary evidence", "dependency_primary", "python3 scripts/check_dependency_register.py")]:
                block = f"      - name: {title}\n        id: {step_id}\n        run: {command}\n"
                self.assertEqual(source.count(block), 1)
                for replacement in ["", block + block]:
                    with self.subTest(workflow=name, title=title, duplicate=bool(replacement)):
                        path.write_text(source.replace(block, replacement, 1))
                        self.assertTrue(any("unsupported required " + title in error for error in self.errors()))
                path.write_text(source)

    def test_dependency_stages_cannot_be_skipped_or_nonblocking(self) -> None:
        self.assertEqual(self.errors(), [])
        for name in ["ci.yml", "dependency-audit.yml", "offline-build-kit.yml"]:
            path = self.root / ".github/workflows" / name
            source = path.read_text()
            for title, step_id in [("Dependency register inputs", "dependency_inputs"), ("Dependency primary evidence", "dependency_primary")]:
                for attribute in ["if: false", "continue-on-error: true"]:
                    with self.subTest(workflow=name, title=title, attribute=attribute):
                        marker = f"        id: {step_id}\n"
                        path.write_text(source.replace(marker, marker + "        " + attribute + "\n", 1))
                        self.assertTrue(any("unsupported required " + title in error for error in self.errors()))
                path.write_text(source)

    def test_dependency_primary_cannot_move_after_compilation(self) -> None:
        self.assertEqual(self.errors(), [])
        path = self.root / ".github/workflows/ci.yml"
        source = path.read_text()
        primary = "      - name: Dependency primary evidence\n        id: dependency_primary\n        run: python3 scripts/check_dependency_register.py\n"
        marker = "      - name: Tests\n"
        path.write_text(source.replace(primary, "", 1).replace(marker, primary + marker, 1))
        self.assertTrue(any("unsupported required Dependency primary evidence" in error for error in self.errors()))

    def test_quality_gate_requires_both_actual_dependency_outcomes(self) -> None:
        self.assertEqual(self.errors(), [])
        path = self.root / ".github/workflows/ci.yml"
        source = path.read_text()
        for step_id in ["dependency_inputs", "dependency_primary", "readme_badge_check"]:
            with self.subTest(step_id=step_id):
                old = "${{ steps." + step_id + ".outcome }}"
                self.assertEqual(source.count(old), 1)
                path.write_text(source.replace(old, "${{ steps.build_inputs.outcome }}", 1))
                self.assertTrue(any("unsupported required Quality gate" in error for error in self.errors()))
        path.write_text(source)

    def test_readme_badge_check_step_enforces_zero_machine_verified_occurrences(self) -> None:
        self.assertEqual(self.errors(), [])
        steps = _parse_workflow((self.root / ".github/workflows/ci.yml").read_text())[1]
        step = next(s for s in steps if s.get("id") == "readme_badge_check")
        self.assertEqual(step.get("continue-on-error"), "true")
        script = str(step["run"])

        def run_in(directory: Path) -> subprocess.CompletedProcess[str]:
            (directory / "out").mkdir(exist_ok=True)
            bin_dir = directory / ".bin"
            bin_dir.mkdir(exist_ok=True)
            py_shim = bin_dir / "python3"
            py_shim.write_text(f"#!/bin/sh\nexec {sys.executable} \"$@\"\n", encoding="utf-8")
            py_shim.chmod(0o700)
            env = self.env.copy()
            env["PATH"] = str(bin_dir) + ":" + env.get("PATH", "")
            return subprocess.run(
                ["/bin/bash", "-e", "-c", script],
                cwd=directory,
                env=env,
                capture_output=True,
                text=True,
            )

        # 1. Clean repository READMEs pass.
        clean = self.root / "readme-clean"
        (clean / "docs/sub").mkdir(parents=True)
        (clean / "README.md").write_text("badge: ledger-machine--generated\n", encoding="utf-8")
        (clean / "README.zh-CN.md").write_text("# 中文\n", encoding="utf-8")
        (clean / "docs/sub/README.md").write_text("# Nested\n", encoding="utf-8")
        res = run_in(clean)
        self.assertEqual(res.returncode, 0, (clean / "out/readme-badge-check.txt").read_text(encoding="utf-8"))
        self.assertIn("README_BADGE_CHECK_OK files=3 hits=0", (clean / "out/readme-badge-check.txt").read_text(encoding="utf-8"))

        # 2. Forbidden tokens across root, localized, and nested README*.md fail closed.
        for label, rel, content in (
            ("double_dash", "README.md", "badge/ledger-machine--verified-e65100\n"),
            ("single_dash", "README.md", "machine-verified ledger\n"),
            ("case_variant", "README.ja.md", "Machine-Verified badge\n"),
            ("nested_readme", "docs/sub/README.extra.md", "legacy machine--verified text\n"),
        ):
            with self.subTest(case=label):
                bad = self.root / ("readme-bad-" + label)
                (bad / "docs/sub").mkdir(parents=True)
                (bad / "README.md").write_text("badge: ledger-machine--generated\n", encoding="utf-8")
                (bad / rel).write_text(content, encoding="utf-8")
                res = run_in(bad)
                self.assertNotEqual(res.returncode, 0)
                self.assertIn("FORBIDDEN_README_BADGE:", (bad / "out/readme-badge-check.txt").read_text(encoding="utf-8"))

        # 3. Missing README.md fails closed.
        empty = self.root / "readme-empty"
        empty.mkdir()
        res = run_in(empty)
        self.assertNotEqual(res.returncode, 0)

        # 4. Live workspace README*.md files pass the exact CI step script.
        live = self.root / "readme-live"
        live.mkdir()
        for src in sorted(ROOT.rglob("README*.md")):
            if any(part in {".git", "target", "out"} for part in src.parts):
                continue
            dst = live / src.relative_to(ROOT)
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(src, dst)
        res = run_in(live)
        self.assertEqual(res.returncode, 0, (live / "out/readme-badge-check.txt").read_text(encoding="utf-8"))
        self.assertIn("hits=0", (live / "out/readme-badge-check.txt").read_text(encoding="utf-8"))

    def test_unreviewed_python_commands_are_still_refused(self) -> None:
        self.assertEqual(self.errors(), [])
        path = self.root / ".github/workflows/ci.yml"
        source = path.read_text()
        for command in ["python3 scripts/unreviewed.py", "python3 scripts/check_dependency_register.py", "python3 scripts/check_dependency_register.py --input-only"]:
            with self.subTest(command=command):
                path.write_text(source + "      - run: " + command + "\n")
                self.assertTrue(any("unsupported shell executable" in error for error in self.errors()))
        path.write_text(source)

    def test_dependency_audit_paths_cover_the_full_contract(self) -> None:
        required = {"governance/decisions.toml", "docs/dependency-register.json", "docs/dependency-license-inventory.json", "scripts/check_dependency_register.py", "scripts/test_check_dependency_register.py", "scripts/check_rustsec_gate.py", "scripts/test_check_rustsec_gate.py", "scripts/smoke_workspace.py", ".github/workflows/ci.yml", ".github/workflows/dependency-audit.yml", ".github/workflows/offline-build-kit.yml", "scripts/check_build_inputs.py", "scripts/test_check_build_inputs.py"}
        text = (self.root / ".github/workflows/dependency-audit.yml").read_text()
        path_sets = [set(ast.literal_eval(line.split(":", 1)[1].strip())) for line in text.splitlines() if line.strip().startswith("paths:")]
        self.assertEqual(len(path_sets), 2)
        for paths in path_sets:
            self.assertTrue(required.issubset(paths))
            self.assertTrue({"Cargo.lock", "Cargo.toml", "**/Cargo.toml"}.issubset(paths))

    def test_offline_pack_uses_selected_cache_and_copies_both_inventories(self) -> None:
        self.assertEqual(self.errors(), [])
        _, runs = workflow_inputs((self.root / ".github/workflows/offline-build-kit.yml").read_text())
        pack = next(run for run in runs if "kit/registry.tar.gz" in run)
        tools = self.root / "fake-tools"
        tools.mkdir()
        compiler = self.root / "fixture compiler"
        (compiler / "bin").mkdir(parents=True)
        (compiler / "bin/rustc").write_text("fixture compiler bytes\n")
        cache = self.root / "selected cargo home"
        (cache / "registry/cache/mirror").mkdir(parents=True)
        (cache / "registry/cache/mirror/selected.crate").write_bytes(b"selected cache bytes")
        docs = self.root / "docs"
        docs.mkdir(exist_ok=True)
        records = {"dependency-register.json": b'{"fixture":"register"}\n', "dependency-license-inventory.json": b'{"fixture":"inventory"}\n'}
        for name, data in records.items():
            (docs / name).write_bytes(data)
        scripts = {
            "rustup": '#!/bin/sh\nprintf "%s\\n" "$FIXTURE_RUSTC"\n',
            "rustc": '#!/bin/sh\nprintf "fixture compiler\\n"\n',
            "python3": '#!/bin/sh\nprintf "%s\\n" "$*" >> "$FIXTURE_PYTHON_LOG"\nprintf "{}\\n"\n',
            "sha256sum": "#!" + sys.executable + '\nimport hashlib,sys\nfrom pathlib import Path\nfor name in sys.argv[1:]:\n    print(hashlib.sha256(Path(name).read_bytes()).hexdigest() + "  " + name)\n',
        }
        for name, body in scripts.items():
            path = tools / name
            path.write_text(body)
            path.chmod(0o700)
        env = self.env.copy()
        env.update(PATH=str(tools) + ":" + env.get("PATH", ""), CARGO_HOME=str(cache), FIXTURE_RUSTC=str(compiler / "bin/rustc"), FIXTURE_PYTHON_LOG=str(self.root / "python-calls"))
        result = subprocess.run(["/bin/bash", "-e", "-c", pack], cwd=self.root, env=env, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        for name, data in records.items():
            self.assertEqual((self.root / "kit/docs" / name).read_bytes(), data)
            self.assertIn(hashlib.sha256(data).hexdigest() + "  kit/docs/" + name, (self.root / "kit/SHA256SUMS").read_text())
        with tarfile.open(self.root / "kit/registry.tar.gz", "r:gz") as archive:
            self.assertEqual(archive.extractfile("registry/cache/mirror/selected.crate").read(), b"selected cache bytes")
        self.assertEqual((self.root / "python-calls").read_text().splitlines(), ["scripts/check_build_inputs.py --check-runtime --json", "scripts/check_build_inputs.py --check-runtime --check-kit kit"])


    def test_non_rust_workflow_and_approved_register_are_required(self) -> None:
        self.assertEqual(self.errors(), [])
        workflow = self.root / ".github/workflows/non-rust-delivery.yml"
        original = workflow.read_bytes()
        workflow.unlink()
        self.assertTrue(self.errors())
        workflow.write_bytes(original)
        self.assertEqual(self.errors(), [])
        register = self.root / "docs/ci-egress-register.json"
        original_register = register.read_bytes()
        self.assertEqual(json.loads(original_register)["entries"], [])
        for entry in ({}, {"id": "new_sender", "confirmed": True}, {"id": "notify_merge", "workflow": ".github/workflows/ci.yml"}):
            with self.subTest(entry=entry):
                data = json.loads(original_register)
                data["entries"] = [entry]
                register.write_text(json.dumps(data))
                self.assertTrue(any("egress register" in error for error in self.errors()))
        register.unlink()
        self.assertTrue(self.errors())

    def test_removed_notify_workflow_cannot_be_re_added(self) -> None:
        self.assertEqual(self.errors(), [])
        workflow = self.root / ".github/workflows/notify-merge.yml"
        for text in (REMOVED_NOTIFY_WORKFLOW, "name: notify-merge\n"):
            with self.subTest(text=text):
                workflow.write_text(text)
                errors = self.errors()
                self.assertTrue(any("notify-merge.yml: unknown workflow" in error for error in errors), errors)
                self.assertTrue(any("unknown or missing workflow" in error for error in errors), errors)

    def test_unparsed_headers_and_unknown_workflow_cannot_hide_execution(self) -> None:
        self.assertEqual(self.errors(), [])
        path = self.root / ".github/workflows/ci.yml"
        original = path.read_text()
        for old, new in [
            ("  contents: read", "  contents: write"),
            ("    branches: [main]", "    branches: [other]"),
            ("    runs-on: ubuntu-latest", "    runs-on: self-hosted"),
            ("    timeout-minutes: 300", "    timeout-minutes: 300\n    container: unknown"),
        ]:
            with self.subTest(old=old):
                path.write_text(original.replace(old, new, 1))
                self.assertTrue(any("header" in error for error in self.errors()))
        path.write_text(original)
        hidden = self.root / ".github/workflows/unknown.yml"
        hidden.write_text(original)
        self.assertTrue(any("unknown" in error for error in self.errors()))

    def test_extra_egress_and_unknown_action_in_a_build_workflow_refuse(self) -> None:
        self.assertEqual(self.errors(), [])
        path = self.root / ".github/workflows/ci.yml"
        original = path.read_text()
        for extra in [
            "      - run: curl https://unapproved.invalid\n",
            "      - uses: other/send@" + "a" * 40 + "\n",
            "      - uses: actions/upload-artifact@" + ACTIONS["actions/upload-artifact"] + "\n        with:\n          name: extra\n          path: .git/\n",
        ]:
            path.write_text(original + extra)
            self.assertTrue(self.errors())


# Exact edits derived from independently frozen full R2 YAML inputs.
R3_FIXED_INPUTS = {'conditional_first_gate': {'sha256': '89da62fbc429911a151905054f94e0b7a46964abc7c4a95693aaa100e7ef317c', 'kind': 'new_supported_shape', 'edits': [('after', '      - name: Require committed lock\n', '        if: false\n')]}, 'dynamic_constant_executable': {'sha256': 'b555049533441060f73c02028cda26cb67cd32d04cd5aa09c4da270f3d84996f', 'kind': 'new_supported_shape', 'edits': [('append', "      - run: ${{ 'cargo' }} +stable check --locked\n", '')]}, 'dynamic_event_run': {'sha256': '68d49d8c31540fea969e0ee20acbb393cdd41c63bc6f0a70877e447f69258ced', 'kind': 'unsupported_dynamic_unexecuted', 'edits': [('append', '      - run: ${{ github.event.inputs.command }}\n', '')]}, 'explicit_run_key': {'sha256': 'bb6bd4ad1c2f8f7aa0cc2b22b213bd6e984cda054995c99edf5c55f191a374b9', 'kind': 'unsupported_structural_unexecuted', 'edits': [('append', '      - ? run\n        : cargo check\n', '')]}, 'explicit_uses_key': {'sha256': 'caa09808bcbeeb4019746ca1bbc446d31319a967979f63d475d705e54d186bbb', 'kind': 'unsupported_structural_unexecuted', 'edits': [('append', '      - ? uses\n        : actions/checkout@v4\n', '')]}, 'fake_locked_substitution': {'sha256': 'dc48782cc3ca857751f3bc2ba6009c9a667094d889555afb0e96df29227edefc', 'kind': 'new_supported_shape', 'edits': [('append', '      - run: cargo check $(echo --locked >/dev/null)\n', '')]}, 'input_shell_python': {'sha256': '743b853c1e1bf5ea3efb32002b321ccb58b13b903ff793dca629d32801b86eee', 'kind': 'new_supported_shape', 'edits': [('after', '        id: build_inputs\n', '        shell: python\n')]}, 'line_continued_unlocked': {'sha256': '2b774e4ef6469aa5ada2b83319518b077be6e73f10c374ac758f8f26c0109fd0', 'kind': 'new_supported_shape', 'edits': [('append', '      - run: |\n          cargo \\\n            check\n', '')]}, 'multi_job_alternative_indent': {'sha256': '7119f191e5ece99fc83e5e1d9fb583190fc367a89fb49570abb4123ff4d4d887', 'kind': 'new_supported_shape', 'edits': [('append', '\n  hidden:\n      runs-on: ubuntu-latest\n      steps:\n          - uses: actions/checkout@11d5960a326750d5838078e36cf38b85af677262\n          - run: cargo check --locked\n', '')]}, 'nonblocking_lock_and_input': {'sha256': '2241c784255abe2f70707093446966a286a517f641b27b0a23d3f30c3e5a7ed7', 'kind': 'new_supported_shape', 'edits': [('after', '      - name: Require committed lock\n', '        continue-on-error: true\n'), ('after', '        id: build_inputs\n', '        continue-on-error: true\n')]}, 'python_precondition_wrong': {'sha256': '6d2088391f6f0cc082bc38c69d186a38d556d5c8889d1b7c4d012fe361d33259', 'kind': 'new_supported_shape', 'edits': [('replace', "          python-version: '3.12'\n", "          python-version: '3.9'\n")]}, 'quoted_cargo_stable_block': {'sha256': 'bb581c4d7b5203fce0a968612fcd67f1a6929ef0556aa26480239a5ce1fe5c89', 'kind': 'new_supported_shape', 'edits': [('append', '      - run: |\n          "cargo" +stable check --locked\n', '')]}, 'quoted_cargo_unlocked_block': {'sha256': '9b3a786e72c1874957acbdae632fbd7798cd6f7d08eca197de378ca2150aab97', 'kind': 'new_supported_shape', 'edits': [('append', '      - run: |\n          "cargo" check\n', '')]}, 'quoted_rustup_stable_block': {'sha256': '8451a3a2ae66f70bfbd4d655fc73ac556a1c301dc3bbfd81f3a557f0b2aa9316', 'kind': 'new_supported_shape', 'edits': [('append', '      - run: |\n          "rustup" run stable cargo check --locked\n', '')]}, 'run_key_space_before_colon': {'sha256': 'c3ec00c0fc07a8f579c713dca3b4e7c4a9acf58e1bb8f433ed3894623d9a1e27', 'kind': 'new_supported_shape', 'edits': [('append', '      - run : cargo check\n', '')]}, 'skipped_toolchain_install': {'sha256': '22a25406c3a6cdc2d88e965cc0e27d4c42ddce6fcd6e8e3e9343116bf41db437', 'kind': 'new_supported_shape', 'edits': [('after', '      - name: Exact Rust toolchain\n', '        if: false\n')]}, 'valid_outer_yaml_quote_cargo': {'sha256': '7e253302342f9ba4635fb6508c40f5a31f02b86ba0e1ad0052f07c25f131bb25', 'kind': 'new_supported_shape', 'edits': [('append', '      - run: \'"cargo" +stable check --locked\'\n', '')]}, 'valid_outer_yaml_quote_rustup': {'sha256': '4a15ae9c309e255abac9228d295a04042c6cb03c422947475e96570c29750d44', 'kind': 'new_supported_shape', 'edits': [('append', '      - run: \'"rustup" run stable cargo check --locked\'\n', '')]}}


def _fixed_r3_case(case):
    def regression(self):
        path = self.root / ".github/workflows/ci.yml"
        text = path.read_text()
        for kind, old, new in case["edits"]:
            if kind == "append":
                text += old
            elif kind == "after":
                self.assertIn(old, text)
                text = text.replace(old, old + new, 1)
            else:
                self.assertIn(old, text)
                text = text.replace(old, new, 1)
        path.write_text(text)
        self.assertTrue(self.errors(), "independent frozen input must refuse")
    return regression


for _name, _case in R3_FIXED_INPUTS.items():
    setattr(BuildInputsTest, "test_r3_frozen_" + _name, _fixed_r3_case(_case))


# R4 single mutations reconstruct the four independently frozen healthy R3 inputs.
R4_STRUCTURE_CASES = {'global_defaults_shell': ('jobs:\n', 'defaults:\n  run:\n    shell: bash --noprofile --norc {0}\njobs:\n', 'unsupported workflow/job execution default'), 'quoted_job_defaults_shell': ('    timeout-minutes: 300\n', '    timeout-minutes: 300\n    "defaults":\n      run:\n        shell: bash --noprofile --norc {0}\n', 'unsupported workflow/job execution default'), 'drop_quality_gate': ('      - name: Quality gate\n        if: always()\n        env:\n          BUILD_INPUTS: ${{ steps.build_inputs.outcome }}\n          DEPENDENCY_INPUTS: ${{ steps.dependency_inputs.outcome }}\n          DEPENDENCY_PRIMARY: ${{ steps.dependency_primary.outcome }}\n          LOCKED_INPUTS: ${{ steps.locked_inputs.outcome }}\n          FORMAT: ${{ steps.format.outcome }}\n          CHECK: ${{ steps.check.outcome }}\n          TESTS: ${{ steps.tests.outcome }}\n          CLIPPY: ${{ steps.clippy.outcome }}\n          SMOKE_WORKSPACE: ${{ steps.smoke_workspace.outcome }}\n          SMOKE: ${{ steps.smoke.outcome }}\n          MCP_STDIO: ${{ steps.mcp_stdio.outcome }}\n          PYTHON_TESTS: ${{ steps.python_tests.outcome }}\n          STATISTICS_REFERENCE: ${{ steps.statistics_reference.outcome }}\n          MIGRATION_CHECKSUMS: ${{ steps.migration_checksums.outcome }}\n          V123_CHECK: ${{ steps.v123_check.outcome }}\n          LEDGER_DRIFT_CHECK: ${{ steps.ledger_drift_check.outcome }}\n          README_BADGE_CHECK: ${{ steps.readme_badge_check.outcome }}\n          ANCESTRY_CHECK: ${{ steps.ancestry_check.outcome }}\n          INVENTORY: ${{ steps.inventory.outcome }}\n          ARCHIVE: ${{ steps.archive.outcome }}\n        run: |\n          set -e\n          test "$BUILD_INPUTS" = success\n          test "$DEPENDENCY_INPUTS" = success\n          test "$DEPENDENCY_PRIMARY" = success\n          test "$LOCKED_INPUTS" = success\n          test "$FORMAT" = success\n          test "$CHECK" = success\n          test "$TESTS" = success\n          test "$CLIPPY" = success\n          test "$SMOKE_WORKSPACE" = success\n          test "$SMOKE" = success\n          test "$MCP_STDIO" = success\n          test "$PYTHON_TESTS" = success\n          test "$STATISTICS_REFERENCE" = success\n          test "$MIGRATION_CHECKSUMS" = success\n          test "$V123_CHECK" = success\n          test "$LEDGER_DRIFT_CHECK" = success\n          test "$README_BADGE_CHECK" = success\n          test "$ANCESTRY_CHECK" = success\n          test "$INVENTORY" = success\n          test "$ARCHIVE" = success\n', '', 'unsupported required Quality gate'), 'drop_workspace_smoke': ('      - name: Workspace smoke\n        id: smoke_workspace\n        continue-on-error: true\n        run: python3 scripts/smoke_workspace.py > out/smoke-workspace.txt 2>&1\n', '', 'unsupported required Workspace smoke'), 'drop_ledger_drift_check': ('      - name: Ledger drift check\n        id: ledger_drift_check\n        continue-on-error: true\n        run: |\n          python3 scripts/gen_ledger.py > out/ledger-drift.txt 2>&1\n          git diff --exit-code reports/generated-ledger.json docs/generated-ledger.md >> out/ledger-drift.txt 2>&1\n', '', 'unsupported required Ledger drift check'), 'drop_readme_badge_check': ('      - name: README badge check\n        id: readme_badge_check\n        continue-on-error: true\n        run: |\n          python3 - > out/readme-badge-check.txt 2>&1 <<\'PY\'\n          import re\n          from pathlib import Path\n\n          pattern = re.compile(r"machine--?verified", re.IGNORECASE)\n          files = sorted(\n              p for p in Path(".").rglob("README*.md")\n              if p.is_file() and not any(part in {".git", "target", "out"} for part in p.parts)\n          )\n          if not files or Path("README.md") not in files:\n              raise SystemExit(f"README badge check failed: expected README.md in scanned files, got {len(files)}")\n          hits = []\n          for path in files:\n              for lineno, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):\n                  if pattern.search(line):\n                      hits.append(f"{path}:{lineno}: {line.strip()}")\n          if hits:\n              for hit in hits:\n                  print(f"FORBIDDEN_README_BADGE: {hit}")\n              raise SystemExit(f"Found {len(hits)} forbidden machine-verified/machine--verified match(es) across {len(files)} README*.md files")\n          print(f"README_BADGE_CHECK_OK files={len(files)} hits=0")\n          PY\n', '', 'unsupported required README badge check')}


def _fixed_r4_case(case):
    def regression(self):
        self.assertEqual(self.errors(), [], "the current healthy baseline must pass")
        old, new, reason = case
        path = self.root / ".github/workflows/ci.yml"
        text = path.read_text()
        self.assertEqual(text.count(old), 1)
        path.write_text(text.replace(old, new, 1))
        self.assertTrue(any(reason in error for error in self.errors()))
    return regression


for _name, _case in R4_STRUCTURE_CASES.items():
    setattr(BuildInputsTest, "test_r4_current_" + _name, _fixed_r4_case(_case))


def _r4_quoted_positive(command):
    def regression(self):
        self.assertEqual(self.errors(), [])
        path = self.root / ".github/workflows/ci.yml"
        path.write_text(path.read_text() + "      - run: |\n          " + command + "\n")
        self.assertEqual(self.errors(), [])
    return regression


setattr(BuildInputsTest, "test_r4_current_pinned_quoted_cargo", _r4_quoted_positive('"cargo" +1.98.1 check --locked'))
setattr(BuildInputsTest, "test_r4_current_pinned_quoted_rustup", _r4_quoted_positive('"rustup" run 1.98.1 cargo check --locked'))


if __name__ == "__main__":
    unittest.main()
