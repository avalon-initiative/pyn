---
title: "pyn diff"
description: "Show changes between the workspace and a commit, between two commits, or since the last update."
audience: user
---

# pyn diff

Show changes between the workspace and a commit, between two commits, or since the last update.

On a pyn server these need a git repository: `--raw`, `-z`, `--abbrev`, `--no-abbrev`, the whitespace options other than `-w`, `-W`, `--inter-hunk-context`, the prefix options, `--full-index`, `-a`, the algorithm and indent heuristic options, external diff and textconv, `-R`, `--diff-filter`, `--find-copies-harder`, color and word diff, `--stat-width` and the other diffstat sizes, `--compact-summary`, `--dirstat` and `--ignore-submodules`.

See also: [Diffs](../concepts/diff.md).

## Usage

```text
pyn diff [OPTIONS] [ARGS]... [-- <PATHS>...]
```

## Arguments

- `[<ARGS>...]`: Up to two commits (`HEAD`, `HEAD~2`, `HEAD^`, a commit hash, or `a1b2c3d4..HEAD`), then paths. On a pyn server a side left out of `..` is `HEAD`, and `a...b` is refused.
- `[<PATHS>...]`: Paths to limit the diff to, after `--`.

## Options

- `-U, --unified <N>`: Lines of context around each change. Default: `3`.
- `--stat[=<WIDTHS>]`: Show a diffstat instead of the patch, optionally `=<width>[,<name-width>[,<count>]]`.
- `--shortstat`: Show only the totals line of the diffstat.
- `--numstat`: Show added and deleted line counts per file.
- `--check`: Report trailing whitespace and space before tab in added lines; exit with 2 if any.
- `--name-only`: Show only the names of changed files.
- `--name-status`: Show the names and the kind of change (A, M, D, and R or C with a similarity) of changed files.
- `--summary`: Show creations, deletions, renames and mode changes.
- `-M, --find-renames[=<N>]`: Detect renames, optionally with a similarity threshold (`-M90%`); on by default in a git repository.
- `-C, --find-copies[=<N>]`: Detect copies as well as renames, optionally with a threshold.
- `-B, --break-rewrites[=<N>]`: Split a file that is mostly rewritten into a deletion and an addition: `-B<n>/<m>`.
- `--no-renames`: Turn rename detection off.
- `--find-copies-harder`: Also take unmodified files as copy sources (`-C -C`).
- `-l <N>`: Give up exhaustive rename detection beyond this many files on a side (`diff.renameLimit`).
- `-w, --ignore-all-space`: Ignore whitespace when comparing lines.
- `-b, --ignore-space-change`: Ignore changes in the amount of whitespace.
- `--ignore-space-at-eol`: Ignore whitespace at the end of a line.
- `--ignore-cr-at-eol`: Ignore a carriage return at the end of a line.
- `--ignore-blank-lines`: Ignore changes that only add or remove blank lines.
- `-W, --function-context`: Show the whole function around each change.
- `--inter-hunk-context <N>`: Merge hunks that are at most this many lines apart beyond the context.
- `--full-index`: Show whole object ids on the `index` lines.
- `--src-prefix <PREFIX>`: Prefix for the old file names in the patch (`a/` by default).
- `--dst-prefix <PREFIX>`: Prefix for the new file names in the patch (`b/` by default).
- `--no-prefix`: Leave the `a/` and `b/` prefixes off the file names in the patch.
- `-a, --text`: Treat every file as text.
- `--no-textconv`: Show a patch of the files as they are, without running their `textconv` commands.
- `--textconv`: Run the `textconv` commands of the files (the default).
- `--minimal`: Spend extra time to find the smallest set of changes.
- `--diff-algorithm <ALGORITHM>`: Choose the algorithm that finds the changes: `default` (`myers`), `minimal`, `patience` or `histogram`.
- `--patience`: Same as `--diff-algorithm=patience`.
- `--histogram`: Same as `--diff-algorithm=histogram`.
- `--indent-heuristic`: Slide changed blocks to where they read best (the default).
- `--no-indent-heuristic`: Leave changed blocks where the diff first put them.
- `--ext-diff`: Run the external diff programs of the files (`diff` does by default).
- `--no-ext-diff`: Do not run external diff programs.
- `-R`: Swap the two sides of the comparison.
- `--diff-filter <KINDS>`: Keep only the files changed in these ways: `A` added, `C` copied, `D` deleted, `M` modified, `R` renamed, `T` type changed; lower case leaves them out.
- `--color[=<WHEN>]`: Color the output: `always`, `never` or `auto` (a terminal); `always` without a value.
- `--no-color`: Do not color the output.
- `--word-diff[=<MODE>]`: Show changes word by word: `plain`, `color`, `porcelain` or `none`; `plain` without a value.
- `--word-diff-regex <REGEX>`: What counts as a word in word diff output (an extended regular expression); implies `--word-diff`.
- `--color-words[=<REGEX>]`: `--word-diff=color`, optionally with a word regular expression.
- `--ws-error-highlight <KIND>`: Where whitespace errors are painted in colored output: `new`, `old`, `context`, `all`, `none`.
- `--stat-width <N>`: Width of the whole diffstat.
- `--stat-name-width <N>`: Width of the file names in the diffstat.
- `--stat-graph-width <N>`: Width of the graph in the diffstat.
- `--stat-count <N>`: Number of files the diffstat lists.
- `--compact-summary`: Note creations, deletions and mode changes next to the names in the diffstat.
- `--dirstat[=<PARAMS>]`: Show where the change falls by folder, optionally `=<params>` (`lines`, `files`, `cumulative`, a cut-off).
- `--dirstat-by-file[=<PARAMS>]`: `--dirstat=files`, optionally with more parameters.
- `--cumulative`: `--dirstat=cumulative`.
- `--raw`: Show each change as a line of modes, ids and a status letter.
- `-z`: End each record with a NUL instead of a newline (with `--raw`, `--name-only`, `--name-status` and `--numstat`).
- `--abbrev[=<N>]`: Minimum object-id width; a bare flag uses the configured default on a git home.
- `--no-abbrev`: Show full object ids on a git home.
- `-p, --patch`: Show the patch (the default).
- `--patch-with-stat`: Show the diffstat, then the patch.
- `--patch-with-raw`: Show the raw lines, then the patch.
- `--exit-code`: Exit with 1 if there are differences, 0 if none.
- `-q, --quiet`: Print nothing; exit with 1 if there are differences.
- `--cached`: Compare the staged changes with the last commit instead of the work tree with the staged changes.
- `--no-index`: Compare two paths on the file system, in or out of a repository; exits with 1 if they differ.
- `-s, --no-patch`: Print nothing; only the exit status says anything.
- `--ignore-submodules[=<WHEN>]`: Ignore changes in submodules: `none`, `untracked`, `dirty` or `all` (a git repository only).
