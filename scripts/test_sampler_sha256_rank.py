#!/usr/bin/env python3
"""Unit, byte-exact golden, and CLI tests for rsia.sampler.sha256_rank.v1."""
from __future__ import annotations

import copy
import hashlib
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import sampler_sha256_rank as sampler  # noqa: E402

REPO_ROOT = SCRIPTS_DIR.parent
SCRIPT_PATH = SCRIPTS_DIR / "sampler_sha256_rank.py"
GOLDEN_PATH = REPO_ROOT / "tests" / "statistics" / "golden" / "sampler_sha256_rank_v1.json"


def _independent_rank_key(cluster_id: str, seed_dec: str, purpose: str) -> bytes:
    payload = (
        b"rsia.sampler.v1\x00"
        + purpose.encode("ascii")
        + b"\x00"
        + seed_dec.encode("ascii")
        + b"\x00"
        + cluster_id.encode("utf-8")
    )
    return hashlib.sha256(payload).digest()


def _independent_extra_key(repo_url: str, seed_dec: str) -> bytes:
    payload = (
        b"rsia.sampler.v1\x00extra\x00"
        + seed_dec.encode("ascii")
        + b"\x00"
        + repo_url.encode("utf-8")
    )
    return hashlib.sha256(payload).digest()


def _independent_arm_key(cluster_id: str, run_index: int, arm_name: str, seed_dec: str) -> bytes:
    payload = (
        b"rsia.sampler.v1\x00arm-order\x00"
        + seed_dec.encode("ascii")
        + b"\x00"
        + cluster_id.encode("utf-8")
        + b"\x00"
        + str(run_index).encode("ascii")
        + b"\x00"
        + arm_name.encode("utf-8")
    )
    return hashlib.sha256(payload).digest()


def _independent_pool_jcs(cluster_ids: list[str]) -> bytes:
    ordered = sorted(cluster_ids, key=lambda cid: cid.encode("utf-8"))
    return json.dumps(ordered, ensure_ascii=False, separators=(",", ":")).encode("utf-8")


class SamplerGoldenTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.golden_doc = sampler.loads_strict_json(GOLDEN_PATH.read_bytes())
        cls.vectors = cls.golden_doc["vectors"]

    def test_golden_vectors_byte_exact_equality(self) -> None:
        self.assertEqual(self.golden_doc["schema"], sampler.GOLDEN_SCHEMA)
        self.assertEqual(self.golden_doc["algorithm"], sampler.ALGORITHM)
        self.assertGreaterEqual(len(self.vectors), 20)

        ops_seen = set()
        stratified_shapes = set()
        for vec in self.vectors:
            vid = vec["id"]
            ops_seen.add(vec["operation"])
            with self.subTest(vector=vid):
                actual_obj, actual_pool_jcs = sampler.evaluate_golden_vector(vec)
                actual_bytes = sampler.jcs_bytes(actual_obj)
                expected_bytes = vec["expected_canonical_json"].encode("utf-8")
                self.assertEqual(actual_bytes, expected_bytes)
                self.assertEqual(actual_bytes, sampler.jcs_bytes(vec["expected"]))
                if actual_pool_jcs is not None:
                    self.assertEqual(actual_pool_jcs, vec["expected_pool_jcs"].encode("utf-8"))
                if vec["operation"] == "draw_stratified":
                    stratified_shapes.add((vec["input"]["count"], len(vec["input"]["repos"])))

        self.assertEqual(
            ops_seen,
            {
                "rank",
                "draw_unstratified",
                "draw_stratified",
                "order",
                "arm_order",
                "commit_pool",
                "commit_seed",
                "verify_seeds",
                "b0x_donors",
            },
        )
        self.assertTrue({(80, 4), (25, 2), (25, 3), (75, 4), (30, 4)}.issubset(stratified_shapes))

        summary = sampler.verify_golden_file(GOLDEN_PATH)
        self.assertEqual(summary["status"], "ok")
        self.assertEqual(summary["vectors_verified"], len(self.vectors))

    def test_independent_raw_sha256_formula_verification_on_all_vectors(self) -> None:
        for vec in self.vectors:
            op = vec["operation"]
            inp = vec["input"]
            exp = vec["expected"]
            with self.subTest(vector=vec["id"]):
                if op == "rank":
                    seed_dec = str(inp["seed"])
                    u = inp["purpose"]
                    expected_rows = sorted(
                        (
                            {
                                "cluster_id": cid,
                                "key_sha256": _independent_rank_key(cid, seed_dec, u).hex(),
                            }
                            for cid in inp["clusters"]
                        ),
                        key=lambda row: (bytes.fromhex(row["key_sha256"]), row["cluster_id"].encode("utf-8")),
                    )
                    self.assertEqual(exp["ranked"], expected_rows)
                elif op == "draw_unstratified":
                    seed_dec = str(inp["seed"])
                    u = inp["purpose"]
                    exposed = set(inp.get("exposed_ids") or [])
                    eligible = [cid for cid in inp["clusters"] if cid not in exposed]
                    ordered = sorted(
                        eligible,
                        key=lambda cid: (_independent_rank_key(cid, seed_dec, u), cid.encode("utf-8")),
                    )
                    drawn = ordered[: inp["count"]]
                    self.assertEqual(exp["clusters"], drawn)
                    self.assertEqual(exp["clusters_sha256"], hashlib.sha256(_independent_pool_jcs(drawn)).hexdigest())
                    if "exposed_ids" in inp:
                        self.assertEqual(
                            exp["exposure_set_sha256"],
                            hashlib.sha256(_independent_pool_jcs(inp["exposed_ids"])).hexdigest(),
                        )
                elif op == "draw_stratified":
                    seed_dec = str(inp["seed"])
                    u = inp["purpose"]
                    repos = list(inp["repos"])
                    exposed = set(inp.get("exposed_ids") or [])
                    extra_order = sorted(
                        repos,
                        key=lambda r: (_independent_extra_key(r, seed_dec), r.encode("utf-8")),
                    )
                    self.assertEqual(exp["extra_repo_order"], extra_order)
                    base, rem = divmod(inp["count"], len(repos))
                    combined = []
                    for idx, repo in enumerate(extra_order):
                        quota = base + (1 if idx < rem else 0)
                        self.assertEqual(exp["quotas"][repo], quota)
                        eligible = [cid for cid in inp["clusters_by_repo"][repo] if cid not in exposed]
                        ranked = sorted(
                            eligible,
                            key=lambda cid: (_independent_rank_key(cid, seed_dec, u), cid.encode("utf-8")),
                        )
                        chosen = ranked[:quota]
                        self.assertEqual(exp["per_repo"][repo], chosen)
                        combined.extend(chosen)
                    combined.sort(key=lambda cid: (_independent_rank_key(cid, seed_dec, u), cid.encode("utf-8")))
                    self.assertEqual(exp["clusters"], combined)
                    self.assertEqual(
                        exp["clusters_sha256"],
                        hashlib.sha256(_independent_pool_jcs(combined)).hexdigest(),
                    )
                elif op == "order":
                    seed_dec = str(inp["seed"])
                    ordered = sorted(
                        inp["clusters"],
                        key=lambda cid: (_independent_rank_key(cid, seed_dec, "order"), cid.encode("utf-8")),
                    )
                    self.assertEqual(exp["clusters"], ordered)
                elif op == "arm_order":
                    seed_dec = str(inp["seed"])
                    cid = inp["cluster_id"]
                    r = inp["run_index"]
                    ranked_arms = sorted(
                        inp["arms"],
                        key=lambda a: (_independent_arm_key(cid, r, a, seed_dec), a.encode("utf-8")),
                    )
                    self.assertEqual(exp["arms"], ranked_arms)
                    for row in exp["keys"]:
                        self.assertEqual(
                            row["key_sha256"],
                            _independent_arm_key(cid, r, row["arm"], seed_dec).hex(),
                        )
                elif op == "commit_pool":
                    raw_jcs = _independent_pool_jcs(inp["clusters"])
                    self.assertEqual(vec["expected_pool_jcs"].encode("utf-8"), raw_jcs)
                    self.assertEqual(exp["sha256"], hashlib.sha256(raw_jcs).hexdigest())
                elif op == "commit_seed":
                    self.assertEqual(exp["sha256"], hashlib.sha256(str(inp["seed"]).encode("utf-8")).hexdigest())
                elif op == "verify_seeds":
                    self.assertIs(exp["verified"], True)
                    self.assertEqual(
                        exp["sampler_seed_sha256"],
                        hashlib.sha256(inp["seeds"]["sampler_seed"].encode("utf-8")).hexdigest(),
                    )
                    self.assertEqual(
                        exp["signflip_seed_sha256"],
                        hashlib.sha256(inp["seeds"]["signflip_seed"].encode("utf-8")).hexdigest(),
                    )
                elif op == "b0x_donors":
                    seed_dec = str(inp["seed"])
                    ordered_pairs: list[tuple[str, str]] = []
                    max_count = 0
                    for repo in inp["holdout_repositories"]:
                        cids = sorted(
                            inp["clusters_by_repo"].get(repo, []),
                            key=lambda cid: (_independent_rank_key(cid, seed_dec, "b0x-donor"), cid.encode("utf-8")),
                        )
                        max_count = max(max_count, len(cids))
                        ordered_pairs.extend((cid, repo) for cid in cids)
                    total = len(ordered_pairs)
                    self.assertGreaterEqual(total, 2 * max_count)
                    self.assertEqual(exp["total_clusters"], total)
                    self.assertEqual(exp["max_repo_count"], max_count)
                    self.assertEqual(exp["ordered_list"], [cid for cid, _ in ordered_pairs])
                    for p, (cid, repo) in enumerate(ordered_pairs):
                        donor_cid, donor_repo = ordered_pairs[(p + max_count) % total]
                        self.assertNotEqual(cid, donor_cid)
                        self.assertNotEqual(repo, donor_repo)
                        self.assertEqual(
                            exp["donors"][p],
                            {
                                "cluster_id": cid,
                                "repo_url": repo,
                                "donor_cluster_id": donor_cid,
                                "donor_repo_url": donor_repo,
                            },
                        )

    def test_verify_golden_rejects_tampered_byte(self) -> None:
        tampered = copy.deepcopy(self.golden_doc)
        orig = tampered["vectors"][0]["expected_canonical_json"]
        tampered["vectors"][0]["expected_canonical_json"] = orig + " "
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "tampered.json"
            path.write_text(json.dumps(tampered, ensure_ascii=False), encoding="utf-8")
            with self.assertRaises(sampler.SamplerError):
                sampler.verify_golden_file(path)


class SamplerJcsAndValidationTests(unittest.TestCase):
    def test_rfc8785_jcs_object_key_utf16_order_vs_pool_utf8_order(self) -> None:
        # U+1F600 encodes in UTF-16 as 0xD83D 0xDE00 (< 0xE000),
        # whereas in UTF-8 it encodes as F0 9F 98 80 (> EE 80 80 for U+E000).
        astral = "\U0001f600"
        pua = "\ue000"
        self.assertLess(astral.encode("utf-16-be"), pua.encode("utf-16-be"))
        self.assertGreater(astral.encode("utf-8"), pua.encode("utf-8"))

        # RFC 8785 object keys sort by UTF-16 code units: astral before PUA.
        obj_jcs = sampler.jcs_dumps({pua: 1, astral: 2})
        self.assertEqual(obj_jcs, '{"\U0001f600":2,"\ue000":1}')

        # Pool commitments sort cluster IDs by UTF-8 byte order: PUA before astral.
        pool_jcs = sampler.commit_pool_jcs_bytes([astral, pua])
        self.assertEqual(pool_jcs, '["\ue000","\U0001f600"]'.encode("utf-8"))

    def test_rfc8785_jcs_escapes_and_numbers(self) -> None:
        text = '\x00\x07\x08\t\n\x0b\x0c\r\x1f"/\\\x7f\u2028\u2029中😀'
        encoded = sampler.jcs_dumps(text)
        self.assertEqual(
            encoded,
            '"\\u0000\\u0007\\b\\t\\n\\u000b\\f\\r\\u001f\\"/\\\\\x7f\u2028\u2029中😀"',
        )
        self.assertEqual(sampler.jcs_dumps(-0.0), "0")
        self.assertEqual(sampler.jcs_dumps(0.0), "0")
        self.assertEqual(sampler.jcs_dumps(1e20), "100000000000000000000")
        self.assertEqual(sampler.jcs_dumps(1e21), "1e+21")
        self.assertEqual(sampler.jcs_dumps(1e-6), "0.000001")
        self.assertEqual(sampler.jcs_dumps(1e-7), "1e-7")
        self.assertEqual(sampler.jcs_dumps(333333333.33333329), "333333333.3333333")
        for bad in (float("nan"), float("inf"), float("-inf"), "\ud800"):
            with self.assertRaises(sampler.SamplerError):
                sampler.jcs_dumps(bad)

    def test_strict_json_rejects_duplicates_and_non_finite(self) -> None:
        with self.assertRaises(sampler.SamplerError):
            sampler.loads_strict_json('{"a": 1, "a": 2}')
        for raw in ("NaN", "Infinity", "-Infinity"):
            with self.assertRaises(sampler.SamplerError):
                sampler.loads_strict_json(raw)

    def test_cluster_id_validation_edges(self) -> None:
        exact_128_ascii = "a" * 128
        exact_128_utf8 = "中" * 42 + "ab"
        self.assertEqual(len(exact_128_utf8.encode("utf-8")), 128)
        self.assertEqual(sampler.validate_cluster_id("x"), "x")
        self.assertEqual(sampler.validate_cluster_id(exact_128_ascii), exact_128_ascii)
        self.assertEqual(sampler.validate_cluster_id(exact_128_utf8), exact_128_utf8)

        too_long_ascii = "a" * 129
        too_long_utf8 = "中" * 43  # 43 code points, 129 UTF-8 bytes
        self.assertEqual(len(too_long_utf8.encode("utf-8")), 129)

        for bad in ("", too_long_ascii, too_long_utf8, "a\x00b", "\x00", "\ud800", 123, None, b"abc"):
            with self.subTest(bad=bad):
                with self.assertRaises(sampler.SamplerError):
                    sampler.validate_cluster_id(bad)

        with self.assertRaises(sampler.SamplerError):
            sampler.validate_cluster_ids(["dup", "dup"])
        with self.assertRaises(sampler.SamplerError):
            sampler.validate_cluster_ids("not-a-list")

    def test_seed_validation_edges(self) -> None:
        self.assertEqual(sampler.validate_seed(0), "0")
        self.assertEqual(sampler.validate_seed("0"), "0")
        self.assertEqual(sampler.validate_seed((1 << 64) - 1), "18446744073709551615")
        self.assertEqual(sampler.validate_seed("18446744073709551615"), "18446744073709551615")

        # Exact int and canonical string produce byte-identical outputs.
        self.assertEqual(
            sampler.jcs_bytes(sampler.rank_clusters(["c1", "c2"], 42, "pilot")),
            sampler.jcs_bytes(sampler.rank_clusters(["c1", "c2"], "42", "pilot")),
        )

        bad_seeds = [
            True,
            False,
            -1,
            "-1",
            "-0",
            "+1",
            "00",
            "01",
            " 1",
            "1 ",
            "1\n",
            "1_000",
            "0x10",
            "١٢٣",
            1 << 64,
            "18446744073709551616",
            "1" + "0" * 5000,
            1.5,
            None,
        ]
        for bad in bad_seeds:
            with self.subTest(bad=repr(bad)[:40]):
                with self.assertRaises(sampler.SamplerError):
                    sampler.validate_seed(bad)

        with self.assertRaises(sampler.SamplerError):
            sampler.validate_seed(42, require_str=True)

    def test_purpose_draw_count_run_index_repo_and_arm_validation(self) -> None:
        self.assertEqual(sampler.validate_purpose("p"), "p")
        self.assertEqual(sampler.validate_purpose("p" * 32), "p" * 32)
        for bad_u in ("", "p" * 33, "a\x00b", "目的", "café", 42, None):
            with self.subTest(bad_u=bad_u):
                with self.assertRaises(sampler.SamplerError):
                    sampler.validate_purpose(bad_u)

        for bad_m in (True, False, -1, 6, "3", 3.0):
            with self.subTest(bad_m=bad_m):
                with self.assertRaises(sampler.SamplerError):
                    sampler.validate_draw_count(bad_m, 5)

        for bad_r in (True, False, -1, "0", 0.0):
            with self.subTest(bad_r=bad_r):
                with self.assertRaises(sampler.SamplerError):
                    sampler.validate_run_index(bad_r)

        for bad_repo in ("", "https://example.org/\x00repo", "\ud800", 123):
            with self.assertRaises(sampler.SamplerError):
                sampler.validate_repo_url(bad_repo)

        for bad_arms in ([], ["A", "A"], [""], ["A\x00B"], "AB"):
            with self.assertRaises(sampler.SamplerError):
                sampler.validate_arms(bad_arms)

    def test_domain_separation_prevents_boundary_collisions(self) -> None:
        k1 = sampler.rank_key_bytes("bc", "1", "a")
        k2 = sampler.rank_key_bytes("c", "1", "ab")
        self.assertNotEqual(k1, k2)
        with self.assertRaises(sampler.SamplerError):
            sampler.rank_key_bytes("b\x00c", "1", "a")
        with self.assertRaises(sampler.SamplerError):
            sampler.extra_repo_key_bytes("r1\x00extra", "1")
        with self.assertRaises(sampler.SamplerError):
            sampler.arm_order_key_bytes("c1", 0, "A\x00B", "1")

    def test_stratified_draw_fail_closed_and_order_invariance(self) -> None:
        repos = ["https://example.org/r1.git", "https://example.org/r2.git"]
        by_repo = {
            repos[0]: ["r1-a", "r1-b", "r1-c", "r1-d"],
            repos[1]: ["r2-a", "r2-b", "r2-c", "r2-d"],
        }
        # Reversed repo and cluster input order yields byte-identical output.
        reversed_by_repo = {
            repos[1]: list(reversed(by_repo[repos[1]])),
            repos[0]: list(reversed(by_repo[repos[0]])),
        }
        out1 = sampler.jcs_bytes(sampler.draw_stratified(by_repo, "77", "pilot", 5, repos=repos))
        out2 = sampler.jcs_bytes(
            sampler.draw_stratified(reversed_by_repo, "77", "pilot", 5, repos=list(reversed(repos)))
        )
        self.assertEqual(out1, out2)

        # Insufficient per-repo quota fails closed even when total >= m.
        skewed = {
            repos[0]: ["r1-1", "r1-2", "r1-3", "r1-4", "r1-5"],
            repos[1]: ["r2-1"],
        }
        with self.assertRaises(sampler.SamplerError):
            sampler.draw_stratified(skewed, "77", "pilot", 4, repos=repos)

        # Exposure exclusion dropping a repo below quota fails closed.
        with self.assertRaises(sampler.SamplerError):
            sampler.draw_stratified(
                by_repo,
                "77",
                "main",
                6,
                repos=repos,
                exposed_ids=["r2-a", "r2-b"],
            )

        # Cross-repo duplicate cluster ID fails closed.
        with self.assertRaises(sampler.SamplerError):
            sampler.draw_stratified(
                {repos[0]: ["shared-id"], repos[1]: ["shared-id"]},
                "77",
                "pilot",
                1,
                repos=repos,
            )

        # Unregistered repo fails closed.
        with self.assertRaises(sampler.SamplerError):
            sampler.draw_stratified(
                {repos[0]: ["a"], "https://example.org/rogue.git": ["b"]},
                "77",
                "pilot",
                1,
                repos=repos,
            )

        # Empty repos fails closed.
        with self.assertRaises(sampler.SamplerError):
            sampler.draw_stratified({}, "77", "pilot", 0)
        with self.assertRaises(sampler.SamplerError):
            sampler.draw_stratified(by_repo, "77", "pilot", 0, repos=[])

    def test_exposure_filtering_and_deduplication(self) -> None:
        raw_ledger = [
            {"cluster_id": "c-02", "arm": "A", "run_index": 0},
            {"cluster_id": "c-02", "arm": "B0", "run_index": 0},
            {"cluster_id": "c-01", "arm": "A", "run_index": 1},
        ]
        deduped = sampler.collect_exposure_set(raw_ledger)
        self.assertEqual(deduped, ["c-01", "c-02"])

        remaining, excluded, digest = sampler.filter_exposed_clusters(
            {"r1": ["c-01", "c-03"], "r2": ["c-02"]},
            ["c-01", "c-02", "c-external"],
        )
        self.assertEqual(remaining, {"r1": ["c-03"], "r2": []})
        self.assertEqual(excluded, 2)
        self.assertEqual(digest, sampler.pool_digest(["c-01", "c-02", "c-external"]))

        # Duplicate exposed_ids rejected by default.
        with self.assertRaises(sampler.SamplerError):
            sampler.filter_exposed_clusters(["c-01", "c-02"], ["c-01", "c-01"])

        # Empty exposure set (initial run) emits excluded_count=0 and SHA-256("[]").
        empty_sha = hashlib.sha256(b"[]").hexdigest()
        res_empty = sampler.draw_stratified(
            {"r1": ["a1", "a2"], "r2": ["b1", "b2"]},
            "123",
            "main",
            2,
            exposed_ids=[],
        )
        self.assertEqual(res_empty["excluded_count"], 0)
        self.assertEqual(res_empty["exposure_set_sha256"], empty_sha)

    def test_verify_seeds_fail_closed_and_no_seed_leak(self) -> None:
        s1 = "9007199254740993123"
        s2 = "42"
        d1 = hashlib.sha256(s1.encode("utf-8")).hexdigest()
        d2 = hashlib.sha256(s2.encode("utf-8")).hexdigest()

        ok = sampler.verify_seeds(
            {"sampler_seed": s1, "signflip_seed": s2},
            expected_sampler_seed_sha256=d1,
            expected_signflip_seed_sha256=d2,
        )
        self.assertIs(ok["verified"], True)
        self.assertNotIn(s1, sampler.jcs_dumps(ok))

        # Wrong digest must fail closed without leaking plaintext seed.
        with self.assertRaises(sampler.SamplerError) as ctx:
            sampler.verify_seeds(
                {"sampler_seed": s1, "signflip_seed": s2},
                expected_sampler_seed_sha256="0" * 64,
                expected_signflip_seed_sha256=d2,
            )
        self.assertNotIn(s1, str(ctx.exception))

        # Integer seed values in seeds.json must be rejected (strings required).
        with self.assertRaises(sampler.SamplerError):
            sampler.verify_seeds(
                {"sampler_seed": 123, "signflip_seed": s2},
                expected_sampler_seed_sha256=hashlib.sha256(b"123").hexdigest(),
                expected_signflip_seed_sha256=d2,
            )

        # Extra/missing keys and uppercase hex rejected.
        with self.assertRaises(sampler.SamplerError):
            sampler.verify_seeds(
                {"sampler_seed": s1, "signflip_seed": s2, "extra": "0"},
                expected_sampler_seed_sha256=d1,
                expected_signflip_seed_sha256=d2,
            )
        with self.assertRaises(sampler.SamplerError):
            sampler.verify_seeds(
                {"sampler_seed": s1, "signflip_seed": s2},
                expected_sampler_seed_sha256=d1.upper(),
                expected_signflip_seed_sha256=d2,
            )

    def test_b0x_donors_invariants_and_fail_closed(self) -> None:
        repos = ["https://example.org/h1.git", "https://example.org/h2.git", "https://example.org/h3.git"]
        # |L| = 4, h = 2, one repo empty -> valid (|L| >= 2h).
        res = sampler.b0x_donors(
            repos,
            {repos[0]: ["a1", "a2"], repos[1]: ["b1", "b2"], repos[2]: []},
            "101",
        )
        self.assertEqual(res["total_clusters"], 4)
        self.assertEqual(res["max_repo_count"], 2)
        for row in res["donors"]:
            self.assertNotEqual(row["cluster_id"], row["donor_cluster_id"])
            self.assertNotEqual(row["repo_url"], row["donor_repo_url"])

        # Order of holdout_repositories controls list L segmentation.
        res_rev = sampler.b0x_donors(
            list(reversed(repos)),
            {repos[0]: ["a1", "a2"], repos[1]: ["b1", "b2"], repos[2]: []},
            "101",
        )
        self.assertNotEqual(res["ordered_list"], res_rev["ordered_list"])

        # |L| = 7 < 2h = 8 -> fail closed.
        with self.assertRaises(sampler.SamplerError):
            sampler.b0x_donors(
                repos,
                {repos[0]: ["a1", "a2", "a3", "a4"], repos[1]: ["b1", "b2"], repos[2]: ["c1"]},
                "101",
            )

        # Single non-empty repo (|L| = 3 < 2h = 6) -> fail closed.
        with self.assertRaises(sampler.SamplerError):
            sampler.b0x_donors(
                repos,
                {repos[0]: ["a1", "a2", "a3"], repos[1]: [], repos[2]: []},
                "101",
            )

        # Zero valid clusters -> fail closed.
        with self.assertRaises(sampler.SamplerError):
            sampler.b0x_donors(repos, {repos[0]: [], repos[1]: [], repos[2]: []}, "101")


class SamplerCliTests(unittest.TestCase):
    def _run_cli(self, *args: str, stdin_bytes: bytes | None = None) -> subprocess.CompletedProcess[bytes]:
        return subprocess.run(
            [sys.executable, str(SCRIPT_PATH), *args],
            input=stdin_bytes,
            capture_output=True,
            check=False,
        )

    def test_cli_round_trips_match_golden_bytes_exact(self) -> None:
        doc = sampler.loads_strict_json(GOLDEN_PATH.read_bytes())
        by_id = {vec["id"]: vec for vec in doc["vectors"]}

        # 1. verify-golden
        proc = self._run_cli("verify-golden")
        self.assertEqual(proc.returncode, 0, proc.stderr.decode("utf-8", errors="replace"))
        parsed = sampler.loads_strict_json(proc.stdout)
        self.assertEqual(parsed["status"], "ok")
        self.assertEqual(parsed["vectors_verified"], len(doc["vectors"]))

        # 2. Subcommands via --input - (stdin) byte-for-byte against golden canonical JSON + '\n'
        cli_map = [
            ("rank", "rank_basic_ascii_and_utf8"),
            ("draw", "draw_unstratified_regrade_10_of_20"),
            ("draw", "draw_stratified_75_of_4_remainder"),
            ("order", "order_clusters_execution"),
            ("arm-order", "arm_order_four_arms_r2_max_u64"),
            ("commit-pool", "commit_pool_jcs_escapes_and_utf8_order"),
            ("commit-seed", "commit_seed_max_u64"),
            ("verify-seeds", "verify_seeds_valid_pair"),
            ("b0x-donors", "b0x_donors_unbalanced_tight_boundary"),
        ]
        for subcmd, vec_id in cli_map:
            vec = by_id[vec_id]
            payload = dict(vec["input"])
            if vec["operation"] == "draw_unstratified":
                payload["mode"] = "unstratified"
            elif vec["operation"] == "draw_stratified":
                payload["mode"] = "stratified"
            with self.subTest(subcmd=subcmd, vec_id=vec_id):
                proc = self._run_cli(subcmd, "--input", "-", stdin_bytes=json.dumps(payload).encode("utf-8"))
                self.assertEqual(proc.returncode, 0, proc.stderr.decode("utf-8", errors="replace"))
                self.assertEqual(proc.stdout, vec["expected_canonical_json"].encode("utf-8") + b"\n")

    def test_cli_flag_modes_and_cluster_pool_schema(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            pool_obj = {
                "schema": "rsia.cluster_pool.v1",
                "pool_id": "pool-holdout-test",
                "kind": "holdout",
                "clusters": [
                    {"cluster_id": "h1-c1", "repo_url": "https://example.org/h1.git"},
                    {"cluster_id": "h1-c2", "repo_url": "https://example.org/h1.git"},
                    {"cluster_id": "h2-c1", "repo_url": "https://example.org/h2.git"},
                    {"cluster_id": "h2-c2", "repo_url": "https://example.org/h2.git"},
                ],
            }
            pool_path = root / "pool.json"
            pool_path.write_text(json.dumps(pool_obj), encoding="utf-8")

            repos_path = root / "repos.json"
            repos_path.write_text(
                json.dumps(
                    [
                        {"repo_url": "https://example.org/h1.git", "base_commit": "1" * 40},
                        {"repo_url": "https://example.org/h2.git", "base_commit": "2" * 40},
                    ]
                ),
                encoding="utf-8",
            )

            exposure_path = root / "exposure.json"
            exposure_path.write_text(
                json.dumps(
                    [
                        {"cluster_id": "h1-c2", "arm": "A", "run_index": 0},
                        {"cluster_id": "h1-c2", "arm": "B0", "run_index": 0},
                    ]
                ),
                encoding="utf-8",
            )

            # Stratified draw with cluster_pool.v1 + repos objects + deduplicated exposure ledger
            proc = self._run_cli(
                "draw",
                "--seed",
                "12345",
                "--purpose",
                "main",
                "--count",
                "2",
                "--pool",
                str(pool_path),
                "--repos-file",
                str(repos_path),
                "--exclude-file",
                str(exposure_path),
                "--deduplicate-exposure",
            )
            self.assertEqual(proc.returncode, 0, proc.stderr.decode("utf-8", errors="replace"))
            out = sampler.loads_strict_json(proc.stdout)
            self.assertEqual(out["mode"], "stratified")
            self.assertEqual(out["excluded_count"], 1)
            self.assertEqual(out["per_repo"]["https://example.org/h1.git"], ["h1-c1"])
            self.assertNotIn("h1-c2", out["clusters"])

            # Unstratified draw on cluster_pool.v1 using --unstratified
            proc_un = self._run_cli(
                "draw",
                "--seed",
                "12345",
                "--purpose",
                "regrade",
                "--count",
                "2",
                "--pool",
                str(pool_path),
                "--unstratified",
            )
            self.assertEqual(proc_un.returncode, 0, proc_un.stderr.decode("utf-8", errors="replace"))
            out_un = sampler.loads_strict_json(proc_un.stdout)
            self.assertEqual(out_un["mode"], "unstratified")
            self.assertEqual(len(out_un["clusters"]), 2)

            # commit-pool on cluster_pool.v1 and on deduplicated exposure ledger
            proc_cp = self._run_cli("commit-pool", "--input", str(pool_path))
            self.assertEqual(proc_cp.returncode, 0, proc_cp.stderr.decode("utf-8", errors="replace"))
            self.assertEqual(
                sampler.loads_strict_json(proc_cp.stdout)["sha256"],
                sampler.pool_digest(["h1-c1", "h1-c2", "h2-c1", "h2-c2"]),
            )
            proc_exp = self._run_cli("commit-pool", "--input", str(exposure_path), "--deduplicate-exposure")
            self.assertEqual(proc_exp.returncode, 0, proc_exp.stderr.decode("utf-8", errors="replace"))
            self.assertEqual(
                sampler.loads_strict_json(proc_exp.stdout)["sha256"],
                sampler.pool_digest(["h1-c2"]),
            )

            # verify-seeds with --registration
            seeds_path = root / "seeds.json"
            seeds_path.write_text(
                json.dumps({"sampler_seed": "111", "signflip_seed": "222"}),
                encoding="utf-8",
            )
            reg_path = root / "reg.json"
            reg_path.write_text(
                json.dumps(
                    {
                        "sampler_commitment": {
                            "algorithm": sampler.ALGORITHM,
                            "seed_sha256": hashlib.sha256(b"111").hexdigest(),
                        },
                        "signflip_seed_sha256": hashlib.sha256(b"222").hexdigest(),
                    }
                ),
                encoding="utf-8",
            )
            proc_vs = self._run_cli("verify-seeds", "--seeds-file", str(seeds_path), "--registration", str(reg_path))
            self.assertEqual(proc_vs.returncode, 0, proc_vs.stderr.decode("utf-8", errors="replace"))
            self.assertIs(sampler.loads_strict_json(proc_vs.stdout)["verified"], True)

            # Flag modes for rank, order, arm-order, and b0x-donors
            proc_rank = self._run_cli("rank", "--seed", "7", "--purpose", "pilot", "--cluster", "c1", "--cluster", "c2")
            self.assertEqual(proc_rank.returncode, 0, proc_rank.stderr.decode("utf-8", errors="replace"))
            self.assertEqual(len(sampler.loads_strict_json(proc_rank.stdout)["ranked"]), 2)

            proc_ord = self._run_cli("order", "--seed", "7", "--clusters-file", str(pool_path))
            self.assertEqual(proc_ord.returncode, 0, proc_ord.stderr.decode("utf-8", errors="replace"))
            self.assertEqual(len(sampler.loads_strict_json(proc_ord.stdout)["clusters"]), 4)

            proc_arm = self._run_cli(
                "arm-order",
                "--seed",
                "7",
                "--cluster-id",
                "h1-c1",
                "--run-index",
                "0",
                "--arm",
                "no_mem_matched",
                "--arm",
                "mem_min",
            )
            self.assertEqual(proc_arm.returncode, 0, proc_arm.stderr.decode("utf-8", errors="replace"))
            self.assertEqual(set(sampler.loads_strict_json(proc_arm.stdout)["arms"]), {"no_mem_matched", "mem_min"})

            proc_b0x = self._run_cli(
                "b0x-donors",
                "--seed",
                "7",
                "--repos-file",
                str(repos_path),
                "--clusters-file",
                str(pool_path),
            )
            self.assertEqual(proc_b0x.returncode, 0, proc_b0x.stderr.decode("utf-8", errors="replace"))
            self.assertEqual(sampler.loads_strict_json(proc_b0x.stdout)["total_clusters"], 4)

            # Fail-closed CLI exit code on invalid seed, mismatched digest, and impossible b0x-donors
            proc_bad_seed = self._run_cli("commit-seed", "--seed", "01")
            self.assertNotEqual(proc_bad_seed.returncode, 0)
            proc_bad_b0x = self._run_cli(
                "b0x-donors",
                "--input",
                "-",
                stdin_bytes=json.dumps(
                    {
                        "holdout_repositories": ["r1", "r2"],
                        "clusters_by_repo": {"r1": ["a1", "a2", "a3"], "r2": ["b1"]},
                        "seed": "7",
                    }
                ).encode("utf-8"),
            )
            self.assertNotEqual(proc_bad_b0x.returncode, 0)
            proc_bad_vs = self._run_cli(
                "verify-seeds",
                "--seeds-file",
                str(seeds_path),
                "--sampler-seed-sha256",
                "0" * 64,
                "--signflip-seed-sha256",
                hashlib.sha256(b"222").hexdigest(),
            )
            self.assertNotEqual(proc_bad_vs.returncode, 0)


if __name__ == "__main__":
    unittest.main()
