# Pi 1.10.0 kept sessions on Linux

The [sanitized captures](pi-cli-1-10/) from 2026-12-29 use a local model
endpoint and an MCP sentinel. No provider API spend was incurred.
[version.txt](pi-cli-1-10/version.txt) records `1.10.0`. Each turn has a
command, NDJSON stdout, stderr and exit status. All six recorded turns exited zero.

## Boxed cold and warm turns

[boxed-cold.cmd](pi-cli-1-10/boxed-cold.cmd) and
[boxed-rejoin.cmd](pi-cli-1-10/boxed-rejoin.cmd) select one kept
`--session-dir` and the same UUID with `--session-id`. Each uses a fresh
`--agent-dir` with a direct-exposure `brokkr` server in `mcp.json`.
Both enable `-e builtin:mcp --no-builtin-tools` alongside `--no-approve`,
`--no-extensions`, `--no-skills`, `--no-prompt-templates`, `--no-themes`
and `--offline`. Hostile project entries in `.mcp.json` and
`.pi/mcp.json` never started. The [cold](pi-cli-1-10/boxed-cold.starts)
and [warm](pi-cli-1-10/boxed-rejoin.starts) logs each show only
`pi-engine` starting, listing tools, handling one `workspace` call and exiting.

The [request summary](pi-cli-1-10/boxed-rejoin-requests.summary.json)
shows only `mcp__brokkr__workspace` on all four requests. Message counts
rise from 2 to 4 to 6 to 8. The last two requests include both user turns.
The [session file](pi-cli-1-10/boxed-rejoin.session.jsonl) appends both
turns under one version 3 header. The ID, timestamp and working directory
match both streams. Only the cold launch warns about creating the ID.

| Stream | Tool evidence | Assistant usage on stdout |
| --- | --- | --- |
| [Cold](pi-cli-1-10/boxed-cold.ndjson) | System `toolsAdded` names the workspace tool. The first call returns the turn 1 reply. | 220 input, 35 output |
| [Rejoin](pi-cli-1-10/boxed-rejoin.ndjson) | No repeated system message. The assistant requests the workspace tool and pi starts and completes it. | 440 input, 35 output, all from turn 2 |

In [boxed-rejoin-bad-mcp](pi-cli-1-10/boxed-rejoin-bad-mcp.ndjson) the
server fails to spawn. Pi removes the workspace tool with `toolsRemoved`,
offers no tools and still produces an answer with empty stderr and exit
zero. Brokkr refuses that stream. A boxed cold turn needs the exact
declaration. A warm turn without a declaration must show the expected
workspace execution before an answer can count. A foreign tool request,
start or completion refuses either turn.

## Boxed rejoin by exact file path

The separate [boxed-rejoin-by-path command](pi-cli-1-10/boxed-rejoin-by-path.cmd)
selects the kept file with `--session <file>` and omits both
`--session-id` and `--session-dir`. It keeps `-e builtin:mcp`,
`--no-builtin-tools` and the other isolation flags above. The driver
also supplies the file's parent with `--session-dir`.

The [four POSTs](pi-cli-1-10/boxed-rejoin-by-path-requests.summary.json)
offer only `mcp__brokkr__workspace`. The user count rises from one to two
on the third request. The [start log](pi-cli-1-10/boxed-rejoin-by-path.starts)
shows only `pi-engine`, which handles one `workspace` call with
`{"note": "bypath_turn2"}`. No hostile server starts.

The [warm stream](pi-cli-1-10/boxed-rejoin-by-path.ndjson) opens with a
version 3 header whose UUID and timestamp match the selected filename.
Its working directory is `/lab/pi/ws`. Without repeating a system
declaration, pi requests, starts and completes the workspace call and
answers `BYPATH-OK-TURN-2`. The two assistant messages total 440 input
and 35 output tokens. [Stderr](pi-cli-1-10/boxed-rejoin-by-path.stderr)
is empty and the [exit status](pi-cli-1-10/boxed-rejoin-by-path.exit) is zero.

## Unboxed parity

[unboxed-cold](pi-cli-1-10/unboxed-cold.ndjson) and
[unboxed-rejoin](pi-cli-1-10/unboxed-rejoin.ndjson) select a separate
directory and UUID with `--no-mcp --tools read,bash,edit,write`.
They repeat the same version 3 header. The cold assistant reports 80
input and 10 output tokens. Warm stdout carries only the new answer and
its 160 input and 10 output tokens.

## Limits of the measurement

The UUID and exact-file runs use a single working directory. See
[the earlier path and working-directory controls](pi-cli-1-9.md).
The unboxed controls do not exercise Brokkr's Bash gate. These runs
do not measure the production namespace, store or process access,
network isolation, macOS, live model behavior or Google AI Ultra auth.
The CLI tests replay the boxed events with fixture credentials for Ultra.
