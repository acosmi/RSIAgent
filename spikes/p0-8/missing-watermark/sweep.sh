#!/usr/bin/env bash
# usage: sweep.sh <tree> <work directory>
# <tree> is a disposable baseline worktree. Rewrites its engine tests so that no
# row is created, runs every engine test binary with its own TMPDIR, and prints
# one scan line per binary. Many cases fail by design: only the databases matter.
# The slow threshold case is skipped.
set -euo pipefail
tree=$(cd "$1" && pwd)
work=$2
here=$(cd "$(dirname "$0")" && pwd)
python3 "$here/make_rowless_tests.py" "$tree"
mkdir -p "$work/tmp"
cd "$tree"
cargo test --locked -p evo-engine --no-run --message-format=json >"$work/build.json"
python3 - "$work/build.json" >"$work/bins" <<'PY'
import json, sys
for line in open(sys.argv[1]):
    m = json.loads(line)
    if m.get("reason") == "compiler-artifact" and m.get("executable") and m["profile"]["test"]:
        print(m["target"]["name"], m["executable"])
PY
cd crates/evo-engine
export CARGO_MANIFEST_DIR=$PWD
while read -r name bin; do
    mkdir -p "$work/tmp/$name"
    rc=0
    TMPDIR="$work/tmp/$name" timeout 420 "$bin" --skip batch_and_read_recompute_use_same_threshold \
        >"$work/tmp/$name.log" 2>&1 </dev/null || rc=$?
    echo "$name $rc" >>"$work/status"
done <"$work/bins"
echo "binaries run: $(wc -l <"$work/status"); non-zero exit: $(awk '$2 != 0' "$work/status" | wc -l)"
python3 "$here/scan_null_watermarks.py" "$work"/tmp/*/ >"$work/scan.txt"
grep -A20 'null_watermark_cells=[1-9]' "$work/scan.txt" | grep -v 'null_watermark_cells=0$' || true
awk -F'databases=| with_rowless_state=| unreadable=| null_watermark_cells=' \
    '/databases=/ {d += $2; r += $3; u += $4; n += $5}
     END {printf "total: databases=%d with_rowless_state=%d unreadable=%d null_watermark_cells=%d\n", d, r, u, n}' "$work/scan.txt"
# Attribution: for the binaries that left a null value, run their cases one at a
# time and name the cases that leave one.
echo "cases that leave a null watermark:"
for name in $(sed -n 's/^\([^ :]*\): databases=.* null_watermark_cells=[1-9].*/\1/p' "$work/scan.txt"); do
    bin=$(awk -v n="$name" '$1 == n {print $2}' "$work/bins")
    "$bin" --list 2>/dev/null | sed -n 's/: test$//p' | while read -r case; do
        dir="$work/per/$name/$(echo "$case" | tr ':' '_')"
        mkdir -p "$dir"
        TMPDIR="$dir" timeout 200 "$bin" --exact "$case" >"$dir.log" 2>&1 </dev/null || true
        python3 "$here/scan_null_watermarks.py" "$dir" | grep -v 'null_watermark_cells=0$' |
            sed "s|^[^ ]*: databases.*|$name::$case|" || true
    done
done
# The narrower pre-backfill check over the same databases.
echo "pre-backfill check over the same databases:"
python3 "$here/precheck_rowless_bindings.py" --compare "$work/tmp" || echo "exit $?"
