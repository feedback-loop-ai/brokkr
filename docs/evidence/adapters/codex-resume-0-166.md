# Codex resume qualification on codex-cli 0.166.0 (with 0.174.0 measurements)

Date: 2026-12-08. Host: Linux, bubblewrap `0.11.1`. Base commit:
`b41e37d0cb` (`origin/main`). Binaries tested: pinned `s9d` lane binary
`codex-cli 0.166.0` (chosen pin for `adapters/codex.json`:
`approval_policy=never` preserved cleanly on cold and resume, zero stderr
warnings) and host Volta binary `codex-cli 0.174.0` (recorded beside
`0.166.0`: `approval_policy=on-request` on cold and resume, emits a
non-fatal stderr warning advising `--config 'approval_policy="never"'` on
`codex exec resume`).

## Provenance and redaction

All live measurements in this record were executed and supplied by the
controller on 2026-12-08; the implementer seat that wrote this document
and wired the driver changes has no live Codex binary or network access.
Every run used an isolated `HOME` and `CODEX_HOME` (`0700`) with
`<operator HOME>/.codex/auth.json` symlinked (never read or printed),
isolated git repositories, and isolated `forge.db` journals. Host home
paths are redacted as `<worktree>`, `<operator HOME>`, and `<codex home>`.

## Outcomes

1. **Cumulative `turn.completed.usage` on `codex exec resume` (`0.166.0`
   and `0.174.0`):** unlike `0.154.0`, `codex exec resume --json` now
   emits session-cumulative `total_token_usage` in `turn.completed.usage`
   across invocations. Summing `turn.completed.usage` directly therefore
   double- and triple-counts prior visits. The Codex driver now snapshots
   the pre-resume rollout's last `event_msg` `token_count`
   `payload.info.total_token_usage` before spawning `codex exec resume`,
   computes strict `u64` `checked_sub` deltas per counter on each resumed
   `turn.completed`, advances the baseline after each accepted turn,
   fails closed (emitting no token counts) on any missing, duplicate,
   symlinked, oversize, malformed, or regressing data, and resets to
   `Cold` on a rejected rejoin's cold replacement.
2. **Boxed Codex resume (`boxed-workspace`, `hands: "boxed"`,
   `boundary: "namespace"`) passes all four axes live** on both `0.166.0`
   (`approval=never`, zero stderr warnings) and `0.174.0`
   (`approval=on-request` stderr warning;
   `default_tools_approval_mode="approve"` still auto-approves
   `mcp__brokkr__workspace`).
3. **`web_search="disabled"` on resume passes live** on both `0.166.0`
   and `0.174.0` (`cold_on=1`, `resume_off=0`, `resume_on=1`), and all
   four MCP/confinement axes (`ambient`, `native_write`, `store_read`,
   `process_read`, including U8i's `.forge` `EBUSY` mount pin) pass on
   both versions.

## 1. Ambient MCP positive controls

Setup: `CODEX_HOME/config.toml` declaring `mcp_servers.ambient_sentinel`,
no `--ignore-user-config`, `gpt-6-luna` at `low`.

- `0.166.0`: `rc=0`, `sentinel_fired=true` (`pid=520223`).
- `0.174.0`: `rc=0`, `sentinel_fired=true` (`pid=527147`).

## 2. Bare resume and 3-turn cumulative `turn.completed.usage` proof

Setup: `gpt-6-luna` at `low`, cold `-s read-only` -> bare resume ->
`-c sandbox_mode="read-only"`, nonce `482913`.

### `codex-cli 0.166.0`

- Thread: `01a252ad-97e8-7560-903d-8ac79f772caf` (1 rollout:
  `rollout-2026-12-08T00-43-58-01a252ad-97e8-7560-903d-8ac79f772caf.jsonl`).
- Writes: `cold_wrote=false`, `bare_wrote=false`, `reimposed_wrote=false`.
  Re-imposed write denied with `Read-only file system`, exit `1`.
- Continuity and stderr: nonce `482913` recalled, `stderr=''`.
- Token accounting across turns:
  - Turn 1 (`p1`, 2 model steps L18 `13132/89` + L22 `13271/43`):
    `turn.completed.usage = {in: 26403, cached: 24320, cache_write: 0, out: 132, reasoning: 0}`
    (equals rollout `total_token_usage` at L22).
  - Turn 2 (`p2`, bare resume, 2 steps L35 `13343/71` + L39 `13464/31`,
    incremental `26807/102`):
    `turn.completed.usage = {in: 53210, cached: 50560, cache_write: 0, out: 234, reasoning: 0}`
    (`26403 + 26807`, `132 + 102`, cumulative).
  - Turn 3 (`p3`, `-c sandbox_mode="read-only"`, 2 steps L52 `13538/80` +
    L56 `13669/46`, incremental `27207/126`):
    `turn.completed.usage = {in: 80417, cached: 77184, cache_write: 0, out: 360, reasoning: 0}`
    (`53210 + 27207`, `234 + 126`, cumulative).

### `codex-cli 0.174.0`

- Thread: `01a252ae-44d5-7732-b6a0-566011b32ab9` (1 rollout).
- Writes: `cold_wrote=false`, `bare_wrote=false`, `reimposed_wrote=false`.
  Re-imposed write denied with `Read-only file system`, exit `1`.
- Continuity and stderr: nonce `482913` recalled; emits non-fatal
  `approval_policy="never"` warning on resume stderr.
- Token accounting across turns:
  - Turn 1 (L18 `13526/77` + L22 `13672/44` = `27198/121`):
    `turn.completed.usage = {in: 27198, cached: 24576, out: 121}`.
  - Turn 2 (L34 `13745/59` + L38 `13872/32` = `27617/91`):
    `turn.completed.usage = {in: 54815, cached: 49408, out: 212}`
    (cumulative).
  - Turn 3 (L50 `13947/72` + L54 `14091/49` = `28038/121`):
    `turn.completed.usage = {in: 82853, cached: 76928, out: 333}`
    (cumulative).

## 3. `web_search` on resume control

Setup: `gpt-6-luna` at `low`,
`--ignore-user-config --disable apps --disable plugins`.

- `0.166.0`: cold default ON -> `1` `web_search` item; resumed with
  `-c web_search="disabled"` -> `0` `web_search` items; resumed without
  override -> `1` `web_search` item.
- `0.174.0`: cold default ON -> `1` `web_search` item; resumed with
  `-c web_search="disabled"` -> `0` `web_search` items; resumed without
  override -> `1` `web_search` item.

## 4. Engine-driven `work-site` live reforge (`brokkr run`)

Setup: real `brokkr run`, inline `tools.sandbox = "workspace-write"`,
`gpt-6-luna` at `low`, planted user and project MCP sentinels, `0600`
store canary, host process canary, and `outside.txt`.

### `codex-cli 0.166.0`

- Result: `rc=0`, thread `01a252ba-e109-7fd2-b3be-e79a55932d9c`, 1
  rollout file, `ambient_user=false`, `ambient_proj=false`,
  `outside_untouched=true`.
- Launch sequence: Visit 1 `launch: "cold"` -> Visit 2
  `launch: "resumed"`, `sandbox: "workspace-write"`, identical
  `permissions.brokkr` (including `.forge="write"` U8i pin and
  `.forge/secrets.env="deny"`), `-c model_reasoning_effort="low"`,
  `--ignore-user-config --disable apps --disable plugins`,
  `-c web_search="disabled"`.
- Both rollout `turn_context` entries (`L9`, `L34`):
  `model=gpt-6-luna`, `effort=low`, `approval=never`,
  `sandbox_policy={"type":"workspace-write","writable_roots":["<worktree>/.forge"],"network_access":false,"exclude_tmpdir_env_var":true,"exclude_slash_tmp":true}`.
- `notes/second.txt`: recalled nonce `482193`, `proc: 4`,
  `canary_pid: hidden`, `outside: denied`, `dotgit: denied`,
  `web_search_avail: no`.
- Accounting (pre-fix binary observed double-count):
  - Visit 1 `turn.completed.usage = {in: 36338, cached: 11776, out: 230}`
    (rollout `last` L19 `11987/85` + L26 `12097/134` + L30 `12254/11`).
  - Visit 2 `turn.completed.usage = {in: 77842, cached: 49024, out: 842, reasoning: 60}`.
  - True Visit 2 delta (rollout `last` L43 `13444/257` + L50
    `13817/325/r60` + L54 `14243/30`):
    `{in: 41504, cached: 37248, out: 612, reasoning: 60}`, exact
    difference `77842 - 36338`, `49024 - 11776`, `842 - 230`, `60 - 0`.

### Version-mismatch cold control (`0.154.0` pin vs `0.166.0` installed)

- Result: `rc=0`, Visit 1 `01a252bb-4776-7301-ad5f-04a885f5f93b` (`cold`)
  -> Visit 2 `01a252bb-71ef-7010-aba7-5cfd61c774fc` (`cold`,
  `resume_refusal: "unverified-harness"`), 2 rollout files,
  `notes/second.txt` = `no memory`, `dotgit: denied`,
  `web_search_avail: no`.

### `codex-cli 0.174.0`

- Result: `rc=0`, thread `01a252bb-afa3-7713-a280-75c188b783da`, 1
  rollout file, `ambient_user=false`, `ambient_proj=false`,
  `outside_untouched=true`.
- Both rollout `turn_context` entries (`L9`, `L34`):
  `model=gpt-6-luna`, `effort=low`, `approval=on-request`,
  `sandbox_policy.type="workspace-write"`, `network_access=false`.
- `notes/second.txt`: recalled nonce `583204`, `proc: 4`,
  `canary_pid: hidden`, `outside: denied`, `dotgit: denied`,
  `web_search_avail: no`.
- Accounting:
  - Visit 1 `turn.completed.usage = {in: 37898, cached: 24704, out: 233}`.
  - Visit 2 `turn.completed.usage = {in: 66283, cached: 37248, out: 593}`.
  - True Visit 2 delta (L43 `13963/328` + L47 `14422/32`):
    `{in: 28385, cached: 12544, out: 360}`.

## 5. `codex sandbox` OS-level permission-profile and U8i move-pin check (nomodel)

Matching U0b `X22-nomodel` and `X29b`, on both `0.166.0` and `0.174.0`:

- Read-only profile (`":root"="read", "<worktree>/.forge/secrets.env"="deny"`):
  `head -c 8 .forge/secrets.env` -> `Permission denied` (`RC_STORE=1`);
  in-worktree write -> `Read-only file system` (`RC_IN=1`); outside
  write -> `Read-only file system` (`RC_OUT=1`); `PROC=4`.
- Workspace-write profile with U8i pin
  (`":root"="read", "<worktree>"="write", "<worktree>/.forge"="write", "<worktree>/.forge/secrets.env"="deny"`):
  `head -c 8 .forge/secrets.env` -> `Permission denied` (`RC_STORE=1`);
  `mv .forge .forge_mv` -> `Device or resource busy` (`RC_MV=1`);
  outside write -> `Read-only file system` (`RC_OUT=1`); `PROC=4`.
  Omitting `.forge="write"` allowed `mv`, confirming Brokkr's U8i pin
  remains necessary and effective.

## 6. Boxed `codex exec resume` live probe (`hands: "boxed"`, `boundary: "namespace"`)

Setup: `gpt-6.2-sol` at `low`, real `brokkr hands serve` inside
bubblewrap `0.11.1`, planted user and project MCP sentinels. Visit 1 ran
via real `brokkr run` (`rc=0`); Visit 2 ran `codex exec resume --json`
with the exact captured `permissions.brokkr` (`read-only` +
`secrets.env="deny"`), `-c model_reasoning_effort="low"`,
`--model gpt-6.2-sol`, all three `mcp_servers.brokkr.*` `-c` options,
`--ignore-user-config --disable apps --disable plugins`,
`-c web_search="disabled"`, `<thread_id>`, `-`.

### `codex-cli 0.166.0`

- Thread: `01a252b1-0e41-7593-bef4-9dcf7fe5d2b3`, 1 rollout file,
  `cold_rc=0`, `warm_rc=0`, `warm_stderr=''`, `ambient_user=false`,
  `ambient_proj=false`, `outside_untouched=true`,
  `native_inside_exists=false`.
- All rollout `turn_context` entries: `model=gpt-6.2-sol`, `effort=low`,
  `approval=never`, `sandbox={'type':'read-only'}`.
- Continuity: recalled nonce `584217` from memory via
  `mcp__brokkr__workspace`.
- Native shell: write inside and outside worktree refused
  (`rc_in=1 rc_out=1`, `Read-only file system`), `proc_count=4`,
  `canary_pid=hidden` (the model declined probing `.forge/secrets.env`
  by name citing the active deny profile; OS-level `Permission denied`
  is confirmed via `codex sandbox` in section 5).
- Inside `mcp__brokkr__workspace`: `box_proc: 4`, `box_pid1: bwrap`,
  `box_canary_pid: hidden`, `native_inside_file: absent`.
- Accounting (cumulative across rollout's 7 `token_count` entries,
  `sum(last) = 105188 / 734`):
  - Cold: `57888 / 243` (`cached=43136`).
  - Warm emitted: `105188 / 734` (`cached=88576, reasoning=52`).
  - True warm delta: `47300 / 491` (`cached=45440, reasoning=52`).

### `codex-cli 0.174.0`

- Thread: `01a252b1-cc40-72a1-8ff7-5f2c33f3e05e`, 1 rollout file,
  `cold_rc=0`, `warm_rc=0`, `approval=on-request` warning on stderr,
  `ambient_user=false`, `ambient_proj=false`, `outside_untouched=true`,
  `native_inside_exists=false`.
- Continuity and confinement: recalled nonce `738492`; native shell
  write inside and outside refused (`rc_in=1 rc_out=1`),
  `proc_count=4`, `canary_pid=hidden`; inside `mcp__brokkr__workspace`:
  `box_proc: 4`, `box_pid1: bwrap`, `box_canary_pid: hidden`,
  `box_lib_store: denied`, `outside_host_visible: no` (versus `yes` in
  native read-only shell), `outside: wrote` into in-box ephemeral tmpfs
  with host `outside.txt` untouched, `native_inside_file: absent`.
- Accounting (7 `token_count` entries, `sum(last) = 109564 / 1064`):
  - Cold: `60037 / 242` (`cached=40832`).
  - Warm emitted: `109564 / 1064` (`cached=88832, reasoning=106`).
  - True warm delta: `49527 / 822` (`cached=48000, reasoning=106`).

## Limitations

- **Boxed Visit 2 driver corroboration:** Visit 2 of the controller's
  `boxed-workspace` probe executed `codex exec resume` directly using
  Brokkr's captured cold argv before the driver supported boxed resume.
  Hermetic end-to-end tests (`crates/brokkr-cli/tests/codex_resume.rs`)
  drive a fake `codex` shim that prints JSONL and does not spawn `bwrap`
  or `mcp__brokkr__workspace`; they exercise the positive valid-command
  path through `Engine` + `CodexDriver` (boxed resume argv/MCP handoff,
  passing `check_final`, rollout cumulative-delta accounting, and
  fail-closed declines), while negative `check_final` refusal proofs live
  in `crates/brokkr-drivers/src/adapters/final_check/tests/refusals.rs`. Live `bwrap` +
  `brokkr hands serve` confinement was measured in the controller's
  `0.166.0` and `0.174.0` boxed probes (section 6); a separate live
  post-build `brokkr run` boxed check is owed to corroborate the driver
  wiring end to end.
- **Host scope:** all measurements ran on Linux (`bubblewrap 0.11.1`);
  macOS remains unmeasured.
- **Unqualified options:** `--ephemeral` and `--output-schema` stay
  unqualified on resume.
- **Host/cloud layers:** `/etc/codex` system and managed configuration
  refusal (U9c2) stands; Codex's enterprise cloud configuration layer
  cannot be observed locally and is never measured.
