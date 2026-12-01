---
title: "Two ways to share files"
description: "Merging everyone's changes or taking turns on a file, and what goes wrong with each on a mixed team."
audience: user
---

# Two ways to share files

Part of [Start here](README.md). A few minutes, no commands.

When several people work on one project, sooner or later two of them want to change the same file. Version control
systems answer that in one of two ways.

![Two ways to share files. Merging: Ana edits chapter 1 and Ben edits chapter 2 of the same story at once, and the result is one story with both changes; this works for text such as code, scripts and notes. Taking turns: Ana holds the lock on a file and edits it while Ben waits but can still look at it; when Ana hands the lock back, Ben takes it; this works for art, audio, levels and models.](../images/start-here-two-ways.svg)

## Merging everyone's changes

Everyone edits whatever they like, at the same time. When the work comes together, the system **merges** it: it compares
the versions line by line and combines them, so Ana's change to chapter 1 and Ben's change to chapter 2 both end up in the
file. If both changed the very same line, the system cannot choose and asks a person to; that is called a **conflict**.

This is how **git** works, the version control most programmers use. It is excellent for text: source code, scripts,
notes, configuration.

## Taking turns on a file

Before editing a file, a person takes its **lock**: a note on the server saying "I am working on this". Nobody else can
save a change to that file until the lock is handed back. Others can still open and look at the latest saved version.

This is how **Perforce** works, common in game studios. It suits files that cannot be merged: an image, a 3D model, a
sound, a game level saved by an editor. Two people's changes to a picture cannot be combined line by line, so without a
lock one of them loses their work.

## What goes wrong on a mixed team

Most creative teams have both kinds of file in one project: code and scripts next to art, audio, levels and documents.

- **With merging only**, two artists can edit the same texture in the same afternoon. Nothing stops them, and the second
  to save finds out too late that one day's work has to be thrown away or redone by hand.
- **With locking only**, programmers have to queue for files that could simply have been merged, and lose the easy
  branching and parallel work they are used to.

Teams often end up running two systems side by side, or bolting extra tools onto one of them, and have to remember which
rules apply to which file.

Next: [What PYN does](what-pyn-does.md).
