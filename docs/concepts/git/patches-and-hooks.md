---
title: "Patches and hooks"
description: "Patch commands and the client hooks pyn runs on a git home."
audience: user
---

# Patches and hooks

Part of [Git compatibility](../git-compatibility.md). Patch commands and the client hooks pyn runs on a git home.

## Patches

`format-patch`, `apply` and `am` write and read the same text as git, and `crates/pyn-cli/tests/git_format_patch.rs`,
`git_apply.rs` and `git_am.rs` compare each with the real git on twin repositories (SHA-1 and SHA-256): standard output, the
files written, exit statuses, whether standard error carries anything, the work tree, the index and, for `am`, the commit ids
and the session files in `.git/rebase-apply`, so git can carry on a session pyn stopped and the other way round. Settings and
options that are not listed are a usage error (`129`) where git would accept them; settings that change the result and are
not read (`format.*`, `am.*`, `apply.ignoreWhitespace`, and `apply.whitespace` for `am`) are refused the same way.

| Command | Supported |
| --- | --- |
| `format-patch` | `<since>`, `<a>..<b>`, `-<n>` (alone, or ending at a revision), `--root`, `--stdout`, `-o <dir>`, `-n`/`--numbered`, `-N`/`--no-numbered`, `--subject-prefix`, `--cover-letter`, `-s`/`--signoff`, `--signature`, `--no-signature`, `--no-stat`/`-p`, `-U<n>`, `--suffix`, `-q`, `--no-renames`. Merge commits are skipped. Files are named `0001-subject.patch` as git names them and listed on standard output. Subjects and names are wrapped and encoded (`=?UTF-8?q?...?=`) as git does, with the MIME headers when the message is not ASCII. With no revision it uses `@{upstream}`, and prints nothing when there is none. |
| `apply` | `--check`, `--stat`, `--numstat`, `--summary`, `--apply`, `--index`, `--cached`, `-R`, `-p<n>`, `-3`/`--3way`, `--whitespace=nowarn\|warn\|fix\|strip\|error\|error-all`, `--allow-empty`, patch files and `-` (standard input). |
| `am` | mbox files and standard input, `--continue`/`-r`, `--skip`, `--abort`, `--quit`, `--show-current-patch[=diff\|raw]`, `-3`/`--3way`, `-s`/`--signoff`, `-q`, `--whitespace=warn\|nowarn`, `-S`/`--gpg-sign`, `--no-gpg-sign`. |

`format-patch` ends each patch with `-- ` and `pyn <version>` where git prints its own version. A rename is a delete and a
create (the diff has no rename detection). A binary change (a NUL in the first 8000 bytes of either side, or a `-diff`
path; the `diff` attribute and `diff.<name>.binary` decide as in `diff`) is written as git does: the `index` line with full
ids, then `GIT binary patch` with a forward and a reverse section, each a `literal` or a `delta` (whichever deflates
smaller), deflated and base85 encoded, so `git am` and `git apply` rebuild the same tree. The deflated bytes and sizes can
differ from git's, which uses another zlib and delta search, so only the text around the data is compared with git's. The
diffstat shows `Bin <old> -> <new> bytes` (`Bin` alone for a mode change). A commit that changes only gitlinks writes
`Subproject commit <id>` hunks as git does. `diff --binary`, `format-patch --full-index`, `textconv` and `funcname` in `format-patch`,
and applying a binary patch with `apply` or `am` are not built. `--cover-letter` is refused (`129`)
when the range walks over a merge commit, because git's diffstat for that letter depends on what it walked. A commit message
with a long first paragraph is joined and wrapped at 78 columns as git does.

`apply` takes hunks exactly where git does: the context must match without fuzz, searched outwards from the line the hunk
names, and a hunk without leading or trailing context is held to the start or end of the file. Everything is checked before
anything is written, so a failure changes nothing (`1`; a malformed patch is `128`), including a patch that needs a folder where a file or a symbolic link is, or a file where a folder keeps files the patches do not remove. It handles creations, deletions, renames,
copies, mode changes, symlinks and several patches (or several files) in one input, applies to the work tree alone, to the work
tree and index (`--index`, which requires the work tree to match the index by content, where git compares file stat data) or to
the index alone, and reports whitespace errors in added lines as `--whitespace=warn` does under the rules of `core.whitespace` and the `whitespace`
attribute (git's default rules without them), but only when it applies the patch, as git does. `--whitespace=<action>` and `apply.whitespace`
(the option wins; an unknown value is `129` for the option and `128` for the setting) choose what to do: `nowarn` and `warn` as before;
`fix` (also `strip`) fixes the added lines as git does for every rule (stripping trailing space and a carriage return before the
newline, `space-before-tab`, `indent-with-non-tab`, `tab-in-indent` and `tabwidth`), removes the blank lines a hunk adds at the end of the
file, matches context and removed lines that equal the file's once both are fixed (the context is then written fixed), lets blank
lines at the end of a hunk's old side be missing from the file, and ends with `N lines applied after fixing whitespace errors`;
`error` and `error-all` check the whole patch and the lines, print what they found (five findings for `error`, all for
`error-all`, which stays on if a later option changes the action), write nothing, print `error: N lines add whitespace errors.` and exit `128`,
still printing `--stat` and the like. In `-R` the removed lines are the ones checked. Several inputs share one count, one summary and
one line numbering, which continues from one input to the next as git's does, and a new blank line at the end of the file counts
among the errors. `apply.ignoreWhitespace` is still refused, and so is `am` with an action other than `warn` or `nowarn`. `--3way` merges each file against the
blob the patch's `index` line names; conflicts are left as `ours`/`theirs` markers (with a base section when
`merge.conflictStyle` is `diff3`; `zdiff3` is a usage error) and as unmerged index entries, with `U <path>` and exit `1`.
Binary patches (`GIT binary patch`), submodule patches and these options are a usage error (`129`): `--reject`, `-C`,
`--ignore-space-change`, `--ignore-whitespace`, `--unidiff-zero`, `--directory`, `--include`, `--exclude`, `-z`, `--recount`,
`--inaccurate-eof`, `--build-fake-ancestor`, `-N`, `--unsafe-paths`, `-v`, `-q` and `--no-add`. A `Binary files a and b differ` patch without data is refused at apply time as git refuses it. `apply` runs only
inside a git repository.

`am` reads UTF-8 and ASCII emails (`Content-Transfer-Encoding` 7bit or 8bit, no multipart) with RFC 2047 headers and the
author, date and subject taken from the email or from the first lines of its body; the subject loses `Re:` and `[...]` tags, and
the message ends at the `---` line. It applies each patch with `apply --index`, commits it with the author and date of the
email and the committer from the configuration, logs `am: <subject>` and keeps the session in `.git/rebase-apply` with git's
file names. Commits are signed when `commit.gpgsign` is set or `-S` is given (`--no-gpg-sign` overrides the setting), with
`-S` applying to the invocation that gives it, as in git. On a failure it prints `Patch failed at <nnnn> <subject>` and the
lines telling how to go on (naming `pyn am`), and exits `128`; `--continue` commits the index, `--skip` resets to `HEAD` and
goes on, `--abort` restores `ORIG_HEAD`. `--3way` rebuilds a base from the blobs in the patch's `index` lines, applies the
patch to it, and merges the result with the current tree as `cherry-pick` merges: conflict markers follow
`merge.conflictStyle`, and no `Removing <path>` lines are printed (older git, which merges with merge-recursive, prints them). A file meeting a folder is moved to `<path>~HEAD` (or `<path>~<subject>`) while its unmerged entries stay at `<path>`, as git leaves them. Maildirs, StGit and Mercurial formats, `-k`, `-b`, `-c`/scissors, `--ignore-date`, `--committer-date-is-author-date`,
`-i`, `--rerere-autoupdate`, `--allow-empty` and `-C`/`-p` are not built (a patch with no changes stops the session with
`Patch is empty.` and the hint to record an empty commit is left out). The apply hooks run as in [Client hooks](#client-hooks);
`-n`/`--no-verify` skips `applypatch-msg` and `pre-applypatch` for the invocation that gives it.

## Client hooks

A git home runs the repository's client hooks as git does, as the user's own processes: no sandbox, in the work tree root, with
standard output sent to standard error and no standard input except where git gives one. A hook is found in `core.hooksPath`
(relative to the work tree root, `~/` expanded) or `<common git dir>/hooks`; only a file with an executable bit counts, so `*.sample` files
are ignored and a non-executable hook earns git's `The '<name>' hook was ignored` hint (silenced by `advice.ignoredHook=false`). pyn
never copies hooks: `clone` creates none, as git's templates give none, so a freshly cloned repository runs no hook until the user installs one.
`pyn.hooks=false` in the git configuration turns every hook off, and the warning naming the hooks that exist returns.

| Hook | Arguments and input | Effect of a nonzero status |
| --- | --- | --- |
| `pre-commit` | none; `GIT_INDEX_FILE`, `GIT_AUTHOR_*`, `GIT_EDITOR=:` | `commit` stops, exit `1`; skipped by `--no-verify`. Runs before the "nothing to commit" check, as in git. With `commit -a` the index is `<git dir>/index.lock`. |
| `pre-merge-commit` | none | `commit` concluding a merge runs it instead of `pre-commit`; a clean `merge` runs it before committing and a veto leaves the merge in progress (exit `1`). Skipped by `--no-verify`. |
| `prepare-commit-msg` | `.git/COMMIT_EDITMSG` (`.git/MERGE_MSG` for a merge) and the source: `message` (`-m`, `-F`), `commit <rev>` (`-C <rev>`, or `HEAD` for `--amend`), `merge`; the hook may rewrite the file | Stops the commit, exit `1`. Not skipped by `--no-verify`. |
| `commit-msg` | the message file; may rewrite it | Stops the commit, exit `1`; skipped by `--no-verify`. |
| `post-commit` | none | Ignored. Runs after the ref moves. |
| `post-rewrite` | `amend` or `rebase`; `<old> <new>` per line on standard input | Ignored. `amend` after `commit --amend` and after each commit a rebase's `squash` or `fixup` replaces; `rebase` once when a rebase ends, with the pairs of its `rewritten-list` (none, no run). `cherry-pick` and `am` do not run it, as in git. |
| `pre-rebase` | the upstream as typed (the configured upstream's ref when none; `--root` for `--root`; the commit id for `pull --rebase`) and the branch when one is given | `rebase` stops, exit `128`; skipped by `--no-verify`. Not run when the branch is already up to date and not forced (`-f`), nor when `--continue`, `--skip` or `--abort` resume. Runs after the check for local changes. |
| `applypatch-msg` | `.git/rebase-apply/final-commit`, which it may rewrite; no `GIT_INDEX_FILE` | `am` stops with the session kept, exit `1`; skipped by `-n`/`--no-verify`. Runs once per patch, before it is applied, not again by `--continue`. |
| `pre-applypatch` | none | `am` stops with the patch applied to the index and the session kept, exit `1`; skipped by `-n`/`--no-verify`. Runs before the commit, also for `--continue`. |
| `post-applypatch` | none | Ignored. After the commit. |
| `post-merge` | `0` | Ignored. After a merge that fast-forwards or commits, not after `commit` concluding one. A `--squash` merge runs it with `1`. |
| `post-checkout` | `<old HEAD> <new HEAD> <flag>`: `1` for `switch` and `checkout` of a branch or commit, `0` for `checkout -- <paths>` and `restore`; the all-zero id stands for no commit. `clone` (not `--bare`, `--no-checkout` or an empty remote) runs it with the zero id, the new `HEAD` and `1`, with `GIT_DIR` set and no `GIT_PREFIX`; `worktree add` (not `--no-checkout` or `--orphan`) runs it the same way from inside the new work tree, with `GIT_PREFIX` as the command's directory | The command exits `1` after finishing its work, as git's does. |
| `reference-transaction` | `prepared`, `committed` or `aborted`; `<old> <new> <ref>` per ref on standard input (see below) | `prepared` refused: the update is not made, `aborted` is reported, and the command fails (`128`). `committed` and `aborted` are ignored. |
| `pre-auto-gc` | none | `gc --auto` (and the automatic `gc` after a command) does nothing and exits `0`. Runs once the repository needs a `gc` and before the "Auto packing" message; `gc` without `--auto` does not run it. |
| `pre-push` | `<remote name or URL> <url>`; one line `<local ref> <local id> <remote ref> <remote id>` per ref about to be sent on standard input (`(delete)` and the zero id for a deletion; refs that are up to date or rejected are left out); also run by `--dry-run` | `push` sends nothing and exits `1`; skipped by `--no-verify`. |

The environment also carries `GIT_PREFIX` (the directory the command was run from, relative to the work tree root, with a trailing `/`, or empty) and
whatever the caller had. `GIT_DIR` and `GIT_WORK_TREE` are not set. Oracle tests run one recording script under git and under pyn on git 2.43 and 2.56 and compare
arguments, standard input, working directory, environment and the resulting exit status and repository state.

`reference-transaction` runs around every ref update pyn makes on a git home, one transaction per update: a branch or tag created, moved or
deleted, the remote-tracking refs `fetch`, `pull` and `push` update, `ORIG_HEAD`, and the commit, merge, reset, `switch`/`checkout` and
`cherry-pick` moves of a branch. A move of the branch `HEAD` is on lists `HEAD` first, then the branch, as git does; a detached `HEAD`
moves as `HEAD` alone. The old id is the ref's current id, or the zero id for a new ref, for `ORIG_HEAD` and for the forced resets of
`branch -f`, `switch -C`, `checkout -B` and `worktree add -B` (git passes no old id there). A ref that changed under pyn before the
update fails without running the hook. A commit's hooks see `GIT_AUTHOR_*` as git exports them. Differences, none of them compared
by the tests beyond the set of refs: switching `HEAD` to another branch (a symbolic ref update) runs nothing, as in git 2.43 (newer git
may report it); a deletion reports the old id and the zero id, where git 2.43 reports the zero id twice and adds `aborted` and repeated
`prepared`/`committed` runs for its `packed-refs` pass; a `clone` or `worktree add` reports its ref
creations only when a hook is installed by `core.hooksPath` (never by a template, which pyn does not copy), one transaction per ref and not in git's grouping; `rebase`, `cherry-pick`,
`revert`, `stash` and `am` do not report their pseudo refs (`CHERRY_PICK_HEAD`, `REBASE_HEAD`, `MERGE_HEAD`, `AUTO_MERGE`), `rebase`'s
`HEAD` detach and the `reset --hard` a `stash` makes; `git update-ref` and `symbolic-ref` have no pyn command.

Replaying commands run the hooks git runs for them. `cherry-pick` and `revert` (and the picks of `rebase`) make each commit
with `prepare-commit-msg` (`.git/COMMIT_EDITMSG` and `message`; `GIT_INDEX_FILE=.git/index`, `GIT_EDITOR=:`, no `GIT_AUTHOR_*`)
and then `post-commit`; no `pre-commit` or `commit-msg` runs, and `-n` runs nothing. A refusal by `prepare-commit-msg`
leaves the pick stopped (`CHERRY_PICK_HEAD`, `MERGE_MSG`, and the `sequencer` directory for several commits; a `revert` leaves no
`REVERT_HEAD`) and ends with `128`. `--continue` commits the resolved index as `git commit` does: `pre-commit`,
`prepare-commit-msg` (source `merge`), `commit-msg`, `post-commit`, with `GIT_AUTHOR_*` and a refusal ending with `1`. In a
rebase a refused pick stops it for `--continue` (exit `1`); `--continue` after a conflict opens the editor after
`prepare-commit-msg` (source `message`) and runs `post-commit`. A `squash` or `fixup` replaces the commit `HEAD` is on: the
message hook, `post-commit` and `post-rewrite amend` run per step, the last of a chain with the editor opened after
`prepare-commit-msg`. Oracle tests run one recording script under git and under pyn and compare arguments, order, standard
input, environment, exit status and repository state; a rebase's `post-checkout` hook and the messages the editor shows are
not compared.

Not built, and warned about when they exist: the commit hooks (`pre-commit`, `prepare-commit-msg` with source `commit HEAD`,
`commit-msg`, `post-commit`, `post-rewrite amend`) for a `reword`, for the merge commits of `--rebase-merges`, and for the
commit a rebase makes when `--continue` finishes an `edit` or a `squash` chain; `post-checkout` during a rebase;
`reference-transaction` for the pseudo refs and the rebase and stash moves listed above. `post-update`, `pre-receive`,
`update` and `push-to-checkout` are server side and never run by a client.
