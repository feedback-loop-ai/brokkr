# Mistral Vibe 3.2 headless turns, credentials, sessions and boxed hands

## Vibe 3.2.9 boxed rejoin

The [sanitized Linux recordings](mistral-vibe-3-2-9/) dated 2026-12-29
use a local endpoint with zero API spend. The
[cold command](mistral-vibe-3-2-9/boxed-cold.cmd) pins the model and
thinking level with `--session-id`. The
[warm command](mistral-vibe-3-2-9/boxed-rejoin.cmd) uses `--resume` with
the same UUID. Adding either [model](mistral-vibe-3-2-9/boxed-rejoin-with-model-flag.stderr)
or [thinking](mistral-vibe-3-2-9/boxed-rejoin-with-thinking-flag.stderr)
on resume exits 1. The unboxed pair follows the same flag rules.

Both boxed launches use `--auto-approve --enabled-tools 'brokkr*'` and
omit `--trust`. The [cold](mistral-vibe-3-2-9/boxed-cold.starts) and
[warm](mistral-vibe-3-2-9/boxed-rejoin.starts) logs show only the engine
server. The [positive control](mistral-vibe-3-2-9/boxed-trust-hostile-control.starts)
with `--trust` also started the hostile project server. With the private
config rewritten each turn, `run_typescript` reached the workspace tool
and received `PONG-vibe-engine-turn1` then `PONG-vibe-engine-turn2`.
Vibe denied native `file_system.bash` both times. The streams have distinct
turn IDs and the [resumed export](mistral-vibe-3-2-9/boxed-rejoin.export.json)
reports that turn's usage under the original UUID.

The [broken server control](mistral-vibe-3-2-9/boxed-rejoin-bad-mcp.export.json)
exited 0 with outcome `finished` and warning source `integrations_unavailable`.
Brokkr refuses that warning or a brokkr MCP connection failure on either
boxed launch. Live account OIDC rejoin and macOS remain unmeasured.

## Earlier measurements on 3.2.7

This record is the evidence for a provisional `vibe` adapter and `brokkr driver vibe`
(decision 0075, levels 1 to 3). It records the live measurements taken on Linux on
2026-12-19 against Vibe CLI 3.2.7 with `VIBE_TOKEN_STORE=file`. The record carries no host
paths, no account identifiers and no credential values.

## Host and versions

| Item | Value |
| --- | --- |
| Host | Linux x86-64; macOS: not measured |
| Vibe CLI | `vibe --version` prints `vibe 3.2.7` |
| Override | `BROKKR_VIBE_BIN` selects the executable; default `vibe` |
| Token store | `VIBE_TOKEN_STORE=file` for every measured turn |
| Credential modes | either `MISTRAL_API_KEY` in the operator environment, or the operator's `~/.vibe` OIDC token store |

## Levels 1 to 3

### Level 1: headless turn and streaming output

The measured headless invocation is:

```
vibe --workdir <CWD> --trust --model <MODEL> --thinking <EFFORT> \
  --session-id <UUID> --output streaming --output-dir <OUT_DIR> --prompt-file <PROMPT_FILE>
```

`-p <PROMPT>` is accepted as the inline prompt spelling. Every launch receives an isolated
`VIBE_HOME` and `VIBE_TOKEN_STORE=file`.

The streaming stdout is NDJSON. Each row has `type` (`message`, `reasoning`, `effect`),
`role` (`user`, `assistant`, or `null`), `sessionId`, `turnId` and `content`.

`--output-dir <OUT_DIR>` writes `export.json` on every exit, with:

- `schema_version`: `1`
- `vibe_version`: `3.2.7`
- `session_id`: the session UUID
- `outcome`: `finished` (exit 0); `usage_error` or `config_error` (exit 1);
  `infrastructure_failure` (exit 2); `turn_limit`, `token_limit`, `price_limit`,
  `deadline`, `terminated`, `length` or `refusal` (exit 3); `aborted` (exit 4)
- `steps`: integer
- `stop_reason`: string or null
- `error`: `{"message": ..., "code": ...}` or null
- `warnings`: array
- `config.active_model`: the served model id (also carried in `session/meta.json` as `model`)
- `usage`: `{"input_tokens", "output_tokens", "cached_input_tokens", "total_tokens"}`
- `cost_usd`: a float; a subscription turn reports `0.0`, which Brokkr records as cost not
  reported, while a positive value is recorded as USD.

An unknown model exits 1 and writes `outcome: "usage_error"` in `export.json`.

### Credential and config staging

The driver refuses before launch when neither `MISTRAL_API_KEY` nor the operator's
`~/.vibe/oidc_tokens.json` is present. Credential staging copies only
`auth_mechanism.json`, `oidc_tokens.json` and `model_catalog_cache.json`, each mode `0600`,
from the operator's `~/.vibe` into a private `VIBE_HOME`; it never symlinks or shares
`~/.vibe`. `VIBE_HOME/config.toml` always carries these strict isolation defaults:

```toml
enable_telemetry = false
enable_auto_update = false
enable_update_checks = false
enable_otel = false
enable_subagents = false
enable_connectors = false
enable_background_processes = false
```

Measured live on Linux on 2026-12-22, `vibe 3.2.7` writes `~/.vibe/oidc_tokens.json` as a
versioned envelope (`{"version": 1, "entries": {"cli-oidc:v1:tokens": "<json-string>"}}`)
whose `entries` values are JSON-encoded strings carrying `access_token`, `refresh_token`,
`id_token`, `subject`, `session_id` and nested `tenant` fields. The driver accepts both this
envelope and legacy flat objects carrying a non-empty `access_token` or `refresh_token`,
decodes embedded `entries` strings losslessly to mask both the outer string leaf and every
inner string leaf (unescaped), and refuses duplicate JSON members at either outer or inner
level while preserving all collected masks.

`oidc_tokens.json` contents and `MISTRAL_API_KEY` never enter transcripts, errors or
stdout/stderr: the driver registers them with Brokkr's masking helpers.

Vibe writes read-only `0555` files under
`VIBE_HOME/logs/session/plugins/packages/...`. The driver makes directories and files user
writable before removing the ephemeral `VIBE_HOME` so teardown never fails with `EACCES`.

An OIDC-backed seat requires boxed hands. Vibe's native unboxed read tools could read
`VIBE_HOME/oidc_tokens.json`, so the driver refuses an OIDC launch without boxed hands
before staging any credential. An unboxed seat requires `MISTRAL_API_KEY`.

### Level 2: session continuity

Vibe accepts `--resume <UUID>`. This was verified live: Turn 2 remembered Turn 1's reply on
the exact engine-chosen UUID, and its export reported `cached_input_tokens: 512`. The cold
launch passes `--session-id <UUID>`; a rejoin passes `--resume <UUID>` and both the stream
rows and `export.json` carry that same UUID.

The driver keeps its private `VIBE_HOME` in the site's keyed seat directory when the engine
assigns a kept session home. The recorded `vibe-session` root names the UUID, and the
retained transcript address points at the kept `VIBE_HOME` so the next visit can reopen the
same store. Level 2 is measured for the unboxed work seat; boxed rejoin and macOS are not
measured.

### Level 3: boxed hands

For boxed hands, the private `VIBE_HOME/config.toml` adds:

```toml
enable_mcp = true
enabled_tools = ["brokkr*"]

[[mcp_servers]]
name = "brokkr"
transport = "stdio"
command = "<brokkr_exe>"
args = ["hands", "serve", ...]
```

The launch also passes `--auto-approve --enabled-tools 'brokkr*'`.

Measured live on `vibe 3.2.7`: `brokkr hands serve` connected over stdio MCP, Vibe invoked
`mcp_brokkr.workspace` inside Brokkr's bwrap box, and native `file_system.bash` was denied
by Vibe's approval policy even with `--auto-approve`. Vibe's internal `run_typescript`
sandbox exposed no `process`, `require`, `Bun`, `Deno` or working `fetch`: a canary file
inside `VIBE_HOME` was unreachable and 0 bytes leaked.

## Models and thinking levels

All three aliases are provisional. The driver checks each model's measured effort list
before launch.

| Alias | Served model id | Efforts |
| --- | --- | --- |
| `vibe-mistral-large-4` | `mistral-large-4-0` | `low`, `medium`, `high` |
| `vibe-mistral-5-flash` | `mistral-5-0-flash` | `off`, `low`, `medium`, `high` |
| `vibe-mistral-5-nano` | `mistral-5-0-nano` | `off`, `low`, `high`, `max` |

On `mistral-large-4-0`, `--thinking max` returns HTTP 400 with `code: "3051"`. On
`mistral-5-0-nano`, `--thinking medium` is refused with HTTP 400 and the same
`code: "3051"`, while `off`, `low`, `high` and `max` are admitted. The driver refuses
every level outside the model's list before launch.
`config.active_model` in `export.json` is checked against the requested pin, and a
different served model refuses the turn.

## Not measured on 3.2.7

macOS; boxed rejoin; a live `vibe` invocation through the engine with a real account in the
lab; Store reach and process reach through the real box beyond the `run_typescript` canary;
and Vibe's own native web tools under an unboxed seat.
