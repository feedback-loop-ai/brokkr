# 0164 — Pin Git observations

Status: proposed
Built: built

## Context

A read-only container seat operates in a workspace that can be a
subdirectory of a checkout. Repeating Git discovery after the seat runs lets
a copied repository supply the metadata for the second snapshot. In a linked
worktree the enclosing checkout's gitfile is part of that discovery path, and
the common directory it uses must agree with Git's answer.

Gate reads also combine a changed-path listing with per-path patches. Ambient
Git pathspec settings can put a different file's hunks into a carry, and
relative diff configuration can hide a change outside the operated directory.

## Rulings

1. Arm the container read-only guard with Git's canonical checkout, Git
   directory and common directory. Hash the identities and integrity
   metadata of both Git directories. Hash each `.git` marker from the
   workspace through the checkout. Include gitfile contents and modes
   and whether a directory bounds discovery, so filling an empty marker
   trips the guard. Reuse those Git directories at close and refuse
   when a checked marker changes or the on-disk `commondir` disagrees with
   Git's reported directory. Preserve the linked-worktree ref scope in
   decision 0142 ruling 4. The hands snapshot and runtime span tests enforce
   this with nested repositories, gitfile mutations and distinct common
   stores.
2. Use one host Git invocation to clear ambient discovery, object-store,
   index and pathspec overrides and pin diff and status path visibility.
   Preserve explicit settings supplied by an engine operation, such as its
   temporary index. Keep changed paths and patch paths relative to the
   checkout. Gate-read tests exercise case-distinct paths and sibling
   changes with relative diff configured.
3. Walk canonical workspace ancestors for container trust. Read each
   newline-delimited Git directory answer separately, preserving raw path
   bytes. Recognize an ownership refusal from Git's fatal diagnostic line.
   The hands trust and runtime worktree tests exercise all three boundaries.

## Consequences

The guard continues to watch the checkout that supplied the initial snapshot
even if a seat introduces a second repository. Git commands still use the
ownership rules of their boundary and operations that require every untracked
path can request the complete listing.
