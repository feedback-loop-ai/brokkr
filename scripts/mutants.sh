#!/usr/bin/env bash
# Mutation testing (#289). The exact coverage gate proves every
# production line runs; a surviving mutant is a line no test checks.
# The scope and the committed misses have one home: this script and
# quality/mutants/.
#
#   scripts/mutants.sh baseline <crate>        measure <crate>'s scope; rewrite its allow-list
#   scripts/mutants.sh gate <base> brokkr-core fail on a miss this branch adds to brokkr-core
#   scripts/mutants.sh in-diff <base> [crate]  report what this branch changed since <base>
#   scripts/mutants.sh shard <k>               one of eight weekly shards of the whole scope
#   scripts/mutants.sh weekly <dir>            the eight shards' outputs, compared once
#
# MUTANTS_OUT names the output directory (target/mutants by default),
# MUTANTS_JOBS the parallel jobs (cargo-mutants' own default of one), and
# MUTANTS_ALLOW the directory of committed misses (quality/mutants by
# default; crates/brokkr-cli/tests/mutants_gate.rs plants its own).
# MUTANTS_TMP_PARENT names the parent for mutation copies (/var/tmp by
# default).
#
# The operator ruled on #289 (2026-09-26): brokkr-core's diff is gated, and
# a pull request that adds a miss there fails. Every other mode reports a
# miss and never fails on it. Anything that stops a verdict or a report
# from being true fails in every mode: a tool error, a failing unmutated
# tree, a diff that does not carry every change in the scope as a hunk, a
# run that tested nothing, an output jq cannot read as one, a missing
# allow-list, shard or output.
set -euo pipefail
export LC_ALL=C
command -v jq > /dev/null 2>&1 || {
  printf 'mutants: jq is required to read what cargo-mutants wrote\n' >&2
  exit 1
}
cd "$(git rev-parse --show-toplevel)"

allow="${MUTANTS_ALLOW:-quality/mutants}"
out="${MUTANTS_OUT:-target/mutants}"
shards=8

# The scope: all of brokkr-core, and two of brokkr-protocol's refusal
# paths, the sealed secrets and the hands box. The rest of brokkr-protocol
# is unmeasured: quality/mutants/README.md says what and why (#289).
scope() {
  case "$1" in
    brokkr-core) printf '%s\n' --package brokkr-core --file 'crates/brokkr-core/**' ;;
    brokkr-protocol)
      printf '%s\n' --package brokkr-protocol \
        --file crates/brokkr-protocol/src/secret.rs \
        --file crates/brokkr-protocol/src/hands.rs
      ;;
    *) printf 'mutants: %s is outside the measured scope\n' "$1" >&2 && return 1 ;;
  esac
}
crates=(brokkr-core brokkr-protocol)

# The scope's arguments for the crates named, one per array element. A
# read loop, not mapfile: macOS still ships bash 3.2.
scope_args() {
  args=()
  local crate line lines
  for crate in "$@"; do
    lines="$(scope "$crate")" || return 1
    while IFS= read -r line; do args+=("$line"); done <<< "$lines"
  done
}

# The hands box's private directories: /tmp, and SANDBOX_HOME in
# brokkr-protocol's hands.rs (crates/brokkr-cli/tests/mutants_gate.rs
# holds this list to that source).
private_dirs=(/tmp /runtime/home)

# Refuse the path $1 when it lies in a private directory or in where one
# resolves to; $2 is the parent as given, for the message.
outside_private() {
  local private root path="$1"
  # bash keeps exactly two leading slashes, which POSIX leaves to the implementation.
  while [ "${path#//}" != "$path" ]; do path="${path#/}"; done
  for private in "${private_dirs[@]}"; do
    root="$(cd -P -- "$private" 2> /dev/null && pwd -P)" || root="$private"
    case "$path/" in
      "$private/"* | "${root%/}/"*)
        printf 'mutants: MUTANTS_TMP_PARENT %s is inside the hands box private directory %s\n' \
          "$2" "$private" >&2
        return 1
        ;;
    esac
  done
}

# Hands refuses program trees under private /tmp, so give cargo-mutants
# an owner-only directory for its copies outside the box's private paths.
# The parent is refused as given, since a private directory this host
# lacks cannot be resolved, and again as resolved, for an alias of one.
copy_parent() {
  local requested="${MUTANTS_TMP_PARENT:-/var/tmp}" parent
  outside_private "$requested" "$requested" || return 1
  parent="$(CDPATH='' cd -P -- "$requested" 2> /dev/null && pwd -P)" || {
    printf 'mutants: cannot open MUTANTS_TMP_PARENT %s\n' "$requested" >&2
    return 1
  }
  outside_private "$parent" "$requested" || return 1
  printf '%s\n' "$parent"
}

# Remove the run's directory and exit with the status the script had.
# A test may leave an unreadable directory there, so restore the owner's rwx first.
remove_copies() {
  local status=$?
  if [ -n "$mutants_tmp" ]; then
    chmod -R u+rwx -- "$mutants_tmp" 2> /dev/null || :
    rm -rf -- "$mutants_tmp" 2> /dev/null ||
      printf 'mutants: could not remove %s; it is left behind\n' "$mutants_tmp" >&2
  fi
  exit "$status"
}

# Run cargo-mutants. Exit 0 (every mutant caught), 2 (misses) and 3
# (timeouts) are measurements; every other status is a failure to measure.
# cargo-mutants also exits 0 when it finds nothing to mutate and writes
# nothing, so the output must be this run's and must hold a mutant.
measure() {
  local status=0 parent
  local jobs=()
  [ -z "${MUTANTS_JOBS:-}" ] || jobs=(--jobs "$MUTANTS_JOBS")
  parent="$(copy_parent)"
  mutants_tmp=""
  trap remove_copies EXIT
  trap 'exit 129' HUP
  trap 'exit 130' INT
  trap 'exit 143' TERM
  mutants_tmp="$(umask 077; mktemp -d "${parent%/}/brokkr-mutants-XXXXXXXX")"
  chmod u=rwx,go=,a-s "$mutants_tmp"
  rm -rf "$out/mutants.out"
  TMPDIR="$mutants_tmp" cargo mutants --no-shuffle --output "$out" ${jobs[@]+"${jobs[@]}"} "$@" || status=$?
  case "$status" in
    0 | 2 | 3) ;;
    *) printf 'mutants: cargo mutants exited %s\n' "$status" >&2 && return "$status" ;;
  esac
  readable "$status"
}

# Refuse an output that does not say what the run measured, exit $1's.
# What is accepted is named, not what is refused: exit 2 (misses) needs a
# missed.txt with a miss in it, and mutants.json must parse, as one JSON
# document, into a non-empty array of objects, one per mutant. jq reads
# it, so a 0-byte, truncated, foreign or well-bracketed but unparseable
# file (`[{bad}]`) is none of these, and fails.
readable() {
  local written shape
  for written in missed.txt mutants.json; do
    [ -f "$out/mutants.out/$written" ] || {
      printf 'mutants: %s/mutants.out/%s is missing\n' "$out" "$written" >&2
      return 1
    }
  done
  [ "$1" != 2 ] || grep -q '[^[:space:]]' "$out/mutants.out/missed.txt" || {
    printf 'mutants: cargo mutants exited 2, but %s/mutants.out/missed.txt names no miss\n' "$out" >&2
    return 1
  }
  shape="$(jq -r 'if type == "array" and length > 0 and all(.[]; type == "object") then "mutants"
    elif . == [] then "none" else "other" end' "$out/mutants.out/mutants.json" 2> /dev/null)" ||
    shape=unparsed
  case "$shape" in
    mutants) ;;
    none) printf 'mutants: the run found no mutant to test\n' >&2 && return 1 ;;
    *) printf 'mutants: %s/mutants.out/mutants.json is not a list of mutants\n' "$out" >&2 && return 1 ;;
  esac
}

# A miss's identity is its file and mutation, without line and column,
# so an unrelated edit above it does not make it new.
identity() { sed -E 's/^([^:]+):[0-9]+:[0-9]+: /\1: /' "$@" | sort; }

# Every committed miss's identity, sorted.
known() {
  local crate files=()
  for crate in "${crates[@]}"; do
    [ -f "$allow/$crate.missed.txt" ] || {
      printf 'mutants: %s/%s.missed.txt is missing\n' "$allow" "$crate" >&2
      return 1
    }
    files+=("$allow/$crate.missed.txt")
  done
  identity "${files[@]}"
}

summary() { tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"; }

# The lines in $1. macOS's wc pads its count with spaces; GNU's does not.
count() { wc -l < "$1" | tr -d ' '; }

# Print the misses in $1 that no committed allow-list names. Identities
# are counted, so a second miss of a committed file and mutation is new.
# Only a run over the whole scope may subtract: a run over part of it
# would let each committed miss it did not mutate absorb a new one.
report_scope() {
  local committed fresh
  committed="$(mktemp)" fresh="$(mktemp)"
  known > "$committed"
  identity "$1" | comm -23 - "$committed" > "$fresh"
  {
    printf '### Mutants no committed miss names: %s\n\n' "$(count "$fresh")"
    sed 's/^/- /' "$fresh"
  } | summary
  rm -f "$committed" "$fresh"
}

# Print every miss in $1, a run over part of the scope. A miss that
# shares a committed one's file and mutation is marked, not dropped.
report_diff() {
  local committed line id
  committed="$(mktemp)"
  known > "$committed"
  {
    printf '### Mutants missed in this diff: %s\n\n' "$(count "$1")"
    while IFS= read -r line; do
      id="$(printf '%s\n' "$line" | identity)"
      if grep -qxF -e "$id" "$committed"; then
        printf -- '- %s (a committed miss shares its file and mutation: check the line)\n' "$line"
      else
        printf -- '- %s\n' "$line"
      fi
    done < "$1"
  } | summary
  rm -f "$committed"
}

# A timeout counts as caught, but it can hide a miss (quality/mutants/README.md).
timeouts() {
  [ -s "$1" ] || return 0
  {
    printf '\n### Timeouts, each a possible hidden miss: %s\n\n' "$(count "$1")"
    sed 's/^/- /' "$1"
  } | summary
}

# Write the diff since $1 and list the mutants it touches in the scope of
# the crates that follow. A diff with no mutant in the scope makes
# cargo-mutants exit 0 and write nothing, which measure() refuses as a run
# that measured nothing. Listing first names that case: only an empty list,
# from a clean exit, means zero; any other list must be measured. A diff
# that does not apply to the tree exits non-zero and ends the script.
#
# cargo-mutants lists nothing for a change it cannot read, so the diff is
# rendered for it, whatever git is configured to do: every file as text (a
# NUL byte in a comment, or a `-diff` attribute, would otherwise print
# `Binary files ... differ` and no hunk), no external diff or textconv, no
# colour, the a/ and b/ prefixes, and a renamed file as the deletion and
# the addition it is (a pure rename has no hunk). hunks_cover() then
# refuses, before anything is listed, whatever that still leaves out.
diff_mutants() {
  local base="$1"
  shift
  mkdir -p "$out"
  git -c core.quotePath=false diff --text --no-ext-diff --no-textconv --no-color \
    --no-renames --src-prefix=a/ --dst-prefix=b/ "$base...HEAD" > "$out/branch.diff"
  scope_args "$@"
  hunks_cover "$base"
  cargo mutants --list --in-diff "$out/branch.diff" "${args[@]}" > "$out/listed.txt"
}

# Refuse a diff that does not carry, as a hunk, every change in the scope
# `args` names. A marker git prints in place of a hunk is refused wherever
# it appears. Then every path under a `--file` glob whose content changed
# since $1 must head a hunk, as `--- a/` or `+++ b/`: a path that drops out
# of the diff any other way is refused by name. A path whose content did
# not change (a mode change), or that is empty on both sides (an empty
# file added or deleted), has nothing to mutate and needs no hunk. Only an
# addition, deletion, modification or type change is read: any other
# status (a rename carries two paths) is refused, not misread.
hunks_cover() {
  local status=0 previous="" arg meta path old new change empty
  local globs=()
  grep -E '^(Binary files |GIT binary patch$)' "$out/branch.diff" > "$out/markers.txt" || status=$?
  case "$status" in
    0)
      printf 'mutants: the diff shows no hunk where git printed:\n' >&2
      sed 's/^/  /' "$out/markers.txt" >&2
      return 1
      ;;
    1) ;;
    *) return "$status" ;;
  esac
  awk '
    /^diff --git / { header = 1; old = ""; new = ""; next }
    header && /^--- / { old = substr($0, 5); next }
    header && /^\+\+\+ / { new = substr($0, 5); next }
    header && /^@@ / {
      header = 0
      sub(/\t$/, "", old); sub(/\t$/, "", new)
      if (old ~ /^a\//) print substr(old, 3)
      if (new ~ /^b\//) print substr(new, 3)
    }
  ' "$out/branch.diff" > "$out/carried.txt"
  for arg in "${args[@]}"; do
    [ "$previous" != --file ] || globs+=(":(glob)$arg")
    previous="$arg"
  done
  empty="$(git hash-object -t blob --stdin < /dev/null)"
  git diff --raw -z --no-renames --no-abbrev --no-color "$base...HEAD" -- ${globs[@]+"${globs[@]}"} \
    > "$out/changed.raw"
  : > "$out/uncarried.txt"
  while IFS= read -r -d '' meta && IFS= read -r -d '' path; do
    read -r _ _ old new change <<< "$meta"
    case "$change" in
      A | D | M | T) ;;
      *) printf '%s (status %s)\n' "$path" "$change" >> "$out/uncarried.txt" && continue ;;
    esac
    [ "$old" != "$new" ] || continue
    if { [ -z "${old//0/}" ] || [ "$old" = "$empty" ]; } &&
      { [ -z "${new//0/}" ] || [ "$new" = "$empty" ]; }; then
      continue
    fi
    grep -qxF -e "$path" "$out/carried.txt" || printf '%s\n' "$path" >> "$out/uncarried.txt"
  done < "$out/changed.raw"
  [ ! -s "$out/uncarried.txt" ] || {
    printf 'mutants: the diff carries no hunk for these changes in the scope:\n' >&2
    sed 's/^/  /' "$out/uncarried.txt" >&2
    return 1
  }
}

# The gate's verdict: print, and fail on, each miss in $2 whose file and
# mutation occur more often than in the committed list $1. A committed
# miss at a moved line is accounted for; a second one of the same file
# and mutation is not. A diff mutates only part of the scope, so a new
# miss that shares a committed one's file and mutation, where the diff
# did not reach the committed one, passes here: the weekly report over
# the whole scope names it.
gate_misses() {
  local fresh
  fresh="$(mktemp)"
  # The committed list is picked out by name, not by NR == FNR: an empty
  # list has no records, so that idiom would read every fresh miss as
  # committed and pass the gate. id() is identity()'s anchored rule.
  sort "$2" | awk -v committed="$1" '
    function id(line,   file) {
      if (!match(line, /^[^:]+:[0-9]+:[0-9]+: /)) return line
      file = line
      sub(/:.*/, "", file)
      return file ": " substr(line, RLENGTH + 1)
    }
    FILENAME == committed { have[id($0)]++; next }
    { key = id($0); if (++seen[key] > have[key]) print }
  ' "$1" - > "$fresh"
  if [ -s "$fresh" ]; then
    {
      printf '### brokkr-core misses this diff adds: %s\n\n' "$(count "$fresh")"
      sed 's/^/- /' "$fresh"
    } | summary
    printf 'mutants: this diff adds %s brokkr-core miss(es); a test must catch each (the #289 gate)\n' \
      "$(count "$fresh")" >&2
    rm -f "$fresh"
    return 1
  fi
  printf '### brokkr-core misses this diff adds: 0 (%s missed, each a committed miss)\n' \
    "$(count "$2")" | summary
  rm -f "$fresh"
}

case "${1:-}" in
  baseline)
    crate="${2:?usage: scripts/mutants.sh baseline <crate>}"
    scope_args "$crate"
    measure "${args[@]}"
    # Sorted, so a refresh's diff shows only what changed, not the order
    # the jobs happened to finish in.
    sort "$out/mutants.out/missed.txt" > "$allow/$crate.missed.txt"
    ;;
  gate)
    base="${2:?usage: scripts/mutants.sh gate <base commit> brokkr-core}"
    crate="${3:?usage: scripts/mutants.sh gate <base commit> brokkr-core}"
    [ "$crate" = brokkr-core ] || {
      printf 'mutants: only brokkr-core is gated (the operator ruling on #289); %s reports\n' "$crate" >&2
      exit 1
    }
    [ -f "$allow/$crate.missed.txt" ] || {
      printf 'mutants: %s/%s.missed.txt is missing\n' "$allow" "$crate" >&2
      exit 1
    }
    diff_mutants "$base" "$crate"
    if [ ! -s "$out/listed.txt" ]; then
      rm -rf "$out/mutants.out"
      printf '### brokkr-core mutants in this diff: 0\n' | summary
      exit 0
    fi
    measure --in-diff "$out/branch.diff" "${args[@]}"
    timeouts "$out/mutants.out/timeout.txt"
    gate_misses "$allow/$crate.missed.txt" "$out/mutants.out/missed.txt"
    ;;
  in-diff)
    base="${2:?usage: scripts/mutants.sh in-diff <base commit> [crate...]}"
    shift 2
    if [ "$#" -eq 0 ]; then set -- "${crates[@]}"; fi
    diff_mutants "$base" "$@"
    if [ ! -s "$out/listed.txt" ]; then
      rm -rf "$out/mutants.out"
      printf '### Mutants in this diff: 0\n' | summary
      exit 0
    fi
    measure --in-diff "$out/branch.diff" "${args[@]}"
    report_diff "$out/mutants.out/missed.txt"
    timeouts "$out/mutants.out/timeout.txt"
    ;;
  shard)
    k="${2:?usage: scripts/mutants.sh shard <k>}"
    scope_args "${crates[@]}"
    measure --shard "$k/$shards" --baseline=skip "${args[@]}"
    ;;
  weekly)
    # Each shard's mutants.out, as the workflow downloads them into
    # <dir>/mutants-shard-<k>/. Only all eight make the whole scope.
    dir="${2:?usage: scripts/mutants.sh weekly <dir>}"
    mkdir -p "$out"
    : > "$out/week.missed.txt"
    : > "$out/week.timeout.txt"
    k=0
    while [ "$k" -lt "$shards" ]; do
      [ -f "$dir/mutants-shard-$k/missed.txt" ] || {
        printf 'mutants: %s/mutants-shard-%s/missed.txt is missing\n' "$dir" "$k" >&2
        exit 1
      }
      cat "$dir/mutants-shard-$k/missed.txt" >> "$out/week.missed.txt"
      [ ! -f "$dir/mutants-shard-$k/timeout.txt" ] ||
        cat "$dir/mutants-shard-$k/timeout.txt" >> "$out/week.timeout.txt"
      k=$((k + 1))
    done
    report_scope "$out/week.missed.txt"
    timeouts "$out/week.timeout.txt"
    ;;
  *) printf 'usage: scripts/mutants.sh baseline <crate> | gate <base> brokkr-core | in-diff <base> [crate...] | shard <k> | weekly <dir>\n' >&2 && exit 1 ;;
esac
