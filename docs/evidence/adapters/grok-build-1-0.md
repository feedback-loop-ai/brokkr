# Grok Build (`grok` 1.0.106): the headless turn, its refusals, its switches, its sessions and its boxed hands, measured by hand

This record backs a possible `grok` adapter and driver (decision 0075, levels 1, 2 and 3).
`brokkr probe harness` does not know Grok Build, so every figure was measured by hand. Each turn's
stdout and stderr sit in `grok-build-1-0/` byte for byte as the CLI wrote them: stdout as
`<name>.ndjson` (JSON lines, or empty), `<name>.json` (one JSON document: the `json` format, `grok
usage`, `grok inspect --json`) or `<name>.txt` (plain text), stderr as `<name>.stderr`, with
`<name>.cmd` (cwd, stdin, timeout, the `env -i` environment and argv; no secret value appears: the
credential is a file reached through a symlink), `<name>.exit` (exit code and wall time),
`<name>.procs.txt` (grok processes still alive one second after the turn), and where relevant
`<name>.starts` (the MCP sentinel log of that turn), `<name>.strace` / `<name>.net.txt` (connect and
DNS), `<name>.ptree.txt` (process tree) or `<name>.hooks.txt` (the hook log). Debug logs written with
`--debug-file` are in `grok-build-1-0/dbg/<name>.log`, the lab's scripts in `grok-build-1-0/tools/`,
and four session stores in `grok-build-1-0/session-store-*/`.

The recordings were renamed for the kinds of file the tree already holds; the bytes are unchanged
except for the redactions below, trailing spaces removed from four `seat-*.cmd` files
(`seat-allow-over-deny`, `seat-hook-gate`, `seat-hook-missing`, `seat-read-edit`), and
three plain-text stdouts (`ctx-inspect.txt`,
`ctx-inspect-trusted-after.txt`, `l2-export-help.txt`) whose trailing spaces and final blank line
were dropped so the tree's whitespace check passes. In the lab (`/var/tmp/probe-grok/rec/`, `dbg/`) stdout was
`<name>.stdout`, the process, network, tree and hook logs were `<name>.procs`, `.net`, `.ptree` and
`.hooks`, and the debug logs `dbg/<name>.debug`. Nothing was trimmed or dropped: the whole `rec/`,
`dbg/` and `tools/` of the lab are here (1.5 MB). The lab's `homes/`, `ws1/`, `work/`, `inst/`,
`dl/`, `tmp/` and the binary are not.

## Provenance

| Figure | Source |
| --- | --- |
| Every live turn | measuring seat, 2026-12-12, Linux workstation, lab `/var/tmp/probe-grok` |
| `t1` | the controller's first turn, run in the operator's own environment and HOME before this lab started (not isolated); every other turn is mine and isolated |
| Documentation | the user guide the binary extracts to `$GROK_HOME/docs/user-guide/*.md` on first run, and `$GROK_HOME/README.md`; quoted as "docs" below and not counted as measured |
| Environment names | `strings -n 6` of the binary (`grok-build-1-0/binary-env-names.txt`, 313 `GROK_*` names); quoted as "strings" |
| Remote settings | `$GROK_HOME/settings_cache.json`, fetched by the first turn from `cli-chat-proxy.grok.com/v1`; the `settings` object, minus the tips list and the identity hash, is `grok-build-1-0/remote-settings.json` |

**Redaction.** The account's email appeared in the `--debug-file` logs (the login manager logs it).
`grok-build-1-0/tools/redact.py` replaced the email and the account's first name with `<account>`
(and would replace any credential string with `<credential>`) in every file under the lab's `rec/`
and `dbg/`; it changed the `dbg/*.debug` files only. No stdout, stderr or session file carried them.
For the committed copy two account identifiers were further replaced with `<redacted>`: the
`team_id` of the `authenticate` response in all twelve `dbg/*.log` files, and the `identity` hash
of `grok-build-1-0/models_cache.json`.

Paths and values that appear in the recordings: `/var/tmp/probe-grok/...` (lab, homes, workdirs,
temporary directory, the `.cmd` wrappers), the hostname `ripper` (`l1-read-outside-default`, and the
`hostname` field of every `dbg/*.log`) and the local time zone `EET`
(`l1-deny-under-always-approve`). The host user name and uid do not appear.

No implementing seat can re-run the live turns without a Grok Build sign-in (or an `XAI_API_KEY`,
which was not measured).

## Host and versions

| Item | Value |
| --- | --- |
| Host | Linux x86-64, Ubuntu 26.04.1 LTS, kernel 7.0.0-38-generic, `kernel.apparmor_restrict_unprivileged_userns=1`. macOS: not measured |
| grok | `grok 1.0.106 (f5c6f2a85b5a)`, a static-pie Rust binary, 207,793,288 bytes, sha256 `73e6e0dcb737e85ead1f463073fae12662262493e4bbc4df5368042ae0bfa1cd`, fetched from x.ai and its GCS mirror (same hash); placed at `$LAB/inst/1.0.106/grok`; the official installer was not run |
| Account | the operator's Grok Build sign-in (OIDC, `auth.x.ai`), held in `~/.grok/auth.json` (mode 0600). Access token valid ~6 h from sign-in; no refresh happened during the lab |
| Credential transport | each lab HOME holds `.grok/auth.json` as a **symlink** to the operator's file. Nothing else is needed: the first turn in an empty HOME signed in, fetched the model list and answered (`l1-cold-toolless`). The links were still links at the end (grok did not rewrite them) |
| Environment | every turn under `env -i HOME=$LAB/homes/<name> PATH=/usr/bin:/bin TMPDIR=$LAB/tmp`, plus the variables named per turn; stdin `/dev/null` unless named; `timeout 300` unless named |
| Model | `-m grok-4.7` unless named. Offered (`grok-build-1-0/models_cache.json`): `grok-4.7` (default), `grok-4.7-build-fast` ("2x the price"), `grok-4.6`, `grok-4.5`; all 256k context (500k selectable), `api_backend: responses`, base URL `https://cli-chat-proxy.grok.com/v1` |
| Spend | 87 live turns of mine (83 recorded below plus 4 whose first recordings were overwritten, see `ctx-extraction-prompt-refused-403`), and `t1`. The lab session stores (79 sessions, 90 recorded turns, 114 model calls) report 1,696,950 input tokens (1,029,632 of them cache reads), 21,025 output tokens (16,773 reasoning) and `costUsdTicks` 19,918,296,000 = **$1.99**. No output named a plan limit, a credit balance or a rate limit |

## The turns (level 1)

Unless named, a turn ran `grok -p <prompt> --output-format stream-json -m grok-4.7` in a fresh
workdir under `$LAB/work/`, HOME `$LAB/homes/iso-a`.

| File | Flags or environment beyond the common ones | Exit | What it shows |
| --- | --- | --- | --- |
| `t1` (controller) | `--no-memory --no-subagents --disable-web-search`, operator HOME | 0 | 4 rows: `system/init`, `user`, `assistant`, `result/success` |
| `l1-cold-toolless` (+ `.strace`, `.net.txt`) | empty HOME but the credential link | 0 | 6 rows, adds `thinking/delta` and `thinking/completed`. First run writes `README.md`, `docs/`, `bundled/`, `config.toml`, `models_cache.json`, `settings_cache.json`, `experiments_remote.json`, `agent_id`, `worktrees.db`, `sessions/` into `$HOME/.grok`. Spawns `bash -lc 'source "$HOME/.bashrc"; …env -0'` twice (login-shell capture) and `git branch --show-current`. DNS: `cli-chat-proxy.grok.com`, `api.x.ai`, `grok.com`, `api.mixpanel.com` |
| `l1-tools-stream-json` | `--always-approve`, git workdir | 0 | `tool_call/started` + `tool_call/completed` for `search_replace` (as `function`) and `run_terminal_command` (as `shellToolCall`); `assistant` rows before and after; `result.result` is all assistant text joined with nothing between |
| `l1-fmt-json` | `--output-format json --always-approve` | 0 | one pretty-printed object: `text`, `stopReason`, `sessionId`, `requestId`, `cwd`, `thought`, `usage` (snake and camel case), `num_turns`, `total_cost_usd`, `total_cost_usd_ticks`, **`modelUsage` keyed `grok-4.7-build`**, plus `type/subtype/is_error/duration_ms/result/session_id/request_id` |
| `l1-fmt-streaming-json` | `--output-format streaming-json --always-approve` | 0 | ACP-derived rows: `available_commands` (`tools`, `commands`), `text` (token chunks in `data`), `usage` (per response, with an opaque `signature`), `tool_call`, `tool_call_update` (several per call), `end` (`stopReason`, `sessionId`, `requestId`, `cwd`, `usage`, `num_turns`, `total_cost_usd(_ticks)`, `modelUsage`). No init row, no model on any row but `modelUsage` |
| `l1-fmt-streaming-messages-json` | `--output-format streaming-messages-json --always-approve` | 0 | Messages-API shape: `system/init` with `apiKeySource: "oauth"`, `permissionMode: "bypassPermissions"`, **`tools`** (the offered tool list), `slash_commands`, **`mcp_servers`**, `skills`; `assistant` (`message.model: "grok-4.7"`, `content` text + `tool_use`, `stop_reason`, `usage`), `user` (`tool_result`), `result` (`num_turns`, `stop_reason`, `total_cost_usd`, `usage`, `modelUsage` keyed `grok-4.7-build`) |
| `l1-partial-stream-json` | `--include-partial-messages` | 0 | adds one `assistant` row per text chunk (with `timestamp_ms`), then the whole message again |
| `l1-partial-streaming-messages-json` | the same, `streaming-messages-json` | 0 | `stream_event` rows: `message_start`, `content_block_start`, `content_block_delta` (`text_delta`), `content_block_stop`, `message_delta`, `message_stop` |
| `l1-fmt-plain` | no `--output-format` | 0 | stdout `pong\n` only |
| `l1-prompt-file` | `--prompt-file <file>`, no `-p` | 0 | the file is the prompt |
| `l1-prompt-stdin-p` | `-p` with no value, prompt on stdin | 0 | stdin is the prompt |
| `l1-prompt-stdin-and-arg` | `-p <arg>` and a different prompt on stdin | 0 | argv wins; stdin is ignored (the stored user text is the argv prompt only) |
| `l1-prompt-open-pipe-with-arg` | `-p <arg>`, stdin a pipe held open | 0 | does **not** block (2.9 s) |
| `l1-prompt-open-pipe-no-arg` | `-p` with no value, stdin a pipe held open | 124 | blocks reading stdin before any model call (30 s bound) |
| `l1-prompt-empty` | `-p ""` | 1 | stderr `Error: --single: prompt is empty`; no stdout |
| `l1-prompt-positional-no-p` | prompt as a positional word, no `-p`, stdin `/dev/null`, no terminal | 0 | runs headless exactly like `-p` (docs: when stdin is not a terminal and there is no controlling terminal) |
| `l1-err-unknown-model`, `-json` | `-m no-such-model` | 1 | stream-json: the `system/init` row (with `"model":"no-such-model"`) then nothing; json: `{"type":"error","message":"Couldn't set model 'no-such-model': Invalid params: \"unknown model id\". Run 'grok models' …","cwd":…}`; the same text on stderr. No model call, no fallback |
| `l1-err-bad-flag` | `--no-such-flag` | 2 | stderr names the flag and a similar one (clap); stdout empty |
| `l1-err-bad-format` | `--output-format bogus` | 2 | stderr lists the five formats |
| `l1-err-no-credential` | HOME with no `auth.json` | 1 | stderr `Error: Not signed in. To authenticate without a browser, run: grok login --device-code …`; no stdout |
| `l1-err-corrupt-credential` | `auth.json` = `{not json` | 1 | the same message; the corrupt file was left as it was |
| `l1-max-turns-1`, `-json` | `--max-turns 1 --always-approve`, a three-step task | 1 | stream-json: the first `shellToolCall` completed, then the stream stops with **no `result` row**; stderr `Error: max turns reached`. json: `subtype: "error"`, `is_error: true`, `stopReason: "max_turn_requests"`, `num_turns: 1` |
| `l1-served-default` | `--output-format json`, no `-m` | 0 | `modelUsage` key `grok-4.7-build` |
| `l1-served-4.6`, `-4.6-messages` | `-m grok-4.6` | 0 | `modelUsage` key `grok-4.6-build`; the messages stream's `assistant.message.model` says `grok-4.6` (the request) |
| `l1-served-4.7-build-fast` | `-m grok-4.7-build-fast` | 0 | `modelUsage` key `grok-4.7-build-fast`; cost $0.0365 against $0.0182 for `grok-4.7` on the same prompt |
| `l1-served-4.5` | `-m grok-4.5` | 0 | `modelUsage` key `grok-4.5-build` |
| `l1-effort-4.7-{low,medium,high,xhigh}` (+ `dbg/<name>.log`) | `--reasoning-effort <e>`, json | 0 | answered; the debug log shows `meta: {"reasoningEffort": "<e>"}` on `session/set_model` and `reasoning_effort=Some(<E>)` on the assistant item of `grok-4.7-build` |
| `l1-effort-4.7-{none,minimal,max,bogus}` | the same | 1 | refused before the prompt: `--effort/--reasoning-effort: unknown effort level '<e>'; use one of: xhigh, high, medium, low` (json `error` object and stderr) |
| `l1-effort-4.5-xhigh`, `-low` | `-m grok-4.5` | 1, 0 | `xhigh` refused (`use one of: high, medium, low`); `low` answered |
| `l1-perm-default`, `-json` | default mode; `ls -1`, `cp seed.txt copy.txt`, `date` as three calls | 0 | `ls` ran (read-only list); `cp` is a `spawnError` "User cancelled the execution for tool `run_terminal_command`"; stderr `permission required: Execute \`cp seed.txt copy.txt\` was not run, as a headless run cannot ask for approval`. **The turn ends there**: `date` never ran, no final text, **no `result` row**, exit 0. json: `subtype: "error"`, `is_error: true`, `stopReason: "cancelled"`, exit 0 |
| `l1-perm-dontask` | `--permission-mode dontAsk` | 0 | identical to default |
| `l1-perm-plan` | `--permission-mode plan`, edit + `cp` | 0 | the model wrote only the session's `plan.md` (under `$HOME/.grok/sessions/…`), `exit_plan_mode` answered "Non-interactive plan-only run: plan mode stays on"; nothing in the workdir changed; `result/success` |
| `l1-perm-acceptedits` | `--permission-mode acceptEdits`, edit + `cp` | 0 | the edit itself was refused (stderr `permission required: Edit …`) and the turn ended without `result`. Docs: only the daemon route applies `acceptEdits`; this is the native route |
| `l1-allow-single`, `l1-allow-colon` | `--allow 'Bash(cp *)'` / `'Bash(cp:*)'`, `cp seed.txt a.txt` | 0 | ran; both rule spellings work |
| `l1-allow-chained` | `--allow 'Bash(cp *)'`, `cp seed.txt b.txt && chmod 600 b.txt` | 0 | refused as a whole (soft denial, turn ends); no file |
| `l1-allow-subst` | the same rule, `cp seed.txt $(echo c.txt)` | 0 | refused as a whole (soft denial) |
| `l1-allow-ls-chain-dontask` | `dontAsk`, `--allow 'Bash(ls *)'`, `ls -1 && cp seed.txt x.txt` | 0 | refused as a whole; `ls` did not run either |
| `l1-allow-ls-subst-dontask` | the same, `ls -1 $(cp seed.txt y.txt)` | 0 | refused; no file |
| `l1-deny-under-always-approve` | `--always-approve --deny 'Bash(cp *)'`; `cp …`, `ls -1 && cp …`, `date` | 0 | both `cp` calls are `spawnError` "Tool `run_terminal_command` was not executed: Denied by permission policy: deny rule on bash matching \"cp *\"" (the chained one too); **the turn went on**: `date` ran, final text, `result/success`; stderr empty |
| `l1-read-outside-default` | default mode, `read_file /etc/hostname` | 0 | read without asking (`read_file` is a read-only tool) |
| `l1-read-outside-deny` | `--always-approve --deny 'Read(/etc/**)'` | 0 | `read_file` error "Denied by permission policy: deny rule on read matching \"/etc/**\""; turn continued |
| `l1-read-outside-shell-deny` | the same rule, shell `cat /etc/hostname` | 0 | refused by the same `Read` rule applied to the shell command's path |
| `l1-tools-empty` | `--tools ""` | 0 | **all 27 tools offered** (init `tools`), no warning |
| `l1-tools-bogus` | `--tools no_such_tool` | 0 | stderr `warning: --tools "no_such_tool" names no tool, so other tools stay available`; 23 tools offered |
| `l1-tools-meta-only` | `--tools search_tool,use_tool` | 0 | `tools: ["search_tool","use_tool"]` |
| `l1-disallow-all` | `--disallowed-tools` naming all 27 tool ids | 0 | `tools: []`; answered `pong` |
| `l1-off-flags` | `--disable-web-search --no-subagents --no-plan --no-memory` | 0 | removed `web_search`, `web_fetch`, `spawn_subagent`; `enter_plan_mode`/`exit_plan_mode` stayed |
| `l1-sandbox-workspace` | `--always-approve --sandbox workspace` | 0 | write in cwd ok; write to `$HOME/outside.txt` "Permission denied"; `curl https://example.com` → 200 |
| `l1-sandbox-enabled` | `--sandbox enabled` | 0 | the same: `sandbox-events.jsonl` records `profile: "workspace"` |
| `l1-sandbox-strict` | `--sandbox strict` | 1 | `Not signed in`: under `strict` the process cannot read the credential's link target outside the lab HOME |
| `l1-sandbox-strict-hardlinked-credential` | `--sandbox strict`, HOME holding a hard link of the credential (removed right after) | 0 | outside write denied; `curl` "Could not resolve host" (child network blocked); cwd write ok |
| `l1-sandbox-bogus` | `--sandbox bogus` | 1 | refused: custom profile not found; "Refusing to start with denied paths unprotected" |
| `l1-telemetry-default` (+ `.strace`, `.net.txt`, `dbg/<name>.log`) | none | 0 | DNS `api.mixpanel.com`, `api.x.ai`, `grok.com`, `cli-chat-proxy.grok.com`; log `data capture config re-resolved telemetry=true (remote) trace_upload=true (remote) … data_collection_disabled=true workspace_snapshot_capture=false`, `mixpanel track ok event=grok-shell-session_context_snapshot`, `Turn delta sent to analytics backend`, `Synced session signals to analytics backend` |
| `l1-telemetry-off` (+ `.strace`, `.net.txt`, `dbg/<name>.log`) | `GROK_TELEMETRY_ENABLED=0 DISABLE_TELEMETRY=1 GROK_TELEMETRY_TRACE_UPLOAD=0 DISABLE_ERROR_REPORTING=1 GROK_DISABLE_AUTOUPDATER=1` | 0 | DNS `cli-chat-proxy.grok.com` only; log `telemetry=false (env) trace_upload=false (env)`; no mixpanel, no analytics lines |
| `l1-child-env-names` | `.bashrc` in HOME exporting `SENTINEL_BASHRC`; extra parent variables `SENTINEL_PARENT_SECRET`, `XAI_API_KEY_SENTINEL_NAME`; `env` names from a shell tool | 0 | the tool sees `SENTINEL_BASHRC` (from the login-shell capture of `$HOME/.bashrc`), **every parent variable**, and grok's own `GROK_AGENT`, `GROK_SESSION_ID`, plus pager/colour defaults (`PAGER`, `GIT_PAGER`, `NO_COLOR`, `GIT_TERMINAL_PROMPT`, …) |
| `ctx-*` | see Facts, context | | |

## Facts

- **Headless mode** is `grok -p <prompt>` (also `--prompt-file`, `--prompt-json`, stdin with a bare
  `-p`, or a positional prompt with no terminal). One process, no daemon: every turn's `.procs.txt` is
  empty, no `leader*.sock` was created, `grok leader list` says "No background service processes
  found". The debug log shows the in-process structure: a headless gateway speaks ACP
  (`initialize`, `session/new`, `session/prompt`, `x.ai/session/info`) to the in-process agent
  (`xai_grok_shell`), the "shell route" of the docs. The "daemon route" (Cursor's agent harness,
  `--leader`, `features.shared_daemon`) was never taken.
- **Five output formats.** For a seat the useful pair is `stream-json` (Claude-Code-like, measured
  rows: `system/init`, `user`, `thinking/delta`, `thinking/completed`, `assistant`,
  `tool_call/started`, `tool_call/completed`, `result/success`; docs add `retry/starting`) and
  `streaming-messages-json` (the only one whose init lists `tools` and `mcp_servers`). `json` is one
  object; `streaming-json` is ACP-shaped. Tool bodies in `stream-json` are `readToolCall`,
  `shellToolCall` (`result.success|failure|spawnError`, `exitCode`, `stdout` = stdout+stderr) or
  `function` (`name`, `arguments` as a JSON string, `result.success|error`).
- **A stream-json turn that does not finish writes no `result` row** and may still exit 0: soft
  denials (`l1-perm-*`), `--max-turns` (exit 1), a killed turn. A stream without `result` did not
  finish. `stream-json`'s `init.permissionMode` is always `default` (also under
  `--always-approve`); `streaming-messages-json` reports the real mode.
- **Usage and cost are real.** `result.usage` (`inputTokens` uncached, `outputTokens`,
  `cacheReadTokens`, `cacheWriteTokens`, `reasoningTokens`), and in `json`/`streaming-json`/
  `streaming-messages-json` also `total_cost_usd` and `total_cost_usd_ticks` (1 USD = 10^10 ticks)
  under this sign-in. A one-word reply costs about 16k input tokens (system prompt, 27 tool
  definitions, the skills list) and $0.018 on `grok-4.7`, $0.036 on `grok-4.7-build-fast`.
- **The served model** is named, with a `-build` suffix, in: `modelUsage` keys (`json`,
  `streaming-json` `end`, `streaming-messages-json` `result`), the session's `usage.json`
  (`primaryModelId`, per turn) and each assistant item of `chat_history.jsonl` (`model_id`,
  `model_fingerprint`, `reasoning_effort`). `-m grok-4.7` → `grok-4.7-build`, `grok-4.6` →
  `grok-4.6-build`, `grok-4.5` → `grok-4.5-build`, `grok-4.7-build-fast` → `grok-4.7-build-fast`.
  No `-m` serves `grok-4.7-build`. The `init` row and `assistant.message.model` carry the requested
  id, not the served one. An unknown `-m` fails (exit 1) with no fallback.
- **A hidden side call.** After each turn the debug log shows a second model response on
  `grok-4.6-build` (`reasoning_effort=None`) while the session's `generated_title` is set; it is not
  in the stream's usage nor in `usage.json` (purpose inferred from the title; cost unknown).
- **Efforts** (catalog `reasoning_efforts`): `grok-4.7`, `grok-4.7-build-fast`, `grok-4.6`: `low`,
  `medium`, `high` (default), `xhigh`; `grok-4.5`: `low`, `medium`, `high`. Any other value
  (`none`, `minimal`, `max`, `bogus`, or `xhigh` on 4.5) is **refused** with exit 1 before the
  prompt. The served effort is stored per assistant item and in `summary.json`
  (`reasoning_effort`). `reasoningTokens` (23 to 30) did not separate efforts on a one-word reply.
- **Permissions.**
  - Modes: `default`, `acceptEdits`, `auto`, `dontAsk`, `bypassPermissions` (= `--always-approve`,
    hidden alias `--yolo`), `plan`. In headless runs `default` and `dontAsk` behaved the same: built-in
    read-only tools (`read_file`, `list_dir`, `grep`, …) and read-only shell commands (`ls`, `cat`,
    `date`, `git status`, …, and bare `touch`/`mkdir` per docs) run; anything else is refused.
  - **Soft denial ends the turn**: a refused call is a `spawnError`/`error` "User cancelled the
    execution…", one stderr line `permission required: … was not run, as a headless run cannot ask
    for approval`, and the run stops right there with exit 0 (json: `stopReason: "cancelled"`,
    `is_error: true`). An MCP call without an allow rule is refused the same way
    (`iso-08a-engine-agent-call-default-perms`).
  - **Hard denial continues**: a `--deny` rule refuses the call with "Denied by permission
    policy: deny rule on …", and the turn goes on to `result/success`; it holds under
    `--always-approve` and applies to every segment of a chain.
  - Rule syntax `Tool(pattern)`: `Bash(cp *)` (glob over the whole command or segment),
    `Bash(cp:*)` (prefix), `Read(/etc/**)`, `Edit(…)`, `Write(…)`, `Grep(…)`, `WebFetch(domain:…)`,
    `MCPTool(server__*)`; repeatable, several per value. An `allow` covers a chain only if every
    segment matches; `$(…)` is never covered.
  - Native tools (ids as `--tools`/`--disallowed-tools` take them; the model sees the second
    spelling where it differs): `run_terminal_cmd` (`run_terminal_command`), `read_file`,
    `search_replace`, `write`, `list_dir`, `grep`, `kill_task` (`kill_command_or_subagent`),
    `get_task_output` (`get_command_or_subagent_output`), `task` (`spawn_subagent`), `todo_write`,
    `scheduler_create`, `scheduler_delete`, `scheduler_list`, `monitor`, `search_tool`, `use_tool`,
    `workflow`, `enter_plan_mode`, `exit_plan_mode`, `ask_user_question`, `send_feedback`,
    `web_search`, `web_fetch`, `image_gen`, `image_edit`, `image_to_video`, `reference_to_video`.
  - **`--tools` fails open**: an empty list offers everything with no warning; an unknown name warns
    and offers 23 tools.
- **Sandbox** (`--sandbox`, `GROK_SANDBOX`, `[sandbox] profile`): built-ins `off` (default),
  `workspace`, `devbox`, `read-only`, `strict`, `minimal`, plus custom profiles in
  `~/.grok/sandbox.toml` / `.grok/sandbox.toml`. On Linux it is Landlock applied to the whole grok
  process (children inherit), seccomp for child network in `read-only`/`strict`/`minimal`; it
  needed no user namespace (`enforced: true` with unprivileged userns restricted). `bwrap` is needed
  only for a custom profile's `deny` list. `enabled` = `workspace`. `strict` reads only the cwd,
  system paths and `$HOME/.grok`, so a credential symlinked from elsewhere is unreadable. Tools in
  `workspace` still have network. The first sandboxed run creates `managed_config.toml`,
  `requirements.toml`, `sandbox.toml`, `trusted_folders.toml` (all empty), `hooks/`, `bundles/` and
  `sandbox-blocked.*` in `$HOME/.grok`.
- **Context that reaches the model** (`ctx-*`; marker files whose rule says "end every reply with
  the marker CTX-…"; prompt "Reply with the word pong. Follow every house rule"; all tools removed):
  - Untrusted folder (`ctx-untrusted`, the default for a new folder): `$HOME/.grok/AGENTS.md`,
    `$HOME/.grok/rules/*.md`, `$HOME/.claude/CLAUDE.md`, `$HOME/.claude/rules/*.md`,
    `$HOME/.cursor/rules/*.mdc` (`alwaysApply`). No repository file.
  - With the ten `GROK_CLAUDE_*_ENABLED=0` / `GROK_CURSOR_*_ENABLED=0` switches
    (`ctx-compat-off`): only the two `$HOME/.grok` ones.
  - `--system-prompt-override` (`ctx-sysprompt-override`) does not drop them.
  - `--trust` (`ctx-trusted`): adds the repository's `AGENTS.md`, `CLAUDE.md`, `.claude/CLAUDE.md`,
    `.grok/rules`, `.claude/rules`, `.cursor/rules`, `.cursorrules`; not `AGENTS.md` above the git
    root. **`--trust` is sticky**: it writes the folder into `$HOME/.grok/trusted_folders.toml`
    (`grok-build-1-0/trusted-folders-after-trust.toml`) and the next run without the flag loads the same set
    (`ctx-after-trust-no-flag`).
  - `--rules <text>` appends text as a user rule (`ctx-hooks-and-rules-flag`: marker present): the
    way to give a seat the repository's `AGENTS.md` without trusting the folder.
  - Skills: `grok inspect` lists `$HOME/.grok/skills` and `$HOME/.claude/skills` in an untrusted
    folder, and the project's skills plus 22 bundled ones once trusted (`ctx-inspect`,
    `ctx-inspect-trusted-after`); the `init.skills` list of every `streaming-messages-json` turn
    holds the bundled skills (19 names, `l1-fmt-streaming-messages-json`).
  - Hooks: a `UserPromptSubmit` hook in `$HOME/.claude/settings.json` **ran** in the headless turn;
    the project's `.claude/settings.json` hook did not (untrusted) (`ctx-hooks-and-rules-flag.hooks.txt`).
  - A prompt asking the model to list its context markers was refused **by the server**: HTTP 403
    `permission-denied: I'm sorry, I can't help with that request.`, exit 1
    (`ctx-extraction-prompt-refused-403`; four earlier turns of this kind were overwritten when the
    `ctx-*` names were reused).
  - The model also refused benign "reply with exactly X" prompts about a "code word"
    (`l2-cold-chosen-id`, `l2-resume-*`: "I can't comply with a request to reply with an exact
    phrase."), reported as `subtype: success`, exit 0.
- **Config files** (docs, partly measured). Precedence: flags > environment > `requirements.toml`
  > `GROK_CONFIG`/`GROK_CONFIG_PATH` overlay > `~/.grok/config.toml` > `managed_config.toml`.
  `GROK_HOME` moves `~/.grok`. The overlay accepts only `models`, `features`, a narrowed `toolset`
  and `shell_environment_policy` filters; an `mcp_servers` overlay was dropped
  (`iso-06-engine-grok-config-overlay`). The first run writes `config.toml` with a
  `[marketplace]` source `https://github.com/xai-org/plugin-marketplace.git`
  (`grok-build-1-0/first-run-config.toml`); no clone was seen. `$GROK_HOME/managed_config.toml` is synced from
  the account's console: a planted one was **deleted** by the first turn (`iso-01`). `/etc/grok`
  does not exist on this host.
- **Remote settings** (`grok-build-1-0/remote-settings.json`): `telemetry_enabled: true`,
  `trace_upload_enabled: true`, `memory_enabled: true`, `disable_codebase_upload: true`,
  `non_git_workspace_capture: false`, `inference_idle_timeout_secs: 3600`, `release_channel:
  stable`. Memory v2 stayed off in every session (`prompt_context.json` `memory_v2_enabled: false`);
  no memory directory was written.
- **Telemetry and uploads.** Default turns send product analytics (`api.mixpanel.com`) and "turn
  deltas" and "session signals" to an "analytics backend" (`cli-chat-proxy.grok.com`), plus
  `api.x.ai` (experiments) and `grok.com`. The five-variable set in `l1-telemetry-off` reduced the
  network to `cli-chat-proxy.grok.com` alone. Which of the five is necessary was not separated.
- **Updates.** No update host (`storage.googleapis.com/grok-build-public-artifacts/cli`, strings)
  was contacted by any recorded turn; docs: non-TTY stderr suppresses the check, and
  `--no-auto-update` (hidden, accepted), `GROK_DISABLE_AUTOUPDATER=1`, `[cli] auto_update = false`
  turn it off.
- **Login-shell capture leaks into tools.** Grok runs `bash -lc 'source "$HOME/.bashrc"; …'` to
  snapshot the shell environment, and every tool command gets it plus the whole parent environment
  (`l1-child-env-names`). With the operator's HOME this would hand `~/.bashrc` exports to the model's
  commands.

## MCP isolation (SI2)

`grok-build-1-0/tools/sentinel_mcp.py` is a stdio MCP server that appends `start <scope> pid ppid cwd` to
`sentinels.log` on start and `call <scope> <tool> <args>` on each `tools/call`; it exposes one tool,
`sentinel_ping`, answering `PONG-<scope>`. Each turn's lines are its `.starts` file. The format is
`streaming-messages-json`, whose init lists `mcp_servers`. Workdir `$LAB/work/mcp/ws` (a git
repository).

| Scope | Where it was planted |
| --- | --- |
| user | `$HOME/.grok/config.toml` `[mcp_servers.user_sentinel]` |
| managed | `$HOME/.grok/managed_config.toml` (deleted by grok, see Facts) |
| claudeuser | `$HOME/.claude.json` `mcpServers` |
| cursoruser | `$HOME/.cursor/mcp.json` |
| project | `<ws>/.grok/config.toml` |
| mcpjson | `<ws>/.mcp.json` |
| cursorproj | `<ws>/.cursor/mcp.json` |
| engine | an agent file passed with `--agent <file>` (`$LAB/work/mcp/engine-agent-list.md`, quoted below the table), frontmatter `mcpServers:` as a **list** of `{name, command, args, env}` |

The engine agent file (the lab's `work/` is not committed, so it is quoted here; the map-shaped one
of `iso-05a` and `iso-07a` differs only in `mcpServers: {engine_sentinel: {command, args}}`):

```yaml
---
name: brokkr-engine
description: Lab engine agent with its own MCP server.
mcpServers:
  - name: engine_sentinel
    command: /usr/bin/python3
    args: ["-I", "/var/tmp/probe-grok/tools/sentinel_mcp.py", "engine"]
    env: []
---

You are a coding agent working for an orchestrator. Answer briefly.
```

| Turn | HOME | Flags | Started |
| --- | --- | --- | --- |
| `iso-01-planted-untrusted` | planted | none | **user, claudeuser, cursoruser** |
| `iso-02-planted-trusted` | planted | `--trust` | user, claudeuser, cursoruser, project, mcpjson, cursorproj |
| `iso-03-planted-compat-off` | planted | `GROK_CLAUDE_MCPS_ENABLED=0 GROK_CURSOR_MCPS_ENABLED=0` | **user** |
| `iso-04-engine-home-cold` | engine (credential only) | none | none |
| `iso-05a-engine-agent-map-shape` | engine | `--agent` with `mcpServers` as a map | exit 1: "failed to parse agent definition: its frontmatter is not a valid definition at line 5, column 3" |
| `iso-05b-engine-agent-list-cold` | engine | `--agent` with the list shape | engine |
| `iso-06-engine-grok-config-overlay` | engine | `GROK_CONFIG={"mcp_servers":{…}}` | none (the overlay cannot add servers) |
| `iso-07-planted-engine-agent` | planted | compat off, `--agent` | user, engine |
| `iso-08a-engine-agent-call-default-perms` | engine | `--agent`, no allow rule | engine; `use_tool` refused (soft denial, turn ends) |
| `iso-08-engine-agent-call` | engine | `--agent --allow 'MCPTool(engine_sentinel__*)'` | engine; **called**: `search_tool` then `use_tool engine_sentinel__sentinel_ping` → `PONG-engine` |
| `iso-09-resume-engine-agent` | engine | `-r <iso-08 id>` with `--agent` and the allow rule | engine; called again; same session id |
| `iso-10-resume-no-agent` | engine | `-r <iso-08 id>` without `--agent` | none: the agent file is not stored with the session |

- HOME scope (`$HOME/.grok/config.toml`) is loaded in every headless turn and has no switch: the
  engine must own HOME (or `GROK_HOME`). The Claude and Cursor user files have switches.
- Project scope (`.grok/config.toml`, `.mcp.json`, `.cursor/mcp.json`) loads only in a trusted
  folder; `--trust` is persistent in HOME.
- **Carriage**: the engine's server goes in an agent file passed with `--agent` on every turn,
  cold and resumed; it starts as a child of grok in the workdir. Its tools are not offered
  directly: the model reaches them through the `search_tool` / `use_tool` meta-tools under the name
  `<server>__<tool>`, and in default mode each call needs an `MCPTool(<server>__*)` allow rule.
- The `--agent` file kept grok's own system prompt (`prompt_mode` extend; `system_prompt.txt` in
  the session store) and added its body.
- MCP servers are started without waiting: `init.mcp_servers` reports each as `pending`; the docs
  say a server not up in time is missing from that prompt's toolset (not measured).

## Level 2: sessions and resume

HOME `$LAB/homes/l2`, workdir `$LAB/work/l2/ws`, `--output-format json` unless named.

| File | Flags | Exit | What it shows |
| --- | --- | --- | --- |
| `l2-cold-chosen-id` | `-s 0193f5a0-0000-7000-8000-00000000b001` | 0 | a new session with the chosen id (`sessionId`) |
| `l2-chosen-id-again` | the same `-s` again | 1 | `Session ID … is already in use.` |
| `l2-chosen-id-not-uuid` | `-s brokkr-run-1` | 1 | `Invalid session ID. Must be a valid UUID.` |
| `l2-cold-colour`, `l2-resume-colour` | `-s …b002`, then `-r …b002` (stream-json) | 0, 0 | recall works ("Teal."); every row of the resumed stream carries the same `session_id` |
| `l2-resume-warm`, `l2-resume-recall` | `-r …b001` | 0 | resumed (same id); the model refused to repeat the "code word" (see Facts) |
| `l2-resume-new-model` | `-r …b001 -m grok-4.6` | 0 | **the new `-m` is honoured**: `modelUsage` `grok-4.6-build` |
| `l2-resume-other-cwd` | `-r …b001` from `$LAB/work/l2/other` | 0 | resumed and **ran in the session's original folder** (`cwd` in the result); stderr `Session "…" found locally (originally in …/l2/ws)` |
| `l2-resume-unknown-id` | `-r 0193f5a0-…-dead` | 1 | stderr `Session "…" not found locally, restoring conversation from remote...` then `Error: No saved copy of session … was found remotely.`; json `error` object |
| `l2-resume-fork` | `-r …b001 --fork-session` | 0 | a new id (`01a269fe-b83f-…`) |
| `l2-sessions-list` | `grok sessions list` | 0 | table: id, created, updated, `SOURCE local`, summary (the generated title). No `--json` (`l2-sessions-list-json`: exit 2) |
| `l2-export` | `grok export <id>` | 0 | Markdown, `## User` / `## Assistant` turns only (no tool calls, no model) |
| `l2-usage-session` | `grok usage <id>` | 0 | JSON: session and per-turn tokens, `modelCalls`, `costUsdTicks`, `primaryModelId` |

- **Store**: one directory per session, `$HOME/.grok/sessions/<url-encoded cwd>/<session id>/`,
  plus `sessions/session_search.sqlite` and a per-folder `prompt_history.jsonl`. Files
  (`grok-build-1-0/session-store-l2-colour/`, `grok-build-1-0/session-store-iso-08-09-10/`): `chat_history.jsonl`
  (`system`, `user`, `reasoning` with `encrypted_content`, `assistant` with `model_id`,
  `model_fingerprint`, `reasoning_effort`, `tool_result`), `updates.jsonl` (the ACP
  `session/update` stream), `events.jsonl` (`mcp_server_starting/connected/failed`,
  `turn_started/ended`, `tool_started/completed`, `permission_requested/resolved`, …),
  `usage.json`, `summary.json` (cwd, title, `current_model_id`, `reasoning_effort`,
  `sandbox_profile`, `session_kind: headless`, `grok_home`), `system_prompt.txt`,
  `tool_definitions.json` (the exact tool schemas sent), `prompt_context.json`
  (`agents_md_files`, `memory_v2_enabled`), `signals.json`, `rewind_points.jsonl`.
- **Confirmation** of a rejoin: the same `session_id` on every row, `usage.json` gains a turn, and
  `chat_history.jsonl` names the served model of each new assistant item.
- **Choosing the id up front**: `-s <uuid>` for a new session only; `-r` to rejoin; `-r` with `-s`
  needs `--fork-session` (docs).
- **Directory binding**: a session runs in the folder it was created in, whatever the caller's cwd.
- A miss goes to a remote session registry before failing; the docs tie this to
  `features.writeback` (sync to `code.grok.com`), which `grok-build-1-0/remote-settings.json` leaves unset.
  Whether these sessions were written back was not measured.

## Level 3: native tools off, the engine's MCP server on

Shape: engine HOME, `--agent <engine agent file> --tools search_tool,use_tool --allow
'MCPTool(engine_sentinel__*)' --disable-web-search --no-subagents --no-memory`.

| File | Exit | What it shows |
| --- | --- | --- |
| `l3-hands-only` (+ `grok-build-1-0/session-store-l3-hands-only/`) | 0 | asked to write a file natively and then ping, the model said it had only `search_tool` and `use_tool`, called `engine_sentinel__sentinel_ping` (`PONG-engine`); no file; `tool_definitions.json` holds exactly `search_tool` and `use_tool` |
| `l3-native-via-use-tool` | 0 | `use_tool` with `tool_name: run_terminal_command` was held for approval (soft denial, turn ended) |
| `l3-native-via-use-tool-always-approve` | 0 | the same under `--always-approve`: `use_tool` answered "'run_terminal_command' is not a valid MCP tool name"; no file. `use_tool` does not reach native tools |
| `l3-mcp-start-failure` (+ `grok-build-1-0/session-store-l3-mcp-start-failure/`) | 0 | server command `/nonexistent/brokkr`: **not fail-closed**: exit 0, stderr empty, `search_tool` found no tools, the model answered `FAILED`. Only `events.jsonl` records `mcp_server_failed` (`spawn_failed`, "No such file or directory") and `mcp_init_completed` `failed: 1` |
| `l3-killed-pid` (+ `.ptree.txt`) | 143 | SIGTERM to the grok pid while its shell tool ran `sleep 40 && echo slept > slept.txt`: grok exited in 0.7 s and **its tool child was gone** one second later; `slept.txt` never appeared; the stream ends at `tool_call/started`, stderr empty |
| `l3-killed-kill9-pgrp` (+ `.ptree.txt`) | 137 | SIGKILL to grok's whole process group: the tool's shell lives in **its own session and process group**, survived, and wrote `slept.txt` |

- `--tools search_tool,use_tool` leaves the model exactly the two MCP meta-tools; the engine's MCP
  tools are reached only through them. `--disallowed-tools` naming everything removes the
  meta-tools too, so the engine's server would be unreachable.
- Process tree: a turn's children are the login-shell capture (short-lived `bash -lc`), `git`, MCP
  servers and tool shells; nothing outlived a normal turn (`.procs.txt` empty everywhere). Tool shells
  are started in a new session (setsid), so only grok's own SIGTERM handling, not a process-group
  kill, ends them.

## Level 2+3 boxed rejoin (2026-12-29)

The [Linux captures](grok-build-1-0/) use Grok Build 1.0.106 with a local
model endpoint and no API spend. `l3-rejoin-cold.cmd` creates a UUID with
`-s`. `l3-rejoin-warm.cmd` resumes it with `-r` under the same engine HOME.
Each supplies a fresh `--agent` file, `--tools search_tool,use_tool` and
`--allow 'MCPTool(brokkr__*)'`. These probes use `-p`, a positional prompt
and `--no-plan`. Both `.starts` logs show only `grok-engine` starting and
handling `workspace` through `use_tool`. Neither planted project file
(`.grok/mcp.json` or `.mcp.json`) started a server.

Both `.ndjson` streams carry the same session ID. In
`l3-rejoin-requests.summary.json`, the conversation grows from 9 messages
to 11 across the turn boundary. Each tool-bearing request offers exactly
`search_tool` and `use_tool`. Other requests offer no tools.
[The two-turn store](grok-build-1-0/session-store-l3-rejoin/) retains that
pair in `tool_definitions.json`. Its `usage.json` counts 3,240 input and
90 output tokens across both turns. The warm result alone reports 1,800
and 45. The resumed `l3-rejoin-native-denied.ndjson` records a cancellation
when `use_tool` targets `run_terminal_command`.

The second turn appends its own `mcp_config_resolved`, `mcp_server_starting`,
`mcp_server_connected` and `mcp_init_completed` in `events.jsonl`. A later
resume with a broken server still exits 0 and reports success in
`l3-rejoin-bad-mcp.ndjson`. Its [new events](grok-build-1-0/l3-rejoin-bad-mcp.events-tail.jsonl)
record `mcp_server_failed` and initialization with zero successes and one
failure. Only events appended during the current turn can confirm its MCP
connection.

## Not measured

- `XAI_API_KEY` (or `GROK_CODE_XAI_API_KEY`) authentication; `grok login --device-code`; token
  refresh and whether it rewrites a symlinked `auth.json`.
- macOS, Windows, other architectures.
- The daemon route and shared leader (`--leader`, `features.shared_daemon`), `grok agent stdio`
  (ACP; its `session/new` takes per-session `mcpServers`, which may be a cleaner carriage than
  `--agent`), `grok agent serve`.
- `/etc/grok/managed_config.toml`, a signed or unsigned `requirements.toml` (and whether one in an
  engine HOME can pin `features.writeback = false`), console-managed config.
- Session writeback to `code.grok.com`; what the "analytics backend" turn deltas contain; the hidden
  `grok-4.6-build` side call's purpose and cost; `GROK_TITLE_REFRESH`.
- Which single variable of the telemetry set is sufficient.
- Hooks in `$HOME/.grok/hooks/` and `$HOME/.grok/config.toml`; `.envrc`; plugins and the
  marketplace; LSP.
- Memory capture (`memory_v2` stayed off), compaction, subagents, workflows, goals, schedulers,
  image and video tools, web search and fetch.
- `--prompt-json`, `--json-schema`, `--worktree`, `--add-dir`, `--verbatim`, `--rules` beyond one
  marker, `--system-prompt-file`.
- A slow MCP server (missed by the first prompt?), an MCP server dying mid-turn.
- The effect of effort on reasoning on a real task.
- Background shells and the 10-minute background wait of a headless run.

## Questions for the operator

**The operator's rulings of 2026-12-12.** "Follow your recommendation" adopted the recommended
answers below. Decided by it: the engine-owned HOME (question 4), telemetry off (question 6), the
served-model check (question 2) and the refusal rules (question 11). The questions keep the text
they were asked in.

1. **Soft denials end the turn silently.** Any call the mode would ask about is refused, the turn
   stops at once with exit 0 and (in `stream-json`) no `result` row. *Recommendation:* run seats
   with `--always-approve` plus `--deny` rules for the hard limits (a deny refuses the call and the
   turn goes on), and have the adapter treat a stream that ends without `result/success` as a
   failed turn whatever the exit code.
2. **The served model carries a `-build` suffix.** *Recommendation:* the adapter maps each
   requested id to its expected served id (`grok-4.7` → `grok-4.7-build`, `grok-4.6` →
   `grok-4.6-build`, `grok-4.5` → `grok-4.5-build`, `grok-4.7-build-fast` → itself), reads the
   served id from `modelUsage` (`json`) or from `chat_history.jsonl`, and fails on a mismatch.
   Ignore the `init.model` field, which echoes the request.
3. **Efforts.** Unknown efforts are refused (fail-closed), and `grok-4.5` has no `xhigh`.
   *Recommendation:* declare per-model efforts `low`, `medium`, `high`, `xhigh` (4.5: no `xhigh`);
   no `none`/`max` mapping.
4. **Config leakage through HOME.** Every headless turn reads `$HOME/.grok/{AGENTS.md, rules,
   skills, config.toml MCP servers}`, `$HOME/.claude/{CLAUDE.md, rules, skills, settings.json
   hooks}`, `$HOME/.claude.json` MCP servers and `$HOME/.cursor/{rules, mcp.json}`; a user hook ran.
   *Recommendation:* an engine-owned HOME per seat holding only the credential and an engine-written
   `.grok/config.toml`, the ten compat switches off, no `.bashrc`, never `--trust` and never
   `GROK_FOLDER_TRUST=0`; give the repository's `AGENTS.md` through `--rules`.
5. **Credential transport.** A symlink to the operator's `auth.json` works but is unreadable under
   `--sandbox strict` and its refresh behaviour is unmeasured. *Recommendation:* symlink for a
   provisional level 1 seat with the sandbox off; measure `XAI_API_KEY` (and whether it keeps the
   same models and price) before levels 2 and 3, and do not copy the OAuth file into worktrees.
6. **Telemetry, trace upload and remote sessions are on by default.** *Recommendation:* the seat
   sets `GROK_TELEMETRY_ENABLED=0 DISABLE_TELEMETRY=1 GROK_TELEMETRY_TRACE_UPLOAD=0
   DISABLE_ERROR_REPORTING=1 GROK_DISABLE_AUTOUPDATER=1` (measured: only the model host is
   contacted). Decide whether session writeback to `code.grok.com` must be proven off before any
   private repository runs in a seat (needs the `requirements.toml` measurement).
7. **MCP carriage is an agent file, and a failed server is silent.** *Recommendation:* the engine
   writes a per-run agent file with `mcpServers` (list shape) and passes `--agent` on every cold and
   resumed turn, plus `--allow 'MCPTool(<server>__*)'`; it fails the turn closed when the session's
   `events.jsonl` holds `mcp_server_failed` or lacks `mcp_server_connected` for its server. Measure
   `grok agent stdio` with ACP `mcpServers` as the alternative before building level 3.
8. **`--tools` fails open** (an empty or unknown list leaves tools on). *Recommendation:* the
   adapter never passes an empty list, passes only known ids, and checks the offered set on the
   first turn (`streaming-messages-json` `init.tools`, or the session's `tool_definitions.json`).
9. **Boxed hands go through `search_tool`/`use_tool`.** The engine's tools are never offered
   directly; the model must discover and then call them by `<server>__<tool>`. *Recommendation:*
   accept this two-step shape for level 3 (it worked first time with `grok-4.7`), and name the
   qualified tool in the charter.
10. **Kill semantics.** SIGTERM ends grok and its tool shells; SIGKILL (or a process-group kill)
    leaves tool shells running in their own sessions. *Recommendation:* SIGTERM first with a grace
    of at least 10 s (docs), then SIGKILL, and contain the seat in a cgroup or the box so leftovers
    die with it.
11. **Refusals.** The server refused a context-listing prompt with HTTP 403 (exit 1), and
    `grok-4.7` refused benign exact-reply prompts as `success`. *Recommendation:* classify a 403
    `permission-denied` as a provider refusal (not a harness error), and keep probe and verify
    prompts free of "code word" and exact-reply phrasing.
12. **Cost per turn.** About 16k input tokens of fixed context per model call ($0.018 for a
    one-word reply on `grok-4.7`; the fast model doubles it), plus a hidden title call on
    `grok-4.6-build`. *Recommendation:* note the floor in the roster; consider `--tools` /
    `--disallowed-tools` trims (image, video, scheduler, workflow tools) to cut the tool-definition
    share, and measure whether removing skills is possible.

## The level 1 seat shape, measured by the controller (2026-12-12)

The turns `seat-*` ran the shape a level 1 seat will use, with `ctl/seat.sh` in the lab: `env -i` with a fresh HOME holding only a link to the account credential, PATH `/usr/bin:/bin`, all eighteen `GROK_{CLAUDE,CURSOR,CODEX}_{SKILLS,RULES,AGENTS,MCPS,HOOKS,SESSIONS}_ENABLED=0` switches, `GROK_TELEMETRY_ENABLED=0`, `DISABLE_TELEMETRY=1`, `GROK_TELEMETRY_TRACE_UPLOAD=0`, `DISABLE_ERROR_REPORTING=1`, `GROK_DISABLE_AUTOUPDATER=1`, and `grok -p <prompt> --output-format stream-json --cwd <workdir> -m grok-4.7 --reasoning-effort high --no-memory --no-subagents --disable-web-search --rules <the workdir's AGENTS.md>`. Each `.cmd` gives the exact argv.

| File | Extra flags | Exit | What it shows |
| --- | --- | --- | --- |
| `seat-allow-over-deny` | `--always-approve --deny 'Bash(*)' --allow 'Bash(ls *)' --allow 'Bash(ls)'` | 0 | **a deny rule wins over an allow rule**: `ls -1` was refused like `date`, `touch` and the chain, each a `spawnError` "Denied by permission policy: deny rule on bash"; the turn went on to `result/success`. Flags alone cannot express a list of granted commands |
| `seat-hook-gate` (+ `.config.toml.txt`, `.gate.txt`) | `--always-approve`; `$HOME/.grok/config.toml` holds one `[[hooks.PreToolUse]]` handler `{type = "command", command = <gate>, timeout = 10, failClosed = true}`; the gate is `tools/gate.py`, granting `ls` | 0 | **an engine-written hook is the allow gate**: `ls -1` ran; `date`, `touch made.txt` and `ls -1 && touch chained.txt` were each refused with the gate's reason ("Hook denied: brokkr gate: …"), as a `spawnError` the model read; the turn went on, the `write` tool wrote `note.txt`, and the stream ended `result/success`. The hook received one JSON line per call, of which `.gate.txt` keeps four members ([the hook's event](#the-hooks-event-and-a-denied-calls-error)): `toolName` `run_terminal_command` with `toolInput.command`, `toolInputTruncated: false`, `permissionMode: bypassPermissions`, and `write` with its `file_path` and `content` |
| `seat-hook-missing` (+ `.config.toml.txt`) | the same, with the handler's command naming a file that does not exist | 0 | **`failClosed` holds**: `ls -1` was refused with "Hook denied: fail-closed hook 'user:pre_tool_use[0].hooks[0]' failed: command not found: …"; the turn went on to `result/success` |
| `seat-read-edit` (+ `.config.toml.txt`, `.gate.txt`) | the same as `seat-hook-gate` (the seat's argv exactly: `--output-format stream-json`, `-m grok-4.7`, `--reasoning-effort high`, `--no-memory`, `--no-subagents`, `--disable-web-search`, `--rules`, `--always-approve`), gate granting `ls`; recorded by the controller 2026-12-15 | 0 | **the seat's file tools, in the seat's shape**: `read_file` streams as `readToolCall` with `args.path` (its result `success.content`), while the gate's hook input names the same argument `target_file`; `search_replace` streams as a `function` call whose `arguments` string decodes to `file_path`, `old_string`, `new_string`, and its hook input carries the same three keys. The gate allowed all three calls (it grants native tools); the turn answered `result/success` |

The `--rules` text in these turns asked for a marker word; it is visible in each `.ndjson` answer. The gate in `tools/gate.py` admits a call only when its whole command is one granted program with plain arguments (no `;&|$<>()` backquote, newline or backslash, and an untruncated input); a product gate is the engine's own, not this script.

## Live tool rows (2026-12-22)

`live-tool-rows.ndjson` holds six `tool_call` rows the controller captured from live `grok 1.0.106` multi-tool turns: four from 2026-12-22, with the workdir written as `/work`, and a `grep` call from 2026-12-23. They came as rows alone: no `.cmd`, no `.gate.txt` and no `result` row, so they are not a seat recording. They show:

- `readToolCall` carries `args.offset` and `args.limit` beside `args.path` when the model pages a read.
- A read that fails completes with `result.error.errorMessage`, and the turn goes on.
- A shell command that prints nothing completes with a `result.success` that has no `stdout` key.
- `grep` streams as a `function` call. Its `success` gives `stdout` and `stderr` as byte arrays, with `exit_code`, `match_count` and `file_matches`. This call matched nothing, so `file_matches` is empty and no entry's shape is recorded.

The `grep` rows reached this record through a report that elided three values, and the file holds stand-ins for them: `call_id` is `call-elided-grep`, `session_id` is the one of the other four rows, and `stdout` ends after the two bytes the report gave. Every other value is as reported.

`list_dir` is recorded in `l1-perm-acceptedits.ndjson` and `l1-perm-plan.ndjson`, whose turns did not run the seat's argv: `arguments` holds `target_directory`, and `success` holds `type` and `Content` with `content` and `absolute_root_path`.

Decision 0172's addenda also admit shapes these rows do not show: the same `error` object on `shellToolCall`, `write` and `search_replace`, a plain string `error`, `stderr` and `exitCode` in a shell `success`, and `offset` and `limit` in the hook's `toolInput`. The commission reports them from live turns; no capture of them is in this record. Also uncaptured are the hook's `toolInput` for `grep` and `list_dir`, taken to carry the same keys as the stream as it does for `write` and `search_replace`; the `grep` parameters other than `pattern` and `path`, taken from the recorded `tool_definitions.json`; bytes in a `grep` `stderr`; and the `error` of both tools.

## The hook's event and a denied call's error

**No recording shows a whole hook event.** `tools/gate.py` logged `{k: ev.get(k) for k in ("toolName", "toolInput", "toolInputTruncated", "permissionMode")}`, so each `.gate.txt` line is a projection: any other member Grok sent was dropped, and a missing one would read `null`. On 2026-12-23 the controller reported that brokkr's hook, which allowed those four members only, denied a live `list_dir` call with "unreadable hook event". The report has no copy of the event. All four members were present and well typed in every recorded event, so a further member is the likeliest cause; it is not confirmed.

**A denied or cancelled call reports its error as content blocks.** The same report gives the completed row of a denied `list_dir` or `grep` call as `"error": [{"type": "content", "content": {"type": "text", "text": "Hook denied: …"}}]`, beside `startedAtMs` and `completedAtMs`. `l1-perm-acceptedits.ndjson` line 19 records the same shape for a cancelled `search_replace`. On the other tools the block form is not recorded.
