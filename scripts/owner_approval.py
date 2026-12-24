#!/usr/bin/env python3
"""Owner approval by one GitHub comment, typed in the web page (plan2:A0A-13, plan2:D-108, plan2:D-117).

The owner writes one line as a conversation comment on a pull request of the canonical repository:

    RSIA approve file <repo path> commit <40 hex> sha256 <64 hex>
    RSIA approve tag <tag name> commit <40 hex> object <40 hex>
    RSIA revoke file <repo path>
    RSIA revoke tag <tag name>

GitHub records on every comment whether it was made through a GitHub App
(`performed_via_github_app`). AI windows post through an app under the owner's account; a comment
typed in the browser carries null.

A well-formed line is a statement about the file path or tag name it gives; a revoke also about a
name it ends with after a "/", so that a revoke typed with a longer path is not lost. Any other owner comment
is a statement about a subject when it names it and, outside the name, has a statement word, so that
a mistyped revoke still counts. The newest such statement decides and must be exactly one of the
lines above. The approval counts from the first of the unbroken run of identical approvals that ends
there. For a file, the commit in the line is where the owner could read it: the file there must have
the approved digest, and so must the file being checked, at whatever commit.

The only source is the conversation comments (the issues/comments endpoint), read in full twice on
every check; the two readings must agree. Review comments, reviews and commit comments are not read.
GraphQL fields that would show same-second edits and e-mail replies are not read, because the
windows' GitHub access is REST only. Everything fails closed.
"""
from __future__ import annotations

import argparse
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from typing import Any, Sequence

REPOSITORY = "openwrok/RSIAgent"
OWNER_ID = 367355690
PER_PAGE = 100
MAX_PAGES = 1000

# A path or tag name in a statement: ASCII only. It cannot end with ".", so that a full stop after a
# revoke does not turn it into a well-formed statement about another name.
NAME = r"[A-Za-z0-9._/-]*[A-Za-z0-9_/-]"
NAME_RE = re.compile(NAME)
OID_RE = re.compile(r"[0-9a-f]{40}")
TIME_RE = re.compile(r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z")
STATEMENT_RES = (
    re.compile(
        rf"RSIA (?P<verb>approve) (?P<kind>file) (?P<name>{NAME}) commit (?P<commit>[0-9a-f]{{40}})"
        r" sha256 (?P<digest>[0-9a-f]{64})"
    ),
    re.compile(
        rf"RSIA (?P<verb>approve) (?P<kind>tag) (?P<name>{NAME}) commit (?P<commit>[0-9a-f]{{40}})"
        r" object (?P<object>[0-9a-f]{40})"
    ),
    re.compile(rf"RSIA (?P<verb>revoke) (?P<kind>file|tag) (?P<name>{NAME})"),
)
# A comment that is not a well-formed line, names the subject and has one of these words outside the
# name is a statement about it. "RSIAgent" is the project's name, not the word. The owner writes Chinese.
STATEMENT_WORDS_RE = re.compile(
    r"rsia(?!gent)|approv|revok|withdraw|cancel|批准|撤销|撤回|作废|撤銷|reject|取消|收回", re.IGNORECASE
)


class ApprovalError(Exception):
    """Refusal with a stable machine-readable code."""

    def __init__(self, code: str, message: str) -> None:
        super().__init__(f"{code}: {message}")
        self.code = code
        self.message = message


@dataclass(frozen=True)
class Comment:
    comment_id: int
    url: str
    created_at: str
    updated_at: str
    body: str


@dataclass(frozen=True)
class Approval:
    comment_id: int  # the deciding, newest statement
    url: str
    created_at: str
    effective_at: str  # time of the approval: the first comment of the run that ends at the deciding one
    effective_comment_id: int
    effective_url: str
    object_id: str | None = None  # tags only
    commit: str | None = None  # tags only
    tag_bytes: bytes | None = None  # tags only: the object whose hash is object_id

    def as_dict(self) -> dict[str, Any]:
        return {
            "comment_id": self.comment_id,
            "url": self.url,
            "created_at": self.created_at,
            "effective_at": self.effective_at,
            "effective_comment_id": self.effective_comment_id,
            "effective_url": self.effective_url,
        }


# ---- comments -----------------------------------------------------------------------------------


def _run_gh(args: list[str]) -> subprocess.CompletedProcess[bytes]:
    return subprocess.run(["gh", *args], stdin=subprocess.DEVNULL, capture_output=True, check=False, timeout=60)


def _source_error(message: str) -> ApprovalError:
    return ApprovalError("approval_source_error", message)


def _fetch_page(page: int) -> list[Any]:
    endpoint = f"repos/{REPOSITORY}/issues/comments?per_page={PER_PAGE}&page={page}&sort=created&direction=asc"
    try:
        proc = _run_gh(["api", "--hostname", "github.com", endpoint])
    except (OSError, subprocess.SubprocessError) as exc:
        raise _source_error(f"cannot run gh for comment page {page}: {exc}") from exc
    if proc.returncode != 0:
        detail = proc.stderr.decode("utf-8", errors="replace").strip() or f"exit {proc.returncode}"
        raise _source_error(f"gh api failed on comment page {page}: {detail}")
    try:
        data = json.loads(proc.stdout.decode("utf-8"))
    except ValueError as exc:
        raise _source_error(f"comment page {page} is not JSON: {exc}") from exc
    if not isinstance(data, list):
        raise _source_error(f"comment page {page} is not a list")
    return data


def _read_comments() -> list[tuple[Comment, int | None, bool]]:
    """One reading of the complete list: each comment, its author's id, and whether no app made it."""
    seen: set[int] = set()
    listed: list[tuple[Comment, int | None, bool]] = []
    for page in range(1, MAX_PAGES + 1):
        items = _fetch_page(page)
        if not items:
            return listed
        for item in items:
            try:
                comment = Comment(
                    item["id"], item["html_url"], item["created_at"], item["updated_at"], item["body"]
                )
                user = item["user"]
                user_id = None if user is None else user["id"]
                app = item["performed_via_github_app"]
            except (KeyError, TypeError) as exc:
                raise _source_error(f"comment on page {page} lacks a required key: {exc!r}") from exc
            if (
                type(comment.comment_id) is not int
                or not all(isinstance(value, str) for value in (comment.url, comment.body))
                or not all(
                    isinstance(value, str) and TIME_RE.fullmatch(value)
                    for value in (comment.created_at, comment.updated_at)
                )
            ):
                raise _source_error(f"comment on page {page} has a value of the wrong form")
            if comment.comment_id in seen:
                raise _source_error(f"comment {comment.comment_id} was listed twice")
            seen.add(comment.comment_id)
            listed.append((comment, user_id if type(user_id) is int else None, app is None))
    raise _source_error(f"the comment list did not end within {MAX_PAGES} pages")


def owner_comments() -> list[Comment]:
    """Return the comments the owner typed outside any GitHub App."""
    listed = _read_comments()
    # A deletion while pages are read moves a later comment onto a page already read. Read again.
    if _read_comments() != listed:
        raise _source_error("the comments changed between two readings; run the check again")
    return [comment for comment, user_id, no_app in listed if user_id == OWNER_ID and no_app]


def _parse(body: str) -> dict[str, str] | None:
    """The statement a whole comment body makes, or None. One trailing LF or CRLF is allowed."""
    if body.endswith("\n"):
        body = body[:-2] if body.endswith("\r\n") else body[:-1]
    for pattern in STATEMENT_RES:
        match = pattern.fullmatch(body)
        if match:
            return match.groupdict()
    return None


def _concerns(body: str, name: str) -> bool:
    """Is this owner comment a statement, right or mistyped, about that file path or tag name?"""
    statement = _parse(body)
    if statement is not None:
        given = statement["name"]
        for prefix in ("./", "/", "refs/tags/"):
            if given.startswith(prefix):
                given = given[len(prefix) :]
                break
        given, wanted = given.removesuffix("/").lower(), name.lower()
        # A revoke such as "owner/repository/<name>" or "../<name>" means this name; it is then refused.
        return given == wanted or (statement["verb"] == "revoke" and given.endswith(f"/{wanted}"))
    # The whole name, also at the end of a URL: a longer name that starts or ends with it is another.
    mention = rf"(?<![A-Za-z0-9_.-]){re.escape(name)}(?![A-Za-z0-9_-]|\.[A-Za-z0-9]|/\.?[A-Za-z0-9_-])"
    # The words are looked for outside the name: a tag such as rsia-v1.0.1-kernel carries one itself.
    rest, found = re.subn(mention, " ", body, flags=re.IGNORECASE)
    return bool(found) and STATEMENT_WORDS_RE.search(rest) is not None


def _refusal(
    repo_root: Path, comment: Comment, kind: str, name: str, expected: dict[str, str]
) -> tuple[str, str] | None:
    """Why this statement does not approve exactly `expected`, or None if it does."""
    repository = rf"https://github\.com/(?i:{re.escape(REPOSITORY)})"
    if not re.fullmatch(rf"{repository}/pull/[0-9]+#issuecomment-{comment.comment_id}", comment.url):
        return "approval_not_on_pull_request", "is not a comment on a pull request"
    if comment.created_at != comment.updated_at:
        return "approval_edited", "was edited"
    statement = _parse(comment.body)
    if statement is None or statement["kind"] != kind or statement["name"] != name:
        return "approval_malformed", "is not exactly one well-formed line about it"
    if statement["verb"] == "revoke":
        return "approval_revoked", "revokes it"
    for key, value in expected.items():
        if statement[key] != value:
            return "approval_digest_mismatch", f"approves {key} {statement[key]}, not {value}"
    if kind == "file":
        commit = statement["commit"]
        try:
            _git(repo_root, "cat-file", "-e", f"{commit}^{{commit}}")
        except ApprovalError as exc:
            raise ApprovalError(
                "approval_commit_missing",
                f"{comment.url} names commit {commit}, which is not in this repository; "
                f"fetch it (git fetch origin {commit}) and run the check again; "
                "if it cannot be fetched, the owner deletes that comment",
            ) from exc
        try:
            there = file_sha256(repo_root, commit, name)
        except ApprovalError as exc:
            if exc.code != "approval_file_unavailable":
                raise
            there = None
        if there != statement["digest"]:
            return "approval_digest_mismatch", f"names commit {commit}, where {name} does not have that digest"
    return None


def _decide(
    repo_root: Path, kind: str, name: str, expected: dict[str, str]
) -> tuple[Comment, Comment]:
    """Return (deciding, effective): the newest statement, which must approve exactly `expected`,
    and the first of the unbroken run of such approvals that ends at it."""
    what = f"{kind} {name}"
    about = sorted(
        (comment for comment in owner_comments() if _concerns(comment.body, name)),
        key=lambda comment: (comment.created_at, comment.comment_id),
        reverse=True,
    )
    if not about:
        raise ApprovalError("approval_missing", f"no approval: the owner has made no statement about {what}")
    deciding = effective = about[0]
    refusal = _refusal(repo_root, deciding, kind, name, expected)
    if refusal:
        code, reason = refusal
        raise ApprovalError(code, f"the newest owner statement about {what} ({deciding.url}) {reason}")
    for earlier in about[1:]:
        if _refusal(repo_root, earlier, kind, name, expected):
            break
        effective = earlier
    return deciding, effective


def _approval(decision: tuple[Comment, Comment], **tag: Any) -> Approval:
    deciding, effective = decision
    return Approval(
        deciding.comment_id,
        deciding.url,
        deciding.created_at,
        effective.created_at,
        effective.comment_id,
        effective.url,
        **tag,
    )


# ---- the approved objects, read from git --------------------------------------------------------


def _git(repo_root: Path, *args: str) -> bytes:
    env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
    env.update(
        GIT_CONFIG_NOSYSTEM="1",
        GIT_CONFIG_GLOBAL=os.devnull,
        GIT_CONFIG_SYSTEM=os.devnull,
        GIT_NO_REPLACE_OBJECTS="1",
        GIT_OPTIONAL_LOCKS="0",
        GIT_TERMINAL_PROMPT="0",
    )
    command = ["git", "-C", str(repo_root), "-c", f"core.hooksPath={os.devnull}", "-c", "core.fsmonitor=false"]
    try:
        proc = subprocess.run([*command, *args], env=env, stdin=subprocess.DEVNULL, capture_output=True, check=False)
    except OSError as exc:
        raise ApprovalError("approval_git_error", f"cannot run git: {exc}") from exc
    if proc.returncode != 0:
        detail = proc.stderr.decode("utf-8", errors="replace").strip() or f"exit {proc.returncode}"
        raise ApprovalError("approval_git_error", f"git {args[0]} failed: {detail}")
    return proc.stdout


def _check_name(name: str) -> None:
    if not NAME_RE.fullmatch(name):
        raise ApprovalError("approval_name_invalid", f"not a name an approval line can carry: {name!r}")


def file_sha256(repo_root: Path, commit: str, path: str) -> str:
    """SHA-256 of the blob bytes of the regular file `path` at `commit`; the working tree is not read."""
    _check_name(path)
    if not OID_RE.fullmatch(commit):
        raise ApprovalError("approval_git_error", f"commit must be a full object id, got {commit!r}")
    if _git(repo_root, "cat-file", "-t", commit).strip() != b"commit":
        raise ApprovalError("approval_git_error", f"{commit} is not a commit")
    listing = _git(repo_root, "--literal-pathspecs", "ls-tree", "-z", "--full-tree", commit, "--", path)
    header, _, listed = listing.partition(b"\t")
    parts = header.split()
    if listed != path.encode() + b"\0" or parts[0] not in (b"100644", b"100755"):
        raise ApprovalError("approval_file_unavailable", f"{path} is not a regular file at commit {commit}")
    return hashlib.sha256(_git(repo_root, "cat-file", "blob", parts[2].decode("ascii"))).hexdigest()


def tag_object(repo_root: Path, object_id: str) -> tuple[str, str, bytes]:
    """(tag name, target commit, bytes) of an annotated tag object, which needs no ref yet."""
    if not OID_RE.fullmatch(object_id):
        raise ApprovalError("approval_git_error", f"tag object must be a full object id, got {object_id!r}")
    if _git(repo_root, "cat-file", "-t", object_id).strip() != b"tag":
        raise ApprovalError("approval_tag_not_annotated", f"{object_id} is not an annotated tag object")
    raw = _git(repo_root, "cat-file", "tag", object_id)
    # git does not rehash what it reads, so an overwritten object would pass under the approved id.
    if hashlib.sha1(b"tag %d\0" % len(raw) + raw).hexdigest() != object_id:
        raise ApprovalError("approval_tag_invalid", f"the content of tag object {object_id} does not have that id")
    lines = raw.decode("utf-8", errors="replace").split("\n\n", 1)[0].split("\n")
    fields = [line.partition(" ") for line in lines[:3]]
    if [field[0] for field in fields] != ["object", "type", "tag"] or fields[1][2] != "commit":
        raise ApprovalError("approval_tag_invalid", f"tag object {object_id} does not point directly at a commit")
    commit, name = fields[0][2], fields[2][2]
    _check_name(name)
    if not OID_RE.fullmatch(commit) or _git(repo_root, "cat-file", "-t", commit).strip() != b"commit":
        raise ApprovalError("approval_tag_invalid", f"tag object {object_id} has no commit target")
    return name, commit, raw


def verify_file(repo_root: Path, commit: str, path: str) -> Approval:
    digest = file_sha256(repo_root, commit, path)
    return _approval(_decide(repo_root, "file", path, {"digest": digest}))


def verify_tag(repo_root: Path, tag: str) -> Approval:
    _check_name(tag)
    ref = f"refs/tags/{tag}"
    listing = _git(repo_root, "for-each-ref", "--format=%(refname) %(objectname)", ref).decode("utf-8")
    object_id = dict(line.split(" ", 1) for line in listing.splitlines()).get(ref)
    if object_id is None:
        raise ApprovalError("approval_tag_missing", f"tag {tag} does not exist")
    name, commit, raw = tag_object(repo_root, object_id)
    if name != tag:
        raise ApprovalError("approval_tag_invalid", f"the object behind tag {tag} names itself {name}")
    decision = _decide(repo_root, "tag", tag, {"commit": commit, "object": object_id})
    return _approval(decision, object_id=object_id, commit=commit, tag_bytes=raw)


def main(argv: Sequence[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Owner approval by GitHub comment: check it, or print the line.")
    parser.add_argument("--repo-root", type=Path, default=Path("."), help="Git repository (default: '.').")
    commands = parser.add_subparsers(dest="command", required=True)
    for command in ("check-file", "line-file"):
        sub = commands.add_parser(command)
        sub.add_argument("--commit", required=True, help="Full commit id that holds the file.")
        sub.add_argument("path")
    commands.add_parser("check-tag").add_argument("tag")
    commands.add_parser("line-tag").add_argument("object_id", help="Annotated tag object id.")
    args = parser.parse_args(argv)
    try:
        web = f"https://github.com/{REPOSITORY}"
        if args.command == "line-file":
            digest = file_sha256(args.repo_root, args.commit, args.path)
            print(f"RSIA approve file {args.path} commit {args.commit} sha256 {digest}")
            print(f"{web}/blob/{args.commit}/{args.path}")
        elif args.command == "line-tag":
            name, commit, raw = tag_object(args.repo_root, args.object_id)
            print(f"RSIA approve tag {name} commit {commit} object {args.object_id}")
            print(f"{web}/commit/{commit}")
            print(f"https://api.github.com/repos/{REPOSITORY}/git/tags/{args.object_id}")
            sys.stdout.write(raw.decode("utf-8", errors="replace"))
        elif args.command == "check-file":
            print(verify_file(args.repo_root, args.commit, args.path).url)
        else:
            print(verify_tag(args.repo_root, args.tag).url)
    except ApprovalError as exc:
        print(f"refused: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
