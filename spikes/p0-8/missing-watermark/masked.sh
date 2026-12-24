#!/usr/bin/env bash
# usage: masked.sh <repository root>   (needs root and setpriv)
# tighten-full.sh leaves cases that fail with and without tighten.patch, so it
# cannot say whether the patch would break them too. Two known causes are the
# root user and the modified source tree. This runs the targets of those cases as
# an unprivileged user on clean trees: the baseline commit, and a local commit of
# tighten.patch on top of it (never pushed). Reads evidence/tighten-full.txt,
# rewrites evidence/masked.txt.
set -euo pipefail
repo=$(cd "${1:?usage: masked.sh <repository root>}" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
[ "$(id -u)" = 0 ] || { echo "run as root: the tests are started as uid 65534" >&2; exit 2; }
work=$(mktemp -d)
work=$(cd "$work" && pwd -P)
chmod 755 "$work"
trap 'cd /; git -C "$repo" worktree remove --force "$work/tree" >/dev/null 2>&1 || true; rm -rf "$work"' EXIT
git -C "$repo" worktree add --detach "$work/tree" df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6 >/dev/null
export CARGO_TARGET_DIR="$work/target" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
mkdir -m 1777 "$work/tmp"
host=$(rustc -vV | sed -n 's/^host: //p' | tr 'a-z-' 'A-Z_')
export "CARGO_TARGET_${host}_RUNNER=setpriv --reuid=65534 --regid=65534 --clear-groups env HOME=$work/tmp TMPDIR=$work/tmp"
old="$here/evidence/tighten-full.txt"
out="$here/evidence/masked.txt"
cd "$work/tree"
failures() {
    awk '/^ +Running / { t = $2; if (t == "unittests") t = "lib"; else { sub(/^tests\//, "", t); sub(/\.rs$/, "", t) } }
         /^test .* \.\.\. FAILED$/ { print t, $2 }' "$1" | sort
}
summary() {
    awk '/^test result:/ { n++; for (i = 1; i <= NF; i++) { if ($i == "passed;") p += $(i-1); if ($i == "failed;") f += $(i-1) } }
         END { printf "result lines=%d passed=%d failed=%d\n", n, p, f }' "$1"
}
# The cases that failed on the baseline in the root run, i.e. on both sides.
awk '/^# baseline behaviour/ { on = 1; next } /^cases whose output/ { on = 0 } on && NF == 2 && $1 != "exit"' "$old" | sort >"$work/masked"
targets=()
for t in $(awk '{print $1}' "$work/masked" | sort -u); do
    if [ "$t" = lib ]; then targets+=(--lib); else targets+=(--test "$t"); fi
done
cmd=(cargo test --locked -p evo-engine --no-fail-fast "${targets[@]}" -- --skip batch_and_read_recompute_use_same_threshold)
{
    echo "# the targets of the cases that failed on both sides in tighten-full.txt, as uid 65534 on clean trees"
    echo "\$ ${cmd[*]}"
} >"$out"
one() { # <name> <title>
    local rc=0
    [ -z "$(git status --porcelain)" ] || { echo "the tree is not clean" >&2; exit 1; }
    "${cmd[@]}" >"$work/$1.log" 2>&1 || rc=$?
    failures "$work/$1.log" >"$work/$1"
    {
        echo "# $2"
        summary "$work/$1.log"
        echo "exit $rc"
        cat "$work/$1"
    } >>"$out"
    echo "$1: exit $rc"
    [ -z "${KEEP_LOGS:-}" ] || cp "$work/$1.log" "$KEEP_LOGS/masked-$1.log"
}
one base "baseline"
git apply "$here/tighten.patch"
git -c user.name=probe -c user.email=probe@example.invalid -c commit.gpgsign=false commit -qam 'probe: tighten.patch'
one tight "tighten.patch"
{
    echo "# cases that failed on both sides in the root run: $(wc -l <"$work/masked")"
    echo "of these, still failing on the baseline here: $(comm -12 "$work/masked" "$work/base" | wc -l)"
    echo "of these, still failing with tighten.patch here: $(comm -12 "$work/masked" "$work/tight" | wc -l)"
    echo "# failing here only with tighten.patch"
    comm -13 "$work/base" "$work/tight"
    echo "# failing here only on the baseline"
    comm -23 "$work/base" "$work/tight"
} >>"$out"
