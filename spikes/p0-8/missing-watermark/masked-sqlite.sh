#!/usr/bin/env bash
# usage: masked-sqlite.sh <repository root> <directory with a python3 on SQLite < 3.55>
# The cases masked.sh could not separate stop while comparing an archived
# database read through python3: SQLite 3.55 gives a hidden FTS column the type
# BLOB, the archive has an empty type. Runs their two targets with the given
# python3 on both variants. Rewrites evidence/masked-sqlite.txt.
set -euo pipefail
repo=$(cd "${1:?usage: masked-sqlite.sh <repository root> <python3 directory>}" && pwd)
bin=${2:?usage: masked-sqlite.sh <repository root> <python3 directory>}
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
work=$(cd "$work" && pwd -P)
trap 'cd /; git -C "$repo" worktree remove --force "$work/tree" >/dev/null 2>&1 || true; rm -rf "$work"' EXIT
git -C "$repo" worktree add --detach "$work/tree" df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6 >/dev/null
export CARGO_TARGET_DIR="$work/target" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
mkdir "$work/bin"
ln -s "$bin/python3" "$work/bin/python3"
version='import sqlite3; print("python3 with SQLite", sqlite3.sqlite_version)'
out="$here/evidence/masked-sqlite.txt"
{ echo "# default: $(python3 -c "$version")"; } >"$out"
export PATH="$work/bin:$PATH"
echo "# used here: $(python3 -c "$version")" >>"$out"
cd "$work/tree"
cmd=(cargo test --locked -p evo-engine --no-fail-fast --test early_stop_certificate_binding_v42 --test replay_economics)
one() {
    local rc=0
    "${cmd[@]}" >"$work/log" 2>&1 || rc=$?
    {
        echo "# $1"
        echo "\$ ${cmd[*]}"
        grep -E '^test |^test result|panicked at' "$work/log" | sort
        echo "exit $rc"
    } >>"$out"
    echo "$1: exit $rc"
}
one baseline
git apply "$here/tighten.patch"
one tighten.patch
