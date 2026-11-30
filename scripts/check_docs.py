#!/usr/bin/env python3
"""Check docs/ against the documentation site's content contract and every relative markdown link in the repo."""
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
DOCS = ROOT / "docs"
AUDIENCES = {"user", "operator", "maintainer"}
LINK = re.compile(r"(?<!!)\[[^\]]*\]\(([^)\s]+)\)")
FENCE = re.compile(r"^```.*?^```", re.S | re.M)
FRONT = re.compile(r"\A---\n(.*?)\n---\n", re.S)


def slug(heading: str) -> str:
    s = re.sub(r"[`*_]", "", heading.strip().lower())
    s = re.sub(r"[^\w\- ]", "", s)
    return s.replace(" ", "-")


def anchors(path: pathlib.Path) -> set[str]:
    text = FENCE.sub("", path.read_text())
    return {slug(m.group(1)) for m in re.finditer(r"^#{1,6}\s+(.*)$", text, re.M)}


def front_matter(text: str, problems: list[str]) -> dict[str, str]:
    # Flat `key: value` lines only; a plain value that YAML would misread must be quoted.
    m = FRONT.match(text)
    if not m:
        return {}
    out = {}
    for line in m.group(1).splitlines():
        key, sep, value = line.partition(":")
        value = value.strip()
        if not sep or not key.strip():
            problems.append(f"front matter line is not `key: value`: {line}")
            continue
        quoted = len(value) > 1 and value[0] == value[-1] and value[0] in "\"'"
        if not quoted and (": " in value or " #" in value or value[:1] in "[]{}&*!|>'\"%@`#,?-"):
            problems.append(f"quote the front matter value of `{key.strip()}`")
        out[key.strip()] = value[1:-1] if quoted else value
    return out


def nav_pages(path: pathlib.Path) -> list[str]:
    # The subset of YAML _nav.yml uses: `- section:` items with `pages:` entries, each `- page.md` or `- path: page.md`.
    pages = []
    for line in path.read_text().splitlines():
        m = re.match(r"^\s+-\s+(?:path:\s*)?([^\s#:]+\.md)\s*$", line)
        if m:
            pages.append(m.group(1))
    return pages


bad = []
for md in sorted(ROOT.rglob("*.md")):
    if {".git", "node_modules", "target"} & set(md.relative_to(ROOT).parts):
        continue
    in_docs = DOCS in md.parents
    text = FENCE.sub("", md.read_text())
    for target in LINK.findall(text):
        if re.match(r"^[a-z]+:", target):
            continue
        file_part, _, frag = target.partition("#")
        dest = (md.parent / file_part).resolve() if file_part else md
        if not dest.exists():
            bad.append(f"{md.relative_to(ROOT)}: missing file {target}")
        elif in_docs and DOCS.resolve() not in dest.parents and dest != DOCS.resolve():
            bad.append(f"{md.relative_to(ROOT)}: link leaves docs/, use a full repository link: {target}")
        elif frag and dest.suffix == ".md" and frag not in anchors(dest):
            bad.append(f"{md.relative_to(ROOT)}: missing anchor {target}")

published = set()
for md in sorted(DOCS.rglob("*.md")):
    rel = md.relative_to(DOCS).as_posix()
    problems: list[str] = []
    fm = front_matter(md.read_text(), problems)
    bad += [f"docs/{rel}: {p}" for p in problems]
    for key in ("title", "description", "audience"):
        if not fm.get(key):
            bad.append(f"docs/{rel}: front matter needs `{key}`")
    if fm.get("audience") and fm["audience"] not in AUDIENCES:
        bad.append(f"docs/{rel}: audience must be one of {', '.join(sorted(AUDIENCES))}")
    if fm.get("audience") != "maintainer":
        published.add(rel)

nav = DOCS / "_nav.yml"
if published and not nav.exists():
    bad.append("docs/_nav.yml is missing")
elif nav.exists():
    listed = nav_pages(nav)
    for page in listed:
        if not (DOCS / page).exists():
            bad.append(f"docs/_nav.yml: no such page {page}")
        elif page not in published:
            bad.append(f"docs/_nav.yml: {page} is a maintainer page, leave it out")
    for page in sorted(published - set(listed)):
        bad.append(f"docs/_nav.yml: {page} is published but not listed")

print("\n".join(bad) if bad else "docs ok")
sys.exit(1 if bad else 0)
