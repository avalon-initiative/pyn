#!/usr/bin/env python3
"""Lint migrations added since the last release tag for statements that lock a large table for long (#2502).

A file opts out with a `-- lock-ok: <reason>` line. Only the large tables are checked.
"""
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
DIR = "crates/pyn-postgres/migrations"
LARGE = "revisions|commits|audit_events|path_keys|locks|commit_pointers|trees"
T = rf"(?:public\.)?\"?(?:{LARGE})\"?\b"
RULES = [
    (rf"^update\s+{T}", "UPDATE of a large table in one statement; batch it (LIMIT) or do it after start"),
    (rf"^delete\s+from\s+{T}", "DELETE from a large table in one statement; batch it or do it after start"),
    (rf"^alter\s+table\s+(?:if\s+exists\s+)?(?:only\s+)?{T}.*\balter\s+column\s+\S+\s+(?:set\s+data\s+)?type\b", "ALTER COLUMN TYPE rewrites the table"),
    (rf"^alter\s+table\s+(?:if\s+exists\s+)?(?:only\s+)?{T}.*\bset\s+not\s+null\b", "SET NOT NULL scans the table under lock"),
    (rf"^alter\s+table\s+(?:if\s+exists\s+)?(?:only\s+)?{T}.*\badd\s+(?:constraint\b|foreign\s+key|check\b|unique\b)(?!.*\bnot\s+valid\b)", "ADD CONSTRAINT without NOT VALID scans the table under lock"),
    (rf"^create\s+(?:unique\s+)?index\s+(?!concurrently\b)(?:if\s+not\s+exists\s+)?\S+\s+on\s+(?:only\s+)?{T}", "CREATE INDEX without CONCURRENTLY blocks writes"),
]


def git(*args):
    return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True)


def last_tag():
    out = git("tag", "--sort=-v:refname", "--list", "v*").stdout.split()
    return next((t for t in out if re.fullmatch(r"v\d+\.\d+\.\d+", t)), None)


def statements(sql):
    sql = re.sub(r"--[^\n]*", "", sql)
    for stmt in sql.split(";"):
        stmt = " ".join(stmt.split())
        if stmt:
            yield stmt


def lint(sql):
    if re.search(r"^--\s*lock-ok:\s*\S", sql, re.M):
        return []
    return [msg for stmt in statements(sql) for pat, msg in RULES if re.search(pat, stmt, re.I)]


def main():
    tag = last_tag()
    if tag is None:
        print("no release tag found; migration lint skipped (fetch tags to enable it)")
        return 0
    old = {pathlib.PurePath(p).name for p in git("ls-tree", "--name-only", tag, f"{DIR}/").stdout.split()}
    failed = False
    for path in sorted((ROOT / DIR).glob("*.sql")):
        if path.name in old:
            continue
        for msg in lint(path.read_text()):
            print(f"{DIR}/{path.name}: {msg} (add `-- lock-ok: <reason>` if it is safe)")
            failed = True
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
