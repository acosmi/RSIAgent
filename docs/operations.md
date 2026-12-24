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

## Owner approval

No private keys and no signatures are used. The owner approves an object by writing one comment on GitHub in a web browser. A comment sent by an AI window goes through a GitHub App and never counts.

Which objects need it:

- a release tag;
- an `eval-config-*` tag;
- a budget authorization file, and a Gate 0 authorization record;
- `governance/plan2-manifest.json`.

To approve:

1. Ask a window for the line. It prints it with `scripts/owner_approval.py` (`line-file` or `line-tag`) and pastes it for you to copy.
2. In a web browser, signed in as `openwrok`, open any pull request of `openwrok/RSIAgent`. The phone app has not been checked; do not use it.
3. Paste the line into the comment box at the bottom of the **Conversation** tab. The comment must be that one line and nothing else. A review comment or a comment on a line of code is not read.
4. Press **Comment**. Then ask a window to run the check (`check-file` or `check-tag`). It answers with the address of your comment, or says why it refuses.

A line looks like one of these:

```
RSIA approve file <path> sha256 <64 characters>
RSIA approve tag <name> commit <40 characters> object <40 characters>
```

Do not edit the comment: an edited comment is refused. If you made a mistake, write a new comment. For each file or tag only your newest statement counts: a comment of yours that names it and also contains `rsia`, `approv`, `revok`, `批准` or `撤销` (in any letter case, not counting the name itself), and it is refused unless it is exactly one of the lines. Your other comments block nothing.

The approval counts from your first comment of an unbroken series of identical approvals. Writing the same line again does not move that time. A revocation, a different approval or a refused comment in between starts a new series.

To revoke, write one of these as a new comment, then ask a window to check that it is now refused (a misspelled path or name revokes nothing):

```
RSIA revoke file <path>
RSIA revoke tag <name>
```

What an approval does not prove:

- The check only recognises GitHub Apps. A comment sent with your personal access token, with an OAuth app token or by a `gh` command logged in as you looks the same as one typed in the browser, and so does one written by a tool driving your signed-in browser. Never give any of these to an automated window.
- A window can delete or edit comments. Deleting or editing away an approval makes the check fail. Deleting a revocation, or editing it so that it no longer names the object, brings the earlier approval back. Note the address of each approval you relied on in the pull request or release notes.
- It depends on the security of GitHub and of your account.
- It is not a signature. Do not call a release "signed". Release notes say `owner_approval: github_comment <address>` and `tag_signature: none`.
