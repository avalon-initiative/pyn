---
title: "pyn format-patch"
description: "Write commits as patch emails (a git repository only)."
audience: user
---

# pyn format-patch

Write commits as patch emails (a git repository only).

See also: [Patches and hooks](../concepts/git/patches-and-hooks.md).

## Usage

```text
pyn format-patch [OPTIONS] [REVS]...
```

## Arguments

- `[<REVS>...]`: `<since>` or `<a>..<b>`.

## Options

- `--stdout`: Write the patches to standard output instead of files.
- `-o, --output-directory <DIR>`: Write the files into this folder (created if missing; the current folder if omitted).
- `-n, --numbered`: Number the subjects `[PATCH n/m]` even for one patch.
- `-N, --no-numbered`: Never number the subjects.
- `--subject-prefix <PREFIX>`: Use `[<prefix> n/m]` in place of `[PATCH n/m]`.
- `--cover-letter`: Also write `0000-cover-letter.patch`.
- `-s, --signoff`: Add a `Signed-off-by` trailer for the committer.
- `--signature <TEXT>`: End each patch with this text instead of pyn's version line.
- `--no-signature`: End the patches without a signature.
- `--no-stat`: Leave out the diffstat.
- `-p, --patch`: Same as `--no-stat`.
- `--root`: Include the root commit as a patch.
- `-U, --unified <N>`: Lines of context around each change.
- `--suffix <SUFFIX>`: File name ending, `.patch` if omitted.
- `-q, --quiet`: Do not print the file names.
- `--no-renames`: Accepted: renames are never detected.
