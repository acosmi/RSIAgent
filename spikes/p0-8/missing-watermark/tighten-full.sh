#!/usr/bin/env bash
# usage: tighten-full.sh <repository root>
# Which existing tests, as written, fail once the three lenient reads refuse a
# missing row? Runs every evo-engine test with tighten.patch, then runs the
# targets that failed again on the baseline. The slow threshold case is skipped.
# Rewrites evidence/tighten-full.txt.
set -euo pipefail
repo=$(cd "${1:?usage: tighten-full.sh <repository root>}" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
work=$(cd "$work" && pwd -P)
trap 'cd /; git -C "$repo" worktree remove --force "$work/tree" >/dev/null 2>&1 || true; rm -rf "$work"' EXIT
git -C "$repo" worktree add --detach "$work/tree" df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6 >/dev/null
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$work/target}" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
out="$here/evidence/tighten-full.txt"
mkdir -p "$here/evidence"
cd "$work/tree"
# "<target> <case>" for every failed case in a cargo log.
failures() {
    awk '/^ +Running / { t = $2; if (t == "unittests") t = "lib"; else { sub(/^tests\//, "", t); sub(/\.rs$/, "", t) } }
         /^test .* \.\.\. FAILED$/ { print t, $2 }' "$1" | sort
}
summary() {
    awk '/^test result:/ { n++; for (i = 1; i <= NF; i++) { if ($i == "passed;") p += $(i-1); if ($i == "failed;") f += $(i-1) } }
         END { printf "result lines=%d passed=%d failed=%d\n", n, p, f }' "$1"
}
record() { # <title> <log> <exit code>
    {
        echo "# $1"
        summary "$2"
        echo "exit $3"
        failures "$2"
        echo "cases whose output names the missing row:"
        grep -c 'missing source revoke watermark' "$2" || true
    } >>"$out"
}
: >"$out"
git apply "$here/tighten.patch"
cmd=(cargo test --locked -p evo-engine --no-fail-fast)
skip=(-- --skip batch_and_read_recompute_use_same_threshold)
echo "\$ ${cmd[*]} ${skip[*]}" >>"$out"
rc=0
"${cmd[@]}" "${skip[@]}" >"$work/tight.log" 2>&1 || rc=$?
record "tighten.patch, tests unchanged" "$work/tight.log" "$rc"
echo "tightened: exit $rc"
targets=()
for t in $(failures "$work/tight.log" | awk '{print $1}' | sort -u); do
    if [ "$t" = lib ] || [ "$t" = src/lib.rs ]; then targets+=(--lib); else targets+=(--test "$t"); fi
done
git checkout -q -- .
# The build records whether the source tree is modified, and some features refuse a
# modified build. Keep the baseline modified too, with a change of no effect.
echo '// probe: modified tree, no behaviour change' >>crates/evo-engine/src/formal_authority.rs
echo "\$ ${cmd[*]} ${targets[*]} ${skip[*]}" >>"$out"
rc=0
"${cmd[@]}" "${targets[@]}" "${skip[@]}" >"$work/base.log" 2>&1 || rc=$?
record "baseline behaviour (tree modified by a comment only), the targets that failed above" "$work/base.log" "$rc"
echo "baseline: exit $rc"
{
    echo "# failing only with tighten.patch"
    comm -23 <(failures "$work/tight.log") <(failures "$work/base.log")
    echo "# failing on both"
    comm -12 <(failures "$work/tight.log") <(failures "$work/base.log") | wc -l
} >>"$out"
