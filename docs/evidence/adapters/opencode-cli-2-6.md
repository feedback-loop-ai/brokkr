# OpenCode 2.6.4 kept sessions on Linux

The [sanitized recordings](opencode-cli-2-6/) cover work seats with
namespace hands and without hands on 2026-12-29 (#1825). The
[version banner](opencode-cli-2-6/version.txt) reads `opencode v2.6.4`.
A local endpoint served `deepseek/deepseek-flash#high` with no API spend.
The stream's cost fields are OpenCode estimates. Each command has a
`.cmd`, `.exit` and `.stderr` record. All seven commands exited zero.

## Boxed cold and rejoin

Both visits used a private `OPENCODE_DB`, `--standalone`, `--print-logs`,
`OPENCODE_DISABLE_PROJECT_CONFIG=1` and
`OPENCODE_DISABLE_DEFAULT_PLUGINS=1`. The permission block denied `*`
before allowing `brokkr_workspace`. The only configured server was
`mcp.brokkr`. The [cold](opencode-cli-2-6/boxed-cold.starts) and
[rejoin](opencode-cli-2-6/boxed-rejoin.starts) start logs each show
`oc-engine` listing tools and receiving one `workspace` call. Neither
planted server in `.mcp.json` or `.opencode/opencode.json` started.

The [second command](opencode-cli-2-6/boxed-rejoin.cmd) passed the first
turn's session ID with `-s`. The [request summary](opencode-cli-2-6/boxed-rejoin-requests.summary.json)
shows 2, 4, 6 and 8 messages on successive work requests. Only
`brokkr_workspace` was offered. The separate title request offered no
tools. Each [cold](opencode-cli-2-6/boxed-cold.ndjson) and
[resumed](opencode-cli-2-6/boxed-rejoin.ndjson) stream reports its own
usage in two `step_finish` rows ending in `tool-calls` and `stop`.

The [standalone export](opencode-cli-2-6/boxed-rejoin-export.json) names
the same ID, directory and model with variant `high` in `info`. The eight
`messages` include both user turns, their assistant tool calls and final
answers, and two successful idle rows. The driver checks the live export
against the retained message digests before running, then requires the
same prefix and the streamed final assistant ID in the appended turn.

With the server command missing, the [failure log](opencode-cli-2-6/boxed-rejoin-bad-mcp.stderr)
reports `message="mcp connect failed" server=brokkr` despite exit zero.
The driver refuses this diagnostic and any completed call to another
tool on either visit (decision 0115).

## Unboxed comparison and limits

[Unboxed cold](opencode-cli-2-6/unboxed-cold.ndjson) and
[unboxed rejoin](opencode-cli-2-6/unboxed-rejoin.ndjson) share a session ID
and report usage separately with the same model pin. The retained export
and request summary above cover the boxed pair. See the [earlier isolation
controls](opencode-cli-2-5.md#mcp-isolation-si2) for the unboxed sentinels.
The recordings use a workspace sentinel. They do not measure real box
access to stores or processes, macOS, or live Google AI Ultra rejoin.
