#!/usr/bin/env python3
"""Check that spec requirements and test names agree.

- Every requirement a spec marks "Implemented" (for example KIS-AUTH-16) needs one of:
  - a test whose name carries the ID (`kis_auth_16_…`)
  - an example in a doc comment that cites the ID (a `compile_fail` example shows that
    something must not compile)
  - the spec's "Requirements verified by code review: …" line
- An ID that a test name points at must be defined in a spec.
- An ID listed as verified by code review must be defined in a spec, and must come off that
  line once a test exists.

With `--strict` any mismatch fails the run. Without it mismatches are only warnings.
"""

import os
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
SPEC_DIR = ROOT / "docs" / "spec"
CODE_DIR = ROOT / "crates"

DEFINED = re.compile(r"^- \*\*([A-Z]+-[A-Z]+)-(\d+)\*\*", re.MULTILINE)
RANGE_HEAD = re.compile(r"([A-Z]+-[A-Z]+)-(\d+)(?:~(\d+))?")
RANGE_TAIL = re.compile(r"\s*,\s*(\d+)(?:~(\d+))?(?![\d-])")
REVIEWED = re.compile(r"^Requirements verified by code review:([^.]*)\.", re.MULTILINE)
DOC_LINE = re.compile(r"^\s*//[/!]")
TEST_NAME = re.compile(r"\bfn ((?:kis|kiwoom|toss|core|transport|hoga|test)_[a-z]+)_(\d+)_\w+")


def ids_in(text):
    """Expand a notation such as `KIS-AUTH-1~5, 10~16, 48` into a set of IDs."""
    found = set()
    position = 0
    while True:
        head = RANGE_HEAD.search(text, position)
        if head is None:
            return found
        prefix = head.group(1)
        first, last = int(head.group(2)), int(head.group(3) or head.group(2))
        found.update((prefix, number) for number in range(first, last + 1))
        position = head.end()
        while True:
            tail = RANGE_TAIL.match(text, position)
            if tail is None:
                break
            first, last = int(tail.group(1)), int(tail.group(2) or tail.group(1))
            found.update((prefix, number) for number in range(first, last + 1))
            position = tail.end()


def read_specs():
    defined, implemented, reviewed = {}, set(), {}
    for path in sorted(SPEC_DIR.glob("*.md")):
        if path.name == "README.md":
            continue
        text = path.read_text(encoding="utf-8")
        here = {(prefix, int(number)) for prefix, number in DEFINED.findall(text)}
        for requirement in here:
            defined[requirement] = path.name
        rows = [line for line in text.splitlines() if line.startswith("| Implemented |")]
        if rows:
            for row in rows:
                implemented |= ids_in(row) & here
        elif re.search(r"^- Status: Implemented", text, re.MULTILINE):
            implemented |= here
        for listed in REVIEWED.findall(text):
            for requirement in ids_in(listed):
                reviewed[requirement] = path.name
    return defined, implemented, reviewed


def doc_examples(text):
    """IDs cited in doc-comment blocks that contain an example."""
    found, block = set(), []
    for line in text.splitlines() + [""]:
        if DOC_LINE.match(line):
            block.append(line)
            continue
        if block:
            joined = "\n".join(block)
            if "```" in joined:
                found |= ids_in(joined)
            block = []
    return found


def read_tests():
    named, exemplified = {}, set()
    for path in sorted(CODE_DIR.rglob("*.rs")):
        text = path.read_text(encoding="utf-8")
        for match in TEST_NAME.finditer(text):
            requirement = (match.group(1).upper().replace("_", "-"), int(match.group(2)))
            line = text.count("\n", 0, match.start()) + 1
            named.setdefault(requirement, (path.relative_to(ROOT), line))
        exemplified |= doc_examples(text)
    return named, exemplified


def label(requirement):
    return f"{requirement[0]}-{requirement[1]}"


def main():
    strict = "--strict" in sys.argv[1:]
    annotate = os.environ.get("GITHUB_ACTIONS") == "true"
    defined, implemented, reviewed = read_specs()
    named, exemplified = read_tests()
    problems = []

    for requirement in sorted(implemented - set(named) - exemplified - set(reviewed)):
        where = f"docs/spec/{defined[requirement]}"
        problems.append(
            (where, None, f"{label(requirement)}: marked Implemented, but no test or doc example points at it")
        )

    for requirement, spec in sorted(reviewed.items()):
        where = f"docs/spec/{spec}"
        if requirement not in defined:
            problems.append((where, None, f"{label(requirement)}: listed as verified by code review, but no spec defines it"))
        elif requirement in named:
            problems.append((where, None, f"{label(requirement)}: has a test, so take it off the code-review line"))

    for requirement in sorted(set(named) - set(defined)):
        path, line = named[requirement]
        problems.append((str(path), line, f"{label(requirement)}: a test points at it, but no spec defines it"))

    for where, line, message in problems:
        if annotate:
            position = f"file={where}" + (f",line={line}" if line else "")
            print(f"::{'error' if strict else 'warning'} {position}::{message}")
        else:
            print(f"{where}{f':{line}' if line else ''}: {message}")

    print(
        f"{len(implemented)} of {len(defined)} requirements implemented "
        f"({len(implemented & set(named))} by test, "
        f"{len((implemented & exemplified) - set(named))} by doc example, "
        f"{len(set(reviewed) & implemented)} by code review), {len(problems)} mismatches"
    )
    return 1 if strict and problems else 0


if __name__ == "__main__":
    sys.exit(main())
