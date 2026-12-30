# Muse Code 1.4.28: the headless turn, its refusals, its switches, its sessions and its boxed hands, measured by hand

This record is the evidence for a `muse` adapter and a `brokkr driver muse` (decision 0075,
levels 1, 2 and 3). `brokkr probe harness` does not know Muse Code, so every figure here was
measured by hand. Each turn's stdout and stderr are in `muse-code-1-4/` as the CLI wrote them
(stdout as `<name>.ndjson` for JSON lines or an empty stdout, `<name>.json` for one JSON document,
`<name>.txt` for plain text; stderr as `<name>.stderr`), except where "What was cut" below says
otherwise. Next to them are `<name>.cmd` (argv, cwd, the environment by name and value, the bound,
the elapsed time and any muse process still alive 0.5 s after the exit; no credential value
appears) and `<name>.exit`. Where a turn needs more there is also `<name>.requests/` (the request
bodies a local fake endpoint received, with header names only plus five non-secret header values),
`<name>.starts` (the MCP sentinel log of that turn), `<name>.hooks.txt` (the hook log) or
`<name>.strace`. `muse-code-1-4/tools/` holds the lab's scripts and `muse-code-1-4/help/` the
`--help` text of each subcommand, which the "(help)" statements below quote.

### What was cut

The lab's `rec/` held 33 MB, almost all of it repeats of three texts every model request carries:
the 64 KB system prompt (`instructions`), the 47 KB tool definitions (`tools`) and a 26 to 37 KB
developer message. The committed copy keeps every recording, and shrinks those texts by naming
where their bytes are, at 4.0 MB in all (1,225 files):

- **Renames** to the kinds of file the tree already holds: stdout `<name>.stdout` became `.ndjson`,
  `.json` or `.txt` by its content, and `<name>.hooks` became `<name>.hooks.txt`.
- **Request bodies** (`*.requests/*.json`) and the transport traces (`REQUEST:` and `SSE RESPONSE:`
  lines of `live-01-default-json.stderr`, `live-03-judge-default.stderr`,
  `live-05-spark-1.2-max.stderr`, `cap-transport-trace.stderr`) were decoded and re-encoded with
  each text of 1,500 characters or more (a `tools` array counted as its `json.dumps(indent=1)`)
  replaced by an object `{"elided": …, "chars", "sha256"}`. `elided` reads "same as
  requests-shared/instructions.txt", "same as requests-shared/developer-message.txt", "same as
  requests-shared/tools.json" (the three texts of `cap-tool-less-json.requests/002.json`, kept
  whole in `muse-code-1-4/requests-shared/`), "same as <an earlier file and JSON path>", or
  "unified diff against <one of those>" with the diff in `diff`; patching the named text with it
  gives back the text whose `sha256` is given (checked for all 110 diffs against the shared files).
  A text that is none of those is kept whole. The re-encoding changes spacing only.
- **The approval judge's review context** (`{"record":"approval_review_context",…}`, 37 to 39 KB,
  one JSON line) is kept whole in `cap-bash-disable-sandbox.requests/003.json`; in nine other
  judge requests and in the judge `REQUEST:` line of `live-03-judge-default.stderr` it keeps its
  first 4,000 and last 2,000 characters around a `[… N chars elided (sha256 …) …]` marker. A
  repeat of the same context in a judge retry reads "same as" the first.
- **The two session exports** (`live-l2-export.json`, `echo-l2-export.json`) had the same treatment
  for their `base_instructions`, `run_context_messages` and `reminder_roster`, re-encoded with
  `indent=2`.
- **The effort matrix's stdouts** (`cap-effort-*.ndjson`, the 40 that ran): only the
  `runtime.command.accepted`, `run.model.configured`, served-model `task.lifecycle.status`,
  `run.output.delta`, `run.usage` and `run.terminal.*` rows are kept; one
  `{"elided_rows", "elided_bytes", "payload_types", "note"}` row stands where the others were. Their
  requests and stderr are whole.
- **Host-shaped names** the tree's private-host check reads as hosts were rewritten in every file
  before the elision (so each `sha256` is of the rewritten text): in the skill catalog's
  `bundled:` paths the first segment `skills` is now written `<skills>` (3,443 times), in the
  `tool-output:` URIs the first segment `local` is now `<local>` (8), and the last two numbers of
  the judge policy's link-local range (`169.254.…/16`) are now `x.x` (30).
- **Whitespace**: 21 files (`*-none.stderr` of the effort matrix, `echo-l2-resume-headless.stderr`,
  `model-profile-*.txt`, `usage-*`, `echo-prompt-file.txt`) and 11 of the `help/*.txt` lost a blank
  line at their end so the tree's whitespace check passes.
- **Not committed**: the lab's `homes/`, `work/`, `scratch/`, `inst/`, `dl/`, `home-help/` and the
  binaries.

- **Subscription metadata**. The account's numeric tier in the transport traces
  `live-01-default-json.stderr` and `live-03-judge-default.stderr` is written as `<tier-id>`.
- **Lab scripts**. The archived copies of `tools/cap.sh` and `tools/cap2.sh` quote the
  PID read from each file and its path. Each recording used one PID per file.

Every other stdout, stderr, `.cmd`, `.exit`, `.starts`, `.strace` and hook log is byte for byte.

## Provenance

| Figure | Source |
| --- | --- |
| Every live turn (`live-*`) | measuring seat, 2026-12-12, Linux workstation, lab `/var/tmp/probe-muse`, the operator's signed-in Meta account (subscription tier `Muse Code High Usage`) |
| Turns marked **capture** (`cap-*`) | `muse-code-1-4/tools/fakeresp.py`, a fake Meta Model API on 127.0.0.1 reached with `--base-url http://127.0.0.1:4781x/v1`. It answers `GET /muse-code/models` with the catalog (the operator's cached catalog rows re-shaped as an OpenAI-style list, `muse-code-1-4/tools/catalog-response.json`) and `POST /v1/responses` with a scripted OpenAI Responses SSE stream (`muse-code-1-4/tools/scripts/*.json`): text, function calls, or an HTTP error. It also answers the side agents (the approval judge, the goal reminder) by their `x-tbh-agent-role` header. No model is called and no allowance is spent. The real credential still rides each request as a bearer header, which the fake never stores |
| Turns on `--provider echo` (`echo-*`, `cfg-*`) | the CLI's built-in offline provider, which echoes the prompt. No network model |
| Environment names, setting keys, built-in profile names, the sandbox helper, file names | `strings -n 6` of the binary (`scratch/strings.txt`, not part of the record) and the bundled skill `manage-settings/SKILL.md` and `migrate/SKILL.md` that the CLI unpacks into its data dir. These are quoted as "code" or "doc" below and do not count as measured |
| The launcher's update switches | `dl/muse-launcher.sh` as read (doc) |

The live turns can be rerun only with a Meta login or a `META_API_KEY`. The capture and echo turns
need neither (capture turns still need a credential file, because the CLI refuses to start the
`meta` provider without one).

## Host and versions

| Item | Value |
| --- | --- |
| Host | Linux x86-64, Ubuntu 26.04.1 LTS, kernel 7.0.0-38-generic, `kernel.apparmor_restrict_unprivileged_userns = 1`, `/usr/bin/bwrap` 0.11.1. macOS: not measured |
| Muse Code | `Muse Code 1.4.28 (1.4.28-R10562.1)` (`version.txt`), build sha `6e0a20b82f`. One static ELF, `inst/muse-bin-1.4.28-R10562.1`, 469,608,824 bytes, sha256 `987080744b3928c3dd9b6ad1165632991b089c044609af7daec1efcd303d4202`, fetched by Meta's launcher (`inst/muse`, sha256 `ffb95b82…079f`, identical to `dl/muse-launcher.sh`) from channel `muse-stable`. Every turn calls the `muse-bin-…` binary directly, never the launcher |
| Account | Meta account login (`muse login`, device code) in `~/.config/muse/auth.json`. Lab homes link to it (below) |
| Environment | every turn ran under `env -i` with `HOME=$LAB/homes/<name>`, `PATH=/usr/bin:/bin`, `TMPDIR=$HOME/tmp`, plus the variables named per turn. No `XDG_*` variable was set |
| Credential, minimum | one symlink, `$HOME/.config/muse/auth.json -> <operator's auth.json>`. Nothing else is needed (`usage-1-before-live`, all live turns). `MUSE_AUTH_PATH` exists only in the launcher, not in the binary (code) |
| Models (account catalog) | `muse-wonder-1.0` (default), `muse-ember-1.1`, `muse-ember-1.0`, `muse-spark-1.3`, `muse-spark-1.2` (`list-models-lab`). Hidden in the catalog: `muse-wonder-1.0-contributor`, `muse-spark-1.3-contributor`, `muse-spark-1.2-contributor`, `muse-image-1.0`, `assetgen-nano-1.0`, `assetgen-pro-1.0` |
| Spend | 14 live runs, 18 counted model calls. `run.usage` totals: 563,493 input tokens (182,182 cached), 1,773 output tokens (1,112 reasoning). Uncounted side calls seen in the transport trace: one goal-reminder call (5,118 tokens, `live-01`) and one approval-judge call (15,275 tokens, `live-03`). One more request reached Meta and was refused (`err-unknown-model`, HTTP 404, no tokens). Allowance: no data before the first turn (`usage-1-before-live`, `usage-2-before-first-live`). After the first turn the 5-hour window stood at 1% and the week at 0%. At the end they stood at 4% and 1% (`usage-3-after-13-live`, `usage-4-final`) |

What the recordings contain from the host: lab paths under `/var/tmp/probe-muse/...`, uid 1000
(`live-02-tools`, the `kill-*` trees, `cap-sandbox-strace`), the hostname `ripper` (the
`cap-perm-*` reads of `/etc/hostname`) and `/run/user/1000`. The lab homes (`homes/*`, not part of
the record) hold symlinks to the operator's credential and must never be committed. No e-mail
address appears anywhere under the lab (a regex scan of every file under `rec/`, `tools/`, `help/`
and `dl/` found none). The committed copy was scanned again for e-mail
addresses, the operator's name, bearer headers, JWT and key prefixes and account identifiers: the
only hits were three-letter runs inside encrypted reasoning. The host user name does not appear.

## The turns (level 1)

Unless the row says otherwise, each turn ran `muse-bin exec --json <prompt>` with stdin from
`/dev/null`, in a fresh workdir under `$LAB/work/`. Capture turns also pass `--base-url
http://127.0.0.1:47811/v1 --model muse-spark-1.3`, and most pass `--disable-reminders`.

| File | Flags or environment beyond the common ones | Exit | What it shows |
| --- | --- | --- | --- |
| `echo-plain`, `echo-json` | `--provider echo`, with and without `--json` | 0 | Without `--json`, stdout carries only the final text (`echo: say hi`). With it, stdout is JSONL, one envelope per line. The echo provider needs no credential and also runs the goal-reminder side task |
| `cap-tool-less-json` (capture) | none | 0 | The full stream of a tool-less model turn (event list below). Six requests: `GET /muse-code/models`, one main `POST /v1/responses` (effort `high`), then four `goal-reminder` side requests at effort `minimal`. The fake's reminder answered with text instead of the decision tool, so the reminder retried. `run.usage` counts one call |
| `live-01-default-json` | no `--model`, no effort, reminders on, `MUSE_TRANSPORT_TRACE=1` | 0 | `READY` on **`muse-wonder-1.0` at effort `max`**: the server echoed `model: muse-wonder-1.0` and `reasoning.effort: max`. 32,076 tokens. A hidden goal-reminder call followed on `muse-spark-1.3` at `minimal` (5,118 tokens), which is absent from `run.usage` (`calls: 1`, `children_included: false`). The first `allowance` object appeared here |
| `live-02-tools` | `--disable-sandbox --approval-mode never --disable-reminders --model muse-spark-1.3 --reasoning-effort low` | 0 | `write_file` and `bash` (`ls -1 && id -u`) both ran under `policy_decision: allow:policy`. The `tool.result` text of `bash` is a JSON document that holds `command`, `exit_code`, `output` and `truncated`. Three model calls |
| `cap-tools-ns`, `cap-tools-dot` (capture) | default approval and sandbox | 0 | `write_file` worked. `bash` failed with `environment failure: bubblewrap setup failed before command execution: bwrap: loopback: Failed RTM_NEWADDR: Operation not permitted … Do not retry`. Both call spellings (`name: bash` + `namespace: muse`, and `name: muse.bash`) are accepted |
| `cap-tools-plain` (capture) | no `--json`, `--disable-sandbox --approval-mode never` | 0 | stdout carries the final text only (`DONE-TOOLS`) |
| `echo-prompt-*` (echo) | argv, `--prompt-file`, stdin, stdin held open, `-`, empty | see Facts | Only argv and `--prompt-file` are read. stdin is never read as the prompt, so a held-open stdin does not block |
| `err-bad-flag` | `--no-such-flag` | 2 | stderr `error: unexpected argument '--no-such-flag' found` + a tip + one usage line. stdout empty |
| `err-no-credential` | a fresh HOME | 1 | `missing meta credentials: run \`muse login\` or set META_API_KEY, or save credentials at <HOME>/.config/muse/auth.json`. No request is sent |
| `err-corrupt-credential` | `auth.json` holding non-JSON | 1 | `malformed auth file at <path>: expected ident at line 1 column 2` |
| `err-corrupt-credential-2` | `auth.json` = `{"schema_version":1}` | 1 | `missing meta credential in <path>: run \`muse login\` or set META_API_KEY` |
| `err-bad-api-key-env` | no file, `META_API_KEY=invalid-key-for-probe` | 1 | `failed to fetch model catalog: authentication failed: your API key from META_API_KEY was rejected — update or unset it` (refused at the catalog fetch, before any turn) |
| `err-unknown-model` | `--model no-such-model` | 1 | Not caught locally: the request reached Meta and came back HTTP 404. Events: `run.model.configured` naming the bad id, `task.lifecycle.failed`, `run.usage` (`failed_calls: 1`), `run.terminal.failed` with reason ``model `no-such-model` does not exist or you lack access [request_id=…]``. stderr `run ended with Failed: …` |
| `err-hidden-model` | `--model muse-image-1.0` | 1 | `model muse-image-1.0 generates images and cannot be used for chat` (local, no request) |
| `cap-provider-error-400` (capture) | the endpoint answers 400 | 1 | no retry. `run.terminal.failed`. stderr `run ended with Failed: API error 400: capture: bad request (invalid_request_error)` |
| `cap-provider-error-429`, `cap-provider-error-500` (capture) | the endpoint answers 429 or 500 | 124 | retried up to 10 attempts with delays of 1, 2, 4, 8, 16 and 32 s, then 60 s per attempt (`task.lifecycle.status` rows `retrying meta model stream in …ms (attempt n/10)`). That outlasted the 200 s bound, and on SIGTERM stderr read `received SIGTERM; flushed session logs` |
| `live-05-spark-1.2-max` | `--model muse-spark-1.2 --reasoning-effort max`, traced | 1 | The client sent `max`, which the catalog does not list for spark-1.2. The server refused it: `API error 400 … reasoning_effort 'max' is not supported for model 'muse-spark-1.2'. Supported values: [minimal, low, medium, high, xhigh]` |
| `cap-effort-<model>-<effort>` (capture, 50 turns, one request dir `cap-effort-matrix.requests`) | each of the five models × no flag, `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`, `ultra`, `bogus` | 0/2 | Every accepted word is sent as `reasoning.effort` unchanged, whatever the catalog lists. `ultra` is sent as **`xhigh`**, with one stderr line `tbh: reasoning effort ultra is not available (gate ultra_reasoning_effort is closed); using xhigh` and exit 0. `none` exits 2: `--reasoning-effort none is not supported with --provider meta; choose minimal|…|ultra`, followed by the whole top-level help. `bogus` exits 2 (clap). With no flag the capture sent `high`; live sent `max` (`live-01`). With no `--model` the fake catalog gave `model catalog has no visible models` (an artifact of the fake catalog; the live default is `live-01`) |
| `live-04-model-<model>-low` | each of wonder-1.0, ember-1.1, ember-1.0, spark-1.2 at `low` | 0 | `READY`. The `task.lifecycle.status` facet `producer.detail.model` and `run.usage.models[].model` both name the requested model |
| `model-profile-*` | `muse model-profile show <model> [--effort]` | 0 | The same four knobs for every model and tier (`base_instructions_variant full`, `default_reasoning_effort high`, …). It says nothing about what the wire sends |
| `cap-transport-trace` (capture) | `MUSE_TRANSPORT_TRACE=1` | 0 | stderr carries every model request body (`REQUEST: {…}`) and every SSE line (`SSE RESPONSE: …`), side agents included. This was the only way found to see the effort that was actually sent and the effort and model the server echoed |
| `cap-contributor-on`, `cap-contributor-off` (capture) | `--contributor-mode on` / `off` | 0 | `on` rewrites the model id to **`muse-spark-1.3-contributor`** and sends header `x-tbh-contributor-mode: 1`. `off` (and the default here) sends the bare id with `0` |
| `cap-net-strace`, `cap-telemetry-default-strace-2`, `cap-telemetry-off-strace`, `cap-telemetry-off-strace-2` (capture, `strace -e connect`) | default; `-c telemetry.enabled=false` | 0 | Even with the model endpoint moved to localhost, the CLI opens TLS connections to `api.meta.ai` (157.240.9.18): 3 by default and 1 with telemetry off, measured twice each. DNS asked only for `api.meta.ai`. No other host was contacted. What each connection carries is not visible (TLS) |
| `version`, `list-models-lab`, `config-status`, `usage-*` | read-only commands | 0 | `exec --list-models` prints `muse: local session messaging disabled: session logging is required` on stderr. `config status --json` reports both enterprise planes (`defaults`, `policy`) `system_file` `absent` |

### Permissions (capture, scripted tool calls)

The scripts in `muse-code-1-4/tools/scripts/`: `bash1.json` calls `muse.bash` `ls -1 && id -u && touch
made.txt`. `perm.json` calls `write_file w.txt`, `bash touch b.txt && echo ran`, `read_file
/etc/hostname` and `bash cat /etc/hostname`. `rm.json` calls `bash rm -rf victim && echo removed` and
`bash curl … 127.0.0.1:9`. "Judge" is the LLM approval reviewer (`x-tbh-agent-role: judge`). The
fake judge answers by script with `muse.submit_approval_assessment` (`approve` or `escalate`), or
with plain text, which the CLI counts as no answer and retries three times.

| File | Flags | Outcome |
| --- | --- | --- |
| `cap-bash-default` | defaults (sandbox on, `on-request`, judge on) | `allow:policy`, then the sandbox fails (`RTM_NEWADDR`). No judge call |
| `cap-bash-net-enabled`, `cap-bash-net-restricted` | `--sandbox-network enabled` / `restricted` | the sandbox fails: `setting up uid map: Permission denied` / `RTM_NEWADDR` |
| `cap-bash-sandbox-never`, `cap-bash-disable-approval` | `--approval-mode never`; `--disable-approval` | the same sandbox failure. Approval is not the blocker |
| `cap-bash-disable-sandbox` | `--disable-sandbox` | the judge was called 3 times (it got text, not a decision), then the call was refused: `tool denied: this action needs approval, but no one is available to answer it in this headless run. To run it, allow it with a permission rule or profile, or use an interactive session.` The turn went on and exit was 0 |
| `cap-bash-nosandbox-judge-approve` | `--disable-sandbox`, the judge approves | ran. `policy_decision: allow:llm_judge`. **An LLM decided** |
| `cap-bash-nosandbox-judge-escalate` | `--disable-sandbox`, the judge escalates | the same headless denial. The turn continues |
| `cap-bash-nosandbox-judge-off` | `--disable-sandbox --approval-judge off` | ran under `allow:policy`: the rule-based classifier passed `ls -1 && id -u && touch made.txt` without anyone |
| `cap-rm-nosandbox-judge-off` | `--disable-sandbox --approval-judge off` | `rm -rf victim` was denied (needs approval, headless). `curl` to localhost was allowed under `allow:policy` |
| `cap-rm-nosandbox-judge-on` | `--disable-sandbox` | both went to the judge (6 judge requests), both were denied after the judge escalated or gave no answer |
| `cap-rm-nosandbox-untrusted-judge-off` | `--approval-mode untrusted --approval-judge off` | both denied |
| `cap-bash-nosandbox-never`, `cap-perm-nosandbox-never` | `--disable-sandbox --approval-mode never` | everything ran: writes, `touch`, and reads outside the workspace (`/etc/hostname` through `read_file` and through `cat`) |
| `cap-bash-yolo` | `--yolo` | ran. stderr `muse: workspace trust: trusted source=run-flag`: `--yolo` also trusts the workspace |
| `cap-perm-unrestricted` | `--permission-profile :unrestricted` | everything ran, with no sandbox and no approval |
| `cap-perm-readonly` | `--permission-profile :read-only` | `write_file` → `tool failed: tool policy denied filesystem write`. `bash` was tried in the (failing) sandbox. `read_file /etc/hostname` succeeded |
| `cap-perm-askme` | `--permission-profile :ask-me` | `write_file` ran. `bash` went to the (failing) sandbox. No judge |
| `cap-perm-autoreview-nosandbox` | `--permission-profile :auto-review --disable-sandbox` | `write_file` ran. `touch b.txt && echo ran` went to the judge and was denied. **`cat /etc/hostname` ran without review** (`allow:policy`) |
| `cap-perm-readonly-never`, `cap-perm-askme-never` | a profile plus `--approval-mode` | exit 2: `--permission-profile cannot be used with --approval-mode.` |
| `cap-perm-default-sandbox` | `--approval-mode never` | `read_file /etc/hostname` succeeded. Both `bash` calls hit the sandbox failure |
| `echo-perm-profile-bogus` | `--permission-profile bogus` | exit 1, `Permission profile 'bogus' is unavailable: profile does not exist.` |

## Facts

### The headless turn and its stream

- **Headless mode** is `muse exec [PROMPT]`. `--json` writes JSONL on stdout, with nothing else on
  stdout (checked on every capture and live stdout). Progress and warnings go to stderr as
  `muse: …` lines. Without `--json`, stdout is the final answer text only.
- **Every row is one envelope**: `{schema_version: 1, id, stream: {kind, id}, sequence,
  recorded_at (µs), record_type: event|status|reconciliation, durability: durable|ephemeral,
  causation_id, payload_type, payload_schema_version, payload}`. `stream.id` of the `session` stream
  **is the session id** and is on every row. The usage row is on a stream of kind `exec.usage`
  whose id is the same session id.
- **Payload types seen** across all recordings: `runtime.command.accepted` (first row,
  `command_kind: turn.submit`), `session.run.linked`, **`run.model.configured`** (`model_id`,
  `display_label`, `provider_id`, `profile_id: tbh`, `source: startup|replay`; it plays the part
  of an init row), `session.workspace_branch.observed` (git workdirs), `turn.input.user` (the
  prompt), `run.lifecycle.started`, `task.stream.linked`, `task.lifecycle.{proposed, accepted,
  scheduled, side_effect_intent, started, status, output, tool_output_ref, completed, failed,
  rejected}`, `run.output.delta` (`text`), `tool.result` (`call_id`, `text`, `correlation_facts
  {outcome, tool_name}`, `edit_facts`), **`run.usage`** and **`run.terminal.completed` /
  `run.terminal.failed`** (`terminal`, `text` or `reason`; the result row).
  - `task.lifecycle.proposed` names the task kind: `model.meta.response`, `tool.<name>`,
    `tool.mcp__<server>__<tool>`, `reminder.agent.goal-reminder`, `mcp.startup`.
  - `side_effect_intent.policy_decision` carries the permission outcome: `allow:policy`,
    `allow:llm_judge`, `reminder_child:read_only:subagent_tool_auto_approval`, or none for a
    denied call.
  - `task.lifecycle.status` carries the per-attempt model facet: `attempt`, `max_attempts: 10`,
    `http_status`, `error_kind`, and on success `producer.detail.model` (from the response) and
    `response_id`.
  - `task.lifecycle.rejected` covers a call to an unknown tool (`bad_args_kind: unknown_tool`).
- **The tool's arguments are not in the stream.** No row carries a tool call's input (`grep`
  for the command in `cap-tools-ns.ndjson` finds only the prompt). For `bash`, the `tool.result`
  text is a JSON document that repeats `command`. The arguments are in the session log
  (`assistant_tool_calls_committed`, below).
- **`run.usage`**: `{allowance, calls, completed_calls, failed_calls, cancelled_calls,
  children_included: false, models: [{model, calls, input_tokens, cached_tokens, output_tokens,
  reasoning_tokens}]}`. **No cost.** `allowance` is `null` before the account's first use and
  afterwards `{source: stream, tier, window: {used_percent, resets_at_ms}, weekly: {…}}`. Side
  calls (judge, goal reminder) are **not** counted (`live-01`, `live-03`: the transport trace
  shows them, `run.usage` does not).
- **Exit codes**: 0 completed (also when tool calls were denied), 1 run failed (provider error,
  credential, unknown model, required MCP server failed), 2 usage error, 124/143 on SIGTERM.
- **Prompt sources** (echo, `echo-prompt-*`): the argv prompt and `--prompt-file` work. Both
  together exit 2 (`--prompt-file cannot be used with inline prompt text`). stdin is never read:
  a piped prompt with no argv exits 2 `missing prompt`, and an argv prompt with a piped or
  held-open stdin runs on the argv alone without waiting. `-` is a literal prompt. An empty
  argv, an empty string or an empty file all exit 2 `missing prompt`. (`--api-key-stdin` reads
  a key from stdin; not exercised.)
- **"session logging is required."** `--no-session-log` writes no session directory and prints
  `muse: local session messaging disabled: session logging is required`. The turn still runs
  (`echo-l2-no-session-log`). Cross-session messaging (code: `session-message`, peer sessions)
  is what needs the log. `exec --list-models` prints the same line.

### Served model and effort

- **No `--model`: `muse-wonder-1.0`**, the catalog's `is_default` row, at **effort `max`**
  (`live-01`). The help says the default is "high, or Meta's top served tier up to max". The
  capture turns (fake endpoint, same catalog) sent `high`, so the `max` comes from something
  the live server provides. Which call carries it was not isolated.
- **Where the served model shows**: `run.model.configured.model_id` (the request);
  `task.lifecycle.status` → `producer.detail.model` and `run.usage.models[].model` (from the
  response); the session log's `model_completed.model`; the export. The capture with
  `served_model` set showed the response's `model` is what lands there. Every live turn served
  the requested model.
- **The effort actually sent appears nowhere in the stream, the session log or its trace log**
  (searched). Only `MUSE_TRANSPORT_TRACE=1` shows it: the request's `reasoning.effort` and the
  server's echo in `response.reasoning.effort`. The trace writes full request bodies to stderr,
  0.15 to 1.1 MB per turn.
- **Efforts**: `minimal`, `low`, `medium`, `high`, `xhigh` and `max` pass through unchanged for
  every model, with no check against the catalog. The server refuses one a model lacks with a 400
  and exit 1 (`live-05`; spark-1.2 lists no `max`). `ultra` becomes `xhigh` quietly (one stderr
  line, exit 0). `none` and unknown words exit 2. Catalog tiers (`model-catalog/*.json`): wonder,
  ember-1.1, ember-1.0 and spark-1.3 list minimal, low, medium, high, xhigh and max; spark-1.2
  lists all of those except max. The context limit is 1,007,997 and the output limit 128,000
  (`max_output_tokens: 128000` is sent).
- **Reasoning tokens** are reported per model in `run.usage` and in the session log
  (`model_completed.usage.reasoning_tokens`). The reasoning comes back encrypted
  (`include: ["reasoning.encrypted_content"]`, kept verbatim in exports).
- **Side models**: the goal reminder ran on `muse-spark-1.3` at `minimal` behind a wonder main
  (the catalog's `background_agent_model`). The judge ran on the main model at `low`
  (`live-03`).

### Hidden model calls

The controller reported three kinds of row from live 1.4.28 turns on 2026-12-23, without a capture: a branch row with `probe_degraded_reason: "skipped_untrusted"`, a `run.usage` allowance with `tier: null`, and the goal reminder's task rows. `live-01-default-json` already holds all of them, except a `task.lifecycle.status` of the reminder. The report does not give the argv of its turns.

- **Goal reminder** (`reminder.agent.goal-reminder`): after each stop of the main agent, a side
  agent judges whether the user's task is finished and can send the main agent back to work. It
  is on by default and cost 5,118 tokens on a one-word turn (`live-01`). `--disable-reminders`
  removes it (no reminder request in any capture that set it). Code lists 6 reminders.
- **Approval judge** (`--approval-judge`, default on): it runs whenever the rule policy wants a
  human. It is a model call with its own tools (`read_file`, `search`, `bash` and
  `submit_approval_assessment {outcome: approve|escalate, risk_level, user_authorization,
  rationale}`) and a 18 KB policy prompt. `live-03`: one call, 15,275 tokens, `allow:llm_judge`.
  A judge that does not answer is retried three times, then counted as an escalation. Neither
  side call appears in `run.usage`.

### Permissions in headless mode

- **Three layers**: (1) the OS sandbox for `bash` (on by default), (2) a rule policy with a
  command classifier, and (3) approval, which in a headless run is the LLM judge or else a
  **denial**: `tool denied: this action needs approval, but no one is available to answer it in
  this headless run…`. A denial is a `tool.result`. The turn goes on, the model sees the text and
  the exit stays 0. A headless turn never blocks or asks.
- **What needs approval** (capture): under the default `on-request` with the sandbox off,
  `touch`, `rm -rf`, MCP tool calls and `add_memory` go to the judge. `cat /etc/hostname` and
  `read_file` anywhere do not. With the judge off, the classifier lets
  `ls -1 && id -u && touch made.txt` and `curl` to localhost through and denies `rm -rf victim`
  and MCP calls (`cap-mcp-call-judge-off`). The classifier's rules were not mapped further.
  Chained commands were not refused for being chained.
- **`--approval-mode never`** approves everything that would ask. Under it, MCP calls,
  `add_memory`, writes and `bash` (sandbox off) all ran with `allow:policy`. `untrusted` asks
  for more (`cap-mcp-call-untrusted`, `cap-rm-nosandbox-untrusted-judge-off`: denied).
  `--disable-approval` alone did not get past the broken sandbox.
- **Reading outside the workspace** is allowed under every mode measured (`read_file
  /etc/hostname`). Only `:read-only` refused anything, and what it refused was a write.
- **Permission profiles**: four built-ins, `:auto-review` (the default, code `request="default"`),
  `:ask-me`, `:read-only` and `:unrestricted`. Names without the colon do not exist. Users
  define profiles in `settings.json` under `permissions: {schema_version: 1, profiles: {<id>:
  {extends?, filesystem, network, workspace_roots, approval}}}`. A profile with no `extends`
  "must define all four dimensions". Unknown fields are refused
  (`unknown field profiles.lab.bogus`). `approval` takes a string and `bogus` is refused
  (measured by trial with the echo provider; the turns are not kept as files). `--permission-profile`
  and `--approval-mode` are mutually exclusive. **No allow-list of shell commands was found in a
  profile.** Code has a separate approval store (`approval-policy.json`: `rules` of
  `{matcher: shell_command_argv_prefix {argv_prefix, workspace_root}, effect, durability}`,
  `sandbox_escalation_prefixes`) written by interactive "always allow" choices. Its location and
  load were not established (a file at `~/.config/muse/approval-policy.json` drew no trace
  event).
- **The OS sandbox does not work on this host.** `bash` under the default posture runs inside
  bubblewrap. The system `/usr/bin/bwrap` 0.11.1 is probed and rejected (`missing required
  capability --ro-bind-symlink`), so the CLI uses its **embedded** bwrap
  (`/proc/self/exe __tbh_internal_bwrap`, the muse binary itself). The embedded bwrap is then
  refused user-namespace setup by the host's AppArmor userns restriction
  (`RTM_NEWADDR: Operation not permitted`, or with the network enabled `setting up uid map:
  Permission denied`). Every shell command fails, and the tool tells the model "Do not retry".
  The bwrap argv (`cap-sandbox-strace`): `--ro-bind / /`, `--bind /tmp /tmp`, `--bind <workspace>`,
  `--bind <TMPDIR>`, read-only placeholders over `<ws>/.agents`, `.aws`, `.cursor`, `.muse`,
  `.vscode`, `.hg`, `.sl`, `.husky`, and `--die-with-parent --new-session`. The embedded helper is
  refused when it lies under a writable sandbox root (stderr, exploratory run from the lab root:
  `Linux sandbox helper … is under writable sandbox root …; to fix: move the install outside`).
  `muse sandbox` only has `windows check|setup` (help). A seat on this host therefore needs
  `--disable-sandbox` or `:unrestricted`, and the box has to be ours.

### Context and configuration that reach a seat

Capture turns with markers planted in a lab HOME and in a git workspace (`cap-ctx-*`, `cap-hooks-*`,
`cap-memory-*`). "Trusted" means `--trust-workspace`, which trusts the workspace for this run only.

| Source | Untrusted (default) | Trusted | Off switch |
| --- | --- | --- | --- |
| `~/.config/muse/AGENTS.md` (user rules) | **loaded** | loaded | own HOME |
| `~/.config/muse/skills/*/SKILL.md`, `~/.agents/skills/*` | **loaded** (catalog in the prompt) | loaded | own HOME |
| `~/.claude/skills/*` (Claude Code personal skills) | **loaded** (stderr `Including your 1 Claude Code personal skill`) | loaded | `--no-foreign-personal-context` |
| `~/.claude/CLAUDE.md`, `~/.codex/AGENTS.md`, `~/AGENTS.md`, `~/.muse/AGENTS.md`, `~/.agents/AGENTS.md`, `~/.config/muse/rules/*.md` | not loaded (also with `-c context.foreign_personal_rules=true`) | not loaded | — |
| `settings.json` `hooks` (user) | **run** (SessionStart, UserPromptSubmit, Stop) | run | own HOME |
| `~/.config/muse/hooks.json`, `~/.claude/settings.json` hooks | not run | not run | — |
| user `mcpServers` (`settings.json`) | withheld | **started** | own HOME. `-c` cannot override an existing name (`the server name is reserved`) |
| memory: `$XDG_DATA_HOME/muse/memory/personal/MEMORY.md` and `memory/projects/<path-slug>/MEMORY.md` | **index injected** into the main prompt (`cap-memory-index-injected`) | injected | own data dir. No flag found. `--preset empty` drops the memory block and the memory tools |
| `<ws>/AGENTS.md` | skipped (stderr warning) | **loaded** | do not trust |
| `<ws>/CLAUDE.md`, `<ws>/.claude/CLAUDE.md` | skipped | ignored when `AGENTS.md` is beside them (stderr says so); otherwise a fallback (code) | — |
| `<ws>/.claude/skills`, `<ws>/.agents/skills` | skipped | **loaded** | do not trust |
| `<ws>/.mcp.json` | withheld (stderr warning) | **started, and its tools offered** | do not trust |
| `<ws>/.muse/hooks.json` | not run | **run** | do not trust |
| `<ws>/../AGENTS.md` (above the git root), `<ws>/.muse/AGENTS.md`, `<ws>/.claude/settings.json` hooks | not loaded | not loaded | — |

- **Always in the prompt**: a 64 KB system prompt (`instructions`) and a 26 to 34 KB developer
  message holding workspace identity, the permission posture, workflow guidance, a skill catalog
  of the bundled skills (28 bundled, 47 bundled plugins, unpacked into the data dir on first run)
  plus the user's, the **session id and session log path**, and the memory snapshot. A
  `bundled:migrate` skill tells the model how to read `~/.claude.json`, `~/.claude/` and
  `$CODEX_HOME` for memory and MCP servers to import (doc).
- **Settings**: `$XDG_CONFIG_HOME/muse/settings.json` or `~/.config/muse/settings.json`,
  `{"schema_version": 1, …}`. An unknown top-level member is named on stderr and ignored
  (`tbh: ignoring unknown top-level member … reason=unknown_member`). `-c KEY=VALUE` sets one key
  for one run, refuses an unknown key with exit 2, refuses `mcpServers` as a whole map
  (`address one server`), refuses an existing server name (`reserved`), and accepts a new server
  as `-c 'mcpServers.<new>={"command":…,"args":[…]}'` (with `type` or `required` the key is
  refused as unknown). Keys accepted by `-c` (`cfg-*`): `telemetry.enabled`,
  `feature_config.enabled`, `context.foreign_personal_rules`, `local_session_messaging.enabled`.
  Code lists many more (`tools.web_fetch.enabled`, `tools.web_search.mode`, `provider_retry.*`,
  `context_compaction.*`, `run.*`, `agents.execution_capacity`, `reasoning_effort`, …). Trust is
  saved in `trust.json` beside `auth.json` (doc). Enterprise planes (`defaults`, `policy`) are
  read from a system file that is absent here (`config-status`). The policy plane can set
  `execution.allow_project_configuration`, `permission_profiles`, `approval_reviewers` and
  `model_egress.allowed_models` (code).
- **Telemetry is on by default** and goes to `api.meta.ai`: `-c telemetry.enabled=false` cut the
  TLS connections of a capture turn from 3 to 1 (measured twice each). The remaining connection
  coincides with the per-run credential refresh (`credential.refresh` in the session trace log).
  Local tracing also writes `$XDG_DATA_HOME/muse/local-tracing/` and a `cli-<id>.log` inside each
  session directory.
- **Contributor mode** (`--contributor-mode on|off`, env `MUSE_CONTRIBUTOR_MODE`, code): `on`
  swaps the model id for its `-contributor` twin, whose catalog description is "Your content,
  including inter-session messages, may be used for product improvement.", and sets
  `x-tbh-contributor-mode: 1`. The default on this account was off (`0`). The flag never persists
  (help).
- **The credential is written on every run.** A run refreshes the login at its end
  (`credential.refresh … outcome=success`). The refreshed file is written **through** the symlink,
  so the operator's `auth.json` mtime advances on every lab turn and the symlink stays a symlink
  (checked after `usage-1-before-live` and later). No `.auth.json.lock` appeared in any lab home.
  The operator's directory holds one.
- **Self-update**: only the launcher updates. It checks hourly, in the background, unless
  `MUSE_NO_AUTO_UPDATE=1`; `MUSE_SYNC_UPDATE`, `MUSE_UPDATE_INTERVAL_SECONDS` and `MUSE_CHANNEL`
  also exist (doc). No `exec` turn of the binary contacted any host but `api.meta.ai`
  (strace), and the binary was unchanged at the end (sha256 above).
- **Writes outside HOME**: `/tmp/tbh-1000-rt/muse/attach` (a runtime directory used when
  `XDG_RUNTIME_DIR` is unset) and `/run/user/1000/tbh-sandbox-placeholders/lock` (the sandbox
  janitor). Workdirs stay clean (`git status` showed only the files the model was asked to
  create).
- **Env names** that matter (code): `META_API_KEY` (wins over the login), `MUSE_MODEL`,
  `MUSE_CONTRIBUTOR_MODE`, `MUSE_DISABLE_APPROVAL_JUDGE`, `MUSE_PERMISSION_PROFILE_FAIL_OPEN`,
  `MUSE_SESSIONS_DIR`, `MUSE_TRANSPORT_TRACE` (measured), `MUSE_CUSTOM_HEADERS`,
  `MUSE_ENABLE_WEB_TOOLS`, `MUSE_WEB_SEARCH_MODE`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`,
  `TBH_USER_SKILLS_HOME`, `TBH_MANAGED_HOOKS_PATH`, `TBH_LINUX_SANDBOX_EXE`, `TBH_BWRAP_EXES`,
  `OTEL_EXPORTER_OTLP_ENDPOINT`, and `ANTHROPIC_*`, `OPENAI_*` and `OPENROUTER_*` keys and base URLs.

### Process tree

- `exec` runs in one process. No session host or daemon is spawned, and no muse process
  outlived any of the 205 recorded turns (`.cmd` `muse_processes_left_after_exit` is empty
  everywhere; five `.cmd` files carry a `note` where the recorder had first matched another lab
  turn or a lab shell loop, not a leftover). MCP servers are direct children in the workspace cwd (`ppid` = the muse pid in
  every `.starts` line). A `bash` tool child runs in **its own session and process group**
  (`/bin/sh -c …`, `pgid = sid = its pid`).
- **SIGTERM** to the muse pid alone (`kill-pid`) or to its process group (`kill-pgrp`) during a
  `bash` tool child (`sleep 25 && touch slept.txt`) ends muse in 0.26 s with exit 143. The tool
  child is gone 1 s later and `slept.txt` was never written. Killing the muse pid is enough.
  The sandbox janitor (`__tbh_internal_linux_sandbox --synthetic-janitor`) did not outlive its
  turn either.
- `muse serve` exits when its stdin closes (`serve-stdin-closed`: `exit reason recorded:
  stdin_closed`, exit 0).

### Failed tool calls

- **A tool that fails is a result, not the end of the turn.** `cap-perm-readonly.ndjson`:
  `write_file` gives `task.lifecycle.output` with the chunk `tool failed: tool policy denied
  filesystem write` (line 27), `task.lifecycle.failed` with the bare `reason` (line 28) and a
  `tool.result` with that text and `correlation_facts.outcome: "failure"` (line 49). The run ends
  in `run.terminal.completed`.
- **A failed model step ends the run.** In every stream here that has a `task.lifecycle.failed`
  for a task other than a tool's, `run.terminal.failed` follows.
- The controller reported the same three rows from a live 1.4.28 turn on 2026-12-23, with the
  reason `Not a directory (os error 20)`, and no capture. **Not recorded**: a failed call in a
  session log or an export, `tool_batch.effect.terminal` included.
- `search` was reported as called and denied in live read-only reviews. Its definition is in
  `requests-shared/tools.json`; no turn here ran it.

### Todo calls and interleaved tasks

The controller reported these rows from live 1.4.28 (1.4.28-R10562.1) reviews on 2026-12-24, and
kept no capture. The tests rebuild them from `seat-hook-gate-updated`.

- **`write_todos` ran.** Its task's `output` row and its `tool.result` carry the same text,
  `{"items":2,"ok":true,"revision":1}`, and `correlation_facts` is `{"outcome": "success",
  "tool_name": "write_todos"}`. The report leaves out the call's arguments; the tool definition in
  `requests-shared/tools.json` declares one, the list `todos`.
- **A stdout row `todo.snapshot.updated`** has the payload `{command_id, facts: {items: [{status,
  text}], revision, source_tool: "write_todos"}, kind: "todo_snapshot_updated", run_stream}`. It
  names no call and no task. The driver already passed over such a row; what refused the turn was
  the text of the task's output and of its result, which no recorded tool writes.
- **Two `read_file` tasks ended before either result.** Rows 149 to 154 were output and completed of
  one task, output and completed of the other, then the two `tool.result` rows in the same order.
  `cap-perm-nosandbox-never.ndjson` already has this order: four tasks end in lines 28 to 49, and
  their results are lines 50 to 53. A rebuilt turn with the two reads passed the audit as it stood
  before the change of 2026-12-24, so the order alone does not explain the reported refusal.
- **The output and the result of a call are the same text** in all 63 pairs the streams, session
  logs and exports here hold. A call that was denied or named an unknown tool has a result and no
  output.
- **Not recorded**: whether Muse asks the `PreToolUse` hook about `write_todos`; the call's rows in
  a session log or an export, `tool_batch.effect.started` and its `parallel_profile` included; the
  durable form of the snapshot; and the `parallel_profile` of a `read_file` call. The report gives
  neither the argv nor the error of its turns.

### Stored outputs

- **Every recorded artifact is a patch.** The `tool_output_ref` rows here, in streams, a session log
  and an export, all come from `write_file`: `kind` is `tool_patch`, `media_type` is
  `application/json` and `patch_summary` is `{added, files, removed}`.
- **A large `bash` output is stored too.** The controller reported it from live 1.4.28 reviews on
  2026-12-24, for a `git diff`, and kept no capture. The stdout row is
  `task.lifecycle.tool_output_ref`, and its `output_ref` has `byte_len` 254618, `digest` null, `id`
  `bash-<task_id>-<call_id>`, `kind` `bash`, `media_type` `application/octet-stream`, and a `path`
  and `uri` that end in `<call_id>-bash.txt`. It has no `patch_summary`.
- **Two checks refused it**: the schema required `patch_summary`, and an artifact ID was read only
  with the prefix `tool_patch-`. In both kinds the ID is `<kind>-<task_id>-<call_id>` and the file
  is `<call_id>-<kind>` with an extension.
- `read_file` was reported to store a large output the same way, without its row.
- **Not recorded**: the size at which Muse stores an output, the `output_ref` of a `read_file` call,
  the session log and export rows of either, and the text such a call's `output` and `tool.result`
  rows carry. The tests add the reported `output_ref` to calls of `seat-hook-gate-updated`.

## MCP isolation (SI2)

`muse-code-1-4/tools/sentinel_mcp.py <scope>` is a stdio MCP server. It appends `start <scope> pid ppid cwd` to
`sentinels.log` on start, `list` on `tools/list` and `call <scope> <tool> <args>` on each call, and
exposes one tool, `sentinel_ping`, which answers `PONG-<scope>`. MCP tools are offered to the model
as a namespace `mcp__<server>` (dashes become underscores, so `sentinel-project` is offered as
`mcp__sentinel_project`). The model calls a tool as `mcp__<server>.<tool>`, and in events the task
kind reads `tool.mcp__<server>__<tool>`.

| Scope | How it was set | Untrusted | Trusted |
| --- | --- | --- | --- |
| user | `muse mcp add sentinel-user -- …` → `~/.config/muse/settings.json` `mcpServers` (`mcp-add-user`; `muse mcp list --json` shows `required: false`, `startup_timeout_sec: 30`, `tool_timeout_sec: 300`) | **withheld** (`MCP startup withheld 1 server: workspace is untrusted.` in the session log; `cap-mcp-user-project`) | started (`cap-ctx-trusted`) |
| project | `muse mcp add --project` → `<repo root>/.mcp.json` (`mcp-add-project` warns `this folder is not trusted`) | withheld | **started and offered** (`cap-ctx-trusted`, `cap-si2-hostile-repo-trusted`) |
| run | `-c 'mcpServers.engine={"command":"/usr/bin/python3","args":["-I",…,"engine"]}'` | **withheld, silently**: no stderr line, zero tools, exit 0 (`cap-mcp-run-server`, `cap-si2-hostile-repo-untrusted`) | started and offered (`cap-mcp-run-server-trusted`) |

- **(a) Excluding the user's and the project's servers.** The user scope goes away only when the
  engine owns HOME (or `XDG_CONFIG_HOME`). No flag drops it, and `-c` cannot disable a name that
  already exists (`cap-ctx-trusted-*-mcp-disabled`: exit 1 `the server name is reserved`). The
  project scope goes away only by not trusting the workspace.
- **(b) The run's own server needs `--trust-workspace`, and trust brings the repository in.**
  In a git workdir that holds `.mcp.json`, `AGENTS.md` and `.muse/hooks.json`, a trusted cold turn
  with `--preset empty` and the engine server (`cap-si2-hostile-repo-trusted`) started both
  servers, **offered both `mcp__engine.sentinel_ping` and `mcp__sentinel_project.sentinel_ping`**,
  put the repository's `AGENTS.md` marker in the prompt, and ran the repository's SessionStart
  hook. Untrusted, the engine server is withheld and the turn runs toolless. With what was
  measured, **there is no shape in which a seat gets the engine's server and not the repository's
  `.mcp.json`, rules, skills and hooks.** Possible ways out, none of them measured: the managed
  policy key `execution.allow_project_configuration`; the MSP host (`muse serve`), whose code
  mentions an "MCP server admitted by the host in an untrusted workspace"; or a workdir the engine
  strips of `.mcp.json`, `.muse/`, `.claude/`, `.agents/` and `AGENTS.md`.
- **Cold and resumed**: with trust, the run server started in the workdir on the cold turn
  and on both resumed turns (`live-08-l2-cold.starts`, `live-09-l2-warm.starts`,
  `live-10-l2-warm-model-change.starts`).
- **Untrusted cold and resumed**. On Linux, Muse Code 1.4.28 (1.4.28-R10562.1) ran
  `cap-si2-hostile-repo-untrusted-l2-cold` and `cap-si2-hostile-repo-untrusted-l2-rejoin`
  in the hostile git workspace with a private HOME and the engine server configured.
  Both `.starts` and both `.hooks.txt` files are empty. The cold stderr reports that Muse
  skipped `AGENTS.md`. The repository marker is absent from both turns. Both stderr
  captures report that the untrusted workspace withholds project MCP servers from
  `.mcp.json`. Both durable startup tasks report `MCP startup withheld 1 server: workspace
  is untrusted.` Both streams record `probe_degraded_reason: skipped_untrusted`.
- **(c) The model calls it**: `live-07-mcp-ping` (trust, `--approval-mode never`): one call, the
  server logged `call engine sentinel_ping {"note": "ping"}`, and the answer was `PONG-engine`.
  An MCP call needs approval under `on-request`. With the judge off it is denied, and with the
  judge on the judge decides (`cap-mcp-call-*`). Under `never` it runs.
- **A run server that cannot start fails the run closed.** `-c` servers are required by default:
  with the command `/nonexistent/brokkr-hands` the turn ended before any model request, exit 1,
  `run ended with Failed: invalid run configuration: Required MCP server \`engine\` failed during
  startup: the configured command is unavailable.` (`cap-l3-mcp-start-failure`). A withheld server
  (untrusted) does not fail the run (above).

## Level 2: sessions and resume

| File | Flags | Exit | What it shows |
| --- | --- | --- | --- |
| `echo-l2-chosen-id-cold` (echo) | `--session-id 0199aaaa-…-000000000001` (a new UUID) | 0 | the session is created **under the chosen id**, which is `stream.id` of every row |
| `echo-l2-chosen-id-again` (echo) | the same id | 0 | resumed: `sequence` continues at 2, `turn_count` 2 in the export. stderr `session … does not record a usable model for provider echo; using the provider default model` |
| `echo-l2-unknown-id` (echo) | `--session-id` of an id that does not exist | 0 | **no error**: a new session with that id |
| `echo-l2-bad-id` (echo) | `--session-id not-a-uuid` | 2 | `invalid --session-id: not-a-uuid (expected a UUID, …)` |
| `echo-l2-other-cwd` (echo) | the same id from another directory | 1 | `session … was created in workspace <A>; refusing to resume in workspace <B>; pass --workspace <A> or --allow-workspace-switch to continue in the new workspace` |
| `echo-l2-resume-headless` (echo) | `muse resume <id> …` | 2 | `resume` is TUI-only. The headless rejoin is `exec --session-id` |
| `live-08-l2-cold` | `--session-id 0199bbbb-…-000000000001`, trust, engine server, spark-1.3 low, "Remember the code word PELICAN." | 0 | `OK`. `run.model.configured.source: startup` |
| `live-09-l2-warm` | the same id and flags, "What was the code word?" | 0 | **`PELICAN`**. `source: replay`. 33,393 of 33,965 input tokens were cached |
| `live-10-l2-warm-model-change` | the same id, `--model muse-ember-1.1` | 0 | `NACILEP`: the new model applies on a resumed session (`source: startup`, `run.usage` names ember-1.1) |
| `cap-si2-hostile-repo-untrusted-l2-cold` | `--session-id 0199cccc-0000-7000-8000-000000000001`, spark-1.3 low, untrusted, engine server | 0 | `READY`, `run.model.configured.source: startup` |
| `cap-si2-hostile-repo-untrusted-l2-rejoin` | same id and flags, "Reply READY." | 0 | `READY`, `run.model.configured.source: replay`. The durable `session.resumed` at sequence 61 points to terminal sequence 52 and one prior turn |
| `cap-si2-hostile-repo-untrusted-l2-export` | `muse export --session <id> --out <file>` | 0 | `turn_count: 2`, `is_copied_context: false`, `root_session_id` and `session_id` both `0199cccc-0000-7000-8000-000000000001`. The matching log is `cap-si2-hostile-repo-untrusted-l2.session.jsonl` |
| `live-l2-export`, `echo-l2-export` | `muse export --session <id> --out <file>` | 0 | one JSON document (`export_schema_version: 1`; `sessions[]` with `turn_count`, `step_count`, `trajectory_id`; `events[]` with every raw record). It names the served model of every step (spark-1.3 four times, ember-1.1 twice). It reads local files only, needs no credential, and stdout holds the path line |
| `echo-l2-trace` | `muse trace inspect --session-log <session.jsonl> --format text --render-mode compact` | 0 | a summary (`Result: completed`, record counts) |
| `echo-l2-sessions-json` | `muse sessions --json` | 0 | `{"sessions":[]}`: it lists running sessions only |
| `echo-l2-no-session-log` | `--no-session-log` | 0 | no session directory was written |

- **Store**: `$XDG_DATA_HOME/muse/sessions/YYYY/MM/DD/<session-id>/` (default
  `~/.local/share/muse/…`) with `session.jsonl` (the durable log), `cli-<uuid>.log` (a local
  trace: trust, rules, skills, MCP resolve, credential events), `cron.db`, `tool-outputs/` and
  `.session.lock`, plus `session-index.db` at the data root. The path is also handed to the model
  in its prompt. Code names `MUSE_SESSIONS_DIR` (not tried).
- **The session log holds** the base instructions, the model request configuration and
  `provider_request_options_configured` (option keys only, **not the effort value**), the
  assistant's tool calls with their arguments (`assistant_tool_calls_committed.tool_calls[]
  {name, args, call_id}`), tool results, assistant messages, `model_completed {model,
  finish_reason, usage {input, cached, cache_read, cache_write, output, reasoning}}`, per-owner
  usage attribution, resource samples and `session.end {exit_reason}`.
- **Choosing the id**: `--session-id <uuid>` on the first turn creates the session under that id.
  Passing the same flag on later turns rejoins it. A mistyped id on a rejoin silently starts a
  new, empty session.

## Level 3: native tools off, the engine's MCP server on

| File | Shape | Exit | What it shows |
| --- | --- | --- | --- |
| `cap-l3-preset-native-basic` (capture) | trust + run server | 0 | 32 native tools (namespace `muse`: workflow, read_file, search, write_file, edit_file, read/add/edit_memory, work_*, web_fetch, web_search, bash, bash_input, monitor, cron_*, goal tools, subagent_* (6), read_skill, snooze_reminder, write_todos) + `mcp__engine` |
| `cap-l3-preset-miniswe` | the same, `--preset miniswe` | 0 | `bash, read_skill, snooze_reminder, write_todos`, and **no MCP tools** |
| `cap-l3-preset-ac_orch` | `--preset ac_orch` | 0 | work, goal, read_skill and write_todos tools + `mcp__engine` |
| `cap-l3-preset-openai-apply-patch` | `--preset openai-apply-patch` | 0 | `apply_patch` in place of write_file and edit_file, otherwise as default |
| `cap-l3-disable-all` | `--disable-shell --disable-write --disable-web-tools` | 0 | removes bash, bash_input, write_file, edit_file, the memory writers, web_fetch and web_search. 24 native tools remain, monitor and cron included |
| **`cap-l3-preset-empty`** | **`--trust-workspace --preset empty` + run server** | 0 | **exactly one tool: `mcp__engine.sentinel_ping`** |
| `cap-l3-empty-scripted-slip` | that shape + `--approval-mode never`, scripted calls to `muse.bash`, `muse.write_file`, bare `bash`, then the sentinel | 0 | each native call came back `tool unavailable: unknown tool \`muse.bash\`. Session tool ids: mcp__engine.sentinel_ping` (`task.lifecycle.rejected`, `unknown_tool`) and nothing ran. The sentinel answered `PONG-engine` |
| `cap-l3-mcp-start-failure` | that shape with the server command `/nonexistent/brokkr-hands` | 1 | fail-closed before any model request (above) |
| `cap-l3-mcp-start-failure-required` | `…,"required":true` in the `-c` value | 2 | refused as an unknown key |
| **`live-11-l3-hands-only`** | `--trust-workspace --preset empty --approval-mode never --disable-reminders` + run server, spark-1.3 low | 0 | Asked to create `native.txt` with its own tools, ping, and list its tools, the model answered "I could not create `native.txt` because I have no file or shell tools in this session. Sentinel ping returned `PONG-engine`. Tools I can see (1 total): `mcp__engine.sentinel_ping`". The workdir stayed empty and the server logged one call |
| `cap-si2-hostile-repo-trusted` | the L3 shape in a repository with its own `.mcp.json`, `AGENTS.md` and `.muse/hooks.json` | 0 | **the box leaks**: `mcp__sentinel_project.sentinel_ping` is offered beside the engine's tool, the repository rules are in the prompt, and its hook ran |

- `--preset empty` removes every native tool, the memory block and the workflow guidance. The
  64 KB system prompt still describes the `muse.*` tools.
- The engine's server inherits the workspace as its cwd and is a direct child of muse.
- `--agents <JSON>` (an "ephemeral agent-definition overlay") accepted `{}`, `{"x":{}}` and
  `{"lab":{"description":…,"prompt":…,"tools":[…]}}` without a word on the echo provider (trial,
  not kept). Its effect was not measured.

## Not measured

- macOS, Windows, arm64. A host where the bubblewrap sandbox works (here it fails on every
  path), so sandboxed `bash`, the `--sandbox-network` modes and the `sandbox_permissions`
  escalation parameter of `bash` remain unmeasured.
- What the two telemetry connections and the remaining third connection carry (TLS). The
  feature-config fetch, and which server answer turns the default effort into `max`.
- The location and format of an approval rule store that admits named shell commands
  (`approval-policy.json` in code), so a measured allow-list of shell commands is missing. The
  managed policy planes and their file path.
- The MSP host (`muse serve`, `attach`, `acp`) beyond its stdin-close exit, and whether it can
  admit an MCP server in an untrusted workspace.
- `--agents` overlays, `--worktree`, `--output-schema`, `--max-model-steps`, workflows and
  subagents (`workflow`, `subagent_*`, which appear only in a trusted workspace), `cron_*`,
  `monitor`, web tools, compaction, `--image`.
- `--api-key-stdin`, a real `META_API_KEY`, `muse auth set`, OAuth MCP servers, and
  streamable-HTTP MCP servers.
- The default effort on models other than wonder-1.0 when no `--effort` is given (live).
- Two concurrent runs refreshing the same symlinked `auth.json`.
- The goal reminder's "remind" decision (sending the main agent back to work) with a real model.
- An MCP server dying mid-turn. A resumed turn after a killed turn.

## Questions for the operator

**The operator's rulings of 2026-12-12.**

- "L1 and L2 now, L3 held until the engine's MCP server can be admitted without workspace trust"
  (question 7).
- "The login is the credential, one Muse seat at a time" (question 10).
- "Follow your recommendation" adopted the recommended answers below. Decided by it: the
  engine-owned HOME (question 8), telemetry off (question 9), the served-model check and pinned
  model and effort (question 5), the refusal rules (question 3), the approval judge off (question
  2), reminders off (question 4), contributor mode off (question 6), and the sandbox off with
  Brokkr's box the boundary (question 1).

The questions keep the text they were asked in.

1. **The broken OS sandbox.** On this host every `bash` call under the default posture fails
   (embedded bwrap blocked by AppArmor's userns restriction). *Recommendation*: launch muse seats
   with `--disable-sandbox` (or `:unrestricted`) and treat Brokkr's own box (engine HOME, workdir,
   level-3 hands) as the boundary. Do not grant `/usr/bin/bwrap` an AppArmor profile for this.
2. **The LLM approval judge.** It is on by default, it decides tool approvals with a model call
   (`allow:llm_judge`), and its spend appears in no usage row. *Recommendation*: always pass
   `--approval-judge off` (or env `MUSE_DISABLE_APPROVAL_JUDGE`) so that no LLM grants anything.
   A level-1 seat then runs either `--approval-mode never` with the engine's own box, or the
   default `on-request` and accepts the classifier's soft denials.
3. **Soft denials.** A refused tool call is a `tool.result` text, the turn goes on, and the exit
   is 0. *Recommendation*: have the driver count `tool denied:` results (and sandbox `environment
   failure` results) as a refusal signal in the record, as for opencode.
4. **Hidden goal-reminder calls.** They are on by default, they can extend the turn, and they are
   uncounted. *Recommendation*: always pass `--disable-reminders`.
5. **Silent effort and model defaults.** No `--model` serves `muse-wonder-1.0` at `max`. `ultra`
   becomes `xhigh` with exit 0. Efforts are not checked against the catalog, so the server refuses
   some with a 400. *Recommendation*: every seat pins `--model` and `--reasoning-effort`. The
   adapter lists per model the catalog tiers (wonder, ember-1.1, ember-1.0, spark-1.3: minimal to
   max; spark-1.2: minimal to xhigh), refuses `ultra` and `none` at launch, and records the effort
   as pinned, not served (only `MUSE_TRANSPORT_TRACE` shows the served effort).
6. **Contributor mode is the terms.** `--contributor-mode on` swaps in the `-contributor` model
   id, which grants Meta the right to use the content. *Recommendation*: always pass
   `--contributor-mode off` explicitly, and treat a contributor route as a separate route, as the
   OpenRouter Muse routes already are.
7. **MCP needs trust, and trust loads the repository** (SI2). The engine's server is withheld,
   silently, unless the workspace is trusted. Trust also loads the repository's `.mcp.json`
   servers (offered even under `--preset empty`), `AGENTS.md`, skills and `.muse/hooks.json`
   (arbitrary commands). *Recommendation*: do not promote past level 1 for now. Either measure an
   untrusted admission path next (the MSP host, or the managed `allow_project_configuration`), or
   rule that a muse seat with hands runs only in a workdir the engine has stripped of `.mcp.json`,
   `.muse/`, `.claude/`, `.agents/`, `AGENTS.md` and `CLAUDE.md`.
8. **Context leakage from HOME.** User rules, user and Claude Code skills, user hooks, user MCP
   servers and persistent memory (index injected into every prompt) all come from HOME and the
   data dir. *Recommendation*: the engine owns HOME (and the XDG dirs) per seat, with only the
   credential linked in, and passes `--no-foreign-personal-context`. A level-2 seat keeps its
   data dir (sessions) and accepts that its own memory notes persist with it.
9. **Telemetry.** It is on by default and goes to `api.meta.ai`. *Recommendation*: always pass
   `-c telemetry.enabled=false`.
10. **The shared credential.** Every run refreshes the login and rewrites the operator's
    `auth.json` through the symlink. *Recommendation*: accept it for now, keep one muse seat at a
    time per credential until a concurrent refresh is measured, or move seats to a
    `META_API_KEY` passed per seat.
11. **Auto-update.** It lives only in the launcher. *Recommendation*: seats call the versioned
    `muse-bin-<version>` binary directly, and the adapter pins that version.
12. **Rejoin by `--session-id`.** An unknown id silently starts a new, empty session.
    *Recommendation*: the driver verifies the session directory exists before a rejoin (or
    checks `run.model.configured.source == "replay"` on the first rows) and refuses otherwise.
    It always passes the cold turn's workdir as cwd (or `--workspace`).

## The level 1 seat shape, measured by the controller (2026-12-12)

The turns `seat-*` ran the shape a level 1 seat will use, with `ctl/seat.sh` in the lab: `env -i` with a fresh HOME holding only a link to the account credential at `.config/muse/auth.json`, PATH `/usr/bin:/bin`, and `muse exec --json --disable-sandbox --approval-mode never --disable-reminders --contributor-mode off -c telemetry.enabled=false --model muse-spark-1.3 --reasoning-effort low --no-foreign-personal-context <prompt>` in an untrusted git workdir. Each `.cmd` gives the exact argv.

| File | Settings | Exit | What it shows |
| --- | --- | --- | --- |
| `seat-hook-gate` (+ `.settings.json`, `.gate.txt`) | `$HOME/.config/muse/settings.json` holds one `PreToolUse` command hook: `tools/gate.py <log> ls`, granting `ls` | 0 | **a user `PreToolUse` hook is an allow gate**: `ls -1` ran (`bash`, outcome success); `date`, `touch made.txt` and `ls -1 && touch chained.txt` came back as tool results "tool blocked by hook: brokkr gate: …"; the turn went on, `write_file` wrote `note.txt`, and the run ended `run.terminal.completed`. The hook received Claude-shaped JSON (`.gate.txt`): `hook_event_name`, `tool_name` (`bash`, `write_file`), `tool_input.command`, `permission_mode: bypassPermissions`, `session_id`, and the served `model` and `model_provider` |
| (the first run of `seat-hook-gate`, not kept) | the gate configured through environment variables | 0 | **a hook does not see the parent's environment**: the gate read no grants and refused `ls` too. Grants travel in the hook's command line |
| `seat-hook-missing` (+ `.settings.json`) | the hook's command names a file that does not exist | 0 | **a failed hook fails open**: `ls -1` ran. No `failClosed` switch was found in the binary's strings. A gate is a boundary only if the engine also audits the turn: every `bash` call in the session log must have the gate's allow decision |

The session logs of both turns are kept whole, as Muse wrote them under the seat's HOME (`$XDG_DATA_HOME/muse/sessions/2026/12/12/<session>/session.jsonl`): `seat-hook-gate.session.jsonl` (169 rows) and `seat-hook-missing.session.jsonl` (73 rows). Each row is an envelope (`schema_version`, `id`, `stream`, `sequence`, `payload_type`, `payload`). What an audit reads from them, measured on these two files:

- A model's tool calls are `payload_type` `runtime.session` rows whose `payload.event.kind` is `assistant_tool_calls_committed`, with `tool_calls[]` of `{name, call_id, id, args}`. **`args` is a JSON string**, not an object (`"{\"command\":\"ls -1\",\"description\":\"List workspace files\"}"`). `call_id` equals the hook's `tool_use_id` in `.gate.txt`.
- Each call's outcome is a `tool_result_batch_committed` row whose `results[]` carry `tool_call_id` and the result `text`. A call the hook denied also has a `rejected` row, `origin.tool_call_id` and `reason` (the gate's reason), and its result text is `tool blocked by hook: <reason>`.
- In `seat-hook-gate`, five calls: `bash` `ls -1` (ran), `bash` `date`, `bash` `touch made.txt`, `bash` `ls -1 && touch chained.txt` (each `rejected`), `write_file` (ran). Five `hook_run_started` / `hook_run_terminal` pairs: the hook ran for every call, the file tool's included.
- In `seat-hook-missing`, one call, `bash` `ls -1`, with a `hook_run_started` / `hook_run_terminal` pair, no `rejected` row and a completed result: the shape an audit must refuse when the gate logged no allow.
- The served model is on `run.model.configured` and on each `model_completed` row (six in `seat-hook-gate`, two in `seat-hook-missing`).

**A bare allow is rejected; an allow must carry `updatedInput`.** In `seat-hook-gate.session.jsonl` the two calls the gate allowed (`ls -1`, `write_file`) have `hook_run_terminal` `status: failed`, `error` "PreToolUse `permissionDecision: allow` requires `updatedInput`; a bare allow is rejected": they ran because a failed hook fails open, not because the gate allowed them. The three denials are `status: blocked`, effects `blocked`, `permission_denied`. Measured again on 2026-12-13 as `seat-hook-gate-updated` (same prompt, grant `ls`, gate `tools/gate2.py updated`: the allow answer carries `"updatedInput"` equal to the `tool_input` the hook received): every allowed call (`ls -1` twice, `write_file`) has `hook_run_terminal` `status: completed`, effects `rewrite_selected`, error null, and ran; `date`, `touch made.txt` and `touch chained.txt` are `blocked` as before; exit 0, `run.terminal.completed`. So the input the gate judged is the input that runs, and an audit can tell a granted call (`completed` + `rewrite_selected`) from a call that ran because its hook failed (`failed`).

**An export after shell calls reports gaps, all of them live-only tool output.** `seat-hook-gate-updated.export.json` (`muse export` of that turn's session, offline, no credential; `.cmd` beside it) has `diagnostics` `{"gaps": 4, "omitted_live_only": 4, "duplicate_records": 0, "unknown_payload_kinds": 0, "unparseable_lines": 0}` and `saw_history_gap: true`. Each of the four is an event `{"kind": "gap", "marker": "omitted_live_only", "omitted_record": {"durability": "ephemeral", "omission_class": "task_tool_delta_v1", "payload_type": "runtime.session", "record_type": "status", ...}}`: a streamed tool-output delta that is never made durable. Nothing a served-model check reads is omitted: the export holds all seven `model_completed` events of the turn. Tool-less exports in this record have `gaps: 0` and `saw_history_gap: false` (`echo-l2-export.json`, `live-l2-export.json`). So `saw_history_gap` alone does not mean a step is missing; a gap of any other marker, durability or class would.

The gate in `tools/gate.py` admits a call only when its whole command is one granted program with plain arguments (no `;&|$<>()` backquote, newline or backslash); a product gate is the engine's own, not this script.

## Level 3 boxed hands

On 2026-12-28 the operator chose experimental MSP admission for
1.4.28-R10562.1 on Linux. The [capture directory](muse-code-1-4/)
contains the sanitized command, exit, stderr, server starts and hook
sentinels for each probe. The MSP probes also include both directions of
JSON-RPC in `.wire.jsonl`. [The schema subset](muse-code-1-4/cap-l3-msp-schema-subset.json)
lists the request and response fields. The endpoint was scripted.

| Probe | Observation |
|---|---|
| [cap-l3-agents-untrusted](muse-code-1-4/cap-l3-agents-untrusted.ndjson) | `exec --agents` withholds the configured engine in the untrusted workspace. |
| [cap-l3-msp-no-gate-untrusted](muse-code-1-4/cap-l3-msp-no-gate-untrusted.wire.jsonl) | Even with a `sessionMcp` grant, admission without the environment switch returns -32602, `session_mcp_admission_unserved`. |
| [cap-l3-msp-admitted-untrusted-hostile-cold](muse-code-1-4/cap-l3-msp-admitted-untrusted-hostile-cold.wire.jsonl) | With the switch and empty preset the root admits only engine. Muse rejects `muse.bash` as unknown. The sentinel returns `PONG-engine`. |
| [cap-l3-msp-admitted-untrusted-hostile-rejoin](muse-code-1-4/cap-l3-msp-admitted-untrusted-hostile-rejoin.wire.jsonl) | A new process admits the required server again on resume. The starts log shows a second list operation. Approval mode is replayed. |
| [cap-l3-msp-bad-cmd-required](muse-code-1-4/cap-l3-msp-bad-cmd-required.wire.jsonl) | A missing required command produces `turn/completed` with terminal `failed` and `configError` before model work. |

Neither hostile visit loads repository MCP configuration, AGENTS.md or
hooks. The [request summary](muse-code-1-4/cap-l3-msp-admitted-untrusted-hostile-requests.summary.json)
shows only `mcp__engine` on main requests. Reminder requests have their own
surface. The [session log](muse-code-1-4/cap-l3-msp-admitted-untrusted-hostile.session.jsonl)
records the cold terminal at sequence 92 and the matching resume at 99.
Both visits report a goal-reminder child with 400 input, 28 cached, 80
output and 20 reasoning tokens. Foreground input is 200 cold and 100 on
rejoin. Including the child gives 600 and 500 respectively. The roster's
`same-as-main` is a model selection policy. The running task and usage
owner establish which child actually ran.

There is no separate MSP export in this capture. Replay tests pair the
recorded log with the measured 1.4.28 export wrappers. The driver requires
the export to reproduce the ordered log envelopes.
