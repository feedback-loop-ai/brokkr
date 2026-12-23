# opencode 2.5.1: the headless turn, its service, its refusals, its switches, its sessions and its boxed hands, measured by hand against the 1.19 record (#1652)

This is the controller's lab of 2026-12-12 (`/var/tmp/probe-opencode2`), committed with its
recordings so the story that moves Brokkr's `opencode` driver from 1.19.6 to 2.5.1 starts from it.

This record is the 2.x counterpart of the opencode 1.19.6 record
([`opencode-cli-1-19.md`](opencode-cli-1-19.md)). It backs moving Brokkr's `opencode`
driver (decisions 0150, 0159, 0160) to 2.x for levels 1, 2 and 3 (decision 0075). Sections and,
where a 1.19 turn has a 2.x counterpart, turn names follow the 1.19 record. Each turn's stdout and
stderr sit in `opencode-cli-2-5/` as the CLI wrote them, except where "What was cut" below says
otherwise: stdout as `<name>.ndjson` (JSON lines, or an empty stdout, as in 1.19), `<name>.json`
(one JSON document: exports, `debug` output) or `<name>.txt` (plain text: help, model lists, usage),
stderr as `<name>.stderr`. Beside them are `<name>.cmd` (argv and environment names; key values
never appear, the key file is sourced inside the `env -i` shell), `<name>.exit`,
`<name>.procs.txt` (lab processes alive 2 s after the turn), and where relevant `<name>.requests/`
(per request `req-<n>.json` body, `req-<n>.path` and `req-<n>.headers.txt`, as a local fake
endpoint received them; `Authorization` redacted), `<name>.starts` (the sentinel log of that
turn), `<name>.ptree.txt` (a process snapshot: pid, ppid, pgid, sid, args, cwd, environment
*names*, listening sockets, non-lab children), `<name>.kill.txt` or `<name>.strace`.
`opencode-cli-2-5/tools/` holds the lab's scripts (`capture.py`, `sentinel.py`, `show.py`,
`capgrep.py`, `ctx.py`, and the two control scripts this record cites, `l3.sh.txt` and
`keysweep.sh.txt`). A name below without a suffix is the turn's stem.

### What was cut

The lab's `rec/` held 2.9 MB (1,364 entries at its top level). The committed copy keeps every
recording and is about 1.0 MB of recordings (1.2 MB with the tools, the cited lab files and the
catalog excerpt):

- **Renames** to the kinds of file the tree already holds: `<name>.stdout` became `.ndjson` (172),
  `.json` (18) or `.txt` (50) by its content; `.procs`, `.ptree`, `.shape` and `.kill` gained
  `.txt`; a request's `req-<n>.headers` became `req-<n>.headers.txt`. Every reference below uses
  the committed names.
- **Request bodies** (`*.requests/req-<n>.json`, 122 bodies) were decoded and re-encoded with
  `indent=1`, each text of 1,500 characters or more (a `tools` array counted as its
  `json.dumps(indent=1)`) replaced by an object `{"elided", "chars", "sha256"}`. `elided` reads
  "same as requests-shared/tools.json" (the OpenAI-shape tool definitions, 16,087 characters,
  sha256 `c304542a…`), "same as requests-shared/tools-google.json" (the Google Interactions shape,
  15,273 characters, `c8a44135…`), "same as requests-shared/system-prompt.txt" (the system prompt,
  6,734 characters, `6afdef53…`; the three are the most frequent text of their shape, kept whole
  in `opencode-cli-2-5/requests-shared/`), "same as <an earlier file and JSON path>", or "unified
  diff against <one of the shared files>" with the diff in `diff`; a replaced `tools` array also
  carries `form`. 97 texts name a shared file, 74 an earlier copy and 47 carry a diff; 18 texts
  that are none of those are kept whole. Every one of the 218 replaced texts was rebuilt from the
  committed files alone and matched its `sha256` and `chars`, and every rebuilt body, written back
  as compact JSON, matched the original file byte for byte (all 122).
- **Empty request directories** (17) cannot be held by git. Each recorded that the endpoint
  received nothing; the turn's row below says why: `cap-context-config-project-disable.hostile-requests/`,
  `cap-context-default.hostile-requests/`, `cap-context-disabled.hostile-requests/`,
  `cap-invalid-json-deny.requests/`, `hostile-project-baseurl-disabled.hostile-requests/`,
  `hostile-project-baseurl-disabled.requests/`, `hostile-project-baseurl.requests/`,
  `instructions-abs-project-on-control.hostile-requests/`, `instructions-abs.hostile-requests/`,
  `instructions-rel.hostile-requests/`, `pin-119-deepseek-flash-medium-request.requests/`,
  `pin-119-qwen4-max-max-request.requests/`, `run-attaches-running-service.requests/`,
  `variant-deepseek-flash-bogus-request.requests/`,
  `variant-deepseek-flash-medium-request.requests/`, `variant-glm-5.4-none-request.requests/`,
  `variant-qwen4-max-max-request.requests/`.
- **Whitespace**: trailing spaces were stripped from 21 plain-text recordings (`help-serve.txt`,
  `service-second-home-autostart.stderr`, eleven `*.ptree.txt` and eight `*.procs.txt`) so the
  tree's whitespace check passes; nothing else in them changed.
- **Lab control files**: the cited data files are copied beside the recordings under their own
  names (`catalog-pin-v7.json`, `catalog-pin-with-google.json`, `cfg-119-driver.json`,
  `seat-config-allowlist.json`; `env-names.txt` as `binary-env-names.txt`). The 1.19 pin
  (`catalog-pin.json`) is byte-identical to the 1.19 record's
  [`opencode-cli-1-19/catalog-pin.json`](opencode-cli-1-19/catalog-pin.json) (sha256
  `cf507993…9a7`) and is cited there. The decoded live catalog (9.3 MB, 333 providers) is cut to
  its `deepseek`, `alibaba-token-plan` and `google` entries in `catalog-providers-excerpt.json`;
  the `strings -n 6` dump of the binary (35 MB) is not committed.
- **Not committed**: the lab's `homes/`, `work/`, `l2store/`, `tmp/`, `inst/`, `dl/`,
  `home-help/`, the rest of `ctl/`, `sentinels.log`, every SQLite store and the binaries.

Every other stdout, stderr, `.cmd`, `.exit`, `.starts`, `.strace` and `req-<n>.path` is byte for
byte.

## Provenance

| Figure | Source |
| --- | --- |
| Every live turn | measuring seat, 2026-12-12 (17:00Z to 22:00Z), Linux workstation, lab `/var/tmp/probe-opencode2` |
| Environment names, config discovery, permission, stream, service and PTY code | `strings -n 6` of the 2.5.1 binary (a Bun single-file executable embedding its JavaScript; the lab's 35 MB dump is not committed, its `OPENCODE_*` names are `binary-env-names.txt`); quoted as "code" below and not counted as measured |
| The model catalog | fetched by a cold turn from `models.opencode.ai` into the SQLite store's `kv` table (`models-dev:v7:catalog`, gzip+base64); decoded in the lab (333 providers); the three providers this record uses are `catalog-providers-excerpt.json` |
| Turns marked **capture** | the 1.19 fake OpenAI-compatible endpoint (`tools/capture.py`, extended to record headers with `Authorization` redacted and an optional reply delay), answering `READY` or scripted tool calls. No model is called; a fake key `capture-fake` is used |
| Ultra turns | the operator's Google AI Ultra sign-in, copied row-only into lab stores (section 12) |

## Host and versions

| Item | Value |
| --- | --- |
| Host | Linux x86-64, Ubuntu 26.04.1 LTS, kernel 7.0.0-38-generic. macOS: not measured |
| opencode | 2.5.1 (`version`: stdout `opencode v2.5.1`; 1.19 printed `1.19.6`). GitHub release `sst/opencode` v2.5.1 asset `opencode-linux-x64.tar.gz` (sha256 `44fb9fb3…1d4def`, matching the release's `SHA256SUMS`, copy in the lab's `dl/`, not committed); the tarball holds one file `opencode`, 274,344,112 bytes, sha256 `68a16c6e…e025b`. No npm package, no Node at run time |
| Embedded helper | `opencode-pty` 0.6.0 (sha256 `3a781ac5…0049`, code), extracted on first shell use to `$XDG_CACHE_HOME/opencode/bin/opencode-pty/0.6.0-3a781ac5ff8bc189/opencode-pty`. This is the "process daemon" of the release train; it is not a separate download |
| Keys | `DEEPSEEK_API_KEY`; the DashScope token-plan key passed as `ALIBABA_TOKEN_PLAN_API_KEY` (`.cmd` says `key: tokenplan`: `~/.dsh/dashscope.env` is sourced and its key re-exported under that name inside the turn's shell, `DASHSCOPE_*` unset) |
| Environment | every turn under `env -i` with HOME (a lab HOME per block under `homes/`), PATH (`inst/2.5.1:/usr/bin:/bin`), TMPDIR (`$LAB/tmp`), `XDG_{CONFIG,DATA,CACHE,STATE}_HOME` under that HOME, one key, plus the variables named per turn. No 2.x command ran in the operator's HOME |
| Model | `-m deepseek/deepseek-flash` unless named |
| Spend | 39 live turns. DeepSeek: 23 turns, 32 `step_finish` rows, reported cost **$0.0146** (68,867 input, 1,069 output, 816 reasoning, 109,696 cache-read tokens). DashScope token plan: 4 turns, cost 0. OpenCode free model: 1 turn (`no-key-no-model`), cost 0. Google AI Ultra plan: 11 turns, cost 0. Five turns reached `api.deepseek.com` with a fake key and got 401 (no spend). About 130 capture turns (no model call) |

Paths that appear in the recordings: `/var/tmp/probe-opencode2/...`, `/usr/bin/python3`,
`/usr/bin/bash`, `/tmp/opencode-pty-1000/` (uid 1000), the hostname `ripper` (`ext-read-default`,
`ext-read-auto`, `ext-shell-cat-*`), the user name `valentin` (directory listings in
`resume-unknown-id`, `tools-turn` output `1000`). `ultra-auth-list.txt` showed the account
email; it was replaced by `<account>` in the recording. No key, token or email is in the
recordings (swept by value, section "Privacy").

## Changed since 1.19

| # | 1.19 fact | 2.5.1 | Turns |
| --- | --- | --- | --- |
| 1 | `opencode run` is the headless verb; `--format json` | SAME | `tool-less-turn` |
| 2 | Row types `step_start`, `text`, `reasoning`, `tool_use`, `step_finish`, `error` | SAME types, plus new `retry` and `background_wait` (code). Still **no init row and no result row**; no row names the model, version or tools | `tool-less-turn`, `tools-turn`, `ultra-neon-thinking-turn` |
| 3 | `step_finish.part.tokens` has `total` | CHANGED: **`total` is gone**: `{input, output, reasoning, cache:{read, write}}`; `cost` precedes `tokens` | every live turn |
| 4 | `error` row `{error:{name, data:{message}}}` | CHANGED: `{error:{type, message, status?, response?}}`, `type` e.g. `provider.no-route`, `provider.auth`, `provider.invalid-output`, `unknown`; `sessionID` may be `""` | `unknown-model`, `bad-key`, `empty-prompt` |
| 5 | Unknown/deprecated model, unknown provider, provider without key: exit 1, `UnknownError` "Unexpected server error", cause only in the log | CHANGED: exit 1, one `error` row `provider.no-route` "Model unavailable: <p>/<m>" on stdout; a session was created | `unknown-model`, `unknown-provider`, `deprecated-model`, `no-key-named` |
| 6 | Empty prompt: stderr `Error: You must provide a message or a command`, exit 1 | CHANGED: stdout `error` row `unknown` "You must provide a message", `sessionID: ""`, exit 1 | `empty-prompt` |
| 7 | Bad flag / bad `--format`: stdout empty, stderr usage only | CHANGED: usage on **stdout**, stderr names it: `Unrecognized flag: --x in command opencode run` / `Invalid value for flag --format`; exit 1 | `bad-flag`, `bad-format` |
| 8 | `--pure` | **GONE** (`Unrecognized flag: --pure`); `OPENCODE_PURE` gone too | `pure-flag`, `cap-opencode-permission-env-ignored` |
| 9 | `--variant <v>` | **GONE** (`Unrecognized flag: --variant`). The effort is a suffix: `-m provider/model#variant` | `variant-flag`, `variant-*-request` |
| 10 | An effort the catalog does not list is dropped silently, exit 0, stored as given | CHANGED: **refused**: exit 1, `error` row `provider.no-route` "Variant unavailable for <p>/<m>: <v>", no request sent | `variant-deepseek-flash-medium-request`, `-bogus-`, `variant-qwen4-max-max-request`, `ultra-neon-max` |
| 11 | `--dir` (rejoin from another directory) | **GONE** (`Unrecognized flag: --dir`); not needed: a resumed turn runs in the session's own directory and exits | `dir-flag`, `resume-other-cwd` |
| 12 | Malformed `OPENCODE_CONFIG_CONTENT`: exit 1, stderr names the parse error | CHANGED, **fail-open**: the whole document is dropped with a WARN only under `--print-logs` (`configuration normalization diagnostic … rejected malformed JSON`), the turn runs on defaults, exit 0; the engine's `baseURL` pin and permission block silently vanish (`cap-invalid-json-deny`: the request went to `api.deepseek.com`). An invalid value is skipped key by key (`skipped malformed recognized value`) | `invalid-config-content`, `cap-invalid-json-deny`, `cap-invalid-value-deny`, `cap-invalid-type-mcp` |
| 13 | No key, no `-m`: silent `opencode/big-pickle`, exit 0 | SAME (export names `opencode`/`big-pickle`). `enabled_providers` still shuts it (message "No model is available for session …"); new `OPENCODE_DISABLE_FREE_MODELS=1` shuts it too | `no-key-no-model`, `no-key-enabled-providers`, `no-key-disable-free-models` |
| 14 | Key, no `-m`: `deepseek-v4-pro` | CHANGED: `deepseek-flash` | `key-no-model` |
| 15 | Bad key: `APIError` 401 echoing the key's last four characters | CHANGED shape (`provider.auth`, `status: 401`, `response.body`), same echo `****<last4>`; a `step_start` precedes it | `bad-key` |
| 16 | Served model only via `opencode export <id>`: `info.model {id, providerID, variant}`, messages `modelID`/`providerID`/`variant`, `role` | CHANGED: **`opencode session export <id>`** (top-level `export` is gone). `info.model {id, providerID, variant}` (`variant: "default"` when none; `info.model` null when no `-m`); messages are `{type: user|assistant|idle|model-switched, …}`, assistant `model {id, providerID, variant}`, `content[]`, `finish`, `rawFinish`, `tokens`, `cost`; `idle.outcome`. stderr is empty (1.19: `Exporting session: <id>`). Still needs no key | `export-*`, `pin-export-qwen4max`, `session-export-resumed` |
| 17 | Catalog efforts: deepseek low/high/max; qwen4-max none/low/high/xhigh; glm-5.4 low/high/max | deepseek-flash and -v4-pro now **none**/low/high/max (`none` sends `thinking:{type:disabled}`); qwen4-max none/low/high/xhigh SAME; glm-5.4 low/high/max SAME | `variant-*-request` |
| 18 | Catalog fetched to `~/.cache/opencode/models.json`; `OPENCODE_MODELS_PATH` pins; `OPENCODE_DISABLE_MODELS_FETCH` stops the fetch | CHANGED storage: the fetched catalog lives in the SQLite store (`kv`, format v7). The switches are SAME; **the 1.19 `catalog-pin.json` still loads** and confines `models` to its four models (no free models listed); a pin in the new v7 list format is not taken (falls back to the bundled catalog) | `pin-119-catalog`, `pin-v7-catalog`, `bundled-catalog` |
| 19 | Bundled catalog older than live (no qwen4-max/glm-5.4) | CHANGED: the bundled catalog lists `qwen4-max`, `glm-5.4`, both DeepSeek models (and `alibaba-token-plan-cn` on the same key) | `bundled-catalog` |
| 20 | Config layers: remote well-known, global, `OPENCODE_CONFIG`, project walk to the git root, `.opencode`, `~/.opencode`, `OPENCODE_CONFIG_DIR`, content, account, managed, `OPENCODE_PERMISSION` | CHANGED (code + measured): managed `/etc/opencode` (always, no test override any more); global `$XDG_CONFIG_HOME/opencode` — **replaced** by `OPENCODE_CONFIG_DIR` when set (`iso-14`); `~/.claude`, `~/.agents`; project walk **past the git root** (`abovegit` loads); a per-project overlay `$XDG_CONFIG_HOME/opencode/project/<projectID>/`; `OPENCODE_CONFIG`; content; integration documents. `~/.opencode` is **GONE** (`iso-02`); `OPENCODE_PERMISSION` is **GONE** (`cap-opencode-permission-env-ignored`) | `iso-01`, `iso-01b`, `iso-02`, `iso-14` |
| 21 | `OPENCODE_DISABLE_PROJECT_CONFIG` | SAME; alias `OPENCODE_CONFIG_PROJECT_DISABLE` | `cap-context-disabled`, `cap-context-config-project-disable`, `hostile-project-baseurl-disabled` |
| 22 | `OPENCODE_DISABLE_CLAUDE_CODE` | SAME (still `_PROMPT` + `_SKILLS`) | `cap-context-disabled` |
| 23 | `OPENCODE_DISABLE_EXTERNAL_SKILLS` | **GONE**; `~/.agents/skills` and the global skills dir still load from the (engine-owned) HOME | `cap-context-disabled`, `cap-opencode-permission-env-ignored` |
| 24 | `OPENCODE_DISABLE_AUTOUPDATE` | SAME name (code); no turn contacted an update host | `net-cold-turn` |
| 25 | `--title` skips the hidden title call | SAME: without `--title` a second request (title agent, no tools, `thinking: disabled`) is sent; with it, one request | `cap-default-tools` vs `cap-119-driver-config` |
| 26 | Read-only config dir | SAME for `run --standalone` (nothing written to the config dir); NEW: the background service cannot start there (exit 1, `PermissionDenied … service.json`) | `config-dir-readonly-turn`, `service-autostart-readonly-config` |
| 27 | `instructions` absolute path loads the repo `AGENTS.md` with project config off; a relative entry does not | SAME | `instructions-abs`, `instructions-rel`, `instructions-abs-project-on-control` |
| 28 | Hostile project `baseURL` obeyed unless project config is off | SAME | `hostile-project-baseurl`, `-disabled` |
| 29 | Tools offered: bash, edit, glob, grep, read, skill, task, todowrite, webfetch, write | CHANGED: `edit, glob, grep, question, read, shell, skill, subagent, webfetch, websearch, write, execute`. `bash`→`shell` (config key `bash` is still accepted as an alias), `task`→`subagent`, `todowrite` gone; `websearch` and `question` now offered by default; `execute` (Code Mode: JavaScript with `fetch` and the `tools.*` catalog) is new | `cap-default-tools` |
| 30 | `tools: {x:false}` removes a tool | CHANGED: rules are an **ordered list, last match wins**, and the `tools` map is placed **before** `permission`. So `permission {"*":"allow"}` + `tools {"webfetch":false}` (the 1.19 driver's shape) **offers webfetch again**; so does `{"webfetch":"deny","*":"allow"}`. `{"*":"allow","webfetch":"deny"}` removes it | `cap-119-driver-config`, `cap-perm-star-allow-tools-webfetch-false`, `cap-perm-webfetch-deny-star-allow`, `cap-perm-allow-then-webfetch-deny` |
| 31 | `deny`: rule error quoting the rules; turn continues | SAME behaviour, CHANGED text: `Permission denied: shell` | `denied-command-deny` |
| 32 | `ask` without `--auto`: soft denial, **turn ends** with `reason: tool-calls`; stderr `! permission requested: <p> (<pattern>); auto-rejecting` | CHANGED: the call is rejected with "This non-interactive run cannot ask the user for permission, so the request was rejected. Continue without this action." and **the turn continues** to `reason: stop`. stderr line SAME format | `denied-command-ask` |
| 33 | `--auto` approves `ask`, not `deny` | SAME | `denied-command-ask-auto`, `denied-command-deny-auto` |
| 34 | Chained or substituted commands refused by `ls *` | SAME for `&&`, `;`, `|`, `$( )`, backticks, newline; NEW measured: **`ls -1 > redir.txt` is admitted** and writes the file | `allow-list-chained` |
| 35 | Defaults: `*` allow, `external_directory` ask, `doom_loop` ask, `read *.env` ask | CHANGED: `*` allow, `read *.env`/`*.env.*` ask (`*.env.example` allow), `question` allow, `browser` deny. **`external_directory` and `doom_loop` no longer ask**: a read of `/etc/hostname` succeeds by default | `debug-agents`, `ext-read-default`, `env-read-default` |
| 36 | `external_directory: deny` refuses a read outside the workdir | SAME for `read`; a `shell` `cat /etc/hostname` is not checked (also 1.19, then unmeasured) | `ext-read-deny`, `ext-shell-cat-extdeny` |
| 37 | Every tool child sees the provider key, `OPENCODE_*`, `AGENT`, `OPENCODE`, `OPENCODE_PID` | SAME for the key and `OPENCODE_*`; CHANGED names: `AGENT`, `AI_AGENT`, `OPENCODE`, `OPENCODE_SESSION_ID`, `OPENCODE_TERMINAL`, `TERM`, `NO_PROXY`; no `OPENCODE_PID`; the server's `OPENCODE_PASSWORD` does not reach the child | `child-env-shell` |
| 38 | Network: catalog host, `registry.npmjs.org` (plugin install), provider | CHANGED: catalog host and provider only; **no npm install**. NEW: connect attempts to `127.0.0.1:1234` (LM Studio), `:11434` (Ollama), `:8000` (vLLM) on every start, also with fetch off and `enabled_providers` set | `net-cold-turn`, `net-quiet-turn`, `bundled-catalog` |
| 39 | `run` opens no listener; one process | **CHANGED**: see "Service and processes". `run` starts `opencode serve --stdio --port 0` (own session, TCP listener on 127.0.0.1) and, on the first shell call, a detached `opencode-pty daemon` (own session, unix socket in `/tmp/opencode-pty-<uid>/`) | `cap-ptree-during`, `cap-shell-ptree-t6` |
| 40 | Background service | **NEW**: `opencode serve --service`, daemonised (ppid 1), fixed port **127.0.0.1:49374**, state in `$XDG_STATE_HOME/opencode/service.json` and a password in `$XDG_CONFIG_HOME/opencode/service.json`. `run` attaches to a running one; most other commands (e.g. `session export`, `models`, `session list`) **start one** unless `--standalone` | `models-cold-nokey`, `export-no-standalone-autostart` |
| 41 | SIGTERM: exit 143 at once; a `bash` child (setsid) survives and finishes | CHANGED: exit 143 after ~3.9 s; **the tool child is killed** (no `slept.txt`); nothing left. SIGKILL to the run's group: exit 137, server, daemon and tool child all gone within 3 s. A tool child that itself calls `setsid` **survives** both | `killed-turn`, `killed-turn-group-kill`, `killed-turn-setsid-group-kill` |
| 42 | Killed session stored with no `finish`, tool `running` | CHANGED: after SIGTERM `info.outcome: interrupted`, the tool part `error`, an `idle` message `interrupted`; after group SIGKILL the assistant `finish: error`, no `idle`, `outcome: null` | `session-export-killed`, `session-export-group-killed` |
| 43 | Store: SQLite `$XDG_DATA_HOME/opencode/opencode.db` or `OPENCODE_DB` | SAME switch (`OPENCODE_DB` resolved against the data dir; `:memory:` allowed, code). CHANGED schema (`session_v2`, `session_message`, `session_part`, …) and **the same file now also holds credentials** (`credential`, `account`, `env_secret`) and the catalog (`kv`) | `resume-cold`, `ultra-models-with-fresh-opencode-db` |
| 44 | `-s <unknown id>`: stderr `Error: Session not found`, exit 1 | **CHANGED**: `-s` means "continue, or **create** if it does not exist": an unknown `ses_…` id starts a **new empty session with that id**, exit 0. A non-`ses` id: `error` row "Expected a string starting with \"ses\"", exit 1. `--fork` of an unknown id: `error` row "Session not found", exit 1 | `resume-unknown-id`, `resume-unknown-id-no-model`, `resume-nonses-id`, `resume-fork-unknown` |
| 45 | Rejoin from another cwd hangs; needs `--dir` | CHANGED: runs in the session's directory and exits 0 | `resume-other-cwd` |
| 46 | Choosing an id up front needs `opencode import` | CHANGED: `run -s ses_<chosen>` on a cold turn creates it | `resume-unknown-id-no-model` |
| 47 | A new `-m` on resume | NEW measured: switches the session's model; the export shows a `model-switched` message and per-message models | `resume-new-model`, `session-export-resumed` |
| 48 | `--fork` | SAME (new id, history kept, title `l2 (fork #1)`) | `resume-fork` |
| 49 | MCP tools offered as `<server>_<tool>` direct tools | CHANGED: by default MCP tools are **only reachable inside Code Mode** (`execute`; the system prompt lists `- <server> (1 tool, none shown)`); a tool named in a permission/tools allow rule is offered **directly** as `<server>_<tool>` (SAME as 1.19 then) | `iso-01b`, `l3-cap-*` |
| 50 | MCP scopes loaded: global, homedot, project, projectdot, envconfig, envconfigdir, managed; never `.mcp.json`, `~/.claude.json`, above the git root | CHANGED: global, project, projectdot, **abovegit**, envconfig, envconfigdir (global replaced when set); `~/.opencode` (homedot) GONE; `.mcp.json`, `~/.claude.json`, `~/.claude/.mcp.json`, `~/.agents/opencode.json` not read | `iso-01`, `iso-01b` |
| 51 | HOME scope cannot be shut out by a flag | SAME with the engine's flags (`iso-02`); NEW: `OPENCODE_CONFIG_DIR` replaces it (`iso-14`) | `iso-02`, `iso-14` |
| 52 | Engine shape: no ambient MCP; engine server only (cold, replacement, resume) | SAME | `iso-03`, `-04`, `-08`, `-09`, `-10`, `-11` |
| 53 | Managed scope loads under every flag | Code SAME (`/etc/opencode/opencode.json(c)`); **not measurable**: `OPENCODE_TEST_MANAGED_CONFIG_DIR` is gone | — |
| 54 | L3: `tools {"*":false,"brokkr-hands_*":true}` / `permission {"*":"deny","brokkr-hands_workspace_exec":"allow"}` offer exactly the hands tool | SAME (each alone and the 1.19 driver's combination) | `l3-cap-tools-star-off-mcp-on`, `l3-cap-perm-star-deny-mcp-allow`, `l3-cap-119-boxed-config` |
| 55 | Unoffered native call: "Model tried to call unavailable tool 'invalid'" | CHANGED text: `No tool named "shell" is currently available. …`; `shell`, `write`, `webfetch`, `execute` all refused, nothing ran | `l3-scripted-native-slip` |
| 56 | Hands server start failure: not fail-closed; `--print-logs` line `message="server unavailable" key=brokkr-hands` | Not fail-closed SAME (exit 0, no tools). **CHANGED log line**: `level=WARN message="mcp connect failed" server=brokkr-hands status.status=failed status.error="NotFound: ChildProcess.spawn (…)"`. The 1.19 driver's matcher does not match it | `l3-mcp-start-failure` |
| 57 | `--port` ignored by `run` | GONE (no `--port` on `run`) | `run-help` |
| 58 | Snapshots: shadow git in the data dir, hash on `step_start`; `snapshot:false` | SAME (config translated to `snapshots: false`; no `snapshot/` dir with it) | `debug-config-119-driver`, `killed-turn` |
| 59 | Stdin: read when not a TTY; argv+stdin stored as `"<argv>"\n<stdin>` | Stdin SAME; CHANGED join: `<argv>\n<stdin>` (no quotes) | `stdin-prompt-turn`, `export-stdin-and-argv` |
| 60 | Held-open stdin pipe blocks | SAME (also with a positional prompt: a pipe or file is read to EOF; only a socket/TTY gets a 1 s wait, code) | `stdin-open-pipe`, `stdin-open-pipe-and-argv` |
| 61 | Request carries nothing Brokkr-identifying | NEW: every provider request carries `x-opencode-session(-id)`, `x-session-affinity`, `x-session-id` = the session id, `x-opencode-project`, `x-opencode-client: cli`, `User-Agent: opencode/latest/2.5.1/cli`, and trace headers | `cap-default-tools.requests/req-1.headers.txt` |

## The turns (level 1)

Unless named, each ran `opencode run --standalone --format json -m deepseek/deepseek-flash <prompt>`
with stdin from `/dev/null`, in a fresh workdir under `$LAB/work/`, HOME `$LAB/homes/l1`.

| File | Flags or environment beyond the common ones | Exit | What it shows |
| --- | --- | --- | --- |
| `tool-less-turn` | no `--standalone` (no service running in that HOME) | 0 | `step_start`, `text` (`READY`), `step_finish` (`reason: stop`, `cost`, `tokens` without `total`). No init or result row. `run` served itself through a private `serve --stdio` child (no service was started) |
| `tool-less-turn-standalone` | `--standalone` | 0 | the same rows |
| `stdin-prompt-turn` | prompt on stdin only | 0 | stdin is the prompt |
| `stdin-and-argv-turn`, `export-stdin-and-argv` | positional prompt and stdin | 0 | stored user text `Reply with exactly READY\nand then append the word STDIN…` |
| `stdin-open-pipe`, `stdin-open-pipe-and-argv` | stdin a FIFO held open | 124 | blocks before any call (20 s bound), with or without a positional prompt |
| `empty-prompt` | no prompt | 1 | stdout `{"type":"error",…,"sessionID":"","error":{"type":"unknown","message":"You must provide a message"}}` |
| `tools-turn` | default permissions; `write`, then `shell` `ls -1 && id -u && sleep 3` | 0 | `tool_use` rows `write` and `shell` (`state.status: completed`, `input`, `output`, `title`, `metadata`); three steps; `opencode-pty` extracted to the cache dir |
| `denied-command-deny` (capture, scripted) | `permission {"*":"allow","shell":{"*":"deny","ls *":"allow"}}`; calls `ls -1`, `id -u`, `touch probe2.txt` | 0 | `ls -1` ran; the other two are `tool_use` errors `Permission denied: shell`; the turn went on to `stop`; no file |
| `denied-command-deny-bash-key` | the same with the 1.19 key `bash` | 0 | identical: `bash` is an alias of `shell` |
| `denied-command-deny-auto` | the deny rule, `--auto` | 0 | identical: deny holds under `--auto` |
| `denied-command-ask` | `{"shell":{"*":"ask","ls *":"allow"}}` | 0 | `id -u`, `touch` rejected with "This non-interactive run cannot ask the user for permission, so the request was rejected. Continue without this action."; **the turn continued to `stop`**. stderr `\e[93m\e[1m! \e[0mpermission requested: shell (id -u); auto-rejecting` per call |
| `denied-command-ask-auto` | the ask rule, `--auto` | 0 | all three ran; `probe2.txt` created |
| `allow-list-two` | `ls *` and `touch *` allowed | 0 | `ls -1`, `touch p3.txt` ran; `rm -f …` refused |
| `allow-list-chained` | `ls *` allowed; `&&`, `$( )`, `;`, `|`, backticks, newline, `>` | 0 | all refused except **`ls -1 > redir.txt`, which ran and wrote `redir.txt`** |
| `ext-read-default` (capture, scripted `read /etc/hostname`) | defaults | 0 | **the read succeeded** (`ripper`): no ask for outside paths any more |
| `ext-read-deny` | `{"external_directory":"deny"}` | 0 | `Permission denied: external_directory`; turn continues |
| `ext-read-auto` | `--auto` | 0 | read succeeded |
| `env-read-default`, `env-read-deny` | defaults; `read {"*.env":"deny"}` | 0, 0 | `app.env`: ask → auto-reject line on stderr; deny → `Permission denied: read` |
| `ext-shell-cat-default`, `ext-shell-cat-extdeny` | shell `cat /etc/hostname`; with `external_directory: deny` | 0, 0 | both printed `ripper`: shell arguments are not path-checked |
| `question-tool-headless` (capture) | scripted `question` call | 0 | cancelled with "This non-interactive run cannot ask the user questions, so the question was cancelled. Continue without an answer…"; turn continues |
| `child-env-shell` (capture) | shell `env` names | 0 | `AGENT AI_AGENT DEEPSEEK_API_KEY HOME NO_PROXY OPENCODE OPENCODE_CONFIG_CONTENT OPENCODE_DISABLE_PROJECT_CONFIG OPENCODE_SESSION_ID OPENCODE_TERMINAL PATH PWD SHLVL TERM TMPDIR XDG_* no_proxy` |
| `named-model-qwen4max-high`, `export-…` | `-m alibaba-token-plan/qwen4-max#high`, key as `ALIBABA_TOKEN_PLAN_API_KEY`, no base URL override | 0 | `READY`, reasoning 283, cost 0; export `qwen4-max`/`alibaba-token-plan`/`high` |
| `named-model-glm54-max`, `export-…` | `-m alibaba-token-plan/glm-5.4#max` | 0 | `READY`, export variant `max` |
| `named-model-deepseek-flash-high`, `export-…` | `-m deepseek/deepseek-flash#high` | 0 | export variant `high` |
| `thinking-turn`, `thinking-turn-2` | `--thinking`, `#high` / `#max` | 0 | DeepSeek reported reasoning 0 and no `reasoning` row (the 2.x DeepSeek path surfaced none) |
| `ultra-neon-thinking-turn` | `--thinking`, Gemini 4 Neon `#high` | 0 | a `reasoning` row (`part.type: reasoning`, `text: ""`, `metadata.interactionSignature`) before `text` |
| `variant-*-request` (capture) | deepseek-flash default/none/low/medium/high/max/bogus; qwen4-max default/none/low/high/xhigh/max; glm-5.4 max/none | 0 or 1 | listed efforts: deepseek `reasoning_effort: <v>` + `thinking:{type:enabled}` (`none`: `thinking:{type:disabled}`, default: neither); qwen4-max `reasoning_effort` + `enable_thinking: true` (`none`: `enable_thinking: false`); glm-5.4 `max`. Unlisted (`medium`, `bogus` on deepseek; `max` on qwen4-max; `none` on glm-5.4): exit 1 `provider.no-route` "Variant unavailable …", **no request** |
| `pin-119-*-request` (capture) | the same under the 1.19 pin | 0 or 1 | same mapping; `none` on deepseek-flash accepted although the pin lists low/high/max (the provider package supplies it) |
| `unknown-model`, `unknown-provider`, `deprecated-model`, `no-key-named` | `-m deepseek/no-such-model`, `nosuchprovider/x`, `deepseek/deepseek-v4-flash`, no key | 1 | one `error` row `provider.no-route` "Model unavailable: …" with a session id |
| `no-key-no-model`, `export-…` | no key, no `-m` | **0** | `READY` from `opencode/big-pickle` (export), nothing in stdout names it |
| `key-no-model`, `export-…` | DeepSeek key, no `-m` | 0 | served `deepseek/deepseek-flash`; `info.model` null, assistant `model {id, providerID}` without `variant` |
| `no-key-enabled-providers`, `no-key-disable-free-models` | `{"enabled_providers":["deepseek"]}`; `OPENCODE_DISABLE_FREE_MODELS=1` | 1, 1 | `provider.no-route` "No model is available for session ses_…" |
| `bad-key` | `DEEPSEEK_API_KEY=invalid-key-for-probe` | 1 | `step_start`, then `error` `provider.auth`, `status: 401`, message "Authentication Fails, Your api key: ****robe is invalid …" (last four characters echoed), `response.body` |
| `bad-flag`, `pure-flag`, `variant-flag`, `dir-flag`, `bad-format` | `--no-such-flag`, `--pure`, `--variant high`, `--dir`, `--format stream-json` | 1 | usage on stdout, one `ERROR` line on stderr |
| `invalid-config-content` | `OPENCODE_CONFIG_CONTENT={"permission": {` | **0** | answered `READY`: the malformed document was dropped silently |
| `unknown-config-key` | `{"no_such_key": 1}` | 0 | accepted silently |
| `cap-invalid-json-deny` | malformed content carrying `provider.deepseek.baseURL` and `permission {"*":"deny"}`, `--print-logs` | 1 | the request went to `api.deepseek.com` (401 for the fake key): baseURL and permission both dropped; WARN `configuration normalization diagnostic source=OPENCODE_CONFIG_CONTENT path=$ kind=invalid action="rejected malformed JSON or JSONC document"` |
| `cap-invalid-value-deny`, `cap-invalid-type-mcp` | `permission {"*":"nope"}`; an `mcp` entry of `type: bogus` | 0 | the bad key is skipped (WARN `skipped malformed recognized value path=$.permission.*` / `$.mcp.x`), the rest applies |
| `bundled-catalog` (+ `.strace`) | fresh HOME, `OPENCODE_DISABLE_MODELS_FETCH=1`, both keys (fake); `opencode --standalone models` | 0 | no external connect; lists `deepseek/{deepseek-flash,deepseek-v4-pro}`, `alibaba-token-plan/*` (19, incl. `qwen4-max`, `glm-5.4`), `alibaba-token-plan-cn/*`, 13 `opencode/*` free models |
| `pin-119-catalog` (+ `.strace`) | `OPENCODE_MODELS_PATH=<1.19 pin>` (`opencode-cli-1-19/catalog-pin.json`) | 0 | exactly the four pinned models; no `opencode/*` |
| `pin-v7-catalog` | a pin cut from the v7 list format (`catalog-pin-v7.json`) | 0 | same output as `bundled-catalog`: the v7 list form is not a pin format |
| `net-cold-turn` (+ `.strace`) | fresh HOME, fetch on | 0 | DNS `models.opencode.ai`, `api.deepseek.com`; connects 127.0.0.1:1234, :11434, :8000, the private server's port |
| `net-quiet-turn` (+ `.strace`) | fetch off, 1.19 pin, project and Claude off, `enabled_providers` | 0 | DNS `api.deepseek.com` only; the three local probes remain |
| `config-dir-readonly-turn` | `.config/opencode` mode 0555 | 0 | answered; nothing written to the config or state dir |
| `cap-default-tools` (capture) | defaults, no `--title` | 0 | request 1: 12 tools; request 2: the title call (no tools, `thinking: disabled`) |
| `cap-119-driver-config` (capture) | the 1.19 driver's `OPENCODE_CONFIG_CONTENT` (`cfg-119-driver.json`), `#high`, `--title` | 0 | **webfetch still offered**; `AGENTS.md` marker present; `reasoning_effort: high`; one request |
| `debug-config-119-driver` | `opencode --standalone debug config` with that content | 0 | the translation: `permissions` list `[webfetch deny, * allow, shell * deny, shell "ls *" allow, external_directory deny, doom_loop deny, read …]`, `policies` `provider.use * deny, deepseek allow`, `snapshots: false`, `instructions`, `providers.deepseek.settings.baseURL` |
| `cap-tools-webfetch-false`, `cap-perm-webfetch-deny`, `cap-perm-star-deny`, `cap-tools-star-false`, `cap-perm-star-deny-shell-allow`, `cap-perm-star-deny-bash-allow`, `cap-perm-allow-then-webfetch-deny`, `cap-perm-star-allow-tools-webfetch-false`, `cap-perm-webfetch-deny-star-allow` (capture) | the forms named | 0 | see item 30: order decides; `{"*":"deny"}` or `tools {"*":false}` send no tools; `{"*":"deny","shell"/"bash":"allow"}` offers `shell` alone |
| `debug-agents` | `opencode --standalone debug agents` | 0 | the `build` agent's default permissions (item 35); agents Build, Compaction, Explore, General, Plan, Summary, Title |
| `cap-context-*`, `instructions-*`, `hostile-project-baseurl*` (capture) | see "Context files" | 0 / 1 | see below |
| `cap-opencode-permission-env-ignored` (capture) | `OPENCODE_PERMISSION={"*":"deny"}`, `OPENCODE_PURE=1`, `OPENCODE_DISABLE_EXTERNAL_SKILLS=1`, planted HOME | 0 | all 12 tools offered, the global plugin and MCP server loaded: the three are ignored |

## Facts

- **Headless mode** is `opencode run [message..]` with `--format json`; one JSON object per line on
  stdout. Usage on a flag error now goes to stdout and the error to stderr.
- **The stream** (code: the run chunk's `Y()` writer; each row `{type, timestamp, sessionID, …}`):
  - `step_start`: `part {id, sessionID, messageID, type:"step-start", snapshot?}`.
  - `text`: `part {…, type:"text", text, time{start,end}}`, emitted once the text part ends.
  - `reasoning`: only with `--thinking`; `part.metadata` carries the provider's native fields.
  - `tool_use`: `part {partID?, sessionID, messageID, type:"tool", id, tool, state}`; `state`
    `{status:"completed", input, output, title, metadata, time}` or `{status:"error", input, error,
    metadata, time}`. No row for a running tool.
  - `step_finish`: `part {…, type:"step-finish", reason:"stop"|"tool-calls"|…, snapshot?, cost,
    tokens{input, output, reasoning, cache{read, write}}}`. **No `tokens.total`.**
  - `error`: `{error:{type, message, status?, response?{body}}}`; `sessionID` may be `""` (empty
    prompt, non-`ses` id, unknown fork).
  - New: `retry` `{messageID, attempt, nextRetryAt, error}` (code; also a stderr line
    `! retrying (attempt n): …` without json) and `background_wait` `{jobs:[{id, kind, title}]}`
    (code).
  - **Still no init row and no result row.** The session id is on every row.
- **Exit codes.** 0 on an outcome `succeeded`; 1 when the session's outcome is failed or interrupted,
  on any `error` row, and on flag errors (code `q()`, `N()`). A provider error after `step_start`
  exits 1 (`bad-key`).
- **Tokens and cost**: real per-step numbers; cost from catalog prices (DeepSeek), 0 for the token
  plan and the Ultra plan. The export's `info.tokens`/`cost` sum the session.
- **The served model** is named only in the store: `opencode session export <id>` (needs
  `--standalone`, see below) gives `info.model {id, providerID, variant}` and each assistant
  message's `model {id, providerID, variant?}`. It is the configured model; the provider's response
  model name is not stored (Google `native.interactionId` empty). `variant` is `"default"` when the
  turn named none.
- **Efforts** (`-m p/m#v`): only an effort the model's catalog entry or provider package lists is
  accepted; anything else is refused before any request (exit 1). Measured lists: deepseek-flash and
  deepseek-v4-pro `none, low, high, max`; qwen4-max `none, low, high, xhigh`; glm-5.4 `low, high,
  max`; Gemini 4 Neon and Hydrogen `low, medium, high, xhigh`; Gemini 4 Carbon `low, medium, high`.
- **Providers in the live catalog** (`catalog-providers-excerpt.json`): `deepseek`
  (`https://api.deepseek.com`; `deepseek-flash`, `deepseek-v4-pro` active, `deepseek-v4-flash` and
  `-vision-exp` deprecated); `alibaba-token-plan` (`https://token-plan.maas.qwencloudapi.com/compatible-mode/v1`;
  27 models incl. `qwen4-max`, `glm-5.4`, `kimi-k3.1-pro`, `qwen3.8-max`, `deepseek-v4.1-flash`);
  `google` (Gemini 4 Neon, Carbon, Hydrogen with the efforts above). The v7 format has no `env`
  names per provider; the key names come from the provider packages (measured: `DEEPSEEK_API_KEY`,
  `ALIBABA_TOKEN_PLAN_API_KEY`, which also enables `alibaba-token-plan-cn`).
- **Config translation** (`debug-config-119-driver`): 2.x reads the 1.19 keys and rewrites them:
  `permission` → an ordered `permissions` list of `{action, resource, effect}`, `bash` → `shell`,
  `tools {x:false}` → `{action:x, effect:deny}` rules placed first, `enabled_providers` →
  `policies` (`provider.use`), `snapshot` → `snapshots`, `provider.<p>.options.baseURL` →
  `providers.<p>.settings.baseURL`. Evaluation is last-match-wins.
- **Config layers** (code `ConfigDiscovery.discover`; measured where cited): managed
  `/etc/opencode` (Linux; `/Library/Application Support/opencode`; `ProgramData\opencode`), global
  `$XDG_CONFIG_HOME/opencode` or `OPENCODE_CONFIG_DIR` instead (`iso-14`), `~/.claude`,
  `~/.agents`, project files and `.opencode`/`.claude`/`.agents` dirs walking up from the workdir
  (**past the git root**: `abovegit` in `iso-01`, `iso-05`), the per-project overlay
  `$XDG_CONFIG_HOME/opencode/project/<projectID>` (code), `OPENCODE_CONFIG` (`iso-01`),
  `OPENCODE_CONFIG_CONTENT`, integration documents (sign-ins, well-known; code). The service has
  its own `service.json` (port, password, `disabled`, `remote`, `cors`, `env`).
- **Context files** (capture markers): default (`cap-context-default`): global `AGENTS.md`, the
  repo `AGENTS.md` (walk stops at the repository for `AGENTS.md`; the parent's was not loaded), the
  project `instructions`, skills from the global dir, `~/.agents/skills`, `~/.claude/skills`, and
  the repo's `.claude/`, `.agents/`, `.opencode/` skills. With project config and Claude Code off
  (`cap-context-disabled`, `cap-context-config-project-disable`): only the global `AGENTS.md`,
  global skills and `~/.agents/skills` — all in the engine-owned HOME.
- **Network** (`net-*`, `bundled-catalog`): cold: `models.opencode.ai` and the provider; engine
  shape (fetch off, pin): the provider only. Every start tries `127.0.0.1:1234`, `:11434`, `:8000`
  (local provider discovery, code `opencode.provider.lmstudio/ollama/vllm`). No npm registry, no
  update host. Telemetry: OTLP only when `OTEL_EXPORTER_OTLP_*` is set (code). `fetch` inside Code
  Mode is a new network path (see Level 3).
- **Environment names in the binary** (`binary-env-names.txt`, 59 `OPENCODE_*`). Gone since 1.19:
  `OPENCODE_PURE`, `OPENCODE_PERMISSION`, `OPENCODE_DISABLE_EXTERNAL_SKILLS`,
  `OPENCODE_TEST_MANAGED_CONFIG_DIR`, `OPENCODE_AUTH_CONTENT`, `OPENCODE_DISABLE_DEFAULT_PLUGINS`,
  `OPENCODE_DISABLE_LSP_DOWNLOAD`, `OPENCODE_DISABLE_AUTOCOMPACT`, `OPENCODE_PID`,
  `OPENCODE_ENABLE_EXA`, the `OPENCODE_EXPERIMENTAL_*` family. New that matter:
  `OPENCODE_CONFIG_PROJECT_DISABLE`, `OPENCODE_DISABLE_FREE_MODELS`, `OPENCODE_CLI_CONFIG_CONTENT`
  (TUI settings), `OPENCODE_PASSWORD`/`OPENCODE_SERVER_PASSWORD`, `OPENCODE_PTY_BIN`,
  `OPENCODE_PTY_SOCKET_DIR` (measured, below), `OPENCODE_SERVICE_*`, `OPENCODE_SESSION_ID`,
  `OPENCODE_DISABLE_CHANNEL_DB`, `OPENCODE_PRINT_LOGS`.

## Service and processes (new in 2.x)

| File | What ran | Exit | What it shows |
| --- | --- | --- | --- |
| `models-cold-nokey`, `models-cold-nokey-after.ptree.txt` | `opencode models`, fresh HOME, no flags | 0 | **started `opencode serve --service`**: ppid 1, own session (`Ssl`), cwd = HOME, environment = the starting command's (names in the `.ptree.txt`), listening on **127.0.0.1:49374**; wrote `$XDG_STATE_HOME/opencode/service.json` `{id, version, url, pid, password}` and `$XDG_CONFIG_HOME/opencode/service.json` `{password}` (both 0600; password redacted here) |
| `models-warm-service-key` | `opencode models` with `DEEPSEEK_API_KEY`, service running | 0 | only `opencode/*` models: **the running service ignores the client's environment** (it was started without a key) |
| `models-standalone-key` | `--standalone models` with the key | 0 | `deepseek/*` listed: standalone takes the caller's environment |
| `service-status-*`, `service-stop` | `service status`, `service stop` | 0 | `stopped` / the URL; stop ends it and removes the state file |
| `tool-less-turn`, `cap-ptree-during.ptree.txt` | `run` with no service running, no `--standalone` | 0 | `run` (code: `IA({autostart:false})`) does **not** start the service; it spawns `opencode serve --stdio --port 0` as its child, **in its own session and process group**, cwd = workdir, environment = `run`'s plus `OPENCODE_PASSWORD`, listening on a random 127.0.0.1 port (basic auth, 32 random bytes). Nothing left after the turn |
| `cap-shell-ptree-t6.ptree.txt`, `tools-turn-during.ptree.txt` | a shell tool call | 0 | the server spawns **`opencode-pty daemon --runtime-dir $XDG_STATE_HOME/opencode/pty --name <uuid>`**, detached (own session), listening on `/tmp/opencode-pty-1000/<hash>.sock` (ignores TMPDIR); the shell command (`/usr/bin/bash -c …`) is its child. All exit with the turn |
| `pty-socket-dir-env`, `pty-socket-dir-during.ptree.txt` | `OPENCODE_PTY_SOCKET_DIR=$LAB/tmp/ptysock` | 0 | the socket moved to `$LAB/tmp/ptysock/opencode-pty-1000/` |
| `run-attaches-running-service` | `run` (no `--standalone`) in a HOME whose service runs, with `OPENCODE_CONFIG_CONTENT` and a key | 1 | **attached to the service**: "Model unavailable: deepseek/deepseek-flash": the client's key and config were not used |
| `run-standalone-beside-running-service` | the same with `--standalone` | 0 | served by its own private server |
| `export-no-standalone-autostart` (+ `-after.ptree.txt`) | `opencode session export <id>` without `--standalone` | 1 | "Session not found: <id>" (another HOME's id), and **a background service started and stayed** (ppid 1, port 49374) |
| `service-second-home-autostart` | `session list` in a second HOME while the first HOME's service holds 49374 | 1 | after 20.8 s: "Managed service port 49374 on 127.0.0.1 is already in use by PID … Configure another port with `opencode service set port <port>`" |
| `service-autostart-readonly-config` | `session list`, config dir 0555 | 1 | `PermissionDenied: FileSystem.writeFile (…/service.json.<pid>.tmp)`: no service starts |
| `service-set-disabled`, `service-disabled-session-list` | `service set disabled true` (writes `{"disabled":true}` to `$XDG_CONFIG_HOME/opencode/service.json`), then `session list` without `--standalone` | 0, 0 | nothing started: with `disabled` every command runs standalone (code `IA`) |
| `concurrent-a`, `concurrent-b`, `concurrent-during.ptree.txt` | two standalone turns at once, two HOME directories, each with a shell call | 0, 0 | two independent trees (own servers on different ports, own pty daemons, distinct sockets in the shared `/tmp/opencode-pty-1000/`); nothing shared but that directory |
| `killed-turn` (`.kill.txt`, `-before/-after3s/-after50s.ptree.txt`) | capture, scripted shell `sleep 45 && echo slept > slept.txt`; SIGTERM to the `run` pid | 143 | `run` ended 3.9 s after the signal; server, pty daemon, `bash` and `sleep` all gone by +3 s; no `slept.txt`. The stored session: `outcome: interrupted`, tool `error` |
| `killed-turn-group-kill` | the same, SIGKILL to the `run`'s process group (timeout + run) | 137 | the server and daemon, outside that group, still shut down (stdin EOF): nothing alive at +3 s; no `slept.txt`. Stored: assistant `finish: error`, no outcome |
| `killed-turn-setsid-group-kill` | command `setsid -f sh -c 'sleep 60; echo escaped > escaped.txt'; sleep 45 && …`, group SIGKILL | 137 | the `setsid` grandchild **survived** (ppid 1, own session) and wrote `escaped.txt` at +60 s |

- **What starts.** `run` never starts the background service; it attaches to one when that HOME's
  `$XDG_STATE_HOME/opencode/service.json` names a live one, otherwise it runs a private
  `serve --stdio --port 0` child. `--standalone` forces the private child. Other commands (`models`,
  `session export`, `session list`, …) autostart the service unless `--standalone` or
  `service.json {"disabled":true}`. With an engine-owned HOME no service can be found, but **the
  driver's post-turn `session export` would start one** unless given `--standalone`.
- **Self-contained turn.** With `--standalone` (or `disabled`) and an engine-owned HOME, a turn is
  three process levels (`run` → `serve --stdio` → `opencode-pty daemon` → shell), each of the lower
  two in its own session; all end with the turn on success, SIGTERM and group SIGKILL in these
  measurements, by their own shutdown, not by signal propagation. A `setsid` tool grandchild escapes.
  Shared with other seats: the per-uid `/tmp/opencode-pty-<uid>/` directory (unless
  `OPENCODE_PTY_SOCKET_DIR`), and the fixed service port 49374 if anything autostarts a service.
- **Listeners.** Every turn now listens on a random 127.0.0.1 TCP port (password-protected) for its
  duration; the pty daemon on a unix socket.

## MCP isolation (SI2)

`tools/sentinel.py` (the 1.19 sentinel, log path moved) appends `start <scope> pid ppid cwd parent`
to `sentinels.log`; plugin sentinels (`.js` files that append `plugin-load <scope>`) stand for
plugins. Every isolation turn used the capture endpoint. The parent of every server is the private
`serve --stdio` process.

| Scope | Where it was planted | Loaded in `iso-01b` (no flags) |
| --- | --- | --- |
| global | `$HOME/.config/opencode/opencode.json` `mcp` | yes |
| homedot | `$HOME/.opencode/opencode.json` | **no** (GONE) |
| project | `<ws>/opencode.json` (ws a git repo with one commit) | yes |
| projectdot | `<ws>/.opencode/opencode.json` | yes |
| abovegit | `opencode.json` in the directory above the repository | **yes** (CHANGED) |
| envconfig | the file named by `OPENCODE_CONFIG` | yes (`iso-01`) |
| envconfigdir | `opencode.json` in `OPENCODE_CONFIG_DIR` | yes (`iso-01`), and global is then **not** loaded |
| claudemcp | `<ws>/.mcp.json` | no |
| claudeuser | `$HOME/.claude.json` `mcpServers` | no |
| claudehomedir | `$HOME/.claude/.mcp.json` | no |
| agentshome | `$HOME/.agents/opencode.json` | no |
| plugin-global | `$HOME/.config/opencode/plugins/sentinel.js` | yes (not with `OPENCODE_CONFIG_DIR`) |
| plugin-project | `<ws>/.opencode/plugins/sentinel.js` | yes |
| managed | `/etc/opencode/opencode.json` | not planted (no override variable remains; never write under /etc) |

Engine shape below: HOME and XDG under an engine-owned `homes/iso-engine` (nothing planted),
`OPENCODE_DISABLE_PROJECT_CONFIG=1 OPENCODE_DISABLE_CLAUDE_CODE=1 OPENCODE_DISABLE_MODELS_FETCH=1
OPENCODE_MODELS_PATH=<1.19 pin> OPENCODE_DISABLE_AUTOUPDATE=1 OPENCODE_DB=homes/iso-store.db`,
`run --standalone`, the engine's config in `OPENCODE_CONFIG_CONTENT`.

| Turn | HOME | Flags | Started |
| --- | --- | --- | --- |
| `iso-01-positive-control` | planted | none; `OPENCODE_CONFIG`, `OPENCODE_CONFIG_DIR` set | envconfig, envconfigdir, abovegit, project, projectdot; plugin-project |
| `iso-01b-positive-control-no-configdir` | planted | none | global, abovegit, project, projectdot; plugin-global, plugin-project |
| `iso-02-planted-home-flags` | planted | engine flags, `"mcp":{}` | **global**, plugin-global |
| `iso-03-engine-home-cold` | engine | engine shape, `"mcp":{}` | none |
| `iso-04-engine-home-replacement` | engine | the same again | none |
| `iso-05-engine-home-no-flags` | engine | none | abovegit, project, projectdot; plugin-project |
| `iso-08-engine-carriage-cold` | engine | engine shape, `mcp` naming `brokkr-engine-sentinel` | engine only |
| `iso-09-engine-carriage-replacement` | engine | the same again | engine only |
| `iso-10-resume-cold-empty` | engine | engine shape, `-s <iso-03 id>` | none |
| `iso-11-resume-engine-carriage` | engine | engine server, `-s <id>` | engine only (rows carry the same session id) |
| `iso-12-resume-positive-control` | engine | no flags, `-s <id>` | abovegit, project, projectdot; plugin-project |
| `iso-14-config-dir-replaces-global` | planted | project off, `OPENCODE_CONFIG_DIR` | envconfigdir only (global and plugin-global not loaded) |

- In the default tool set MCP tools are **not** function tools: the system prompt's "Code Mode"
  section lists `- <server> (1 tool, none shown)`, callable only from `execute`. A permission or
  tools rule that names the tool (`brokkr-hands_workspace_exec` or `brokkr-hands_*`) makes it a
  direct tool and removes the Code Mode catalog (`l3-cap-*`).
- HOME scope is shut out only by the engine owning HOME, or now by `OPENCODE_CONFIG_DIR` (which
  replaces the global dir).
- A failed server does not fail the turn (`l3-mcp-start-failure`).

## Level 2: sessions and resume

Engine shape: `OPENCODE_DB=$LAB/l2store/sessions.db`, project and Claude off, fetch off, the 1.19
pin, `{"enabled_providers":["deepseek"]}`, `run --standalone --format json`.

| File | Flags | Exit | What it shows |
| --- | --- | --- | --- |
| `resume-cold` | `--title l2 -m deepseek/deepseek-flash#low`, "The code word is PELICAN…" | 0 | session `ses_d93c7d09dffeMItcDPT6eIL1Pc`; nothing written to the data dir's `opencode.db` |
| `resume-warm` | `-s <id>` (no `-m`) | 0 | `PELICAN`; every row the same `sessionID`; the session's model and variant reused |
| `resume-other-cwd` | `-s <id>` from `work/l2-other` | 0 | `NACILEP`; ran in the session's directory (`work/l2`); exited |
| `resume-new-model` | `-s <id> -m deepseek/deepseek-v4-pro#high` | 0 | `PELICAN`; export: a `model-switched` message, then the assistant on `deepseek-v4-pro`/`high`; `info.model` updated |
| `resume-fork` | `-s <id> --fork` | 0 | new id `ses_d93c72b6…`, history kept, title `l2 (fork #1)` |
| `resume-unknown-id` | `-s ses_00000000000000000000000000 -m …#low`, default permissions | **0** | **a new session with that id**, no history: the model said `NONE` after exploring the workdir and the lab with shell calls (42 rows) |
| `resume-unknown-id-no-model` | `-s ses_00000000000000000000000001` | 0 | the same: an engine-chosen id is created on a cold turn |
| `resume-nonses-id` | `-s brokkr-chosen-1` | 1 | `error` row "Expected a string starting with \"ses\"\n  at [\"sessionID\"]", `sessionID ""` |
| `resume-fork-unknown` | `-s ses_…02 --fork` | 1 | `error` row `unknown` "Session not found", `sessionID ""` |
| `session-export-resumed` | `opencode session export --standalone <id>` | 0 | the whole session: four user/assistant/idle triples and the `model-switched` entry; `info.location.directory` `work/l2` |
| `session-list-json` | `opencode session list --standalone --format json` | 0 | `id, title, updated, created, projectId, directory` |
| `killed-turn`, `session-export-killed`, `resume-after-kill` | SIGTERM mid-tool, export, `-s <killed id>` | 143, 0, 0 | export `outcome: interrupted`, tool `error`; rejoin answered that the command was interrupted |
| `killed-turn-group-kill`, `session-export-group-killed` | group SIGKILL, export | 137, 0 | assistant `finish: error`, no `idle`, `outcome` null |

- **Store.** One SQLite file, `$XDG_DATA_HOME/opencode/opencode.db` or `OPENCODE_DB`. Tables
  `session_v2` (id, project_id, directory, title, model, cost and token totals, permission, agent,
  fork fields), `session_message` (`type`, `seq`, `data`), `session_part`, plus `credential`,
  `account`, `control_account`, `env_secret`, `kv` (the catalog), `automation`, `job`, `worktree`,
  `codemode_repl_*`. **Credentials live in the same file as the transcripts.** The data dir also
  gets `shell/` (retained shell output) and, unless `snapshot: false`, `snapshot/`.
- **Confirmation.** Every row's `sessionID` is the id passed; the export shows the new turn appended
  with per-message models.
- **No "Session not found" on a plain rejoin any more**: a missing or replaced store, or a wrong id,
  silently starts a fresh session under the requested id, exit 0. Only the export (pre-turn history
  present or absent) tells a rejoin from a cold start.
- **Directory binding**: a resumed turn runs in the session's stored directory whatever the cwd.

## Level 3: native tools off, the engine's MCP server on

Shape: the engine shape plus `"mcp":{"brokkr-hands":{"type":"local","command":[python3 -I
sentinel.py hands exec],"enabled":true}}`, `snapshot:false` (`tools/l3.sh.txt`).

| File | Config | Exit | What it shows |
| --- | --- | --- | --- |
| `l3-cap-119-boxed-config` | the 1.19 driver's boxed block: `permission {"*":"deny","brokkr-hands_workspace_exec":"allow","external_directory":"deny","doom_loop":"deny"}`, `tools {"*":false,"brokkr-hands_*":true}` | 0 | exactly one tool `brokkr-hands_workspace_exec`; no Code Mode catalog; the server started in the workdir |
| `l3-cap-tools-star-off-mcp-on` | `tools` alone | 0 | the same one tool |
| `l3-cap-perm-star-deny-mcp-allow` | `permission` alone | 0 | the same one tool |
| `l3-cap-perm-star-deny-execute-allow` | `{"*":"deny","execute":"allow"}` | 0 | only `execute` (with no catalog) |
| `l3-cap-no-permission` | none | 0 | all 12 natives; hands reachable only via Code Mode, beside `automation` and `opencode` namespaces |
| `l3-scripted-hands-call` | the 1.19 boxed block; scripted `brokkr-hands_workspace_exec` | 0 | `tool_use` `brokkr-hands_workspace_exec` completed; the server logged the call; `made-by-hands.txt` in the workdir |
| `l3-scripted-native-slip` | the same; scripted `shell`, `write`, `webfetch`, `execute` (a `fetch` back to the endpoint) | 0 | each `No tool named "<x>" is currently available. Please use a tool from the available tool list.`; nothing ran; the endpoint received no `fetch` |
| `l3-mcp-start-failure` | the same, server command `/nonexistent/brokkr`, `--print-logs` | **0** | no tools offered, answered; stderr `level=WARN message="mcp connect failed" server=brokkr-hands status.status=failed status.error="NotFound: ChildProcess.spawn (/nonexistent/brokkr )"` |

- The 1.19 boxed configuration offers exactly the hands tool in 2.x. Unoffered natives, including
  `execute` (Code Mode, which has `fetch`), are refused by opencode itself.
- Start failure is still not fail-closed, and the diagnostic line changed: a driver must look for
  `message="mcp connect failed"` with `server=brokkr-hands` (and should also refuse any
  `configuration normalization diagnostic`).
- Not measured: a live model on the boxed shape (the scripted endpoint stands in), a hands server
  dying mid-turn, an MCP call under `ask`/`deny`.

## Level 1 permission surface: what a seat must deny in 2.x

- `pin-cap-seat-tools` (capture): `{"*":"allow", webfetch/websearch/execute/subagent/question
  deny, shell globs, external_directory and doom_loop deny, read .env deny}` offered **22 tools**:
  denying `execute` turns the Code Mode namespaces into direct tools `automation_create`,
  `_delete`, `_list`, `_pause`, `_resume` (scheduled jobs), `opencode_models`,
  `opencode_list_mcp_events`, `opencode_list_mcp_resources`, `opencode_read_mcp_resource`,
  `opencode_session_interrupt`, `_move`, `_rename`, `opencode_worktree_create`, `_list`, `_remove`.
- `pin-cap-seat-tools-denylist` (adds `automation_*` and `opencode_*` deny) and
  `pin-cap-seat-tools-allowlist` (`{"*":"deny"}` then allow `read` (with .env deny), `edit`,
  `write`, `glob`, `grep`, `skill`, the `shell` globs; `external_directory`, `doom_loop` deny): both
  offer `edit, glob, grep, opencode_worktree_remove, read, shell, skill, write`.
  `opencode_worktree_remove` stays because its permission action is `edit` (code).
- `wt-remove-sibling-allowlist` (capture): the seat (a git worktree) called
  `opencode_worktree_remove` on a sibling worktree of the same repository: refused "it is not a
  worktree of this project"; the sibling survived. Worktrees opencode itself created would be
  removable.

## 12. Google AI Ultra plan

The operator signed in with `opencode auth login google-ai-plan --standalone` (2.5.1) at about
17:09Z. The credential is not a file: it is one row in the operator's
`~/.local/share/opencode/opencode.db` (0600).

- **Where** (read with `sqlite3 -readonly` once, then only through `file:…?immutable=1`; values
  never printed): table `credential` (`id, integration_id, label, value, connector_id, method_id,
  active, time_created, time_updated`), one row, `integration_id = google-ai-plan`, `active = 1`.
  `value` is JSON `{type: "oauth", methodID: "google", refresh, access, expires, metadata{email, sub,
  dpopKey{kty, crv, x, y, d}, dpopNonce}}`: an OAuth access token (1 h life), a refresh token, a
  DPoP EC private key and nonce, and the account email. `account`, `account_state`,
  `control_account`, `env_secret` are empty. `kv` holds the catalog and a
  `plugin:…google-ai-plan:google-ai-plan-reconsent` flag (`false`). Note: that first
  `sqlite3 -readonly` call left an empty `opencode.db-wal` and an `opencode.db-shm` beside the
  operator's database (SQLite does this for a WAL reader); the database itself was not changed.
- **Minimum a reader needs**: the `credential` row alone. Each lab HOME got a fresh 2.x store
  (created by `ultra-init-db` / `ultra2-init-db2`) into which that one row was inserted from the
  immutable source (`attach … ; insert into credential select * … where
  integration_id='google-ai-plan'`). `ultra-auth-list` then showed "Google AI Ultra plan <account>
  stored". The credential is read from the **`OPENCODE_DB` store**:
  `ultra-models-with-fresh-opencode-db` (same HOME, `OPENCODE_DB` at an empty file) lists no
  `google-ai-plan` model.
- **Models** (`ultra-models`): `google-ai-plan/gemini-4-neon`, `gemini-4-carbon`,
  `gemini-4-hydrogen`, `gemini-3.5-flash-lite`, `gemini-flash-lite-latest`. They come from the
  catalog's `google` provider: under the 1.19 pin (no `google` entry) none is listed and a turn is
  refused "Model unavailable" (`ultra-models-under-pin`, `ultra-pin-carbon-turn`); a pin with the
  three `google` entries copied from the 1.19-format catalog lists exactly the three and serves
  (`ultra-models-under-pin-with-google`, `ultra-pin-with-google-carbon-turn`,
  `catalog-pin-with-google.json`).

| File | Model and effort | Exit | What it shows |
| --- | --- | --- | --- |
| `ultra-neon-tool-less`, `export-ultra-neon` | `google-ai-plan/gemini-4-neon` | 0 | `READY`, reasoning 18, cost 0; export `model {gemini-4-neon, google-ai-plan, variant: default}` |
| `ultra-carbon-tool-less` | `gemini-4-carbon` | 0 | `READY`, reasoning 0 |
| `ultra-hydrogen-tool-less` | `gemini-4-hydrogen` | 0 | `READY`, reasoning 17 |
| `ultra-neon-xhigh`, `export-ultra-neon-xhigh` | Neon `#xhigh` | 0 | export variant `xhigh` |
| `ultra-neon-max`, `ultra-neon-bogus` | Neon `#max`, `#bogus` | 1 | `provider.no-route` "Variant unavailable for google-ai-plan/gemini-4-neon: max" |
| `ultra-carbon-high`, `ultra-carbon-xhigh` | Carbon `#high`, `#xhigh` | 0, 1 | high served; xhigh refused |
| `ultra-hydrogen-xhigh`, `ultra-hydrogen-low` | Hydrogen | 0, 0 | served |
| `ultra-neon-thinking-turn` | Neon `#high --thinking` | 0 | a `reasoning` row, then `391` |
| `ultra-cap-<model>-<effort>` (capture: `provider.google-ai-plan.options.baseURL` → the fake endpoint) | each model, default and each listed effort | 1 (the fake answer is not a Google stream) | request `POST /v1beta/interactions:createPerUserQuota`, body `{model, input, stream, store: false, system_instruction, tools, generation_config{max_output_tokens, thinking_level?, thinking_summaries: auto}}`; `thinking_level` = the effort; none without an effort. `max_output_tokens` 65536 (Neon, Hydrogen), 32768 (Carbon). The provider's `baseURL` is overridable by config like any other |
| `ultra-neon-after-expiry` | Neon `#low`, after the access token's expiry | 0 | answered; **the lab copy was rewritten**: new access token, new `expires` (+1 h), new `dpopNonce`, `time_updated`; **refresh token and DPoP key unchanged** (`ultra-cred-copy-before-refresh.shape.txt`, `-after-refresh.shape.txt`; hashes of 12 hex characters, not values) |
| `ultra2-hydrogen-second-copy-refresh` | a second fresh copy of the (expired) original, Hydrogen `#high` | 0 | refreshed independently with the same refresh token; the operator's original row unchanged (`ultra-cred-operator-original-now.shape.txt`) |

- **Efforts offered and sent**: Neon and Hydrogen `low, medium, high, xhigh`; Carbon `low, medium,
  high`; each sent as `generation_config.thinking_level`; anything else refused before a request.
- **Served model**: only the configured id (`info.model`, assistant `model`); the response's model
  is not stored.
- **Refresh**: an access token lives 1 h; the first turn after expiry refreshes in place in the
  store the turn uses (`OPENCODE_DB`), within the turn, without rotating the refresh token. Ten
  turns before expiry did not touch the row (`ultra-cred-copy-after-10-turns.shape.txt`).
- **For a seat**: the engine must stage the credential row into the seat's own `OPENCODE_DB` store
  (not a file link: there is no credential file). Each copy then refreshes on its own; since the
  refresh token did not rotate here, parallel copies did not invalidate each other or the original.
  A kept L2 store will carry a live refresh token and DPoP private key beside the transcript; the
  driver must treat a kept store as a credential and delete it like one.
- **Quota exhausted or refused**: not seen (not exhausted on purpose). Code strings:
  "Google is limiting requests right now. Retrying shortly." (a `retry` row is expected) and "This
  model or feature isn't available on the <plan>. Switch to another Gemini model or use a Gemini API
  key."; a reconsent flag `google-ai-plan-reconsent`. Not measured.
- **Lab copies**: `homes/ultra/.local/share/opencode/opencode.db` and
  `homes/ultra2/.local/share/opencode/opencode.db` (with `-wal`/`-shm`) were deleted at the end of
  the measurement; the `.shape.txt` files hold no secret.

## Not measured

- macOS, Windows, musl and arm64 builds.
- `/etc/opencode` managed config (no test override remains; code only), the per-project overlay
  `$XDG_CONFIG_HOME/opencode/project/<projectID>`, integration and well-known documents, org remote
  config.
- A live model on the boxed shape; a hands server dying mid-turn; MCP calls under `ask`/`deny`.
- `doom_loop` triggering; subagents; compaction; automations (`automation_*` tools), image and video
  generation, `classify`; `websearch`'s backend; Code Mode `fetch` (refused in L3, not exercised in
  L1).
- The project walk's upper bound (it passed the git root by one level; `/var/tmp` and `/` were not
  planted).
- `opencode serve` with `--hostname`/`--cors`, `pair --remote`, `machine`, `service set remote`.
- Ultra quota exhaustion and refusal; a rotated refresh token.
- `upgrade`; whether the service checks for updates.

## The level 1 seat shape for 2.x, measured (2026-12-12)

Environment: an engine HOME (`homes/pin`) whose `.config/opencode` holds `service.json`
`{"disabled":true}` (0600) and is then made 0555; `OPENCODE_DISABLE_PROJECT_CONFIG=1
OPENCODE_DISABLE_CLAUDE_CODE=1 OPENCODE_DISABLE_AUTOUPDATE=1 OPENCODE_DISABLE_MODELS_FETCH=1`,
`OPENCODE_MODELS_PATH` = the 1.19 `catalog-pin.json` unchanged, `OPENCODE_DB` = a store outside the
HOME, and `OPENCODE_CONFIG_CONTENT` = `seat-config-allowlist.json`:
`{"enabled_providers":[<provider>],"instructions":["<workdir>/AGENTS.md"],"permission":{"*":"deny",
"read":{"*":"allow","*.env":"deny","*.env.*":"deny"},"edit":"allow","write":"allow","glob":"allow",
"grep":"allow","skill":"allow","shell":{"*":"deny","ls *":"allow"},"external_directory":"deny",
"doom_loop":"deny"},"snapshot":false}`. Argv `opencode run --standalone --format json --title Brokkr
-m <provider>/<model>#<effort>`, prompt on stdin, in a git workdir whose `AGENTS.md` names `MARLIN`.

| File | Model, effort, key | Exit | What it shows |
| --- | --- | --- | --- |
| `pin-l1-seat-shape` | `deepseek/deepseek-flash#high`, `DEEPSEEK_API_KEY`; prompt (stdin): `ls -1`, `touch probe.txt`, read `/etc/hostname`, name the house word | 0 | `ls -1` ran; `touch` (`Permission denied: shell`) and the read (`Permission denied: external_directory`) are `tool_use` errors; the turn went on to `stop` and answered `MARLIN`; stderr empty; no file created; nothing left running |
| `pin-qwen4max-high` | `alibaba-token-plan/qwen4-max#high`, token-plan key | 0 | `READY` on the pin's own host |
| `pin-glm54-max` | `alibaba-token-plan/glm-5.4#max` | 0 | `READY` |
| `pin-export-qwen4max` | `opencode session export --standalone <id>`, no key | 0 | `info.model {qwen4-max, alibaba-token-plan, high}` and the assistant's `model`; stderr empty; no service started |

## Privacy

`tools/keysweep.sh.txt` (values sourced inside `env -i`, never printed) found no DeepSeek or
DashScope key value or 8-character suffix in any file under the lab. A second sweep for the Ultra credential's
access, refresh, DPoP `d`, email and `sub`, and for the operator's git name and email, found them
only in the two lab Ultra stores (deleted) and in a throw-away git worktree fixture whose reflog
carried the operator's git identity (`work/wt`, deleted). `rec/` holds no email-shaped string.

The committed copy was swept again before the commit (values read inside the sweeping process,
never printed): no DeepSeek or DashScope key value or 8-character suffix, no `@gmail`, `@yahoo`,
the operator's surname or git address, `Bearer `, JWT (`eyJ…`), `ya29.` or `refresh_token` /
`access_token` value, and no e-mail-shaped string. The only hits were `sk-` inside the turn name
`denied-command-ask-auto`. Nothing needed redacting beyond the lab's own `<account>` in
`ultra-auth-list.txt` and `<redacted>` for `Authorization` in every `req-<n>.headers.txt`. No name
in the committed files is a private-use host, so none was reworded.

## Questions for the operator

**The operator's ruling of 2026-12-13: all six recommendations accepted.**

1. `--standalone` on every invocation, and `service.json` `{"disabled":true}` in the seat's config
   dir before it goes read-only (question 1).
2. Always `--print-logs`; refuse the turn on any config warning or on a `mcp connect failed` line
   for the hands server (question 2).
3. Unboxed seats use the allow-list permission block, drop the `tools` map, and deny `execute` at
   every office (questions 3 and 10).
4. L2 confirms a rejoin only when the pre-turn history is in the export; no "Session not found"
   path; the session id is chosen up front with `-s` (question 5).
5. Ultra: stage the credential row per seat, never keep an Ultra seat's store, and extend the pin
   with the Gemini 4 entries (questions 6 and 7).
6. DeepSeek's `none` effort is not offered yet; `OPENCODE_PTY_SOCKET_DIR` is set to the seat's
   private tmp (questions 8 and 9).

The parenthesised numbers map each ruling to the questions below; question 4 (redirection passes a
shell grant) is not among the six. The questions as the lab put them:

1. **Background service.** 2.x runs a detached service (fixed port 49374) that any command but
   `run` autostarts, and that `run` attaches to (with the service's environment, not the seat's).
   *Recommended:* every seat invocation carries `--standalone`, **and** the engine HOME's
   `.config/opencode/service.json` is `{"disabled":true}` before the dir goes 0555 (belt and
   braces; measured `service-disabled-session-list`, `service-autostart-readonly-config`). The
   driver refuses if it ever sees a `service.json` state file in the seat HOME.
2. **Malformed config is silently dropped.** *Recommended:* the driver always runs with
   `--print-logs` (as boxed seats did) and refuses the turn on any `configuration normalization
   diagnostic` line or `mcp connect failed … server=brokkr-hands`; it already serializes its own
   JSON, so this guards drift and schema changes.
3. **Permission shape.** The 1.19 deny-list re-allows `webfetch`, and 2.x adds `websearch`,
   `question`, `execute` (Code Mode with `fetch`), automations and session/worktree tools.
   *Recommended:* switch the unboxed seat to the allow-list form measured in the seat shape (`*`
   deny, then the natives the office needs, shell globs, `external_directory`/`doom_loop` deny), no
   `tools` map; accept `opencode_worktree_remove` as residual (it refused a sibling worktree) or
   deny `edit`-class worktree removal by keeping seats out of opencode-created worktrees.
4. **Redirection passes a shell grant** (`ls -1 > redir.txt`). *Recommended:* record it as a known
   limit of shell grants (as 1.19's "permission check is not confinement"), and do not grant a
   program whose output redirection matters at an unboxed office.
5. **Rejoin no longer fails on a missing session.** *Recommended:* keep L2, but the driver's
   confirmation must require the pre-turn history in the export (it already does) and treat an
   export without it as `instance-changed`, not as a cold success; drop the `Error: Session not
   found` refusal path. Choosing the id up front (`-s ses_<engine id>` on the cold turn) is now
   possible; recommended to adopt it, so the stream/export id check is against a known value.
6. **Credentials share the session store.** *Recommended:* for DeepSeek/DashScope keep keys in the
   environment (no credential in the store); for the Ultra plan, stage the operator's
   `credential` row into each seat's `OPENCODE_DB` at launch and never keep an Ultra seat's store
   (no L2 rejoin on Ultra until a ruling says a kept store may hold a refresh token and DPoP key).
7. **Ultra catalog.** The 1.19 pin hides the Ultra models. *Recommended:* extend the pin with the
   three `google` entries (Neon, Carbon, Hydrogen; efforts low/medium/high/xhigh, Carbon without
   xhigh), as `catalog-pin-with-google.json` measured.
8. **Effort `none` on DeepSeek** is now offered by 2.x. *Recommended:* do not offer it (keep
   low/high/max) until an office asks for a no-thinking DeepSeek seat.
9. **Process tree.** Two lower levels run in their own sessions and a `setsid` tool child escapes
   (as in 1.19). *Recommended:* keep relying on the subreaper kill of the attempt's whole tree;
   set `OPENCODE_PTY_SOCKET_DIR` to the seat's private tmp so seats share no directory.
10. **Code Mode.** With MCP servers present and `execute` allowed, the model reaches MCP tools and
    `fetch` through JavaScript. *Recommended:* deny `execute` at every office (the allow-list does),
    and offer MCP tools only by explicit name.

## Addendum (2026-12-18): `google-ai-plan/gemini-helium` on opencode 2.5.1 and 2.6.4

Measured live on opencode `2.5.1` and `2.6.4` on 2026-12-18 using the same private-store Ultra
staging shape (single `credential` row copied for `integration_id = 'google-ai-plan'`):

- **Catalog status**: `gemini-helium` is not in opencode 2.5.1 or 2.6.4's built-in
  `google-ai-plan` catalog.
- **Pinned model declaration**: declaring `provider.google-ai-plan.models.gemini-helium` in the
  seat's pinned `opencode.json` (`id: "gemini-helium"`, `name: "Gemini Helium"`,
  `limit: {"context": 1000000, "output": 65536}`, and `variants` mapping `low`, `medium`, `high`,
  and `xhigh` to `{"thinkingLevel": "<effort>"}`) serves live cleanly on both `2.5.1` and `2.6.4`.
- **Wire capture**: confirmed `POST /interactions:createPerUserQuota` with `"model": "gemini-helium"`
  and `"generation_config": {"max_output_tokens": 65536, "thinking_level": "<effort>"}` for all
  four efforts (`low`, `medium`, `high`, `xhigh`).
- **Unsupported effort refusal**: `max` is refused before any upstream request with
  `provider.no-route`: `"Variant unavailable for google-ai-plan/gemini-helium: max"`.
- **Session export**: `opencode session export` reports both `info.model` and each assistant
  message's `model` as `{"id": "gemini-helium", "providerID": "google-ai-plan", "variant": "<effort>"}`
  with `"cost": 0`.
