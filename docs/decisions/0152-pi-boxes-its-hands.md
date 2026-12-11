# 0152 — pi boxes its hands

Status: proposed
Date: 2026-12-10
Built: built

## Context

The [pi 1.9.0 record](../evidence/adapters/pi-cli-1-9.md#level-3-boxed-hands)
shows that a private agent directory can supply one MCP server with
direct exposure while the built-in tools are disabled. pi can also
exit zero and answer after the server silently failed to start.

## Rulings

1. Under decision 0075 ruling 4 and decisions 0043 and 0046, a provisional
   pi seat in a listed office may use a site's boxed hands. The driver
   binds the engine's workspace server to the sealed box and supplies
   the standard hands paragraph. Its private agent directory names only
   that server with direct exposure.
2. Keep `--no-approve` and the private directory on every launch.
   The boxed launch enables only the built-in MCP extension and
   disables native tools. For that launch the engine sets
   `PI_CODING_AGENT_DIR` to the same directory as `--agent-dir`, after
   applying the seat's environment bindings. An authored `--allow-bash`
   grant is refused for a boxed launch. The unboxed launch keeps decision
   0151's argv and gate. Both launch with `--no-session`.
3. Require a completed system message declaring exactly the engine
   workspace tool before any boxed answer or tool checkpoint counts.
   Refuse a missing, malformed or different declaration. Level 1 still
   treats system messages as informational. A later `isError` result is a tool error. An answer can stand when the
   turn otherwise meets decision 0151 ruling 4.
4. The example adapter declares the Linux cold and replacement
   isolation measured by the L3 sentinel and capture proxy. File,
   network and process reach through the production box, macOS and
   boxed rejoin remain unmeasured. The isolation runs exercise
   `--agent-dir` in a clean environment without the shipped launch's
   `--offline`. The record measures direct exposure for the lab sentinel.
   The adapter declares brokered capability carriage unsupported, so the
   compiler refuses required brokered capabilities and drops wanted ones.
5. The crate-public API stays unchanged. Within `brokkr-drivers`,
   `adapters::mcp::pi_hands` is available to the pi driver and
   `adapters::mcp::written` widens from parent-module to crate
   visibility so the driver can use the shared MCP document writer.
