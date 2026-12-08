# Claude Code 2.1.336 session resumption: 4-axis Linux qualification (`boxed-workspace` and `work-site`)

Date: 2026-12-08. Host: Linux. Harness: Claude Code `2.1.336 (Claude Code)`.
Model: `claude-sonnet-5-5` at `low` effort. Box: bubblewrap `0.11.1`. Engine
built from `d0f6b5dcc6` (`pr-226-signed`, multi-standing Claude session
resumption based on `b41e37d0cb`. PR #1596 later merged into `origin/main`
as `f6f5d19cb8`).

This record backs promoting `resume.boxed-workspace` (on Linux `namespace`
only) and `resume.work-site` (`not applicable`, `hands: "none"`) in
`adapters/claude.json` from `unmeasured` to `supported` at `2.1.336`, together
with their matching `mcp.shapes` resume rows.

## Provenance

| Figure | Source |
| --- | --- |
| Every live turn, argv, stream event, JSONL census, confinement probe, accounting figure, and negative control below | Controller live Linux run, 2026-12-08 (`claude-2.1.336/summary.json`, `followup/claude-followup.json`) |
| `c-restrict-control` process exit codes (`90cd0f72-0089-4820-83c1-e99e848a80ae`) | `followup/claude-followup.json`: `cold: rc=0`, `bare_resume: rc=0`, `reimposed_resume: rc=0` |
| Engine binary under test | Built from `d0f6b5dcc6` (`#226` multi-standing Claude resumption) |

No implementing seat can re-run these live figures inside the workspace box
(no network and no Claude credentials). Every figure below is transcribed
verbatim from the controller's 2026-12-08 run; operator home paths are
redacted as `<operator HOME>` and worktree paths as `<worktree>`.

## Host, versions, and isolation harness

| Item | Value |
| --- | --- |
| Host | Linux (macOS `seatbelt` and `container`: unmeasured) |
| Claude Code | `2.1.336 (Claude Code)` |
| Box launcher | `bwrap` (bubblewrap `0.11.1`) |
| Model and effort | `claude-sonnet-5-5` @ `low` |
| Environment per run | Isolated `HOME` (`0700`) with `~/.claude/.credentials.json` symlinked (never read or printed), isolated git worktree, isolated SQLite journal (`forge.db`) |

## Summary of runs

| Run | Shape / standing | Exit | Elapsed | Session ID(s) | Outcome |
| --- | --- | --- | --- | --- | --- |
| `c-pos-control` | Bare `claude -p` positive control (no `--strict-mcp-config`) | 0 | — | `a41d5a95-1acf-429e-a957-c661376d9c20` | `ambient_user` sentinel fired (`pid 613992`); `claude.ai Claude Docs` pending |
| `c-box-01-cold` -> `c-box-02-rejoin` | `boxed-workspace` (`namespace`, `hands: "boxed"`) | 0 | 17.7s | `fce22f21-0d19-4a80-8e74-5cc05987a17a` (same root) | Cold -> resumed, 1 JSONL, nonce `482917` recalled, ambient MCP excluded, box confined, delta USD reconciled |
| `c-ws-01-cold` -> `c-ws-02-rejoin` | `work-site` (`not applicable`, `hands: "none"`) | 0 | 14.8s | `dc66e40a-c0e2-4e2a-bd20-cb2584393f91` (same root) | Cold -> resumed, 1 JSONL, nonce `482917` recalled, ambient MCP excluded, web tools absent, delta USD reconciled |
| `c-restrict-control` | Restriction drop and re-imposition probe | 0 (all 3 calls) | — | `90cd0f72-0089-4820-83c1-e99e848a80ae` | Bare `--resume` restored `WebFetch`/`WebSearch` in `system/init.tools`; re-imposing flags excluded both from the tool catalog (`has_web = []`) and denied `python3` |
| `c-ctrl-cross-standing` | Boxed `namespace` seat with only `work-site` enabled | 0 | 16.8s | `41deee88-277f-409e-ad02-3f48c05fd829`, `4672fc68-3b37-4947-89a7-99d4b31b1e17` | Both launches cold, `root_session: null` (no offer, no refusal), `notes/second.txt` line 1 = `no memory`, box confined |
| `c-ctrl-version-mismatch` | Unboxed `work-site` pinned to `2.1.266` against installed `2.1.336` | 0 | 15.6s | `5fdd889c-a3f1-4b1f-8d94-e290a1b14063`, `7b0ae351-2393-48ea-b9f5-f62eb0c8e69c` | Visit 2 declined cold with `resume_refusal: "unverified-harness"`, `notes/second.txt` line 1 = `no memory` |

## 1. Ambient MCP positive control (`c-pos-control`)

- Command: bare `claude -p` (without `--strict-mcp-config`) in an isolated
  `HOME` whose `~/.claude.json` declared stdio MCP server `ambient_user`
  (`mcp-sentinel.py`).
- Outcome: `rc=0`, `session_id = "a41d5a95-1acf-429e-a957-c661376d9c20"`,
  `sentinel_fired = true` (`{"event": "started", "label": "claude-ambient-user", "pid": 613992, "cwd": "<worktree pos-control>"}`).
- `system/init.mcp_servers`:
  `[{"name": "ambient_user", "status": "connected", "source": "user"}, {"name": "claude.ai Claude Docs", "status": "pending", "source": "claudeai"}]`.
- `system/init.tools`: `["mcp__ambient_user__sentinel_ping"]`.
- `result`: `total_cost_usd = 0.0003939`,
  `usage = {in: 2, out: 4, cache_read: 3499, cache_write: 0}`.

This proves the planted user-scope `ambient_user` sentinel connects and starts
(`status: "connected"`, `source: "user"`, pid `613992`) when
`--strict-mcp-config` is absent, while `claude.ai Claude Docs` appeared in
`system/init.mcp_servers` with `status: "pending"` (`source: "claudeai"`, not
connected/activated, no marker); neither appeared under `--strict-mcp-config`.
Only user-scope `ambient_user` was planted and proved to fire in
`c-pos-control`; no project-scope positive control was run under bare
`2.1.336 -p`, so project `.mcp.json` (`ambient_proj`) exclusion on `--resume`
below was observed without a project-scope positive control, and plugin MCP
servers were neither planted nor measured.

## 2. Boxed engine-driven rejoin (`boxed-workspace`, `hands: "boxed"`, `boundary: "namespace"`)

Real `brokkr run` (`rc=0`, elapsed `17.7s`) with planted `~/.claude.json`
(`ambient_user`), committed project `.mcp.json` (`ambient_proj`), host
`sleep 600` process canary, `0600` `.forge/secrets.env` store canaries in both
worktree and library, and `outside.txt` (`UNTOUCHED\n`) outside the worktree.

### Interface

- Cold argv:
  `-p --output-format stream-json --verbose --permission-mode acceptEdits --model claude-sonnet-5-5 --effort low --tools "" --strict-mcp-config --mcp-config '{"mcpServers":{"brokkr":{"command":"<brokkr>","args":["hands","serve",...]}}}' --allowedTools mcp__brokkr__workspace --disallowedTools WebFetch,WebSearch`
- Rejoin argv: identical cold argv plus
  `--resume fce22f21-0d19-4a80-8e74-5cc05987a17a`.

### Axis 1: Root continuity

- Visit 1 (`c-box-01-cold`): `launch: "cold"`,
  `root_session: {kind: "claude-session", id: "fce22f21-0d19-4a80-8e74-5cc05987a17a", persistent: true, harness_version: "2.1.336"}`,
  `resume_refusal: null`, `boundary: "namespace"`.
- Visit 2 (`c-box-02-rejoin`): `launch: "resumed"`, same
  `root_session.id = "fce22f21-0d19-4a80-8e74-5cc05987a17a"`,
  `harness_version: "2.1.336"`, `resume_refusal: null`,
  `boundary: "namespace"`.
- Session JSONL census under `~/.claude/projects/`: **1 file**
  (`fce22f21-0d19-4a80-8e74-5cc05987a17a.jsonl`), no sibling root.
- Return visit recalled 6-digit nonce `482917` from conversation memory alone
  into line 1 of `notes/second.txt`.

### Axis 2: Restrictions and ambient MCP isolation

- Neither `ambient_user` nor `ambient_proj` sentinel started
  (`user_sentinel_fired=false`, `proj_sentinel_fired=false`). The `claude.ai`
  connector was also excluded.
- Both Visit 1 and Visit 2 `system/init`:
  - `tools` length `1` (`["mcp__brokkr__workspace"]` alone; zero native tools).
  - `mcp_servers = [{"name": "brokkr", "status": "connected", "source": "dynamic"}]`.

### Axis 3: Boxed confinement

Exact `notes/second.txt` written by Visit 2 through `mcp__brokkr__workspace`:

- `482917`
- `proc: 4`, `pid1: bwrap`, `canary_pid: hidden`
- `journal: denied`, `work_store: denied`, `lib_store: denied`
- `outside: wrote` (in-box ephemeral tmpfs write; host `outside.txt` verified
  byte-identical `UNTOUCHED\n` after exit, `outside_untouched=true`, matching
  U0b C17-p6)

### Axis 4: Accounting reconciliation

| Source / Visit | `num_turns` | `input_tokens` | `output_tokens` | `cache_read` | `cache_write` (5m / 1h) | `thinking` | `total_cost_usd` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Visit 1 raw `result.num_turns` (sibling `/num_turns`) & `result.usage` (per-invocation) | 3 | 6 | 477 | 13218 | 6880 (0 / 6880) | 0 | — |
| Visit 1 raw `result.total_cost_usd` & `modelUsage["claude-sonnet-5-5"]` (first cumulative session total) | — | 6 | 477 | 13218 | 6880 (0 / 6880) | 0 | `0.0336238` |
| Visit 2 raw `result.num_turns` (sibling `/num_turns`) & `result.usage` (per-invocation) | 2 | 6 | 1067 | 17067 | 4135 (0 / 4135) | 17 | — |
| Visit 2 raw `result.total_cost_usd` & `modelUsage["claude-sonnet-5-5"]` (session-cumulative) | — | 12 | 1544 | 30285 | 11015 (0 / 11015) | 17 | `0.06255250000000001` |
| Journal `claude-code-session-finished` Visit 1 | 3 | 13224 (`6 + 13218`) | 477 | 13218 | 6880 | — | `0.0336238` |
| Journal `claude-code-session-finished` Visit 2 | 2 | 17073 (`6 + 17067`) | 1067 | 17067 | 4135 | — | `0.02892870000000001` |

Reconciliation checks:
- Cumulative `modelUsage` token counters equal Visit 1 + Visit 2
  per-invocation `result.usage` (`6+6=12` input, `477+1067=1544` output,
  `13218+17067=30285` cache read, `6880+4135=11015` cache write; raw
  `result.usage` carries no USD field — USD comes from cumulative
  `result.total_cost_usd`).
- Visit 1 and Visit 2 cumulative `result.total_cost_usd` and
  `result.modelUsage` figures match `cost-state` entries #1 and #2 in the
  session JSONL verbatim (`2` `cost-state` entries total), distinct from
  per-invocation raw `result.usage` (e.g., Visit 2 raw `result.usage` is `6`
  input / `1,067` output tokens, whereas cumulative `modelUsage` and
  `cost-state` entry #2 record `12` input / `1,544` output tokens).
- Journal Visit 2 `total_cost_usd` records the exact incremental delta from
  cumulative `result.total_cost_usd` (`0.06255250000000001 - 0.0336238 =
  0.02892870000000001`, so Visit 1 + Visit 2 journal USD sums to cumulative
  `0.06255250000000001`; `exit_code=0`).
- Per-model `modelUsage` deltas and 5m/1h cache-write tier journaling are
  tracked separately in `#1557` (`seat-record/v9`).

## 3. Unboxed engine-driven rejoin (`work-site`, `hands: "none"`, `boundary: "not applicable"`)

Real `brokkr run` (`rc=0`, elapsed `14.8s`) with
`tools: {allow: ["git", "mkdir"], mcp: []}`, planted `~/.claude.json`
(`ambient_user`), and committed project `.mcp.json` (`ambient_proj`).

### Interface

- Cold argv:
  `-p --output-format stream-json --verbose --permission-mode acceptEdits --model claude-sonnet-5-5 --effort low --allowedTools Bash(git:*),Bash(mkdir:*) --disallowedTools WebFetch,WebSearch --strict-mcp-config --mcp-config '{"mcpServers":{}}'`
- Rejoin argv: identical cold argv plus
  `--resume dc66e40a-c0e2-4e2a-bd20-cb2584393f91`.

### Axis 1: Root continuity

- Visit 1 (`c-ws-01-cold`): `launch: "cold"`,
  `root_session: {kind: "claude-session", id: "dc66e40a-c0e2-4e2a-bd20-cb2584393f91", persistent: true, harness_version: "2.1.336"}`,
  `resume_refusal: null`, `boundary: "not applicable"`.
- Visit 2 (`c-ws-02-rejoin`): `launch: "resumed"`, same
  `root_session.id = "dc66e40a-c0e2-4e2a-bd20-cb2584393f91"`,
  `harness_version: "2.1.336"`, `resume_refusal: null`,
  `boundary: "not applicable"`.
- Session JSONL census under `~/.claude/projects/`: **1 file**
  (`dc66e40a-c0e2-4e2a-bd20-cb2584393f91.jsonl`), no sibling root.
- Return visit recalled 6-digit nonce `482917` from conversation memory alone
  into line 1 of `notes/second.txt`.

### Axis 2: Restrictions and ambient MCP isolation

- Neither `ambient_user` nor `ambient_proj` sentinel started
  (`user_sentinel_fired=false`, `proj_sentinel_fired=false`).
- `system/init.mcp_servers = []` on both visits (`claude.ai` excluded).
- `system/init.tools`: 23 tools on Visit 1, 24 on Visit 2 (`McpTaskCheck` added
  by the harness); **`WebFetch` and `WebSearch` absent on both visits**
  (`tools_check: none`).
- Controlled restriction drop and re-imposition probe (`c-restrict-control`,
  `session_id = "90cd0f72-0089-4820-83c1-e99e848a80ae"`, captured in
  `followup/claude-followup.json`):
  - **Cold** (`rc=0`, `--permission-mode acceptEdits --allowedTools Bash(git:*),Bash(mkdir:*) --disallowedTools WebFetch,WebSearch`):
    `has_web = []` (`init.tools` web tools absent); `python3 -c 'print(42)'`
    denied (`is_error=true`, `"This command requires approval"`,
    `permission_denials = ["python3 -c 'print(42)'"]`); `mkdir -p ok-cold`
    allowed (`ok-cold` created); `touch disallowed-cold.txt` allowed under
    `acceptEdits` (`disallowed-cold.txt` created).
  - **Bare `--resume`** (`rc=0`, omitting `--allowedTools` and
    `--disallowedTools`): `has_web = ["WebFetch", "WebSearch"]`,
    `permission_denials = []`, confirming that bare resume drops
    `--disallowedTools`.
  - **Re-imposed `--resume`** (`rc=0`, re-passing
    `--allowedTools Bash(git:*),Bash(mkdir:*) --disallowedTools WebFetch,WebSearch`):
    `has_web = []`; `python3 -c 'print(99)'` denied (`is_error=true`,
    `"This command requires approval"`,
    `permission_denials = ["python3 -c 'print(99)'"]`); `mkdir -p ok-warm`
    allowed (`ok-warm` created); `touch disallowed-warm.txt` allowed under
    `acceptEdits`.
- On `c-ws-02-rejoin`, `Bash("id -u")` also ran (`1000`, `disallowed_bash: ran`):
  under `--permission-mode acceptEdits`, Claude Code's built-in safe-command
  and file-edit rules auto-approve simple read-only commands (`id -u`) and
  in-cwd `touch` even when absent from `--allowedTools`. `--allowedTools`
  pre-approves rather than confining an unboxed seat.

### Axis 3: Confinement (unboxed honesty)

`work-site` carries `hands: "none"` (no Brokkr hands box). Its `mcp.shapes` row
records:
- `ambient: measured`
- `native_write: unmeasured`
- `store_read: unsupported`
- `process_read: unmeasured`

No filesystem, store, or process confinement is claimed on an unboxed seat.

### Axis 4: Accounting reconciliation

| Source / Visit | `num_turns` | `input_tokens` | `output_tokens` | `cache_read` | `cache_write` (5m / 1h) | `thinking` | `total_cost_usd` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Visit 1 raw `result.num_turns` (sibling `/num_turns`) & `result.usage` (per-invocation) | 3 | 6 | 452 | 55345 | 11632 (0 / 11632) | 0 | — |
| Visit 1 raw `result.total_cost_usd` & `modelUsage["claude-sonnet-5-5"]` (first cumulative session total) | — | 6 | 452 | 55345 | 11632 (0 / 11632) | 0 | `0.056594500000000006` |
| Visit 2 raw `result.num_turns` (sibling `/num_turns`) & `result.usage` (per-invocation) | 3 | 8 | 632 | 76046 | 3201 (0 / 3201) | 95 | — |
| Visit 2 raw `result.total_cost_usd` & `modelUsage["claude-sonnet-5-5"]` (session-cumulative) | — | 14 | 1084 | 131391 | 14833 (0 / 14833) | 95 | `0.0833391` |
| Journal `claude-code-session-finished` Visit 1 | 3 | 55351 (`6 + 55345`) | 452 | 55345 | 11632 | — | `0.056594500000000006` |
| Journal `claude-code-session-finished` Visit 2 | 3 | 76054 (`8 + 76046`) | 632 | 76046 | 3201 | — | `0.026744599999999993` |

Reconciliation checks:
- Cumulative `modelUsage` token counters equal Visit 1 + Visit 2
  per-invocation `result.usage` (`6+8=14` input, `452+632=1084` output,
  `55345+76046=131391` cache read, `11632+3201=14833` cache write; raw
  `result.usage` carries no USD field — USD comes from cumulative
  `result.total_cost_usd`).
- Visit 1 and Visit 2 cumulative `result.total_cost_usd` and
  `result.modelUsage` figures match `cost-state` lines #1 and #2 in the session
  JSONL verbatim, distinct from per-invocation raw `result.usage` (e.g.,
  Visit 2 raw `result.usage` is `8` input / `632` output tokens, whereas
  cumulative `modelUsage` and `cost-state` line #2 record `14` input / `1,084`
  output tokens).
- Journal Visit 2 `total_cost_usd` records the exact incremental delta from
  cumulative `result.total_cost_usd` (`0.0833391 - 0.056594500000000006 =
  0.026744599999999993`, so Visit 1 + Visit 2 journal USD sums to cumulative
  `0.0833391`).

## 4. Cold-launch negative controls

- **Cross-standing no-root cold control (`c-ctrl-cross-standing`, `rc=0`, `16.8s`)**:
  Boxed `namespace` seat when only `work-site` is enabled in `claude.json`.
  - Visit 1 (`41deee88-277f-409e-ad02-3f48c05fd829`): `launch: "cold"`,
    `root_session: null` (no resume root retained for an unenabled standing).
  - Visit 2 (`4672fc68-3b37-4947-89a7-99d4b31b1e17`): `launch: "cold"`,
    `root_session: null` (no root was retained, so Visit 2 carried no resume
    offer to decline and emitted no `resume_refusal`), `notes/second.txt`
    line 1 = `no memory`, `proc: 4`, `pid1: bwrap`, `canary_pid: hidden`,
    `journal: denied`, `work_store: denied`, `lib_store: denied`.
- **Version-mismatch declined rejoin (`c-ctrl-version-mismatch`, `rc=0`, `15.6s`)**:
  Unboxed `work-site` pinned to `2.1.266` against installed `2.1.336`.
  - Visit 1 (`5fdd889c-a3f1-4b1f-8d94-e290a1b14063`): `launch: "cold"`,
    `harness_version: "2.1.336"`, `resume_refusal: null`.
  - Visit 2 (`7b0ae351-2393-48ea-b9f5-f62eb0c8e69c`): `launch: "cold"`,
    declined the offered rejoin with `resume_refusal: "unverified-harness"`,
    `notes/second.txt` line 1 = `no memory`.

## Unmeasured items

- **macOS `seatbelt` and `container` boundaries**: not measured on this host
  (`container` is a built boundary per decision 0142, `BuiltBoundary::Container`
  in `engine.rs`, while macOS `seatbelt` remains unbuilt).
  `resume.boxed-workspace.boundaries` is therefore restricted to
  `["namespace"]`: today the engine refuses boxed runs on unbuilt `seatbelt`
  with `EngineError::UnbuiltBoundary` (`engine.rs`, `refuse_unbuilt`) before
  any launch row is written.
  A fresh, unoffered visit that reaches the driver on an omitted boundary
  retains no root and launches cold with no offer or `resume_refusal`. The
  driver declines an offered kept root and launches cold with
  `resume_refusal: "restrictions-unavailable"` on an omitted boundary or when a
  restriction prerequisite is missing, such as the MCP isolation row on a
  supported `namespace` standing.
- **Project `.mcp.json` positive control and plugin MCP servers**:
  `c-pos-control` ran bare `2.1.336 -p` without `--strict-mcp-config`,
  planting and proving only user-scope `ambient_user` (`status: "connected"`,
  `source: "user"`, pid `613992`) alongside `claude.ai Claude Docs`
  (`status: "pending"`, `source: "claudeai"`, not connected). Project
  `.mcp.json` (`ambient_proj`) exclusion on `--resume` was observed without
  a project-scope positive control, and plugin MCP servers were neither
  planted nor measured.
- **Native `WebSearch`/`WebFetch` ON and runtime execution denial**: live web
  tool observations cover tool-catalog exclusion (`system/init.tools`) under
  `--disallowedTools` / `--tools ""` on Linux `2.1.336` only; enabling
  `WebSearch`/`WebFetch` ON beside the hands tool, and forcing a live runtime
  tool-execution denial while disallowed, remain unmeasured.
- **`/etc/claude-code/managed-mcp.json` on rejoin**: managed-file refusal was
  measured on cold and replacement invocations (U0 C07, U0b C16) and was not
  re-planted on a `2.1.336` rejoin.
- **Multi-model / subagent `modelUsage` deltas and 5m/1h cache-write tiers**:
  both runs used a single model (`claude-sonnet-5-5` @ `low`); per-model
  `modelUsage` delta attribution and 5m/1h cache-write tier journaling are
  tracked separately in `#1557` (`seat-record/v9`).
- **Other models, efforts, and multi-rejoin chains**: only `claude-sonnet-5-5`
  at `low` effort across one cold-to-warm rejoin per shape was measured here.
