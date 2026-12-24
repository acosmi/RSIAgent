#!/usr/bin/env bash
# Control for the stack overflow in evidence/07-regression.txt: which patch makes
# exploration_recovery_counting_v42 overflow the default 2 MiB test thread stack.
# usage: stack-control.sh <repo-root>
# Builds the target four times and prints one line per run, then runs the other
# targets that have overflowed the default stack before. A checkout is registered
# under the repository's .git and removed at the end.
set -uo pipefail
repo=$(cd "${1:?usage: stack-control.sh <repo-root>}" && pwd)
here=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
base=df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6
tmp=$(mktemp -d); wt="$tmp/wt"; mkdir -p "$tmp/run/tmp"
export CARGO_TARGET_DIR="$tmp/target" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
git -C "$repo" worktree add --quiet --detach "$wt" "$base" || exit 1
trap 'git -C "$repo" worktree remove --force "$wt"; rm -rf "$tmp"' EXIT
case_=a_valid_repair_leaves_its_failed_node_as_it_was_and_counts_as_the_replay_counts_it
pre1="$here/prereq-1-zero-skill-parent.patch"; pre2="$here/prereq-2-dev-lineage.patch"

# The configuration evaluator refuses uid 0, so root runs the built binary as nobody.
as_user() {
  if [ "$(id -u)" -eq 0 ]; then
    chmod 755 "$tmp" "$tmp/run"; chown -R 65534:65534 "$tmp/run"
    setpriv --reuid=65534 --regid=65534 --clear-groups "$@"
  else "$@"; fi
}
# run <stack|default> <test args...>
run() {
  local stack=$1; shift
  local envs=(TMPDIR="$tmp/run/tmp" HOME="$tmp/run")
  [ "$stack" = default ] || envs+=(RUST_MIN_STACK="$stack")
  (cd "$tmp/run" && as_user env -u RUST_MIN_STACK "${envs[@]}" timeout 1700 "$tmp/run/t" --test-threads=1 "$@") >"$tmp/run.log" 2>&1
}
# build <target>: leaves the test binary at $tmp/run/t
build() {
  (cd "$wt" && cargo test --locked -p evo-engine --test "$1" --no-run) >"$tmp/build.log" 2>&1 ||
    { cat "$tmp/build.log" >&2; exit 1; }
  cp "$(sed -n 's/^ *Executable .*(\(.*\))$/\1/p' "$tmp/build.log")" "$tmp/run/t"; chmod 755 "$tmp/run/t"
}
for v in base prereq-1 prereqs changes; do
  git -C "$wt" reset --quiet --hard "$base"; git -C "$wt" clean --quiet -fd
  case $v in
    prereq-1) git -C "$wt" apply "$pre1" ;;
    prereqs) git -C "$wt" apply --index "$pre1" "$pre2" ;;
    changes) git -C "$wt" apply --index "$pre1" "$pre2" && git -C "$wt" apply "$here/changes.patch" ;;
  esac || exit 1
  build exploration_recovery_counting_v42
  for stack in 1572864 1835008 default 2359296 2621440 3145728 4194304; do
    run "$stack" --exact "$case_"; echo "$v one case, stack=$stack exit=$?"
  done
  run default; echo "$v whole target, stack=default exit=$? $(grep -E '^test result' "$tmp/run.log")"
done
run 16777216; echo "changes whole target, stack=16777216 exit=$? $(grep -E '^test result' "$tmp/run.log")"
for target in meta_trial_v42 monitoring monitoring_consolidation_v42; do
  build "$target"
  run default; echo "changes $target, stack=default exit=$? $(grep -E '^test result' "$tmp/run.log")"
done
