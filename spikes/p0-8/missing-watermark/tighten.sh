#!/usr/bin/env bash
# usage: tighten.sh <repository root>
# What would fail if the three lenient reads refused a missing row? Runs the
# cases that had left a null watermark, on the no-row test tree, first on the
# baseline kernel and then with tighten.patch. Rewrites evidence/tighten.txt.
set -euo pipefail
repo=$(cd "${1:?usage: tighten.sh <repository root>}" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
work=$(cd "$work" && pwd -P)
trap 'cd /; git -C "$repo" worktree remove --force "$work/tree" >/dev/null 2>&1 || true; rm -rf "$work"' EXIT
git -C "$repo" worktree add --detach "$work/tree" df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6 >/dev/null
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$work/target}" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export TMPDIR="$work/tmp"
mkdir -p "$TMPDIR" "$here/evidence"
out="$here/evidence/tighten.txt"
cd "$work/tree"
python3 "$here/make_rowless_tests.py" "$work/tree"
git apply "$here/rowless-probes.patch"
cases=(
    candidate_review:existing_formal_complete_early_and_invalid_views_keep_every_limitation_and_no_writes
    compiler_input_binding_v42:verified_optional_parent_strategy_assertion_persists_one_bundle_identity
    compiler_preflight_atomic_v42:current_empty_root_required_baselines_bind_loaded_preimages
    formal_report_versions_v43:current_diagnostic_semantics_do_not_grant_promotion_authority
    management_cleanup_v42:experiment_register_is_reached_through_a_run_derived_input_and_evaluation_jobs_are_not
    optimization:current_fact_source_preflight_precedes_first_dml
    step_terminal_classes_v42:bound_cache_and_dispatch_claim_observe_admin_pointer_change_without_run_watermark_change
    step_terminal_classes_v42:every_exit_of_a_step_ends_in_a_fixed_code_and_a_typed_class
    submit_upstream_gate_v42:an_experiment_register_over_an_input_derived_from_a_revoked_run_is_refused_at_submit
)
# The management entry that reaches the lenient read with no row: optimization.step.
probe_entry() {
    local excerpts rc
    for excerpts in refused allowed; do
        rc=0
        if [ "$excerpts" = refused ]; then export RSIA_PROBE_NO_EXCERPTS=1; else unset RSIA_PROBE_NO_EXCERPTS; fi
        cargo test --locked -p evo-engine --test management_cancellation_v43 -- probe_grant_refused --nocapture >"$work/log" 2>&1 || rc=$?
        {
            echo "\$ optimization.step through management admission, model excerpts $excerpts by the grant"
            grep -E '^state=|test result: .* [1-9][0-9]* (passed|failed)' "$work/log" || true
            echo "exit $rc"
        } >>"$out"
        echo "entry: exit $rc"
    done
    unset RSIA_PROBE_NO_EXCERPTS
}
sweep_cases() {
    local item target name rc
    for item in "${cases[@]}"; do
        target=${item%%:*}
        name=${item#*:}
        rc=0
        cargo test --locked -p evo-engine --test "$target" -- "$name" >"$work/log" 2>&1 || rc=$?
        {
            echo "\$ cargo test --locked -p evo-engine --test $target -- $name"
            grep -E '^(running [1-9]|test [^ ]+ \.\.\.|thread |called |assertion|error)|missing source revoke watermark|test result: .* [1-9][0-9]* (passed|failed)' "$work/log" |
                sed -e "s#$work/tree/##g" -e "s#$work#<work>#g" || true
            echo "exit $rc"
        } >>"$out"
        echo "$target: exit $rc"
    done
}
echo "# no-row test tree, baseline kernel" >"$out"
sweep_cases
probe_entry
echo "# no-row test tree, kernel + tighten.patch" >>"$out"
git apply "$here/tighten.patch"
sweep_cases
probe_entry
# Product entry points on the tightened kernel: the repository's smoke script.
git checkout -q -- . && git clean -qfd crates
git apply "$here/tighten.patch"
echo "# tighten.patch only: scripts/smoke_cli.py" >>"$out"
rc=0
{ cargo build --locked -p rsia -p evo-engine --bins && python3 scripts/smoke_cli.py "$CARGO_TARGET_DIR/debug/rsia"; } >"$work/log" 2>&1 || rc=$?
{
    echo "\$ cargo build --locked -p rsia -p evo-engine --bins && python3 scripts/smoke_cli.py <rsia>"
    grep -E '^SMOKE|FAIL|Error' "$work/log" | sed -e "s#$work#<work>#g" || true
    echo "exit $rc"
} >>"$out"
echo "smoke: exit $rc"
