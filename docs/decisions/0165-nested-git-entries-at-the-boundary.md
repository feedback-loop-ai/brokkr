# 0165 — Nested `.git` entries at the boundary

Status: proposed
Built: built

## Context

A submodule's `.git` entry and any nested repository's `.git` live in the
seat-writable worktree, outside the pinned `.git` directories. A boxed seat
could re-point a submodule's gitfile at a copy of its module directory with
`core.fsmonitor`, or create a nested repository and commit it as a gitlink,
so the operator's next plain `git status` in the superproject would run the
seat's program inside that submodule. The direction manifest of decision 0164
closed the class inside `.git`, but not the worktree's nested entries.

## Rulings

1. Operator ruling, 2026-12-18: a seat without a boundary is already the
   operator, so for an unboxed seat `.git` direction findings are defence in
   depth (Medium at most) and never hold. A boxed seat (namespace or
   container boundary) that can make engine Git, or the operator's next plain
   Git command, run a program the seat chose is a security hold. The ruling
   of 2026-12-15 still binds: lock down `.git` by closing the class at the
   boundary, not one file at a time.
2. In the namespace workspace box, every existing nested `.git` entry in the
   worktree is as immovable as the top-level one: a gitfile is a read-only
   self bind, a directory is a read-write self bind beneath read-only
   `config`, `info` and `hooks` (and the ordinary direction leaves), with its
   parent chain self-bound before it. The git directory a submodule gitfile
   names (`.git/modules/<name>`, slashes included) receives the same
   direction treatment. The container boundary builds no mount namespace and
   keeps its full-tree read-only span; the close-time manifest below covers
   both boundaries.
3. At arm, record a direction manifest of the pinned git and common
   directories, every nested `.git` entry in the worktree, and the index's
   gitlinks; at close, refuse with a typed reason naming the path when any
   of those was added, removed, re-pointed or changed. Only a span's arm
   records the manifest and only its close checks it, so a manifest over its
   cap never gates ordinary readers; a manifest over its cap at arm keeps its
   typed `DirectionManifestTooLarge` evidence. A new linked-worktree
   administration directory under `worktrees/` is allowed only when its
   `commondir` and `gitdir` point back into this repository.
4. The allow-list is exact: only files by their listed names, prefixes or
   `.lock` suffix, and only the explicitly named directories, are skipped;
   directories never match file patterns. It includes ordinary `FETCH_HEAD`,
   cherry-pick/revert/squash/bisect state and new back-pointing worktrees.
   Regular entries record the executable bit, symlink entries record their
   target's identity and digest as well as their link bytes, module git dirs
   under `modules/**` are found by holding `HEAD` and `config` at any depth,
   and hashing is bounded per file and in total with `O_NONBLOCK` opens.
   The implementation records the symlink target rather than refusing an
   operator's legitimate git-new-workdir or dotfile-managed config layout.

## Consequences

A boxed seat cannot stage a nested `.git` change at the boundary, and a
typed close-time refusal names the nested `.git` entry or gitlink for the
operator to delete before running Git. Unboxed seats receive the same
close-time refusal as defence in depth, rated Medium at most.
