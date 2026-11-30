#!/usr/bin/env bash
# Lab verifier (#1227 slice 3): fails until notes/second.txt exists, so the work seat is visited twice.
set -u
prompt_file="${1:-}"
[ -f "$prompt_file" ] || { echo "verify-seat: prompt file missing" >&2; exit 2; }
result_path=""
while IFS= read -r line; do
    trimmed="${line#"${line%%[![:space:]]*}"}"
    trimmed="${trimmed%"${trimmed##*[![:space:]]}"}"
    case "$trimmed" in /*.json) result_path="$trimmed" ;; esac
done < "$prompt_file"
[ -n "$result_path" ] || { echo "verify-seat: result path missing from prompt" >&2; exit 2; }
mkdir -p "$(dirname "$result_path")"
if [ -f notes/second.txt ]; then
    printf '{"result": "pass", "notes": "notes/second.txt exists"}\n' > "$result_path"
else
    printf '{"result": "fail", "notes": "notes/second.txt is missing: this is the return visit the measurement wants; do the RETURN VISIT steps"}\n' > "$result_path"
fi
