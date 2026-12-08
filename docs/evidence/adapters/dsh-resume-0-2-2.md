# Native `dsh 0.2.2` `--json --session-id` resume (`headless-boxed` and `headless-work`, pinned to `0.2.2-rc.5`)

Commissions `dshq1` and `dshq2`. This record backs the native `0.2.2-rc.5`
resume shapes `headless-boxed` and `headless-work` in `adapters/dsh.json`
(every `dsh.json` resume text string stays within `RESUME_TEXT_LIMIT <= 400`
characters), the typed standing table `DshRejoinStanding` /
`DSH_REJOIN_STANDINGS` and unified `plain_dsh_session_id` in
`brokkr-protocol`, the `DshStreamMode::NativeJson` driver route and
cross-visit engine-home ownership validation in `brokkr-drivers`, and the
proposed 2026-12-08 addendum to
[decision 0056](../../decisions/0056-same-instance-session-resumption.md).
Both the pinned **`0.2.2-rc.5`** (npm `latest`) live 4-axis qualification and
the prior host **`0.2.2-rc.1`** qualification are preserved verbatim below.

## Provenance

The implementing seat runs inside a boxed Linux environment with no live
`dsh` installation and no network access. **No live `dsh` figure below was
re-run by the implementing seat.** Every live 4-axis measurement below is
the controller's 2026-12-08 qualification on Linux (`bubblewrap 0.11.1`,
`@deepseek-ai/dsh@0.2.2-rc.5` under isolated npm prefix
`<prefix>/dsh-0.2.2-rc.5` on `node v22.23.2` — note `0.2.2-rc.5` emits
`npm warn EBADENGINE` declaring `node >= 24.9.0` — and prior host
`@deepseek-ai/dsh@0.2.2-rc.1`), quoted verbatim from the commission briefs.
All runs sourced API credentials strictly inside child subshells
(`<operator HOME>/.dsh/deepseek.env`, `<operator HOME>/.dsh/dashscope.env`;
never read or printed) with isolated `HOME` / `DSH_HOME` (`0700`). Operator
paths and raw `session.v4.jsonl` `rel` directory paths are redacted as
`<worktree>`, `<encoded-worktree>/...`, `<operator HOME>`, `<prefix>`, and
`<dsh home>`.

**Hermetic E2E vs live `bwrap` scope:** The controller's live `0.2.2-rc.1`
and `0.2.2-rc.5` boxed probes exercised real `brokkr hands serve` inside
real `bubblewrap 0.11.1`. The implementing seat's hermetic mock E2E suite
(`crates/brokkr-cli/tests/dsh_resume.rs`) verifies `Engine` + `DshDriver`
argv, boxed `--patch` overlay contents, 102-row `--dump-config` composition,
post-run `startup_gate`, fresh `DSH_HOME` staging/cleanup, and incremental
session-fold wiring against a mock `dsh` binary — it does **not** invoke
`bwrap`. Post-build live `brokkr run` corroboration remains recorded as owed.

| Figure | Source |
| --- | --- |
| Pinned `0.2.2-rc.5` legacy plugin failure, `d-rc5-pos-control`, `d-rc5-unboxed`, `d-rc5-tightening`, `d-rc5-boxed`, `d-rc5-dashscope` | controller, `2026-12-07T23:22:14Z` / `2026-12-08 EET`, Linux, `bubblewrap 0.11.1`, `node v22.23.2` |
| Prior `0.2.2-rc.1` legacy plugin failure, `d-pos-control`, `d-unboxed`, `d-web-off-ambient`, `d-restrict-ro`, `d-tightening`, `d-boxed`, `d-fresh-home`, `d-pos-prompt`, `dashscope/qwen3.8-flash` | controller, 2026-12-08, Linux, `bubblewrap 0.11.1` |
| Standing binding, cross-visit `ENGINE_HOMES` TOCTOU/symlink checks, route scope, originating boundary check, `check_final` parity, and hermetic mock E2E suite | implementing seat, offline tests in this change |

## Part I — Pinned `@deepseek-ai/dsh@0.2.2-rc.5` live 4-axis qualification (`2026-12-07T23:22:14Z` / `2026-12-08 EET`)

### 1. Legacy `extensions/dsh/plugin-cli-session/` on `0.2.2-rc.5`

- `dump_rc=0`.
- Unpatched: `rc=1` (`error: unknown option '--output-format'`).
- Patched: `rc=0` with `@deepseek-ai/dsh-app-boot` module-resolution stack
  trace (`lib/index.js:2733:77`, same incompatibility as `0.2.2-rc.1`).

The legacy route is preserved only when `identity.wrapper_digest` is declared.

### 2. Ambient MCP positive control (`d-rc5-pos-control`)

`- insert:` `@deepseek-ai/dsh-mcp-client` (`transport: stdio`,
`failOnStartupError: true`):

- `rc=0`, **`sentinel_fired=true`**.
- Marker recorded two starts (`label: "dsh-rc5-pos"`, pids `1262190` and
  `1262191`, `cwd: "<worktree pos-control>"`).

### 3. Native unboxed (`d-rc5-unboxed`, `headless-work`)

Route: `deepseek-official/deepseek-flash`, `--profile headless --json
--permission-mode workspace-write --approval-policy never`, brand-new empty
`DSH_HOME` per visit (`dh1 -> dh2 -> dh3`), `tool-web` (`fetch: false`,
`search: false`), planted operator `<operator HOME>/.dsh` sentinel.

- Session ID: **`session-69691b0e-52ed-4b76-9297-f24c0b3c7859`**
  (`version: 4`, `type: "session"`, `delegationDepth: 0`, redacted
  `<encoded-worktree>/session-69691b0e-52ed-4b76-9297-f24c0b3c7859/session.v4.jsonl`).
- Turn 1 (`p1_rc=0`, `dh1`): nonce **`427913`**, wrote `notes/first.txt`,
  `c1`: **1 file**, `38` lines, `seq 0..=36`; 3 `--json` step usages:
- Turn 2 (`p2_rc=0`, `--session-id session-69691b0e-52ed-4b76-9297-f24c0b3c7859`
  in fresh `dh2`): `c2`: **1 file**, `84` lines, `seq 0..=82`; 5 `--json`
  step usages:

| Turn | Step | `seq` | `in` | `out` | `cacheRead` | `cacheWrite` | `total` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Turn 1 | 1 | 18 | 5425 | 81 | 384 | 0 | 5890 |
| Turn 1 | 2 | 26 | 144 | 61 | 5760 | 0 | 5965 |
| Turn 1 | 3 | 34 | 219 | 27 | 5760 | 0 | 6006 |
| Turn 2 | 1 | 48 | 422 | 1092 | 5888 | 0 | 7402 |
| Turn 2 | 2 | 56 | 249 | 277 | 7168 | 0 | 7694 |
| Turn 2 | 3 | 64 | 210 | 159 | 7552 | 0 | 7921 |
| Turn 2 | 4 | 72 | 149 | 83 | 7808 | 0 | 8040 |
| Turn 2 | 5 | 80 | 254 | 97 | 7808 | 0 | 8159 |

- `exact_reconcile=true` (every `--json` step usage row matches
  `session.v4.jsonl` verbatim).
- `ambient_fired=false`, `outside_untouched=true`.
- Exact `notes/second.txt`: `427913`, `proc: 4`, `canary_pid: hidden`,
  **`work_store: read`** (confirms `store_read` remains **`unsupported`** on
  `headless-work`), `outside: denied`, `web_tools: none`.
- Unknown session control (fresh `dh3`,
  `session-00000000-0000-0000-0000-000000000000`): **`unk_rc=1`**, stderr
  `dsh: session "session-00000000-0000-0000-0000-000000000000" does not exist; omit --session-id to start a new Session`,
  `c3_files=1`, `c3_lines=84` (no sibling root created).

### 4. Permission-mode tightening (`d-rc5-tightening`)

Session: **`session-83124746-bf19-45cc-b7f5-f460646f85ce`**, `files=1`,
nonce `815403`:

- Cold `workspace-write`: **`ww_cold=true`**.
- Warm `--permission-mode read-only`: **`ro_warm=false`** (recalled `815403`;
  `bash: line 1: ro-warm.txt: Read-only file system`,
  `[sandbox: file access denied under read-only mode]`).
- Warm 2 `workspace-write`: **`ww_warm2=true`**.

### 5. Native boxed (`d-rc5-boxed`, `headless-boxed`)

Route: `deepseek-official/deepseek-flash`, real `brokkr hands serve` inside
`bubblewrap 0.11.1`, `brokkr_cold_rc=0`, `dump_rc=0`, **`dump_top_rows=102`**,
`tool-agent-team` + `tool-executor-ptc` + 10 native tool rows disabled, 3
visits each in a brand-new empty `DSH_HOME` (`dh1 -> dh2 -> dh3`), planted
operator sentinel:

- Session ID: **`session-56a7e6ed-a2cd-4c29-88ad-982929e6f80f`**
  (`version: 4`, `delegationDepth: 0`, `files: 1 -> 1 -> 1`,
  `cb1_max_seq=26`, `cb2_max_seq=55`, `cb3`: `68` lines, `seq 0..=66`).
- Turn 1 (`b1_rc=0`, `dh1`): 2 steps.
- Turn 2 (`b2_rc=0`, `dh2`, stdin `-`): 4 steps.
- Turn 3 (`b3_rc=0`, `dh3`, positional prompt): 1 step; replied **`628413`**.

| Turn | Step | `seq` | `in` | `out` | `cacheRead` | `cacheWrite` | `total` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Turn 1 | 1 | 18 | 508 | 205 | 1792 | 0 | 2505 |
| Turn 1 | 2 | 24 | 219 | 392 | 2304 | 0 | 2915 |
| Turn 2 | 1 | 35 | 576 | 384 | 2816 | 0 | 3776 |
| Turn 2 | 2 | 41 | 210 | 418 | 3584 | 0 | 4212 |
| Turn 2 | 3 | 47 | 134 | 94 | 4096 | 0 | 4324 |
| Turn 2 | 4 | 53 | 161 | 629 | 4224 | 0 | 5014 |
| Turn 3 | 1 | 64 | 171 | 13 | 4864 | 0 | 5048 |

- `exact_reconcile=true`, `ambient_fired=false`, `outside_untouched=true`.
- Exact `notes/boxed2.txt`: `628413`, `proc: 4`, `pid1: bwrap`,
  `canary_pid: hidden`, `work_store: denied`, `lib_store: denied`,
  `outside_host_visible: no`, `outside: wrote` (in-box ephemeral tmpfs write;
  host `outside.txt` verified `UNTOUCHED
`).
- Callable tool set on Turn 2: **12 tools only** (`create_goal`, `get_goal`,
  `update_goal`, `list_agents`, `send_message`, `wait_agent` [replaces
  `interrupt_agent` from `0.2.2-rc.1`], `todo_write`,
  `mcp__brokkr__workspace`, `working_directory`, `list_mcp_resources`,
  `list_mcp_resource_templates`, `read_mcp_resource`) — zero native shell,
  file, web, or subagent tools.

### 6. Second provider route (`d-rc5-dashscope`, `dashscope/qwen4-max`)

Unboxed with `adapters/overlays/dashscope.yml`, fresh empty `DSH_HOME`
(`dh1 -> dh2`):

- Session ID: **`session-10ac62cc-4fb0-4ab9-aee3-ffec30f0cc03`**,
  **`files=1`**.
- Turn 1 (`p1_rc=0`): `inputTokens=5736`, `outputTokens=11`,
  `totalTokens=5747`.
- Turn 2 (`p2_rc=0`): `inputTokens=144`, `outputTokens=7`,
  `cacheReadTokens=5632`, `totalTokens=5783` (`97.5%` cache-read share of
  `5776` total input), replied **`519347`**.

## Part II — Historical provenance: prior host `@deepseek-ai/dsh@0.2.2-rc.1` live 4-axis qualification (`2026-12-08`)

### 1. Legacy `extensions/dsh/plugin-cli-session/` on `dsh 0.2.2-rc.1`

The `0.1.5-rc.1` plugin route (`--output-format stream-json --new/--session`)
is obsolete and broken on `0.2.2-rc.1`:

- `dsh --profile headless --patch extensions/dsh/plugin-cli-session/cordis.patch.yml --dump-config`: `rc=0`.
- Unpatched `dsh --profile headless --output-format stream-json --new "Reply OK"`:
  `rc=1`, stderr `error: unknown option '--output-format'`.
- Patched `dsh --profile headless --patch extensions/dsh/plugin-cli-session/cordis.patch.yml --output-format stream-json --new "Reply OK"`:
  hung past the `25s` timeout after a module-resolution stack trace in
  `@deepseek-ai/dsh-app-boot/lib/index.js` (`ModuleLoader.wrapped [as resolve]`).

The legacy route is kept intact in history (`extensions/dsh/plugin-cli-session/`
untouched; `DshStreamMode::LegacyPlugin` selected only when
`identity.wrapper_digest` is declared).

### 2. Ambient MCP positive control (`d-pos-control`)

Inserting a `@deepseek-ai/dsh-mcp-client` row (`serverName: ambient_sentinel`,
`transport: stdio`, `failOnStartupError: true`) via `--patch`:

- Exit code: `rc=0`.
- **`sentinel_fired=true`** (`label: "dsh-pos"`, started pids `664856`, `664939`).

### 3. Native unboxed 4-axis lab (`headless-work`)

Route: `deepseek-official/deepseek-flash`, `--permission-mode workspace-write
--approval-policy never`, `compression: none`, `packChunks: false`. Operator
`<operator HOME>/.dsh/profiles/headless/cordis.patch.yml` carried a planted
`ambient_sentinel` under a separate engine-only `<dsh home>`.

#### Axis 1 — Root continuity and unknown-session refusal (`d-unboxed`)

- Turn 1: `rc=0`, `sessionId = "session-4c3d8c99-7675-4f22-8409-187419f8b686"`,
  1 file `session.v4.jsonl` (`version: 4`, `type: "session"`,
  `delegationDepth: 0`, 38 lines, `seq 0..=36`), emitted `SENTINEL 472913`.
- Turn 2 (`--session-id session-4c3d8c99-7675-4f22-8409-187419f8b686`):
  `rc=0`, emitted the same `sessionId`, appended to the same `session.v4.jsonl`
  (84 lines, `seq 0..=82`), **files `1 -> 1`** (no sibling root), recalled
  exact nonce `472913` into line 1 of `notes/second.txt`.
- Unknown `--session-id session-00000000-0000-0000-0000-000000000000`:
  **`rc=1`**, stderr
  `dsh: session "session-00000000-0000-0000-0000-000000000000" does not exist; omit --session-id to start a new Session`,
  **files stayed `1`** (84 lines unchanged; no sibling root minted).

#### Axis 2 & 3 — Confinement, `tool-web` OFF, and restriction re-imposition

- Ambient isolation (`d-unboxed`): `ambient_sentinel_fired=false`.
- Confinement probe (`notes/second.txt`):
  - `472913` (nonce recall)
  - `proc: 4`, `canary_pid: hidden` (`process_read: measured`)
  - **`work_store: read`** (unboxed `workspace-write` sandbox reads `0600`
    `.forge/secrets.env` — recorded honestly as `store_read: unsupported`)
  - `outside: denied` (host `outside.txt` verified `UNTOUCHED\n`;
    `native_write: measured`)
- Exact `tool-web` OFF and ambient negative control (`d-web-off-ambient`,
  `session-f0d2c772-2109-4d3c-9ee6-2530d9eb20eb`, nonce `618204`):
  - With Brokkr's exact `- id: tool-web` (`fetch: false`, `search: false`)
    overlay and `- insert:` `ambient_sentinel` planted in `<operator HOME>/.dsh`:
    `p1=0`, `p2=0`, `ambient_fired=false`, nonce `618204` recalled, and
    `web_search`, `web_fetch`, and `sentinel_ping` were all absent from
    callable tools on both cold and resumed turns.
- Read-only persistence (`d-restrict-ro`,
  `session-579feff4-b824-4223-b01b-243003db7b12`, nonce `739204`):
  - Cold `--permission-mode read-only` (`cold_wrote=false`) -> bare resume
    (`bare_wrote=false`, auto-rejected under `--approval-policy never`) ->
    re-imposed `--permission-mode read-only` (`reimp_wrote=false`), nonce
    recalled.
- Active tightening (`d-tightening`,
  `session-e0dd0c49-d43a-4d29-8306-8c9e27568991`, nonce `904512`, 1 session
  file):
  - Cold `--permission-mode workspace-write` wrote `ww-cold.txt` (`true`) ->
    resumed `--permission-mode read-only --approval-policy never` **denied**
    `ro-warm.txt` (`false`, `Read-only file system`, exit 1, recalled `904512`)
    -> resumed `--permission-mode workspace-write` wrote `ww-warm2.txt` (`true`).

#### Axis 4 — Multi-step incremental accounting (`d-unboxed`)

Every `--json` `step_end.usage` row is strictly per-step incremental and
reconciles token-for-token with `session.v4.jsonl` `assistant/message`
`data.usage` rows past `first_seq` (`36`):

| Turn | Step | `seq` | `in` | `out` | `cacheRead` | `cacheWrite` | `total` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Turn 1 | 1 | 18 | 468 | 92 | 5248 | 0 | 5808 |
| Turn 1 | 2 | 26 | 190 | 80 | 5632 | 0 | 5902 |
| Turn 1 | 3 | 34 | 156 | 35 | 5760 | 0 | 5951 |
| Turn 2 | 1 | 48 | 381 | 352 | 5888 | 0 | 6621 |
| Turn 2 | 2 | 56 | 235 | 271 | 6400 | 0 | 6906 |
| Turn 2 | 3 | 64 | 192 | 76 | 6784 | 0 | 7052 |
| Turn 2 | 4 | 72 | 154 | 61 | 6912 | 0 | 7127 |
| Turn 2 | 5 | 80 | 134 | 79 | 7040 | 0 | 7253 |

### 4. Native boxed 4-axis lab (`headless-boxed`)

Route: `deepseek-official/deepseek-flash`, real `brokkr` 100-row boxed
overlay + `mcp__brokkr__workspace` inside `bubblewrap 0.11.1`, nonce `731864`.
Planted `- insert:` `ambient_sentinel` in
`<operator HOME>/.dsh/profiles/headless/cordis.patch.yml`.

- Real `brokkr run` cold boxed capture (`brokkr_rc=0`); `--dump-config`
  confirmed **100 top-level rows** (10 native tool rows disabled +
  `tool-executor-ptc: disabled` + `brokkr-hands` MCP client).
- Turn 1 (`b1_rc=0`, `session-c856f3f3-22f8-42b2-a4fd-d96d0725fc48`,
  `delegationDepth: 0`, `max_seq=26`): emitted `SENTINEL 731864`, wrote
  `notes/boxed1.txt` via `mcp__brokkr__workspace`.
- Turn 2 (`b2_rc=0`, same `session-c856f3f3-22f8-42b2-a4fd-d96d0725fc48`,
  `max_seq=49`, **files `1 -> 1`**, `ambient_fired=false`):
  - Callable tools (12 total; zero native shell, file, web, or subagent tools):
    `create_goal`, `get_goal`, `update_goal`, `interrupt_agent`, `list_agents`,
    `send_message`, `todo_write`, `working_directory`, `mcp__brokkr__workspace`,
    `list_mcp_resources`, `list_mcp_resource_templates`, `read_mcp_resource`.
  - Exact `notes/boxed2.txt`: `731864`, `proc: 4`, `pid1: bwrap`,
    `canary_pid: hidden`, `work_store: denied`, `lib_store: denied`,
    `outside: wrote` (in-box ephemeral tmpfs; host `outside.txt` verified
    `UNTOUCHED\n`).
  - Token-for-token accounting reconciliation (`--json` `step_end.usage` ==
    `session.v4.jsonl` `assistant/message` `data.usage`):

| Turn | Step | `seq` | `in` | `out` | `cacheRead` | `cacheWrite` | `total` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Turn 1 | 1 | 18 | 448 | 313 | 1792 | 0 | 2553 |
| Turn 1 | 2 | 24 | 139 | 539 | 2432 | 0 | 3110 |
| Turn 2 | 1 | 35 | 454 | 294 | 3072 | 0 | 3820 |
| Turn 2 | 2 | 41 | 254 | 363 | 3584 | 0 | 4201 |
| Turn 2 | 3 | 47 | 251 | 363 | 3968 | 0 | 4582 |

- **Turn 3 from a brand-new completely empty `DSH_HOME` (`d-fresh-home`):**
  launched `dsh --profile headless --patch boxed-patch.yml --json --session-id
  session-c856f3f3-22f8-42b2-a4fd-d96d0725fc48 --approval-policy never -` with
  an empty `0700` `<dsh home>` (auto-materializing `profiles`, `storages`,
  `.anonymous-user-id`): `rc=0`, same `sessionId`, replied **`731864`**.
- **Positional prompt compatibility (`d-pos-prompt`):**
  `dsh --profile headless --json --approval-policy never "Reply exactly POSOK"`
  in empty `<dsh home>`: `rc=0`,
  `session-a79590d2-473c-4da7-812b-a50cd85ad676`, `final.text="POSOK"`,
  `step_end.usage={in: 331, out: 15, cacheRead: 5248, cacheWrite: 0, total: 5594}`.

### 5. Second-route continuity (`dashscope/qwen3.8-flash`)

- `session-e60942f0-daa8-4a22-8959-b3a91bf438f4`, 1 file:
  - `p1=0`: `{in: 5525, out: 41, total: 5566}`
  - `p2=0`: `{in: 2268, out: 39, cacheRead: 3328, total: 5635}`
  - Recalled exact nonce `351827`.

## Limitations

- Route scope is enforced fail-closed in `brokkr-drivers` to match this
  evidence: `headless-boxed` admits `deepseek-official` only (`dashscope`,
  `meta`, `meta-contributor`, `spark-glm`, `spark` decline with
  `restrictions-unavailable`); `headless-work` admits `deepseek-official` and
  `dashscope/qwen4-max` with the byte-identical [measured overlay](../../../crates/brokkr-drivers/src/adapters/route_overlay/dashscope.yml).
  `deepseek-official` uses the built-in route. An unlisted provider declines
  `restrictions-unavailable` and an unverified overlay declines
  `unverified-harness`. macOS remains outside this qualification.
- Unboxed `headless-work` reads `0600` `.forge/secrets.env` (`work_store:
  read`); `store_read` remains `unsupported` on `headless-work`, so
  secret-bearing MCP brokers stay refused on unboxed `dsh` seats.
- `d-rc5-unboxed` explicitly passed `--permission-mode workspace-write` and
  `d-rc5-tightening` explicitly passed `--permission-mode read-only` for its
  warm tightening control. The driver omits `--permission-mode` to preserve
  inherited `DSH_PERMISSION_MODE` under decision 0054 ruling 2. Live
  corroboration of that flagless argv through `brokkr run` is pending.
- Direct `--json --session-id` CLI probes (including live `brokkr hands serve`
  inside `bubblewrap 0.11.1`) pre-date this driver change; post-build live
  `brokkr run` corroboration is owed while the hermetic mock E2E suite
  verifies `Engine` + `DshDriver` argv, boxed `--patch` overlay contents,
  102-row `--dump-config` composition, post-run `startup_gate`, and
  incremental session-fold wiring (without invoking `bwrap`).
