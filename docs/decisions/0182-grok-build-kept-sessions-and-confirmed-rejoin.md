# 0182 — Grok Build level 2: kept sessions, readable transcripts and confirmed rejoin

Status: proposed
Date: 2026-12-25
Built: built
Extends: 0172

## Context

Decision 0172 onboarded Grok Build 1.0.106 at level 1 with a disposable
private HOME and no session retention. The
[Grok Build 1.0.106 record](../evidence/adapters/grok-build-1-0.md#level-2-sessions-and-resume)
measures level 2 session persistence on Linux: `-s <uuid>` creates a new
session under `$HOME/.grok/sessions/<url-encoded cwd>/<uuid>/` holding
`chat_history.jsonl`, `summary.json`, `usage.json` and `events.jsonl`;
`-r <uuid>` resumes headless with the same `session_id` on every stream row
and honours a new `-m` pin; a resumed turn from another cwd runs in the
session's original folder; and an unknown `-r` id or duplicate/non-UUID `-s`
id exits 1 with a level 2 `{"type":"error","message":...}` envelope omitting
`cwd`.

Decision 0161 provides the shared engine-keyed kept home (`kept_session_home`)
and `kept_rejoin` qualification, decline and retraction law.

## Rulings

1. **One engine-owned kept HOME per cold session.** When a seat's adapter
   declares `record_kinds` with transcript and root kind `grok-session` and
   stands at `("not applicable", "none")` (`print-work-site`), the engine
   prepares the site's keyed run-local home and passes `kept_session_home`.
   The driver opens that home through `DurableHome`, creates a private
   `grok-home-<uuid>` store per cold session, locks the store directory
   (`flock`), and stages `.grok/auth.json` (symlink to the validated host
   credential) and `.grok/config.toml` (`0600`, `O_NOFOLLOW`) inside it.
   A probe or unretained launch keeps the level 1 disposable HOME unchanged.
2. **Provider-confirmed cold and warm turns.** A cold kept turn passes
   `-s <uuid>` and requires every stream row with `session_id` to match that
   UUID, `chat_history.jsonl` to be uniquely located under
   `.grok/sessions/<workspace>/<uuid>/chat_history.jsonl` without following
   symlinks, and every assistant row to carry the expected served `model_id`
   and matching tool calls. On a verified observed version (`1.0.106`), the
   driver writes and `sync_all`s `.brokkr-identity` (`session_id`, `cwd`,
   `history_bytes`, `history_sha256`, `turns`) before publishing the
   confirmed root and `grok-session` transcript (`home: <store>`, `locator:
   <uuid>`).
   A warm rejoin passes `-r <uuid>` only after `open_offer` confirms the
   keyed target, store lock, `.brokkr-identity`, matching `cwd`, and exact
   pre-turn `chat_history.jsonl` byte length and SHA-256. After the turn
   finishes, the driver confirms that `chat_history.jsonl` preserved its exact
   pre-turn prefix, appended at least one new assistant row with the warm
   turn's served `model_id` and tool calls, and updates `.brokkr-identity`
   before publishing the resumed launch row.
3. **Declines and unknown-session retraction follow decision 0161.** Any
   unqualified offer (missing declaration, unsealed resume isolation, wrong
   standing, missing `kept_session_home`, originating or observed version
   drift, different `cwd`, locked store, or missing/changed identity or
   pre-turn history) declines cold with the shared `kept_rejoin` tokens
   (`unsupported-resume`, `restrictions-unavailable`, `unverified-harness`,
   `instance-changed`). Level 2 `error` envelopes may omit `cwd` (amending
   decision 0172 ruling 4 for level 2 session errors). When Grok reports an
   unknown session (`No saved copy of session ...` or `not found locally`) or
   breaks session/history confirmation on a warm rejoin, the driver refuses
   the attempt and emits the pre-checked root retraction row. `kept_rejoin::masks`
   guards every kept address, decline and retraction before emission.
4. **Pure view reader and safe local discovery.** `brokkr-view` reads
   `grok-session` (`chat_history.jsonl`) as typed `system`, `user`,
   `reasoning`, `assistant` (showing `model_id`, `reasoning_effort`, text and
   tool calls) and `tool_result` rows, counting unknown record types and
   refusing empty or malformed input with `unsupported-format`.
   `brokkr-cli`'s local transcript discovery traverses
   `<home>/.grok/sessions/<workspace>/<uuid>/chat_history.jsonl` handle-relatively
   without following symlinks, skipping non-directory siblings such as
   `session_search.sqlite` and refusing ambiguous or symlinked paths.
5. **Writeback to `code.grok.com` remains pending host measurement.**
   `grok-build-1-0/remote-settings.json` leaves `writeback_enabled` null and
   `session_registry_enabled` false, and `l1-telemetry-off.net.txt` contacted
   only `cli-chat-proxy.grok.com`, but whether `features.writeback` can be
   proven off via `requirements.toml` or `config.toml` against a live
   `code.grok.com` host was not measurable inside the offline boxed seat and
   remains pending host verification before running private repositories on
   kept rejoin.

## Consequences

- `brokkr-core` adds `GROK_TRANSCRIPT_KIND`, `GROK_TRANSCRIPT_FILE` and
  `is_grok_session_id`.
- `brokkr-protocol` adds `TranscriptKind::GrokSession`,
  `DeclaredTranscriptKind::GrokSession`, and `GROK`'s unboxed kept rejoin
  standing (`("not applicable", "none")`, `"print-work-site"`).
- `brokkr-view` adds `TranscriptKind::GrokSession` and the pure
  `chat_history.jsonl` reader; `brokkr-cli` discovers it safely.
- `docs/examples/adapters/grok.json` declares `record_kinds`, the unboxed
  `resume` MCP shape, and `supported` `resume.print-work-site` on `1.0.106`
  with the unmeasured writeback limitation recorded explicitly.

## Addendum — 2026-12-29, boxed rejoin (#1828)

Extend rulings 1–3 to Linux Grok Build 1.0.106 at `namespace` with boxed
hands (`print-work-site-boxed`). The locked identity records `boxed`
(default false for earlier native stores) and, only for boxed turns,
`events_bytes` and `events_sha256`. Decline a different standing or
changed pre-turn event file cold. After confirmation under decision 0184,
atomically replace the identity before publishing the root. Version drift
also starts cold under the requested standing.

[Linux evidence](../evidence/adapters/grok-build-1-0.md#level-23-boxed-rejoin-2026-12-29)
