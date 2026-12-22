"""Unit, golden, simulation, and contract tests for rsia.signflip_descriptive.v1."""
from __future__ import annotations

from decimal import Decimal
from fractions import Fraction
import itertools
import json
import math
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import signflip_descriptive as sd

REPO_ROOT = Path(__file__).resolve().parents[1]
GOLDEN_PATH = REPO_ROOT / "tests/statistics/golden/signflip_descriptive_v1.json"
SCRIPT_PATH = REPO_ROOT / "scripts/signflip_descriptive.py"
FORBIDDEN_KEYS_LOWER = frozenset(("lcb", "ucb"))


def _collect_all_keys(obj: object) -> set[str]:
    keys: set[str] = set()
    if isinstance(obj, dict):
        for k, v in obj.items():
            keys.add(str(k))
            keys.update(_collect_all_keys(v))
    elif isinstance(obj, list):
        for item in obj:
            keys.update(_collect_all_keys(item))
    return keys


def _naive_bruteforce_signflip(clusters: list[dict[str, object]]) -> tuple[Fraction, int, Fraction]:
    valid = [c for c in clusters if c.get("valid", True) and not c.get("invalid_reason")]
    by_repo: dict[str, list[Fraction]] = {}
    for c in valid:
        by_repo.setdefault(str(c["repo"]), []).append(sd.parse_exact_fraction(c["d"]))
    active_repos = len(by_repo)
    weighted: list[Fraction] = []
    for repo in sorted(by_repo):
        ds = by_repo[repo]
        n_s = len(ds)
        for d in ds:
            weighted.append(d / Fraction(active_repos * n_s, 1))
    t_obs = sum(weighted, Fraction(0, 1))
    nz = [x for x in weighted if x != 0]
    m = len(nz)
    if m == 0:
        return t_obs, 0, Fraction(1, 1)
    ge = 0
    for signs in itertools.product((-1, 1), repeat=m):
        if sum((s * x for s, x in zip(signs, nz)), Fraction(0, 1)) >= t_obs:
            ge += 1
    return t_obs, m, Fraction(ge, 1 << m)


def _reference_bit_by_bit_mc(
    clusters: list[dict[str, object]], seed: int, replicates: int
) -> tuple[Fraction, int, Fraction, int]:
    valid = [c for c in clusters if c.get("valid", True) and not c.get("invalid_reason")]
    valid.sort(key=lambda c: (str(c["repo"]), str(c["cluster_id"])))
    by_repo: dict[str, list[Fraction]] = {}
    for c in valid:
        by_repo.setdefault(str(c["repo"]), []).append(sd.parse_exact_fraction(c["d"]))
    active_repos = len(by_repo)
    weighted: list[Fraction] = []
    for repo in sorted(by_repo):
        ds = by_repo[repo]
        n_s = len(ds)
        for d in ds:
            weighted.append(d / Fraction(active_repos * n_s, 1))
    t_obs = sum(weighted, Fraction(0, 1))
    nz = [x for x in weighted if x != 0]
    m = len(nz)
    rng = sd.SplitMix64(sd._derive_stream_seed(seed, "signflip_mc"))
    n_words = (m + 63) // 64
    ge = 0
    for _ in range(replicates):
        words = [rng.next_u64() for _ in range(n_words)]
        total = Fraction(0, 1)
        for idx, x in enumerate(nz):
            bit = (words[idx // 64] >> (idx % 64)) & 1
            total += x if bit else -x
        if total >= t_obs:
            ge += 1
    return t_obs, m, Fraction(1 + ge, 1 + replicates), ge


class SignFlipDescriptiveTests(unittest.TestCase):
    def test_golden_vectors_exact_fraction_equality(self) -> None:
        ok, errors = sd.verify_golden_file(GOLDEN_PATH)
        self.assertTrue(ok, f"Golden verification failed: {errors}")

        golden = sd.loads_strict_json(GOLDEN_PATH.read_bytes())
        self.assertEqual(golden["schema"], sd.GOLDEN_SCHEMA)
        self.assertEqual(golden["version"], sd.VERSION)
        self.assertGreaterEqual(len(golden["vectors"]), 10)

        for vec in golden["vectors"]:
            with self.subTest(vector=vec["name"]):
                res = sd.signflip_descriptive(
                    vec["clusters"],
                    seed=vec["seed"],
                    mc_replicates=vec["mc_replicates"],
                    bootstrap_replicates=vec["bootstrap_replicates"],
                )
                exp = vec["expected"]
                self.assertEqual(Fraction(res["T"]["exact"]), Fraction(exp["T_exact"]))
                self.assertEqual(Fraction(res["point_estimate"]["exact"]), Fraction(exp["T_exact"]))
                self.assertEqual(Fraction(res["p"]["exact"]), Fraction(exp["p_exact"]))
                self.assertEqual(res["m"], exp["m"])
                self.assertEqual(res["calculation_method"], exp["calculation_method"])
                self.assertEqual(res["ge_count"], exp["ge_count"])
                self.assertEqual(res["flips_evaluated"], exp["flips_evaluated"])
                self.assertEqual(res["active_repos"], exp["active_repos"])
                self.assertEqual(res["valid_clusters"], exp["valid_clusters"])
                self.assertEqual(
                    Fraction(res["bootstrap_ci_95"]["lower"]["exact"]),
                    Fraction(exp["bootstrap_ci_95_lower_exact"]),
                )
                self.assertEqual(
                    Fraction(res["bootstrap_ci_95"]["upper"]["exact"]),
                    Fraction(exp["bootstrap_ci_95_upper_exact"]),
                )

    def test_exact_enumeration_matches_bruteforce(self) -> None:
        datasets = [
            # m=1 positive and negative
            [{"repo": "r1", "cluster_id": "c1", "d": "1/3"}],
            [{"repo": "r1", "cluster_id": "c1", "d": "-2/3"}],
            # Unequal repo counts + zeros + rational denominators
            [
                {"repo": "r1", "cluster_id": "c1", "d": "1/7"},
                {"repo": "r2", "cluster_id": "c2", "d": "2/3"},
                {"repo": "r2", "cluster_id": "c3", "d": "-1/3"},
                {"repo": "r2", "cluster_id": "c4", "d": "0"},
                {"repo": "r3", "cluster_id": "c5", "d": "-1/5"},
                {"repo": "r3", "cluster_id": "c6", "d": "4/5"},
            ],
            # m=12 with ties and 4 repos of unequal sizes (1, 2, 4, 5)
            [
                {"repo": "r1", "cluster_id": "c01", "d": "1/3"},
                {"repo": "r2", "cluster_id": "c02", "d": "-1/3"},
                {"repo": "r2", "cluster_id": "c03", "d": "2/3"},
                {"repo": "r3", "cluster_id": "c04", "d": "1/3"},
                {"repo": "r3", "cluster_id": "c05", "d": "-2/3"},
                {"repo": "r3", "cluster_id": "c06", "d": "1"},
                {"repo": "r3", "cluster_id": "c07", "d": "-1/3"},
                {"repo": "r4", "cluster_id": "c08", "d": "2/3"},
                {"repo": "r4", "cluster_id": "c09", "d": "-1"},
                {"repo": "r4", "cluster_id": "c10", "d": "1/3"},
                {"repo": "r4", "cluster_id": "c11", "d": "1/3"},
                {"repo": "r4", "cluster_id": "c12", "d": "-1/3"},
            ],
        ]
        for idx, clusters in enumerate(datasets):
            with self.subTest(case=idx):
                t_exp, m_exp, p_exp = _naive_bruteforce_signflip(clusters)
                core = sd.compute_signflip_test(clusters, seed=123)
                self.assertEqual(core.calculation_method, "exact_enum")
                self.assertEqual(core.statistic_t, t_exp)
                self.assertEqual(core.m, m_exp)
                self.assertEqual(core.p_value, p_exp)

    def test_monte_carlo_lut_matches_bit_by_bit_reference(self) -> None:
        # Exercise 1-word, exact 64-bit boundary, 2-word, and 3-word bit streams.
        palette = ["1/3", "-1/3", "2/3", "-2/3", "1", "-1"]
        for m_val in (21, 25, 64, 65, 80, 130):
            clusters = [
                {
                    "repo": f"repo-{(i % 4) + 1}",
                    "cluster_id": f"c{i:03d}",
                    "d": palette[(i * 5 + 1) % len(palette)],
                }
                for i in range(m_val)
            ]
            seed = 7000 + m_val
            replicates = 250
            with self.subTest(m=m_val):
                t_ref, m_ref, p_ref, ge_ref = _reference_bit_by_bit_mc(
                    clusters, seed, replicates
                )
                core = sd.compute_signflip_test(
                    clusters, seed=seed, mc_replicates=replicates
                )
                self.assertEqual(core.calculation_method, "monte_carlo")
                self.assertEqual(core.statistic_t, t_ref)
                self.assertEqual(core.m, m_ref)
                self.assertEqual(core.ge_count, ge_ref)
                self.assertEqual(core.p_value, p_ref)

    def test_null_effect_simulation_2000_exact_enum(self) -> None:
        # 2,000 symmetric null datasets across 4 unequal-sized repos (total N=16, m<=16).
        rng = sd.SplitMix64(0x51A1_0001)
        alpha = Fraction(1, 20)
        magnitudes = (Fraction(0, 1), Fraction(1, 3), Fraction(2, 3), Fraction(1, 1))
        repo_sizes = (("r1", 3), ("r2", 4), ("r3", 4), ("r4", 5))
        datasets = 2_000
        rejections = 0

        for _ in range(datasets):
            clusters: list[sd.ClusterRecord] = []
            cid_idx = 0
            for repo_name, n_s in repo_sizes:
                for _ in range(n_s):
                    mag = magnitudes[rng.randbelow(len(magnitudes))]
                    sign = 1 if (rng.next_u64() & 1) else -1
                    clusters.append(
                        sd.ClusterRecord(
                            repo=repo_name,
                            cluster_id=f"c{cid_idx:02d}",
                            d=mag * sign,
                        )
                    )
                    cid_idx += 1
            core = sd.compute_signflip_test(clusters, seed=42)
            self.assertEqual(core.calculation_method, "exact_enum")
            if core.p_value < alpha:
                rejections += 1

        rate = rejections / datasets
        self.assertLessEqual(rate, 0.0626, f"exact_enum null rejection rate too high: {rate:.4f}")
        self.assertGreater(rejections, 40, f"unexpectedly tiny rejection count: {rejections}")

    def test_null_effect_simulation_2000_monte_carlo(self) -> None:
        # 2,000 symmetric null datasets with m=24 (>20) exercising fixed-seed MC B=10,000.
        rng = sd.SplitMix64(0x51A1_0002)
        alpha = Fraction(1, 20)
        magnitudes = (Fraction(1, 3), Fraction(2, 3), Fraction(1, 1))
        datasets = 2_000
        rejections = 0

        for ds_idx in range(datasets):
            clusters = [
                sd.ClusterRecord(
                    repo=f"r{(i % 4) + 1}",
                    cluster_id=f"c{i:02d}",
                    d=magnitudes[rng.randbelow(len(magnitudes))]
                    * (1 if (rng.next_u64() & 1) else -1),
                )
                for i in range(24)
            ]
            core = sd.compute_signflip_test(
                clusters, seed=10_000 + ds_idx, mc_replicates=sd.DEFAULT_MC_REPLICATES
            )
            self.assertEqual(core.calculation_method, "monte_carlo")
            self.assertEqual(core.m, 24)
            if core.p_value < alpha:
                rejections += 1

        rate = rejections / datasets
        self.assertLessEqual(rate, 0.0626, f"monte_carlo null rejection rate too high: {rate:.4f}")
        self.assertGreater(rejections, 40, f"unexpectedly tiny MC rejection count: {rejections}")

    def test_degenerate_all_zero_clusters(self) -> None:
        for n_clusters in (1, 2, 5, 20, 80):
            clusters = [
                {"repo": f"repo-{(i % 4) + 1}", "cluster_id": f"z{i:02d}", "d": "0"}
                for i in range(n_clusters)
            ]
            with self.subTest(n=n_clusters):
                res = sd.signflip_descriptive(clusters, seed=0)
                self.assertEqual(Fraction(res["T"]["exact"]), Fraction(0, 1))
                self.assertEqual(res["m"], 0)
                self.assertEqual(Fraction(res["p"]["exact"]), Fraction(1, 1))
                self.assertEqual(res["calculation_method"], "exact_enum")
                self.assertEqual(res["flips_evaluated"], 1)
                self.assertEqual(res["ge_count"], 1)
                self.assertEqual(
                    Fraction(res["bootstrap_ci_95"]["lower"]["exact"]), Fraction(0, 1)
                )
                self.assertEqual(
                    Fraction(res["bootstrap_ci_95"]["upper"]["exact"]), Fraction(0, 1)
                )
                self.assertIsNone(res["d_sample_skewness"]["value"])

    def test_degenerate_equal_positive_and_negative_m_le_20(self) -> None:
        for m in (1, 2, 3, 5, 8, 12, 16, 20):
            clusters = [
                {"repo": f"repo-{(i % 3) + 1}", "cluster_id": f"p{i:02d}", "d": "1/3"}
                for i in range(m)
            ]
            # Add extra zero clusters to verify m counts only nonzero clusters.
            clusters.append({"repo": "repo-1", "cluster_id": "zero-extra", "d": "0"})
            with self.subTest(m=m):
                core = sd.compute_signflip_test(clusters, seed=7)
                self.assertEqual(core.calculation_method, "exact_enum")
                self.assertEqual(core.m, m)
                self.assertEqual(core.ge_count, 1)
                self.assertEqual(core.flips_evaluated, 1 << m)
                self.assertEqual(core.p_value, Fraction(1, 1 << m))

        neg_clusters = [
            {"repo": "r1", "cluster_id": f"n{i}", "d": "-1/3"} for i in range(10)
        ]
        neg_core = sd.compute_signflip_test(neg_clusters, seed=7)
        self.assertEqual(neg_core.p_value, Fraction(1, 1))

    def test_monte_carlo_determinism_order_invariance_and_seed_sensitivity(self) -> None:
        base_vals = [
            "1/3", "-1/3", "2/3", "1/3", "-2/3", "1/3", "0", "1/3",
            "-1/3", "1/3", "2/3", "-1/3", "1/3", "-1/3", "1/3", "2/3",
            "-2/3", "1/3", "-1/3", "1/3", "1/3", "-1/3", "2/3", "-1/3", "1/3",
        ]
        clusters = [
            {"repo": f"repo-{(i % 4) + 1}", "cluster_id": f"c{i:02d}", "d": d}
            for i, d in enumerate(base_vals)
        ]
        reversed_clusters = list(reversed(clusters))

        res_int = sd.signflip_descriptive(clusters, seed=1234567890123456789)
        res_str = sd.signflip_descriptive(clusters, seed="1234567890123456789")
        res_rev = sd.signflip_descriptive(reversed_clusters, seed=1234567890123456789)

        self.assertEqual(res_int, res_str)
        self.assertEqual(res_int, res_rev)
        self.assertEqual(res_int["calculation_method"], "monte_carlo")
        self.assertEqual(res_int["flips_evaluated"], 10_000)

        # Boundary uint64 seeds (0 and 2^64 - 1) both succeed cleanly.
        res_zero = sd.signflip_descriptive(clusters, seed=0)
        res_max = sd.signflip_descriptive(clusters, seed=sd.UINT64_MAX)
        self.assertEqual(res_zero["seed"], "0")
        self.assertEqual(res_max["seed"], str(sd.UINT64_MAX))

        # Different seeds yield distinct Monte Carlo trajectories on a non-degenerate input.
        p_values = {
            sd.compute_signflip_test(clusters, seed=s).p_value for s in (1, 2, 3, 4, 5)
        }
        self.assertGreater(len(p_values), 1)

    def test_skewed_zero_mean_boundary_counterexample(self) -> None:
        ce = sd.exact_skewed_zero_mean_counterexample()
        self.assertEqual(Fraction(ce["exact_mean"]["exact"]), Fraction(0, 1))
        self.assertEqual(ce["n"], 80)
        levels = {lvl["alpha"]["exact"]: lvl for lvl in ce["nominal_levels"]}

        lvl_005 = levels["1/20"]
        self.assertEqual(lvl_005["rejection_rate_percent_4dp"], "7.3986%")
        self.assertEqual(lvl_005["min_rejecting_k"], 66)
        self.assertAlmostEqual(lvl_005["rejection_rate_percent"], 7.398627, places=4)

        lvl_0025 = levels["1/40"]
        self.assertEqual(lvl_0025["rejection_rate_percent_4dp"], "4.2097%")
        self.assertEqual(lvl_0025["min_rejecting_k"], 67)
        self.assertAlmostEqual(lvl_0025["rejection_rate_percent"], 4.209670, places=4)

        # Cross-check the exact combinatorial counterexample formula against direct
        # exact signflip_descriptive enumeration on n=8 over every k=0..8.
        n_small = 8
        ce_small = sd.exact_skewed_zero_mean_counterexample(
            n=n_small,
            positive_value=Fraction(1, 3),
            negative_value=Fraction(-1, 1),
            p_positive=Fraction(3, 4),
            alphas=(Fraction(1, 20), Fraction(1, 40)),
        )
        direct_rej = {Fraction(1, 20): Fraction(0, 1), Fraction(1, 40): Fraction(0, 1)}
        for k in range(n_small + 1):
            clusters = [
                {"repo": "r1", "cluster_id": f"c{i}", "d": "1/3" if i < k else "-1"}
                for i in range(n_small)
            ]
            pval = sd.compute_signflip_test(clusters, seed=0).p_value
            prob_k = Fraction(math.comb(n_small, k), 1) * (Fraction(3, 4) ** k) * (
                Fraction(1, 4) ** (n_small - k)
            )
            for alpha in direct_rej:
                if pval < alpha:
                    direct_rej[alpha] += prob_k
        for lvl in ce_small["nominal_levels"]:
            alpha = Fraction(lvl["alpha"]["exact"])
            self.assertEqual(Fraction(lvl["rejection_rate"]["exact"]), direct_rej[alpha])

    def test_output_contract_required_fields_symmetry_and_no_forbidden_keys(self) -> None:
        clusters = [
            {"repo": "repo-a", "cluster_id": "a1", "d": "1"},
            {"repo": "repo-a", "cluster_id": "a2", "d": "1/3"},
            {"repo": "repo-b", "cluster_id": "b1", "d": "2/3"},
            {"repo": "repo-b", "cluster_id": "b2", "d": "-1/3"},
        ]
        res = sd.signflip_descriptive(clusters, seed="42")

        required_top = {
            "version",
            "descriptive_only",
            "formal_evaluation",
            "mean_zero_test",
            "null_hypothesis",
            "point_estimate",
            "T",
            "m",
            "p",
            "calculation_method",
            "flips_evaluated",
            "ge_count",
            "seed",
            "seed_sha256",
            "prng",
            "valid_clusters",
            "invalid_clusters",
            "active_repos",
            "bootstrap_ci_95",
            "repo_strata",
            "d_histogram",
            "d_sample_skewness",
        }
        self.assertTrue(required_top.issubset(res.keys()))
        self.assertEqual(res["version"], "rsia.signflip_descriptive.v1")
        self.assertIs(res["descriptive_only"], True)
        self.assertIs(res["formal_evaluation"], False)
        self.assertIs(res["mean_zero_test"], False)
        self.assertIn("symmetric about 0", res["null_hypothesis"].lower())
        self.assertIn("not a mean-zero test", res["null_hypothesis"].lower())
        self.assertEqual(res["bootstrap_ci_95"]["replicates"], 10_000)
        self.assertEqual(res["bootstrap_ci_95"]["lower_percentile"], 2.5)
        self.assertEqual(res["bootstrap_ci_95"]["upper_percentile"], 97.5)
        self.assertEqual(len(res["repo_strata"]), 2)
        self.assertEqual(sum(b["count"] for b in res["d_histogram"]), 4)
        self.assertIsNotNone(res["d_sample_skewness"]["value"])

        # Negation symmetry check on bootstrap percentile CI (same seed).
        neg_clusters = [
            {"repo": c["repo"], "cluster_id": c["cluster_id"], "d": -Fraction(c["d"])}
            for c in clusters
        ]
        neg_res = sd.signflip_descriptive(neg_clusters, seed="42")
        self.assertEqual(
            Fraction(neg_res["bootstrap_ci_95"]["lower"]["exact"]),
            -Fraction(res["bootstrap_ci_95"]["upper"]["exact"]),
        )
        self.assertEqual(
            Fraction(neg_res["bootstrap_ci_95"]["upper"]["exact"]),
            -Fraction(res["bootstrap_ci_95"]["lower"]["exact"]),
        )

        # Recursive check: ZERO forbidden keys anywhere in any output or golden JSON.
        golden = sd.loads_strict_json(GOLDEN_PATH.read_bytes())
        ce = sd.exact_skewed_zero_mean_counterexample()
        outcome_res = sd.recompute_from_outcomes(
            golden["outcome_vectors"][0]["outcomes"],
            treatment_arm="mem_min",
            control_arm="no_mem_matched",
            seed="77",
        )
        zero_outcome_res = sd.recompute_from_outcomes(
            golden["outcome_vectors"][1]["outcomes"],
            treatment_arm="mem_min",
            control_arm="no_mem_matched",
            seed="77",
        )
        for label, payload in (
            ("clusters", res),
            ("counterexample", ce),
            ("outcome_normal", outcome_res),
            ("outcome_zero_guard", zero_outcome_res),
            ("golden", golden),
        ):
            keys_lower = {k.lower() for k in _collect_all_keys(payload)}
            self.assertEqual(
                keys_lower & FORBIDDEN_KEYS_LOWER,
                set(),
                f"Forbidden interval keys found in {label}: {keys_lower & FORBIDDEN_KEYS_LOWER}",
            )

    def test_fail_closed_validation(self) -> None:
        valid_one = [{"repo": "r1", "cluster_id": "c1", "d": "1/3"}]

        # Empty / all-invalid clusters
        with self.assertRaises(ValueError):
            sd.signflip_descriptive([], seed=0)
        with self.assertRaises(ValueError):
            sd.signflip_descriptive(
                [{"repo": "r1", "cluster_id": "c1", "d": "1", "valid": False}], seed=0
            )
        with self.assertRaises(ValueError):
            sd.signflip_descriptive(
                [{"repo": "r1", "cluster_id": "c1", "d": "1", "invalid_reason": "5xx"}], seed=0
            )

        # Non-finite / malformed d_i values
        for bad_d in (
            float("nan"),
            float("inf"),
            float("-inf"),
            Decimal("NaN"),
            Decimal("Infinity"),
            "NaN",
            "Infinity",
            "-inf",
            "1/0",
            "1_0",
            " 1/3",
            "",
            True,
            False,
            None,
        ):
            with self.subTest(bad_d=bad_d):
                with self.assertRaises(ValueError):
                    sd.signflip_descriptive(
                        [{"repo": "r1", "cluster_id": "c1", "d": bad_d}], seed=0
                    )

        # Invalid seeds
        for bad_seed in (-1, 1 << 64, 1.5, True, False, None, "", "01", "-1", " 0", "abc", str(1 << 64)):
            with self.subTest(bad_seed=bad_seed):
                with self.assertRaises(ValueError):
                    sd.signflip_descriptive(valid_one, seed=bad_seed)  # type: ignore[arg-type]

        # Invalid replicate counts
        with self.assertRaises(ValueError):
            sd.signflip_descriptive(valid_one, seed=0, mc_replicates=0)
        with self.assertRaises(ValueError):
            sd.signflip_descriptive(valid_one, seed=0, bootstrap_replicates=0)
        with self.assertRaises(ValueError):
            sd.signflip_descriptive(valid_one, seed=0, mc_replicates=True)  # type: ignore[arg-type]

        # Duplicate cluster IDs and invalid identifiers
        with self.assertRaises(ValueError):
            sd.signflip_descriptive(
                [
                    {"repo": "r1", "cluster_id": "dup", "d": "1"},
                    {"repo": "r2", "cluster_id": "dup", "d": "0"},
                ],
                seed=0,
            )
        with self.assertRaises(ValueError):
            sd.signflip_descriptive([{"repo": "", "cluster_id": "c1", "d": "0"}], seed=0)
        with self.assertRaises(ValueError):
            sd.signflip_descriptive([{"repo": "r1", "cluster_id": " ", "d": "0"}], seed=0)

        # Strict JSON rejects duplicate keys and NaN/Infinity constants
        with self.assertRaises(ValueError):
            sd.loads_strict_json('{"a": 1, "a": 2}')
        with self.assertRaises(ValueError):
            sd.loads_strict_json('{"d": NaN}')
        with self.assertRaises(ValueError):
            sd.loads_strict_json('{"d": Infinity}')

        # Division-by-zero guards for R_c and R_l
        rc_zero = sd.compute_cost_ratio([Fraction(10, 1)], [Fraction(0, 1)], seed=0)
        self.assertEqual(rc_zero["status"], "uncomputable")
        self.assertIsNone(rc_zero["ratio"])

        rl_zero = sd.compute_p95_latency_ratio([Fraction(10, 1)], [Fraction(0, 1)])
        self.assertEqual(rl_zero["status"], "uncomputable")
        self.assertIsNone(rl_zero["ratio"])

        # Bootstrap zero-control replicate guard (one cluster has 0 control cost)
        rc_boot_zero = sd.compute_cost_ratio(
            [Fraction(10, 1), Fraction(10, 1)],
            [Fraction(0, 1), Fraction(10, 1)],
            paired_repo_cluster_costs=[
                [(Fraction(10, 1), 1, Fraction(0, 1), 1), (Fraction(10, 1), 1, Fraction(10, 1), 1)]
            ],
            seed=42,
            bootstrap_replicates=100,
        )
        self.assertEqual(rc_boot_zero["status"], "ok")
        self.assertEqual(rc_boot_zero["bootstrap_ci_95"]["status"], "uncomputable")

        # Outcome-table fail-closed checks
        # 1. Truncated run with y=1 rejected
        with self.assertRaises(ValueError):
            sd.recompute_from_outcomes(
                [
                    {"repo": "r1", "cluster_id": "c1", "arm": "t", "run_index": 0, "y": 1, "truncation_reason": "truncated_main", "cost": 10, "latency": 5},
                    {"repo": "r1", "cluster_id": "c1", "arm": "c", "run_index": 0, "y": 0, "truncation_reason": "none", "cost": 10, "latency": 5},
                ],
                treatment_arm="t",
                control_arm="c",
                seed=0,
            )
        # 2. Negative cost rejected
        with self.assertRaises(ValueError):
            sd.recompute_from_outcomes(
                [
                    {"repo": "r1", "cluster_id": "c1", "arm": "t", "run_index": 0, "y": 1, "cost": -1, "latency": 5},
                    {"repo": "r1", "cluster_id": "c1", "arm": "c", "run_index": 0, "y": 0, "cost": 10, "latency": 5},
                ],
                treatment_arm="t",
                control_arm="c",
                seed=0,
            )
        # 3. Unpaired cluster rejected
        with self.assertRaises(ValueError):
            sd.recompute_from_outcomes(
                [{"repo": "r1", "cluster_id": "c1", "arm": "t", "run_index": 0, "y": 1, "cost": 10, "latency": 5}],
                treatment_arm="t",
                control_arm="c",
                seed=0,
            )
        # 4. Cross-arm invalidation in a 3-arm table excludes cluster from compared pair
        multi_arm_rows = [
            {"repo": "r1", "cluster_id": "c1", "arm": "B0", "run_index": 0, "y": 1, "cost": 10, "latency": 5},
            {"repo": "r1", "cluster_id": "c1", "arm": "A", "run_index": 0, "y": 0, "cost": 10, "latency": 5},
            {"repo": "r1", "cluster_id": "c1", "arm": "B0x", "run_index": 0, "y": 0, "cost": 10, "latency": 5},
            {"repo": "r1", "cluster_id": "c2", "arm": "B0", "run_index": 0, "y": 0, "cost": 10, "latency": 5},
            {"repo": "r1", "cluster_id": "c2", "arm": "A", "run_index": 0, "y": 1, "cost": 10, "latency": 5},
            {"repo": "r1", "cluster_id": "c2", "arm": "B0x", "run_index": 0, "y": 0, "cost": 10, "latency": 5, "invalid_reason": "infra_5xx"},
        ]
        multi_res = sd.recompute_from_outcomes(
            multi_arm_rows, treatment_arm="B0", control_arm="A", seed=0
        )
        self.assertEqual(multi_res["valid_clusters"], 1)
        self.assertEqual(multi_res["invalid_clusters"], 1)
        self.assertEqual(Fraction(multi_res["signflip"]["T"]["exact"]), Fraction(1, 1))

    def test_cli_end_to_end(self) -> None:
        # 1. verify-golden subcommand
        proc = subprocess.run(
            [sys.executable, str(SCRIPT_PATH), "verify-golden", "--golden", str(GOLDEN_PATH)],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn("GOLDEN_OK", proc.stdout)

        # 2. counterexample subcommand
        proc_ce = subprocess.run(
            [sys.executable, str(SCRIPT_PATH), "counterexample"],
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(proc_ce.returncode, 0, proc_ce.stderr)
        ce_out = sd.loads_strict_json(proc_ce.stdout)
        self.assertEqual(ce_out["nominal_levels"][0]["rejection_rate_percent_4dp"], "7.3986%")
        self.assertEqual(ce_out["nominal_levels"][1]["rejection_rate_percent_4dp"], "4.2097%")

        # 3. clusters and outcomes subcommands via temp files
        with tempfile.TemporaryDirectory(prefix="rsia-signflip-cli-") as tmpdir:
            tmp = Path(tmpdir)
            clusters_file = tmp / "clusters.json"
            clusters_file.write_text(
                json.dumps(
                    {
                        "seed": "42",
                        "clusters": [
                            {"repo": "r1", "cluster_id": "c1", "d": "1/3"},
                            {"repo": "r2", "cluster_id": "c2", "d": "2/3"},
                        ],
                    }
                ),
                encoding="utf-8",
            )
            proc_cl = subprocess.run(
                [sys.executable, str(SCRIPT_PATH), "clusters", "--input", str(clusters_file)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc_cl.returncode, 0, proc_cl.stderr)
            cl_out = sd.loads_strict_json(proc_cl.stdout)
            self.assertEqual(Fraction(cl_out["T"]["exact"]), Fraction(1, 2))
            self.assertEqual(Fraction(cl_out["p"]["exact"]), Fraction(1, 4))

            # Shorthand --input without subcommand
            proc_short = subprocess.run(
                [sys.executable, str(SCRIPT_PATH), "--input", str(clusters_file)],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc_short.returncode, 0, proc_short.stderr)
            self.assertEqual(sd.loads_strict_json(proc_short.stdout), cl_out)

            # Fail-closed exit code 2 on invalid seed
            proc_bad = subprocess.run(
                [sys.executable, str(SCRIPT_PATH), "clusters", "--input", str(clusters_file), "--seed", "-5"],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc_bad.returncode, 2)
            self.assertIn("SIGNFLIP_ERROR", proc_bad.stderr)

            # outcomes subcommand
            golden = sd.loads_strict_json(GOLDEN_PATH.read_bytes())
            outcomes_file = tmp / "outcomes.json"
            outcomes_file.write_text(
                json.dumps({"seed": "77", "outcomes": golden["outcome_vectors"][0]["outcomes"]}),
                encoding="utf-8",
            )
            proc_out = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT_PATH),
                    "outcomes",
                    "--input",
                    str(outcomes_file),
                    "--treatment",
                    "mem_min",
                    "--control",
                    "no_mem_matched",
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(proc_out.returncode, 0, proc_out.stderr)
            out_data = sd.loads_strict_json(proc_out.stdout)
            self.assertEqual(Fraction(out_data["R_c"]["ratio"]["exact"]), Fraction(11, 10))
            self.assertEqual(Fraction(out_data["R_l"]["ratio"]["exact"]), Fraction(6, 5))


if __name__ == "__main__":
    unittest.main()
