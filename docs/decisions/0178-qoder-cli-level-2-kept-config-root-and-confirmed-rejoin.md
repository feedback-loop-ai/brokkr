# 0178 — Qoder CLI level 2: an engine-owned kept config root and a provider-confirmed rejoin

Status: proposed
Date: 2026-12-21
Built: built

## Context

Decision 0075's provisional onboarding left Qoder CLI at level 1 and
closed every rejoin road because the driver ran
`--no-session-persistence`. The controller measured Qoder CLI 1.2.1 on
Linux on 2026-12-20
([the record](../evidence/adapters/qoder-cli-1-2.md)): `--config-dir`
isolates auth and `projects/` under an engine-owned root, `--session-id
<UUID>` persists `<root>/projects/<cwd-slug>/<UUID>.jsonl` (0600),
`--resume <UUID>` continues that session, `system/init` and `result`
echo the offered `session_id` and served model, and both a missing
resume session and a duplicate session id exit 42. The record also
measures the three live models and the minimal auth files a kept config
root needs.

The facts below are deliberately stricter than the CLI's exit status:
Qoder exits 0 on a substituted model and can run a turn without doing
new work, and decision 0056 ruling 3 requires the provider's own stream
to confirm a rejoin.

## Rulings

1. **The engine owns the kept config root.** When a seat's loaded adapter
   declares `record_kinds` with transcript and root kind `qoder-session`
   and its site standing is one this driver keeps
   (`("not applicable", "none")` or `("namespace", "boxed")`), the engine
   places the site's keyed run-local kept home and passes it as
   `kept_session_home`. The driver passes that root as `--config-dir` and
   no longer passes `--no-session-persistence`; a seat without a kept
   root keeps the level 1 launch unchanged. A bare offer without the kept
   root is refused before any provider work.
   **Enforcement binding:** `adapters::qoder::tests::kept::kept_plan_stages_auth_and_builds_cold_and_warm_launches`
   pins the kept and unkept argv and the descriptor's two kept standings.
2. **Only minimal auth files are staged.** From the operator's
   `~/.qoder`, only the exact measured regular auth files (`auth.json`,
   `credentials.json`, `token.json`, `login.json`, `oauth.json`,
   `account.json`) are copied into the engine-owned `0700` config root at
   `0600`; settings, logs (including any log whose name mentions login),
   caches, plugins, projects and arbitrary matches are never staged, and
   the operator's own files are never mutated. All non-empty credential
   string values read from BOTH the already-staged kept config root (so
   warm visits stay masked even if the operator deletes `~/.qoder` auth
   files) and the operator's auth files join the attempt's secret mask
   across stdout, stderr, refusals, result artifacts and local transcript
   reads.
   **Enforcement binding:** `adapters::qoder::tests::kept::config_stage_auth_and_operator_directory_edges`
   and `drivers::qoder::tests::kept::qoder_driver_keeps_a_cold_root_and_masks_staged_auth_secrets`.
3. **A cold kept turn is confirmed by init and its marker is durable.**
   The driver generates a fresh UUID, passes `--session-id <UUID>`,
   requires `system/init` to name exactly that `session_id` and the
   pinned served model, emits `SeatTurn` live on real observed work
   (never buffered behind the marker write), and on clean exit 0 writes
   the kept session identity/turn marker under the config root with
   `sync_all` before publishing the kept session. It records the
   transcript address as kind `qoder-session`, home the config root, and
   locator `projects/<cwd-slug>/<UUID>.jsonl` when that path is at most
   80 characters or `<UUID>.jsonl` when longer (to satisfy
   `seat-record.v9`'s 80-character locator bound; resolved under
   `projects/*/<UUID>.jsonl` on read). A missing or mismatched session id
   fails closed.
   **Enforcement binding:** `adapters::qoder::tests::kept::kept_cold_turn_publishes_confirmed_session_transcript_and_marker`
   and its mismatch/missing-marker test.
4. **A warm rejoin is confirmed by the provider, not by exit 0 or argv.**
   The driver passes `--resume <UUID>` only for a syntactically valid
   offered UUID under a qualified kept plan, and confirms the root only
   when `system/init` names the offered `session_id` with the pinned
   model and the turn does new work. Exit 42 (missing session or
   duplicate session id), a mismatched session id and a substituted model
   each fail closed; a warm stream with no fresh work is unconfirmed.
   **Enforcement binding:** `adapters::qoder::tests::kept::kept_warm_turn_confirms_only_on_matching_id_pin_and_fresh_work`
   and `drivers::qoder::tests::kept::qoder_driver_rejoins_a_confirmed_warm_turn_and_replaces_a_drifted_one`.
5. **Boxed hands stay L3 and join L2.** A boxed kept seat carries the same
   `--permission-mode dont_ask --tools "" --allowed-tools <engine tool>`
   launch and the `Hands::Boxed` fail-closed checks; the boxed resume
   shape is measured on Linux 1.2.1 and no operating-system boundary
   around Qoder's own process is claimed.
   **Enforcement binding:** `adapters::qoder::tests::kept::boxed_kept_plan_carries_boxed_flags_and_declines_without_sealed_shape`
   and the existing `adapters::qoder::tests::boxed` suite.
6. **The reader is fail-closed and pure.** `brokkr-view` reads a kept
   `qoder-session` transcript as typed rows: user/assistant turns with
   text, thinking, tool calls and results; system/result rows quiet. A
   malformed row, non-object row, empty file or a row naming another
   `session_id` refuses the projection (`unsupported-format` or
   `invalid-reference`), and an absent or unsafe locator is refused by
   the shared local reader. The transcript never enters state as a
   `Value`; masking remains the local reader's shared pass.
   **Enforcement binding:** `transcript::qoder::tests` in `brokkr-view`
   and `qoder_driver::qoder_driver_transcript_discovery_reads_the_kept_uuid_jsonl`.
7. **The adapter example declares both standings and kinds.** The
   example declares `record_kinds` (`qoder-session`) and two supported
   Linux qodercli 1.2.1 resume shapes, `print-work-site` (unboxed) and
   `print-work-site-boxed` (boxed), each with its own MCP resume shape
   and evidence. The existing model alias table is unchanged.
   **Enforcement binding:** `bundle::tier::tests::the_qoder_example_declares_its_boxed_and_resume_shapes`
   and `agents::kinds::tests::keyed_root_offers_use_the_driver_descriptor_standing`.

## Consequences

- `brokkr-protocol` gains `TranscriptKind::QoderSession`,
  `DeclaredTranscriptKind::QoderSession` and
  `AdapterKind::kept_rejoin_standings`; `brokkr-core` gains
  `QODER_TRANSCRIPT_KIND` and `is_qoder_session_id`; `brokkr-view` gains
  `TranscriptKind::QoderSession`.
- The Qoder example declares `record_kinds` and two 1.2.1 resume shapes;
  MCP resume shapes are measured on both hands modes.
- A cold kept turn on a duplicate persisted UUID exits 42 and fails
  closed; a warm rejoin whose provider session is missing also exits 42
  and fails closed. Removing a kept root means the cold replacement, not
  a silent unconfirmed rejoin.
- `brokkr doctor` reports 1.2.1 alongside the 1.1.95 MCP shapes, and any
  removed or substituted shape refuses as before.

## Addendum — 2026-12-24, proposed: the login under `.auth`

Qoder CLI 1.1.92 keeps its browser login in `~/.qoder/.auth/user` and
`~/.qoder/.auth/machine_id`, neither of which ruling 2 names, so a kept seat
started signed out
([the record](../evidence/adapters/qoder-cli-1-1.md#the-login-under-auth)).
The ruling below continues the main list.

8. `.auth/user` and `.auth/machine_id` join ruling 2's exact files. They are
   staged into `<config-dir>/.auth/`, the directory at `0700` and the files at
   `0600`, and both join the mask. Nothing else under `.auth/` is staged. A
   `.auth` that is a link or no directory, or a member that is a link or no
   regular file, refuses the seat, in the operator's root and in the kept one.
   A transcript read holds both files' identities across the read, as it holds
   the top-level files'.
   **Enforcement binding:** `adapters::qoder::tests::auth`,
   `drivers::qoder::tests::kept::qoder_driver_stages_and_masks_the_nested_login`
   and `local_transcript::mask::tests::qoder_nested_login_is_masked_and_held_across_the_read`.
