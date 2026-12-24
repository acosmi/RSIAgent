#!/usr/bin/env bash
# usage: attribution.sh <repository root>
# Why do some existing cases fail on the birth-row prototype? Runs the two
# targets on the baseline, then on changes.patch, then again with the level-0 row added to the fixtures
# that load an existing instance by raw SQL. Rewrites evidence/attribution.txt.
set -euo pipefail
repo=$(cd "${1:?usage: attribution.sh <repository root>}" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
work=$(cd "$work" && pwd -P)
trap 'git -C "$repo" worktree remove --force "$work/tree" >/dev/null 2>&1 || true; rm -rf "$work"' EXIT
git -C "$repo" worktree add --detach "$work/tree" df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6 >/dev/null
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$work/target}" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
unset RSIA_PROBE_WATERMARK RSIA_PROBE_NO_OPEN RSIA_PROBE_BACKFILL RSIA_PROBE_NO_EXCERPTS
out="$here/evidence/attribution.txt"
mkdir -p "$here/evidence"
cd "$work/tree"
run() {
    local rc=0
    echo "\$ $*" | sed -e "s#$here#spikes/p0-8/missing-watermark#g" >>"$out"
    "$@" >"$work/log" 2>&1 || rc=$?
    grep -E '^(running |test |thread |called |real |assertion|error: test|state conflict)|missing source revoke watermark|test result' "$work/log" |
        sed -E -e "s#$here#spikes/p0-8/missing-watermark#g" -e "s#$work/tree/##g" -e 's#/(tmp|home|root)/[^ "):,]*#<path>#g' >>"$out" || true
    echo "exit $rc" >>"$out"
    echo "attribution: exit $rc"
}
targets=(cargo test --locked -p evo-engine --no-fail-fast --test management_cancellation_v43 --test optimization)
echo "# baseline + repro.patch (tests only); no switch set. Its two added probe cases" >"$out"
echo "# expect the behaviour of a born namespace, so they fail on the baseline." >>"$out"
git apply "$here/repro.patch"
run "${targets[@]}"
git checkout -q -- . && git clean -qfd crates
echo "# changes.patch; fixtures unchanged" >>"$out"
git apply "$here/changes.patch"
run "${targets[@]}"
echo "# changes.patch + attribution.patch; the raw-SQL fixtures also get the level-0 row" >>"$out"
git apply "$here/attribution.patch"
run env RSIA_PROBE_BACKFILL=1 "${targets[@]}"
