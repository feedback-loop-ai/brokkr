# 0158 — pi boxes its hands

Status: accepted — operator ruled in chat 2026-12-12
Date: 2026-12-10
Built: built

The version guard from decision 0149 probes with the boxed launch's staged agent configuration.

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
   that server with direct exposure. A boxing site that seals an empty
   server set receives `NotSealed`. Level 1 served that site unboxed.
2. Keep `--no-approve` and the private directory on every launch.
   The boxed launch enables only the built-in MCP extension and
   disables native tools. On every launch the engine sets
   `PI_CODING_AGENT_DIR` to the same directory as `--agent-dir`, after
   applying the seat's environment bindings. An authored `--allow-bash`
   grant is refused for a boxed launch. Only the unboxed launch uses the
   Bash gate and kept store of decision 0157. Boxed turns use
   `--no-session`, publish no transcript or root, and refuse a rejoin
   offer before opening a kept store. Every launch stages its agent
   directory in owner-only host temporary storage outside the seat's
   paths. The version probe uses the same working directory, bound
   environment and isolation flags as the launch. A standalone visit
   without a retained home uses `--no-session`.
3. Require a completed system message declaring exactly the engine
   workspace tool before any boxed answer or tool checkpoint counts.
   Refuse a missing, malformed or different declaration, and any tool
   start whose name differs from the declared hands tool. Unboxed turns treat system
   messages as informational. A later `isError` result is a tool error.
   An answer can stand when the turn meets decision 0151 ruling 4.
4. The example adapter declares the Linux cold and replacement
   isolation measured by the L3 sentinel and capture proxy. File,
   network and process reach through the production box and macOS remain
   unmeasured. The iso-24 and iso-25 lab turns measured sentinel
   isolation with a session, and the iso-25 rejoin emits no completed
   system message. They do not prove the engine's per-turn hands check
   on a boxed rejoin. The isolation runs exercise
   `--agent-dir` in a clean environment without the shipped launch's
   `--offline`. The record measures direct exposure for the lab sentinel.
   The adapter declares brokered capability carriage unsupported, so the
   compiler refuses required brokered capabilities and drops wanted ones.
5. The crate-public API stays unchanged. Within `brokkr-drivers`,
   `adapters::mcp::boxed_hands` serves both boxed drivers.
   `adapters::mcp::private_config_dir` creates their private directories
   and `adapters::mcp::written` writes the shared MCP document.

## Proposed addendum — 2026-12-29, boxed kept sessions (#1827)

Status: proposed

The [Linux pi 1.10.0 captures](../evidence/adapters/pi-cli-1-10.md)
extend decisions 0157 and 0161 to boxed work sites. Amend rulings 2–4.
Both unboxed and namespace-boxed rejoin require exactly 1.10.0 and
their own measured, sealed shape. Bind the hands standing to the kept
header. Decline a changed or unreadable identity and start cold under
the current restrictions. Keep the exact file and header checks.
Only the session store persists. Each turn stages its own agent
directory, MCP configuration and any Ultra credential (decision 0166).
Probes and visits without an engine home use `--no-session`.

Pi omits an unchanged tool declaration on rejoin. The recorded warm
turn requests and executes the workspace tool, while a failed server
produces a removal and exit zero. Require the exact declaration on cold
turns. On a confirmed rejoin without a declaration, require a workspace
start before accepting an answer or completion. Refuse missing evidence,
a changed declaration or any foreign tool request, start or completion.
A refused rejoin retracts its root under decision 0157. The boxed replay
tests and the CLI's standard and Ultra launches exercise these rules.
