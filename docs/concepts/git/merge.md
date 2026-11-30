---
title: "Merging on a git home"
description: "merge on a git home: strategies, octopus merges, renames, options and the message editor."
audience: user
---

# Merging on a git home

Part of [Git compatibility](../git-compatibility.md). `merge` on a git home: strategies, octopus merges, renames, options and the message editor.

## Merging

`merge <branch|tag|commit>` follows git's `ort` results for what pyn handles, with these steps:

1. It refuses unmerged entries (`error: Merging is not possible because you have unmerged files.`, git's hints and `fatal: Exiting because of an unresolved conflict.`, `128`), a merge or cherry-pick not yet concluded (`fatal: You have not concluded your merge (MERGE_HEAD exists).`, `128`), a rebase or revert already in progress, and an unknown name (`1`). `ORIG_HEAD`
   is written, as git does, once the target is known.
2. If the target is an ancestor of `HEAD` it prints `Already up to date.`. If `HEAD` is an ancestor it fast-forwards, moving the
   index and work tree with the rules above and logging `merge <name>: Fast-forward`; `--no-ff` makes a merge commit instead and
   `--ff-only` refuses when it cannot (`Not possible to fast-forward, aborting.`, `128`).
3. Otherwise there must be a merge base. No base is `refusing to merge unrelated histories`. Several (a criss-cross) are
   merged into one virtual base as `ort` does: the oldest first by committer time, each merged with the next against their
   own merge bases, the result never committed. A conflict inside it stays as markers (labelled `Temporary merge branch 1`
   and `2`, two characters wider per level), the base of a conflict in the final merge is shown as `merged common
   ancestors`, and `-X ours` and `-X theirs` apply to the final merge only. Refused with nothing changed: `-s resolve` and
   `-s subtree` (or `-X subtree`) with several bases, a file meeting a folder while the bases are merged, bases that
   conflict among themselves when two of them share a committer time (git's order is then not known), and bases nested
   more than sixteen deep.
4. The trees are merged path by path: a side that changed alone wins, a path both changed is merged line by line with the
   three-way merge of `pyn-merge`, a file mode changed on one side is taken, and a binary or symlink changed on both is a
   conflict. Renames are followed as `ort` does (see [Renames in a merge](#renames-in-a-merge)). A path that is a file on one side and a folder on the other is resolved as `ort` does: a file
   the other side left alone or deleted gives way to the folder without a conflict; otherwise the file is moved to
   `<path>~HEAD` or `<path>~<name>` (`/` in the name becomes `_`, and `_0`, `_1`... is added while the name is taken) and
   stays unmerged at its own stage, with `CONFLICT (file/directory)` (and the modify/delete conflict when the file was
   edited where the other side replaced it with a folder). A submodule meeting a folder is refused. This holds for
   `ort`, `recursive` and `subtree`, and for `rebase`, `cherry-pick`, `revert`, `am --3way` and `stash apply`; remerge diffs
   still refuse such a path and several merge bases. Those replays have one base (the commit's parent, the patch's
   rebuilt base or the stash's base), so only a recreated merge in `rebase --rebase-merges` can have several, and it merges
   them into a virtual base as above.
5. As in git's `ort` the index must equal `HEAD`: a difference stops the merge with `error: Your local changes to the following
   files would be overwritten by merge:` and the differing paths on one line, two spaces in, then `Merge with strategy ort failed.`
   (exit `2`). Then the files the merge changes must be clean in the work tree: a modified one, an untracked file in the way, or
   a folder holding untracked files where a file arrives each get git's own message (`Your local changes ... would be overwritten
   by merge:`, `The following untracked working tree files would be overwritten by merge:`, `Updating the following directories
   would lose untracked files in them:`), then `Aborting` and `Merge with strategy ort failed.` (exit `2`). A fast-forward that is
   blocked prints `Updating <old>..<new>` first, the same messages and `Aborting`, and exits `1`. An untracked file that blocks
   a path below it is reported by its own name, and a tracked path that is also blocked hides the untracked report below it, as
   in git.
6. After a fast-forward or a merge commit it prints git's diffstat: one ` <path> | <n> +++---` line per changed file scaled
   to the terminal width (`COLUMNS`, else 80; `diff.statGraphWidth` caps the graph), ` N files changed, M insertions(+), K
   deletions(-)`, then `create mode`, `delete mode`, `mode change` and `rename <old> => <new> (NN%)` lines, with a binary file as
   `Bin <old> -> <new> bytes`. Renames are found as git finds them, by identical content and then by content at least half the
   same, whatever `diff.renames` says (git's merge forces it). `--stat` turns the diffstat on and `-n`/`--no-stat` off (the last
   one wins); `merge.stat=false` turns it off unless `--stat` is given. `--no-commit` and a conflict print none. The width is
   not read from the terminal, only from `COLUMNS` (else 80); `merge.stat=compact` prints the diffstat of `diff --stat --compact-summary` (`(new)`, `(gone)`, `(mode +x)` in each name, no
   create/delete/mode/rename lines; an explicit `--stat` gives the plain one). `pull --rebase` prints no diffstat.
7. A clean result becomes a commit with the two parents, `Merge branch '<name>'` (`tag`, `commit` and `remote-tracking branch` as
   git words them; ` into <branch>` unless the branch is `main` or `master`; an annotated tag's message follows) or `-m`, and the
   reflog line `merge <name>: Merge made by the 'ort' strategy.` (the strategy is the one `-s` names). `--no-commit` stops before
   the commit with `MERGE_HEAD`, `MERGE_MSG` and `MERGE_MODE` written.
8. A conflict leaves the file with two-sided markers (`<<<<<<< HEAD`, `=======`, `>>>>>>> <name>`), or **diff3** ones with
   `||||||| <base abbreviation>` when `merge.conflictStyle` is `diff3` or `zdiff3` (`zdiff3` and the default style also move the lines both sides share at the start and end of a conflict out of it; the default style also splits a conflict where its sides agree for more than three lines and joins conflicts at most three lines apart, as git does, while `diff3` and `zdiff3` never split a conflict in the middle),
   the unmerged index entries at stages 1, 2 and 3 (only the sides that exist), and `MERGE_HEAD`, `MERGE_MSG` (with git's
   `# Conflicts:` list), `MERGE_MODE` (`no-ff` or empty) and `AUTO_MERGE` (see below). It prints `Auto-merging <path>`, `CONFLICT (content|add/add|modify/delete):
   ...` and `Automatic merge failed; fix conflicts and then commit the result.`, and exits `1`. git sees an ordinary conflicted merge:
   `git status`, `git add`, `git commit` and `git merge --abort` work on it, and `pyn add`, `pyn commit` and `pyn merge --abort`
   work on one git started.

`merge --abort` is `reset --merge`: it puts back the index and the files the merge changed (and any path you staged since) and
keeps unrelated local changes, but stops (`not uptodate`) if a path you staged has been edited again. `merge --continue` is
`commit`. `merge --preview` needs a pyn server.

`merge --squash` merges as usual but records nothing: no commit, no `MERGE_HEAD`, no `HEAD` or reflog change. The index and work tree take the result, `ORIG_HEAD` is written, and `SQUASH_MSG` holds `Squashed commit of the following:` and each commit brought in, as `log` prints it. It prints `Squash commit -- not updating HEAD` (and `Fast-forward` when the branch could fast-forward, `Already up to date. (nothing to squash)` when there is nothing to bring). A conflict stops with `SQUASH_MSG` and a `MERGE_MSG` listing the conflicts, and is exit `1`; `--no-ff` with `--squash` is `fatal` (`128`); `-m` is ignored. `pyn commit` then starts from `SQUASH_MSG` (and `MERGE_MSG`) when there is no `-m`, and removes both; `reset --hard` removes them too. Squashing into an unborn branch is `fatal`.

`AUTO_MERGE` is written, as git does, when a merge stops with conflicts or at `--no-commit`: a pseudo-ref (a file in the git
directory holding a tree id) for the tree of the merge as it stands in the work tree, every path included, with a conflicted
text path holding its conflict markers, a binary or kept side its version, and a modify/delete conflict the surviving version.
It is removed when the merge is concluded, aborted, or reset away. Git 2.55 writes it for `ort`, `recursive` and `subtree`; git
before 2.50 only for `ort`, and pyn follows 2.55. `resolve` and `ours` never write it.

### Strategies and options

`-s <strategy>` (`--strategy`) and `-X <option>` (`--strategy-option`, repeatable) are read by `merge` and `pull`. With several
`-s` (or several names in `pull.twohead`) git tries each in turn, printing `Trying merge strategy <name>...` and, between tries,
`Rewinding the tree to pristine...`. The first that merges cleanly is used. If all conflict, the one that left the fewest
unmerged entries wins (a tie goes to the one tried later) and, unless it was the last tried, is run again
(`Using the <name> strategy to prepare resolving by hand.`). A try that is refused outright (a failed `ours`, `octopus` or
`resolve`, local changes in the way) does not count; when every try is refused it is `No merge strategy handled the merge.` (`2`).
pyn rehearses each try in memory against the untouched work tree and index, so nothing needs rewinding, and writes only the
chosen one. The count adds the stages of every conflicted path to the number of conflicted paths, as git's `diff-files` plus
unmerged-entry count does; only its order matters. `-X` goes to every tree strategy, and git's in-index merge is tried only when
no strategy is a tree merge, and then reported once (`Trying really trivial in-index merge...`), not for each try.

| Strategy | What pyn does |
| --- | --- |
| `ort` (the default), `recursive` | The tree merge above; `recursive` is an alias, named as given in the messages. |
| `ours` | A merge commit with the two parents and `HEAD`'s tree, whatever the other side holds: it needs no merge base, never fast-forwards (not even with `--ff-only`), ignores `-X`, and touches neither the work tree nor the index, which must equal `HEAD` (`Merge with strategy ours failed.`, `2`). `--no-commit` stops with the merge state written. |
| `subtree` | The tree merge with the other side (and the base) shifted to line up with `HEAD`'s tree, found the way git finds it by comparing trees two folders deep. It never fast-forwards. |
| `resolve` | Without `--no-commit`, first git's plain in-index merge: it prints `Trying really trivial in-index merge...`, and when every path is taken whole from one side (no deletion, no content merge) makes the commit with `In-index merge` and prints `Wonderful.`, otherwise prints `Nope.`. Then the tree merge, named `resolve`; a conflict leaves the same state, with conflict markers labelled as `ort` labels them. `-X` is an error (`Merge with strategy resolve failed.`, `2`), as in git. The index must equal `HEAD` first (`2`). |
| `octopus` | With one head git's octopus only ever takes the in-index merge or a fast-forward: any other merge is `Merge with strategy octopus failed.` (`2`). Several heads are merged one after another, see [Octopus merges](#octopus-merges). |

An unknown `-s` name ends the command before anything changes, as git does. Options are read when a real merge needs them, so
an option git does not define (`fatal: unknown strategy option: -X<name>`, `128`, after `ORIG_HEAD` is written) does not stop a
fast-forward or an up-to-date merge. The options of the tree strategies (`ort`, `recursive`, `subtree`):

| Option | Meaning |
| --- | --- |
| `ours`, `theirs` | A conflicting hunk of a file both sides changed takes that side's lines; the rest of the file still merges. A binary file, a link and an add/add take that side whole. Modify/delete and mode conflicts still conflict. The last of the two wins. |
| `ignore-space-change`, `ignore-all-space`, `ignore-space-at-eol`, `ignore-cr-at-eol` | Lines that differ only in that whitespace count as equal when finding changes. A side whose only changes are such differences changed nothing, so the other side's file is the result, as in git. |
| `subtree[=<path>]` | Shifts as `-s subtree` does; with a path, only that folder is tried, in either direction. |
| `diff-algorithm=myers\|default\|minimal`, `no-renormalize` | Accepted; the merge finds changes with Myers. |
| `no-renames`, `find-renames[=<n>]`, `rename-threshold=<n>` | Turn rename detection off or on, and set its similarity threshold (`50%` by default, written as for `diff -M`); see [Renames in a merge](#renames-in-a-merge). |
| `renormalize` | Before each three-way content merge, the base and both sides are converted to the work tree form and back through the path's line endings, `ident` and filter, so changes that differ only in conversion merge cleanly, and a side that differs from the base only by conversion counts as unchanged (a deletion on the other side wins, as in `ort`); the result is in repository form. Also for `cherry-pick`, `revert`, `rebase` and `pull`, which take `-X`. `.gitattributes` comes from the merged result, as in `ort`, not the work tree: a rule one branch adds applies to both (a conflicted `.gitattributes` stands for its base version, or our side when both added it). A path with `working-tree-encoding` is refused with nothing changed (`128`). Covered by `crates/pyn-cli/tests/git_renormalize.rs`. |
| `patience`, `histogram`, `diff-algorithm=patience\|histogram` | The three-way merge (and a replay's) finds each side's changes with the port of xdiff's patience or histogram diff, falling back to Myers where it has no anchor. pyn applies the algorithm under every strategy; some git versions honor it only under `-s recursive` and give `ort` and a replay the same file whatever it is. The algorithm does not reach the refinement of a conflict: git splits a conflict where its two sides agree with xdiff's default diff whatever the algorithm (checked on random conflicts, none changed), and so does pyn; where the two sides repeat the same lines over and over the split can still differ from git's. |

`pull.twohead` names the strategy when no `-s` is given (git reads it for `merge` too); several names in it are tried like several `-s`.
`pull.octopus` does the same when several heads remain to merge.
Not built: `-X` for `resolve` and `merge.<name>.mergeoptions`.

### Octopus merges

`pyn merge <head> <head>...` (and a `pull` of several refs) merges several heads into `HEAD` with one commit that has all of them
as parents, on a git home. Heads that are ancestors of `HEAD`, repeats of one commit and heads that are ancestors of another head
are left out first, as git does: none left is `Already up to date.`, one left is an ordinary merge (with `pull.twohead`), and
the merge message, the `--log` shortlog and the reflog name only the heads that remain. With several left the default strategy
is `octopus` (`pull.octopus` names others, tried like several `-s`).

`octopus` merges the heads in the order given: a first head that contains `HEAD` is a fast-forward (`Fast-forwarding to: <name>`),
each other one a three-way merge of its merge base with the result so far (`Trying simple merge with <name>`, and for a file both
changed `Simple merge did not work, trying automatic merge.`), with no rename detection and no `-X`, as in git. A conflict in a
head that another follows ends the merge (`Automated merge did not work.`, `Should not be doing an octopus.`, then `Merge with
strategy octopus failed.`, `2`) with nothing changed but `ORIG_HEAD`; one in the last head leaves the usual merge state
(unmerged entries, `MERGE_HEAD` naming every head, `MERGE_MSG`) for `pyn commit` or `--abort`, and no `AUTO_MERGE`. The index
must equal `HEAD` first, as for `resolve`. A head with more than one merge base is `Merge with strategy octopus failed.`.
`HEAD` is not a parent when a head already contains it, unless `--no-ff` (or `-s ours`) is given. `--no-commit`, `--squash`
(whose `SQUASH_MSG` lists every head's commits), `--log` (one block per head), `-m` and `--ff` work as for one head;
`--ff-only` is `Not possible to fast-forward, aborting.` (`128`). `ours` takes several heads (one parent each); `ort`,
`recursive`, `resolve` and `subtree` refuse them with `Not handling anything other than two heads merge.` (`2`). An unborn
branch cannot take several heads (`Can merge only exactly one commit into empty head`, `128`). The merge title is `Merge
branches 'a' and 'b'` (`Merge branches 'a', 'b' and 'c'`), grouping kinds as a pull's title does; two names of one commit leave one head, titled with the first name, as git does. The divergent-branches refusal of a pull of several refs (no `pull.rebase`, `pull.ff` or flag) is the one of a single ref. Difference: the conflict
markers of the last head are labelled with names like git's temporary files (`.merge_file_` and six characters), which pyn
derives from object ids where git's are random. Two heads that add one path differently leave stages 2 and 3 (no base) and the
side already merged in the work tree with no markers. A file one side added where the other added a folder stays, and the
folder's paths are left unmerged (stage 3 when the last head has the folder, stage 2 when the result so far has it) and out of
the work tree; an earlier head with such a clash ends the merge like any other conflict. Other file and folder clashes still end
with `pyn cannot merge that yet`. `git commit` and `pyn commit` leave a parent out when another parent contains it (a merge
that began as a fast-forward to the first head), unless `MERGE_MODE` says `no-ff`. A rebase recreates an octopus merge
(`--rebase-merges`, or a `merge` line of several labels), see [Rebase](rebase.md#rebase).
### Renames in a merge

`merge` (with `ort`, `recursive` and `subtree`) finds the files each side moved since the merge base with the same detection
as `pyn diff -M` (identical content, then at least the threshold similar; no copies), and resolves them as `ort` does:

- An edit on one side follows a rename on the other: the result is at the new path, merged line by line against the old
  path's base, with `Auto-merging` for the new path and conflict markers labelled `HEAD:<path>` and `<name>:<path>`
  (and `<abbreviation>:<path>` for the base) when the two paths differ. A mode change follows too.
- A rename against a delete is `CONFLICT (rename/delete)` at the new path with the base and the renaming side's version
  unmerged (and `CONFLICT (modify/delete)` too when the renamed file was edited).
- A file renamed to two places is `CONFLICT (rename/rename)`: the old path unmerged at its base, each new path at its own
  side's stage, both holding the merged content. Renamed to the same place by both sides it merges there.
- Two different files renamed to one path are an add/add conflict, and a path added where the other side renamed to (with
  the old path untouched) is too, as without renames.
- A file added to a folder the other side renamed (every file of the folder gone, most of them to one new folder) moves
  with the folder. `merge.directoryRenames` is `conflict` (default: `CONFLICT (file location)`, the moved file unmerged
  at the side that added it), `true` (`Path updated`, no conflict) or `false` (the file stays).

`-X no-renames`, `-X find-renames[=<n>]`, `-X rename-threshold=<n>`, `merge.renames` (default `diff.renames`, default on),
`merge.renameLimit` (default `diff.renameLimit`, then 7000) and `merge.directoryRenames` apply, and a criss-cross merge
follows renames inside its virtual base. Older git releases' `ort` ignore `-X no-renames` and `merge.renames=false` (`recursive`
honors them); pyn always honors them.

Refused with nothing changed, where git has a result pyn does not reproduce: a rename onto a path the other side added
while it also edited or deleted the source, two renames to one path with either source edited on the other side, a file
renamed to two places whose edits conflict, a renamed link, submodule or other non-plain file edited on the other side, a
renamed file edited with only its mode changed against a delete, a folder renamed to several places with a file added to
it, a rename into a folder the other side renamed, an added file whose moved path is taken, a path that is not UTF-8 among the
added or removed, and, inside a virtual base, any rename conflict or folder rename conflict.
The replays follow renames the same way: `rebase` (and the merges it recreates), `cherry-pick`, `revert`, `am --3way` and
`stash apply`, `pop` and `branch` (also `--index`). Their base is the commit's parent (for `revert` the commit), the base
rebuilt from the patch's `index` lines, or the stash's base, and `-X no-renames`, `find-renames[=<n>]` and
`rename-threshold=<n>` apply to `rebase`, `cherry-pick` and `revert`; `am` and `stash` read `merge.renames`,
`merge.renameLimit` and `merge.directoryRenames`. The refusals above hold for them too. Remerge diffs follow no renames (so a merge
git resolves through a rename shows a conflict there).


### Strategies in a replay

`rebase`, `cherry-pick` and `revert` take `-X <option>` (`--strategy-option`, repeatable) and `--strategy=<name>` (`rebase` also `-s`;
`-s` of `cherry-pick` and `revert` is `--signoff`, as in git). `pull --rebase` hands its `-s` and `-X` to the rebase, and the last
`-s` wins as in git. Each commit is merged with the tree merge, so `ort`, `recursive` and the options in the table above apply with
the same sides as in git: `ours` is the side being built on (`HEAD`), `theirs` the commit being replayed (for `revert`, the
commit's parent). A pick that becomes empty under `-X ours` is dropped by `rebase` and stops `cherry-pick` as an empty pick does.
The strategy is kept in `rebase-merge/strategy` and `strategy_opts` (a rebase) and `sequencer/opts` (a sequence of picks), so
`--continue` and `--skip` go on with it, and git can continue a stop of pyn's and the reverse.

Refused with a usage error (`129`) before anything changes: strategies other than `ort` and `recursive` (`ours`, `resolve`,
`octopus`, `subtree`; git runs them as separate programs for each pick), `-X subtree`, and `-X` options git does not define. Renames are followed (see [Renames in a merge](#renames-in-a-merge)). A strategy git does not define is `Could not find merge strategy` (`1`), and an
option it does not define `fatal: unknown strategy option` (`128`), both before the first commit, where git notices only when a
merge needs them. A workspace on a pyn server refuses them. git reads no strategy setting for a replay (`rebase.*` has none, and
`pull.twohead` is for merges), so none is read.

Covered against the real git by `crates/pyn-cli/tests/git_replay_strategies.rs` and `git_pull.rs`.

### Merge options

These shape the message and the surroundings of a git home merge; `pull` passes none of them on.

| Option | What pyn does |
| --- | --- |
| `--signoff`, `--no-signoff` | Appends `Signed-off-by: <committer>` to the merge commit's message before the hooks and the editor see it, as `commit -s` does (not twice). Not added to `MERGE_MSG` of a stopped merge or to `SQUASH_MSG`. |
| `--log[=<n>]`, `--no-log`, `merge.log` | Adds git's shortlog to the generated or given message after a blank line: `* <branch>:` and one indented subject per non-merge commit brought in, newest first. More than `<n>` commits (20 by default, `merge.log=true` is 20, a number is that many) print `* <branch>: (N commits)`, `<n>` subjects and `  ...`. A tag is `tag '<name>'`, a bare commit `commit '<name>'`. In a pull the heading is the branch as fetched (`'<branch>' of <url>`, plain `<branch>` for `.`), `tag '<name>' of <url>` for a tag and the bare `<url>` for `HEAD`. `--log=0` and `--no-log` add none, a negative `--log=` value falls back to `merge.log`, a non-number is a usage error (`129`), and a bad `merge.log` is `fatal` (`128`) before anything changes. `SQUASH_MSG` has none. |
| `-F <file>`, `--file=<file>` | The message is the file, taken as `-m` is (it counts as given: no editor by default). `-` is a file named `-` (`merge` never reads standard input, as in git). An unreadable file is a usage error (`129`). `-F` and `-m` may be mixed and repeated and are joined in command-line order as git joins them: a `-m` after earlier text follows a blank line, a `-F` file follows a newline and is taken as it is. |
| `--cleanup=<mode>` | `strip` drops `#` lines and tidies blank lines and trailing blanks, `whitespace` tidies only (the default without the editor, so `#` lines of `-m` and `-F` stay), `verbatim` keeps every byte, `scissors` with the editor puts a scissors line after the message and drops everything from it on (otherwise it is `whitespace`, as in git, so a scissors line in `-m` stays), `default` is `strip` with the editor and `whitespace` without. Another name is `fatal` (`128`). With the editor, only `strip` appends the comment block. |
| `--into-name <name>`, `merge.suppressDest` | The title says `into <name>` instead of the real branch. ` into <dest>` is left out when the destination (the name given, else the branch, else `HEAD`) matches a `merge.suppressDest` glob (several allowed); with none set it is left out for `main` and `master`, and a setting replaces that default. |
| `--allow-unrelated-histories`, `--no-allow-unrelated-histories` | Merges histories with no common commit against an empty tree: files only one side has are added, a file both have is an add/add conflict whose diff3 base is `empty tree`. Without the option it is `fatal: refusing to merge unrelated histories` (`128`, `ORIG_HEAD` written). With `resolve`, `octopus` or `subtree` it is refused with nothing changed. |
| `--autostash`, `--no-autostash`, `merge.autoStash` | Stashes the staged and unstaged changes of tracked files (not untracked ones) when the merge is not `Already up to date`, prints `Created autostash: <id>`, and applies them after the merge commit or fast-forward (`Applied autostash.`). When the merge stops (conflicts, `--no-commit`, `--squash`, a hook veto) the stash id is kept in `MERGE_AUTOSTASH` with a hint, and applied by `commit` (so `merge --continue`) or `merge --abort`; `merge --quit` stores it as the newest stash entry instead. A merge that fails to start puts the changes back. If they do not apply cleanly they stay in the stash as `Applying autostash resulted in conflicts.` |
| `--verify-signatures`, `--no-verify-signatures`, `merge.verifySignatures` | The tip of the merged side must carry a signature the configured program (gpg, gpgsm or `ssh-keygen -Y`) accepts, as `verify-commit` judges it; otherwise `fatal: Commit <id> does not have a GPG signature.` or a bad-signature line (`128`) before anything changes. Only the tip is checked, as in git. |
| `--quit` | Forgets a merge in progress without touching the index or work tree: `MERGE_HEAD`, `MERGE_MSG`, `MERGE_MODE` and `AUTO_MERGE` go, `SQUASH_MSG` stays. Nothing in progress is success. With a branch, `--abort` or `--continue` it is a usage error (`129`). |
| `--ff`, `--commit`, `merge.ff` | `--ff` and `--commit` undo `--no-ff` and `--no-commit`. `merge.ff=false` is `--no-ff` and `merge.ff=only` is `--ff-only` unless the command line or `--squash` says otherwise. |
| `-q`, `-v`, `--progress`, `--no-progress` | `-q` silences the informational lines (`Updating`, `Fast-forward`, the diffstat); the others are accepted and change nothing. |

`--no-strategy-option` and `--no-into-name` reset what came before, as in git. `--no-message` forgets the `-m` and `-F` text given before it; if there was any, the message is then empty and the merge stops with `Empty commit message.` (`1`) and `MERGE_HEAD` set, and with none it is the default message. `--no-cleanup` goes back to the default cleanup. `--no-strategy` is accepted and changes nothing, because git keeps the strategies named before it. The title of an ancestor spelled `<branch>^`, `<branch>^^`, `<branch>~<n>` is `branch '<branch>' (early part)` (and `branch '<branch>'` when it names the tip), and the `--log` heading follows it. A spec may end in `^{commit}` or `^{}` (`side^{commit}`, `v1^{}`, `side~1^{commit}`); the title is then `commit '<spec>'`. Other peel forms (`^{tree}`, `^{tag}`, `^{/text}`) are refused.

`--rerere-autoupdate` and `--no-rerere-autoupdate` are accepted and change nothing: pyn has no rerere, so there is no resolution to stage. `--overwrite-ignore` (the default) lets a fast-forward overwrite an ignored untracked file in its way, `--no-overwrite-ignore` stops the fast-forward instead (`error: The following untracked working tree files would be overwritten by merge`, `1`); a merge that makes a commit overwrites ignored files either way, as git does. An empty message after cleanup (`-m ''`) is refused as `Empty commit message.`. `merge.verbosity` is read only to refuse a value that is not an integer (`fatal`, `128`, once a tree merge starts, after `ORIG_HEAD` is written); ort prints the same at every level, so no level changes the output. `merge.<name>.driver` is not read. In a conflicted merge, a message given with `-m` or `-F` goes into `MERGE_MSG` as given (not cleaned until the commit) followed by one newline, as git writes it, unless `--log` or `--edit` is in play.

`branch.<name>.mergeOptions` of the current branch is split like a shell line (quotes group words, a backslash escapes inside them) and put before the command line's options of `merge`, so the command line wins; an unclosed quote is `fatal` (`128`) and an unknown option a usage error (`129`). With `--abort`, `--continue` or `--quit` it is not applied but is still read, so an unclosed quote is `fatal` (`128`) and an unknown option a usage error (`129`) there too. `pull` applies it to its merge too, see [Pull on a git home](pull-clone-push.md#pull-on-a-git-home).

Covered against the real git by `crates/pyn-cli/tests/git_merge_flags.rs`: exit status class, `HEAD` (so the message, parents and tree), index, status, the merge state files, stashes and the work tree, never output text.

## Merge message editor

A merge commit's message opens in the editor when `-e`/`--edit` is given, or by default when stdin and stdout are terminals and
neither `-m` nor `--no-edit` is given. `GIT_MERGE_AUTOEDIT` (a boolean; anything else is `fatal: Bad value ...`, `128`) replaces
the terminal test, and an explicit `-m` turns the default off; the last of `--edit` and `--no-edit` wins. `pyn pull` passes both
flags to its merge, whose generated message does not count as `-m`. The editor is chosen as `commit` does ([lookup order](../workspace.md#the-editor)) and sees `.git/MERGE_MSG` holding the message followed by git's `#` comment
block; `#` lines are dropped afterwards. The order is `pre-merge-commit`, `prepare-commit-msg` (source `merge`), the editor,
`commit-msg`; the hooks keep `GIT_EDITOR` when the editor runs and see `GIT_EDITOR=:` when it does not. An empty message
(`error: Empty commit message.`) or an editor that fails exits `1` with `Not committing merge; use 'pyn commit' to complete the merge.`,
leaving `MERGE_HEAD`, `MERGE_MODE` and `AUTO_MERGE` as for a hook veto and `MERGE_MSG` as generated. No editor opens for a
fast-forward, `--no-commit` or a conflicted merge. Covered against real git 2.43 and 2.56 by `crates/pyn-cli/tests/git_hooks.rs`
and `git_pull.rs`.

Still without `--edit`: `revert` and `cherry-pick` (`--no-edit` is accepted, `-e` is a usage error), `commit -e`/`--amend` with the
editor, and `tag -e`.
