---
title: "A day with PYN"
description: "A picture tour: lock a file, edit it, hand it back, propose a change, and see who is working on what."
audience: user
---

# A day with PYN

Part of [Start here](README.md). A picture tour of an ordinary day, no commands.

## Taking a file

Ana, an artist, needs to repaint the castle model. She takes its lock, from the command line, her editor or the tools
her team uses. The file is hers until she hands it back.

![Taking turns on one file, in four steps: 1, lock: the file is yours; 2, edit it in your own tools; 3, save to the server; 4, the next person can lock it. Saving hands the lock back, and a forgotten lock runs out by itself after a few hours.](../images/start-here-day.svg)

Ben, another artist, wants the same file. He is told at once that Ana has it and until when, instead of finding out after
an afternoon's work. He can still open the latest saved version to look at it, and works on something else meanwhile.

![A locked exclusive file in the web app: the file header shows the Exclusive badge, the holder qa-erin with the time left on the lease, and the rule that made it exclusive, matches rule "locked/".](../images/locked-file.png)

*How a locked file looks in the web app: who holds it, how long the lock has left, and the rule that makes it exclusive.*

## Handing it back

When Ana is done, she saves her work to the server. That hands the lock back automatically, and Ben can take it,
starting from her new version rather than an old one. If she changes her mind, she can hand the lock back without saving
anything.

## Seeing who holds what

Anyone can see every lock in a repository: which file, who has it, and when the lock runs out. A producer can tell at a
glance what is being worked on, and nobody has to ask around before opening a file.

![The Locks tab of a repository: one lock on locked/castle.blend, held by qa-erin, mode Exclusive, taken 3 hours ago, with the time left on its lease, and filters for all, mine, expiring soon and stale locks.](../images/locks.png)

*Every live lock in a repository, with its holder and how long it has left.*

## Proposing a change

Meanwhile, a programmer has built a new feature on a branch, a separate line of work. Before it joins the main project,
she opens a **pull request**: a page that shows what changed, where teammates can comment and approve, and from which the
change is merged in. If two people changed something that cannot be combined, the pull request says so before anything is
merged.

![A pull request that cannot merge: "This branch has conflicts", listing art/castle_wall.png as a binary conflict and levels/castle.tscn as a content conflict, with the Merge button disabled.](../images/pull-request-conflict.png)

*A pull request that cannot merge, because two people changed the same image and scene on different branches. Making those
folders exclusive would have stopped the second change at the lock instead.*

## Where to go next

- Try it: the [quickstart](../quickstart.md) sets up a server and two people with a locked file in about ten minutes.
- Read the model properly: [shared and exclusive paths](../concepts/shared-and-exclusive.md), then the
  [concepts](../concepts/README.md).
- See how locks work in detail: [take, renew and release a lock](../guides/locks.md), and
  [pull requests](../concepts/pull-requests.md).
- For a game project: [using PYN for a game project](../engines.md).
