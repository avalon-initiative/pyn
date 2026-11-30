---
title: "pyn show"
description: "Show a commit: its message and what it changed (the newest commit if none is named)."
audience: user
---

# pyn show

Show a commit: its message and what it changed (the newest commit if none is named).

See also: [Commits, snapshots and diff](../concepts/commits.md), [Log, show and status](../concepts/git/log-and-status.md).

## Usage

```text
pyn show [OPTIONS] [ARGS]... [-- <PATHS>...]
```

## Arguments

- `[<ARGS>...]`: Commits (`HEAD`, `HEAD~N`, `HEAD^` or a hash of at least 4 digits), then paths; a git repository takes several.
- `[<PATHS>...]`: Paths to limit the diff to, after `--`.

## Options

- `-s, --no-patch`: Print only the commit, not its diff.
- `--first-parent`: Diff a merge against its first parent unless an option says otherwise.
- `-m`: Show a merge's diff against each parent in turn (`--diff-merges=on`).
- `-c`: Show a combined diff of a merge against all its parents (implies `-p`).
- `--cc`: Show a combined diff that leaves out hunks taken from one parent (implies `-p`).
- `--dd`: Show a merge's diff against its first parent (implies `-p`).
- `--no-diff-merges`: Show no diff for merges.
- `--remerge-diff`: Diff a merge against a fresh merge of its parents (implies `-p`).
- `--diff-merges <MODE>`: How to show a merge's diff: off, none, on, m, first-parent, 1, separate, combined, c, dense-combined, cc or remerge.
- `--oneline`: One line per commit: the abbreviated id and the subject.
- `--format=<FORMAT>`: `oneline`, `short`, `medium`, `full`, `fuller`, `raw`, or a template such as `%h %s`.
- `--pretty[=<FORMAT>]`: Like `--format`; without a value it is `medium`.
- `--date <STYLE>`: `default`, `iso`, `iso-strict`, `rfc`, `short`, `relative`, `unix` or `raw`.
- `--abbrev-commit`: Show full ids in the `commit` line, or with `--abbrev-commit` the abbreviated one.
- `--no-abbrev-commit`
- `--expand-tabs[=<N>]`: Expand tabs in the message to multiples of N columns (8 without a value); the default for `medium`, `full` and `fuller`.
- `--no-expand-tabs`
- `--use-mailmap`: Print mapped names and emails (per `.mailmap`) in the `Author:` and `Commit:` lines.
- `--no-use-mailmap`
- `--decorate[=<STYLE>]`: Name the refs at each commit: `short` (the default), `full`, `auto` or `no`.
- `--no-decorate`: Do not name the refs at each commit.
- `--decorate-refs <PATTERN>`: Name only the refs that match a pattern (a glob, or a ref or a folder of refs).
- `--decorate-refs-exclude <PATTERN>`: Leave out the refs that match a pattern.
- `--show-signature`: Check and print each signed commit's signature; on a pyn server, the server's verification of it.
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
