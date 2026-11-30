---
title: "pyn check-mailmap"
description: "Show the canonical name and email of contacts (a git repository only)."
audience: user
---

# pyn check-mailmap

Show the canonical name and email of contacts (a git repository only).

See also: [Log, show and status](../concepts/git/log-and-status.md).

## Usage

```text
pyn check-mailmap [OPTIONS] [CONTACTS]...
```

## Arguments

- `[<CONTACTS>...]`: Contacts as `Name <user@host>` or `<user@host>`.

## Options

- `--stdin`: Read more contacts, one per line, from standard input.
