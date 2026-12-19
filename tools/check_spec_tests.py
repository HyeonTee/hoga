#!/usr/bin/env python3
"""명세의 요구 사항과 테스트 이름이 어긋나지 않는지 본다.

- 명세가 "구현됨"이라고 적은 요구 사항(예: KIS-AUTH-16)마다 다음 중 하나가 있어야 한다.
  - 그 식별자를 이름에 담은 테스트(`kis_auth_16_…`)
  - 그 식별자를 적은 문서 주석 안의 예제(컴파일되지 않아야 하는 것을 `compile_fail`로 확인)
  - 명세의 "코드 검토로 확인하는 요구 사항: …" 줄
- 테스트 이름이 가리키는 식별자는 명세에 정의되어 있어야 한다.
- 코드 검토로 확인한다고 적은 식별자는 명세에 정의되어 있어야 하고, 테스트가 생겼으면
  그 줄에서 빼야 한다.

`--strict`를 주면 어긋남이 있을 때 실패한다. 없으면 경고만 낸다.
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
REVIEWED = re.compile(r"^코드 검토로 확인하는 요구 사항:([^.]*)\.", re.MULTILINE)
DOC_LINE = re.compile(r"^\s*//[/!]")
TEST_NAME = re.compile(r"\bfn ((?:kis|core)_[a-z]+)_(\d+)_\w+")


def ids_in(text):
    """`KIS-AUTH-1~5, 10~16, 48` 같은 표기를 식별자 집합으로 푼다."""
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
        rows = [line for line in text.splitlines() if line.startswith("| 구현됨 |")]
        if rows:
            for row in rows:
                implemented |= ids_in(row) & here
        elif re.search(r"^- 상태: 구현됨", text, re.MULTILINE):
            implemented |= here
        for listed in REVIEWED.findall(text):
            for requirement in ids_in(listed):
                reviewed[requirement] = path.name
    return defined, implemented, reviewed


def doc_examples(text):
    """예제가 든 문서 주석 덩어리에 적힌 식별자."""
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
            (where, None, f"{label(requirement)}: 구현됨으로 적혀 있지만 가리키는 테스트나 문서 예제가 없습니다")
        )

    for requirement, spec in sorted(reviewed.items()):
        where = f"docs/spec/{spec}"
        if requirement not in defined:
            problems.append((where, None, f"{label(requirement)}: 코드 검토로 확인한다고 적혀 있지만 명세에 정의가 없습니다"))
        elif requirement in named:
            problems.append((where, None, f"{label(requirement)}: 테스트가 있으므로 코드 검토 목록에서 빼야 합니다"))

    for requirement in sorted(set(named) - set(defined)):
        path, line = named[requirement]
        problems.append((str(path), line, f"{label(requirement)}: 테스트가 가리키지만 명세에 정의가 없습니다"))

    for where, line, message in problems:
        if annotate:
            position = f"file={where}" + (f",line={line}" if line else "")
            print(f"::{'error' if strict else 'warning'} {position}::{message}")
        else:
            print(f"{where}{f':{line}' if line else ''}: {message}")

    print(
        f"요구 사항 {len(defined)}개 중 구현됨 {len(implemented)}개 "
        f"(테스트 {len(implemented & set(named))}, "
        f"문서 예제 {len((implemented & exemplified) - set(named))}, "
        f"코드 검토 {len(set(reviewed) & implemented)}), 어긋남 {len(problems)}개"
    )
    return 1 if strict and problems else 0


if __name__ == "__main__":
    sys.exit(main())
