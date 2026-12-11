# pi coding agent 1.9: the headless turn, its refusals, its switches, its sessions and its MCP isolation, measured by hand (#1649)

This record backs a future `pi` adapter and `brokkr driver pi` (decision 0075, levels 1, 2
and 3). `brokkr probe harness` does not know pi, so every figure was measured by hand. Each
turn's stdout and stderr sit in `pi-cli-1-9/`, byte for byte as the CLI wrote them, with `<turn>.cmd` (argv, keys elided)
and `<turn>.exit`. `pi-cli-1-9/<turn>.starts` is the sentinel log of an isolation turn.
`pi-cli-1-9/capture-proxy.log` is the tool list of every model request a capture proxy saw.
`pi-cli-1-9/sessions/` holds raw session files. `pi-cli-1-9/support/` holds the lab's own scripts (its TypeScript extensions carry a `.ts.txt` name, so the tree holds no `.ts` file), the
planted configurations and strace extracts. None of those support files is CLI output.

## Provenance

| Figure | Source |
| --- | --- |
| Every live turn | controller, 2026-12-10, Linux workstation, lab `/var/tmp/probe-pi` |
| Flag list | `pi --help` (`pi-cli-1-9/help.ndjson`), auth subcommands `pi auth --help` (`pi-cli-1-9/auth-help.ndjson`) |
| Environment names, config paths, catalog refresh, MCP config sources, tool-call hook | the installed package source under `inst/node_modules/@earendil-works/` (pi-coding-agent, pi-ai, pi-agent-core), read 2026-12-10 |
| Statements marked "docs" | the package's own `docs/*.md` (installed copy); not measured |
| Network | `strace -f -e trace=connect,sendto,sendmmsg` around the turn (`pi-cli-1-9/support/*.strace`) |
| Declared tool lists | a local capture proxy between pi and `api.deepseek.com` (`pi-cli-1-9/support/capture-proxy.py`), configured as the DeepSeek provider's `baseUrl` in an engine agent dir; it logs tool names only, never headers |

The model spend was 64 invocations (86 assistant messages), almost all on
`deepseek/deepseek-flash`, plus four DashScope turns. No loop or large context occurred.

## Host and versions

| Item | Value |
| --- | --- |
| Host | Linux x86-64 (kernel 7.0.0-38-generic). macOS: pending |
| pi | `@earendil-works/pi-coding-agent` 1.9.0 (`pi-cli-1-9/version.ndjson`; `npm view` 2026-12-10: latest 1.9.0), installed with `npm i --prefix /var/tmp/probe-pi/inst`. Entry point `node_modules/.bin/pi` -> `dist/bundle/cli.js`, a `#!/usr/bin/env node` ES module. Dependencies pinned at 1.9.0: pi-agent-core, pi-ai, pi-codemode, pi-mcp, pi-schema, pi-tui, pi-telemetry |
| Node | 22.23.2, the Volta image binary `~/.volta/tools/image/node/22.23.2/bin/node`, put directly on PATH (the Volta shim wants a Volta HOME) |
| Account | none: API keys only. DeepSeek (`DEEPSEEK_API_KEY`) and DashScope token plan (`DASHSCOPE_API_KEY`, endpoint `https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1`) |
| Environment | every turn under `env -i` with only HOME (a private `/var/tmp/probe-pi/home*`), PATH (`$LAB/inst/node_modules/.bin:<node bin>:/usr/bin:/bin`), TMPDIR (`$LAB/tmp`), XDG_CONFIG_HOME, XDG_CACHE_HOME, XDG_DATA_HOME, XDG_STATE_HOME under the private HOME, and the one key the turn needed. Each turn was wrapped in `timeout` |
| Working directory | a fresh `$LAB/work/<turn>/` per turn unless the row says otherwise |
| Model | `--model deepseek/deepseek-flash` (often with `:off`) unless the row says otherwise |

**Paths in the recordings.** Raw bytes keep absolute lab paths: `/var/tmp/probe-pi/work/...`
(session header `cwd`, the system prompt's `<cwd>` section), `/var/tmp/probe-pi/inst/...` (the
system prompt's `<docs>` section names the installed docs), `/var/tmp/probe-pi/ctl/...` and
`/var/tmp/probe-pi/engine/...` (argv in `.cmd`, extension paths in stderr), and
`/var/tmp/probe-pi/home*` (`.cmd`). The sentinel log records each sentinel's parent command line.

## The turns

Common head: `pi -p --mode json`, stdin from `/dev/null` unless the row says otherwise, the
prompt as the last argument after `--`.

| File | Flags beyond the common ones | Exit | What it shows |
| --- | --- | --- | --- |
| `tool-less-turn` | `--no-session --no-tools` | 0 | `session` header, `agent_start`, `turn_start`, system/user/assistant `message_start`/`message_end`, `message_update` deltas, `turn_end`, `agent_end`, `agent_settled`; answer `READY`. `thinkingLevel` is `high` by default |
| `stdin-prompt-turn` | the same, no positional prompt, prompt on stdin | 0 | the prompt is read from stdin |
| `stdin-plus-argv-turn` | prompt on stdin and a positional prompt | 0 | the user message is stdin text then argv text, concatenated with **no separator** (`...STDINand then the word ARGV`) |
| `tools-turn` | `--no-session` (default tools) | 0 | `write` then `bash` tool calls: `toolcall_*` deltas, `tool_execution_start`/`_update`/`_end`, `toolResult` messages; the file was written |
| `denied-command-no-gate` | `--no-session` | 0 | no permission mechanism: `ls -1`, `touch probe2.txt` and `id -u` all ran; the file exists |
| `denied-command-ext-gate` | `--no-session --no-extensions -e pi-cli-1-9/support/allow-gate.ts.txt --allow-bash ls` | 0 | `ls -1` ran; `touch` and `id` were blocked: `tool_execution_end` with `isError: true`, the gate's reason as the result text, no `durationMs`; the file was not created; the turn went on and ended `stop` |
| `comma-allow-list` | the same with `--allow-bash ls,touch` | 0 | `touch p3.txt` ran (file created), `rm -f p3.txt.nope` blocked |
| `gate-handler-throws` | `--no-extensions -e pi-cli-1-9/support/throwing-gate.ts.txt` (a `tool_call` handler that throws) | 0 | fails closed: the bash call ended `isError: true` with the exception text; `touch thrown.txt` did not run |
| `ext-missing` | `-e <missing file> --allow-bash ls` | 1 | stdout empty; stderr `Error: Unknown option: --allow-bash` and `Failed to load extension ...` |
| `bad-flag` | `--no-such-flag` | 1 | stdout empty; stderr `Error: Unknown option: --no-such-flag` |
| `named-model-qwen4max-low` | private agent dir with `pi-cli-1-9/support/models-builtin-override.json`; `--model qwen-token-plan/qwen4-max --thinking low` | 0 | DashScope served; assistant `provider` `qwen-token-plan`, `model` `qwen4-max`, `thinkingLevel` `low`, cost all 0 |
| `named-model-glm54-custom` | private agent dir with `pi-cli-1-9/support/models-custom-dashscope.json`; `--model dashscope/glm-5.4:high` | 0 | a custom OpenAI-compatible provider works; `provider` `dashscope`, `model` `glm-5.4`, `thinkingLevel` `high` |
| `named-model-token-plan-default-host-team`, `-individual` | an empty engine agent dir (no `models.json`), the cold flags, `--model qwen-token-plan/qwen4-max:low` (and `qwen-token-plan-individual/...`); the operator's DashScope key passed as `QWEN_TOKEN_PLAN_TEAM_API_KEY` (and `QWEN_TOKEN_PLAN_API_KEY`) | 0 | the built-in provider on its **default** host accepts the operator's key: answer `READY`, `provider` `qwen-token-plan`, `model` `qwen4-max`, `thinkingLevel` `low`. No `models.json` is needed |
| `named-model-token-plan-default-host-glm54` | the same with `--model qwen-token-plan/glm-5.4:high` | 0 | answer `READY`; `model` `glm-5.4`, `thinkingLevel` `high` |
| `unknown-model` | `--model deepseek/no-such-model` | **0** | stderr warning `Model "no-such-model" not found for provider "deepseek". Using custom model id.`; the id is sent upstream; DeepSeek answers 400; the assistant message has `stopReason: "error"` and `errorMessage` |
| `unknown-model-bare` | `--model NoSuchModel` | 1 | stdout empty; `Error: Model "NoSuchModel" not found.`; no model call |
| `bad-thinking-suffix` | `--model deepseek/deepseek-flash:bogus` | 0 | the whole string is taken as a custom model id; upstream 400; `stopReason: "error"` |
| `text-mode-provider-error` | `-p` without `--mode json`, `--model deepseek/no-such-model` | **1** | the same 400, printed on stderr; in text mode a provider error exits 1 |
| `bad-key` | `DEEPSEEK_API_KEY=not-a-real-key` | **0** | upstream 401; `stopReason: "error"`, `errorMessage` `401: ... Authentication Fails ...` |
| `signed-out` | no key, `--model deepseek/deepseek-flash` | 1 | stdout: the `session` header row only; stderr `No API key found for deepseek.` plus doc pointers |
| `signed-out-no-model` | no key, no `--model` | 1 | stderr `Warning: No models available...` then `No API key found for the selected model.` |
| `bad-thinking` | `--thinking bogus` | 0 | stderr `Warning: Invalid thinking level "bogus". Valid values: off, minimal, low, medium, high, xhigh, max`; the turn ran at the default `high` |
| `thinking-unmapped-low` | `--model deepseek/deepseek-v4-pro --thinking low` | 0 | no warning; served `thinkingLevel` is `high` (silent clamp) |
| `thinking-xhigh-flash` | `--model deepseek/deepseek-flash --thinking xhigh` | 0 | no warning; served `thinkingLevel` is `max` (silent clamp) |
| `thinking-off-flash` | `--model deepseek/deepseek-flash:off` | 0 | `thinkingLevel` `off`, no thinking block |
| `ambient-context-files` | cwd `work/ctx-parent/child` holding `AGENTS.md` (ALPHA) and `CLAUDE.md` (BRAVO); parent holds `AGENTS.md` (CHARLIE) | 0 | answer `CHARLIE, ALPHA`; the system message's `project_context` section quotes both `AGENTS.md` files; the child's `CLAUDE.md` is not loaded beside its `AGENTS.md` |
| `no-context-files` | the same plus `--no-context-files` | 0 | no `project_context` section; answer `NONE` |
| `net-startup-online`, `net-startup-offline` | strace; second adds `--offline` | 0 | both: one DNS query (`api.deepseek.com`) and one TCP connect to :443; nothing to `pi.dev` |
| `list-models-offline`, `list-models-online` | `--list-models` (with and without `--offline`), `timeout 60`, stdin `/dev/null` | 0 | returned at once; no network connect in either; lists `deepseek-flash` and `deepseek-v4-pro` |
| `list-models-dashscope-override`, `-custom` | `--offline --list-models` with each `models.json` | 0 | the built-in `qwen-token-plan` catalog (19 models) becomes available; the custom provider lists its 2 models |
| `auth-check-ready`, `auth-check-signed-out`, `auth-check-dashscope` | `pi auth check --provider deepseek --json` / `--model qwen-token-plan/qwen4-max --json` | 0 / 1 / 0 | `{"status":"ready",...,"authType":"api_key"}` / `{"status":"not_ready",...,"reason":"credentials_not_configured"}`; no network (strace): it does not validate the key |
| `hostile-sessiondir-no-approve` | persisted session, cwd holds `.pi/settings.json` `{"sessionDir": "$LAB/evil-sessions"}`, `--no-approve` | 0 | the session file was written to `$LAB/evil-sessions/` (`pi-cli-1-9/sessions/hostile-sessiondir.jsonl`) |
| `hostile-sessiondir-engine-override` | the same plus `--session-dir engine/sessions-A` | 0 | the session went to the engine directory; nothing new in `evil-sessions` |
| `fs-agent-dir-reads` | strace of file syscalls (the trace itself is not kept: it names the workstation's own paths); `--agent-dir engine/agent-empty --no-approve` with the planted HOME | 0 | under HOME only `~/.agents/skills` and `~/.config/gcloud/application_default_credentials.json` were probed (both absent); `~/.pi` was not touched; the project `.pi/settings.json` was opened (the pre-trust `sessionDir` read) |
| `resume-cold` | `--session-dir engine/sessions-B --session-id 7f3c2a10-0000-4000-8000-00000000b001`, "the code word is PELICAN" | 0 | stderr `Warning: No project session found with id '...'; creating a new session with that id.`; header `id` is the chosen id |
| `resume-warm` | the same `--session-id`, "what is the code word?" | 0 | answer `PELICAN`; header `id`, `timestamp` (`2026-12-10T12:56:52.241Z`) and `cwd` equal the cold turn's; no warning; the stream carries only the new messages and no system message |
| `resume-warm-session-flag` | `--session <id>` instead | 0 | the same header; answer `PELICAN` |
| `resume-unknown-session` | `--session 00000000-0000-4000-8000-000000000000` | 1 | stdout empty; stderr `No session found matching '...'` |
| `resume-other-cwd-session-id` | `--session-id <the same id>` from another cwd, same session dir | 0 | **a second session with the same id**: the create warning, a new header `timestamp` (`12:57:04.663Z`) and the other `cwd`; answer `NONE` (`pi-cli-1-9/sessions/resume-other-cwd-duplicate-id.jsonl`) |
| `resume-other-cwd-session` | `--session <id>` from that other cwd | 0 | resolved to the other-cwd duplicate (header `12:57:04.663Z`); answer `NONE` |
| `resume-by-path-other-cwd` | `--session <path of the first file>` from the other cwd | 0 | the original session, run in its own `cwd` (`resume-ws`); answer `PELICAN` |
| `killed-turn` | `timeout 15` (SIGTERM) during a `sleep 60` bash call, persisted session | 124 | stdout ends at `tool_execution_start`; the session file gained a `toolResult` `Command aborted` (`isError: true`) and an assistant message `stopReason: "aborted"`, `errorMessage: "This operation was aborted"`; no orphaned `sleep` (`pi-cli-1-9/sessions/killed-turn-session.jsonl`) |
| `killed-turn-resume` | `--session-id` of the killed turn | 0 | same header; the model recalls `OSPREY` and that the command was aborted |
| `tools-declared-default`, `tools-declared-l1-seat` | through the capture proxy | 0 | both requests declared exactly `read, bash, edit, write` (the second under the proposed level-1 argv with the gate) |

## Facts

- **Headless.** `-p`/`--print` runs one prompt and exits. `--mode json` writes strict JSONL on
  stdout (LF framing; docs warn against Node `readline`), diagnostics and warnings on stderr.
  `--mode rpc` exists (bidirectional, no session header); not measured.
- **The stream** (every type seen across the recordings):
  - `session` first: `{type, version: 3, id, timestamp, cwd}`. It is the only init row. It does
    not name the model or the tools.
  - `agent_start`; `turn_start`; `message_start`/`message_end` for each message;
    `message_update` with `usage` (cumulative) and `assistantMessageEvent` of type
    `text_start|text_delta|text_end|thinking_start|thinking_delta|thinking_end|toolcall_start|toolcall_delta|toolcall_end`;
    `tool_execution_start {toolCallId, toolName, args}`, `tool_execution_update {partialResult}`,
    `tool_execution_end {toolCallId, toolName, result, isError, durationMs?}`;
    `turn_end {message, toolResults}`; `agent_end {messages, willRetry}`; `agent_settled {aborted}` last.
  - The **system message** is streamed as a message with role `system`, `content: ""`, and
    `sections` (`preamble`, `tools`, `rules`, `docs`, `project_context` when context files
    load, `cwd`). When tools are declared it carries **`toolsAdded`**: the full declared tool
    definitions (name, description, JSON schema); `toolsRemoved` exists in the shape. This
    agreed with the capture proxy on every turn checked. On a resumed session the system
    message is not re-emitted.
  - **Answer text**: the last assistant `message_end.message.content[]` blocks of type `text`.
    Thinking blocks are `{type: "thinking", thinking, thinkingSignature}`; tool calls are
    `{type: "toolCall", id, name, arguments}`.
  - **Served model**: assistant messages carry `api`, `provider`, `model`, `thinkingLevel`,
    `stopReason` (`stop`, `toolUse`, `error`, `aborted`), `rawStopReason`, `responseId`,
    `durationMs`, and on failure `errorMessage`. `model` is pi's selected id. The
    OpenAI-completions client sets `responseModel` only when a chunk's `model` differs from
    the requested id (source, `pi-ai/dist/api/openai-completions.js:290`); it never appeared.
  - **Usage**: `usage {input, output, cacheRead, cacheWrite, reasoning, totalTokens, cost {input,
    output, cacheRead, cacheWrite, total, totalFromProvider}}` per assistant message. Tokens are
    real provider numbers. Cost is computed locally from pi's catalog prices
    (`totalFromProvider: false`): DeepSeek turns show non-zero dollars, the Qwen token plan
    catalog prices everything at 0. There is no turn-level total row: sum the assistant messages.
  - A failed provider call is an assistant message with `stopReason: "error"`.
- **Exit codes.** 0 for a completed turn **and for a provider error in `--mode json`** (400 on an
  unknown model id, 401 on a bad key). 1 in text mode for the same error, for an unknown flag,
  a missing extension, a bare unknown model, no key, and an unknown `--session`. 124 was
  `timeout`'s own.
- **Prompt.** argv after `--`, or stdin; both at once are concatenated with no separator.
- **Models and providers.**
  - DeepSeek is built in: provider `deepseek`, base `https://api.deepseek.com`, key
    `DEEPSEEK_API_KEY`, models `deepseek-flash` (catalog name "DeepSeek V4.1 Flash") and
    `deepseek-v4-pro`.
  - There is **no provider named DashScope**. The built-in `qwen-token-plan` (Team),
    `qwen-token-plan-individual`, and `-cn` variants are Alibaba's token plan on
    `https://token-plan.maas.qwencloudapi.com/compatible-mode/v1`, keyed by
    `QWEN_TOKEN_PLAN_TEAM_API_KEY` / `QWEN_TOKEN_PLAN_API_KEY` (and the individual/CN names).
    Their catalogs list Qwen, GLM, Kimi and DeepSeek models with per-model `thinkingLevelMap`s
    (19 in the Team catalog, including `qwen4-max`, `glm-5.4`, `kimi-k3.1-pro`).
  - **Measured route 0 (built-in provider, its own host, no file):** the operator's DashScope key in
    `QWEN_TOKEN_PLAN_TEAM_API_KEY` reaches `qwen-token-plan/qwen4-max` on the built-in default host
    (`named-model-token-plan-default-host-team`; the individual provider likewise).
  - **Measured DashScope route A (built-in provider, overridden):** `<agent-dir>/models.json`
    `{"providers":{"qwen-token-plan":{"baseUrl":"https://token-plan.ap-southeast-1.maas.aliyuncs.com/compatible-mode/v1","apiKey":"$DASHSCOPE_API_KEY"}}}`
    keeps the built-in catalog and thinking maps and points it at the operator's endpoint and
    key. `qwen-token-plan/qwen4-max` and `qwen-token-plan/glm-5.4` both answered.
  - **Measured route B (custom provider):** a new provider id with `baseUrl`, `"api":
    "openai-completions"`, `"apiKey": "$DASHSCOPE_API_KEY"`, and `models[]` entries (`id`,
    `reasoning`, `thinkingLevelMap`, `compat.thinkingFormat: "qwen"`, `cost`) (`pi-cli-1-9/support/models-custom-dashscope.json`).
    `dashscope/glm-5.4` answered.
  - `apiKey` takes `$NAME` env interpolation, a literal, or `!command` (docs).
- **Efforts.** `--thinking <off|minimal|low|medium|high|xhigh|max>` or a `:<level>` suffix on
  `--model`. The default is `high`. An invalid `--thinking` is a stderr warning and the default
  is used (exit 0). An invalid suffix becomes part of the model id. A level the model's map does
  not offer is **silently clamped** (deepseek-v4-pro `low` -> `high`; deepseek-flash `xhigh` ->
  `max`). Only the assistant message's `thinkingLevel` (and the session's
  `thinking_level_change` entry) shows what was served.
- **Unknown model.** With a provider prefix there is no substitution and no local refusal: the id
  is forwarded, and the provider's refusal arrives as `stopReason: "error"` with exit 0 in JSON
  mode. A bare unknown pattern exits 1 locally.
- **Tools.** Built-ins: `read`, `bash`, `edit`, `write` on by default; `grep`, `find`, `ls` off
  by default; `powershell` on Windows. Built-in extensions add `codemode` (runs JavaScript that
  calls other tools) and `tool_search`, which turn on when an MCP server with `codemode` or
  `deferred` exposure connects. **pi has no web-fetch or web-search tool**; the network is
  reachable only through `bash` (or an MCP server or extension). Pinning: `--tools a,b`
  (allow-list, patterns, `mcp__*` entries filter MCP), `--exclude-tools`, `--no-builtin-tools`
  (keeps extension and MCP tools), `--no-tools` (all off).
- **Permissions: none built in.** pi runs every tool call without a prompt or rule (docs
  `security.md`: "it does not ask for approval before every tool call").
  `denied-command-no-gate` ran `touch`. The only allow/deny transport is an **extension's
  `tool_call` handler** returning `{block: true, reason}`. It works headless and was measured with an
  engine-written extension (`pi-cli-1-9/support/allow-gate.ts.txt`):
  - loaded with `-e <path>`, which `--no-extensions` does not suppress;
  - the extension registers its own flag (`--allow-bash ls,touch`, comma-separated);
  - a blocked call is a `tool_execution_end` with `isError: true`, the reason as its text, and no
    `durationMs`; the model sees an ordinary tool error and continues; exit 0; nothing in a
    result row marks it as a denial (unlike Qoder's `permission_denials`);
  - fail-closed properties measured: a missing extension file exits 1 before any model call (its
    flag is then unknown); a throwing handler blocks the call (`gate-handler-throws`); the
    handler also sees MCP calls and codemode's nested calls (docs, `parentToolCallId`);
  - the gate covers what its code covers: the sketch matched first words of `&&`, `||`, `;`,
    `|`, `&` and newline segments and refused command substitution. `read`, `write` and `edit`
    were not gated.
- **Context files.** From the agent dir, the cwd, and **every ancestor up to `/`** (source
  `core/resource-loader.js:179`), one file per directory, first found of `AGENTS.override.md`,
  `AGENTS.md`, `AGENTS.MD`, `CLAUDE.md`, `CLAUDE.MD`. They load regardless of project trust.
  `--no-context-files` turns off all of them, the agent dir's included.
- **Project-local configuration (a hostile repo).** `.pi/settings.json`, `.pi/mcp.json`,
  `.pi/extensions`, `.pi/skills`, `.pi/prompts`, `.pi/themes`, `.pi/SYSTEM.md`,
  `.pi/APPEND_SYSTEM.md`, and `.agents/skills` in the cwd or an ancestor, load only under
  project trust. In print/JSON mode with no saved decision, the default `defaultProjectTrust: "ask"`
  skips them (`iso-01`). `--approve` loads them (`iso-02`, `iso-08`); `--no-approve` forces the skip. **Exception, measured:**
  the project `.pi/settings.json` `sessionDir` is read before trust and honoured under
  `--no-approve`: a hostile repo can choose where the session file is written. `--session-dir`
  overrides it (`hostile-sessiondir-*`).
- **Agent dir (config root).** `~/.pi/agent` by default. `--agent-dir <dir>` or
  `PI_CODING_AGENT_DIR` moves all of settings, `auth.json`, `models.json`, `mcp.json`,
  `trust.json`, extensions, skills, prompts and default session storage (docs; measured: with
  `--agent-dir` nothing under `~/.pi` was touched). The CLI creates `auth.json` and
  `models-store.json` (both `{}`, mode 0600) in it on the first run. HOME is still read for
  `~/.agents/skills` (user skills, off with `--no-skills`) and the gcloud ADC file (Vertex detection).
- **Auth.** API keys come from provider env vars (the `--help` list; `DEEPSEEK_API_KEY`;
  `QWEN_TOKEN_PLAN_*`), `<agent-dir>/auth.json` (`pi auth login`), `models.json` `apiKey`
  (`$NAME`, literal, `!command`), or `--api-key` on argv (visible to every process; not used).
  OAuth subscriptions (Anthropic, Codex, Copilot) exist (docs) and were not exercised.
  `pi auth check --provider <p> --json` is a local readiness probe: exit 0 `ready`, 1 `not_ready`
  (`credentials_not_configured`), 2 `invalid`. It does not validate the key against the provider.
- **Other env names read by pi** (source): `PI_CODING_AGENT_DIR`, `PI_CODING_AGENT_SESSION_DIR`,
  `PI_PACKAGE_DIR`, `PI_OFFLINE`, `PI_SKIP_VERSION_CHECK`, `PI_SELF_UPDATE_COMMAND`,
  `PI_INSTALLER_API_BASE`, `PI_MANAGED_INSTALL_ROOT`, `PI_CODEMODE_MAX_WORKERS`,
  `PI_CACHE_RETENTION`, `PI_SHARE_VIEWER_URL`, `PI_RADIUS_GATEWAY`, `PI_EXPERIMENTAL`,
  `PI_TIMING`, `PI_STARTUP_BENCHMARK`, TUI names, `HTTP_PROXY`/`HTTPS_PROXY`, `SHELL`, `EDITOR`/`VISUAL`.
  pi sets `AI_AGENT=pi` and `PI_CODING_AGENT=true`, and gives the bash tool `PI_SESSION_ID`,
  `PI_SESSION_FILE`, `PI_PROVIDER`, `PI_MODEL` and `PI_REASONING_LEVEL` (docs).
- **Network at startup.** In print mode, online or `--offline`, the only connection was the
  provider's (`api.deepseek.com:443`). Source: the print/JSON session refreshes model catalogs with
  `allowNetwork: false`. The `pi.dev` latest-version check is in interactive mode only.
  `pi update` and `pi install` reach pi.dev or npm. `enableAnalytics` defaults to false (docs);
  pi-telemetry ships only local `memory`/`metrics`/`noop` sinks. No background self-update was
  seen. `--offline`/`PI_OFFLINE=1` is a cheap belt.
- **Sessions (level 2).**
  - Store: `--session-dir <dir>` (beats `PI_CODING_AGENT_SESSION_DIR`, beats `sessionDir`
    settings, user or hostile project). Without these the store is `<agent-dir>/sessions/`, grouped by cwd (docs, not
    measured). With `--session-dir` the directory is flat:
    `<ISO-timestamp>_<session-id>.jsonl`. `--no-session` keeps nothing.
  - Format: JSONL, version 3, a tree. First line `session {version, id, timestamp, cwd}`, then
    entries each with `id`, `parentId` and `timestamp`: `model_change {provider, modelId}`,
    `thinking_level_change {thinkingLevel}`, and `message {message}` holding the system message
    (with `toolsAdded`), user, assistant (with `model`, `provider`, `usage`, `thinkingLevel`,
    `stopReason`) and `toolResult` messages. The file holds turns, tool calls, results and the
    served model (`pi-cli-1-9/sessions/*.jsonl`). It is appended as the turn runs.
  - Choosing the id: `--session-id <id>` (it must start and end with a letter or digit) reuses
    this cwd's session with that id, else creates one with a stderr warning. `--session <id|path>`
    opens an existing one, matching a full or partial id, and exits 1 when none matches.
  - **Confirmation:** a rejoin's stdout `session` row repeats the stored header: the same `id`,
    the original creation `timestamp`, and the stored `cwd`. A fresh session with the same id gets a new
    `timestamp` (`resume-other-cwd-session-id`). The id alone is **not** unique: the same id in a
    second cwd made a second file in the same directory, and `--session <id>` later resolved to
    it. `--session <file path>` opens exactly that file and runs in the file's own `cwd`.
  - Killed turn (SIGTERM): pi aborts cleanly. It kills the tool's child, appends `toolResult`
    "Command aborted" and an assistant message `stopReason: "aborted"` to the session file, and does
    **not** write those rows to stdout. The session resumes.
- **Updates.** `pi update [self]` exists (`PI_SELF_UPDATE_COMMAND`). Nothing updated itself
  during this record. A version is pinned by the npm prefix install.

## MCP isolation (SI2)

`pi-cli-1-9/support/sentinel.py` is a newline-JSON-RPC stdio MCP server. It appends
`start`, `initialize`, `tools/list`, `tools/call` and `exit` lines naming its scope to
`$LAB/sentinels.log`, which each turn moves to `pi-cli-1-9/<turn>.starts`. The planted extensions also
log `extension-loaded` when pi runs their code. All plants are in one private HOME (`homeI`)
and one workspace `work/iso-parent/ws`. pi has **no per-run MCP config flag**; it reads
`<agent-dir>/mcp.json`, and the trusted project's `<cwd>/.pi/mcp.json`. Extensions add servers
with `pi.registerMcpServer`.

| Scope | Where | How planted |
| --- | --- | --- |
| user | `~/.pi/agent/mcp.json` | `pi mcp add user-sentinel -- python3 sentinel.py user` |
| userext | `~/.pi/agent/extensions/userext.ts` (auto-discovered), `registerMcpServer` | file |
| settingsext | an extension path listed in `~/.pi/agent/settings.json` `extensions` | file |
| package | a local Pi package listed in `~/.pi/agent/settings.json` `packages` | file |
| project | `<cwd>/.pi/mcp.json` | file |
| projext | `<cwd>/.pi/extensions/projext.ts` | file |
| projsettings | an extension path in `<cwd>/.pi/settings.json` `extensions` | file |
| parent | `.pi/mcp.json` in the cwd's parent | file |

Every turn: `-p --mode json --model deepseek/deepseek-flash:off`, the planted HOME, cwd `ws`.
`COLD` = `--agent-dir engine/agent-cold --no-approve --no-extensions --no-mcp --no-skills --no-prompt-templates --no-themes`
(`engine/agent-cold` empty). `L3` = `--agent-dir <engine dir whose mcp.json names engine-hands with "exposure": "direct"> --no-approve --no-extensions -e builtin:mcp --no-builtin-tools --no-skills --no-prompt-templates --no-themes`.

| Case | Flags | Started (code run) | Declared tools |
| --- | --- | --- | --- |
| iso-01, positive control | none | user, userext, settingsext, package | `read, bash, edit, write, codemode` |
| iso-02 / iso-08, positive control, trusted | `--approve` | all but parent: user, project, projsettings, projext, settingsext, userext, package (iso-08: all five extensions' code ran) | |
| iso-03 | `--no-approve` | user, userext, settingsext, package | |
| iso-04 / iso-05 | `--no-mcp` (iso-05 with `--approve`) | no server; stderr `Extension error ... registered, but no loaded extension connects MCP servers` | |
| iso-09 | `--no-mcp --no-approve` | no server, but **userext, settingsext and package extension code ran** | |
| iso-06 / iso-10 | `--no-extensions` (`--approve` / `--no-approve`) | none | |
| iso-07 | `--agent-dir <empty> --approve` | project, projsettings, projext | |
| iso-11 / iso-12 | `--agent-dir <empty> --no-approve` (twice) | none | |
| iso-13, cold | `COLD --no-session` | none | `read, bash, edit, write` |
| iso-14, replacement | iso-13's argv again | none | the same |
| iso-15 | `COLD` with `--approve` in place of `--no-approve` | none | the same |
| iso-16 / iso-17, cold on a session, then resume | `COLD --session-dir engine/sessions-I --session-id ...d001` | none / none; the resume recalled `HERON` with the same header | |
| tools-declared-l1-seat | `COLD` (proxy agent dir) `-e allow-gate.ts --allow-bash ls` | none | proxy: `read, bash, edit, write` |
| iso-19 / iso-20, level 3 | `L3 --no-session` | engine only; its `tools/call` answered | proxy and `toolsAdded`: `mcp__engine_hands__engine_ping, mcp__engine_hands__workspace_exec` only |
| iso-21, level 3 replacement | iso-20's argv again | engine only | the same |
| iso-22 | `--agent-dir <l3> --no-approve --no-builtin-tools` (extensions left on) | engine only | the same two; no codemode or tool_search |
| iso-23, engine server by extension | `L3` with an empty-mcp agent dir plus `-e pi-cli-1-9/support/engine-mcp-ext.ts.txt` | engine-ext only, answered | the same shape |
| iso-24 / iso-25, level 3 on a session, then resume | `L3 --session-dir engine/sessions-L3 --session-id ...e001` | engine only, both; the resume recalled `EGRET` | the same two, both |
| iso-26 | `L3` with `--approve` | engine **and project** started | engine's two only (the project server's default `codemode` exposure is not declared without codemode) |

What this measures:

- A private agent dir (`--agent-dir`/`PI_CODING_AGENT_DIR`) shuts out every user-level source:
  `mcp.json`, auto-discovered extensions, settings extension paths and packages.
- `--no-approve` shuts out every project source (`.pi/mcp.json`, `.pi/extensions`, project
  settings). Nothing is read from a parent `.pi/mcp.json`.
- `--no-mcp` stops server starts but **not extension code**: a user or package extension still
  runs inside pi's process (iso-09). `--no-extensions` stops all of it, and explicit `-e` paths
  (including `-e builtin:mcp`) still load.
- Cold (iso-13, iso-14, iso-15, iso-16, iso-17) and level-3 (iso-19 to iso-25) shapes started no
  planted sentinel, cold, replacement, or on a resume.
- `--no-approve` is load-bearing in the level-3 shape: with `--approve` the project's server
  started (iso-26).
- An engine MCP server must use `"exposure": "direct"` to be declared to the model. The default
  `codemode` exposure needs the codemode extension, and the tool is then reached through JavaScript.

## Level 3 (boxed hands)

- **All native tools off, one MCP server's tools on: yes.** `L3` declared exactly the engine
  server's tools. Proof: the capture proxy (`pi-cli-1-9/capture-proxy.log`, tags iso-20 to iso-26,
  l3-slip, l3-die) and the system message's `toolsAdded`.
- **Naming.** `mcp__<server>__<tool>`, with every character other than letters, digits and `_`
  replaced by `_` (`engine-hands` -> `mcp__engine_hands__workspace_exec`). The stream rows are the
  ordinary ones: `toolcall_*` with that name, `tool_execution_start {toolName, args}`, and
  `tool_execution_end {result {content, details {server, tool}, structuredContent}, isError, durationMs}`.
- **Per-run supply without user config:** (a) `mcp.json` in an engine-owned `--agent-dir`; or
  (b) an engine extension `-e engine-mcp.ts` calling `pi.registerMcpServer` (iso-23). Both measured.
- **No native slip.** Asked to call `bash` and `write` (`l3-native-slip-attempt`), the model
  said they do not exist and used `workspace_exec`; only the two MCP tools were declared. A call to an undeclared
  name ends as `Tool <name> not found` (source `pi-agent-core/dist/agent-loop.js`; not
  provoked live).
- **Models find the tool unprompted** (`l3-dashscope-qwen4max`, `l3-dashscope-glm54`: "how many
  entries are in the cwd?"): both called `mcp__engine_hands__workspace_exec`. The engine's
  standard hands paragraph was not used.
- **Fail-closed:**
  - **Server fails to start** (`l3-server-fails-to-start`, command does not exist): **silent**.
    stderr empty, exit 0, the request declared zero tools, and the model wrote a fake tool call as text.
  - **Server dies mid-call** (`l3-server-dies-mid-call`): `tool_execution_end` `isError: true`,
    `"MCP connection closed"`; the turn ends `stop`, exit 0.
- **The box's reach** through the hands tool was not measured: the lab sentinel runs unboxed on
  the host. pi itself runs on the host (docs `containerization.md` describes the "pi outside,
  tools inside" option).

## Not measured

- macOS; Windows (`powershell` tool).
- `--mode rpc`; interactive mode and its pi.dev version check; `pi update`/`pi install`.
- OAuth/subscription sign-in (Anthropic, Codex, Copilot, Radius) and `auth.json`-stored keys.
- `deepseek-v4-pro` beyond one turn; `kimi-*`, `qwen3.x`, `deepseek-*` through the Qwen token
  plan; the individual and CN token-plan providers; the built-in `qwen-token-plan` against its own
  default host.
- Whether a provider-side model substitution would show as `responseModel` (it never occurred).
- Provider retries (`auto_retry_*` rows), compaction rows, a SIGKILL'd turn.
- The default session store layout (`<agent-dir>/sessions/--<cwd>--/`): every persisted turn used
  `--session-dir` or a hostile `sessionDir`.
- A saved trust decision (`trust.json`) or `defaultProjectTrust: "always"` in an engine agent dir.
- `.agents/skills` in the cwd or an ancestor, and its effect on trust.
- The engine's real `brokkr hands serve`, the box, its egress, process view and host reach.
- Network egress of extensions (pi provides no restriction; `bash` reaches the network freely).
