---
name: brokkr-repo-ci
description: >-
  Follow Brokkr's own repository CI, coverage, ratchet, contract, and PR
  provenance rules when developing or landing changes in feedback-loop-ai/brokkr.
  Use when fixing CI failures, preparing commits, or opening PRs on this repo.
---

# Brokkr Repository CI & Landing Rules

Repository-specific checks and invariants for `feedback-loop-ai/brokkr`.

## 1. Hard Invariants (Never Violate)

- **Frozen contracts**: never modify frozen `contracts/seat-record.v1.schema.json` through `contracts/seat-record.v9.schema.json` (add a new version instead).
- **Zero new `crates.io` dependencies**: do not add dependencies to `Cargo.toml` / `Cargo.lock` without an explicit operator decision.
- **Decision register**: when changing a documented behavioral boundary or driver contract, add a dated addendum to the governing `docs/decisions/*.md` file and an entry in `docs/releases/unreleased.md`.
- **No dirty primary checkout**: always develop and land in a dedicated `git worktree` branched from `origin/main`.

## 2. Local Verification Before Pushing

Run with `umask 022` so permission-sensitive kept-session tests (e.g. `vibe` `0755` vs `0775`) pass cleanly:

```bash
umask 022
cargo fmt --check
cargo clippy --workspace --all-targets --locked -- -D warnings
./quality/ratchet.sh files
```

- **Duplication ratchet (`quality/ratchet.sh clones`)**: CI runs `jscpd` with `0` allowed new clones in both prod and test code. Extract small, typed helper functions/closures in tests rather than repeating setup blocks.
- **Exact 100% coverage (`exact coverage on linux/1..8` + `exact coverage report`)**: every line, branch, and function in touched production code must be covered. Add direct unit tests for overflow, malformed-input, and error branches.
- **Flaky CI shards**: if a coverage shard fails on an unrelated test or stdout line interleaving (e.g. `printed a test result: summary the guard cannot read`), inspect the exact failing test name and re-run only the failed jobs (`gh run rerun <run_id> --failed`).

## 3. PR Provenance & Merge Queue

- **`delivered by brokkr` gate**: CI requires either a valid `Brokkr-Run:` line in the PR body (for unamended Brokkr-delivered runs) or the `by-hand` label (for hand-authored or hand-amended/signed PRs).
- **GPG signing**: `main` requires verified signed commits (`SIG=G`). Confirm `git log -n 1 --format='SIG=%G? %h %s'` before pushing.
- **Merge queue**: `main` uses a GitHub merge queue — arm with `gh pr merge <pr> --auto --squash` (never pass `--delete-branch`, which GitHub rejects when merge queues are enabled).
