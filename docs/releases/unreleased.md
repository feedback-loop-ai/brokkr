# Unreleased

Changes merged since v0.20.0 that the next release's notes carry.

## Added

- **Gemini Helium on pi's Google AI Ultra adapter.** The example `pi`
  adapter adds the provisional alias `pi-gemini-helium` for
  `google-ai-ultra/gemini-helium`, requiring boxed hands and accepting the
  same `low`, `medium`, `high` and `xhigh` thinking levels as Neon and
  Hydrogen.
- **The `agy` example adapter adds Gemini Helium as a provisional model.**
  `docs/examples/adapters/agy.json` maps `agy-helium` to `gemini-helium` at
  `low`, `medium`, `high` and `xhigh` effort; Antigravity CLI 1.6.1 refuses
  `max` for it
  ([evidence](../evidence/adapters/agy-cli-1-5.md#seventeenth-measurement-on-161-gemini-helium-2026-12-18)).
  The alias starts provisional under decision 0075 ruling 5: it holds only
  the offices `realms.json` lists in `provisional_offices` and never a gate
  or `judges` entry
  ([provider adapters](../guides/provider-adapters.md#antigravity-cli-a-trusted-harness)).
- **A Qoder CLI seat holds boxed hands** (#1235). The example adapter
  declares `"hands": {"workspace": []}` and its cold and replacement
  shapes boxed, measured on Qoder CLI 1.1.95 on Linux; its shapes without
  hands and its carriage now cite 1.1.95 too. Where a site boxes its
  hands, `brokkr driver qoder` launches `--permission-mode dont_ask`,
  `--tools ""` and one grant, the engine's `workspace` tool, beside the
  engine's server alone; a boxed seat that passes `--allowed-tools` of
  its own is refused before Qoder starts. Qoder does not fail closed, so
  the driver does: a boxed turn whose init does not show the engine's
  server `connected`, or shows any other server or tool, is refused, and
  one that records a permission denial, or a tool error saying the
  engine's server is not connected on a call of the engine's tool, fails;
  it succeeds only on a result row whose `permission_denials` is an empty
  list. A boxed seat on a host or shape with no measured boxed shape is
  refused when its bundle compiles, whichever way the MCP fence stands, and
  again at launch, never launched with Qoder's own tools; under the standing
  fence macOS refuses it while a seat without hands waits on the fence as
  before. The shared major-version guard refuses a different major and lets
  a same-major drift such as 1.1.101 launch, with `brokkr doctor` warning
  against the measured 1.1.95 for the controller to re-measure. The unboxed
  seat is unchanged, the seat stays provisional and untrusted, its egress
  stays `uncontracted` and its `judges` stay empty; decision 0115 (proposed)
  records the rules ([Qoder boxed
  hands](../guides/provider-adapters.md#qoder-boxed-hands)).
- OpenCode seats can now run Gemini 4 Neon (`google-ai-plan/gemini-4-neon`),
  Gemini 4 Carbon (`google-ai-plan/gemini-4-carbon`), Gemini 4 Hydrogen
  (`google-ai-plan/gemini-4-hydrogen`), and Gemini Helium
  (`google-ai-plan/gemini-helium`) through the Google AI Ultra plan (#1705).
  Seats on `google-ai-plan/*` require boxed hands by default, stage only the
  single `google-ai-plan` credential row from the operator's `opencode.db`
  (opened read-only/immutable) into an ephemeral mode-0600 `OPENCODE_DB`,
  mask initial and refreshed credential secrets, classify Ultra quota/limit
  errors into the rate-limit refusal class, and record cost as not reported.
- **Mistral Vibe provisional driver (levels 1 to 3).** `brokkr driver vibe`
  adds the example `vibe` adapter with provisional aliases
  `vibe-mistral-large-4`, `vibe-mistral-5-flash` and `vibe-mistral-5-nano`,
  isolated `VIBE_HOME` credential and config staging, per-model thinking
  level checks, typed stream and `export.json` folding, unboxed kept
  sessions and boxed workspace MCP hands. Set `BROKKR_VIBE_BIN` to pin the
  CLI; decision 0177 records the rulings.
- **Qoder CLI level 2 keeps and rejoins sessions** (#1234, decision 0178).
  Under an adapter-declared `qoder-session` kind, `brokkr driver qoder`
  stages only the operator's minimal Qoder auth files into an engine-owned
  `--config-dir` under the keyed run-local scratch tree (mode 0700/0600,
  never mutating `~/.qoder`, masking the staged credentials). A cold kept
  turn passes `--session-id <UUID>`, verifies `system/init` names that
  exact session and pinned model, emits `SeatTurn` live on real observed
  work (not buffered behind the marker write), syncs the identity/turn
  marker on clean exit 0 before publishing the kept session, and records
  the transcript under `<config-dir>` with locator
  `projects/<cwd-slug>/<UUID>.jsonl` when `<= 80` chars or `<UUID>.jsonl`
  when longer (`seat-record.v9`'s 80-character locator bound). A warm turn passes `--resume
  <UUID>` and confirms the offered session id, pinned model and fresh work
  from the provider stream; exit 42 (missing or duplicate session), a
  mismatched session id and a substituted model fail closed. Boxed seats
  keep the boxed flags and fail-closed checks. `brokkr inspect` reads the
  `<UUID>.jsonl` transcript as `qoder-session` (turns, assistant text,
  reasoning, tool calls and results; malformed or missing files fail
  closed). The example adapter declares `record_kinds` and Linux qodercli
  1.2.1 resume shapes for unboxed and boxed work seats ([the 1.2.1
  record](../evidence/adapters/qoder-cli-1-2.md)).

- **Qoder CLI credits, context use and quota** (#1266, #1267). A Qoder seat
  now journals the credits each turn was billed, the session's total and
  each model's share, its billed requests, and the share of the context
  window in use, under the new `seat-record/v10` contract. `brokkr stats
  costs` and `brokkr runs compare` print them per seat, per model and for
  the run. An account whose allowance is exhausted is refused as
  `quota_exhausted` in the rate-limit class, where it used to end as an
  unexplained exit 1. Qoder CLI 1.2.1 reports every token count and dollar
  figure as 0, so both stay `not reported` ([the
  record](../evidence/adapters/qoder-cli-1-2.md)).
- **A dsh seat with boxed hands runs on dsh 0.3.0-rc.4**, npm's current
  `latest`, which used to be refused as an unmeasured release. The seat's
  overlay also disables that release's `tool-registry-ptc`,
  `tool-agent-team` and `upstream-skills` rows. Other 0.3.0 versions are
  still refused. Session resume is qualified on 0.2.2-rc.5 only, so a seat
  on 0.3.0-rc.4 starts a fresh session instead of rejoining one ([the
  record](../evidence/adapters/dsh-hands-0-3-0.md)).

## Changed

- **`brokkr runs` over PostgreSQL and HTTPS reads one row per run, not every
  event of every run** (decision 0089 addendum). On a journal of
  5,334 runs and 2.9 million events the listing took 92 seconds and now
  takes under one, with the same rows. The rows live in a new additive
  table, `brokkr_kept_runs`; the schema version does not change, so older
  binaries still open the journal. A writer keeps its run's row, and
  `brokkr serve` fills in the rest in the background. Without a server, run
  `brokkr journal reindex --store postgres://…` once after the update.
- **Queue entry commands name the store or SQLite journal they changed, and
  backend listings warn that their entry ids are not accepted by SQLite-only
  commands** (#1531, decision 0131 R5 proposed addendum). `brokkr queue hold`,
  `release`, `drop`, `move`, `merged`, `repin` and `judge` now include the
  resolved target (`sqlite:<path>`, `fs:<dir>`, redacted `postgres://…`, or
  `https://…`) in their `stderr` confirmation lines, and `brokkr queue list`
  over a non-SQLite backend states on `stderr` that its listed entry ids are
  not accepted by the SQLite-journal-only commands.
- **A boxed seat keeps its session when Claude Code or Antigravity CLI
  updates within its major version** (#1240). A returned work seat used to
  start cold after every CLI update until the new release was measured. A
  resume shape can now declare `"semver_compatible": true` in its `identity`,
  and Claude's `boxed-workspace` (from 2.1.336) and the example `agy`
  adapter's `stream-work-site-boxed` (from 1.5.20) do. The launch row's
  `step_name` says when a rejoin ran on a version nobody measured. If a later
  Claude Code release resumes with a tool or MCP server the box does not
  allow, the driver stops it and the run parks; `brokkr runs operator retry`
  then starts the seat cold. Older versions, other majors, prereleases and
  `0.x` harnesses such as Codex still need the exact version, and so do both
  adapters' unboxed shapes. If you keep your own copy of an adapter, add the
  field to opt in ([which versions a shape
  admits](../guides/provider-adapters.md#which-versions-a-shape-admits)).
- **`brokkr stats costs` and `brokkr runs compare` print `not reported` for
  a figure nobody reported.** A seat's `cost_usd`, `input_tokens` and
  `output_tokens`, a run's `total_cost_usd` and the comparison's
  `cost_delta_usd` used to print `0.0` or be left out. A script that reads
  one of them as a number must now also accept that string.
- When a provider refuses a Codex seat after it starts, the next attempt uses
  the next model in the chain. The failed attempt records the refusal for
  content policy, a usage or rate limit, an unknown model, or failed sign-in.
  Other failures after start retry the same model.

## Fixed

- **An Antigravity CLI exit-1 launch refusal names the refused model and
  effort.** When `agy` exits 1 before any turn (for example on a retired slug
  such as `gemini-4-argon` or an unsupported `--effort`), `brokkr driver agy`
  now names the seat's pinned model (and `--effort`, when named) in its
  `launch_refused` words, masked through the seat's secret bindings before
  truncation, instead of reporting only "the model or the effort the seat
  named" (#1563). The 1.5.23 catalogue-removal, Argon-refusal, orchestrator,
  Opus and Hydrogen effort measurements are recorded in the agy evidence
  record ([thirteenth measurement](../evidence/adapters/agy-cli-1-5.md#follow-up-on-1523-catalogue-removals-argon-refusals-opus-hydrogen-and-orchestrator-2026-12-04-1563)).
- **A kept Qoder CLI seat, boxed or not, starts signed in.** Qoder CLI 1.1.92
  keeps its browser login in `~/.qoder/.auth/user` and
  `~/.qoder/.auth/machine_id`, which the driver did not stage, so the seat
  ended before its first turn with `not_logged_in: Qoder CLI is signed out`.
  The driver now stages those two files into the seat's private config root,
  owner-only, and masks their values in output and transcripts. Nothing else
  under `.auth/` is copied, and a link or special file there refuses the seat
  ([the login](../evidence/adapters/qoder-cli-1-1.md#the-login-under-auth)).
- **Grok Build 1.0.106 seats finish live turns.** The driver finds a bare
  `grok` on the host's `PATH` (an install in `~/.local/bin` needs no
  `BROKKR_GROK_BIN`) and keeps the child's own `PATH` at `/usr/bin:/bin`.
  The hook and the stream accept `read_file` with `offset` and `limit`, a
  tool call that ends in an `error`, and a shell success without `stdout` or
  with `stderr` and `exitCode`, and the `grep` and `list_dir` tools; each
  used to end the turn as indeterminate. The hook no longer denies a call
  because its event has a member the hook does not know, and a denied call's
  error, which arrives as a list of content blocks, no longer ends the turn
  ([the live rows](../evidence/adapters/grok-build-1-0.md#live-tool-rows-2026-12-22)).
- **A failed tool call no longer ends a Muse Code turn.** A call that Muse
  answers with `tool failed: <reason>`, such as a read of a bad path, is now a
  result the model reads and moves on from. It used to refuse the whole turn
  as indeterminate. A failed model step now refuses the turn even when the run
  then reports that it completed. Muse's `search` tool is still denied
  ([provider
  adapters](../guides/provider-adapters.md#muse-code-a-provisional-harness)).
- **A Muse Code seat can keep a todo list.** A call of Muse's `write_todos`
  tool used to refuse the whole turn as an unreadable row. The hook and the
  audit now admit it. Muse may run several tools at once: each result is now
  matched to the output of its own task, whatever order they arrive in, and a
  result that differs from that output, or has none, refuses the turn
  ([provider
  adapters](../guides/provider-adapters.md#muse-code-a-provisional-harness);
  decision 0173's addendum, proposed).
- **A large tool output no longer ends a Muse Code turn.** Muse stores a large
  `bash` or `read_file` output, such as a long `git diff`, as a file and
  reports it in a row the driver refused, because the row has no
  `patch_summary`. Only a stored patch must have one now. A stdout row the
  driver still cannot read is named in the error by its type, the member at
  fault and the failed check, and never by a value it held ([what was
  reported](../evidence/adapters/muse-code-1-4.md#stored-outputs); decision
  0173's addendum, proposed).
- **Muse Code seats launch under `boundary: namespace`.** The driver refused
  every start without a `scratch_dir`, which the runtime supplies only under
  `boundary: container` with `workspace_scratch` enabled. With none supplied,
  it now stages Muse's private HOME in a `0700` directory under the host's
  `/tmp`, outside the worktree, and removes it when the turn ends. A supplied
  `scratch_dir` keeps its containment checks, and an empty or relative one
  still refuses ([provider
  adapters](../guides/provider-adapters.md#muse-code-a-provisional-harness);
  decision 0173's addendum, proposed).
- **Driver seat records omit zero counters and zero cost.** pi, grok,
  opencode and codex write token counts, `num_turns` and checkpoint `turn`
  only when positive, and opencode omits a zero `total_cost_usd`. Tool
  checkpoints in pi, grok and opencode now carry only seat-record fields
  (`tool`, `target`, a positive `turn`) instead of unadmitted
  `tool_use_id`/`is_error`/`status`, so finished turns' checkpoints and
  results satisfy `seat-record.v9` instead of failing at journal commit.
  pi's `input_tokens` now includes `cache_read_tokens`, as the contract
  requires and claude, grok and opencode already did. Pi still requires the
  wire `toolCallId` and `isError` fields before folding a tool event,
  refuses a tool name the seat record's `tool` field would refuse, and
  omits a projected checkpoint `target` that is empty.
