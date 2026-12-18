# 0166 — Follow every nested `.git` indirection at the boundary

Status: proposed
Built: built

## Context

Decision 0165 closed nested `.git` entries as plain directories or gitfiles,
but Git also follows a nested `.git` that is a symlink and a `commondir`
named by a nested git directory or linked-worktree administration directory.
A boxed seat could point a symlinked nested `.git` at an in-worktree git
directory or use an in-worktree bare repository as a nested `commondir`, then
write `core.fsmonitor` there while the operator's next plain Git command ran
it. A subdirectory box also discovered no nested entries because discovery
required `<box worktree>/.git`, and ordinary layouts — large LFS objects and
24 submodules — tripped the direction manifest's caps.

## Rulings

1. The operator's ruling of 2026-12-18 still binds: an unboxed seat is
   already the operator, so its `.git` direction findings are defence in
   depth (Medium at most); a boxed seat's reach is a security hold. The
   ruling of 2026-12-15 binds: close the class at the boundary.
2. Every nested `.git` entry (symlink, gitfile or directory) is resolved the
   way Git does — following a symlink, a gitfile target and any `commondir`
   file — and the resolved git and common directories receive the nested
   `.git` directory treatment: in the box, a read-write self bind beneath
   read-only `config`, `info` and `hooks`, with the link or gitfile itself
   bound read-only; at close, walked as administrative directories and
   recorded so re-pointing the link or gitfile is a change. A resolved
   directory outside every directory the box mounts refuses the box with the
   typed `GitArmRefusal::NestedGitOutsideWorktree` naming the path; no such
   layout is silently accepted.
3. A symlinked direction entry whose target is a directory is walked with the
   scope it would have in place, under the same per-git-dir caps, so a file
   written through a shared hooks directory is seen at close.
4. In a box over a subdirectory of a repository, nested `.git` entries are
   discovered from the pinned toplevel and every entry inside the box's
   worktree is bound. A path with any `.git` entry between it and the
   filesystem root that Git cannot resolve arms refused, never unchecked,
   including a subdirectory of the corrupt checkout.
5. The entry and total-byte caps apply per git directory (the top-level
   git/common directory, each module git directory, each linked-worktree
   administration directory and each nested repository's git directory), not
   per worktree, so 24 ordinary submodules arm and close clean. The allow-list
   also names `lfs/objects/**` and `lfs/tmp/**` (content-addressed objects and
   temporary upload state; any other file under `lfs/` stays recorded),
   `info/refs`, `gc.pid` and `gc.log` (Git's own gc output). A changed
   gitlink object id for an unchanged nested `.git` entry and git directory
   is ordinary submodule work and allowed; a new or removed gitlink at a
   nested entry still refuses.

## Consequences

The direction manifest and the namespace box both follow nested `.git`
indirections the way Git does, a symlinked shared hooks directory is covered,
subdirectory boxes bind the nested entries they can see, and ordinary LFS and
submodule layouts are not refused by the direction caps. The unboxed close
check remains defence in depth; the boxed boundary closes the reach.
