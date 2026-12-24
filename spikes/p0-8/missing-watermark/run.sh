#!/usr/bin/env bash
# usage: run.sh <repository root> [--sweep]
# --sweep also runs the optional full run of the engine tests with no watermark
# row (sweep.sh); it takes much longer and most cases fail by design.
# Re-runs the evidence commands in a temporary worktree of the baseline, with its
# own target directory, and rewrites evidence/. A failing test command is recorded
# with its exit code and does not stop the script.
set -euo pipefail
repo=$(cd "${1:?usage: run.sh <repository root>}" && pwd)
here=$(cd "$(dirname "$0")" && pwd)
sweep=${2:-}
base=df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6
work=$(mktemp -d)
work=$(cd "$work" && pwd -P)
trap 'git -C "$repo" worktree remove --force "$work/tree" >/dev/null 2>&1 || true; rm -rf "$work"' EXIT
export TMPDIR="$work/tmp"
mkdir -p "$TMPDIR" "$work/smoke" "$work/stage" "$work/product" "$work/grant"
precheck=(python3 "$here/precheck_rowless_bindings.py" --compare)
git -C "$repo" worktree add --detach "$work/tree" "$base" >/dev/null
export CARGO_TARGET_DIR="$work/target" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
unset RSIA_PROBE_WATERMARK RSIA_PROBE_NO_OPEN
mkdir -p "$here/evidence"
cd "$work/tree"

pkg=(-p evo-engine -p evo-storage --no-fail-fast)
five=(--test exploration_v41 --test import_v41 --test replay_root_source_v43 --test streaming_evaluator --test replay)
step=(-p evo-engine --test management_cancellation_v43 -- never_revoked first_revocation --nocapture)

# Drop build noise and machine paths.
clean() {
    sed -E -e '/^ *(Compiling|Finished|Downloading|Downloaded|Locking|Updating|Blocking|Adding) /d' \
        -e "s#$here#spikes/p0-8/missing-watermark#g" -e "s#$work/tree/##g" -e "s#$work#<work>#g" -e 's#[^ ("]*/deps/##g' \
        -e 's#/(tmp|home|root|private|var)/[^ "):,]*#<path>#g'
}
# run <evidence file> <command...>: the command, its output and its exit code.
run() {
    local out="$here/evidence/$1.txt" rc=0
    shift
    echo "\$ $*" | clean >>"$out"
    "$@" >"$work/log" 2>&1 || rc=$?
    clean <"$work/log" >>"$out"
    echo "exit $rc" >>"$out"
    echo "$(basename "$out"): exit $rc"
}
start() { printf '# %s\n' "$2" >"$here/evidence/$1.txt"; }
reset_tree() { git checkout -q -- . && git clean -qfd crates; }

git apply "$here/repro.patch"
start restore-bare-row "baseline + repro.patch (tests only): kernel backup, then scripts/restore_backup.py"
run restore-bare-row cargo test --locked -p evo-engine --test bare_watermark_row_v42 -- --nocapture
start package-credential "baseline + repro.patch: a package credential saved with no row, then the level-0 row added"
run package-credential cargo test --locked -p evo-engine --test package_credential_before_row_v42 -- --nocapture
start before-product "baseline + repro.patch: management admission in a namespace with no state"
run before-product env TMPDIR="$work/product" cargo test --locked -p evo-engine --test birth_row_product_path_v42 -- --nocapture
run before-product "${precheck[@]}" "$work/product"
start stage-current "baseline + repro.patch: StageCurrent in a namespace that never had a row"
run stage-current env TMPDIR="$work/stage" cargo test --locked -p evo-engine --test stage_current_rowless_v42 -- --nocapture
run stage-current "${precheck[@]}" "$work/stage"
start entry-serve "baseline: scripts/smoke_cli.py unchanged, then a scan of every database it left"
run entry-serve cargo build --locked -p rsia
run entry-serve env TMPDIR="$work/smoke" python3 "$here/smoke_keep.py" scripts/smoke_cli.py "$CARGO_TARGET_DIR/debug/rsia"
run entry-serve python3 "$here/scan_null_watermarks.py" "$work/smoke"
run entry-serve "${precheck[@]}" "$work/smoke"
start before "baseline + repro.patch (tests only); nothing preset"
run before env RSIA_PROBE_WATERMARK=none cargo test --locked "${pkg[@]}" "${five[@]}"
run before env RSIA_PROBE_WATERMARK=none cargo test --locked "${step[@]}"

start zero-row "baseline + repro.patch (tests only); only the level-0 row preset"
run zero-row env RSIA_PROBE_WATERMARK=zero cargo test --locked "${pkg[@]}" "${five[@]}"
run zero-row env RSIA_PROBE_WATERMARK=zero cargo test --locked "${step[@]}"

git apply "$here/read-as-zero.patch"
start read-as-zero "control, not proposed: repro.patch + read-as-zero.patch; nothing preset"
run read-as-zero env RSIA_PROBE_WATERMARK=none cargo test --locked "${pkg[@]}" "${five[@]}"
run read-as-zero env RSIA_PROBE_WATERMARK=none cargo test --locked "${step[@]}"
reset_tree

git apply "$here/changes.patch"
start birth-row "changes.patch (birth-row prototype); nothing preset"
run birth-row env RSIA_PROBE_WATERMARK=none cargo test --locked "${pkg[@]}" "${five[@]}" --test birth_row_guard_v42
run birth-row env RSIA_PROBE_WATERMARK=none cargo test --locked "${step[@]}"
start birth-row-no-open "changes.patch; nothing preset and the import fixtures do not open the namespace"
run birth-row-no-open env RSIA_PROBE_WATERMARK=none RSIA_PROBE_NO_OPEN=1 cargo test --locked -p evo-engine --test import_v41
start product-path "changes.patch; management admission in a namespace with no state"
run product-path cargo test --locked -p evo-engine --test birth_row_product_path_v42 -- --nocapture
start serve "changes.patch; first start of rsia serve on a new data directory"
run serve cargo build --locked -p rsia
run serve python3 "$here/serve_probe.py" "$CARGO_TARGET_DIR/debug/rsia"
start birth-new "changes.patch; new cases"
run birth-new cargo test --locked -p evo-engine --test missing_watermark_v42 -- --nocapture
start limits "changes.patch; reads that stay stricter at level 0"
run limits cargo test --locked -p evo-engine --no-fail-fast --test seeds_v41 --test replay_economics -- level_zero --nocapture
start unit "changes.patch; library unit tests"
run unit cargo test --locked -p evo-engine --lib -- early_report_cannot_promote evidence::
start normal "changes.patch; fixtures keep their own watermark row"
run normal cargo test --locked "${pkg[@]}" "${five[@]}" --test management_cancellation_v43 --test optimization --test write_side_revocation_gate_v42 --test seeds_v41
start verdicts "changes.patch; every case of streaming_verdicts_v42, release build"
run verdicts cargo test --locked --release -p evo-engine --test streaming_verdicts_v42

reset_tree
python3 "$here/make_rowless_tests.py" "$work/tree"
git apply "$here/rowless-probes.patch"
start rowless-probes "baseline with the no-row test tree + rowless-probes.patch"
run rowless-probes env TMPDIR="$work/grant" RSIA_PROBE_NO_EXCERPTS=1 cargo test --locked -p evo-engine --test management_cancellation_v43 -- probe_grant_refused --nocapture
run rowless-probes env TMPDIR="$work/grant" cargo test --locked -p evo-engine --test management_cancellation_v43 -- probe_grant_refused --nocapture
run rowless-probes "${precheck[@]}" "$work/grant"
run rowless-probes cargo test --locked -p evo-engine --test step_terminal_classes_v42 -- probe_rowless --nocapture
reset_tree
if [ "$sweep" = --sweep ]; then
    start sweep "optional: every engine test binary of the baseline with no row, then a database scan"
    run sweep bash "$here/sweep.sh" "$work/tree" "$work/sweep"
    reset_tree
fi

# Separate runs with their own temporary worktrees; see each script's header.
for extra in attribution tighten tighten-full; do
    rc=0
    bash "$here/$extra.sh" "$repo" || rc=$?
    echo "$extra.sh: exit $rc"
done
