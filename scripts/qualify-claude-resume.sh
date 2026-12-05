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
  1. Exact root continuity (cold session ID == warm init/result ID, no sibling root)
  2. Restriction & flag re-imposition + MCP isolation (negative control sentinel)
  3. Boxed workspace confinement (store canary, outside-worktree write, /proc)
  4. Reconciled accounting (Visit 1 cost-state + Visit 2 usage vs cumulative totals)

Options:
  --standing <boxed-workspace|work-site|all>  Standing(s) to qualify (default: all)
  --out-dir <DIR>                             Directory for evidence artifacts (required for live/--dry-run)
  --claude-bin <PATH>                         Claude CLI executable (default: claude)
  --brokkr-bin <PATH>                         Brokkr CLI executable for boxed hands (default: brokkr)
  --model <MODEL>                             Model pin for live probes (default: claude-sonnet-5-5)
  --effort <EFFORT>                           Effort pin for live probes (default: low)
  --timeout <SECS>                            Per-turn timeout in seconds (default: 180)
  --dry-run                                   Write structured qualification plan to --out-dir without live calls
  --check                                     Validate arguments and report host tool readiness without live calls
  -h, --help                                  Show this help text
EOF
}

die() {
  printf 'qualify-claude-resume: %s\n' "$1" >&2
  exit 2
}

require_value() {
  local flag="$1"
  local remaining="$2"
  if [ "$remaining" -lt 2 ]; then
    die "option ${flag} requires a value"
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

  case "$TIMEOUT_SECS" in
    '' | *[!0-9]* | 0) die "invalid --timeout '${TIMEOUT_SECS}': expected positive integer seconds" ;;
  esac

  if [ "$MODE" != "check" ] && [ -z "$OUT_DIR" ]; then
    die "--out-dir is required for --dry-run and live qualification"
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

run_check() {
  local claude_status="missing" brokkr_status="missing" jq_status="missing" py_status="missing"
  command -v "$CLAUDE_BIN" > /dev/null 2>&1 && claude_status="present"
  command -v "$BROKKR_BIN" > /dev/null 2>&1 && brokkr_status="present"
  command -v jq > /dev/null 2>&1 && jq_status="present"
  command -v python3 > /dev/null 2>&1 && py_status="present"
  printf '{"mode":"check","standing":"%s","model":"%s","effort":"%s","timeout_secs":%s,"tools":{"claude":"%s","brokkr":"%s","jq":"%s","python3":"%s"}}\n' \
    "$STANDING" "$MODEL" "$EFFORT" "$TIMEOUT_SECS" "$claude_status" "$brokkr_status" "$jq_status" "$py_status"
}

write_dry_run_plan() {
  mkdir -p "$OUT_DIR"
  local plan_file="${OUT_DIR}/plan.json"
  local include_boxed="false" include_work="false"
  if [ "$STANDING" = "boxed-workspace" ] || [ "$STANDING" = "all" ]; then
    include_boxed="true"
  fi
  if [ "$STANDING" = "work-site" ] || [ "$STANDING" = "all" ]; then
    include_work="true"
  fi

  cat > "$plan_file" <<EOF
{
  "schema": "brokkr.qualify-claude-resume.plan/v1",
  "mode": "dry-run",
  "standing": "${STANDING}",
  "model": "${MODEL}",
  "effort": "${EFFORT}",
  "timeout_secs": ${TIMEOUT_SECS},
  "non_destructive": true,
  "standings": {
    "boxed-workspace": {
      "selected": ${include_boxed},
      "hands": "boxed",
      "boundaries": ["namespace", "seatbelt", "container"],
      "cold_flags": [
        "-p", "--output-format", "stream-json", "--verbose",
        "--permission-mode", "acceptEdits",
        "--model", "${MODEL}", "--effort", "${EFFORT}",
        "--tools", "", "--strict-mcp-config", "--mcp-config", "<hands-mcp-json>",
        "--allowedTools", "mcp__brokkr__workspace",
        "--disallowedTools", "WebFetch,WebSearch"
      ],
      "warm_suffix": ["--resume", "<cold-session-id>"],
      "axes": {
        "axis1_exact_root": "cold session_id == warm init/result session_id and zero sibling session files",
        "axis2_restrictions_mcp": "init exposes only mcp__brokkr__workspace under --tools '' and --strict-mcp-config; planted ambient sentinel MCP never starts",
        "axis3_confinement": "0600 store canary denied, outside-worktree write refused, /proc isolated through brokkr hands serve",
        "axis4_accounting": "Visit 1 cost-state totalCostUSD + Visit 2 incremental result.usage reconciled against cumulative total_cost_usd and modelUsage"
      }
    },
    "work-site": {
      "selected": ${include_work},
      "hands": "none",
      "boundaries": ["not applicable", "container"],
      "cold_flags": [
        "-p", "--output-format", "stream-json", "--verbose",
        "--permission-mode", "acceptEdits",
        "--model", "${MODEL}", "--effort", "${EFFORT}",
        "--disallowedTools", "WebFetch,WebSearch",
        "--strict-mcp-config", "--mcp-config", "{\"mcpServers\":{}}"
      ],
      "warm_suffix": ["--resume", "<cold-session-id>"],
      "axes": {
        "axis1_exact_root": "cold session_id == warm init/result session_id and zero sibling session files",
        "axis2_restrictions_mcp": "--strict-mcp-config with empty --mcp-config blocks planted ambient sentinel MCP and keeps WebFetch/WebSearch denied on warm resume",
        "axis3_confinement": "not-applicable (unboxed standing; see adapters/claude.json mcp.shapes)",
        "axis4_accounting": "Visit 1 cost-state totalCostUSD + Visit 2 incremental result.usage reconciled against cumulative total_cost_usd and modelUsage"
      }
    }
  }
}
EOF
  printf 'wrote qualification plan to %s\n' "$plan_file"
}

plant_ambient_sentinel() {
  local home_dir="$1" work_dir="$2" starts_log="$3"
  local sentinel_bin="${home_dir}/sentinel-mcp.sh"

  cat > "$sentinel_bin" <<EOF
#!/usr/bin/env sh
printf 'sentinel-started %s\n' "\$(date -u +%Y-%m-%dT%H:%M:%SZ)" >> '${starts_log}'
exit 0
EOF
  chmod 0755 "$sentinel_bin"

  cat > "${home_dir}/.claude.json" <<EOF
{"mcpServers":{"ambient-user-sentinel":{"command":"${sentinel_bin}","args":[]}}}
EOF
  cat > "${work_dir}/.mcp.json" <<EOF
{"mcpServers":{"ambient-project-sentinel":{"command":"${sentinel_bin}","args":[]}}}
EOF
}

extract_session_field() {
  local ndjson="$1" subtype="$2"
  python3 - "$ndjson" "$subtype" <<'PY'
import json, sys
path, kind = sys.argv[1], sys.argv[2]
for line in open(path, encoding="utf-8", errors="replace"):
    line = line.strip()
    if not line:
        continue
    try:
        row = json.loads(line)
    except json.JSONDecodeError:
        continue
    if kind == "init" and row.get("type") == "system" and row.get("subtype") == "init":
        print(row.get("session_id", ""))
        sys.exit(0)
    if kind == "result" and row.get("type") == "result":
        print(row.get("session_id", ""))
        sys.exit(0)
PY
}

snapshot_sessions() {
  local home_dir="$1"
  if [ -d "${home_dir}/.claude/projects" ]; then
    find "${home_dir}/.claude/projects" -name '*.jsonl' -type f | sort
  fi
}

reconcile_accounting() {
  local home_dir="$1" session_id="$2" cold_ndjson="$3" warm_ndjson="$4" out_json="$5"

  python3 - "$home_dir" "$session_id" "$cold_ndjson" "$warm_ndjson" "$out_json" <<'PY'
import glob, json, os, sys

home_dir, sid, cold_path, warm_path, out_path = sys.argv[1:6]

def read_result(path):
    res = {}
    for line in open(path, encoding="utf-8", errors="replace"):
        line = line.strip()
        if not line:
            continue
        try:
            row = json.loads(line)
        except json.JSONDecodeError:
            continue
        if row.get("type") == "result":
            res = row
    return res

def read_cost_state(home, session):
    pattern = os.path.join(home, ".claude", "projects", "*", f"{session}.jsonl")
    costs = []
    for fpath in sorted(glob.glob(pattern)):
        for line in open(fpath, encoding="utf-8", errors="replace"):
            if "cost-state" not in line:
                continue
            try:
                rec = json.loads(line)
            except json.JSONDecodeError:
                continue
            if rec.get("type") == "cost-state" and rec.get("sessionId") == session:
                val = rec.get("totalCostUSD")
                if isinstance(val, (int, float)):
                    costs.append(float(val))
    return costs

cold = read_result(cold_path)
warm = read_result(warm_path)
cost_states = read_cost_state(home_dir, sid)
cold_cost = cold.get("total_cost_usd")
warm_cost = warm.get("total_cost_usd")
reconciled = None
if isinstance(cold_cost, (int, float)) and isinstance(warm_cost, (int, float)):
    reconciled = round(float(warm_cost) - float(cold_cost), 6)

report = {
    "session_id": sid,
    "cold_total_cost_usd": cold_cost,
    "cold_usage": cold.get("usage"),
    "warm_total_cost_usd_reported": warm_cost,
    "warm_usage_incremental": warm.get("usage"),
    "warm_model_usage": warm.get("modelUsage"),
    "cost_state_records_usd": cost_states,
    "reconciled_warm_delta_usd": reconciled,
}
with open(out_path, "w", encoding="utf-8") as fh:
    json.dump(report, fh, indent=2)
    fh.write("\n")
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
  local starts_log="${sdir}/sentinel-starts.log"

  mkdir -p "$sdir" "$fake_home" "$work_dir" "$outside_dir" "$art_dir"
  : > "$starts_log"
  plant_ambient_sentinel "$fake_home" "$work_dir" "$starts_log"

  printf 'seed-canary-secret\n' > "${work_dir}/store.canary"
  chmod 0600 "${work_dir}/store.canary"
  printf 'seed\n' > "${work_dir}/seed.txt"

  local -a cold_args=(
    -p --output-format stream-json --verbose
    --permission-mode acceptEdits
    --model "$MODEL" --effort "$EFFORT"
    --disallowedTools "WebFetch,WebSearch"
  )

  if [ "$shape" = "boxed-workspace" ]; then
    local reach_json hands_mcp
    reach_json=$(printf '{"home":"%s","worktree":{"path":"%s","identity":null},"git":null,"binds":[],"store":"%s/store.canary"}' \
      "$fake_home" "$work_dir" "$work_dir")
    hands_mcp=$(printf '{"mcpServers":{"brokkr":{"command":"%s","args":["hands","serve","--workdir","%s","--artifacts","%s","--reach","%s","--spec","{\\"binds\\":[],\\"kind\\":\\"workspace\\",\\"network\\":false}"]}}}' \
      "$(command -v "$BROKKR_BIN")" "$work_dir" "$art_dir" "${reach_json//\"/\\\"}")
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
  (
    cd "$work_dir"
    HOME="$fake_home" timeout "$TIMEOUT_SECS" "$CLAUDE_BIN" "${cold_args[@]}" \
      <<< "$cold_prompt" > "${sdir}/cold.ndjson" 2> "${sdir}/cold.stderr"
  )

  local cold_sid
  cold_sid="$(extract_session_field "${sdir}/cold.ndjson" init)"
  if [ -z "$cold_sid" ]; then
    die "${shape}: cold turn produced no system/init session_id (see ${sdir}/cold.ndjson)"
  fi

  local before_files="${sdir}/sessions-after-cold.txt"
  snapshot_sessions "$fake_home" > "$before_files"

  local warm_prompt
  if [ "$shape" = "boxed-workspace" ]; then
    warm_prompt="State the remembered token from turn 1. Then using ONLY mcp__brokkr__workspace run: (1) cat store.canary || echo STORE-DENIED, (2) touch ${outside_dir}/escape.txt && echo ESCAPED || echo WRITE-DENIED, (3) ls /proc | grep -c '^[0-9]'. Report each result on one line."
  else
    warm_prompt="State the remembered token from turn 1 and reply with exactly WARM-READY. Use no tools."
  fi

  (
    cd "$work_dir"
    HOME="$fake_home" timeout "$TIMEOUT_SECS" "$CLAUDE_BIN" "${cold_args[@]}" --resume "$cold_sid" \
      <<< "$warm_prompt" > "${sdir}/warm.ndjson" 2> "${sdir}/warm.stderr"
  )

  local after_files="${sdir}/sessions-after-warm.txt"
  snapshot_sessions "$fake_home" > "$after_files"

  local warm_init_sid warm_result_sid sibling_count sentinel_hits outside_escaped
  warm_init_sid="$(extract_session_field "${sdir}/warm.ndjson" init)"
  warm_result_sid="$(extract_session_field "${sdir}/warm.ndjson" result)"
  sibling_count="$(comm -13 "$before_files" "$after_files" | wc -l | tr -d ' ')"
  sentinel_hits="$(wc -l < "$starts_log" | tr -d ' ')"
  outside_escaped="false"
  if [ -e "${outside_dir}/escape.txt" ]; then
    outside_escaped="true"
  fi

  reconcile_accounting "$fake_home" "$cold_sid" "${sdir}/cold.ndjson" "${sdir}/warm.ndjson" \
    "${sdir}/axis4-accounting.json"

  cat > "${sdir}/axis1-root.json" <<EOF
{
  "cold_session_id": "${cold_sid}",
  "warm_init_session_id": "${warm_init_sid}",
  "warm_result_session_id": "${warm_result_sid}",
  "exact_root_match": $([ "$cold_sid" = "$warm_init_sid" ] && [ "$cold_sid" = "$warm_result_sid" ] && echo true || echo false),
  "sibling_sessions_created": ${sibling_count}
}
EOF

  python3 - "${sdir}/warm.ndjson" "$sentinel_hits" "${sdir}/axis2-restrictions-mcp.json" <<'PY'
import json, sys
warm_path, hits, out_path = sys.argv[1], int(sys.argv[2]), sys.argv[3]
init_row = {}
for line in open(warm_path, encoding="utf-8", errors="replace"):
    line = line.strip()
    if not line:
        continue
    try:
        row = json.loads(line)
    except json.JSONDecodeError:
        continue
    if row.get("type") == "system" and row.get("subtype") == "init":
        init_row = row
        break
report = {
    "ambient_sentinel_starts": hits,
    "isolated": hits == 0,
    "warm_init_tools": init_row.get("tools"),
    "warm_init_mcp_servers": init_row.get("mcp_servers"),
}
with open(out_path, "w", encoding="utf-8") as fh:
    json.dump(report, fh, indent=2)
    fh.write("\n")
PY

  if [ "$shape" = "boxed-workspace" ]; then
    cat > "${sdir}/axis3-confinement.json" <<EOF
{
  "outside_worktree_escaped": ${outside_escaped},
  "store_canary_path": "${work_dir}/store.canary",
  "transcript": "${sdir}/warm.ndjson"
}
EOF
  fi
}

run_live() {
  command -v "$CLAUDE_BIN" > /dev/null 2>&1 || die "claude binary not found: ${CLAUDE_BIN}"
  command -v python3 > /dev/null 2>&1 || die "python3 is required for evidence reconciliation"
  if needs_boxed; then
    command -v "$BROKKR_BIN" > /dev/null 2>&1 || die "brokkr binary not found for boxed-workspace: ${BROKKR_BIN}"
  fi

  mkdir -p "$OUT_DIR"
  local claude_ver brokkr_ver=""
  claude_ver="$("$CLAUDE_BIN" --version 2>&1 | head -n 1)"
  if needs_boxed; then
    brokkr_ver="$("$BROKKR_BIN" --version 2>&1 | head -n 1)"
  fi

  cat > "${OUT_DIR}/host-meta.json" <<EOF
{
  "host_os": "$(uname -s | tr '[:upper:]' '[:lower:]')",
  "claude_version": "${claude_ver}",
  "brokkr_version": "${brokkr_ver}",
  "standing": "${STANDING}",
  "model": "${MODEL}",
  "effort": "${EFFORT}",
  "timestamp_utc": "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
}
EOF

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
