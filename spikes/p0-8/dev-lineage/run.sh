#!/usr/bin/env bash
# usage: run.sh <repo-root> [evidence-output-dir]
# Re-runs every piece of evidence in a throw-away worktree of the baseline with the
# prerequisite patch applied, using its own cargo target directory.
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
    sed -n '/^running /,$p' "$tmp/run.log" | sed "s#$tmp#<tmp>#g; s#$here#<report>#g; s#$repo#<repo>#g"
    echo "exit=$rc"
    echo
  } >>"$out/$file"
  echo "[$label] $* exit=$rc"
}

reset() {
  git -C "$wt" reset --quiet --hard "$base"
  git -C "$wt" clean --quiet -fd
  git -C "$wt" apply --index "$here/prereq-zero-skill-parent.patch"
}
rm -f "$out"/*.txt

# 1. Before: baseline + prerequisite, plus two tests only.
reset
git -C "$wt" apply "$here/repro.patch"
bin=$(build --test zero_skill_parent_p08)
run 01-before.txt before "$bin" 16777216 repro_

# 2. Main patch.
reset
git -C "$wt" apply "$here/changes.patch"
bin=$(build --test dev_lineage_p08)
run 02-derive.txt main "$bin" 16777216 deriv
run 03-separation.txt main "$bin" 16777216 dev_and_formal
run 04-generations.txt main "$bin" 16777216 two_rounds
run 04-generations.txt main "$bin" 16777216 control_scope
run 05-parent-read.txt main "$bin" 16777216 second_generation
run 05-parent-read.txt main "$bin" 16777216 enable_does_not
run 06-revocation.txt main "$bin" 16777216 revoked_source
run 06-revocation.txt main "$bin" 16777216 candidate_record_staging
run 06-revocation.txt main "$bin" 16777216 revocation_reaches
run 06-revocation.txt main "$bin" 16777216 after_revocation

# 3. Existing targets on the main patch, default thread stack.
for target in zero_skill_parent_p08 optimization management_cancellation_v43 \
  config_precedence_development_v45 step_terminal_classes_v42 development_receipts \
  compiler_input_binding_v42 compiler_formal_binding_v42 compiler_preflight_atomic_v42 \
  formal_authority_v42 formal_candidate_dependency_binding_v42 release_store; do
  bin=$(build --test "$target")
  stack=default
  [ "$target" = zero_skill_parent_p08 ] && stack=16777216
  run 07-regression.txt "main $target" "$bin" "$stack"
done
bin=$(build --lib)
run 07-regression.txt "main lib unit tests" "$bin" default

# 4. Zero-skill read-back patch on top. Expected: one test of the prerequisite target
#    (second_step_after_revoking_an_unrelated_run_conflicts) now fails, see REPORT 2.6.
reset
git -C "$wt" apply "$here/changes.patch" "$here/zero-skill-readback.patch"
bin=$(build --test dev_lineage_p08)
run 08-readback.txt readback "$bin" 16777216 zero_skill_fallback
run 08-readback.txt readback "$bin" 16777216 after_revocation
run 08-readback.txt readback "$bin" 16777216 two_rounds
bin=$(build --test zero_skill_parent_p08)
run 09-readback-regression.txt "readback zero_skill_parent_p08" "$bin" 16777216
git -C "$wt" apply "$here/steps/diag-identity.patch"
bin=$(build --test dev_lineage_p08)
run 10-readback-diag.txt "readback + one diagnostic print" "$bin" 16777216 zero_skill_fallback
echo "evidence written to <evidence-output-dir>"
