# 0141 — Versioned recovery bundle, retention pruning, and offline restore drill

Status: accepted — operator ruled in chat 2026-12-06
Date: 2026-12-05
Built: built
Supersedes in part: 0100
Amended by: 0145

## Context

Decision [0100](0100-a-journals-backup-is-one-consistent-snapshot-with-a-versioned-inventory.md)
built slice 1 of #431: `brokkr journal backup` and `brokkr journal restore` for
the SQLite WAL journal alone (`brokkr.journal-backup.v2`), explicitly deferring
pinned run manifests, retained referenced artifacts, referenced Git objects and
`refs/forge/*` anchors, retention with a dry-run inventory, and a repeatable
offline restore drill.

This decision proposes those remaining pieces of #431 on top of decision 0100's
consistent SQLite snapshot without altering `brokkr.journal-backup.v2`, reusing
narrow shared validators in `brokkr-store` (`backup::verify`) and
`brokkr-runtime` (`anchor::parse_message`) so CLI backup, restore, retention,
and drill share one source of truth with the library crates.

## Proposed rulings

1. **Versioned recovery bundle (`brokkr.recovery-bundle.v1`).** `brokkr journal
   backup --bundle` (implied by `--artifacts-root`, `--repo`, or
   `--max-artifact-bytes`) stages decision 0100's consistent `VACUUM INTO`
   journal snapshot (`journal.db` and `inventory.json`), extracts every run's
   pinned manifest (`manifests/<run_id>.manifest.json`), captures cited retained
   response artifacts within the declared `max_artifact_bytes` scope
   (`artifacts/sha256/<sha256>`), and packs referenced Git objects (`cited_shas`
   and `refs/forge/*` refs for runs in the snapshot) read-only into a
   self-contained Git bundle (`git/objects.bundle`) via a temporary bare staging
   repository using `objects/info/alternates`. Each `refs/forge/<run_id>` anchor
   is parsed through `brokkr-runtime`'s canonical anchor parser and pinned to
   that run's exact snapshot boundary `(seq, chain_head)` — walking first-parent
   history when a concurrent `N+1` anchor landed after the snapshot, and never
   sealing an `N+1` tip. Every file's byte length and SHA-256 digest are
   recorded in `bundle.json`, which is published LAST through a noclobber hard
   link after all payload files and directories are fsynced.

2. **Explicit exclusions, unavailable references, and fail-closed anchor errors.**
   `bundle.json` always declares `credentials`, `raw-harness-transcripts`, and
   `unrelated-working-trees` in `excluded` (plus `artifacts-outside-the-journal`
   and `git-objects-and-anchors` when omitted). Neither `.git/config`, host
   secret stores, harness transcript files, nor working-tree files are ever
   read or copied. Cited artifacts or Git objects that are absent or exceed
   `max_artifact_bytes` are recorded in `unavailable_references` with a closed
   typed reason: absent `refs/forge/<run_id>` refs are recorded as
   `missing-in-repository`, lagging anchors (`seq < N` matching the snapshot's
   recorded event prefix) are recorded as `behind-snapshot-boundary`, and valid
   anchor chains whose commits all start strictly ahead of the snapshot
   boundary (`seq > N`) are recorded as `ahead-of-snapshot-boundary`. A present source artifact
   whose bytes disagree with its digest, a contradicting anchor (same-`seq` or
   prefix hash mismatch), or an unreadable, malformed, or unknown-version anchor
   commit fails the backup closed (refused, never guessed at).

3. **Verified offline restore into new locations.** `brokkr journal restore`
   refuses symbolic links on every intermediate directory component and leaf
   file (as well as non-regular files and FIFOs via `O_NOFOLLOW | O_NONBLOCK`
   and `fstat`), verifies `bundle.json` (regular file, bounded to 16 MiB,
   closed schema), exact required `inventory.json` and `journal.db` paths,
   unique manifest and artifact entries, every relative path, every declared
   size and SHA-256, `inventory.json` agreement, full SQLite snapshot
   verification on a single private staged copy, pinned manifest equality with
   `journal.db`, cited-artifact accountability, and a privately staged
   `git/objects.bundle` checked with `git bundle verify`, exact raw-byte
   ref-list verification (refusing any unlisted or non-UTF-8 ref and importing
   via `git bundle unbundle` + `update-ref --stdin` with O(1) argv), and full
   first-parent anchor history verification (monotonic sequences, versions, and
   snapshot history hashes) before publishing anything. Optional
   `--manifests-to`, `--artifacts-to` (restored with `0o700`/`0o600` owner-only
   modes readable by `brokkr runs inspect --capability-call`), and `--repo-to`
   (bare Git repository) all refuse occupied, overlapping, SQLite-sidecar,
   case-folded, or (when the target parent directory probes
   normalization-insensitive) Unicode NFC/NFD alias destinations upfront.
   Before publishing `--to`, restore also checks `--manifests-to` run IDs and
   `--repo-to` Git ref names (including case-folded `/`-delimited file/directory
   ref prefix conflicts such as `refs/forge/KEEP` alongside
   `refs/forge/keep/run/<sha>`) and refuses with `CaseCollision` whenever the
   target directory (or nearest existing ancestor) probes case-insensitive
   (failing closed if unprobeable).
   Journal restore enforces the same `O_NOFOLLOW | O_NONBLOCK` regular-file
   rule in `brokkr_store::backup::restore`, which supersedes decision 0100
   ruling 4's `"A symlink to a regular file reads as it always has"` and
   `InventoryNotRegular`-on-symlink-to-`/dev/zero` clauses (both now fail
   closed as `SymlinkNotAllowed`, bound by
   `a_symlinked_inventory_to_a_regular_file_is_refused`, formerly
   `a_symlinked_inventory_to_a_regular_file_is_read`), re-checks SQLite
   sidecars around publication (rolling back `--to` only when its Unix
   `(dev, ino)` still matches the inode restore published if a sidecar appears
   concurrently or parent sync fails), never overwrites a live journal or
   SQLite sidecar, starts no
   agent, leaves in-flight runs subject to indeterminate recovery, and preserves
   `brokkr journal import` collision and integrity rules.

4. **Configurable retention and dry-run inventory.** `brokkr journal prune
   --dir <root>` evaluates `--keep-last`, `--max-age-days`, and
   `--max-total-bytes` newest-first across valid `brokkr.recovery-bundle.v1`
   and `brokkr.journal-backup.v1`/`v2` backup directories, validating bundles
   through restore's full verification pipeline (including full SQLite snapshot
   verification, symlink refusal on every intermediate directory component and
   leaf file, duplicate-entry checks, full first-parent anchor history checks,
   and streaming artifact digest checks without buffering raw manifest bytes)
   and journal-only backups through `brokkr_store::backup::verify` (refusing
   symlinks and non-regular files and verifying the full SQLite snapshot on a
   private `0700` temporary scratch copy removed on drop). `--dry-run` writes
   and deletes nothing inside `--dir` (using only a private `0700` temporary
   scratch copy outside `--dir` for full SQLite snapshot verification) while
   printing the exact `kept`, `remove` (with per-rule reasons), `skipped`,
   `retained_bytes`, and `reclaimable_bytes` inventory. Unmanaged files,
   directories, symlinks, and incomplete backups are always skipped rather than
   deleted.

5. **Repeatable offline restore drill and integrity-only notice.** `brokkr
   journal restore-drill --from <dir> [--work-dir <dir>]` restores a backup
   into an isolated location without touching any source directory, verifies
   every run's hash chain, fold state (completed, parked, in-flight, stopped),
   projections, pinned manifests, retained artifacts, and bundled Git anchors
   and keep-refs, and reports measured `duration_ms`, `snapshot_bytes`,
   `total_bundle_bytes`, and `recovery_point`. Both `bundle.json` and the drill
   report carry a typed `verification` block (`kind: "integrity-only"`,
   `integrity_verified: true`, `authenticated_provenance: false`) distinguishing
   internal consistency checks from cryptographically signed provenance.

## Consequences

`brokkr journal backup` and `brokkr journal restore` retain 100% compatibility
with decision 0100's journal-only backups while supporting full recovery
bundles; `brokkr journal prune` and `brokkr journal restore-drill` complete the
operator surface for #431 inside `brokkr-cli`, backed by `brokkr_store::backup::verify`
and `brokkr_runtime::anchor::parse_message`, with no changes to frozen contracts.
