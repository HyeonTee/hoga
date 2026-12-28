"""Tests of `watch_specs.py`. Run with `python3 -m unittest discover -s tools`."""

import json
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

import watch_specs  # noqa: E402

BASE = "a" * 40
HEAD = "b" * 40


def field(name, **more):
    return {"element": name, "type": "String", **more}


def contract(body, *, name="Quote", error_codes=None):
    entry = {
        "meta": {"URL": "/api/quote"},
        "request": {"header": [field("api-id")], "body": [field("stk_cd")]},
        "response": {"header": [], "body": body},
        "response_example": "{}",
    }
    return {"apis": {f"{name}(ka10001)": entry}, "error_codes": error_codes or []}


class FakeGitHub:
    """Answers from tables, and records the issues and comments it is asked to write."""

    def __init__(self, head, objects, blobs=None, issues=None, comments=None):
        self._head = head
        self.objects = objects
        self.blobs = blobs or {}
        self.issues = issues or []
        self.comments = comments or {}
        self.written = []

    def head(self, _repository):
        return self._head

    def object_id(self, _repository, commit, path):
        return self.objects.get((commit, path))

    def blob(self, _repository, blob_id):
        return json.dumps(self.blobs[blob_id]).encode()

    def request(self, path, *, method="GET", body=None, raw=False):
        if method == "POST":
            self.written.append((path, body))
            return {"number": 7}
        if "/comments" in path:
            number = int(path.split("/issues/")[1].split("/")[0])
            return self.comments.get(number, [])
        return self.issues


def broker(**more):
    return {
        "name": "Test Securities",
        "facts": "docs/brokers/test.md",
        "repository": "broker/api",
        "baseline": BASE,
        **more,
    }


class ContractChanges(unittest.TestCase):
    def test_the_same_entry_is_not_reported(self):
        old = contract([field("cur_prc")])
        self.assertEqual(watch_specs.contract_changes(old, old, ["ka10001"]), [])

    def test_a_renamed_api_with_the_same_id_is_not_reported(self):
        old = contract([field("cur_prc")])
        new = contract([field("cur_prc")], name="Basic quote")
        self.assertEqual(watch_specs.contract_changes(old, new, ["ka10001"]), [])

    def test_added_removed_and_changed_fields_are_named(self):
        old = contract([field("cur_prc"), field("old_fld"), field("vol", length="10")])
        new = contract([field("cur_prc"), field("new_fld"), field("vol", length="20")])
        self.assertEqual(
            watch_specs.contract_changes(old, new, ["ka10001"]),
            ["`ka10001`: response body: added `new_fld`; removed `old_fld`; changed `vol`"],
        )

    def test_an_api_hoga_does_not_call_is_ignored(self):
        old = contract([field("cur_prc")])
        new = contract([field("other")])
        self.assertEqual(watch_specs.contract_changes(old, new, ["kt10000"]), [])

    def test_a_removed_api_is_reported(self):
        old = contract([field("cur_prc")])
        new = {"apis": {}, "error_codes": []}
        self.assertEqual(
            watch_specs.contract_changes(old, new, ["ka10001"]),
            ["`ka10001`: removed from the file"],
        )

    def test_a_change_of_examples_only_is_said_so(self):
        old = contract([field("cur_prc")])
        new = contract([field("cur_prc")])
        new["apis"]["Quote(ka10001)"]["response_example"] = '{"cur_prc": "1"}'
        self.assertEqual(
            watch_specs.contract_changes(old, new, ["ka10001"]), ["`ka10001`: examples only"]
        )

    def test_changed_error_codes_are_reported(self):
        old = contract([field("cur_prc")])
        new = contract([field("cur_prc")], error_codes=[{"code": "1501"}])
        self.assertEqual(
            watch_specs.contract_changes(old, new, ["ka10001"]), ["the list of error codes"]
        )


class Check(unittest.TestCase):
    def test_no_new_commit_means_no_change_and_no_lookup(self):
        github = FakeGitHub(BASE, {})
        self.assertEqual(watch_specs.check(github, broker(paths=["a"])), (BASE, []))

    def test_only_watched_paths_that_differ_are_reported(self):
        github = FakeGitHub(
            HEAD,
            {
                (BASE, "same"): "1",
                (HEAD, "same"): "1",
                (BASE, "changed"): "2",
                (HEAD, "changed"): "3",
                (BASE, "gone"): "4",
            },
        )
        head, changes = watch_specs.check(github, broker(paths=["same", "changed", "gone"]))
        self.assertEqual(head, HEAD)
        self.assertEqual(changes, ["`changed`", "`gone`: removed or renamed"])

    def test_a_path_missing_at_the_baseline_is_an_error(self):
        github = FakeGitHub(HEAD, {(HEAD, "typo"): "1"})
        with self.assertRaises(watch_specs.WatchError):
            watch_specs.check(github, broker(paths=["typo"]))

    def test_a_changed_contract_is_compared_api_by_api(self):
        github = FakeGitHub(
            HEAD,
            {(BASE, "spec.json"): "old", (HEAD, "spec.json"): "new"},
            blobs={"old": contract([field("cur_prc")]), "new": contract([field("price")])},
        )
        watched = broker(contract={"path": "spec.json", "apis": ["ka10001"]})
        _, changes = watch_specs.check(github, watched)
        self.assertEqual(
            changes, ["`spec.json` `ka10001`: response body: added `price`; removed `cur_prc`"]
        )

    def test_a_contract_changed_only_elsewhere_is_not_reported(self):
        github = FakeGitHub(
            HEAD,
            {(BASE, "spec.json"): "old", (HEAD, "spec.json"): "new"},
            blobs={"old": contract([field("cur_prc")]), "new": contract([field("price")])},
        )
        watched = broker(contract={"path": "spec.json", "apis": ["kt10000"]})
        self.assertEqual(watch_specs.check(github, watched), (HEAD, []))


class SyncIssue(unittest.TestCase):
    def test_an_issue_is_opened_when_none_is_open(self):
        github = FakeGitHub(HEAD, {})
        done = watch_specs.sync_issue(github, "me/hoga", broker(), HEAD, ["`a`"])
        self.assertEqual(done, "opened")
        path, body = github.written[0]
        self.assertEqual(path, "/repos/me/hoga/issues")
        self.assertEqual(body["labels"], [watch_specs.LABEL])
        self.assertIn(HEAD, body["body"])
        self.assertIn("- `a`", body["body"])

    def test_an_open_issue_for_the_same_commit_is_left_alone(self):
        title = watch_specs.issue_title(broker())
        github = FakeGitHub(HEAD, {}, issues=[{"number": 3, "title": title, "body": f"at {HEAD}"}])
        self.assertEqual(
            watch_specs.sync_issue(github, "me/hoga", broker(), HEAD, ["`a`"]), "unchanged"
        )
        self.assertEqual(github.written, [])

    def test_an_open_issue_for_an_older_commit_gets_a_comment(self):
        title = watch_specs.issue_title(broker())
        github = FakeGitHub(
            HEAD,
            {},
            issues=[{"number": 3, "title": title, "body": "at an older commit"}],
            comments={3: [{"body": "another older commit"}]},
        )
        self.assertEqual(
            watch_specs.sync_issue(github, "me/hoga", broker(), HEAD, ["`a`"]), "updated"
        )
        self.assertEqual(github.written[0][0], "/repos/me/hoga/issues/3/comments")

    def test_a_comment_for_the_same_commit_is_not_repeated(self):
        title = watch_specs.issue_title(broker())
        github = FakeGitHub(
            HEAD,
            {},
            issues=[{"number": 3, "title": title, "body": "at an older commit"}],
            comments={3: [{"body": f"now at {HEAD}"}]},
        )
        self.assertEqual(
            watch_specs.sync_issue(github, "me/hoga", broker(), HEAD, ["`a`"]), "unchanged"
        )

    def test_the_issue_of_another_broker_is_not_reused(self):
        github = FakeGitHub(HEAD, {}, issues=[{"number": 3, "title": "Spec watch: other", "body": ""}])
        self.assertEqual(
            watch_specs.sync_issue(github, "me/hoga", broker(), HEAD, ["`a`"]), "opened"
        )


class Config(unittest.TestCase):
    def test_the_watch_list_is_well_formed(self):
        brokers = json.loads(watch_specs.CONFIG.read_text(encoding="utf-8"))["brokers"]
        self.assertTrue(brokers)
        for one in brokers:
            self.assertRegex(one["baseline"], r"^[0-9a-f]{40}$")
            self.assertTrue((watch_specs.ROOT / one["facts"]).is_file())
            self.assertTrue(one.get("paths") or one.get("contract"))


if __name__ == "__main__":
    unittest.main()
