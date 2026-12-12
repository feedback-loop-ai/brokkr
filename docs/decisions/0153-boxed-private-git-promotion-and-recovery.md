# 0153 — Boxed private Git promotion and recovery

Status: accepted — operator ruled in chat 2026-12-12
Date: 2026-12-09
Built: built

## Context

Decision 0138 ruling 7 limits boxed Git writes to the seat's private common
directory and promotion to its own branch and run anchors. The host can
stage changes, switch branches, or open sibling worktrees while a seat runs.
[Decision 0138](0138-a-dispatched-entry-runs-in-a-worktree-brokkr-makes-and-the-dispatcher-removes-it-once-its-work-is-merged.md)

## Proposed rulings

1. Admission checks gitfiles at the containing checkout even when the
   workspace starts below it. An unreadable shared worktree inventory
   prevents proving branch ownership.
   `detect_linked_scope` refuses shared Git directory redirects and
   `other_checkout_on` refuses an unreadable inventory.
2. The private index starts from the admission commit's tree. Promotion
   holds Git's host index lock from the copy through installation. It
   merges the seat's tree with unrelated host-staged entries and refuses
   conflicts before moving refs. It rechecks exclusive branch ownership
   after fetching and preparing the index, immediately before the ref
   transaction. A failure during installation or temporary ref cleanup
   reports that the host ref transaction already committed.
   The bindings are `stage_isolated_worktree`, `HostIndexLock`,
   `validate_branch_owner`, and `KeptStore::SettlementAfterPromotion`.
3. A sequence remembers the changed private commit observed at the end of
   a work step. If a later gate defects after resetting the branch, the
   reclaimed store and the observed object ID provide a recovery path.
   A settlement error without a lease leaves child cleanup unproven and
   preserves the private store intact.

   The bindings are `settle_gate_defect_private_git` and
   `settle_leftover_private_git`.
4. The private store holds the worktree's own branch, the run's anchors,
   and read copies of the default branch and that branch name under every
   remote. The default branch is the one the shared `HEAD` names. A seat
   names its base with them, as `git log main..HEAD` does. Promotion never
   moves them. Sibling branches, tags and every other ref stay out of the
   store.
   The binding is `StagedRefs`.

## Consequences

The operator can distinguish a promotion refusal from a settlement failure
after host refs committed. A blocked or rolled-back
attempt can leave a private directory for the operator to recover and remove.

A seat's commits stay in its private store, under the temporary directory,
until promotion at the attempt's end. The journal does not name that store.
If the engine dies before the attempt concludes, the worktree keeps the
seat's files uncommitted. Recovering the commits means finding the store by
hand. The dsh runner's store has the same gap.
