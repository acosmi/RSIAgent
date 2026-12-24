#!/usr/bin/env bash
# usage: run.sh <repo-root> [evidence-output-dir]
# Re-runs every piece of evidence in a throw-away worktree of the baseline with the two
# prerequisite patches applied, using its own cargo target directory.
# SKIP_REGRESSION=1 leaves out the regression targets and any 07-regression.txt already there.
# exit=0 in the output means no assertion failed; several cases only print what they observe.
set -euo pipefail

repo=$(cd "${1:?usage: run.sh <repo-root> [evidence-output-dir]}" && pwd)
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
base=df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6
tmp=$(mktemp -d)
out=${2:-$(mktemp -d)}
mkdir -p "$out" "$tmp/run/tmp"
out=$(cd "$out" && pwd)
export CARGO_TARGET_DIR="$tmp/target" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
git -C "$repo" worktree add --quiet --detach "$tmp/wt" "$base"
trap 'git -C "$repo" worktree remove --force "$tmp/wt"; rm -rf "$tmp"' EXIT
wt="$tmp/wt"

# The configuration evaluator refuses uid 0, so root runs the built binary as nobody.
as_user() {
  if [ "$(id -u)" -eq 0 ]; then
    chmod 755 "$tmp" "$tmp/run"
    chown -R 65534:65534 "$tmp/run"
    setpriv --reuid=65534 --regid=65534 --clear-groups "$@"
  else
    "$@"
  fi
}

# build <cargo target args...>: prints the path of the test executable.
build() {
  (cd "$wt" && cargo test --locked -p evo-engine "$@" --no-run) >"$tmp/build.log" 2>&1 ||
    { cat "$tmp/build.log" >&2; return 1; }
  sed -n 's/^ *Executable .*(\(.*\))$/\1/p' "$tmp/build.log"
}

# run <evidence-file> <label> <binary> <stack|default> [test args...]
# A failing test run is recorded (exit=N) and does not stop the script.
run() {
  local file=$1 label=$2 bin=$3 stack=$4 rc=0
  shift 4
  cp "$bin" "$tmp/run/t"
  chmod 755 "$tmp/run/t"
  local envs=(TMPDIR="$tmp/run/tmp" HOME="$tmp/run")
  [ "$stack" = default ] || envs+=(RUST_MIN_STACK="$stack")
  (
    cd "$tmp/run"
    as_user env -u RUST_MIN_STACK "${envs[@]}" timeout 1800 "$tmp/run/t" \
      --nocapture --test-threads=1 "$@"
  ) >"$tmp/run.log" 2>&1 || rc=$?
  {
    echo "\$ [$label] RUST_MIN_STACK=$stack <test binary> --nocapture --test-threads=1 $*"
    sed -n '/^running /,$p' "$tmp/run.log" | grep -v '^ *task=' |
      sed "s#$tmp#<tmp>#g; s#$here#<report>#g; s#$repo#<repo>#g; s/^\(thread '[^']*'\) ([0-9]*)/\1/"
    echo "exit=$rc"
    echo
  } >>"$out/$file"
  echo "[$label] $* exit=$rc"
}

reset() {
  git -C "$wt" reset --quiet --hard "$base"
  git -C "$wt" clean --quiet -fd
  git -C "$wt" apply --index "$here/prereq-1-zero-skill-parent.patch" "$here/prereq-2-dev-lineage.patch"
}
# Clear only what this run writes; 14-stack-control.txt comes from steps/stack-control.sh.
for n in 01 02 03 04 05 06 07 08 09 10 11 12 13; do
  if [ "$n" = 07 ] && [ "${SKIP_REGRESSION:-0}" = 1 ]; then continue; fi
  rm -f "$out/$n"-*.txt
done

# 1. Baseline + prerequisites, plus tests only (no product change of this probe).
reset
git -C "$wt" apply "$here/repro.patch"
bin=$(build --test exploration_a4_parent_p08)
run 01-parent-authority.txt prereqs "$bin" 16777216 candidate_parent_before_and_after_enable
run 01-parent-authority.txt prereqs "$bin" 16777216 lineage_sources_in_the_selection
run 02-compiler-derivation.txt prereqs "$bin" 16777216 derived_compiler
run 02-compiler-derivation.txt prereqs "$bin" 16777216 deeper_node_template
run 03-attribution.txt prereqs "$bin" 16777216 a_losing_candidate
run 03-attribution.txt prereqs "$bin" 16777216 a_keep_incumbent
run 04-revocation.txt prereqs "$bin" 16777216 revoked_
run 09-control-sources.txt prereqs "$bin" 16777216 control_with_one_run
run 12-revoke-cleanup.txt prereqs "$bin" 16777216 cleanup_after
run 13-deepen-cleanup.txt prereqs "$bin" 16777216 deepen_residue

# 2. Spike switches (admission on the exploration path, lineage-aware gate).
reset
git -C "$wt" apply "$here/changes.patch"
bin=$(build --test exploration_a4_admission_p08)
run 05-observation-gate.txt changes "$bin" 16777216 gate_accepts
run 05-observation-gate.txt changes "$bin" 16777216 third_generation
run 06-admission.txt changes "$bin" 16777216 ruled_admission_admits
run 06-admission.txt changes "$bin" 16777216 ruled_admission_enabling
run 06-admission.txt changes "$bin" 16777216 authority_without_enabling
run 06-admission.txt changes "$bin" 16777216 three_steps_at_once
run 10-restart.txt changes "$bin" 16777216 restart_after
run 11-dispatch-queue.txt changes "$bin" 16777216 three_jobs

# 3. The same, plus two diagnostic prints for errors the coordinator does not keep.
git -C "$wt" apply "$here/steps/diag-errors.patch"
bin=$(build --test exploration_a4_admission_p08)
run 08-diag.txt "changes + diagnostic prints" "$bin" 16777216 gate_accepts
run 08-diag.txt "changes + diagnostic prints" "$bin" 16777216 three_steps_at_once
git -C "$wt" apply --reverse "$here/steps/diag-errors.patch"

# 4. Existing targets with every patch applied.
if [ "${SKIP_REGRESSION:-0}" != 1 ]; then
  for target in config_precedence_development_v45 dev_lineage_p08 zero_skill_parent_p08 \
    exploration_v41 exploration_trust_v42 exploration_legal_actions_v42 \
    exploration_start_after_dispatch_v42 exploration_recovery_counting_v42 \
    exploration_postpaid_v42 development_receipts step_terminal_classes_v42; do
    bin=$(build --test "$target")
    stack=default
    case $target in dev_lineage_p08 | zero_skill_parent_p08) stack=16777216 ;; esac
    run 07-regression.txt "changes $target" "$bin" "$stack"
  done
fi
echo "evidence written to <evidence-output-dir>"
