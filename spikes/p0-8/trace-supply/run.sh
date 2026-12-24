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
run 5 cargo test --locked -p evo-http --test p0_8_trace_supply -- --nocapture --test-threads=1
run 1 cargo test --locked -p evo-engine --test management_cancellation_v43 -- p08_step --nocapture
run 1 cargo test --locked -p evo-engine --test optimization -- p08_ --nocapture

# One database: written over HTTP, then read by a real optimization.step job.
export P08_DB="$work/chain.sqlite3"
run 1 cargo test --locked -p evo-http --test p0_8_trace_supply -- p08_a_ --nocapture
run 1 cargo test --locked -p evo-engine --test management_cancellation_v43 -- p08_a_ --ignored --nocapture
unset P08_DB

# Temporary entry rejection. A clean commit in a throwaway clone, because the
# trace exporter refuses to run from a dirty build.
git clone -q "$repo" "$work/entry"
cd "$work/entry"
git checkout -q "$base"
git apply "$here/entry-reject.patch"
git -c user.name=spike -c user.email=spike.invalid commit -qam temporary
cargo test --locked -p evo-engine -p evo-http --no-fail-fast --test service \
  --test trace_export_v45 --test trace_export_management_v45 --test candidate_review --test health_v1
git apply "$here/changes.patch"
if cargo test --locked -p evo-http --test p0_8_trace_supply -- p08_g_ p08_h_rejected --test-threads=1 >"$work/out.txt" 2>&1; then
  echo "entry rejection had no effect" >&2
  exit 1
fi
grep -q "0 passed; 2 failed" "$work/out.txt"
echo "all evidence commands behaved as recorded"
