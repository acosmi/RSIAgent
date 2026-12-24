#!/usr/bin/env bash
# Re-runs every piece of evidence of the output-contract spike on a clean
# temporary worktree of the baseline, with its own target directory.
# usage: run.sh <repository root> [evidence output directory] [all|core|regression]
#   core        the evidence the report rests on (resume, cases, edits)
#   regression  the existing test targets and the library tests
#   all         both (default)
# Needs: git, cargo, python3; setpriv when run as root. P0_8_SHARED names a
# directory every uid can traverse (default /var/tmp).
set -euo pipefail

repo=$(cd "$1" && pwd)
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
base=df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6
work=$(mktemp -d)
out=${2:-$(mktemp -d)}
stage=${3:-all}
case $stage in
  all | core | regression) ;;
  *)
    echo "unknown stage: $stage" >&2
    exit 2
    ;;
esac
mkdir -p "$out"
out=$(cd "$out" && pwd)
shared=$(mktemp -d "${P0_8_SHARED:-/var/tmp}/p08-oc.XXXXXX")
chmod 755 "$shared"
mkdir "$shared/tmp"
chmod 1777 "$shared/tmp"
cleanup() {
  git -C "$repo" worktree remove --force "$work/wt" >/dev/null 2>&1 || true
  rm -rf "$work" "$shared"
}
trap cleanup EXIT

git -C "$repo" worktree add --detach "$work/wt" "$base" >/dev/null
cd "$work/wt"
export CARGO_TARGET_DIR="$work/target" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0

clean() {
  sed -E -e "s#$work/target#<target>#g" -e "s#$work/wt#<worktree>#g" \
    -e "s#$shared#<shared>#g" -e "s#${CARGO_HOME:-$HOME/.cargo}#<cargo-home>#g" \
    -e '/^ *(Compiling|Downloaded|Downloading|Blocking|Finished|Locking|Updating)/d'
}
binary_of() { # <log> <target name>
  sed -nE "s#^ *Executable tests/$2\.rs \((.*)\)#\1#p" "$1"
}
record() { # <evidence file> <command...>
  local file=$1 status=0
  shift
  echo "\$ $*" | clean >>"$out/$file"
  "$@" >"$work/last.log" 2>&1 || status=$?
  clean <"$work/last.log" >>"$out/$file"
  echo "exit=$status" >>"$out/$file"
  return "$status"
}
build_optimization() { # <copy name>
  cargo test --locked -p evo-engine --test optimization --no-run >"$work/build.log" 2>&1
  cp "$(binary_of "$work/build.log" optimization)" "$shared/$1"
  chmod 755 "$shared/$1"
}

step_test=g1_step_requires_journal_and_reaches_development_candidate_without_active_state

core_stage() {
# 1. baseline plus the reproduction test only, then the change.
git apply "$here/repro.patch"
build_optimization opt_base
git apply -R "$here/repro.patch"
git apply "$here/changes.patch"
build_optimization opt_new

# 2. a step interrupted by one build and resumed by another.
: >"$out/resume.txt"
for pair in "base base" "base new" "new new"; do
  read -r writer reader <<<"$pair"
  dir=$(mktemp -d "$shared/tmp/r.XXXXXX")
  echo "=== written by: $writer, resumed by: $reader" >>"$out/resume.txt"
  record resume.txt env P0_8_DIR="$dir" P0_8_PHASE=write "$shared/opt_$writer" --exact "$step_test" --nocapture
  record resume.txt env P0_8_DIR="$dir" P0_8_PHASE=resume "$shared/opt_$reader" --exact "$step_test" --nocapture
done

# 3. the answers, through the management job and the persistent broker.
: >"$out/cases.txt"
record cases.txt cargo test --locked -p evo-engine --test management_cancellation_v43 -- p0_8 --nocapture
grep -v '^JOB_BODY ' "$out/cases.txt" >"$work/cases.txt"
grep '^JOB_BODY ' "$out/cases.txt" | sed 's/^JOB_BODY //' |
  python3 -I -c 'import json,sys
job=json.load(sys.stdin)
print("job body keys:", sorted(job))
print("result:", job["result"])
print("state:", job["state"], "error_code:", job["error_code"])
print("byte-count field present:", any("bytes" in k for k in job) or "output_bytes" in json.dumps(job))' >>"$work/cases.txt"
cp "$work/cases.txt" "$out/cases.txt"

# 4. well-formed answers on a non-empty parent, one batch, a ranking answer.
: >"$out/edits.txt"
record edits.txt "$shared/opt_new" --exact "$step_test" --nocapture

# the lines the report rests on.
grep -q '^resume response_saved: outcome=Rejected { class: StepError { error: Conflict } }' "$out/resume.txt"
grep -q '^resume step_completed: outcome=candidate model_calls=0' "$out/resume.txt"
grep -q '^test output_contract_probe::p0_8_output_contract_cases \.\.\. ok' "$out/cases.txt"
grep -q '^EDIT boundary_offset_insert .*terminal=candidate' "$out/edits.txt"
}

regression_stage() {
# 5. every evo-engine test target that drives an optimization step, and the
# library tests.
targets=()
for name in $(cat "$here/targets.txt"); do targets+=(--test "$name"); done
: >"$out/regression.txt"
status=0
record regression.txt cargo test --locked -p evo-engine --no-fail-fast --lib "${targets[@]}" || status=$?
cp "$work/last.log" "$work/regression.log"
failed=$(sed -nE 's/^ *`-p evo-engine --test ([a-z0-9_]+)`$/\1/p; s/^error: test failed, to rerun pass `-p evo-engine --test ([a-z0-9_]+)`$/\1/p' "$work/regression.log" | sort -u)
if [ "$status" -ne 0 ]; then
  lib=
  if grep -qE -- "-p evo-engine --lib" "$work/regression.log"; then lib=lib; fi
  [ "$(id -u)" -eq 0 ] && [ -n "$lib$failed" ] || exit "$status"
  # Some targets need a non-zero uid; run exactly those again as nobody.
  : >"$out/regression-nonroot.txt"
  for name in $lib $failed; do
    if [ "$name" = lib ]; then
      cargo test --locked -p evo-engine --lib --no-run >"$work/build.log" 2>&1
      binary=$(sed -nE 's#^ *Executable unittests src/lib\.rs \((.*)\)#\1#p' "$work/build.log")
    else
      cargo test --locked -p evo-engine --test "$name" --no-run >"$work/build.log" 2>&1
      binary=$(binary_of "$work/build.log" "$name")
    fi
    cp "$binary" "$shared/$name"
    chmod 755 "$shared/$name"
    echo "=== $name" >>"$out/regression-nonroot.txt"
    record regression-nonroot.txt setpriv --reuid=65534 --regid=65534 --clear-groups \
      env -C "$shared/tmp" HOME="$shared/tmp" TMPDIR="$shared/tmp" "$shared/$name"
  done
fi

if [ -f "$out/regression-nonroot.txt" ]; then
  if grep -qE '^test result: FAILED|^exit=[1-9]' "$out/regression-nonroot.txt"; then exit 1; fi
fi
}

if [ "$stage" = regression ]; then
  git apply "$here/changes.patch"
else
  core_stage
fi
if [ "$stage" != core ]; then regression_stage; fi
echo "evidence written to $out"
