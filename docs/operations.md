# Operations

## Toolchain

CI and every working environment use the same versions.

| Tool | Version | Check |
|---|---|---|
| Python | 3.12 | `python3 --version` |
| Node | 26.10.0 | `node --version` |
| Rust | 1.98.1 (pinned in `rust-toolchain.toml`) | `rustc --version` |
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
python3 scripts/check_support_scope.py --repo-root . --verify-git-ancestry $P
python3 scripts/check_support_scope.py --repo-root . --verify-git-ancestry HEAD
cargo test -p evo-core --locked --test support_scope
```

## Owner approval

**Status: not yet confirmed.** No comment typed by the owner has been checked yet. Until one has, and its address is written here: the release commit is not fixed, no release or `eval-config-*` tag is created, no budget, Gate 0, L1 or L2 authorization is relied on, and `governance/plan2-manifest.json` is not merged.

No private keys and no signatures are used. The owner approves something by writing one comment on GitHub in a web browser. The rule is that a comment sent through a GitHub App, as the AI windows send theirs, does not count.

These need it:

- a release tag;
- an `eval-config-*` tag;
- a budget authorization file, and an authorization record for Gate 0, L1 or L2;
- `governance/plan2-manifest.json`.

To approve:

1. Ask a window for the line. It runs `scripts/owner_approval.py` (`line-file` or `line-tag`) and gives you the line in a code block, together with a sentence, and a link. A window never posts a comment that is only the line. For a tag it also shows you the tag's text.
2. Open the link and read the file. Check that the address starts with `https://github.com/openwrok/RSIAgent/`, and that both the commit and the file path in it are the ones in the line. For a tag, read the commit and the tag's text: if the tag object is already on GitHub, the second address shows that text; otherwise you see it only as the window shows it.
3. In a web browser, signed in as `openwrok`, open any pull request of `openwrok/RSIAgent`. Do not use the phone app (not checked).
4. Paste the line into the comment box at the bottom of the **Conversation** tab, with nothing else.
5. Press **Comment**, not **Close with comment**. Never approve by replying to a notification e-mail.
6. Ask a window to run the check (`check-file` or `check-tag`). It answers with the address of your comment, or says why it refuses. If comments are being written at that moment it refuses; run it again.

A line looks like one of these:

```
RSIA approve file <path> commit <40 characters> sha256 <64 characters>
RSIA approve tag <name> commit <40 characters> object <40 characters>
```

Do not edit the comment: an edited comment is refused. If you made a mistake, delete the comment and write a new one. For each file or tag only your newest statement counts. A statement is one of the lines, or any comment of yours that names the file or tag and has one of these words: `RSIA`, `approve`, `revoke`, `withdraw`, `cancel`, `reject`, `批准`, `撤销`, `撤銷`, `撤回`, `作废`, `取消`, `收回` (they also count inside longer words and names, except `RSIAgent`); a statement that is not exactly a line is refused. So an unrelated comment of yours can block an approval. Delete that comment. Do not approve again instead: that moves the time.

The approval counts from your first comment of an unbroken series of identical approvals. Writing the same approval again does not move that time. A revocation, a different approval or a refused comment in between starts a new series.

To revoke, write one of these as a new comment, then ask a window to check that it is now refused (a misspelled path or name revokes nothing):

```
RSIA revoke file <path>
RSIA revoke tag <name>
```

What an approval does not prove:

- The check only recognises GitHub Apps. A comment sent with your personal access token, with an OAuth app token or by a `gh` command logged in as you looks the same as one typed in the browser, and so does one written by a tool driving your signed-in browser. Never give any of these to an automated window, and never store a personal token as a repository secret.
- Whoever can read your mailbox can post as you by replying to a notification. Never give a window access to your mailbox.
- An edit made within the same second as the comment cannot be seen.
- A window can delete or edit comments. Deleting or editing away an approval makes the check fail or moves its time later. Deleting a revocation, or editing it so that it no longer names the file or tag, brings the earlier approval back and can move its time back. Note the address of every approval and revocation you rely on in the pull request or release notes.
- The check itself lives in the repository, so a window could change it. A change to `scripts/owner_approval.py`, or to the parts of `scripts/verify_v101_release.py` and `scripts/validate_budget_authorization.py` that call it, goes into its own pull request, is reviewed by someone who did not write it, and you are told before it is merged. Whoever wants to be sure opens the comment on GitHub and compares.
- It depends on the security of GitHub and of your account.
- It is not a signature. Do not call a release "signed". Release notes say `owner_approval: github_comment <address>` and `tag_signature: none`.
