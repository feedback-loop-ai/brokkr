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

## Changed

## Fixed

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
