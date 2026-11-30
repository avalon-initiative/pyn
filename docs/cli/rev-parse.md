---
title: "pyn rev-parse"
description: "Print the object ids revisions name, and facts about the repository (a git repository only)."
audience: user
---

# pyn rev-parse

Print the object ids revisions name, and facts about the repository (a git repository only).

See also: [Search and inspection](../concepts/git/inspection.md).

## Usage

```text
pyn rev-parse [OPTIONS] [ARG]...
```

## Arguments

- `[<ARG>...]`: Options and revisions, handled in order: `--verify`, `--short[=<n>]`, `--abbrev-ref[=strict|loose]`, `--symbolic`, `--symbolic-full-name`, `-q`, `--git-dir`, `--absolute-git-dir`, `--git-common-dir`, `--show-toplevel`, `--show-prefix`, `--show-cdup`, `--is-inside-work-tree`, `--is-inside-git-dir`, `--is-bare-repository`, `--is-shallow-repository`, `--show-object-format`, `--all`, `--branches`, `--tags`, `--remotes`, then `<rev>`, `^<rev>`, `<a>..<b>`, `<a>...<b>`, `<rev>^@`, `<rev>^!`, `<tree-ish>:<path>`, `:<path>`.
