#!/usr/bin/env python3
"""Offline tests for scripts/owner_approval.py. GitHub is replaced by a fake; git is real."""
from __future__ import annotations

import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
import zlib
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import patch

SCRIPTS_DIR = Path(__file__).resolve().parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import owner_approval as oa

FILE = "eval/budget/budget-auth.json"
TAG = "eval-config-1"
CONTENT = b'{"limit": 1}\n'


def comment(text: str, number: int = 1, at: str | None = None, **override: object) -> dict:
    """One item of the GitHub comment list, as the owner typing in the web page would leave it."""
    at = at or f"2027-06-01T00:{number // 60:02d}:{number % 60:02d}Z"
    item = {
        "id": number,
        "html_url": f"https://github.com/openwrok/RSIAgent/pull/1#issuecomment-{number}",
        "created_at": at,
        "updated_at": at,
        "body": text,
        "user": {"id": oa.OWNER_ID},
        "performed_via_github_app": None,
    }
    item.update(override)
    return item


class FakeGitHub:
    """Stands in for `gh api`: serves `comments` page by page."""

    def __init__(self, comments: list[dict] | None = None, per_page: int = oa.PER_PAGE) -> None:
        self.comments = list(comments or [])
        self.per_page = per_page
        self.pages: dict[int, object] = {}  # page number -> raw answer replacing the real page
        self.requested: list[str] = []

    def __call__(self, args: list[str]) -> subprocess.CompletedProcess[bytes]:
        assert args[:3] == ["api", "--hostname", "github.com"], args
        self.requested.append(args[3])
        page = int(args[3].split("&page=")[1].split("&")[0])
        answer = self.pages.get(page, self.comments[(page - 1) * self.per_page : page * self.per_page])
        if isinstance(answer, subprocess.CompletedProcess):
            return answer
        raw = answer if isinstance(answer, bytes) else json.dumps(answer).encode()
        return subprocess.CompletedProcess(args, 0, raw, b"")


def overwrite_tag_object(repo: Path, oid: str, raw: bytes) -> None:
    """Put other content under an existing loose object id."""
    path = repo / ".git" / "objects" / oid[:2] / oid[2:]
    path.chmod(0o644)
    path.write_bytes(zlib.compress(b"tag %d\0" % len(raw) + raw))


def git(repo: Path, *args: str) -> str:
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
    identity = ["-c", "user.name=T", "-c", "user.email=t@example.test"]
    proc = subprocess.run(
        ["git", "-C", str(repo), *identity, *args], env=env, capture_output=True, text=True, check=True
    )
    return proc.stdout.strip()


class OwnerApprovalTests(unittest.TestCase):
    def setUp(self) -> None:
        temp = tempfile.TemporaryDirectory(prefix="rsia-approval-")
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.repo = self.root / "repo"
        self.repo.mkdir()
        git(self.repo, "init", "-q")
        (self.repo / FILE).parent.mkdir(parents=True)
        self.commit = self.commit_file(CONTENT)
        git(self.repo, "tag", "-a", TAG, "-m", "annotation", self.commit)
        self.tag_oid = git(self.repo, "rev-parse", f"refs/tags/{TAG}")
        self.digest = oa.hashlib.sha256(CONTENT).hexdigest()
        self.approve_file = f"RSIA approve file {FILE} commit {self.commit} sha256 {self.digest}"
        self.approve_tag = f"RSIA approve tag {TAG} commit {self.commit} object {self.tag_oid}"
        self.revoke_file = f"RSIA revoke file {FILE}"
        self.github = FakeGitHub()
        patcher = patch.object(oa, "_run_gh", self.github)
        patcher.start()
        self.addCleanup(patcher.stop)

    def commit_file(self, content: bytes) -> str:
        (self.repo / FILE).write_bytes(content)
        git(self.repo, "add", FILE)
        git(self.repo, "commit", "-q", "-m", "file")
        return git(self.repo, "rev-parse", "HEAD")

    def line(self, commit: str, digest: str) -> str:
        return f"RSIA approve file {FILE} commit {commit} sha256 {digest}"

    def check(self, *comments: dict) -> oa.Approval:
        self.github.comments = list(comments)
        return oa.verify_file(self.repo, self.commit, FILE)

    def assert_refused(self, code: str, *comments: dict) -> None:
        with self.assertRaises(oa.ApprovalError) as caught:
            self.check(*comments)
        self.assertEqual(caught.exception.code, code, caught.exception)

    def assert_tag_refused(self, code: str, tag: str = TAG) -> None:
        with self.assertRaises(oa.ApprovalError) as caught:
            oa.verify_tag(self.repo, tag)
        self.assertEqual(caught.exception.code, code, caught.exception)

    # ---- accepted -------------------------------------------------------------------------------

    def test_accepts_file_and_tag(self) -> None:
        approval = self.check(comment(self.approve_file, 7))
        self.assertEqual((approval.comment_id, approval.created_at), (7, "2027-06-01T00:00:07Z"))
        self.assertEqual((approval.effective_comment_id, approval.effective_at), (7, "2027-06-01T00:00:07Z"))
        self.assertTrue(approval.url.endswith("issuecomment-7"))
        self.github.comments = [comment(self.approve_tag, 8)]
        approval = oa.verify_tag(self.repo, TAG)
        self.assertEqual((approval.comment_id, approval.object_id, approval.commit), (8, self.tag_oid, self.commit))

    def test_accepts_one_trailing_newline_or_crlf_only(self) -> None:
        for end in ("\n", "\r\n"):
            self.check(comment(self.approve_file + end))
        for body in (self.approve_file + "\n\n", self.approve_file + " ", " " + self.approve_file):
            self.assert_refused("approval_malformed", comment(body))

    # ---- who wrote it ---------------------------------------------------------------------------

    def test_comment_made_through_an_app_does_not_count(self) -> None:
        app = {"performed_via_github_app": {"slug": "claude"}}
        self.assert_refused("approval_missing", comment(self.approve_file, **app))
        # Nor does it disturb what the owner typed.
        self.check(comment(self.approve_file, 1), comment(self.revoke_file, 2, **app))

    def test_other_user_does_not_count(self) -> None:
        self.assert_refused("approval_missing", comment(self.approve_file, user={"id": oa.OWNER_ID + 1}))
        self.assert_refused("approval_missing", comment(self.approve_file, user=None))
        self.assert_refused("approval_missing", comment(self.approve_file, user={"id": str(oa.OWNER_ID)}))
        self.check(comment(self.approve_file, 1), comment(self.revoke_file, 2, user={"id": 1}))

    def test_a_missing_key_refuses_the_whole_check(self) -> None:
        for key in ("performed_via_github_app", "user", "id", "html_url", "created_at", "updated_at", "body"):
            with self.subTest(key=key):
                other = comment("unrelated", 2, user={"id": 1})
                del other[key]
                self.assert_refused("approval_source_error", comment(self.approve_file), other)
        self.assert_refused("approval_source_error", comment(self.approve_file, user={}))

    def test_wrong_value_forms_refuse(self) -> None:
        for override in ({"id": "1"}, {"id": True}, {"body": None}, {"created_at": "2027-06-01"}, {"user": 5}):
            with self.subTest(override=override):
                self.assert_refused("approval_source_error", comment(self.approve_file, **override))

    # ---- which statement decides ----------------------------------------------------------------

    def test_edited(self) -> None:
        self.assert_refused("approval_edited", comment(self.approve_file, updated_at="2027-06-02T00:00:00Z"))
        self.assert_refused(
            "approval_edited",
            comment(self.approve_file, 1),
            comment(self.approve_file, 2, updated_at="2027-06-02T00:00:00Z"),
        )

    def test_revoked_and_approved_again(self) -> None:
        history = [comment(self.approve_file, 1), comment(self.revoke_file, 2)]
        self.assert_refused("approval_revoked", *history)
        self.assertEqual(self.check(*history, comment(self.approve_file, 3)).comment_id, 3)

    def test_newest_is_by_time_then_id(self) -> None:
        late, early = "2027-06-02T00:00:00Z", "2027-06-01T00:00:00Z"
        self.assert_refused("approval_revoked", comment(self.revoke_file, 1, late), comment(self.approve_file, 2, early))
        self.assert_refused("approval_revoked", comment(self.revoke_file, 2, early), comment(self.approve_file, 1, early))

    def test_newest_approves_another_digest(self) -> None:
        other = self.line(self.commit, "0" * 64)
        self.assert_refused("approval_digest_mismatch", comment(self.approve_file, 1), comment(other, 2))

    def test_mistyped_newest_refuses_instead_of_falling_back(self) -> None:
        bad = {
            "short digest": self.approve_file[:-1],
            "upper-case digest": self.line(self.commit, self.digest.upper()),
            "extra line": self.approve_file + "\nthanks",
            "leading line": "here:\n" + self.approve_file,
            "double space": self.approve_file.replace("approve ", "approve  "),
            "wrong kind": f"RSIA revoke tag {FILE}",
            "backticks": f"`{self.revoke_file}`",
            "full stop": self.revoke_file + ".",
            "extra words": self.revoke_file + " please",
            "leading slash": f"RSIA revoke file /{FILE}",
            "dot slash": f"RSIA revoke file ./{FILE}",
            "wrong case path": f"RSIA revoke file {FILE.upper()}",
            "zero width": self.revoke_file + "\u200b",
            "no-break space after the words": f"RSIA revoke\u00a0file {FILE}",
            "typo in verb": f"RSIA revok file {FILE}",
            "lower case": f"rsia revoke file {FILE}",
            "two spaces": f"RSIA  revoke file {FILE}",
            "typo in prefix": f"RSAI revoke file {FILE}",
            "without prefix": f"revoke file {FILE}",
            "chinese revoke": f"撤销 {FILE}",
            "chinese take back": f"撤回 {FILE}",
            "chinese void": f"{FILE} 作废",
            "traditional chinese": f"撤銷 {FILE}",
            "withdraw": f"I withdraw {FILE}",
            "cancel": f"Cancel {FILE}",
            "link": f"撤销 https://github.com/openwrok/RSIAgent/blob/main/{FILE}",
            "trailing slash": f"RSIA revoke file {FILE}/",
            "slash at the end of a sentence": f"revoke {FILE}/ now",
            "reject": f"I reject {FILE}",
            "chinese cancel": f"取消 {FILE}",
            "chinese take away": f"收回 {FILE}",
            "owner and repository": f"RSIA revoke file openwrok/RSIAgent/{FILE}",
            "address without scheme": f"RSIA revoke file github.com/openwrok/RSIAgent/blob/main/{FILE}",
            "parent directory": f"RSIA revoke file ../{FILE}",
            "longer path": f"RSIA revoke file docs/{FILE}",
            "other directory, other case": f"RSIA revoke file x/{FILE.upper()}/",
            "old format": f"RSIA approve file {FILE} sha256 {self.digest}",
            "chinese approve": f"批准 {FILE}",
            "plain words": f"I Approve of {FILE}",
        }
        for label, body in bad.items():
            with self.subTest(case=label):
                self.assert_refused("approval_malformed", comment(self.approve_file, 1), comment(body, 2))

    def test_owner_comments_that_are_no_statement_about_it_never_block(self) -> None:
        unrelated = [
            "LGTM, merge it",
            f"please look at {FILE} again",
            f"is {FILE} the final version?",
            f"这个 {FILE} 是最终版吗？",
            f"openwrok/RSIAgent 的 {FILE} 看过了",
            f"RSIA approve file docs/{FILE} commit {self.commit} sha256 {self.digest}",
            f"revoke {FILE}/x",
            f"revoke {FILE}/.hidden",
            f"revoke {FILE}-old and old-{FILE}",
            "RSIA approve",
            f"RSIA revoke file {FILE}.bak",
            f"RSIA revoke file x{FILE}",
            f"RSIA revoke file {FILE}/x",
            f"RSIA revoke file {FILE[:-2]}",
            f"RSIA revoke file {FILE}.bak please",
        ]
        comments = [comment(body, number) for number, body in enumerate(unrelated, start=2)]
        self.assertEqual(self.check(comment(self.approve_file, 1), *comments).comment_id, 1)

    # ---- the time of the approval ---------------------------------------------------------------

    def times(self, *bodies: str) -> tuple[int, int]:
        approval = self.check(*(comment(body, number) for number, body in enumerate(bodies, start=1)))
        self.assertEqual(approval.effective_at, f"2027-06-01T00:00:{approval.effective_comment_id:02d}Z")
        self.assertTrue(approval.effective_url.endswith(f"-{approval.effective_comment_id}"))
        return approval.comment_id, approval.effective_comment_id

    def test_repeating_an_approval_does_not_move_its_time(self) -> None:
        a = self.approve_file
        self.assertEqual(self.times(a, a), (2, 1))
        self.assertEqual(self.times(a, "unrelated", a, a + "\n"), (4, 1))

    def test_anything_else_in_between_starts_a_new_run(self) -> None:
        a = self.approve_file
        other = self.line(self.commit, "0" * 64)
        self.assertEqual(self.times(a, self.revoke_file, a), (3, 3))
        self.assertEqual(self.times(a, other, a), (3, 3))
        self.assertEqual(self.times(a, a + " x", a, a), (4, 3))
        edited = comment(a, 2, updated_at="2027-06-02T00:00:00Z")
        self.assertEqual(self.check(comment(a, 1), edited, comment(a, 3)).effective_comment_id, 3)

    def test_tag_revocations_in_other_spellings_refuse(self) -> None:
        for body in (
            f"RSIA revoke tag refs/tags/{TAG}",
            f"RSIA revoke tag tags/{TAG}",
            f"RSIA revoke tag releases/tag/{TAG}",
            f"revoke https://github.com/openwrok/RSIAgent/releases/tag/{TAG}",
            f"撤回 {TAG}。",
        ):
            with self.subTest(body=body):
                self.github.comments = [comment(self.approve_tag, 1), comment(body, 2)]
                self.assert_tag_refused("approval_malformed")

    def test_a_statement_about_a_longer_tag_name_does_not_touch_the_shorter(self) -> None:
        git(self.repo, "tag", "-a", "eval-config-v1.1", "-m", "m", self.commit)
        oid = git(self.repo, "rev-parse", "refs/tags/eval-config-v1.1")
        line = f"RSIA approve tag eval-config-v1.1 commit {self.commit} object {oid}"
        others = ["RSIA revoke tag eval-config-v1.10", "revoke eval-config-v1.10 please"]
        self.github.comments = [comment(line, 1), *(comment(body, n) for n, body in enumerate(others, start=2))]
        self.assertEqual(oa.verify_tag(self.repo, "eval-config-v1.1").comment_id, 1)

    def test_a_path_that_is_a_prefix_of_another(self) -> None:
        longer = f"RSIA approve file {FILE}.sig commit {self.commit} sha256 {self.digest}"
        self.assert_refused("approval_missing", comment(longer))

    def test_tag_named_like_the_project_is_not_blocked_by_a_mention(self) -> None:
        name = "rsia-v1.0.1-kernel"
        git(self.repo, "tag", "-a", name, "-m", "m", self.commit)
        oid = git(self.repo, "rev-parse", f"refs/tags/{name}")
        line = f"RSIA approve tag {name} commit {self.commit} object {oid}"
        self.github.comments = [comment(line, 1), comment(f"when do we publish {name}?", 2)]
        self.assertEqual(oa.verify_tag(self.repo, name).comment_id, 1)

    # ---- the commit in a file line ---------------------------------------------------------------

    def test_file_approved_at_one_commit_and_checked_at_another(self) -> None:
        later = self.commit_file(CONTENT + b"x")
        later = self.commit_file(CONTENT)
        self.github.comments = [comment(self.approve_file)]
        self.assertEqual(oa.verify_file(self.repo, later, FILE).comment_id, 1)

    def test_the_approved_commit_must_hold_the_approved_digest(self) -> None:
        other = self.commit_file(b"other\n")
        self.assert_refused("approval_digest_mismatch", comment(self.line(other, self.digest)))
        empty = git(self.repo, "commit-tree", "-m", "no file", git(self.repo, "hash-object", "-t", "tree", "-w", os.devnull))
        self.assert_refused("approval_digest_mismatch", comment(self.line(empty, self.digest)))
        # Such a line in the middle of a run breaks it.
        a = self.approve_file
        approval = self.check(comment(a, 1), comment(self.line(other, self.digest), 2), comment(a, 3))
        self.assertEqual(approval.effective_comment_id, 3)

    def test_an_approved_commit_that_is_not_here_refuses_and_says_to_fetch(self) -> None:
        absent = comment(self.line("1" * 40, self.digest), 1)
        for history in ([absent], [absent, comment(self.approve_file, 2)]):
            with self.subTest(length=len(history)):
                with self.assertRaises(oa.ApprovalError) as caught:
                    self.check(*history)
                self.assertEqual(caught.exception.code, "approval_commit_missing")
                self.assertIn(f"git fetch origin {'1' * 40}", caught.exception.message)
                self.assertIn("if it cannot be fetched, the owner deletes that comment", caught.exception.message)

    # ---- where the comment is --------------------------------------------------------------------

    def test_only_pull_request_comments_approve(self) -> None:
        base = "https://github.com/openwrok/RSIAgent"
        for url in (
            f"{base}/issues/1#issuecomment-1",
            f"{base}/pull/1#issuecomment-2",
            f"{base}-fork/pull/1#issuecomment-1",
            f"{base}/pull/1#issuecomment-1x",
            "https://github.com/other/RSIAgent/pull/1#issuecomment-1",
        ):
            with self.subTest(url=url):
                self.assert_refused("approval_not_on_pull_request", comment(self.approve_file, html_url=url))
        self.check(comment(self.approve_file, html_url="https://github.com/OpenWrok/rsiagent/pull/9#issuecomment-1"))
        on_issue = comment(self.approve_file, 1, html_url=f"{base}/issues/1#issuecomment-1")
        self.assertEqual(self.check(on_issue, comment(self.approve_file, 2)).effective_comment_id, 2)

    # ---- reading GitHub -------------------------------------------------------------------------

    def test_empty_repository(self) -> None:
        self.assert_refused("approval_missing")
        self.assertEqual(len(self.github.requested), 2)

    def test_reads_every_page_until_an_empty_one(self) -> None:
        self.github.per_page = 2  # a short page is not the end either
        filler = [comment("x", number) for number in (2, 3)]
        self.assert_refused("approval_revoked", comment(self.approve_file, 1), *filler, comment(self.revoke_file, 4))
        self.assertEqual(
            self.github.requested,
            [
                f"repos/openwrok/RSIAgent/issues/comments?per_page=100&page={page}&sort=created&direction=asc"
                for page in (1, 2, 3, 1, 2, 3)
            ],
        )

    def test_failures_on_page_two_refuse(self) -> None:
        failures = {
            "exit status": subprocess.CompletedProcess([], 1, b"[]", b"HTTP 502"),
            "not a list": {"message": "rate limited"},
            "empty object": {},
            "not json": b"<html>",
            "duplicate id": [comment("x", 1)],
            "rate limit": subprocess.CompletedProcess([], 1, b'{"message": "API rate limit exceeded"}', b"HTTP 403"),
        }
        for label, answer in failures.items():
            with self.subTest(case=label):
                self.github.pages = {2: answer}
                self.assert_refused("approval_source_error", comment(self.approve_file, 1))

    def test_a_deletion_between_two_pages_cannot_hide_a_revocation(self) -> None:
        self.github.per_page = 2

        def deleting(args: list[str]) -> subprocess.CompletedProcess[bytes]:
            if "&page=2&" in args[3] and len(self.github.comments) == 3:
                del self.github.comments[0]  # the revocation moves onto page 1, already read
            return self.github(args)

        self.github.comments = [comment("x", 1), comment(self.approve_file, 2), comment(self.revoke_file, 3)]
        with patch.object(oa, "_run_gh", deleting), self.assertRaises(oa.ApprovalError) as caught:
            oa.verify_file(self.repo, self.commit, FILE)
        self.assertEqual(caught.exception.code, "approval_source_error")
        self.assertIn("changed between two readings", caught.exception.message)

    def test_any_difference_between_the_readings_refuses(self) -> None:
        first = comment(self.approve_file, 1)
        for override in (
            {"body": "x"},
            {"created_at": "2027-06-01T00:00:00Z"},
            {"updated_at": "2027-06-02T00:00:00Z"},
            {"user": {"id": 1}},
            {"performed_via_github_app": {"slug": "claude"}},
        ):
            with self.subTest(override=override):
                answers = iter([[first], [], [{**first, **override}], []])

                def changing(args: list[str]) -> subprocess.CompletedProcess[bytes]:
                    return subprocess.CompletedProcess(args, 0, json.dumps(next(answers)).encode(), b"")

                with patch.object(oa, "_run_gh", changing), self.assertRaises(oa.ApprovalError) as caught:
                    oa.verify_file(self.repo, self.commit, FILE)
                self.assertEqual(caught.exception.code, "approval_source_error")

    def test_gh_that_cannot_run_and_a_list_that_never_ends_refuse(self) -> None:
        for error in (FileNotFoundError("gh"), subprocess.TimeoutExpired("gh", 60)):
            with patch.object(oa, "_run_gh", side_effect=error):
                self.assert_refused("approval_source_error")
        self.github.pages = {2: [comment("x", 2)], 3: [comment("x", 3)]}
        with patch.object(oa, "MAX_PAGES", 3):
            self.assert_refused("approval_source_error", comment(self.approve_file, 1))

    # ---- the approved objects -------------------------------------------------------------------

    def test_hashes_the_commit_not_the_working_tree(self) -> None:
        (self.repo / FILE).write_bytes(b"changed on disk\n")
        self.check(comment(self.approve_file))

    def test_going_back_to_an_older_file_is_refused(self) -> None:
        newer = self.commit_file(b'{"limit": 2}\n')
        second = self.line(newer, oa.file_sha256(self.repo, newer, FILE))
        self.github.comments = [comment(self.approve_file, 1), comment(second, 2)]
        oa.verify_file(self.repo, newer, FILE)
        with self.assertRaises(oa.ApprovalError) as caught:
            oa.verify_file(self.repo, self.commit, FILE)
        self.assertEqual(caught.exception.code, "approval_digest_mismatch")

    def test_symlink_directory_and_absent_path_refuse(self) -> None:
        (self.repo / "link").symlink_to(FILE)
        git(self.repo, "add", "link")
        git(self.repo, "commit", "-q", "-m", "link")
        head = git(self.repo, "rev-parse", "HEAD")
        blob = oa.hashlib.sha256(FILE.encode()).hexdigest()
        self.github.comments = [comment(f"RSIA approve file link commit {head} sha256 {blob}")]
        for path in ("link", "eval/budget", "absent", "eval/budget/", "*"):
            with self.subTest(path=path), self.assertRaises(oa.ApprovalError) as caught:
                oa.verify_file(self.repo, head, path)
            self.assertIn(caught.exception.code, ("approval_file_unavailable", "approval_name_invalid"))

    def test_commit_must_be_a_full_commit_id(self) -> None:
        for commit in ("HEAD", self.commit[:12], self.tag_oid):
            with self.subTest(commit=commit), self.assertRaises(oa.ApprovalError) as caught:
                oa.verify_file(self.repo, commit, FILE)
            self.assertEqual(caught.exception.code, "approval_git_error")

    def test_git_replace_and_git_environment_do_not_take_part(self) -> None:
        other = self.commit_file(b"other\n")
        git(self.repo, "replace", self.commit, other)
        with patch.dict(os.environ, {"GIT_DIR": "/nonexistent"}):
            self.check(comment(self.approve_file))

    def test_tag_moved(self) -> None:
        self.github.comments = [comment(self.approve_tag)]
        newer = self.commit_file(b"next\n")
        git(self.repo, "tag", "-f", "-a", TAG, "-m", "annotation", newer)
        self.assert_tag_refused("approval_digest_mismatch")

    def test_tag_rebuilt_with_a_changed_message(self) -> None:
        self.github.comments = [comment(self.approve_tag)]
        git(self.repo, "tag", "-f", "-a", TAG, "-m", "annotation changed", self.commit)
        self.assert_tag_refused("approval_digest_mismatch")

    def test_tag_approval_with_a_wrong_commit(self) -> None:
        self.github.comments = [comment(self.approve_tag.replace(self.commit, "0" * 40))]
        self.assert_tag_refused("approval_digest_mismatch")

    def test_tag_revoked(self) -> None:
        self.github.comments = [comment(self.approve_tag, 1), comment(f"RSIA revoke tag {TAG}", 2)]
        self.assert_tag_refused("approval_revoked")

    def test_lightweight_missing_nested_and_renamed_tags(self) -> None:
        self.github.comments = [comment(self.approve_tag)]
        self.assert_tag_refused("approval_tag_missing", "absent")
        self.assert_tag_refused("approval_tag_missing", "eval-config")
        git(self.repo, "update-ref", "refs/tags/copy", self.tag_oid)
        self.assert_tag_refused("approval_tag_invalid", "copy")
        git(self.repo, "tag", "-a", "nested", "-m", "m", self.tag_oid)
        self.assert_tag_refused("approval_tag_invalid", "nested")
        git(self.repo, "tag", "-f", TAG, self.commit)
        self.assert_tag_refused("approval_tag_not_annotated")

    def test_overwritten_tag_object(self) -> None:
        self.github.comments = [comment(self.approve_tag)]
        self.assertEqual(oa.verify_tag(self.repo, TAG).tag_bytes, oa._git(self.repo, "cat-file", "tag", self.tag_oid))
        raw = oa._git(self.repo, "cat-file", "tag", self.tag_oid).replace(b"annotation", b"altered!!!")
        overwrite_tag_object(self.repo, self.tag_oid, raw)
        self.assert_tag_refused("approval_tag_invalid")

    # ---- command line ---------------------------------------------------------------------------

    def run_cli(self, *args: str) -> tuple[int, str, str]:
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            code = oa.main(["--repo-root", str(self.repo), *args])
        return code, out.getvalue(), err.getvalue()

    def test_cli_prints_the_lines_to_paste_and_checks_them(self) -> None:
        code, line, _ = self.run_cli("line-file", "--commit", self.commit, FILE)
        web = "https://github.com/openwrok/RSIAgent"
        self.assertEqual((code, line), (0, f"{self.approve_file}\n{web}/blob/{self.commit}/{FILE}\n"))
        text = oa._git(self.repo, "cat-file", "tag", self.tag_oid).decode()
        git(self.repo, "tag", "-d", TAG)  # the object needs no ref yet
        code, line, _ = self.run_cli("line-tag", self.tag_oid)
        api = f"https://api.github.com/repos/openwrok/RSIAgent/git/tags/{self.tag_oid}"
        self.assertEqual((code, line), (0, f"{self.approve_tag}\n{web}/commit/{self.commit}\n{api}\n{text}"))
        git(self.repo, "update-ref", f"refs/tags/{TAG}", self.tag_oid)
        self.github.comments = [comment(self.approve_file, 1), comment(self.approve_tag, 2)]
        code, url, _ = self.run_cli("check-file", "--commit", self.commit, FILE)
        self.assertEqual((code, url), (0, comment("", 1)["html_url"] + "\n"))
        code, url, _ = self.run_cli("check-tag", TAG)
        self.assertEqual((code, url), (0, comment("", 2)["html_url"] + "\n"))
        self.github.comments = []
        code, out, err = self.run_cli("check-tag", TAG)
        self.assertEqual((code, out), (1, ""))
        self.assertIn("approval_missing: no approval", err)

    @unittest.skipIf(shutil.which("sh") is None, "needs a POSIX shell")
    def test_runs_the_gh_found_on_path(self) -> None:
        patch.stopall()
        fake = self.root / "bin" / "gh"
        fake.parent.mkdir()
        page = json.dumps([comment(self.approve_file, 5)])
        fake.write_text(
            f"#!/bin/sh\ncase \"$4\" in *'&page=1&'*) cat <<'JSON'\n{page}\nJSON\n;; *) echo '[]';; esac\n"
        )
        fake.chmod(0o755)
        with patch.dict(os.environ, {"PATH": f"{fake.parent}{os.pathsep}{os.environ['PATH']}"}):
            self.assertEqual(oa.verify_file(self.repo, self.commit, FILE).comment_id, 5)


if __name__ == "__main__":
    unittest.main()
