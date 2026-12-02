#!/usr/bin/env bash
# Check a Linux ELF binary's highest GLIBC symbol version need against the
# recorded glibc floor (issue #1530).
#
#   bash scripts/glibc-floor.sh <binary> [floor-file]
#
# Prints the highest GLIBC version the binary needs and the recorded floor,
# and exits non-zero if the need is above the floor or if either input cannot
# be read cleanly (fail closed). Bash 3.2 compatible.
set -euo pipefail
export LC_ALL=C

fail() {
  printf 'glibc floor refusal: %s\n' "$*" >&2
  exit 1
}

if [ "$#" -lt 1 ] || [ "$#" -gt 2 ]; then
  printf 'usage: bash scripts/glibc-floor.sh <binary> [floor-file]\n' >&2
  exit 2
fi

binary="$1"
script_dir="$(cd "$(dirname "$0")" && pwd -P)"
repo_root="$(cd "${script_dir}/.." && pwd -P)"
floor_file="${2:-${repo_root}/packaging/glibc-floor.txt}"

[ -f "$binary" ] && [ -r "$binary" ] || fail "cannot read binary: ${binary}"
[ -f "$floor_file" ] && [ -r "$floor_file" ] || fail "cannot read floor file: ${floor_file}"

# The floor file must hold exactly one version line (MAJOR.MINOR or
# MAJOR.MINOR.PATCH), with no blank lines, comments or ambiguity.
line_count=0
floor=""
while IFS= read -r line || [ -n "$line" ]; do
  line_count=$((line_count + 1))
  floor="$line"
done < "$floor_file"

[ "$line_count" -eq 1 ] || fail "${floor_file} must hold exactly one line (found ${line_count})"
case "$floor" in
  ''|*[!0-9.]*) fail "${floor_file} holds no valid glibc version: ${floor}" ;;
esac
if ! printf '%s\n' "$floor" | grep -Eq '^[1-9][0-9]*\.(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*))?$'; then
  fail "${floor_file} holds no valid glibc version: ${floor}"
fi

command -v readelf >/dev/null 2>&1 || fail "readelf is not on PATH"

version_info="$(LC_ALL=C readelf --version-info -W -- "$binary" 2>&1)" || {
  fail "readelf failed on ${binary}: ${version_info}"
}

parsed="$(printf '%s\n' "$version_info" | awk '
  function cmp(a1, a2, a3, b1, b2, b3) {
    if (a1 != b1) return a1 - b1
    if (a2 != b2) return a2 - b2
    return a3 - b3
  }
  /Version needs section '\''\.gnu\.version_r'\''/ {
    in_needs = 1
    saw_needs = 1
    next
  }
  in_needs && /^Version / {
    in_needs = 0
  }
  in_needs && /Name:[[:space:]]+GLIBC_/ {
    line = $0
    sub(/^.*Name:[[:space:]]+GLIBC_/, "", line)
    sub(/[[:space:]].*$/, "", line)
    if (line !~ /^[0-9]+\.[0-9]+(\.[0-9]+)?$/) {
      if (non_numeric == "") {
        non_numeric = "GLIBC_" line
      }
      next
    }
    n = split(line, p, ".")
    maj = p[1] + 0
    min = p[2] + 0
    pat = (n >= 3 ? p[3] + 0 : 0)
    if (!found || cmp(maj, min, pat, max_maj, max_min, max_pat) > 0) {
      found = 1
      max_maj = maj
      max_min = min
      max_pat = pat
      max_ver = line
    }
  }
  END {
    if (!saw_needs) {
      printf("no .gnu.version_r version needs section\n") > "/dev/stderr"
      exit 4
    }
    if (non_numeric != "") {
      printf("NONNUMERIC %s %s\n", non_numeric, (found ? max_ver : "none"))
      exit 0
    }
    if (!found) {
      printf("no GLIBC_ version needs found\n") > "/dev/stderr"
      exit 4
    }
    printf("NUMERIC %s\n", max_ver)
  }
')" || fail "could not determine GLIBC version needs for ${binary} (recorded floor GLIBC_${floor})"

read -r kind first second <<EOF_PARSED
$parsed
EOF_PARSED

case "${kind:-}" in
  NONNUMERIC)
    if [ "${second:-none}" != "none" ]; then
      printf 'glibc floor: %s needs non-numeric %s (highest numeric GLIBC_%s); the floor is GLIBC_%s\n' \
        "$binary" "$first" "$second" "$floor"
    else
      printf 'glibc floor: %s needs non-numeric %s; the floor is GLIBC_%s\n' \
        "$binary" "$first" "$floor"
    fi
    fail "${binary} needs non-numeric ${first}, which cannot be proved against the recorded floor GLIBC_${floor} (${floor_file})"
    ;;
  NUMERIC)
    highest="$first"
    ;;
  *)
    fail "could not determine GLIBC version needs for ${binary} (recorded floor GLIBC_${floor})"
    ;;
esac

printf 'glibc floor: %s needs at most GLIBC_%s; the floor is GLIBC_%s\n' "$binary" "$highest" "$floor"

above="$(awk -v h="$highest" -v f="$floor" '
  BEGIN {
    nh = split(h, hp, ".")
    nf = split(f, fp, ".")
    hmaj = hp[1] + 0; hmin = hp[2] + 0; hpat = (nh >= 3 ? hp[3] + 0 : 0)
    fmaj = fp[1] + 0; fmin = fp[2] + 0; fpat = (nf >= 3 ? fp[3] + 0 : 0)
    if (hmaj > fmaj || (hmaj == fmaj && (hmin > fmin || (hmin == fmin && hpat > fpat)))) {
      print "1"
    } else {
      print "0"
    }
  }
')"

if [ "$above" = "1" ]; then
  fail "${binary} needs GLIBC_${highest}, above the recorded floor GLIBC_${floor} (${floor_file})"
fi
