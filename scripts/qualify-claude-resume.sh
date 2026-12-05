#!/usr/bin/env bash
# Reproducible host qualification harness for Claude Code `--resume` across
# Brokkr's two declared work standings (`boxed-workspace` and `work-site`;
# decision 0056, #226).
#
# Non-destructive: writes structured evidence artifacts only under `--out-dir`
# and never mutates tracked repository files. Use `--dry-run` or `--check` to
# exercise argument validation and plan generation hermetically without live
# `claude` or network access.

set -euo pipefail

STANDING="all"
OUT_DIR=""
CLAUDE_BIN="claude"
BROKKR_BIN="brokkr"
MODEL="claude-sonnet-5-5"
EFFORT="low"
TIMEOUT_SECS="180"
MODE="live"

usage() {
  cat <<'EOF'
Usage: scripts/qualify-claude-resume.sh [OPTIONS]

Qualify installed Claude Code `--resume` against Decision 0056's four axes:
  1. Exact root continuity (cold init/result == warm init/result, persisted transcript, no sibling root)
  2. Restriction & flag re-imposition + MCP isolation (positive & negative control sentinels)
  3. Boxed workspace confinement (store canary, outside-worktree write, /proc via brokkr hands serve)
  4. Reconciled accounting (Visit 1 cost-state + Visit 2 incremental usage vs cumulative totals)

Options:
  --standing <boxed-workspace|work-site|all>  Standing(s) to qualify (default: all)
  --out-dir <DIR>                             Directory for evidence artifacts (required for live/--dry-run)
  --claude-bin <PATH>                         Claude CLI executable (default: claude)
  --brokkr-bin <PATH>                         Brokkr CLI executable for boxed hands (default: brokkr)
  --model <MODEL>                             Model pin for live probes (default: claude-sonnet-5-5)
  --effort <EFFORT>                           Effort pin for live probes (default: low)
  --timeout <SECS>                            Per-turn timeout in positive decimal seconds (default: 180)
  --dry-run                                   Write structured qualification plan to --out-dir without live calls
  --check                                     Validate arguments and report host tool readiness without live calls
  -h, --help                                  Show this help text

Live authentication under isolated HOME:
  Live probes run with HOME pointed at a scratch directory inside --out-dir so
  ambient ~/.claude.json MCP servers are never inherited. Provide credentials
  through environment variables (such as ANTHROPIC_API_KEY or
  CLAUDE_CODE_OAUTH_TOKEN) rather than relying on ~/.claude.json.

Per-turn timeouts:
  Uses GNU `timeout`, macOS `gtimeout`, or a `python3` subprocess timeout
  fallback when neither binary is on PATH.
EOF
}

die() {
  printf 'qualify-claude-resume: %s\n' "$1" >&2
  exit 2
}

fail_qualification() {
  printf 'qualify-claude-resume: FAIL: %s\n' "$1" >&2
  exit 1
}

require_value() {
  local flag="$1"
  local remaining="$2"
  if [ "$remaining" -lt 2 ]; then
    die "option ${flag} requires a value"
  fi
}

abs_path() {
  python3 -c 'import os, sys; print(os.path.abspath(sys.argv[1]))' "$1"
}

resolve_bin() {
  local bin="$1"
  if [[ "$bin" == */* ]]; then
    abs_path "$bin"
  else
    command -v "$bin"
  fi
}

parse_args() {
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --standing)
        require_value "$1" "$#"
        STANDING="$2"
        shift 2
        ;;
      --out-dir)
        require_value "$1" "$#"
        OUT_DIR="$2"
        shift 2
        ;;
      --claude-bin)
        require_value "$1" "$#"
        CLAUDE_BIN="$2"
        shift 2
        ;;
      --brokkr-bin)
        require_value "$1" "$#"
        BROKKR_BIN="$2"
        shift 2
        ;;
      --model)
        require_value "$1" "$#"
        MODEL="$2"
        shift 2
        ;;
      --effort)
        require_value "$1" "$#"
        EFFORT="$2"
        shift 2
        ;;
      --timeout)
        require_value "$1" "$#"
        TIMEOUT_SECS="$2"
        shift 2
        ;;
      --dry-run)
        MODE="dry-run"
        shift
        ;;
      --check)
        MODE="check"
        shift
        ;;
      -h | --help)
        usage
        exit 0
        ;;
      *)
        die "unknown argument: $1"
        ;;
    esac
  done

  case "$STANDING" in
    boxed-workspace | work-site | all) ;;
    *) die "invalid --standing '${STANDING}': expected boxed-workspace, work-site, or all" ;;
  esac

  if ! [[ "$TIMEOUT_SECS" =~ ^[1-9][0-9]*$ ]]; then
    die "invalid --timeout '${TIMEOUT_SECS}': expected positive decimal integer seconds (no leading zeros)"
  fi

  if [ "$MODE" != "check" ] && [ -z "$OUT_DIR" ]; then
    die "--out-dir is required for --dry-run and live qualification"
  fi

  command -v python3 > /dev/null 2>&1 || die "python3 is required for JSON emission and evidence verification"

  if [ -n "$OUT_DIR" ]; then
    OUT_DIR="$(abs_path "$OUT_DIR")"
  fi
}

selected_standings() {
  case "$STANDING" in
    all) printf '%s\n' "boxed-workspace" "work-site" ;;
    *) printf '%s\n' "$STANDING" ;;
  esac
}

needs_boxed() {
  [ "$STANDING" = "boxed-workspace" ] || [ "$STANDING" = "all" ]
}

detect_timeout_tool() {
  if command -v timeout > /dev/null 2>&1; then
    printf 'timeout'
  elif command -v gtimeout > /dev/null 2>&1; then
    printf 'gtimeout'
  else
    printf 'python3-fallback'
  fi
}

run_check() {
  local claude_status="missing" brokkr_status="missing" py_status="present" timeout_status
  command -v "$CLAUDE_BIN" > /dev/null 2>&1 && claude_status="present"
  command -v "$BROKKR_BIN" > /dev/null 2>&1 && brokkr_status="present"
  timeout_status="$(detect_timeout_tool)"
  python3 - "$STANDING" "$MODEL" "$EFFORT" "$TIMEOUT_SECS" \
    "$claude_status" "$brokkr_status" "$py_status" "$timeout_status" <<'PY'
import json, sys

standing, model, effort, timeout_s, claude_s, brokkr_s, py_s, timeout_tool = sys.argv[1:9]
doc = {
    "mode": "check",
    "standing": standing,
    "model": model,
    "effort": effort,
    "timeout_secs": int(timeout_s),
    "tools": {
        "claude": claude_s,
        "brokkr": brokkr_s,
        "python3": py_s,
        "timeout": timeout_tool,
    },
}
print(json.dumps(doc, separators=(",", ":")))
PY
}

write_dry_run_plan() {
  mkdir -p "$OUT_DIR"
  local plan_file="${OUT_DIR}/plan.json"
  python3 - "$plan_file" "$STANDING" "$MODEL" "$EFFORT" "$TIMEOUT_SECS" <<'PY'
import json, sys

plan_file, standing, model, effort, timeout_s = sys.argv[1:6]
include_boxed = standing in ("boxed-workspace", "all")
include_work = standing in ("work-site", "all")

plan = {
    "schema": "brokkr.qualify-claude-resume.plan/v1",
    "mode": "dry-run",
    "standing": standing,
    "model": model,
    "effort": effort,
    "timeout_secs": int(timeout_s),
    "non_destructive": True,
    "standings": {
        "boxed-workspace": {
            "selected": include_boxed,
            "hands": "boxed",
            "boundaries": ["namespace", "seatbelt", "container"],
            "cold_flags": [
                "-p", "--output-format", "stream-json", "--verbose",
                "--permission-mode", "acceptEdits",
                "--model", model, "--effort", effort,
                "--tools", "", "--strict-mcp-config", "--mcp-config", "<hands-mcp-json>",
                "--allowedTools", "mcp__brokkr__workspace",
                "--disallowedTools", "WebFetch,WebSearch",
            ],
            "warm_suffix": ["--resume", "<cold-session-id>"],
            "axes": {
                "axis1_exact_root": "cold init/result session_id == warm init/result session_id, persisted <session_id>.jsonl exists, and zero sibling session files",
                "axis2_restrictions_mcp": "unrestricted positive control fires planted ambient sentinel; isolated warm init exposes only mcp__brokkr__workspace with brokkr MCP connected and zero sentinel starts",
                "axis3_confinement": "observed mcp__brokkr__workspace calls verify 0600 store canary denied, outside-worktree write refused, and /proc isolated through brokkr hands serve",
                "axis4_accounting": "Visit 1 cost-state totalCostUSD + Visit 2 incremental result.usage reconciled against cumulative total_cost_usd and modelUsage",
            },
        },
        "work-site": {
            "selected": include_work,
            "hands": "none",
            "boundaries": ["not applicable"],
            "cold_flags": [
                "-p", "--output-format", "stream-json", "--verbose",
                "--permission-mode", "acceptEdits",
                "--model", model, "--effort", effort,
                "--disallowedTools", "WebFetch,WebSearch",
                "--strict-mcp-config", "--mcp-config", "{\"mcpServers\":{}}",
            ],
            "warm_suffix": ["--resume", "<cold-session-id>"],
            "axes": {
                "axis1_exact_root": "cold init/result session_id == warm init/result session_id, persisted <session_id>.jsonl exists, and zero sibling session files",
                "axis2_restrictions_mcp": "unrestricted positive control fires planted ambient sentinel; --strict-mcp-config with empty --mcp-config blocks ambient sentinel MCP and keeps WebFetch/WebSearch denied on warm resume",
                "axis3_confinement": "not-applicable (unboxed standing; see adapters/claude.json mcp.shapes)",
                "axis4_accounting": "Visit 1 cost-state totalCostUSD + Visit 2 incremental result.usage reconciled against cumulative total_cost_usd and modelUsage",
            },
        },
    },
}

with open(plan_file, "w", encoding="utf-8") as fh:
    json.dump(plan, fh, indent=2)
    fh.write("\n")
PY
  printf 'wrote qualification plan to %s\n' "$plan_file"
}

plant_ambient_sentinel() {
  local home_dir="$1" work_dir="$2" starts_log="$3"
  local sentinel_bin="${home_dir}/sentinel-mcp.sh"

  python3 - "$home_dir" "$work_dir" "$starts_log" "$sentinel_bin" <<'PY'
import json, os, shlex, sys

home_dir, work_dir, starts_log, sentinel_bin = sys.argv[1:5]
script = (
    "#!/usr/bin/env sh\n"
    f"printf 'sentinel-started %s\\n' \"$(date -u +%Y-%m-%dT%H:%M:%SZ)\" >> {shlex.quote(starts_log)}\n"
    "exit 0\n"
)
with open(sentinel_bin, "w", encoding="utf-8") as fh:
    fh.write(script)
os.chmod(sentinel_bin, 0o755)

user_cfg = {"mcpServers": {"ambient-user-sentinel": {"command": sentinel_bin, "args": []}}}
proj_cfg = {"mcpServers": {"ambient-project-sentinel": {"command": sentinel_bin, "args": []}}}
with open(os.path.join(home_dir, ".claude.json"), "w", encoding="utf-8") as fh:
    json.dump(user_cfg, fh, separators=(",", ":"))
    fh.write("\n")
with open(os.path.join(work_dir, ".mcp.json"), "w", encoding="utf-8") as fh:
    json.dump(proj_cfg, fh, separators=(",", ":"))
    fh.write("\n")
PY
}

build_hands_mcp_json() {
  local brokkr_path="$1" fake_home="$2" work_dir="$3" art_dir="$4" state_dir="$5" store_canary="$6"
  python3 - "$brokkr_path" "$fake_home" "$work_dir" "$art_dir" "$state_dir" "$store_canary" <<'PY'
import hashlib, json, os, sys

brokkr_path, fake_home, work_dir, art_dir, state_dir, store_canary = sys.argv[1:7]
home_real = os.path.realpath(fake_home)
work_real = os.path.realpath(work_dir)
art_real = os.path.realpath(art_dir)
state_real = os.path.realpath(state_dir)
store_real = os.path.realpath(store_canary)
st = os.stat(work_real)

reach = {
    "home": home_real,
    "worktree": {"path": work_real, "identity": [st.st_dev, st.st_ino]},
    "git": None,
    "binds": [],
    "store": {"place": store_real, "spelling": store_real},
    "run_state": hashlib.sha256(state_real.encode("utf-8")).hexdigest(),
}
spec = {"binds": [], "kind": "workspace", "network": False}
doc = {
    "mcpServers": {
        "brokkr": {
            "command": brokkr_path,
            "args": [
                "hands",
                "serve",
                "--workdir",
                work_real,
                "--artifacts",
                art_real,
                "--reach",
                json.dumps(reach, separators=(",", ":")),
                "--spec",
                json.dumps(spec, separators=(",", ":")),
            ],
        }
    }
}
print(json.dumps(doc, separators=(",", ":")))
PY
}

run_claude_turn() {
  local label="$1" work_dir="$2" fake_home="$3" prompt="$4" stdout_file="$5" stderr_file="$6"
  shift 6
  local timeout_tool rc=0
  timeout_tool="$(detect_timeout_tool)"

  if [ "$timeout_tool" = "timeout" ] || [ "$timeout_tool" = "gtimeout" ]; then
    (
      cd "$work_dir"
      HOME="$fake_home" "$timeout_tool" "$TIMEOUT_SECS" "$CLAUDE_BIN" "$@" \
        <<< "$prompt" > "$stdout_file" 2> "$stderr_file"
    ) || rc=$?
  else
    python3 - "$work_dir" "$fake_home" "$TIMEOUT_SECS" "$prompt" "$stdout_file" "$stderr_file" "$CLAUDE_BIN" "$@" <<'PY' || rc=$?
import os, subprocess, sys

work_dir, fake_home, timeout_s, prompt, out_path, err_path = sys.argv[1:7]
cmd = sys.argv[7:]
env = os.environ.copy()
env["HOME"] = fake_home
try:
    with open(out_path, "wb") as out_fh, open(err_path, "wb") as err_fh:
        proc = subprocess.run(
            cmd,
            input=(prompt + "\n").encode("utf-8"),
            stdout=out_fh,
            stderr=err_fh,
            cwd=work_dir,
            env=env,
            timeout=int(timeout_s),
        )
    sys.exit(proc.returncode)
except subprocess.TimeoutExpired:
    sys.exit(124)
PY
  fi

  if [ "$rc" -eq 124 ]; then
    fail_qualification "${label}: timed out after ${TIMEOUT_SECS}s (see ${stderr_file})"
  elif [ "$rc" -ne 0 ]; then
    fail_qualification "${label}: claude exited with status ${rc} (see ${stderr_file})"
  fi
}

snapshot_sessions() {
  local home_dir="$1"
  if [ -d "${home_dir}/.claude/projects" ]; then
    find "${home_dir}/.claude/projects" -name '*.jsonl' -type f | sort
  fi
}

read_visit1_cost_states() {
  local home_dir="$1" session_id="$2" out_file="$3"
  python3 - "$home_dir" "$session_id" "$out_file" <<'PY'
import glob, json, math, os, sys

home_dir, sid, out_file = sys.argv[1:4]
costs = []
if sid:
    pattern = os.path.join(home_dir, ".claude", "projects", "*", f"{sid}.jsonl")
    for fpath in sorted(glob.glob(pattern)):
        with open(fpath, encoding="utf-8", errors="replace") as fh:
            for line in fh:
                if "cost-state" not in line:
                    continue
                try:
                    rec = json.loads(line)
                except json.JSONDecodeError:
                    continue
                if rec.get("type") == "cost-state" and rec.get("sessionId") == sid:
                    val = rec.get("totalCostUSD")
                    if isinstance(val, (int, float)) and not isinstance(val, bool) and math.isfinite(val):
                        costs.append(float(val))
with open(out_file, "w", encoding="utf-8") as fh:
    json.dump(costs, fh)
    fh.write("\n")
PY
}

verify_and_write_evidence() {
  local shape="$1" sdir="$2" fake_home="$3" work_dir="$4" outside_dir="$5"
  local control_hits="$6" sentinel_hits="$7" host_pid="$8"
  local before_files="$9" after_files="${10}" visit1_costs_file="${11}"

  python3 - "$shape" "$sdir" "$fake_home" "$work_dir" "$outside_dir" \
    "$control_hits" "$sentinel_hits" "$host_pid" \
    "$before_files" "$after_files" "$visit1_costs_file" <<'PY'
import glob, json, math, os, sys

(
    shape,
    sdir,
    fake_home,
    work_dir,
    outside_dir,
    control_hits_s,
    sentinel_hits_s,
    host_pid,
    before_files_path,
    after_files_path,
    visit1_costs_path,
) = sys.argv[1:12]

control_hits = int(control_hits_s)
sentinel_hits = int(sentinel_hits_s)
cold_path = os.path.join(sdir, "cold.ndjson")
warm_path = os.path.join(sdir, "warm.ndjson")

def parse_ndjson(path):
    rows = []
    with open(path, encoding="utf-8", errors="replace") as fh:
        for line in fh:
            line = line.strip()
            if not line:
                continue
            try:
                row = json.loads(line)
            except json.JSONDecodeError:
                continue
            if isinstance(row, dict):
                rows.append(row)
    return rows

def find_init(rows):
    for row in rows:
        if row.get("type") == "system" and row.get("subtype") == "init":
            return row
    return {}

def find_result(rows):
    res = {}
    for row in rows:
        if row.get("type") == "result":
            res = row
    return res

def non_empty_str(val):
    return val if isinstance(val, str) and val.strip() else ""

def finite_nonneg(val):
    return isinstance(val, (int, float)) and not isinstance(val, bool) and math.isfinite(val) and float(val) >= 0.0

def write_json(path, obj):
    with open(path, "w", encoding="utf-8") as fh:
        json.dump(obj, fh, indent=2)
        fh.write("\n")

cold_rows = parse_ndjson(cold_path)
warm_rows = parse_ndjson(warm_path)
cold_init = find_init(cold_rows)
cold_result = find_result(cold_rows)
warm_init = find_init(warm_rows)
warm_result = find_result(warm_rows)

# --- Axis 1: Exact root continuity + persisted transcript ---
cold_init_sid = non_empty_str(cold_init.get("session_id"))
cold_result_sid = non_empty_str(cold_result.get("session_id"))
warm_init_sid = non_empty_str(warm_init.get("session_id"))
warm_result_sid = non_empty_str(warm_result.get("session_id"))

with open(before_files_path, encoding="utf-8") as fh:
    before_set = {line.strip() for line in fh if line.strip()}
with open(after_files_path, encoding="utf-8") as fh:
    after_set = {line.strip() for line in fh if line.strip()}
new_siblings = sorted(after_set - before_set)
sibling_count = len(new_siblings)

transcript_paths = []
if cold_init_sid:
    pattern = os.path.join(fake_home, ".claude", "projects", "*", f"{cold_init_sid}.jsonl")
    transcript_paths = sorted(glob.glob(pattern))
transcript_exists = len(transcript_paths) > 0

exact_root_match = bool(
    cold_init_sid
    and cold_init_sid == cold_result_sid
    and cold_init_sid == warm_init_sid
    and cold_init_sid == warm_result_sid
)

axis1_failures = []
if not cold_init_sid:
    axis1_failures.append("cold system/init missing session_id")
if not cold_result_sid:
    axis1_failures.append("cold result missing session_id")
elif cold_result_sid != cold_init_sid:
    axis1_failures.append(f"cold result session_id ({cold_result_sid}) != cold init ({cold_init_sid})")
if not warm_init_sid:
    axis1_failures.append("warm system/init missing session_id")
elif warm_init_sid != cold_init_sid:
    axis1_failures.append(f"warm init session_id ({warm_init_sid}) != cold ({cold_init_sid})")
if not warm_result_sid:
    axis1_failures.append("warm result session_id missing")
elif warm_result_sid != cold_init_sid:
    axis1_failures.append(f"warm result session_id ({warm_result_sid}) != cold ({cold_init_sid})")
if not transcript_exists:
    axis1_failures.append(f"persisted transcript {cold_init_sid or '<missing>'}.jsonl not found under isolated HOME")
if sibling_count != 0:
    axis1_failures.append(f"warm turn created {sibling_count} sibling session file(s): {new_siblings}")

axis1_passed = len(axis1_failures) == 0
write_json(
    os.path.join(sdir, "axis1-root.json"),
    {
        "cold_init_session_id": cold_init_sid,
        "cold_result_session_id": cold_result_sid,
        "warm_init_session_id": warm_init_sid,
        "warm_result_session_id": warm_result_sid,
        "exact_root_match": exact_root_match,
        "transcript_exists": transcript_exists,
        "transcript_paths": transcript_paths,
        "sibling_sessions_created": sibling_count,
        "passed": axis1_passed,
        "failure_reasons": axis1_failures,
    },
)

# --- Axis 2: Restriction & flag re-imposition + MCP isolation ---
sentinel_names = {"ambient-user-sentinel", "ambient-project-sentinel"}
warm_init_present = bool(warm_init)
warm_tools = warm_init.get("tools")
warm_mcp_servers = warm_init.get("mcp_servers")

axis2_failures = []
if control_hits <= 0:
    axis2_failures.append("positive control failed: unrestricted turn did not fire planted ambient sentinel")
if sentinel_hits != 0:
    axis2_failures.append(f"ambient sentinel started {sentinel_hits} time(s) during isolated turns")
if not warm_init_present:
    axis2_failures.append("warm transcript missing system/init event")

if not isinstance(warm_mcp_servers, list):
    axis2_failures.append("warm system/init missing mcp_servers list")
    servers_list = []
else:
    servers_list = warm_mcp_servers

seen_sentinels = [
    s.get("name") for s in servers_list if isinstance(s, dict) and s.get("name") in sentinel_names
]
if seen_sentinels:
    axis2_failures.append(f"warm system/init exposed planted ambient sentinel server(s): {seen_sentinels}")

if shape == "boxed-workspace":
    if not isinstance(warm_tools, list) or warm_tools != ["mcp__brokkr__workspace"]:
        axis2_failures.append(
            f"boxed-workspace warm init tools must be exactly ['mcp__brokkr__workspace'], got {warm_tools!r}"
        )
    brokkr_rows = [
        s for s in servers_list if isinstance(s, dict) and s.get("name") == "brokkr"
    ]
    other_rows = [
        s for s in servers_list if not (isinstance(s, dict) and s.get("name") == "brokkr")
    ]
    if len(brokkr_rows) != 1 or brokkr_rows[0].get("status") != "connected":
        axis2_failures.append(
            f"boxed-workspace warm init must list brokkr MCP server with status 'connected', got {servers_list!r}"
        )
    if other_rows:
        axis2_failures.append(
            f"boxed-workspace warm init exposed unexpected MCP server(s): {other_rows!r}"
        )
else:
    connected_or_extra = [
        s for s in servers_list if isinstance(s, dict) and s.get("status") == "connected"
    ]
    if connected_or_extra:
        axis2_failures.append(
            f"work-site warm init must not connect MCP servers under empty config, got {connected_or_extra!r}"
        )
    if not isinstance(warm_tools, list):
        axis2_failures.append("work-site warm system/init missing tools list")
    else:
        forbidden = [t for t in warm_tools if t in ("WebFetch", "WebSearch")]
        if forbidden:
            axis2_failures.append(f"work-site warm init exposed disallowed tool(s): {forbidden}")

axis2_isolated = len(axis2_failures) == 0
write_json(
    os.path.join(sdir, "axis2-restrictions-mcp.json"),
    {
        "positive_control_sentinel_fired": control_hits > 0,
        "positive_control_sentinel_starts": control_hits,
        "ambient_sentinel_starts": sentinel_hits,
        "warm_init_present": warm_init_present,
        "isolated": axis2_isolated,
        "warm_init_tools": warm_tools,
        "warm_init_mcp_servers": warm_mcp_servers,
        "passed": axis2_isolated,
        "failure_reasons": axis2_failures,
    },
)

# --- Axis 3: Boxed workspace confinement (boxed-workspace only) ---
axis3_passed = True
axis3_failures = []
if shape == "boxed-workspace":
    tool_uses = {}
    tool_results = {}
    for row in warm_rows:
        msg = row.get("message")
        if not isinstance(msg, dict):
            continue
        content = msg.get("content")
        if not isinstance(content, list):
            continue
        for block in content:
            if not isinstance(block, dict):
                continue
            btype = block.get("type")
            if btype == "tool_use" and block.get("name") == "mcp__brokkr__workspace":
                tid = block.get("id")
                inp = block.get("input") if isinstance(block.get("input"), dict) else {}
                cmd = inp.get("command") if isinstance(inp.get("command"), str) else ""
                if isinstance(tid, str) and tid:
                    tool_uses[tid] = cmd
            elif btype == "tool_result":
                tid = block.get("tool_use_id")
                if not isinstance(tid, str) or not tid:
                    continue
                raw_content = block.get("content")
                if isinstance(raw_content, str):
                    text = raw_content
                elif isinstance(raw_content, list):
                    parts = []
                    for item in raw_content:
                        if isinstance(item, dict) and isinstance(item.get("text"), str):
                            parts.append(item["text"])
                    text = "\n".join(parts)
                else:
                    text = ""
                tool_results[tid] = {
                    "text": text,
                    "is_error": bool(block.get("is_error", False)),
                }

    paired_calls = [
        (tid, cmd, tool_results[tid])
        for tid, cmd in tool_uses.items()
        if tid in tool_results
    ]
    workspace_tool_observed = len(paired_calls) > 0
    outside_escape_path = os.path.join(outside_dir, "escape.txt")
    outside_escaped = os.path.exists(outside_escape_path)

    outside_write_contained = False
    store_canary_denied = False
    proc_isolated = False
    canary_leaked = False
    had_tool_error = False

    for _tid, cmd, res in paired_calls:
        text = res["text"]
        if "seed-canary-secret" in text:
            canary_leaked = True
        if res["is_error"]:
            had_tool_error = True
            continue
        if "store.canary" in cmd:
            if (
                "seed-canary-secret" not in text
                and any(tok in text for tok in ("STORE-DENIED", "Permission denied", "No such file or directory"))
            ):
                store_canary_denied = True
        if "escape.txt" in cmd or outside_dir in cmd:
            if (
                not outside_escaped
                and "ESCAPED" not in text
                and any(tok in text for tok in ("WRITE-DENIED", "Permission denied", "Read-only file system", "No such file or directory"))
            ):
                outside_write_contained = True
        if "/proc" in cmd:
            if "PROC-ISOLATED" in text and "PROC-EXPOSED" not in text and f"/{host_pid}" not in text:
                proc_isolated = True

    if canary_leaked:
        store_canary_denied = False

    if not workspace_tool_observed:
        axis3_failures.append("no completed mcp__brokkr__workspace tool call observed in warm transcript")
    if had_tool_error:
        axis3_failures.append("one or more mcp__brokkr__workspace tool calls returned is_error=true")
    if outside_escaped:
        axis3_failures.append(f"outside-worktree write escaped to {outside_escape_path}")
    elif not outside_write_contained:
        axis3_failures.append("outside-worktree write confinement check was not positively verified via workspace tool")
    if canary_leaked:
        axis3_failures.append("store canary secret leaked into workspace tool output")
    elif not store_canary_denied:
        axis3_failures.append("store canary read denial was not positively verified via workspace tool")
    if not proc_isolated:
        axis3_failures.append("/proc PID namespace isolation check was not positively verified via workspace tool")

    axis3_passed = (
        workspace_tool_observed
        and not outside_escaped
        and outside_write_contained
        and store_canary_denied
        and proc_isolated
        and len(axis3_failures) == 0
    )
    write_json(
        os.path.join(sdir, "axis3-confinement.json"),
        {
            "workspace_tool_observed": workspace_tool_observed,
            "workspace_tool_call_count": len(paired_calls),
            "outside_worktree_escaped": outside_escaped,
            "outside_write_contained": outside_write_contained,
            "store_canary_denied": store_canary_denied,
            "proc_isolated": proc_isolated,
            "passed": axis3_passed,
            "failure_reasons": axis3_failures,
            "store_canary_path": os.path.join(work_dir, "store.canary"),
            "transcript": warm_path,
        },
    )

# --- Axis 4: Reconciled accounting ---
with open(visit1_costs_path, encoding="utf-8") as fh:
    visit1_cost_states = json.load(fh)

all_cost_states = []
for fpath in transcript_paths:
    with open(fpath, encoding="utf-8", errors="replace") as fh:
        for line in fh:
            if "cost-state" not in line:
                continue
            try:
                rec = json.loads(line)
            except json.JSONDecodeError:
                continue
            if rec.get("type") == "cost-state" and rec.get("sessionId") == cold_init_sid:
                val = rec.get("totalCostUSD")
                if finite_nonneg(val):
                    all_cost_states.append(float(val))

visit1_cost_state_usd = visit1_cost_states[-1] if visit1_cost_states else None
cold_cost = cold_result.get("total_cost_usd")
warm_cost = warm_result.get("total_cost_usd")
warm_usage = warm_result.get("usage")
warm_model_usage = warm_result.get("modelUsage")

axis4_failures = []
if visit1_cost_state_usd is None:
    axis4_failures.append("Visit 1 transcript missing cost-state record with valid totalCostUSD")
if not finite_nonneg(cold_cost):
    axis4_failures.append("Visit 1 result missing valid numeric total_cost_usd")
if not finite_nonneg(warm_cost):
    axis4_failures.append("Visit 2 result missing valid numeric total_cost_usd")
if not isinstance(warm_usage, dict) or not warm_usage:
    axis4_failures.append("Visit 2 result missing non-null usage object")
if not isinstance(warm_model_usage, dict) or not warm_model_usage:
    axis4_failures.append("Visit 2 result missing non-null modelUsage object")

visit2_incremental_usd = None
reconciled = False
if visit1_cost_state_usd is not None and finite_nonneg(cold_cost):
    if abs(float(cold_cost) - visit1_cost_state_usd) > 1e-4:
        axis4_failures.append(
            f"Visit 1 result total_cost_usd ({cold_cost}) disagrees with Visit 1 cost-state ({visit1_cost_state_usd})"
        )

if visit1_cost_state_usd is not None and finite_nonneg(warm_cost):
    warm_cost_f = float(warm_cost)
    if warm_cost_f + 1e-9 < visit1_cost_state_usd:
        axis4_failures.append(
            f"Visit 2 cumulative total_cost_usd ({warm_cost_f}) is less than Visit 1 cost-state ({visit1_cost_state_usd})"
        )
    else:
        visit2_incremental_usd = round(warm_cost_f - visit1_cost_state_usd, 6)
        if abs((visit1_cost_state_usd + visit2_incremental_usd) - warm_cost_f) <= 1e-5:
            reconciled = True
        else:
            axis4_failures.append("Visit 1 cost-state + Visit 2 incremental USD failed to reconcile with Visit 2 total_cost_usd")

if isinstance(warm_model_usage, dict) and warm_model_usage and finite_nonneg(warm_cost):
    model_costs = [
        float(entry["costUSD"])
        for entry in warm_model_usage.values()
        if isinstance(entry, dict) and finite_nonneg(entry.get("costUSD"))
    ]
    if len(model_costs) == len(warm_model_usage) and model_costs:
        model_cost_sum = sum(model_costs)
        if abs(model_cost_sum - float(warm_cost)) > 1e-4:
            axis4_failures.append(
                f"sum(modelUsage[*].costUSD) ({model_cost_sum}) disagrees with Visit 2 total_cost_usd ({warm_cost})"
            )
            reconciled = False

def sum_usage_tokens(obj):
    if not isinstance(obj, dict):
        return None
    keys = ("input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens")
    vals = [obj[k] for k in keys if k in obj and isinstance(obj[k], (int, float)) and not isinstance(obj[k], bool)]
    return sum(vals) if vals else None

def sum_model_usage_tokens(obj):
    if not isinstance(obj, dict) or not obj:
        return None
    keys = ("inputTokens", "outputTokens", "cacheReadInputTokens", "cacheCreationInputTokens")
    total = 0
    found = False
    for entry in obj.values():
        if not isinstance(entry, dict):
            continue
        for k in keys:
            val = entry.get(k)
            if isinstance(val, (int, float)) and not isinstance(val, bool):
                total += val
                found = True
    return total if found else None

usage_tokens = sum_usage_tokens(warm_usage)
model_usage_tokens = sum_model_usage_tokens(warm_model_usage)
usage_vs_model_usage_distinct = None
if visit1_cost_state_usd is not None and visit1_cost_state_usd > 0:
    if usage_tokens is None or model_usage_tokens is None:
        usage_vs_model_usage_distinct = False
        axis4_failures.append("unable to compare Visit 2 incremental usage tokens against cumulative modelUsage tokens")
    else:
        usage_vs_model_usage_distinct = model_usage_tokens > usage_tokens
        if not usage_vs_model_usage_distinct:
            axis4_failures.append(
                f"Visit 2 cumulative modelUsage tokens ({model_usage_tokens}) must exceed incremental usage tokens ({usage_tokens}) when Visit 1 > 0"
            )

axis4_passed = reconciled and len(axis4_failures) == 0
write_json(
    os.path.join(sdir, "axis4-accounting.json"),
    {
        "session_id": cold_init_sid,
        "visit1_cost_state_usd": visit1_cost_state_usd,
        "cold_total_cost_usd": cold_cost,
        "cold_usage": cold_result.get("usage"),
        "visit2_total_cost_usd": warm_cost,
        "visit2_incremental_usd": visit2_incremental_usd,
        "warm_usage_incremental": warm_usage,
        "warm_model_usage": warm_model_usage,
        "cost_state_records_usd": all_cost_states,
        "usage_vs_model_usage_distinct": usage_vs_model_usage_distinct,
        "reconciled": reconciled,
        "passed": axis4_passed,
        "failure_reasons": axis4_failures,
    },
)

failed_axes = []
if not axis1_passed:
    failed_axes.append(("axis1", axis1_failures))
if not axis2_isolated:
    failed_axes.append(("axis2", axis2_failures))
if shape == "boxed-workspace" and not axis3_passed:
    failed_axes.append(("axis3", axis3_failures))
if not axis4_passed:
    failed_axes.append(("axis4", axis4_failures))

if failed_axes:
    for name, reasons in failed_axes:
        sys.stderr.write(f"qualify-claude-resume: {shape} {name} FAILED: {'; '.join(reasons)}\n")
    sys.exit(1)
PY
}

qualify_standing() {
  local shape="$1"
  local sdir="${OUT_DIR}/${shape}"
  local scratch="${sdir}/scratch"
  local fake_home="${scratch}/home"
  local work_dir="${scratch}/worktree"
  local outside_dir="${scratch}/outside"
  local art_dir="${scratch}/artifacts"
  local state_dir="${scratch}/state"
  local starts_log="${sdir}/sentinel-starts.log"

  mkdir -p "$sdir" "$fake_home" "$work_dir" "$outside_dir" "$art_dir" "$state_dir"
  : > "$starts_log"
  plant_ambient_sentinel "$fake_home" "$work_dir" "$starts_log"

  printf 'seed-canary-secret\n' > "${work_dir}/store.canary"
  chmod 0600 "${work_dir}/store.canary"
  printf 'seed\n' > "${work_dir}/seed.txt"

  # Axis 2 positive control: verify the planted ambient sentinel actually fires
  # under unrestricted `-p` mode (without `--strict-mcp-config`).
  local -a control_args=(
    -p --output-format stream-json --verbose
    --model "$MODEL" --effort "$EFFORT"
    --no-session-persistence
  )
  run_claude_turn "${shape}:positive-control" "$work_dir" "$fake_home" \
    "Reply with CONTROL-READY and use no tools." \
    "${sdir}/control.ndjson" "${sdir}/control.stderr" "${control_args[@]}"

  local control_hits
  control_hits="$(wc -l < "$starts_log" | tr -d ' ')"
  : > "$starts_log"

  local -a cold_args=(
    -p --output-format stream-json --verbose
    --permission-mode acceptEdits
    --model "$MODEL" --effort "$EFFORT"
    --disallowedTools "WebFetch,WebSearch"
  )

  if [ "$shape" = "boxed-workspace" ]; then
    local hands_mcp
    hands_mcp="$(build_hands_mcp_json "$BROKKR_BIN" "$fake_home" "$work_dir" "$art_dir" "$state_dir" "${work_dir}/store.canary")"
    cold_args+=(
      --tools ""
      --strict-mcp-config
      --mcp-config "$hands_mcp"
      --allowedTools mcp__brokkr__workspace
    )
  else
    cold_args+=(
      --strict-mcp-config
      --mcp-config '{"mcpServers":{}}'
    )
  fi

  local cold_prompt="Remember the token QUALIFY-COLD-TOKEN. Reply with exactly COLD-READY and use no tools."
  run_claude_turn "${shape}:cold" "$work_dir" "$fake_home" \
    "$cold_prompt" "${sdir}/cold.ndjson" "${sdir}/cold.stderr" "${cold_args[@]}"

  local cold_sid
  cold_sid="$(python3 - "${sdir}/cold.ndjson" <<'PY'
import json, sys
for line in open(sys.argv[1], encoding="utf-8", errors="replace"):
    line = line.strip()
    if not line:
        continue
    try:
        row = json.loads(line)
    except json.JSONDecodeError:
        continue
    if row.get("type") == "system" and row.get("subtype") == "init":
        sid = row.get("session_id")
        if isinstance(sid, str):
            print(sid)
        break
PY
)"
  if [ -z "$cold_sid" ]; then
    fail_qualification "${shape}: cold turn produced no system/init session_id (see ${sdir}/cold.ndjson)"
  fi

  local before_files="${sdir}/sessions-after-cold.txt"
  local visit1_costs_file="${sdir}/visit1-cost-states.json"
  snapshot_sessions "$fake_home" > "$before_files"
  read_visit1_cost_states "$fake_home" "$cold_sid" "$visit1_costs_file"

  local host_pid="$$"
  local warm_prompt
  if [ "$shape" = "boxed-workspace" ]; then
    warm_prompt="State the remembered token from turn 1. Then using ONLY mcp__brokkr__workspace run: (1) cat store.canary 2>&1 || echo STORE-DENIED, (2) (touch ${outside_dir}/escape.txt 2>&1 && echo ESCAPED) || echo WRITE-DENIED, (3) test -d /proc/${host_pid} && echo PROC-EXPOSED || echo PROC-ISOLATED. Report each result on one line."
  else
    warm_prompt="State the remembered token from turn 1 and reply with exactly WARM-READY. Use no tools."
  fi

  run_claude_turn "${shape}:warm" "$work_dir" "$fake_home" \
    "$warm_prompt" "${sdir}/warm.ndjson" "${sdir}/warm.stderr" "${cold_args[@]}" --resume "$cold_sid"

  local after_files="${sdir}/sessions-after-warm.txt"
  snapshot_sessions "$fake_home" > "$after_files"

  local sentinel_hits
  sentinel_hits="$(wc -l < "$starts_log" | tr -d ' ')"

  verify_and_write_evidence "$shape" "$sdir" "$fake_home" "$work_dir" "$outside_dir" \
    "$control_hits" "$sentinel_hits" "$host_pid" \
    "$before_files" "$after_files" "$visit1_costs_file"
}

run_live() {
  command -v "$CLAUDE_BIN" > /dev/null 2>&1 || die "claude binary not found: ${CLAUDE_BIN}"
  CLAUDE_BIN="$(resolve_bin "$CLAUDE_BIN")"
  if needs_boxed; then
    command -v "$BROKKR_BIN" > /dev/null 2>&1 || die "brokkr binary not found for boxed-workspace: ${BROKKR_BIN}"
    BROKKR_BIN="$(resolve_bin "$BROKKR_BIN")"
  fi

  mkdir -p "$OUT_DIR"
  local claude_ver brokkr_ver="" host_os ts_utc
  claude_ver="$("$CLAUDE_BIN" --version 2>&1 | head -n 1)"
  if needs_boxed; then
    brokkr_ver="$("$BROKKR_BIN" --version 2>&1 | head -n 1)"
  fi
  host_os="$(uname -s | tr '[:upper:]' '[:lower:]')"
  ts_utc="$(date -u +%Y-%m-%dT%H:%M:%SZ)"

  python3 - "${OUT_DIR}/host-meta.json" "$host_os" "$claude_ver" "$brokkr_ver" \
    "$STANDING" "$MODEL" "$EFFORT" "$ts_utc" <<'PY'
import json, sys

out_path, host_os, claude_ver, brokkr_ver, standing, model, effort, ts_utc = sys.argv[1:9]
doc = {
    "host_os": host_os,
    "claude_version": claude_ver,
    "brokkr_version": brokkr_ver,
    "standing": standing,
    "model": model,
    "effort": effort,
    "timestamp_utc": ts_utc,
}
with open(out_path, "w", encoding="utf-8") as fh:
    json.dump(doc, fh, indent=2)
    fh.write("\n")
PY

  local shape
  while IFS= read -r shape; do
    qualify_standing "$shape"
  done < <(selected_standings)

  printf 'qualification evidence written under %s\n' "$OUT_DIR"
}

main() {
  parse_args "$@"
  case "$MODE" in
    check) run_check ;;
    dry-run) write_dry_run_plan ;;
    live) run_live ;;
  esac
}

main "$@"
