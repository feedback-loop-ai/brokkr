# 0180 — Journal-owned reaping for kept DSH homes and Antigravity CLI conversations

Status: proposed
Date: 2026-12-25
Built: built

## Context

Two harnesses keep host-wide session trees under `<HOME>/.local/state/brokkr/`
outside any run's keyed scratch tree so local transcript readers and cross-visit
rejoins can open them after a turn exits:

| Harness | Host location | What is kept |
|---|---|---|
| `dsh` | `~/.local/state/brokkr/dsh-homes/engine-home-*` | The seat's staged engine-only `DSH_HOME` |
| `agy` | `~/.local/state/brokkr/agy-conversations/<uuid>/` | `transcript.jsonl` and `rejoin/` (`conversation.db`, `brain/`, `.rejoin.lock`) |

Newer kept-session drivers (`pi`, `opencode`, `qoder`, `vibe`) place their kept
roots inside the engine's keyed run-local scratch tree under decision 0161 and
are already covered by `brokkr queue sweep`. `dsh-homes` and
`agy-conversations` sit outside `seat_trees` and serve every journal on the
host, so `brokkr queue sweep` reaches neither. Kept transcripts also retain
unmasked provider output on disk (masked only on read), so keeping them
indefinitely past a run's lifetime creates unnecessary disk growth and secret
exposure (issue #1323).

## Rulings

1. **The journal owns the lifetime.** Every entry under
   `~/.local/state/brokkr/dsh-homes/engine-home-*` and
   `~/.local/state/brokkr/agy-conversations/<uuid>` is classified across all
   known journals (every distinct hearth from `--realms` / workspace
   `realms.json` / default journal, or every explicitly named `--db`).
   - An entry referenced by any non-terminal run (`running` or
     `awaiting_operator`) through any checkpoint `transcript`, `root_session`,
     nested result `transcript`, or terminal result `transcript` is held.
   - An entry referenced only by terminal runs (`completed` or `stopped`)
     across all known journals — and, for `agy-conversations`, whose
     `.rejoin.lock` is not held by another turn — is eligible for removal.
   - Any missing explicitly-named `--db`, unreadable journal, unloadable run,
     unfoldable run, or symlinked/non-directory kept root fails closed before
     removing anything.
   **Enforcement binding:** `brokkr_runtime::reap_sessions::tests::live_terminal_and_cross_journal_ownership`.

2. **A dedicated verb with dry run.** `brokkr system reap-sessions` is the
   operator verb that inspects and reaps both kept roots:
   - `--dry-run` classifies every entry and counts bytes without writing or
     removing anything.
   - `--json` emits the structured report (`dry_run`, `journals_scanned`,
     `removed`, `kept`, `failed`).
   - Removal uses the shared no-follow, same-filesystem descriptor walk
     (`brokkr_hands::tree::remove_tree`), holding `.rejoin.lock` across removal
     for `agy-conversations`.
   **Enforcement binding:** `brokkr_cli::verbs::reap_sessions::tests::dry_run_and_reap_report_json_and_text`.

3. **Unreferenced entries (orphans) require an explicit opt-in.** Because both
   roots serve every journal on the host, an entry that no known journal names
   (for example from a crashed turn or a deleted journal) is classified as an
   orphan, listed, and kept by default. Passing `--orphans` removes eligible
   orphans (still respecting `.rejoin.lock`). Entries that are not real
   directories matching `engine-home-*` or a lowercase UUID are never removed,
   even with `--orphans`.
   **Enforcement binding:** `brokkr_runtime::reap_sessions::tests::orphans_require_explicit_flag_and_unexpected_entries_stay`.

4. **The run view reports a typed `reaped` notice, not `unavailable`.** Once a
   kept session directory is removed, the reaper writes a closed tombstone
   record (`brokkr.reaped-session.v1`) under
   `~/.local/state/brokkr/reaped-sessions/{dsh-homes,agy-conversations}/<entry>.json`
   without following symlinks. When local transcript discovery finds no live
   file for a matching `dsh-session` or `agy-conversation` reference and finds a
   verified tombstone, it returns `Unavailable::Reaped` (`"reaped"`) with the
   reap timestamp in both `explanation` and `notices`. `brokkr-view` derives the
   operator status line once (`transcript reaped: ...`), and `brokkr runs
   transcript`, `brokkr tui`, and `brokkr system ui` all present the typed
   reaped notice rather than `transcript unavailable`.
   **Enforcement binding:** `brokkr_cli::verbs::reap_sessions::tests::reaped_sessions_show_typed_reaped_notice_across_surfaces`.
