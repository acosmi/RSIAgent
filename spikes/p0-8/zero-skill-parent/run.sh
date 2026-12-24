#!/usr/bin/env bash
# usage: run.sh <repo-root> [evidence-output-dir]
# Re-runs every piece of evidence in a throw-away worktree of the baseline, with its
# own cargo target directory. P08_RELEASE=1 adds the release-build stack check.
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
test=zero_skill_parent_p08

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

# build <cargo args...>: prints the path of every test executable built.
build() {
  (cd "$wt" && cargo test --locked -p evo-engine "$@" --no-run) >"$tmp/build.log" 2>&1 ||
    { cat "$tmp/build.log" >&2; return 1; }
  sed -n 's/^ *Executable .*(\(.*\))$/\1/p' "$tmp/build.log"
}

# run <evidence-file> <label> <binary> <stack|default> <as: user|self> [args...]
run() {
  local file=$1 label=$2 bin=$3 stack=$4 who=$5 rc=0
  shift 5
  cp "$bin" "$tmp/run/t"
  chmod 755 "$tmp/run/t"
  local envs=(TMPDIR="$tmp/run/tmp" HOME="$tmp/run")
  [ "$stack" = default ] || envs+=(RUST_MIN_STACK="$stack")
  local cmd=(env -u RUST_MIN_STACK "${envs[@]}" timeout 1800 "$tmp/run/t" --nocapture --test-threads=1 "$@")
  [ "$who" = self ] && { chmod -R a+rwX "$tmp/run/tmp"; }
  (
    cd "$tmp/run"
    if [ "$who" = user ]; then as_user "${cmd[@]}"; else "${cmd[@]}"; fi
  ) >"$tmp/run.log" 2>&1 || rc=$?
  {
    echo "\$ [$label] RUST_MIN_STACK=$stack <test binary> --nocapture --test-threads=1 $*"
    sed -n '/^running /,$p' "$tmp/run.log" | sed "s#$tmp#<tmp>#g; s#$here#<report>#g; s#$repo#<repo>#g"
    echo "exit=$rc"
    echo
  } | tee -a "$out/$file"
}

# sweep <label> <binary>: the smallest stack at which the overflowing existing test passes.
sweep() {
  local label=$1 bin=$2 kib rc
  cp "$bin" "$tmp/run/t"
  chmod 755 "$tmp/run/t"
  for kib in 1024 1280 1536 1792 2048 2304 2560; do
    rc=0
    (
      cd "$tmp/run"
      as_user env RUST_MIN_STACK=$((kib * 1024)) TMPDIR="$tmp/run/tmp" HOME="$tmp/run" timeout 600 \
        "$tmp/run/t" --test-threads=1 forged_output_or_projection
    ) >"$tmp/run.log" 2>&1 || rc=$?
    # An unexpected failure must not be read as an overflow, nor an empty filter as a pass.
    grep -q 'has overflowed its stack' "$tmp/run.log" && note=overflow || note="$(grep -o 'test result: [a-zA-Z]*. [0-9]* passed; [0-9]* failed' "$tmp/run.log" || echo other)"
    echo "$label | ${kib} KiB | exit=$rc | $note" | tee -a "$out/12-stack-sweep.txt"
  done
}

reset() { git -C "$wt" reset --quiet --hard "$base" && git -C "$wt" clean --quiet -fd; }

# 6. A cancel between the committed reservation and the dispatch transaction. The
# probe patch adds a callback and one test on top of the final patch.
predispatch() {
  reset
  git -C "$wt" apply "$here/changes.patch"
  git -C "$wt" apply "$here/steps/predispatch-cancel.patch"
  bin=$(build --test "$test")
  run 13-predispatch-cancel.txt "final + probe" "$bin" 16777216 user cancel_after_a_reservation
}
# P08_ONLY=13 writes that one file and leaves the other evidence as it is.
if [ "${P08_ONLY:-}" = 13 ]; then
  rm -f "$out/13-predispatch-cancel.txt"
  predispatch
  exit 0
fi

rm -f "$out"/*.txt

# 1. Baseline product code (plus one diagnostic print), baseline public API only.
reset
git -C "$wt" apply "$here/steps/step0-baseline.patch" "$here/repro.patch"
bin=$(build --test "${test}_repro")
run 01-baseline.txt baseline "$bin" 16777216 user

# 2. One breakpoint after the other: each step adds exactly one fix (plus diagnostics).
n=2
for step in step1-evaluator-wiring step2-parent-digest step3-empty-body step4-zero-parent-score; do
  reset
  git -C "$wt" apply --include='crates/evo-engine/tests/*' "$here/changes.patch"
  git -C "$wt" apply "$here/steps/$step.patch"
  bin=$(build --test "$test")
  run "0$n-$step.txt" "$step" "$bin" 16777216 user zero_skill_parent_reaches
  n=$((n + 1))
done

# 3. Final patch: the whole new target, then the four existing targets at the default stack.
reset
git -C "$wt" apply "$here/changes.patch"
bin=$(build --test "$test")
run 06-final-new-tests.txt final "$bin" 16777216 user
for target in optimization management_cancellation_v43 config_precedence_development_v45 step_terminal_classes_v42; do
  bin=$(build --test "$target")
  run 07-regression.txt "final $target" "$bin" default user
done

# 3b. Why the two claim checks of the reference evaluator are not in the patch: with
# them (plain, or built and boxed outside `execute_side`) an existing target
# overflows the default 2 MiB debug stack. Expected exit: 134.
for variant in overflow-claim-checks overflow-claim-checks-boxed; do
  reset
  git -C "$wt" apply "$here/changes.patch"
  git -C "$wt" apply "$here/steps/$variant.patch"
  bin=$(build --test config_precedence_development_v45)
  run 11-stack-overflow.txt "final + $variant" "$bin" default user
done
# 3c. How much stack that one test needs: baseline, final patch, final patch + checks.
reset
bin=$(build --test config_precedence_development_v45)
sweep baseline "$bin"
git -C "$wt" apply "$here/changes.patch"
bin=$(build --test config_precedence_development_v45)
sweep "final patch" "$bin"
git -C "$wt" apply "$here/steps/overflow-claim-checks.patch"
bin=$(build --test config_precedence_development_v45)
sweep "final patch + claim checks" "$bin"

reset
git -C "$wt" apply "$here/changes.patch"

# 4. Stack need of the debug build on the new path.
bin=$(build --test "$test")
final_bin=$bin
run 08-stack.txt "debug, default stack" "$final_bin" default user zero_skill_parent_reaches
run 08-stack.txt "debug, 2.5 MiB" "$final_bin" 2621440 user zero_skill_parent_reaches
run 08-stack.txt "debug, identity_only path" "$final_bin" default user identity_only
if [ "${P08_RELEASE:-0}" = 1 ]; then
  bin=$(build --release --test "$test")
  run 08-stack.txt "release, default stack" "$bin" default user zero_skill_parent_reaches
  run 08-stack.txt "release, 1 MiB" "$bin" 1048576 user zero_skill_parent_reaches
fi

# 5. The real errors behind the refusals of the final patch (diagnostic prints added).
reset
git -C "$wt" apply --include='crates/evo-engine/tests/*' "$here/changes.patch"
git -C "$wt" apply "$here/steps/step5-final.patch"
bin=$(build --test "$test")
run 09-refusals.txt "final + diagnostics" "$bin" 16777216 user second_step
run 09-refusals.txt "final + diagnostics" "$bin" 16777216 user candidate_with_an_empty_body
run 09-refusals.txt "final + diagnostics" "$bin" 16777216 user cancel_between
run 09-refusals.txt "final + diagnostics" "$bin" 16777216 user revoke_a_source
run 09-refusals.txt "final + diagnostics" "$bin" 16777216 user a_reserved_call
# The evaluator under uid 0 (only observable when this script itself runs as root).
if [ "$(id -u)" -eq 0 ]; then
  run 10-uid-zero.txt "final + diagnostics, run as uid 0" "$bin" 16777216 self zero_skill_parent_reaches
fi
predispatch
echo "evidence written to <evidence-output-dir>"
