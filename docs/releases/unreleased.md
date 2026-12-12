# Unreleased

Changes merged since v0.18.0 that the next release's notes carry.

## Added

- **OpenCode sessions and transcripts** (#1654). Unboxed OpenCode work
  seats can rejoin their confirmed session on the measured 1.19.6 shape.
  The local transcript reader shows messages, reasoning and tool state
  from the retained export.

- **Provisional opencode seats** (#1653). The example adapter and
  `brokkr driver opencode` serve four explicitly pinned models in listed
  work and review offices. The driver checks the exported model and effort
  before accepting a completed turn.

- **Boxed hands for opencode** (#1655). Listed provisional work and
  review offices can use the engine's workspace tool with native
  opencode tools disabled. The driver refuses a reported hands-server
  startup failure before it accepts a turn.

- **Provisional pi coding agent** ([#1649](https://github.com/feedback-loop-ai/brokkr/issues/1649)).
  `brokkr driver pi` and the example adapter serve four pinned models
  in listed work offices. For unboxed seats the driver loads the Bash
  allow-gate. It checks the served model and thinking level, and refuses
  provider errors even when pi exits zero. It records provider tokens
  and leaves cost unreported.

- **Retained transcripts and confirmed rejoin for pi** ([#1650](https://github.com/feedback-loop-ai/brokkr/issues/1650)).
  `brokkr inspect` reads an unboxed pi seat's retained turns, tool results and
  recorded aborts. An eligible unboxed work seat on pi 1.9.0 rejoins by its
  exact file path when pi confirms the original ID, creation timestamp
  and working directory. Each unboxed visit passes the engine's session directory
  and reapplies the isolation flags.

- **Boxed hands for pi** ([#1651](https://github.com/feedback-loop-ai/brokkr/issues/1651)).
  A listed office at a boxing site uses the engine's workspace tool.
  The driver disables pi's built-in tools and refuses the turn unless
  pi declares exactly the engine workspace tool. Boxed turns use `--no-session`.

- **Antigravity CLI tool calls in the journal**
  ([#1269](https://github.com/feedback-loop-ai/brokkr/issues/1269), slice 2).
  A native tool call of an `agy` seat enters the journal as a `seat-turn` row
  only once its step reads a terminal state (`DONE`, or `ERROR` after the gate
  admitted it; a call left at `ACTIVE` yields no row), and a `search_web` call
  is stamped with its tool, capability, dialect and attempt-owned call id only
  under a held `web-search` capability (an unheld call is refused and yields no
  checkpoint). Its search query and tool arguments are not journaled, by the
  seat record's rule, and MCP calls through `call_mcp_tool` are not observed
  by this reader. The step reader reads `tool_name` strictly (rejecting any
  non-string, including `null`, when present), no longer reads `tool_info` or
  cold-turn `step_update.usage` (still reading `usage` on a confirmed rejoin),
  and counts any emitted tool `seat-turn` row as work begun on the seat
  alongside a finished answer.

- **Claude Code `2.1.336` session resumption qualified on Linux** (#226):
  `adapters/claude.json` qualifies `resume.boxed-workspace` on Linux
  `namespace` for Claude Code `2.1.336`. The declaration omits `container`
  (built per decision 0142) and macOS `seatbelt`. The engine refuses boxed
  `seatbelt` runs with `EngineError::UnbuiltBoundary` before launch.
  A fresh, unoffered visit that reaches the driver on an omitted boundary
  retains no root and launches cold with no offer or `resume_refusal`.
  The same version qualifies `resume.work-site` (`not applicable`,
  `hands: "none"`). Both shapes have matching `mcp.shapes` resume rows
  backed by the 4-axis live qualification record in
  `docs/evidence/adapters/claude-resume-2-1-336.md`. The `brokkr init`
  scaffolds keep both shapes `unmeasured` (`boxed-workspace` with
  `boundaries: ["namespace", "seatbelt", "container"]` and `work-site` with
  `boundaries: ["not applicable"]`).
  The driver declines an offered kept root and launches cold with
  `resume_refusal: "restrictions-unavailable"` on an omitted boundary or when a
  restriction prerequisite is missing, such as the MCP isolation row on a
  supported `namespace` standing.

- **Seat-record v9 cache-write tiers and bounded per-model `model_usage`
  accounting** ([#1557](https://github.com/feedback-loop-ai/brokkr/issues/1557)):
  Tagged `v0.17.0` and `v0.18.0` both wrote `seat-record/v8`. Under the
  operator's `2026-12-06` ruling, engine-line dispatch selects
  `contracts/seat-record.v9.schema.json` for `0.17` and later, with `0.16`
  listed as the last whole line to write `v8` and its reader kept through
  `0.19`. Integer-encoded `v8` records remain valid. Strict `u64` count
  decoding on `0.17`+ refuses JSON float-encoded integer counts such as
  `5.0` from custom `exec` scripts. Pre-`0.17` lines use non-strict
  `v1`..`v8`. The new schema adds optional
  `cache_write_5m_tokens` and `cache_write_1h_tokens` subsets of
  `cache_write_tokens` (enforcing
  `cache_write_5m_tokens + cache_write_1h_tokens <= cache_write_tokens` and
  refusing orphan tiers) and bounded per-model `model_usage` (1..=16 valid
  model entries with per-model tokens and `cost_usd`). The Claude stream
  fold now records 5m/1h cache-write tiers, preserves multi-model subagent
  `modelUsage`, diffs resumed `total_cost_usd` and `modelUsage` against
  pre-launch `cost-state` once across queued results, and fails closed
  (omitting unattributable cumulative `total_cost_usd` / `model_usage`
  while keeping incremental `result.usage`) when a resumed launch has no
  valid `cost-state` baseline or a regressed counter. `brokkr stats costs`,
  `brokkr runs compare`, and SQLite `seat_summary` carry both
  the cache-write tiers and the full per-model `model_usage` token and cost
  breakdown when present; `brokkr-view` seat checkpoint rows render cache-write
  tiers and append the model names (`models ...`) when `model_usage` records
  more than one model (omitting the suffix for a single-model map); SQLite
  `event_index` and `brokkr-view` usage totals carry the cache-write tier
  fields.

- **Boxed Codex resume (`boxed-workspace`) and `codex-cli 0.166.0` qualification**
  (proposed decision 0056 addendum of 2026-12-08): `brokkr_protocol::adapter_data`
  now defines `CodexRejoinStanding` and `CODEX_REJOIN_STANDINGS` binding
  `("harness", "none")` and `("not applicable", "none")` to `work-site` and
  `("namespace", "boxed")` to `boxed-workspace`. `adapters/codex.json` pins both
  shapes to `codex-cli 0.166.0` with all four MCP/confinement axes measured on
  Linux (`docs/evidence/adapters/codex-resume-0-166.md`, recording `0.174.0`
  beside it) and `-c web_search="disabled"` measured on resume. Boxed Codex
  rejoins require sealed serving inputs, sealed `namespace` boxed hands, the
  `read-only` sandbox class, and verified engine-origin `Origin::Hands`
  provenance for the three `mcp_servers.brokkr.*` `-c` pairs; `codex_resume_blocker`
  stays unchanged for all non-hands tokens and `check_final` / `serving_command`
  rebuilds the exact boxed `exec resume` command.

- **Native `dsh 0.2.2-rc.5` `--json --session-id` session resume (`headless-boxed` and `headless-work`)**
  (proposed decision 0056 addendum of 2026-12-08, `docs/evidence/adapters/dsh-resume-0-2-2.md`):
  `brokkr driver dsh` now supports native `0.2.2-rc.5` headless session resume
  via `DshStreamMode::NativeJson` (`--json`, `--session-id <id>`, and
  `--approval-policy never`, preserving inherited `DSH_PERMISSION_MODE` per
  decision 0054 ruling 2) bound to the typed standing table `DshRejoinStanding`
  / `DSH_REJOIN_STANDINGS` and shared `plain_dsh_session_id` grammar in
  `brokkr-protocol` (`HeadlessBoxedNamespace` -> `headless-boxed`,
  `HeadlessWork` -> `headless-work`). Each visit stages a brand-new empty
  engine-only `DSH_HOME` (cleaned up on drop for warm visits while retaining
  Visit 1's transcript-owning home), validates the originating retained
  `session.v4.jsonl` root under `ENGINE_HOMES` with symlink/TOCTOU `(dev, ino)`
  protection, enforces `originating_boundary` (no cross-standing rejoin),
  gates warm spawn on the pre-spawn census and continues post-confirmation
  sibling-root censusing through exit, keeps 102-row `--dump-config` composition gating
  (`tool-agent-team`, `tool-executor-ptc`, and 10 native tool rows disabled)
  and post-run `startup_gate` active on cold and warm boxed launches, and
  refuses seat-authored `--session-id`, `--permission-mode`,
  `--approval-policy`, `--add-dir`, and `--json` before any provider work. The
  legacy `0.1.5-rc.1` `extensions/dsh/plugin-cli-session/` route remains intact
  when `identity.wrapper_digest` is declared. `adapters/dsh.json` pins
  `headless-boxed` (all four MCP confinement axes `measured`) and
  `headless-work` (`store_read: unsupported`) to `0.2.2-rc.5` on Linux.
  Both require an explicit `deepseek-official/deepseek-flash` pin on the
  built-in route, and `headless-work` also admits `dashscope/qwen4-max` with
  the byte-identical measured overlay. Non-Linux hosts and unlisted routes
  decline cold with `resume_refusal: "restrictions-unavailable"`. An absent or
  different model pin on an admitted route or an unverified overlay declines
  with `unverified-harness`.

## Changed

- **Codex `astra` now maps to `gpt-6.3-astra`** (#1675).
  With a ChatGPT login, hosts need `codex-cli 0.177.1` or later to use it.

- **Seat launches refuse installed harnesses of another major version**
  ([#1240](https://github.com/feedback-loop-ai/brokkr/issues/1240)
  slice 2). During compilation and dispatch, `brokkr-runtime` seals each
  serving adapter's distinct `measured_on.version` values into
  `SealedIsolation.measured_versions` (empty when an adapter declares no
  MCP shapes). Before spawning a session, every built-in model driver
  (`claude`, `lanetally`, `codex`, `dsh`, `agy`, `qoder`, `opencode`, and `pi`)
  checks the installed executable once with the bounded `--version` probe,
  reusing any probe already taken for `dsh` hands selection,
  `agy` cold roots or live resume qualification — through the shared
  `brokkr_protocol::adapter_data::assess_harness_versions` rule also
  called by `brokkr doctor`. A different semantic major against any
  measured shape refuses the launch before any session spawns, naming the
  harness, installed version and incompatible measured versions masked
  through the seat's secret bindings. Same-major unmeasured versions and
  unreadable `--version` answers continue launching without recording
  anything new; probe starts (`EngineMessage::Start` with `probe` set)
  bypass the guard so re-measuring a new major stays possible; plans
  with no measured versions are exempt from the major-version guard
  (spawning no major-guard probe); the launch `--version` probe runs in
  the session's exact resolved executable, working directory, staged
  environment, and bindings after pre-spawn refusals under a 5-second
  wall-clock deadline and 8 KiB output cap; on `dsh` hands seats another
  major receives the shared masked refusal while a same-major version
  outside the allowlist still receives `dsh`'s exact-version refusal;
  and `doctor`'s output is unchanged.

- **Typed seat input and checkpoint**
  ([#346](https://github.com/feedback-loop-ai/brokkr/issues/346), slice 1).
  The engine composes a seat's requested input through one typed document,
  whose canonical bytes, and so every input digest a run records, are the
  ones it wrote before. A driver reads each `start` once: a start whose
  correlation or input fields are not text is refused by name before
  anything launches, as
  `seat refused to start: its input is not the shape the driver protocol names`.
  The Looper bridge reads checkpoints
  through the typed seat record and now forwards `effort` and
  `reasoning_output_tokens`; `cache_write_5m_tokens`,
  `cache_write_1h_tokens` and the other fields outside the producer
  vocabulary stay withheld, each by name, and a checkpoint the typed record
  cannot read leaves nothing.

## Fixed

- **Prevent cumulative `turn.completed.usage` double-counting on `codex exec resume`**
  (proposed decision 0056 addendum of 2026-12-08): `codex-cli 0.166.0` and
  `0.174.0` emit session-cumulative `total_token_usage` in `turn.completed.usage`
  during `codex exec resume --json`. `CodexDriver` now snapshots the unique
  pre-resume rollout's last `token_count` `total_token_usage` via a bounded,
  non-symlink-following walk under `CODEX_HOME/sessions`, subtracts the prior
  baseline with strict `u64` `checked_sub` across every counter on each resumed
  `turn.completed`, advances the baseline after each accepted turn, fails closed
  (emitting no token counts) on missing, duplicate, symlinked, oversize,
  malformed, or regressing data, and resets to `Cold` on a rejected rejoin's
  cold replacement.
