#!/usr/bin/env bash
# usage: run.sh <repository root>
set -euo pipefail
repo=$(cd "$1" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
base=df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6
work=$(mktemp -d)
trap 'git -C "$repo" worktree remove --force "$work/tree" >/dev/null 2>&1 || true; rm -rf "$work"' EXIT
git -C "$repo" worktree add --detach "$work/tree" "$base" >/dev/null
cd "$work/tree"
git apply "$here/changes.patch"
export CARGO_TARGET_DIR="$work/target" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
run() {
  local expected=$1
  shift
  "$@" 2>&1 | tee "$work/out.txt"
  grep -q "^running $expected test" "$work/out.txt"
}
run 4 cargo test --locked -p evo-http --test p0_8_trace_supply -- --nocapture --test-threads=1
run 1 cargo test --locked -p evo-engine --test management_cancellation_v43 -- p08_step --nocapture
run 1 cargo test --locked -p evo-engine --test optimization -- p08_ --nocapture
