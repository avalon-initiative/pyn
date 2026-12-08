---
title: "pyn ls-remote"
description: "List the references in a remote git repository (ssh, smart HTTP or a local path; works anywhere)."
audience: user
---

# pyn ls-remote

List the references in a remote git repository (ssh, smart HTTP or a local path; works anywhere).

See also: [Transports and credentials](../concepts/git/transports.md).

## Usage

```text
pyn ls-remote [OPTIONS] [REPOSITORY] [PATTERNS]...
```

## Arguments

- `[<REPOSITORY>]`: A remote name or a URL; the default is `origin`.
- `[<PATTERNS>...]`: Show only references whose name ends with one of these (`*` and `?` match).

## Options

- `--heads`: Show only branches. Also `--branches`.
- `-t, --tags`: Show only tags.
- `--refs`: Leave out `HEAD` and peeled tags (`<tag>^{}`).
- `--symref`: Show the branch each symbolic reference points to.
- `--exit-code`: Exit with status 2 when no reference matches.
