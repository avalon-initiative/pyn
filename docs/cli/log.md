---
title: "pyn log"
description: "Show a path's revisions, or without a path the repository's, newest first: each row's commit, and `rN` for an exclusive path."
audience: user
---

# pyn log

Show a path's revisions, or without a path the repository's, newest first: each row's commit, and `rN` for an exclusive path.

On a pyn server `--author` and `--grep` take one plain string each, and these need a git repository: `--committer`, `--invert-grep`, `--all-match`, `-E`, `-F`, `--basic-regexp`, `-P`, `--merges`, `--no-merges`, `--skip`, `--reverse`, `--all`, `--first-parent`, `--graph`, `--follow`, `-S`, `-G`, `--show-signature`, `--decorate`, `--abbrev`, the merge diff options and more than one path.

Also available as `history`.

Takes `--json`: see [CLI JSON output](../cli-json.md#log) for the document it prints.

See also: [Commits, snapshots and diff](../concepts/commits.md), [Log, show and status](../concepts/git/log-and-status.md).

## Usage

```text
pyn log [OPTIONS] [PATH] [REV_OR_PATH]... [-- <PATH>...]
```

## Arguments

- `[<PATH>]`
- `[<REV_OR_PATH>...]`: More revisions (`<a>..<b>`, `<a>...<b>`, `^<rev>`), then paths.
- `[<PATH>...]`: Paths, after `--`.

## Options

- `--filter <FILTER>`: Only paths matching this glob; without a slash it matches at any depth (`*.ts`, `Source/**`). A pyn server only.
- `-n, --max-count <LIMIT>`: Show at most this many revisions (50 for the repository view, all for a path). Also `--limit`.
- `--commits`: List commits instead of revisions.
- `--ref <REF>`: Read the history a branch, tag or commit id (tried in that order) contains instead of the workspace's branch (a pyn server only).
- `--oneline`: One line per commit: the abbreviated id and the subject.
- `--format=<FORMAT>`: `oneline`, `short`, `medium`, `full`, `fuller`, `raw`, or a template such as `%h %s`.
- `--pretty[=<FORMAT>]`: Like `--format`; without a value it is `medium`.
- `--date <STYLE>`: `default`, `iso`, `iso-strict`, `rfc`, `short`, `relative`, `unix` or `raw`.
- `--abbrev-commit`: Abbreviate the id in the `commit` line, which is shown in full otherwise.
- `--no-abbrev-commit`
- `--expand-tabs[=<N>]`: Expand tabs in the message to multiples of N columns (8 without a value); the default for `medium`, `full` and `fuller`.
- `--no-expand-tabs`
- `--use-mailmap`: Print mapped names and emails (per `.mailmap`) in the `Author:` and `Commit:` lines.
- `--no-use-mailmap`
- `--abbrev[=<N>]`: Minimum object-id width; a bare flag uses the configured default on a git home.
- `--no-abbrev`: Show full object ids on a git home.
- `-M, --find-renames[=<N>]`: Detect renames, optionally with a similarity threshold (`-M90%`); on by default in a git repository.
- `-C, --find-copies[=<N>]`: Detect copies as well as renames, optionally with a threshold.
- `-B, --break-rewrites[=<N>]`: Split a file that is mostly rewritten into a deletion and an addition: `-B<n>/<m>`.
- `--no-renames`: Turn rename detection off.
- `--find-copies-harder`: Also take unmodified files as copy sources (`-C -C`).
- `-l <N>`: Give up exhaustive rename detection beyond this many files on a side (`diff.renameLimit`).
- `-E, --extended-regexp`: Read the patterns of `--author`, `--committer` and `--grep` as extended regular expressions.
- `-F, --fixed-strings`: Read them as fixed strings.
- `--basic-regexp`: Read them as basic regular expressions (the default).
- `-P, --perl-regexp`: Read them as Perl-compatible regular expressions (refused: no such engine is built in).
- `--author <PATTERN>`: Only commits whose author matches the regular expression; repeat for any of several.
- `--committer <PATTERN>`: Only commits whose committer matches the regular expression; repeat for any of several.
- `--grep <PATTERN>`: Only commits whose message matches the regular expression; repeat for any of several.
- `-i, --regexp-ignore-case`: Match `--author`, `--committer` and `--grep` ignoring case.
- `--invert-grep`: Only commits whose message matches none of the `--grep` patterns.
- `--all-match`: Only commits whose message matches every `--grep` pattern.
- `--since <DATE>`: Only commits committed after this date.
- `--until <DATE>`: Only commits committed before this date.
- `--no-merges`: Leave out commits with more than one parent.
- `--merges`: Only commits with more than one parent.
- `--skip <N>`: Skip this many commits first.
- `--reverse`: Print the selected commits oldest first.
- `-S <STRING>`: Only commits that change the number of occurrences of this text.
- `-G <REGEX>`: Only commits with a changed line that matches the regular expression.
- `--follow`: Follow the history of the one path through renames.
- `--graph`: Draw the history as a graph in front of each line.
- `--all`: Start from `HEAD` and every ref.
- `--first-parent`: Follow only the first parent of each commit.
- `--show-signature`: Check and print each signed commit's signature.
- `--decorate[=<STYLE>]`: Name the refs at each commit: `short` (the default), `full`, `auto` or `no`.
- `--no-decorate`: Do not name the refs at each commit.
- `--decorate-refs <PATTERN>`: Name only the refs that match a pattern (a glob, or a ref or a folder of refs).
- `--decorate-refs-exclude <PATTERN>`: Leave out the refs that match a pattern.
- `-m`: Show a merge's diff against each parent in turn (`--diff-merges=on`).
- `-c`: Show a combined diff of a merge against all its parents (implies `-p`).
- `--cc`: Show a combined diff that leaves out hunks taken from one parent (implies `-p`).
- `--dd`: Show a merge's diff against its first parent (implies `-p`).
- `--no-diff-merges`: Show no diff for merges.
- `--remerge-diff`: Diff a merge against a fresh merge of its parents (implies `-p`).
- `--diff-merges <MODE>`: How to show a merge's diff: off, none, on, m, first-parent, 1, separate, combined, c, dense-combined, cc or remerge.
- `--stat[=<WIDTHS>]`: A diffstat after each commit, optionally `=<width>[,<name-width>[,<count>]]`.
- `--shortstat`: Only the summary line of the diffstat.
- `--name-only`: The names of the changed files.
- `--summary`: Show creations, deletions, renames and mode changes.
- `--name-status`: The names and the kind of change (A, M, D) of the changed files.
- `-p, --patch`: The patch of each commit.
- `-U, --unified <N>`: Lines of context in the patch (implies `-p`).
- `--raw`: The modes, ids and status letter of each change.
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
