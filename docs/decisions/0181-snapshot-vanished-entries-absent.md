# 0181 — Entries vanishing mid-walk count as absent in workspace snapshots

Status: proposed
Date: 2026-12-26

Built: built
Amends: 0142

## Context

This decision amends decision 0142 ruling 4. It addresses
[#1692](https://github.com/feedback-loop-ai/brokkr/issues/1692).

Under `boundary: container`, read-only seats are verified by taking a
before- and after-snapshot of the workspace tree. A workspace can hold a
Git repository whose background maintenance creates and removes
`.git/objects/maintenance.lock` while a snapshot walk is in progress.
Treating `ErrorKind::NotFound` between directory listing and
inspection/read as a fatal snapshot I/O error causes spurious
`Unreadable::End` failures even when no persistent change occurred.

## Rulings

1. **Entries vanishing mid-walk count as absent.** During
   `snapshot_workspace`, an entry that returns `ErrorKind::NotFound`
   between directory listing and metadata inspection, file open, read, or
   symlink target read is treated as absent rather than failing the
   snapshot. A directory that vanishes mid-walk leaves no ghost entries.

   - **Fail-closed boundaries preserved.** Listing the checkout root
     directory itself, type swaps (`NotRegularFile`, `ELOOP`, `ENOTDIR`,
     `EINVAL`), and all non-`NotFound` I/O errors continue to fail
     closed.
   - **Cross-snapshot disappearance remains fail-closed.** An entry
     present in the before-snapshot and absent in the after-snapshot
     (including a `maintenance.lock` removed between snapshots) still
     diffs as a changed tree (`GATE-CHANGED-TREE`).

   **Enforcement binding.** `crates/brokkr-hands/src/hands/snapshot.rs`,
   `crates/brokkr-hands/src/hands/snapshot/git.rs`,
   `crates/brokkr-hands/src/hands/snapshot/tests.rs`.

## Consequences

- Transient background lock files (such as Git `maintenance.lock`) that
  disappear during a snapshot walk no longer fail the snapshot with
  `Unreadable::End`.
- Persistent edits, deletions between before- and after-snapshots,
  symlink/type swaps, and non-`NotFound` I/O errors remain caught.
