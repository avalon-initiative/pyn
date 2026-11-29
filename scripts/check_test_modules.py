#!/usr/bin/env python3
"""Fail when a crate that builds its integration tests as one binary (`autotests = false`) has a tests/*.rs file that
tests/it.rs does not declare, since cargo would then never compile or run it."""
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
MOD = re.compile(r"^mod ([a-z0-9_]+);", re.M)


def main() -> int:
    failures = []
    for manifest in sorted(ROOT.glob("crates/*/Cargo.toml")):
        if not re.search(r"^autotests\s*=\s*false", manifest.read_text(), re.M):
            continue
        tests = manifest.parent / "tests"
        root = tests / "it.rs"
        if not root.is_file():
            failures.append(f"{root.relative_to(ROOT)}: missing")
            continue
        declared = set(MOD.findall(root.read_text()))
        for f in sorted(tests.glob("*.rs")):
            if f != root and f.stem not in declared:
                failures.append(f"{f.relative_to(ROOT)}: not declared in tests/it.rs, so it never runs")
    for line in failures:
        print(line, file=sys.stderr)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
