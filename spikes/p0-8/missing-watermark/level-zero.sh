#!/usr/bin/env bash
# usage: level-zero.sh <repository root>
# changes.patch plus level-zero.patch, which drops the two checks that take level
# 0 for "no watermark" (replay_economics.rs, seeds.rs). Runs the two test files
# with their usual row, then the economics fixture left at the level-0 row it was
# born with. One archived economics case needs a python3 on SQLite < 3.55; see
# masked-sqlite.sh. Rewrites evidence/level-zero.txt.
set -euo pipefail
repo=$(cd "${1:?usage: level-zero.sh <repository root>}" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
work=$(cd "$work" && pwd -P)
trap 'cd /; git -C "$repo" worktree remove --force "$work/tree" >/dev/null 2>&1 || true; rm -rf "$work"' EXIT
git -C "$repo" worktree add --detach "$work/tree" df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6 >/dev/null
export CARGO_TARGET_DIR="$work/target" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
unset RSIA_PROBE_WATERMARK
out="$here/evidence/level-zero.txt"
cd "$work/tree"
git apply "$here/changes.patch"
git apply "$here/level-zero.patch"
run() {
    local rc=0
    echo "\$ $*" >>"$out"
    "$@" >"$work/log" 2>&1 || rc=$?
    grep -vE '^ *(Compiling|Finished|Downloading|Downloaded|Locking|Updating|Blocking|Adding) ' "$work/log" |
        sed -E -e "s#$work#<work>#g" -e 's#[^ ("]*/deps/##g' >>"$out"
    echo "exit $rc" >>"$out"
    echo "exit $rc: $*"
}
echo "# changes.patch + level-zero.patch" >"$out"
run cargo test --locked -p evo-engine --no-fail-fast --test seeds_v41 --test replay_economics
run cargo test --locked -p evo-engine --no-fail-fast --test seeds_v41 --test replay_economics -- level_zero --nocapture
run env RSIA_PROBE_WATERMARK=zero cargo test --locked -p evo-engine --no-fail-fast --test replay_economics -- \
    registration_start_restart_blocked_report_and_cancel_are_persistent \
    real_budget_call_state_maps_to_final_uncertain_and_not_incurred_without_double_count \
    actor_source_and_watermark_changes_block_reuse
