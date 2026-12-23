# Operations

## Toolchain

CI and every working environment use the same versions.

| Tool | Version | Check |
|---|---|---|
| Python | 3.12 | `python3 --version` |
| Node | 26.10.0 | `node --version` |
| Rust | 1.98.1 (pinned in `rust-toolchain.toml`) | `rustc --version` |
| `ssh-keygen` | OpenSSH | `command -v ssh-keygen` |
| `gh` | GitHub CLI | `gh --version` |

## Clones carry full history and tags

Every clone used for implementation or verification holds the full history and all tags. Shallow clones are not allowed: ancestry checks do not hold on them.

Check:

```sh
git rev-parse --is-shallow-repository   # must print: false
git ls-remote --tags origin             # tags on the remote
git tag --list                          # must include all of them
```

Fix:

```sh
git fetch --unshallow --tags origin     # only when the check above printed: true
git fetch --tags origin                 # otherwise
```

Do not clone with `--depth`, `--shallow-since`, `--shallow-exclude` or `--no-tags`.

## Git ancestry of recorded merges

```sh
python3 scripts/check_support_scope.py --repo-root . --verify-git-ancestry HEAD
```

It checks every record's `merged_sha` against git (A0A-03a) and refuses a shallow clone with `shallow_clone_not_supported`. A record that fails needs a matching entry in `reports/support-scope-ancestry-exceptions.json`; an entry for a record that passes is refused too (A0A-04). Both `scripts/check_support_scope.py` and `crates/evo-core/tests/support_scope.rs` pin the SHA-256 of that file. A clone that holds extra objects fetched from another repository can fail the check (a source commit recorded as missing is then present); this is expected.

To move `checked_at_sha`, set `P` to the `main` commit the pull request is based on (its parent), then:

```sh
F=reports/support-scope-ancestry-exceptions.json
OLD=$(sha256sum $F | cut -d' ' -f1)
sed -i "s/\"checked_at_sha\": \"[0-9a-f]*\"/\"checked_at_sha\": \"$P\"/" $F
NEW=$(sha256sum $F | cut -d' ' -f1)
sed -i "s/$OLD/$NEW/" scripts/check_support_scope.py crates/evo-core/tests/support_scope.rs
python3 scripts/check_support_scope.py --repo-root . --verify-git-ancestry $P   # recomputes every predicate at P
python3 scripts/check_support_scope.py --repo-root . --verify-git-ancestry HEAD
cargo test -p evo-core --locked --test support_scope
```
