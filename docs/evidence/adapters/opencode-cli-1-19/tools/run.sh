#!/bin/bash
# Usage: run.sh NAME KEY HOMEDIR WORKDIR TIMEOUT STDIN [VAR=VAL ...] -- argv...
#   KEY: deepseek | dashscope | none
#   STDIN: a file path, or - for /dev/null
# Records $LAB/rec/NAME.{cmd,ndjson,stderr,exit}. Keys never touch argv or recordings.
set -u
LAB=/var/tmp/probe-opencode
NAME=$1 KEY=$2 H=$3 WD=$4 TO=$5 IN=$6; shift 6
EXTRA=()
while [ "$#" -gt 0 ] && [ "$1" != "--" ]; do EXTRA+=("$1"); shift; done
shift
mkdir -p "$H" "$WD" "$LAB/tmp" "$H/.config" "$H/.local/share" "$H/.cache" "$H/.local/state"
[ "$IN" = "-" ] && IN=/dev/null
NODEDIR=$(dirname "$(command -v node)")
P="$LAB/inst/node_modules/.bin:$NODEDIR:/usr/bin:/bin"
case "$KEY" in
  deepseek) KF='<the DeepSeek key file>' ;;
  dashscope) KF='<the DashScope key file>' ;;
  tokenplan) KF='<the token-plan key file>' ;;
  none) KF=/dev/null ;;
esac
{
  printf 'cwd: %s\n' "$WD"
  printf 'key: %s (value elided; sourced inside the env -i shell)\n' "$KEY"
  printf 'stdin: %s\n' "$IN"
  printf 'env -i HOME=%s PATH=%s TMPDIR=%s XDG_CONFIG_HOME=%s XDG_DATA_HOME=%s XDG_CACHE_HOME=%s XDG_STATE_HOME=%s' \
    "$H" "$P" "$LAB/tmp" "$H/.config" "$H/.local/share" "$H/.cache" "$H/.local/state"
  for e in "${EXTRA[@]}"; do printf ' %q' "$e"; done
  printf ' timeout %s' "$TO"
  for a in "$@"; do printf ' %q' "$a"; done
  printf '\n'
} > "$LAB/rec/$NAME.cmd"
cd "$WD" || exit 99
START=$(date +%s.%N)
env -i HOME="$H" PATH="$P" TMPDIR="$LAB/tmp" \
  XDG_CONFIG_HOME="$H/.config" XDG_DATA_HOME="$H/.local/share" \
  XDG_CACHE_HOME="$H/.cache" XDG_STATE_HOME="$H/.local/state" \
  "${EXTRA[@]}" \
  bash -c 'set -a; . "$0"; set +a; exec timeout "$1" "${@:2}"' "$KF" "$TO" "$@" \
  < "$IN" > "$LAB/rec/$NAME.ndjson" 2> "$LAB/rec/$NAME.stderr"
RC=$?
END=$(date +%s.%N)
echo "$RC" > "$LAB/rec/$NAME.exit"
printf 'elapsed_s: %s\n' "$(echo "$END - $START" | bc)" >> "$LAB/rec/$NAME.cmd"
echo "[$NAME] exit=$RC stdout=$(wc -c < "$LAB/rec/$NAME.ndjson")B stderr=$(wc -c < "$LAB/rec/$NAME.stderr")B"
