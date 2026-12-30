# 0184 — Grok Build boxes its hands

Status: proposed
Date: 2026-12-25
Built: built
Amends: 0172

## Context

The [Grok Build 1.0.106 record](../evidence/adapters/grok-build-1-0.md)
(MCP isolation and Level 3) shows that Grok Build carries an engine MCP
server only through a per-run `--agent <file>` whose frontmatter lists
`mcpServers` as a list of `{name, command, args, env}` objects; an
`mcp_servers` entry in `GROK_CONFIG` is dropped. With
`--tools search_tool,use_tool` and `--allow 'MCPTool(<server>__*)'` in
default permission mode, the model sees only `search_tool` and `use_tool`
in `tool_definitions.json`, reaches the engine's workspace tool as
`<server>__<tool>`, and cannot call native tools directly or through
`use_tool`.

Grok Build does not fail closed in two places: an empty or unknown
`--tools` list fails open, and an MCP server that fails to start still
exits zero with empty stderr while `events.jsonl` records
`mcp_server_failed`. Under decision 0115, the driver holds both closed.

## Rulings

1. Under decision 0075 ruling 4 and decisions 0043 and 0046, a provisional
   Grok Build seat in a listed office may use a site's boxed hands. The
   driver binds the engine's `brokkr hands serve` server through
   `adapters::mcp::boxed_hands` and writes a per-run `--agent` file with
   `mcpServers` listing only `brokkr`. A boxing site that seals an empty
   server set, or an unsealed `hands: boxed` input, receives `NotSealed`.
   Brokered capability servers remain unsupported.
2. A boxed launch keeps the fresh private HOME with only the symlinked
   account credential (no PreToolUse hook in `config.toml`), drops
   `--always-approve`, and adds `--agent <file>`, `--tools search_tool,use_tool`,
   and `--allow MCPTool(brokkr__*)`. An authored `--allow-bash` grant is
   refused before spawn. Resume remains unsupported for both unboxed and
   boxed seats.
3. The hands prompt names `brokkr__workspace` and directs the seat to
   discover it with `search_tool` and invoke it through `use_tool`.
4. The stream decoder and session-history verifier use a closed boxed tool
   surface admitting only `search_tool` and `use_tool` (no native tools
   or dedicated tool wrappers). Every `use_tool` call must target
   `brokkr__workspace` with a JSON object `tool_input` (refusing
   `tool_input_file` and `file`), and any completed `use_tool` success
   must report `type: "MCP"`, `server_name: "brokkr"`, and
   `tool_name: "workspace"`. Any other tool call is refused before
   emitting a checkpoint.
5. Before accepting a boxed turn's result, the driver verifies the
   session directory's canonical `events.jsonl` and `tool_definitions.json`
   alongside `chat_history.jsonl`. It refuses any turn whose `events.jsonl`
   is missing, unreadable, redirected, records `mcp_server_failed` (or a
   non-zero `failed` count in `mcp_init_completed`), resolves or connects
   any server other than `brokkr` with `["workspace"]`, or lacks a clean
   `mcp_server_connected` and `mcp_init_completed`; and any turn whose
   `tool_definitions.json` is missing, unreadable, redirected, or does not
   offer the exact two-tool set `["search_tool", "use_tool"]`.
6. The example adapter (`docs/examples/adapters/grok.json`) declares
   `"hands": {"workspace": []}` and the Linux cold and replacement boxed
   isolation shapes measured on Grok Build 1.0.106. File, store and
   process reach through the production box, macOS, and a server dying
   mid-turn remain unmeasured. The workspace tool catalog in `grok/rows.rs`
   moves into `grok/tools.rs` and the boxed surface and verification live
   in `grok/boxed.rs`, keeping every module under the production ceiling.

## Addendum — 2026-12-29, boxed rejoin (#1828)

Amend rulings 2, 5 and 6. Decision 0182 covers native and boxed kept
turns. Every boxed launch, including a cold fallback, keeps the two-tool
gateway, a fresh per-turn agent and no native hook. Verify the saved event
prefix before and after rejoin. Require a clean connection and initialization
in the appended events alone and recheck the exact two tool names each
turn. A failed warm verification retracts the root.

[Linux evidence](../evidence/adapters/grok-build-1-0.md#level-23-boxed-rejoin-2026-12-29)
