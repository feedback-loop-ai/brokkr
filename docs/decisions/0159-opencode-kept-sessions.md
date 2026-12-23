# 0159 — OpenCode keeps a transcript and rejoins its confirmed root

Status: accepted — operator ruled in chat 2026-12-12
Date: 2026-12-10
Built: built
Amended by: 0165
Superseded in part by: 0161

Observed version drift uses the same isolated probe as decision 0149's major-version guard.

Decision 0161 supersedes the retained store placement in ruling 1.

## Context

The provisional driver verifies completed turns by exporting the provider's
session. OpenCode 1.19.6 measures persistent sessions and directory-bound
rejoins. Keeping the export beside the store allows local reading through
the project's existing read boundary and keeps the view crate pure.

## Rulings

1. Keep one OpenCode store per cold session under the engine's seat
   scratch tree for its originating attempt, outside the worktree. Use
   the keyed layout and protected directory walk from decision 0043's
   #1091 addendum. The attempt's existing seat-tree record makes its
   store eligible for sweep. The journaled transcript home keeps its
   originating tree through later visits while the run is live. Once the
   run ends, the usual succeeded-only removal rules apply.
   Without durable scratch, drop the store at launch end. The private
   HOME and XDG directories remain per-launch. Record the provider's id only when every stdout row and
   the final export agree and the export names the session directory
   (decisions 0032 and 0056 ruling 3).
2. Offer the declared `opencode-session` root only for the unboxed
   `work-site` standing with no hands, on measured OpenCode 1.19.6.
   Rejoin the kept store and working directory with `-s` and `--dir`.
   Confirm only after the provider's export shows the streamed final
   assistant step appended after the pre-turn history. Keep the existing
   model, effort and isolation checks. An offer that cannot qualify
   starts cold with a v9 `resume_refusal`. Use `unverified-harness` for
   version drift, and `instance-changed` when the kept store or working
   directory differs. An OpenCode `Session not found` for a qualified
   offer refuses the turn.
3. Put the verified export beside the store for local transcript reading.
   The CLI admits the file under the recorded home and the pure view
   projects the bounded snapshot (decision 0071 rulings 1 and 7). The
   journal carries the address and the provider-confirmed root using
   existing v9 fields (decision 0075 ruling 2). An unfinished tool remains
   unfinished in the projection.

## Public API additions

- `brokkr_core::seat::OPENCODE_TRANSCRIPT_FILE`
- `brokkr_core::seat::OPENCODE_TRANSCRIPT_KIND`
- `brokkr_core::seat::is_opencode_session_id`
- `brokkr_protocol::adapter_data::TranscriptKind::OpencodeSession`
- `brokkr_protocol::adapter_data::AdapterKind::kept_rejoin_standing`
- `brokkr_protocol::DeclaredTranscriptKind::OpencodeSession`
- `brokkr_view::transcript::TranscriptKind::OpencodeSession`

## Consequences

The adapter declares the kind and measured shape. Driver tests exercise
the stream and export agreement, launch arguments and pin. The shared
local reader projects the kept snapshot. The existing journal fields
carry the reference without changing the contract.

[Recorded evidence](../evidence/adapters/opencode-cli-1-19.md#level-2-sessions-and-resume)
