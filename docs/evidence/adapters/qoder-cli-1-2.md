# Qoder CLI 1.2: kept sessions and the engine-owned config root, measured by hand (#1234)

Issue #1234. This record backs the Level 2 additions to the `qoder` adapter
(`docs/examples/adapters/qoder.json`) and `brokkr driver qoder`: the
engine-owned `--config-dir`, kept cold sessions, provider-confirmed warm
rejoins and the readable `qoder-session` transcript. The Level 1 record and
its recorded turns remain in [`qoder-cli-1-1.md`](qoder-cli-1-1.md).

## Provenance

| Figure | Source |
| --- | --- |
| Every live measurement below | controller, 2026-12-20, Linux workstation |
| Qoder CLI | 1.2.1, installed under the operator's `~/.qoder` |
| Host | Linux x86-64. macOS: pending |

No host paths, tokens or account identifiers are reproduced here.

## Models live on 1.2.1

The pinned model flag `-m` served `DeepSeek-Flash`, `MiniMax-M4` and
`Qwen4-Max` in `system/init`; those are the only three model ids this
record measures as live on 1.2.1. The example adapter's existing aliases
remain a separate compatibility table and are not widened by this record.

## Level 2: session persistence and the kept config root

- `--config-dir <dir>` isolates auth and `<dir>/projects/` under the
  engine-owned root. A seat with a kept root passes `--config-dir` and
  `--session-id <UUID>` instead of `--no-session-persistence`; the CLI
  creates `<dir>/projects/<cwd-slug>/<UUID>.jsonl` (mode `0600`).
- Cold kept turn: `-p --output-format stream-json --config-dir <dir>
  --session-id <UUID>`; `system/init` echoes the exact `session_id` and the
  pinned served `model`. The driver emits `SeatTurn` live on real
  observed work (not buffered behind the marker write), writes its
  durable kept session identity/turn marker under the config root with
  `sync_all` on clean exit 0 before publishing the kept session, and
  records the transcript address with kind `qoder-session`, home `<dir>`
  and locator `projects/<cwd-slug>/<UUID>.jsonl` when `<= 80` chars or
  `<UUID>.jsonl` when longer (to satisfy `seat-record.v9`'s 80-character
  locator bound; the file on disk is
  `<dir>/projects/<cwd-slug>/<UUID>.jsonl`).
- Warm rejoin turn: `-p --output-format stream-json --config-dir <dir>
  --resume <UUID>`. The stream must show `system/init` with the offered
  `session_id`, the pinned `model`, and fresh work in the turn. Exit 0 or
  the argv echo alone never confirms a rejoin.
- `--resume <UUID>` where the persisted session is missing, and a
  duplicate `--session-id <UUID>` where that session already exists, both
  exit `42`. The driver fails closed on exit 42, on a mismatched
  `session_id`, and on a substituted model.
- Boxed kept turns carry the same kept root and session flags beside the
  L3 boxed launch (`--permission-mode dont_ask --tools "" --allowed-tools
  mcp__brokkr__workspace --strict-mcp-config --mcp-config <engine file>
  --setting-sources ""`); the engine's server alone is connected and no
  tool of Qoder's own runs.

## Credits, context ratio and quota (measured 2026-12-20)

Measured on 1.2.1 with `DeepSeek-Flash`, `MiniMax-M4` and `Qwen4-Max`.

- **A billed `assistant` row** carries `credits`, `original_credits`,
  `billable`, `request_id` and `context_usage_ratio` in its
  `message.usage`. One measured ratio was `0.103575`.
- **The `result` row** carries `total_credits`, `num_turns`, `duration_ms`
  and `modelUsage.<key>.credits`. The key is Qoder's internal code, such as
  `qmodel_latest`, `mmodel_latest`, `dfmodel` or `fast`, and not the
  pinned model id.
- **The charge rides one row of a message.** The recorded 1.1 turns
  ([`qoder-cli-1-1/`](qoder-cli-1-1.md)) show a message written as one row
  per content block, with these five fields on the last row alone. In each
  of them the rows' credits sum to the result's `total_credits`, up to
  rounding.
- **An exhausted allowance** is `error_code: "112"`, or HTTP 403 with a
  `pricingUrl`, and the CLI exits 1. The row or stream that carries it was
  not recorded.

### Tokens and dollars are unreported

Token counts, `contextWindow` and `total_cost_usd` are `0` on all four
surfaces qodercli 1.2.1 writes, for each of the three models:

| Surface | Tokens | `contextWindow` | `total_cost_usd` |
| --- | --- | --- | --- |
| `--output-format stream-json` | 0 | 0 | 0 |
| The session file, `<UUID>.jsonl` | 0 | 0 | 0 |
| Run logs | 0 | 0 | 0 |
| Session telemetry | 0 | 0 | 0 |

The adapter therefore declares Qoder's tokens and dollars `unreported`. The
driver journals neither, and every readout prints `not reported`.

## Auth staging

Only the operator's exact minimal Qoder auth files are staged from
`~/.qoder` into the engine-owned `--config-dir`: `auth.json`,
`credentials.json`, `token.json`, `login.json`, `oauth.json` and
`account.json` (regular files only) are copied owner-only at mode `0600`
into a `0700` directory; the operator's `~/.qoder` is only read and is
never mutated. Settings, logs (including `login-debug.log`), caches,
plugins, projects and arbitrary matches are not staged. All non-empty
credential string values from both already-staged and operator auth files
join the attempt's secret mask across stdout, stderr, refusals, result
artifacts and local transcript reads.

The login the CLI keeps under `.auth/` is staged too: `.auth/user` and
`.auth/machine_id` alone ([reported on
1.1.92](qoder-cli-1-1.md#the-login-under-auth)).

## The transcript reader

The kept `<UUID>.jsonl` file is read by `brokkr-view` as `qoder-session`:
`user` and `assistant` turns carry text, reasoning, tool calls and tool
results; `system` and `result` rows are quiet metadata. A missing file is
`not-found`, an unsafe path or symlink is `unsafe-path`, and a malformed
row or a row naming another `session_id` fails closed rather than guessing.

## MCP isolation

The L2 kept launches carry the same three-flag isolation
(`--strict-mcp-config --mcp-config <engine file> --setting-sources ""`) as
L1: unboxed serves the empty document, boxed serves the engine's hands set
alone. The two resume MCP shapes in the example record their measured Linux
axes on 1.2.1.

## Not measured

- macOS.
- What `total_credits` covers on a `--resume` turn: the whole session or the
  resumed launch alone.
- The exact row, stream or stderr line an exhausted allowance arrives in.
- A token-authenticated turn (`QODER_PERSONAL_ACCESS_TOKEN` under a private
  config root).
- Qoder's own writes outside the workdir, store reads and process reads as
  isolation properties; boxed seats rely on `--tools ""` and the engine's
  hands tool.
- Any model beyond the three live ids above for Level 2.
