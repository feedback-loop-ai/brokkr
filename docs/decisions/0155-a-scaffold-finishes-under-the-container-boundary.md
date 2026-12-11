# 0155 — A scaffold finishes under the container boundary

Status: proposed
Date: 2026-12-10

Built: built
Amends: 0142

## Context

This decision amends decision 0142.

The [2026-12-10 container trial](../evidence/container-boundary-trial-2026-12-10.md)
for [#1570](https://github.com/feedback-loop-ai/brokkr/issues/1570) used a
root-owned checkout and an unprivileged Brokkr process. The model
harness needed Git's ownership exception, the first gate observed the
engine creating its empty secrets store, the Codex reviewer could not
start its shell, and the ship gate observed its own ledger.

## Rulings

1. **Codex under container runs without its own sandbox.** Every Codex
   seat under the container boundary runs with Codex's sandbox off and
   approvals never, including seats without boxed hands and rejoins
   that are otherwise eligible. The outer container provides confinement
   and read-only seats are held to the full-tree hash of decision 0142
   ruling 4. This is weaker confinement than under namespace. Codex
   provides no secrets-store filesystem denial here. Decision 0142
   ruling 3 continues to refuse a non-empty or uninspectable store
   without the explicit shared-store opt-in.

   **Enforcement binding.** The Codex launch builder supplies the
   outer-container policy on both exec shapes. The runtime checks the
   store before dispatch and compares the read-only span's snapshots.

2. **The tree check exempts exactly this run's ledger.** A gate can
   write its run's Markdown ledger and create the ledger directory.
   The comparison exempts the regular ledger file and the directory's
   own entry and still traverses the directory. All other paths under
   .brokkr/state, including another run's ledger, remain checked.

   **Enforcement binding.** The ledger writer and the runtime share
   the path helper, and the workspace snapshot walk exempts the file
   and its parent directory entry without skipping their siblings.

3. **Container preparation leaves an absent secrets store absent.**
   The store is created for a namespace mask. Container has no mask
   to bind, so omitting creation avoids introducing an engine write
   inside a read-only span and leaves the normal store reach check in
   place.

   **Enforcement binding.** Engine preparation creates the file only
   for the namespace box.

4. **Give Git the exact checkout for container runs.** Seat harnesses,
   exec gates and hands calls receive the scoped Git configuration
   for their worktree. Engine Git calls for run, resume and runs
   operator use the exact checkout containing the repository they
   ask, including when a bundle is below the Git root. The exception
   is scoped to the container boundary and never uses a wildcard.
   Launch refuses a checkout spelling that Git would interpret as
   subtree trust, including a directory literally named *.

   **Enforcement binding.** Site composition and hands use the same
   Git environment helper. Bundle walking, repository observations
   and reach preparation use boundary-scoped Git commands.

## Consequences

The scaffolded ship gate can write its ledger under the read-only
guard. Before running brokkr init on a checkout owned by another uid,
the operator must use Git's own safe.directory remedy for that exact
path. Init has no realm from which to derive a container exception.
