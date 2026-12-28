#!/usr/bin/env python3
"""Watch the brokers' official repositories for changes to what hoga relies on (ADR-0019).

`tools/spec_watch.json` names, for each broker, its official repository, the commit hoga's
facts in `docs/brokers/` were last read against (`baseline`), and the parts hoga relies on:

- `paths`: files and directories. One is reported when its content differs between the
  baseline and the newest commit.
- `contract`: an API contract file in JSON and the API IDs hoga calls. An API is reported
  when its entry in the file differs, with the names of the fields that changed.

Nothing of the brokers' files is stored here: only commit IDs, paths and API IDs.

    python3 tools/watch_specs.py            print a report
    python3 tools/watch_specs.py --issues   also open or update a GitHub issue per broker

`--issues` needs `GITHUB_TOKEN` (with permission to write issues) and `GITHUB_REPOSITORY`.
Without a token the GitHub API allows 60 requests an hour, which is enough for one run.

The run fails only when it could not check: a change is reported, not treated as a failure.
"""

import argparse
import json
import os
import pathlib
import sys
import urllib.error
import urllib.parse
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
CONFIG = ROOT / "tools" / "spec_watch.json"
API = "https://api.github.com"
LABEL = "spec-watch"
# The parts of one API's entry in a contract file, and what to call them in a report.
SECTIONS = (
    ("request", "header", "request header"),
    ("request", "body", "request body"),
    ("response", "header", "response header"),
    ("response", "body", "response body"),
)


class WatchError(Exception):
    """The check could not be carried out."""


class GitHub:
    """The few calls of the GitHub REST API this tool needs."""

    def __init__(self, token=None):
        self.token = token
        self._trees = {}

    def request(self, path, *, method="GET", body=None, raw=False):
        """Sends one request and returns the decoded JSON, or the bytes when `raw` is set.

        A missing object (404) is returned as `None`.
        """
        headers = {
            "Accept": "application/vnd.github.raw" if raw else "application/vnd.github+json",
            "User-Agent": "hoga-spec-watch",
            "X-GitHub-Api-Version": "2022-11-28",
        }
        if self.token:
            headers["Authorization"] = f"Bearer {self.token}"
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(API + path, data=data, headers=headers, method=method)
        try:
            with urllib.request.urlopen(request, timeout=60) as response:
                content = response.read()
        except urllib.error.HTTPError as error:
            if error.code == 404:
                return None
            raise WatchError(f"{method} {path} answered HTTP {error.code}") from error
        except (urllib.error.URLError, TimeoutError) as error:
            raise WatchError(f"{method} {path} failed: {error}") from error
        return content if raw else json.loads(content)

    def head(self, repository):
        """The newest commit of the default branch."""
        found = self.request(f"/repos/{repository}/commits/HEAD")
        if not found or "sha" not in found:
            raise WatchError(f"cannot read the newest commit of {repository}")
        return found["sha"]

    def object_id(self, repository, commit, path):
        """The git object ID of a file or directory at a commit, or `None` if it is not there.

        Two commits hold the same content at a path exactly when the IDs are equal.
        """
        parent, _, name = path.strip("/").rpartition("/")
        key = (repository, commit, parent)
        if key not in self._trees:
            ref = urllib.parse.quote(f"{commit}:{parent}" if parent else commit, safe="")
            tree = self.request(f"/repos/{repository}/git/trees/{ref}")
            if tree is not None and tree.get("truncated"):
                raise WatchError(f"the listing of {repository}/{parent} is too long to read")
            entries = {} if tree is None else {e["path"]: e["sha"] for e in tree.get("tree", [])}
            self._trees[key] = entries
        return self._trees[key].get(name)

    def blob(self, repository, blob_id):
        """The content of a file, by its object ID."""
        content = self.request(f"/repos/{repository}/git/blobs/{blob_id}", raw=True)
        if content is None:
            raise WatchError(f"cannot read a file of {repository}")
        return content


def api_entries(contract):
    """Maps each API ID of a contract file to its entry.

    The file keys its entries as `name(ID)`; the name may change without the API changing.
    """
    found = {}
    for key, entry in contract.get("apis", {}).items():
        if key.endswith(")") and "(" in key:
            found[key[key.rindex("(") + 1 : -1]] = entry
    return found


def field_changes(old, new):
    """Describes how one list of fields changed, by field name."""

    def by_name(fields):
        named = {}
        for field in fields if isinstance(fields, list) else []:
            if isinstance(field, dict):
                named.setdefault(str(field.get("element", "")), []).append(field)
        return named

    before, after = by_name(old), by_name(new)
    parts = []
    added = sorted(set(after) - set(before))
    removed = sorted(set(before) - set(after))
    changed = sorted(name for name in set(before) & set(after) if before[name] != after[name])
    for label, names in (("added", added), ("removed", removed), ("changed", changed)):
        if names:
            parts.append(f"{label} {', '.join(f'`{name}`' for name in names)}")
    if not parts and old != new:
        parts.append("order changed")
    return parts


def contract_changes(old, new, api_ids):
    """Lists what changed between two versions of a contract file for the given API IDs."""
    before, after = api_entries(old), api_entries(new)
    lines = []
    for api_id in api_ids:
        was, now = before.get(api_id), after.get(api_id)
        if was == now:
            continue
        if was is None or now is None:
            lines.append(f"`{api_id}`: {'added to' if was is None else 'removed from'} the file")
            continue
        details = []
        if was.get("meta") != now.get("meta"):
            details.append("description (method, URL or notes)")
        for outer, inner, label in SECTIONS:
            parts = field_changes(was.get(outer, {}).get(inner), now.get(outer, {}).get(inner))
            if parts:
                details.append(f"{label}: {'; '.join(parts)}")
        if not details:
            details.append("examples only")
        lines.append(f"`{api_id}`: {'. '.join(details)}")
    if old.get("error_codes") != new.get("error_codes"):
        lines.append("the list of error codes")
    return lines


def check(github, broker):
    """Compares one broker's repository with its baseline.

    Returns the newest commit and the list of changes to what hoga relies on.
    """
    repository, baseline = broker["repository"], broker["baseline"]
    head = github.head(repository)
    if head == baseline:
        return head, []
    changes = []
    for path in broker.get("paths", []):
        was = github.object_id(repository, baseline, path)
        now = github.object_id(repository, head, path)
        if was is None:
            raise WatchError(f"{path} is not in {repository} at the baseline; fix spec_watch.json")
        if now is None:
            changes.append(f"`{path}`: removed or renamed")
        elif was != now:
            changes.append(f"`{path}`")
    contract = broker.get("contract")
    if contract:
        path = contract["path"]
        was = github.object_id(repository, baseline, path)
        now = github.object_id(repository, head, path)
        if was is None:
            raise WatchError(f"{path} is not in {repository} at the baseline; fix spec_watch.json")
        if now is None:
            changes.append(f"`{path}`: removed or renamed")
        elif was != now:
            try:
                old = json.loads(github.blob(repository, was))
                new = json.loads(github.blob(repository, now))
            except ValueError as error:
                raise WatchError(f"{path} of {repository} is not valid JSON") from error
            changes.extend(f"`{path}` {line}" for line in contract_changes(old, new, contract["apis"]))
    return head, changes


def issue_title(broker):
    """The title of the one open issue a broker may have."""
    return f"Spec watch: the official repository of {broker['name']} changed"


def issue_body(broker, head, changes):
    """The text that reports one broker's changes."""
    repository, baseline = broker["repository"], broker["baseline"]
    lines = [
        f"The official repository of {broker['name']} changed in parts hoga relies on.",
        "",
        f"- Repository: https://github.com/{repository}",
        f"- Compared: `{baseline[:7]}` (the baseline) with `{head[:7]}`: "
        f"https://github.com/{repository}/compare/{baseline}...{head}",
        "",
        "Changed:",
        "",
        *(f"- {change}" for change in changes),
        "",
        "What to do:",
        "",
        f"1. Read the changes and decide whether hoga is affected. Update `{broker['facts']}`, "
        "and the specs and code that rely on a changed fact.",
        f"2. Set this broker's `baseline` in `tools/spec_watch.json` to `{head}`.",
        "3. Close this issue.",
    ]
    return "\n".join(lines)


def sync_issue(github, target, broker, head, changes):
    """Opens an issue for a broker's changes, or adds to the one already open.

    Returns what was done: "opened", "updated" or "unchanged".
    """
    title = issue_title(broker)
    query = urllib.parse.urlencode({"state": "open", "labels": LABEL, "per_page": 100})
    issues = github.request(f"/repos/{target}/issues?{query}")
    if issues is None:
        raise WatchError(f"cannot list the issues of {target}")
    body = issue_body(broker, head, changes)
    for issue in issues:
        if issue.get("title") != title or "pull_request" in issue:
            continue
        number = issue["number"]
        comments = github.request(f"/repos/{target}/issues/{number}/comments?per_page=100") or []
        texts = [issue.get("body") or "", *(comment.get("body") or "" for comment in comments)]
        if any(head in text for text in texts):
            return "unchanged"
        github.request(f"/repos/{target}/issues/{number}/comments", method="POST", body={"body": body})
        return "updated"
    created = github.request(
        f"/repos/{target}/issues", method="POST", body={"title": title, "body": body, "labels": [LABEL]}
    )
    if not created:
        raise WatchError(f"cannot open an issue in {target}")
    return "opened"


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--issues", action="store_true", help="open or update a GitHub issue per broker")
    args = parser.parse_args(argv)
    token = os.environ.get("GITHUB_TOKEN") or None
    target = os.environ.get("GITHUB_REPOSITORY")
    if args.issues and not (token and target):
        print("--issues needs GITHUB_TOKEN and GITHUB_REPOSITORY", file=sys.stderr)
        return 2
    github = GitHub(token)
    try:
        brokers = json.loads(CONFIG.read_text(encoding="utf-8"))["brokers"]
        for broker in brokers:
            head, changes = check(github, broker)
            name, baseline = broker["name"], broker["baseline"]
            if head == baseline:
                print(f"{name}: no new commit since {baseline[:7]}")
            elif not changes:
                print(f"{name}: {baseline[:7]} -> {head[:7]}, nothing hoga relies on changed")
            else:
                print(f"{name}: {baseline[:7]} -> {head[:7]}, {len(changes)} change(s)")
                for change in changes:
                    print(f"  - {change}")
                if args.issues:
                    print(f"  issue {sync_issue(github, target, broker, head, changes)}")
    except (WatchError, OSError, KeyError, ValueError) as error:
        print(f"spec watch failed: {error!r}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
