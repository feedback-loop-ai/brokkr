# opencode 1.19: the headless turn, its refusals, its switches, its sessions and its boxed hands, measured by hand (#1653)

This record backs an `opencode` adapter and `brokkr driver opencode` (decision 0075, levels 1,
2 and 3). `brokkr probe harness` does not know opencode, so every figure was measured by hand.
Each turn's stdout and stderr sit in `opencode-cli-1-19/` byte for byte as the CLI wrote them, with
`<name>.cmd` (argv; key values never appear, the key file is sourced inside the `env -i`
shell), `<name>.exit`, and where relevant `<name>.starts` (the sentinel log of that turn),
`<name>.requests/` (request bodies a local fake endpoint received) or `<name>.strace`.

## Provenance

| Figure | Source |
| --- | --- |
| Every live turn | controller, 2026-12-10, Linux workstation, lab `/var/tmp/probe-opencode` |
| Environment names, config load order, permission and stream code | `strings -n 6` of the installed 1.19.6 binary (a Bun single-file executable that embeds its JavaScript), 2026-12-10; quoted as "code" below and not counted as measured |
| The model catalog | `models.opencode.ai/api.json` as fetched on the first turn into `~/.cache/opencode/models.json`; excerpt in `catalog-providers-excerpt.json` |
| Turns marked **capture** | a fake OpenAI-compatible endpoint on 127.0.0.1 (`tools/capture.py`) that records each request body and answers `READY`, or emits scripted tool calls. No model is called. Used to see the exact tool list, system prompt and request fields opencode sends |

No implementing seat can re-run the live turns without a DeepSeek or DashScope key.

## Host and versions

| Item | Value |
| --- | --- |
| Host | Linux x86-64, Ubuntu 26.04.1 LTS, kernel 7.0.0-38-generic. macOS: not measured |
| opencode | 1.19.6 (`version.ndjson`), npm package `opencode-ai`, installed with `npm i --prefix $LAB/inst opencode-ai@1.19.6`. The package's postinstall hard-links the platform binary (`opencode-linux-x64/bin/opencode`, 215,845,040 bytes, sha256 `aab0a58c…1173`) to `opencode-ai/bin/opencode.exe`; `node_modules/.bin/opencode` links to it. Node is not needed at run time |
| Account | none. opencode has no sign-in for these providers: a provider key in the environment is the credential |
| Keys | `DEEPSEEK_API_KEY` (most turns), `DASHSCOPE_API_KEY` + `DASHSCOPE_BASE_URL` (a DashScope token-plan key, ap-southeast-1) for the named-model turns |
| Environment | every turn under `env -i` with HOME, PATH (`$LAB/inst/node_modules/.bin:<node-bin>:/usr/bin:/bin`), TMPDIR, XDG_CONFIG_HOME/DATA/CACHE/STATE under a private HOME, one provider key, plus the variables named per turn |
| Model | `-m deepseek/deepseek-flash` unless named; `alibaba-token-plan/qwen4-max` and `alibaba-token-plan/glm-5.4` for the DashScope turns |
| Spend | 98 `step_finish` rows across 74 recordings report a total of $0.0256 (DeepSeek); DashScope token-plan turns report cost 0 |

Paths that appear in the recordings: `/var/tmp/probe-opencode/...` (lab, homes, workdirs),
`/usr/bin/bash`, the hostname `ripper` (`ext-read-auto`), uid 1000 and the user name `valentin`
(`tools-turn`, `resume-imported-chosen-id`, `child-env-bash`).

## The turns (level 1)

Unless named, each ran `opencode run --format json -m deepseek/deepseek-flash <prompt>` with stdin
from `/dev/null`, in a fresh workdir under `$LAB/work/`, HOME `$LAB/home-l1`.

| File | Flags or environment beyond the common ones | Exit | What it shows |
| --- | --- | --- | --- |
| `tool-less-turn` | none | 0 | `step_start`, `text` (`READY`), `step_finish` (`reason: stop`, tokens, cost). No init row, no result row, no model name |
| `stdin-prompt-turn` | no positional prompt, prompt on stdin | 0 | stdin is read as the prompt when it is not a TTY |
| `stdin-and-argv-turn`, `export-stdin-and-argv` | positional prompt and stdin | 0 | stored user text is `"<argv>"\n<stdin>`: argv first, wrapped in double quotes because it has a space, then stdin |
| `stdin-open-pipe` | stdin a pipe held open | 124 | blocks reading stdin before any model call (20 s bound) |
| `empty-prompt` | no prompt, stdin `/dev/null` | 1 | stderr `\e[91m\e[1mError: \e[0mYou must provide a message or a command` |
| `tools-turn` | none (default permissions) | 0 | `tool_use` rows for `write` and `bash` (`ls -1 && id -u`), each with `state.status: completed`, `input`, `output`; two steps, the first `reason: tool-calls` |
| `denied-command-deny` | `OPENCODE_CONFIG_CONTENT={"permission":{"bash":{"*":"deny","ls *":"allow"}}}` | 0 | `ls -1` ran; `id -u` and `touch probe2.txt` are `tool_use` rows with `status: error`, "The user has specified a rule which prevents you from using this specific tool call. Here are some of the relevant rules [...]"; the turn went on and ended `reason: stop`; no file |
| `denied-command-deny-auto` | the same, plus `--auto` | 0 | identical outcome: a deny rule holds under `--auto` |
| `denied-command-ask` | `{"bash":{"*":"ask","ls *":"allow"}}`, no `--auto` | 0 | **soft denial**: `id -u` is a `tool_use` error "The user rejected permission to use this specific tool call." and the turn **stops there**: the last row is `step_finish` with `reason: tool-calls`, no final text, `touch` never tried. stderr: `\e[93m\e[1m! \e[0mpermission requested: bash (id -u); auto-rejecting` |
| `denied-command-ask-auto` | the ask rule, plus `--auto` | 0 | all three ran; `probe2.txt` created |
| `allow-list-two` | `{"bash":{"*":"deny","ls *":"allow","touch *":"allow"}}` | 0 | `ls -1` and `touch p3.txt` ran; `rm -f p3.txt.nope` refused as a rule error |
| `allow-list-chained` | `{"bash":{"*":"deny","ls *":"allow"}}` | 0 | `ls -1 && touch chained.txt` and `ls -1 $(touch subst.txt)` both refused: a chained or substituted command is not admitted by its first word |
| `ext-read-default` (capture, scripted `read /etc/hostname`) | default permissions | 0 | soft denial again: `external_directory` defaults to ask, stderr `permission requested: external_directory (/etc/*); auto-rejecting`, the turn stops |
| `ext-read-deny` (capture) | `{"permission":{"external_directory":"deny"}}` | 0 | a rule error; the turn continues to `stop` |
| `ext-read-auto` (capture) | `--auto` | 0 | the read succeeded (`ripper`) |
| `named-model-qwen4max-high`, `export-named-model` | `-m alibaba-token-plan/qwen4-max --variant high`, `OPENCODE_CONFIG_CONTENT={"provider":{"alibaba-token-plan":{"options":{"baseURL":"{env:DASHSCOPE_BASE_URL}","apiKey":"{env:DASHSCOPE_API_KEY}"}}}}` | 0 | `READY`, reasoning 12 tokens, cost 0. The export names `providerID alibaba-token-plan`, `modelID qwen4-max`, `variant high` |
| `named-model-glm54-max` | `-m alibaba-token-plan/glm-5.4 --variant max`, the same config | 0 | `READY`, reasoning 23 tokens |
| `thinking-turn` | `--thinking --variant high` | 0 | adds a `reasoning` row (`part.type: reasoning`, `text`) before `text` |
| `bad-variant`, `export-bad-variant` | `--variant bogus` | 0 | accepted without a word; stored `variant: "bogus"`; the request carried no effort field (`variant-bogus-request`) |
| `variant-*-request` (capture: the deepseek or alibaba-token-plan `baseURL` pointed at the fake endpoint) | `--variant` none, low, medium, high, max, bogus; qwen4-max none, low, high, xhigh, max | 0 | a variant becomes `reasoning_effort: <v>` only when the catalog lists it for the model (deepseek-flash: low, high, max; qwen4-max: none, low, high, xhigh); any other value (`medium` on deepseek, `max` on qwen4-max, `bogus`) is dropped silently |
| `unknown-model`, `unknown-model-logs` | `-m deepseek/no-such-model` | 1 | stdout one `error` row: `UnknownError`, "Unexpected server error. Check server logs for details.", `ref`. The cause is only in the log: `ProviderModelNotFoundError: Model not found: deepseek/no-such-model.` |
| `unknown-provider`, `unknown-provider-logs` | `-m nosuchprovider/x` | 1 | the same shape; log `Model not found: nosuchprovider/x.` |
| `deprecated-model`, `deprecated-model-debug` | `-m deepseek/deepseek-v4-flash` (in the catalog with `status: deprecated`) | 1 | the same shape: a deprecated catalog entry is not offered ("Did you mean: deepseek-flash, deepseek-v4-pro?") |
| `no-key-named` | no key, `-m deepseek/deepseek-flash` | 1 | the same `UnknownError` row; log `Model not found: deepseek/deepseek-flash.` A provider with no key is not loaded |
| `no-key-no-model` | no key, no `-m` | **0** | **silent substitution**: answered `READY` on `opencode/big-pickle`, OpenCode's free hosted model, with no key at all. Nothing in stdout names the model; the log does |
| `key-no-model` | DeepSeek key, no `-m` | 0 | served `deepseek/deepseek-v4-pro` (log) |
| `no-key-enabled-providers` | no key, no `-m`, `{"enabled_providers":["deepseek"]}` | 1 | `ProviderNoProvidersError: No providers are available`: the free fallback is shut off |
| `bad-key` | `DEEPSEEK_API_KEY=invalid-key-for-probe` | 1 | one `error` row: `APIError`, `statusCode 401`, the provider's message (which echoes the key's last four characters), response headers and body, `metadata.url` |
| `bad-flag` | `--no-such-flag` | 1 | stdout empty; stderr is the `run` usage text only, no line naming the flag |
| `bad-format` | `--format stream-json` | 1 | the same |
| `invalid-config-content` | malformed `OPENCODE_CONFIG_CONTENT` | 1 | stderr names the source and the parse error with a caret |
| `bundled-catalog-deepseek` (+ `.strace`) | fresh HOME with an empty cache dir, `OPENCODE_DISABLE_MODELS_FETCH=1`, no `OPENCODE_MODELS_PATH`; `opencode models deepseek --verbose` | 0 | no inet connect; the cache stayed empty (only `bin/`), so the catalog bundled in the binary was used. Lists `deepseek-flash` and `deepseek-v4-pro`, both `status: active`, each with `variants` `low`, `high`, `max` (`reasoningEffort`), the same as the live catalog |
| `bundled-catalog-alibaba-token-plan` (+ `.strace`) | the same HOME, key passed as `ALIBABA_TOKEN_PLAN_API_KEY`; `opencode models alibaba-token-plan --verbose` | 0 | no inet connect. 26 models, but **not `qwen4-max`, `glm-5.4` or `kimi-k3.1-pro`**; it has `qwen3.8-max` (low, medium, xhigh), `glm-5.3` (low, high, max), `glm-5`, `kimi-k2.5`, `MiniMax-M2.5`. Its API host is `token-plan.ap-southeast-1.maas.aliyuncs.com` |
| `live-catalog-alibaba-token-plan` | `home-l1`'s fetched `models.json`, fetch off | 0 | the live catalog: 26 models including `qwen4-max` (none, low, high, xhigh), `glm-5.4` (low, high, max), `kimi-k3.1-pro` (low, medium, high, max); API host `token-plan.maas.qwencloudapi.com` |
| `bundled-catalog-qwen4max-turn` | bundled catalog, `-m alibaba-token-plan/qwen4-max` | 1 | `UnknownError`; log `Model not found: alibaba-token-plan/qwen4-max. Did you mean: MiniMax-M2.5, qwen3.7-max, qwen3.8-max?` No model call |
| `bundled-catalog-deepseek-flash-variant-{max,medium}` (capture: deepseek `baseURL` pointed at the fake endpoint) | bundled catalog, `--variant max` / `medium` | 0 | `reasoning_effort: max` sent; `medium` dropped, as with the live catalog |
| `token-plan-default-host` (+ `.strace`), `export-token-plan-default-host` | fresh engine HOME, catalog fetch on, DashScope key passed as `ALIBABA_TOKEN_PLAN_API_KEY` (no `DASHSCOPE_*`), engine flags, `--pure`, `OPENCODE_CONFIG_CONTENT={"enabled_providers":["alibaba-token-plan"]}`, `-m alibaba-token-plan/qwen4-max` | 0 | answered `READY` (reasoning 11 tokens, cost 0) on the provider's default host: DNS for `token-plan.maas.qwencloudapi.com` (plus `models.opencode.ai` and `registry.npmjs.org`). Export: `alibaba-token-plan` / `qwen4-max`. No `baseURL` override is needed with the live catalog |
| `title-flag-turn` | `--title probe --print-logs` | 0 | no `small=true` (title) model call in the log |
| `port-flag-turn` | `--port 45991` under `strace -e bind,listen` | 0 | no `bind` or `listen` on any inet socket: a non-attach `run` serves itself in process (on a name of its own that never leaves the process) and opens no listener, with or without `--port` |
| `tools-turn.strace` | `strace -e bind,listen` | 0 | the same: only netlink binds |

## Facts

- **Headless mode** is `opencode run [message..]`. `--format json` writes one JSON object per
  line on stdout. Help and usage go to stderr. There is no `-p`/print flag.
- **The stream** (code: the `run` handler; every type below was seen except where noted).
  Each row is `{"type", "timestamp" (ms), "sessionID", ...}`:
  - `step_start`: `part` `{id, messageID, sessionID, type:"step-start", snapshot?}`. `snapshot`
    (a git tree hash) appears when the workdir is a git repository.
  - `text`: `part.text` is the answer text, emitted once the text part ends; `part.time.start/end`.
  - `reasoning`: only with `--thinking`.
  - `tool_use`: emitted when a tool part completes or errors: `part` `{type:"tool", tool,
    callID, state:{status:"completed"|"error", input, output | error, metadata, title, time}}`.
    No row for a pending or running tool.
  - `step_finish`: `part` `{reason:"stop"|"tool-calls", tokens:{total, input, output,
    reasoning, cache:{read, write}}, cost}`. One per model step; the turn's last row on success.
  - `error`: `{error:{name, data:{message, ...}}}` (`UnknownError` with a `ref`, `APIError`
    with `statusCode`, `responseBody`, `metadata.url`).
  - **There is no init row and no result row.** No row names the served model, the tool list
    or the version. The session id is on every row.
- **Tokens and cost are real numbers**: per step, from the provider's usage; cost is computed
  from the catalog's prices (DeepSeek) and is 0 where the catalog prices a model at 0 (the
  DashScope token plan). The turn's total is the sum of its `step_finish` rows; the export's
  `info.cost` equals it. Not in any row: the hidden title-generation call (below).
- **The served model** is named only in the session store: `opencode export <id>` gives
  `info.model {id, providerID, variant}` and each assistant message's `modelID`,
  `providerID`, `variant`; the same is in SQLite (`session.model`, `message.data`). With
  `--print-logs`, stderr names it (`message=stream providerID=… modelID=…`).
- **Model selection.** An explicit `-m provider/model` that is unknown, deprecated, or whose
  provider has no key exits 1 with an `UnknownError` row whose only words are "Unexpected server
  error"; the cause (`ProviderModelNotFoundError`) is in the log (`--print-logs` puts it on
  stderr). With no `-m`, opencode chooses: `deepseek-v4-pro` with a DeepSeek key, and with no
  key at all the free `opencode/big-pickle` (exit 0). `enabled_providers` in the config shuts
  the fallback off.
- **Efforts.** `--variant <v>` is passed through only when the catalog lists `<v>` among the
  model's `reasoning_options` efforts, as `reasoning_effort` on the request; any other value is
  dropped with exit 0 and stored as given. deepseek-flash and deepseek-v4-pro list `low`,
  `high`, `max`; qwen4-max `none`, `low`, `high`, `xhigh`; glm-5.4 `low`, `high`, `max`;
  qwen3.8-max `low`, `medium`, `xhigh` (catalog, `catalog-providers-excerpt.json`).
- **Providers.** The catalog (329 providers) has `deepseek` (`https://api.deepseek.com`,
  `DEEPSEEK_API_KEY`; models `deepseek-flash`, `deepseek-v4-pro`, plus `deepseek-v4-flash`
  deprecated and `deepseek-v4-flash-vision-exp`, which `opencode models` does not list) and
  Alibaba: `alibaba` (dashscope-intl compatible-mode, `DASHSCOPE_API_KEY`), `alibaba-cn`,
  `alibaba-coding-plan(-cn)` (`ALIBABA_CODING_PLAN_API_KEY`) and `alibaba-token-plan(-cn)`
  (`ALIBABA_TOKEN_PLAN_API_KEY`, 26 models listed: qwen4-max, qwen3.8-max, glm-5.4, glm-5.3,
  kimi-k3.1-pro, deepseek-v4-pro, …; `models-alibaba-token-plan`). The token-plan key used
  here was first reached by overriding `provider.alibaba-token-plan.options.baseURL` and
  `apiKey` with `{env:…}` references in the engine's config (regional host
  `token-plan.ap-southeast-1.maas.aliyuncs.com`). It also answers on the live catalog's default
  host `token-plan.maas.qwencloudapi.com` with no override when passed as
  `ALIBABA_TOKEN_PLAN_API_KEY` (`token-plan-default-host`). `{env:NAME}` substitution works
  inside `OPENCODE_CONFIG_CONTENT`, so no key is written to a file.
- **Tools.** Offered to the model by default (capture, `cap-default-tools`): `bash`, `edit`,
  `glob`, `grep`, `read`, `skill`, `task`, `todowrite`, `webfetch`, `write`. `question` and
  `plan_*` are denied by `run` itself. Code also has `websearch` (Exa, behind
  `OPENCODE_ENABLE_EXA`), an LSP tool and plan mode behind experimental flags.
  - `tools: {"webfetch": false}` removes `webfetch` from the request (`cap-tools-webfetch-false`).
  - `tools: {"*": false}` sends no tools (`cap-tools-star-false`); so do all ten named false and
    `permission: {"*": "deny"}`.
  - `permission: {"*":"deny","bash":"allow"}` offers `bash` alone; `OPENCODE_PERMISSION=
    {"*":"deny","read":"allow"}` offers `read` alone (`cap-opencode-permission-env`).
  - A tool call the model emits for a tool that was not offered is answered with a tool error
    "Model tried to call unavailable tool 'invalid'. Available tools: …" and not run
    (`l3-scripted-native-slip`: `bash`, `write`, `webfetch` emitted by a scripted endpoint; no file).
  - Code: `tools: {x: false}` is rewritten to `permission: {x: "deny"}` (`write`, `edit`,
    `patch` all map to `edit`).
- **Permissions.**
  - The `permission` block takes `allow`, `ask` or `deny` per tool, or per pattern for
    `bash` (and `external_directory`, `read`, …). Patterns are globs on the full command;
    `ls *` matched `ls -1` and refused `ls -1 && touch …` and `ls -1 $(touch …)`.
  - Defaults (`debug-agent-build`): `*` allow, `external_directory` ask (outside the workdir,
    except opencode's own tool-output and tmp dirs), `doom_loop` ask, `read` of `*.env` and
    `*.env.*` ask.
  - `deny`: a `tool_use` error with the matching rules quoted; the turn continues; exit 0.
  - `ask` without `--auto`: auto-rejected; a `tool_use` error "The user rejected permission…";
    **the turn ends there** (last `step_finish.reason` is `tool-calls`, no final text); one
    stderr line `! permission requested: <perm> (<pattern>); auto-rejecting`; exit 0. The stored
    assistant messages carry `finish: tool-calls` and no error.
  - `--auto` (also hidden `--yolo`, `--dangerously-skip-permissions`) approves every `ask`
    once; it does not override `deny`.
  - Transports: `OPENCODE_CONFIG_CONTENT`, `OPENCODE_CONFIG` (a file), `OPENCODE_PERMISSION`
    (JSON merged into `permission`), or any config layer.
- **Config layers** (code, `Config.loadInstanceState`; measured where a turn is cited), later
  wins key by key (deep merge; `mcp: {}` in a later layer does **not** remove servers from an
  earlier one, `iso-02`):
  1. remote `.well-known/opencode` for each `wellknown` entry in `auth.json`;
  2. global `$XDG_CONFIG_HOME/opencode/{config.json,opencode.json,opencode.jsonc}`;
  3. `OPENCODE_CONFIG` (a file path);
  4. project `opencode.json(c)` from the workdir up to the git root, or up to `/` outside a
     repository (unless `OPENCODE_DISABLE_PROJECT_CONFIG`);
  5. `opencode.json(c)` in each `.opencode` directory from the workdir up to the git root
     (unless `OPENCODE_DISABLE_PROJECT_CONFIG`), in `~/.opencode`, and in `OPENCODE_CONFIG_DIR`;
     plus agents, commands and plugins from those directories;
  6. `OPENCODE_CONFIG_CONTENT`;
  7. the account's remote config, if signed in to an OpenCode console org;
  8. managed: `/etc/opencode/opencode.json(c)` on Linux (`/Library/Application
     Support/opencode` on macOS), overridable for tests by `OPENCODE_TEST_MANAGED_CONFIG_DIR`;
     loaded under every flag (`iso-07`). No `/etc/opencode` exists on this host;
  9. `OPENCODE_PERMISSION`.
- **A hostile repository's config is obeyed unless switched off.** A workdir `opencode.json`
  setting `provider.deepseek.options.baseURL` to another endpoint sent the DeepSeek request,
  with its key, there (`hostile-project-baseurl`: the fake endpoint received the request).
  `OPENCODE_DISABLE_PROJECT_CONFIG=1` ignored it (`hostile-project-baseurl-disabled`: DeepSeek
  answered). A project `instructions` entry and project MCP servers, skills and plugins load the
  same way (below).
- **The repository's `AGENTS.md` through `instructions`, with project config off** (capture,
  git workdir holding `AGENTS.md` with marker `CTX-REPO-AGENTS` and a hostile `opencode.json`
  that sets `provider.capture` and `provider.deepseek` `baseURL` to a second fake endpoint,
  `instructions: ["hostile.md"]` and an MCP sentinel; full engine shape):
  - `instructions-abs`: `"instructions":["<workdir>/AGENTS.md"]` in `OPENCODE_CONFIG_CONTENT`:
    the marker is in the system prompt; the hostile instructions marker is not, the hostile
    sentinel did not start, and the second endpoint received nothing.
  - `instructions-rel`: `"instructions":["AGENTS.md"]`: the marker is **not** in the prompt.
    With project config off a relative entry is looked up in the global config dir, not the
    workdir (code: `globUp(…, config, config)`).
  - `instructions-none-control`: no `instructions`: no marker.
  - `instructions-abs-project-on-control`: the same as `instructions-abs` without
    `OPENCODE_DISABLE_PROJECT_CONFIG`: the hostile instructions loaded and the hostile sentinel
    started, but the request still went to the engine's endpoint, because the engine's
    `OPENCODE_CONFIG_CONTENT` (a later layer) sets `provider.capture.options.baseURL` itself.
    A redirect is therefore only possible for a provider key the engine does not set
    (`hostile-project-baseurl`).
- **Context files** (capture, markers in the system prompt):
  - Default (`cap-context-default`, a workdir outside any repository): the global
    `~/.config/opencode/AGENTS.md`, every `AGENTS.md` from the workdir **up to `/`** (the parent
    directory's was loaded), the project config's `instructions` file, and skills from
    `~/.claude/skills`, `<ws>/.claude/skills` and `<ws>/.agents/skills`. `CLAUDE.md` and
    `CONTEXT.md` are fallbacks used only when no `AGENTS.md` is found (code); likewise
    `~/.claude/CLAUDE.md` only when there is no global `AGENTS.md`.
  - In a git repository (`cap-context-git`) the walk stops at the repository root: the
    `AGENTS.md` above it and the `opencode.json` above it were not loaded.
  - With `OPENCODE_DISABLE_PROJECT_CONFIG=1 OPENCODE_DISABLE_CLAUDE_CODE=1
    OPENCODE_DISABLE_EXTERNAL_SKILLS=1` (`cap-context-disabled`) only the global
    `AGENTS.md` in the (engine-owned) HOME remained. A `customize-opencode` skill is built in.
- **Auth and credentials** (code; the env route measured):
  - A provider is loaded when one of its catalog `env` names is set (`DEEPSEEK_API_KEY`,
    `DASHSCOPE_API_KEY`, `ALIBABA_TOKEN_PLAN_API_KEY`, …) or when `auth.json` or the config
    holds a key. `{env:NAME}` and `{file:path}` references work in config values.
  - `$XDG_DATA_HOME/opencode/auth.json` (written 0600 by `opencode auth login`) holds
    `api`, `oauth` and `wellknown` entries; `OPENCODE_AUTH_CONTENT` replaces it wholesale.
    `OPENCODE_API_KEY` is the OpenCode (Zen) provider's key; `OPENCODE_CONSOLE_TOKEN` is set from
    a console login. None of these was exercised.
  - There is no signed-out state: with no credential the free OpenCode provider answers.
- **Every tool child sees the provider key.** A `bash` call listed its environment
  (`child-env-bash`, names only): `DEEPSEEK_API_KEY` (35 characters), every `OPENCODE_*`
  variable including `OPENCODE_CONFIG_CONTENT`, `AGENT=1`, `OPENCODE=1`, `OPENCODE_PID`, HOME,
  PATH, TMPDIR and the XDG names. opencode sets `AGENT`, `OPENCODE`, `OPENCODE_PID`.
- **Network at startup** (`strace` of connect and DNS):
  - Cold (`net-cold-turn`; its strace is not kept here, 932 KB): DNS for `models.opencode.ai` (the catalog, 6.9 MB into
    `~/.cache/opencode/models.json`), `registry.npmjs.org` (installing `@opencode-ai/plugin`
    into each writable config directory that has no `node_modules`; `~/.npm` cache written),
    and `api.deepseek.com`.
  - `OPENCODE_DISABLE_MODELS_FETCH=1` stops the catalog fetch (`net-models-off-only`); the
    cached file or, with none, a catalog bundled in the binary is used
    (`models-bundled-snapshot` lists the same two DeepSeek models). The bundled catalog is
    older than the live one: it lacks `alibaba-token-plan/qwen4-max`, `glm-5.4` and
    `kimi-k3.1-pro`, and names a different token-plan host (`bundled-catalog-*`). A cached
    `models.json` is also refreshed by any later turn run without the switch (`home-l1`'s file
    was rewritten at 15:19). `OPENCODE_MODELS_PATH`
    pins it to a file and `OPENCODE_MODELS_URL` moves it (code).
  - The npm install is skipped for a config directory that is not writable (code; measured:
    with `~/.config/opencode` mode 0555 and the catalog fetch off, `net-quiet-turn` resolved
    only `api.deepseek.com`). It also runs in a project's `.opencode/` when project config is
    on, writing `node_modules`, `package.json`, `package-lock.json` and `.gitignore` there
    (23 MB). When a plugin must be loaded and a directory lacks `node_modules`, the turn waits
    for that install: `iso-00-positive-control-first-hang` and
    `iso-12a-resume-positive-control-npm-wait` produced no output before their bound (exit 124).
  - The update check is in the TUI path and is turned off by `OPENCODE_DISABLE_AUTOUPDATE` or
    `autoupdate: false` (code); no `run` turn contacted an update host.
  - Telemetry: only OTLP when `OTEL_EXPORTER_OTLP_ENDPOINT` is set (code). Session sharing is
    discontinued in this version (code).
- **No listener.** `run` without `--attach` opens no socket (`port-flag-turn`,
  `tools-turn.strace`); `--port` is ignored there. `serve`/`web`/`attach` default to
  `127.0.0.1`; `--mdns` would bind `0.0.0.0` (help).
- **Hidden title call.** A new session whose title is the default makes an extra model call
  (agent `title`, `small=true`) on the small model, or on the session's own model when no small
  model is configured. It is not in the stream. `--title <text>` skips it (`title-flag-turn`).
- **Snapshots.** In a git workdir opencode keeps a shadow git under
  `$XDG_DATA_HOME/opencode/snapshot/<project>/<hash>` and puts its tree hash on `step_start`;
  config `snapshot: false` turns it off (code).
- **SIGTERM.** opencode exits with 143 at once on SIGTERM when idle or mid-turn (`killed-turn`:
  0.1 s), but a `bash` tool child runs in **its own session and process group** (setsid) and
  survives: `sleep 45 && echo slept > slept.txt` finished after the kill and wrote the file.
  While a first-run npm install was in progress, the process ended 42 s after `timeout`'s
  SIGTERM (`iso-00`: bound 120 s, ended at 162 s); whether the signal or the install's end
  ended it is not separated.
- **Environment names in the binary** (`binary-env-names.txt`, 79 names). The ones that matter
  for isolation: `OPENCODE_CONFIG`, `OPENCODE_CONFIG_CONTENT`, `OPENCODE_CONFIG_DIR`,
  `OPENCODE_DISABLE_PROJECT_CONFIG`, `OPENCODE_DISABLE_CLAUDE_CODE` (= `_PROMPT` + `_SKILLS`),
  `OPENCODE_DISABLE_EXTERNAL_SKILLS`, `OPENCODE_PURE` (= `--pure`), `OPENCODE_DISABLE_DEFAULT_PLUGINS`,
  `OPENCODE_PERMISSION`, `OPENCODE_DISABLE_MODELS_FETCH`, `OPENCODE_MODELS_PATH`,
  `OPENCODE_MODELS_URL`, `OPENCODE_DISABLE_AUTOUPDATE`, `OPENCODE_DB`, `OPENCODE_AUTH_CONTENT`,
  `OPENCODE_TEST_MANAGED_CONFIG_DIR`, `OPENCODE_TEST_HOME`, `OPENCODE_DISABLE_LSP_DOWNLOAD`,
  `OPENCODE_DISABLE_AUTOCOMPACT`, `OPENCODE_SERVER_PASSWORD`/`_USERNAME`. HOME and
  `XDG_{CONFIG,DATA,CACHE,STATE}_HOME` place every store (`debug-paths`).

## MCP isolation (SI2)

`tools/sentinel.py` is a stdio MCP server that appends `start <scope> pid ppid cwd parent` to
`sentinels.log` when it starts and `call <scope> <tool> <args>` on each `tools/call`; each turn's
log is its `.starts` file. Plugin sentinels are JS plugins that append `plugin-load <scope>` when
loaded. Every isolation turn used the capture endpoint (no model call), so `.requests/` shows the
MCP tools actually offered. MCP tools are offered as `<server>_<tool>`.

| Scope | Where it was planted |
| --- | --- |
| global | `$HOME/.config/opencode/opencode.json`, `mcp` |
| homedot | `$HOME/.opencode/opencode.json` |
| project | `<ws>/opencode.json` (ws is a git repository) |
| projectdot | `<ws>/.opencode/opencode.json` |
| above-git-root | `opencode.json` in the directory above the repository |
| envconfig | the file named by `OPENCODE_CONFIG` |
| envconfigdir | `opencode.json` in `OPENCODE_CONFIG_DIR` |
| managed | `opencode.json` in `OPENCODE_TEST_MANAGED_CONFIG_DIR` (stands in for `/etc/opencode`) |
| claudemcp | `<ws>/.mcp.json` (Claude Code's format) |
| claudeuser | `$HOME/.claude.json` `mcpServers` |
| plugin-global | `$HOME/.config/opencode/plugins/sentinel.js` |
| plugin-project | `<ws>/.opencode/plugins/sentinel.js` |

The engine shape below is: HOME and XDG dirs under an engine-owned `$LAB/home-engine` (nothing
planted), `OPENCODE_DISABLE_PROJECT_CONFIG=1 OPENCODE_DISABLE_CLAUDE_CODE=1
OPENCODE_DISABLE_EXTERNAL_SKILLS=1 OPENCODE_DISABLE_MODELS_FETCH=1 OPENCODE_DISABLE_AUTOUPDATE=1`,
`--pure`, and the engine's config in `OPENCODE_CONFIG_CONTENT`. All turns used the same workdir
`$LAB/work/iso/ws`.

| Turn | HOME | Flags | Started | MCP tools offered |
| --- | --- | --- | --- | --- |
| `iso-01-positive-control` | planted | none; `OPENCODE_CONFIG`, `OPENCODE_CONFIG_DIR`, `OPENCODE_TEST_MANAGED_CONFIG_DIR` set | global, homedot, project, projectdot, envconfig, envconfigdir, managed; plugin-global, plugin-project | the seven |
| `iso-02-planted-home-flags` | planted | engine flags and `--pure`, `"mcp":{}` | **global, homedot** | those two |
| `iso-03-engine-home-cold` | engine | engine shape, `"mcp":{}` | none | none |
| `iso-04-engine-home-replacement` | engine | `iso-03`'s argv again | none | none |
| `iso-05-engine-home-pure-only` | engine | `--pure` only | project, projectdot (no plugin) | those two |
| `iso-06-engine-home-no-pure` | engine | engine env flags, no `--pure` | none (no plugin) | none |
| `iso-07-engine-home-managed` | engine | engine shape plus `OPENCODE_TEST_MANAGED_CONFIG_DIR` | **managed** | managed |
| `iso-08-engine-carriage-cold` | engine | engine shape, `mcp` naming `brokkr-engine-sentinel` | engine only | `brokkr-engine-sentinel_engine_ping` |
| `iso-09-engine-carriage-replacement` | engine | `iso-08`'s argv again | engine only | the same |
| `iso-10-resume-cold-empty` | engine | engine shape, `-s <id>` | none | none |
| `iso-11-resume-engine-carriage` | engine | engine shape with the engine server, `-s <id>` | engine only | the engine's |
| `iso-12-resume-positive-control` | engine | no flags, `-s <id>` | project, projectdot, plugin-project | project, projectdot |

- Never read in any turn: `.mcp.json`, `~/.claude.json`, and `opencode.json` above the git root.
- **HOME scope cannot be shut out by a flag** (`iso-02`): the engine must own HOME and the
  XDG dirs. No env var or flag ignores the global config dir or `~/.opencode`.
- `OPENCODE_DISABLE_PROJECT_CONFIG=1` alone shuts out the project file, `.opencode/` config and
  `.opencode/plugins` (`iso-06`); `--pure` alone shuts out plugins but not the project's MCP
  (`iso-05`).
- **The managed scope loads under every flag** (`iso-07`). On a host with
  `/etc/opencode/opencode.json` naming MCP servers they would start in every seat; this host has
  none. opencode does not refuse to run when it is present (unlike Claude's managed-mcp refusal).
- `OPENCODE_CONFIG`, `OPENCODE_CONFIG_DIR` and `OPENCODE_TEST_MANAGED_CONFIG_DIR` are scopes
  only if the engine passes them; under `env -i` they are absent.
- **Carriage.** A local server named in `OPENCODE_CONFIG_CONTENT` starts in the workdir as the
  turn's own child, cold, replacement and resume, and its tools are offered as `<server>_<tool>`.
  Under default permissions (`*` allow) its calls need no grant. Live: `l3-hands-call`.

## Level 2: sessions and resume

| File | Flags beyond the engine shape (`OPENCODE_DB=$LAB/l2store/sessions.db`, `enabled_providers: ["deepseek"]`, `--pure`) | Exit | What it shows |
| --- | --- | --- | --- |
| `resume-cold` | `--title l2`, "The code word is PELICAN…" | 0 | session `ses_d9fec988dffegkFyftU7NRmQvj` |
| `resume-warm` | `-s ses_d9fec988…` | 0 | answer `PELICAN`; every row carries the same `sessionID` |
| `resume-unknown-id` | `-s ses_00000000000000000000000000` | 1 | stdout empty; stderr `\e[91m\e[1mError: \e[0mSession not found`. No new session |
| `resume-other-cwd`, `resume-other-cwd-logs` | `-s` from a different working directory | 124 | the turn ran in the session's own directory and the model answered (stored), but `run` printed nothing and never exited (bounds 150 s and 60 s) |
| `resume-other-cwd-dir-flag` | `--dir <session dir> -s …` from elsewhere | 0 | answered `NACILEP`; same `sessionID` |
| `resume-fork` | `-s … --fork` | 0 | a new id (`ses_d9fe8c945ffe…`) carrying the history: answered `PELICAN`; title `l2 (fork #1)` |
| `session-import-chosen-id`, `resume-imported-chosen-id` | `opencode import` of a crafted export with id `ses_brokkrchosen0000000000001` and the source's message ids | 0, 0 | import printed "Imported session: …" but kept no message (the ids collided with the source's); the resumed turn had no history and did not know the word |
| `session-import-chosen-id-2`, `resume-imported-chosen-id-2` | the same with fresh message and part ids, id `…0002` | 0, 0 | the history was kept; answered `PELICAN`; every row carries the chosen id |
| `killed-turn-early` | SIGTERM before the first tool | 143 | stdout empty |
| `killed-turn` | SIGTERM during `bash` `sleep 45 && echo slept > slept.txt` | 143 | stdout one `step_start`; the store keeps the assistant message with no `finish` and the tool part `status: running`; the `bash` child survived and wrote `slept.txt` |
| `resume-after-kill` | `-s <killed id>` | 0 | rejoined: the model said the command "was interrupted and did not finish"; the stale part stays `running` in the store |
| `session-export-resumed`, `session-export-tools-turn` | `opencode export <id>` | 0 | the full session as JSON on stdout; stderr `Exporting session: <id>` |
| `session-list-json` | `opencode session list --format json` | 0 | id, title, created, updated, projectId, directory |
| `session-store-l2.rows.jsonl` | the rows of the SQLite store's `session`, `message` and `part` tables, one JSON object per row | | the raw transcript store. The SQLite file itself is kept in the controller's lab, not here: a database file in the tree would make every `.db` a doc names read as a repository path |

- **Store.** One SQLite file, `$XDG_DATA_HOME/opencode/opencode.db`, or the path in
  `OPENCODE_DB` (measured: with it set, nothing was written to the data dir's `opencode.db`).
  Tables include `session` (id, directory, title, model JSON `{id, providerID, variant}`, cost and
  token totals, permission JSON, agent), `message` (`data` JSON: role, `modelID`, `providerID`,
  `variant`, tokens, cost, `finish`, `error`) and `part` (`data` JSON: `text`, `reasoning`,
  `step-start`, `step-finish`, `tool` with `state.input/output/error/status`). It holds the turns,
  tool calls, their results and the served model of every assistant message.
- **Confirmation.** On a rejoin, every row's `sessionID` is the id passed; the export of that
  id shows the new turn appended, and each assistant message names the served model.
- **Choosing an id up front.** `run` has no flag for it. `opencode import <file>` accepts an
  export with any `ses_…` id, and `run -s <that id>` rejoins it. An import whose message or part
  ids already exist keeps those messages out silently.
- **Directory binding.** A session belongs to the directory it was made in; rejoin from that
  directory or pass `--dir`. Otherwise the turn runs but `run` hangs.
- Sessions also hold `snapshot` hashes for git workdirs (data dir `snapshot/`).

## Level 3: native tools off, the engine's MCP server on

Shape: the engine shape above plus, in `OPENCODE_CONFIG_CONTENT`,
`"mcp":{"brokkr-hands":{"type":"local","command":[…,"sentinel.py","hands","exec"],"enabled":true}}`
and either `"tools":{"*":false,"brokkr-hands_*":true}` or
`"permission":{"*":"deny","brokkr-hands_workspace_exec":"allow"}`.

| File | Model | Exit | What it shows |
| --- | --- | --- | --- |
| `l3-cap-tools-star-off-mcp-on` | capture | 0 | the request offers exactly one tool: `brokkr-hands_workspace_exec` |
| `l3-cap-perm-star-deny-mcp-allow` | capture | 0 | the same, with the permission form |
| `l3-hands-call` | deepseek-flash | 0 | `tool_use` row `tool: "brokkr-hands_workspace_exec"`, `input.command`, `output` = the server's text; the server logged the `tools/call`; `made-by-hands.txt` created in the workdir (the server's cwd); the answer quoted the stdout |
| `l3-hands-qwen4max` | qwen4-max, `--variant low` | 0 | asked only "with the tools you have", the model chose `brokkr-hands_workspace_exec` and answered `2` |
| `l3-native-slip` | deepseek-flash | 0 | asked to call `bash` and `write` anyway, the model declined and listed `brokkr-hands_workspace_exec` as its only tool |
| `l3-scripted-native-slip` | capture, scripted calls to `bash`, `write`, `webfetch` | 0 | each refused as "Model tried to call unavailable tool 'invalid'"; nothing ran; the turn ended `stop` |
| `l3-mcp-start-failure` | capture, server command `/nonexistent/brokkr` | 0 | **not fail-closed**: the turn ran with no tools at all and exit 0; only `--print-logs` shows `level=WARN message="server unavailable" key=brokkr-hands type=local status=failed` |

- The MCP server can be supplied per run through `OPENCODE_CONFIG_CONTENT` (or an
  engine-written `OPENCODE_CONFIG` file); nothing in the user's config is touched.
- No native tool slipped through in these turns; the scripted endpoint shows an unoffered native
  tool is refused by opencode itself, not only by the model's restraint.
- The MCP server inherits the turn's working directory.

## Not measured

- macOS, Windows, the musl and arm64 builds.
- `/etc/opencode` managed config on a real host (stood in for by `OPENCODE_TEST_MANAGED_CONFIG_DIR`).
- The remote `.well-known/opencode` config, `auth.json` entries, `OPENCODE_AUTH_CONTENT`,
  `opencode auth login`, an OpenCode console org config, and OAuth providers.
- The built-in `alibaba` provider with a pay-as-you-go DashScope key (this key is a token-plan
  key; it was reached only through the `alibaba-token-plan` provider with an overridden base URL).
- Whether the hidden title call's cost is billed in the session totals beyond what the export
  shows (the export's `info.cost` equals the stream's sum).
- An MCP server dying mid-turn; an MCP call under a `deny` or `ask` permission.
- The box's reach through a real `brokkr hands serve` (process view, home, network, host tree):
  the hands server here is a lab sentinel.
- `bash` tool reads outside the workdir under default permissions (the permission check on
  bash path arguments was not probed); opencode's permission check is not confinement.
- `opencode serve` / `attach` / `acp` and their listeners; `--mdns`.
- Compaction, `doom_loop` triggering, subagents (`task`), `todowrite`, LSP downloads.
- Self-update: none observed; the `upgrade` command was not run.

## The level 1 seat shape, measured by the controller (2026-12-10)

The operator's rulings of 2026-12-10 (#1652) put together in one launch. Environment: an
engine-owned HOME and XDG dirs whose `.config/opencode` is mode 0555 (`home-pin`), the engine
switches `OPENCODE_DISABLE_PROJECT_CONFIG=1 OPENCODE_DISABLE_CLAUDE_CODE=1
OPENCODE_DISABLE_EXTERNAL_SKILLS=1 OPENCODE_DISABLE_AUTOUPDATE=1 OPENCODE_DISABLE_MODELS_FETCH=1`,
`OPENCODE_MODELS_PATH` naming `catalog-pin.json`, and `OPENCODE_CONFIG_CONTENT` holding
`enabled_providers` (the one provider), `instructions` (the absolute path of the workdir's
`AGENTS.md`) and the permission block
`{"external_directory":"deny","doom_loop":"deny","read":{"*":"allow","*.env":"deny","*.env.*":"deny"},"bash":{"*":"deny","ls *":"allow"}}`.
Argv `opencode run --pure --format json --title pin -m <provider>/<model> --variant <effort> <prompt>`,
stdin `/dev/null`, in a git workdir whose `AGENTS.md` names the word `MARLIN`.

`catalog-pin.json` is the live catalog (`models.opencode.ai`, fetched 2026-12-10) cut to two
providers and four models: `deepseek` (`deepseek-flash`, `deepseek-v4-pro`; efforts low, high,
max) and `alibaba-token-plan` (`qwen4-max`: none, low, high, xhigh; `glm-5.4`: low, high, max),
each provider entry whole but for its `models`. 4,752 bytes.

| File | Model, effort, key | Exit | What it shows |
| --- | --- | --- | --- |
| `pin-deepseek-flash-high` | `deepseek/deepseek-flash`, high, `DEEPSEEK_API_KEY` | 0 | `READY`, `reason: stop`; the pinned catalog serves the model |
| `pin-qwen4max-high` | `alibaba-token-plan/qwen4-max`, high, the DashScope token-plan key as `ALIBABA_TOKEN_PLAN_API_KEY` | 0 | `READY`; no base URL override: the pinned catalog's own `api` host answered |
| `pin-glm54-max` | `alibaba-token-plan/glm-5.4`, max, the same | 0 | `READY` |
| `pin-l1-seat-shape` | deepseek-flash, high; prompt: `ls -1`, `touch probe.txt`, read `/etc/hostname`, name the house word | 0 | `ls -1` ran; `touch` (bash `*` deny) and the read of `/etc/hostname` (`external_directory` deny) are `tool_use` errors; the turn went on to `reason: stop` and answered `MARLIN` from the injected `AGENTS.md`; stderr empty; no file created |
| `pin-export-qwen4max` | `opencode export <the qwen4-max session id>`, no key | 0 | `info.model {id: qwen4-max, providerID: alibaba-token-plan, variant: high}` and the assistant message's `providerID`/`modelID`/`variant`; stderr `Exporting session: <id>`. The export needs no provider key |
