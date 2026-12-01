---
title: "What version control is"
description: "Why teams keep every version of their files, explained with an everyday example and no commands."
audience: user
---

# What version control is

Part of [Start here](README.md). A few minutes, no commands.

## An everyday example

Think of a team making a poster. Ana writes the first draft. Ben changes the colours. Ana rewrites the text. A week later
someone asks: "the old colours were better, can we have them back?" Without help, the answer depends on who kept which
file, and on folders full of names like `poster_final_v2_REALLY_final.psd`.

**Version control** is software that keeps every saved version of every file in a project, with who saved it, when, and a
short note saying why. Nothing is lost: any earlier version can be looked at or brought back, and everyone on the team works
from the same up-to-date set of files.

![A timeline of three saved versions of a poster: version 1, the first draft saved by Ana; version 2, new colours saved by Ben; version 3, final text saved by Ana. Every save is kept, with who made it and why.](../images/start-here-history.svg)

## The words you will meet

- **Repository**: one project's files together with their whole history. A team usually has one per game, film or product.
- **Server**: the computer that keeps the shared copy of each repository. Everyone sends their work to it and gets
  everyone else's work from it. With **PYN** the server is also the referee: it decides what may be saved.
- **Workspace**: your own copy of a repository's files on your computer, the folder you open in your usual tools.
- **Commit**: one saved step in the history, holding the changed files, who made them and the note saying why. Sending your
  commits to the server is called **pushing**; fetching other people's is **pulling**.
- **Branch**: a separate line of work, so an experiment can go on without disturbing everyone else, and be combined back
  later.

## Why teams use it

- **Nothing is lost.** Every version stays in the history; a mistake can be undone.
- **Everyone has the latest.** No more emailing files or asking which copy is current.
- **You can see who changed what, and why.** Each commit carries a name, a time and a note.
- **People can work at the same time** without overwriting each other, which is where the next page begins.

Next: [Two ways to share files](two-ways.md).
