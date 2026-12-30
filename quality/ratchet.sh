#!/usr/bin/env bash
# Hold the tree to the committed baselines under quality/ (#338). Each check
# may only let a number shrink: a function, a file or a clone set may not grow
# past its baseline or, when new, past the ceiling decision 0071 ruling 4
# ruled (quality/ceilings.json). Every check fails closed: input it cannot
# read, or a measurement that produced nothing, is a refusal.
#
#   ratchet.sh crap [lcov]       cyclomatic complexity, after the exact gate
#   ratchet.sh crap-judge <json> <baseline>
#                                the verdict on a cargo-crap --baseline report
#   ratchet.sh files             lines per Rust file
#   ratchet.sh clones            jscpd fingerprints, per scope
#   ratchet.sh api               the public-API snapshots, on the pinned nightly
#   ratchet.sh baselines <rev>   a baseline raised since <rev> needs a ruling
#   ratchet.sh listings          every file under quality/, as the table reads it
#   ratchet.sh table             the table itself
set -euo pipefail
export LC_ALL=C
cd "$(git rev-parse --show-toplevel)"
# shellcheck source=quality/lib.sh
. quality/lib.sh

out=quality
scratch="$(mktemp -d "${TMPDIR:-/tmp}/forge-ratchet.XXXXXX")"
trap 'rm -rf "$scratch"' EXIT

refuse() {
  printf 'ratchet refusal: %s\n' "$*" >&2
  exit 1
}

ceiling() {
  jq -e --arg key "$1" '.[$key] | numbers' "$out/ceilings.json" ||
    refuse "quality/ceilings.json has no number for $1"
}

# Print each offense line on stderr and refuse when there is any.
verdict() {
  local what="$1" offenses="$2"
  [ -s "$offenses" ] || { printf 'ratchet: %s holds\n' "$what"; return 0; }
  sed 's/^/  /' "$offenses" >&2
  refuse "$what: $(wc -l < "$offenses" | tr -d ' ') finding(s)"
}

# crap_unreadable <path>: each way <path> breaks the contract both
# complexity documents keep, the cargo-crap report and the committed
# baseline alike, one per line; nothing when it keeps it. The file is one
# JSON document, an object whose `entries` array is not empty. Each entry
# has a non-empty `file` and `function`, a whole `line` from 1, a finite
# `cyclomatic` from 1, a numeric `coverage` and a finite `crap`, and at 100%
# coverage its CRAP is its cyclomatic complexity (CC² × (1 − coverage)³ +
# CC). The file is slurped because `jq -e` exits by a file's last document
# while `--slurpfile` readers take the first, and every number is checked
# finite because jq types NaN as a number that no comparison holds for.
crap_unreadable() {
  jq -r -s '
    def finite: type == "number" and (isnan | not) and (isinfinite | not);
    def text: type == "string" and length > 0;
    def shown: if type == "number" and isnan then "NaN" else tojson end;
    def contract:
      if (.file | text | not) then "file \(.file | shown) is not a non-empty string"
      elif (.function | text | not) then "function \(.function | shown) is not a non-empty string"
      elif (.line | finite and . >= 1 and . == floor) | not then "line \(.line | shown) is not a whole number from 1"
      elif (.cyclomatic | finite and . >= 1) | not then "cyclomatic \(.cyclomatic | shown) is not a finite number from 1"
      elif (.coverage | type) != "number" then "coverage \(.coverage | shown) is not a number"
      elif (.crap | finite | not) then "crap \(.crap | shown) is not a finite number"
      elif .coverage == 100 and .crap != .cyclomatic
      then "crap \(.crap) is not its cyclomatic \(.cyclomatic) at 100% coverage"
      else empty end;
    if length != 1 then "\(length) JSON documents, not one"
    elif (.[0] | type) != "object" then "not a JSON object"
    elif (.[0].entries | type) != "array" or (.[0].entries | length) == 0 then "no entries: no function was measured"
    else .[0].entries | to_entries[] | .key as $i | .value
      | if type != "object" then "entry \($i): not an object" else contract | "entry \($i): \(.)" end
    end' "$1" 2> /dev/null || echo "not readable JSON"
}

# crap_readable <path> <what>: refuse <path> unless it keeps the contract.
crap_readable() {
  [ -f "$1" ] || refuse "no $2 at $1"
  crap_unreadable "$1" > "$scratch/unreadable"
  [ -s "$scratch/unreadable" ] || return 0
  sed 's/^/  /' "$scratch/unreadable" >&2
  refuse "the $2 at $1 is not one this check reads"
}

# How both complexity checks pair entries, the judge and `baselines`: the
# entries of one file and function name (cfg twins) are numbered in line
# order, `twin`, and the i-th twin of a key on one side is the i-th twin of
# that key on the other, found by `twin_key`.
crap_twins='
  def twins: [.entries[]] | group_by([.file, .function])
    | map(sort_by(.line) | to_entries | map(.value + {twin: .key})) | add // [];
  def twin_key: [.file, .function, .twin] | tojson;
  def by_twin: twins | map({key: twin_key, value: .}) | from_entries;'

crap_judge() {
  local report="$1" baseline="$2" cc
  crap_readable "$report" "cargo-crap report"
  crap_readable "$baseline" "complexity baseline"
  # A baseline entry below 100% coverage carries a CRAP inflated past its
  # complexity (CC squared plus CC with no coverage), which measure.sh writes
  # from a partial LCOV. Such a baseline was not measured at the gate, so it
  # is refused rather than read.
  jq -e -s 'all(.[0].entries[]; .coverage == 100)' "$baseline" > /dev/null ||
    refuse "the complexity baseline at $baseline holds an entry below 100% coverage, whose CRAP is not its complexity"
  cc="$(ceiling ccNewFunction)"
  # cargo-crap's pairing is not trusted for the allowance. It pairs a
  # function with a same-named baseline entry in another file: as `moved`
  # when its score did not change, and as `improved` or `regressed`, with
  # `previous_file`, when it did. Two files that share only a filename
  # (src/old/mod.rs, src/new/mod.rs) it pairs as one file, reporting
  # `unchanged` with no `previous_file`. So the allowance is read from the
  # committed baseline, by the entry's own file, name and twin number
  # (crap_twins, as `baselines` pairs them). A function with no baseline
  # entry at its own file and twin number is new, whatever its status: it
  # may reach only the ceiling, and one over it moves its baseline entry
  # with a ruling (quality/README.md). One with an entry may grow to the
  # ceiling or its baseline's cyclomatic complexity, whichever is higher:
  # the same field `baselines` guards, so a raise has one home. Matching is
  # not by line, so an edit above a function does not make it new. At the
  # gate's 100% coverage CRAP equals cyclomatic complexity, which the
  # contract holds, so anything less than 100% is refused.
  jq -r -n --argjson cc "$cc" --slurpfile report "$report" --slurpfile base "$baseline" "$crap_twins"'
    def known: IN("new", "regressed", "unchanged", "improved", "moved");
    ($base[0] | by_twin) as $was
    | $report[0]
    | if (.diagnostics.source_only.count | type) != "number" or (.diagnostics.lcov_only.count | type) != "number"
    then "the report carries no source and LCOV match counts"
    elif .diagnostics.source_only.count != 0 or .diagnostics.lcov_only.count != 0
    then "the scan and the LCOV disagree: \(.diagnostics.source_only.count) source file(s) with no coverage, \(.diagnostics.lcov_only.count) covered file(s) not scored"
    else twins[]
      | "\(.file):\(.line) \(.function)" as $at
      | $was[twin_key].cyclomatic as $old
      | if (.status | type) != "string" or (.status | known | not) then "\($at): status \(.status) is not one this check reads"
        elif .coverage != 100 then "\($at): \(.coverage)% covered, so CRAP is not cyclomatic complexity"
        elif $old == null then
          if .cyclomatic > $cc
          then "\($at): CC \(.cyclomatic) over \($cc), new: no baseline entry at this file\(if .twin > 0 then " for twin #\(.twin)" else "" end) (\(.status))"
          else empty end
        elif .cyclomatic > ([$old, $cc] | max) then "\($at): CC \(.cyclomatic) over its baseline \([$old, $cc] | max) (\(.status))"
        else empty end
    end' > "$scratch/crap.offenses" || refuse "the cargo-crap report is not readable JSON"
  verdict "cyclomatic complexity" "$scratch/crap.offenses"
}

crap() {
  local lcov="${1:-target/coverage/lcov.info}"
  [ -f "$lcov" ] || refuse "no LCOV at $lcov: run scripts/coverage-exact.sh first"
  [ -f "$out/crap-baseline.json" ] || refuse "no quality/crap-baseline.json"
  crap_report "$lcov" "$scratch/crap.json" --baseline "$out/crap-baseline.json"
  crap_judge "$scratch/crap.json" "$out/crap-baseline.json"
}

# parse_file_lines <file> <label> <noun> <dest>: the "<count> <path>" entries
# of a file-lines listing, as "<count> <path> <ceiling>" in <dest>. A file's
# ceiling follows its path, read with the gate's one test vocabulary
# (test_re), never the section it sits under. A line that is not an entry, an
# entry under the wrong section, or a listing with no entry at all is written
# to <dest>.offenses.
parse_file_lines() {
  local file="$1" label="$2" noun="$3" dest="$4" production test
  production="$(ceiling linesProductionFile)"
  test="$(ceiling linesTestFile)"
  : > "$dest.offenses"
  RE="$test_re" LABEL="$label" NOUN="$noun" BAD="$dest.offenses" \
    awk -v production="$production" -v test="$test" '
    BEGIN { re = ENVIRON["RE"]; bad = ENVIRON["BAD"] }
    /^# production$/ { section = "production"; next }
    /^# test$/ { section = "test"; next }
    /^#/ { next }
    !/^ *[0-9]+ [^ ]+$/ { printf "%s:%d is not \"<count> <path>\"\n", ENVIRON["LABEL"], FNR > bad; next }
    {
      class = ($2 ~ re) ? "test" : "production"
      if (section != class) {
        printf "%s:%d: %s is %s code, listed under %s\n", ENVIRON["LABEL"], FNR, $2, class,
          (section == "" ? "no section" : "# " section) > bad
        next
      }
      print $1, $2, (class == "test" ? test : production); n++
    }
    END { if (!n) printf "%s: no %s parsed\n", ENVIRON["LABEL"], ENVIRON["NOUN"] > bad }
  ' "$file" > "$dest"
}

files() {
  [ -s "$out/file-lines.txt" ] || refuse "quality/file-lines.txt is missing or empty"
  parse_file_lines "$out/file-lines.txt" quality/file-lines.txt "baseline entry" "$scratch/base-lines"
  file_lines > "$scratch/current.txt"
  parse_file_lines "$scratch/current.txt" "the measured tree" "Rust file" "$scratch/current-lines"
  cat "$scratch/base-lines.offenses" "$scratch/current-lines.offenses" > "$scratch/files.offenses"
  # A file may grow to its ceiling or its baseline, whichever is higher.
  awk 'FILENAME == ARGV[1] { base[$2] = $1; next }
    {
      allowed = ($2 in base && base[$2] > $3) ? base[$2] : $3
      if ($1 > allowed) printf "%s: %d lines, over %d\n", $2, $1, allowed
    }' "$scratch/base-lines" "$scratch/current-lines" >> "$scratch/files.offenses"
  verdict "file size" "$scratch/files.offenses"
}

clones() {
  local scope report failed=0
  for scope in prod tests data; do
    [ -s "$out/jscpd-baseline-$scope.json" ] || refuse "no quality/jscpd-baseline-$scope.json"
    if ! jscpd_scope "$scope" "$scratch/$scope" --baseline "$out/jscpd-baseline-$scope.json" \
      --fail-on-new-clones --fail-on-empty > /dev/null; then
      failed=1
    fi
    report="$scratch/$scope/jscpd-report.json"
    [ -f "$report" ] || refuse "jscpd wrote no report for $scope"
    [ -s "$report" ] || refuse "jscpd wrote an empty report for $scope"
    jq -e 'type == "object" and (.duplicates | type) == "array"
      and (.statistics.total.sources | type) == "number"' "$report" > /dev/null 2>&1 ||
      refuse "jscpd's report for $scope is not a report this check reads"
    jq -e '.statistics.total.sources > 0' "$report" > /dev/null ||
      refuse "jscpd read no file for $scope"
    jq -r --arg scope "$scope" '.duplicates[] | select(.isNew)
      | "\($scope): \(.lines) lines, \(.firstFile.name):\(.firstFile.start) and \(.secondFile.name):\(.secondFile.start)"' \
      "$scratch/$scope/jscpd-report.json" >> "$scratch/clones.offenses"
  done
  [ "$failed" = 0 ] || [ -s "$scratch/clones.offenses" ] || refuse "jscpd failed without naming a new clone (an empty scan?)"
  verdict "duplication" "$scratch/clones.offenses"
}

api() {
  local crate crates
  crates="$(api_crates)" || refuse "cargo metadata failed"
  [ -n "$crates" ] || refuse "no library crate to snapshot"
  : > "$scratch/api.offenses"
  for crate in $crates; do
    api_file "$crate" > "$scratch/$crate.txt" || refuse "cargo public-api failed for $crate"
    [ "$(wc -l < "$scratch/$crate.txt")" -gt 1 ] || refuse "cargo public-api printed nothing for $crate"
    if ! diff -u "$out/public-api/$crate.txt" "$scratch/$crate.txt" >> "$scratch/api.diff" 2>&1; then
      printf '%s: the public API differs from quality/public-api/%s.txt\n' "$crate" "$crate" >> "$scratch/api.offenses"
    fi
  done
  for snapshot in "$out"/public-api/*.txt; do
    crate="$(basename "$snapshot" .txt)"
    [ -f "$scratch/$crate.txt" ] || printf '%s: a snapshot for a crate that has no library\n' "$crate" >> "$scratch/api.offenses"
  done
  [ ! -s "$scratch/api.offenses" ] || cat "$scratch/api.diff" >&2
  verdict "public API" "$scratch/api.offenses"
}

# base_file <rev> <path> <dest>: the file at <rev>, or nothing when it is absent.
base_file() {
  if git cat-file -e "$1:$2" 2> /dev/null; then git show "$1:$2" > "$3"; else rm -f "$3"; fi
}

# pair <path>: <path> at <rev> into $scratch/base; true when both sides
# hold something. A baseline emptied on either side is malformed, and a
# removed one is recorded by raised_since itself.
pair() {
  base_file "$rev" "$1" "$scratch/base"
  [ -f "$scratch/base" ] && [ -e "$1" ] || return 1
  if [ ! -s "$scratch/base" ] || [ ! -s "$1" ]; then
    printf '%s: empty at %s or here\n' "$1" "$rev" >> "$scratch/malformed"
    return 1
  fi
}

# json_holds <path> <jq condition> <what>: refuse a JSON baseline, on either
# side, that does not have the shape its comparison reads.
json_holds() {
  local side
  for side in "$scratch/base" "$1"; do
    jq -e "$2" "$side" > /dev/null 2>&1 || {
      printf '%s: %s (%s)\n' "$1" "$3" "$([ "$side" = "$1" ] && echo here || echo "at $rev")" >> "$scratch/malformed"
      return 1
    }
  done
}

# crap_holds <path>: refuse a complexity baseline, on either side, that
# breaks the contract the judge reads (crap_unreadable).
crap_holds() {
  local side held=0
  for side in "$scratch/base" "$1"; do
    crap_unreadable "$side" > "$scratch/unreadable"
    [ -s "$scratch/unreadable" ] || continue
    held=1
    LABEL="$1" SIDE="$([ "$side" = "$1" ] && echo here || echo "at $rev")" awk '
      { printf "%s: %s (%s)\n", ENVIRON["LABEL"], $0, ENVIRON["SIDE"] }
    ' "$scratch/unreadable" >> "$scratch/malformed"
  done
  return "$held"
}

# listing_holds <path> <line regex> <what>: refuse a text baseline, on either
# side, holding a line that is neither a comment nor <what>.
listing_holds() {
  local side
  for side in "$scratch/base" "$1"; do
    WHAT="$3" LABEL="$1" RE="$2" SIDE="$([ "$side" = "$1" ] && echo here || echo "at $rev")" awk '
      /^#/ || !NF { next }
      $0 !~ ENVIRON["RE"] { printf "%s:%d is not %s (%s)\n", ENVIRON["LABEL"], FNR, ENVIRON["WHAT"], ENVIRON["SIDE"] }
    ' "$side" >> "$scratch/malformed"
  done
}

# too_many_lines_keyed <file>: "<path> <name> #<n> <lines>" for each entry of
# a too-many-lines listing, twins of one name in one file numbered in line
# order. A line that is not "<lines> <path>:<line> [<name>]" is malformed.
too_many_lines_keyed() {
  LABEL="$2" BAD="$scratch/malformed" awk '
    /^#/ || !NF { next }
    !/^ *[0-9]+ [^ ]+:[0-9]+( [A-Za-z0-9_]+)?$/ {
      printf "%s:%d is not \"<lines> <path>:<line> <name>\"\n", ENVIRON["LABEL"], FNR >> ENVIRON["BAD"]; next
    }
    {
      split($2, at, ":"); key = at[1] " " ($3 == "" ? "?" : $3)
      print key " #" (seen[key]++), $1
    }' "$1"
}

# The one table of everything under quality/, which `baselines` reads and the
# tests enumerate (`ratchet.sh listings`). Each row is a path pattern and its
# kind:
#   rule     a measuring rule, compared byte for byte (a change needs a Ruling)
#   doc      prose, not compared
#   listing  a baseline, with the counter that reads its entries and its
#            empty policy:
#              never       a tree always has entries, so zero is a failed
#                          measurement, here or at the base;
#              from-empty  zero is allowed only where the base was already
#                          empty (or absent).
#            A `budgets` listing holds ceilings that a gate of its own reads
#            (#342): the budget tests in crates/brokkr-runtime/tests/budgets.rs
#            and crates/brokkr-cli/tests/heap_*.rs, and scripts/binary-size.sh
#            in the release-binary job. Here, a ceiling that rose or is new is
#            raised; one that fell or went is a shrink.
# A listing whose head reads zero entries where the base had some is read as
# a measurement that failed, and no ruling passes it. A file under quality/
# that no row names is refused, so a new baseline cannot arrive unguarded.
quality_table() {
  cat << 'TABLE'
quality/README.md               doc
quality/mutants/README.md       doc
quality/ceilings.json           rule
quality/lib.sh                  rule
quality/measure.sh              rule
quality/quarantine.json         rule
quality/ratchet.sh              rule
quality/rs-lines.py             rule
quality/crap-baseline.json      listing crap-entries   never
quality/file-lines.txt          listing file-lines     never
quality/public-api/*.txt        listing public-items   never
quality/too-many-lines.txt      listing long-functions from-empty
quality/jscpd-baseline-*.json   listing fingerprints   from-empty
quality/suppressions.txt        listing suppressions   from-empty
quality/duplicate-skips.txt     listing skips          from-empty
quality/mutants/*.missed.txt    listing lines          from-empty
quality/binary-size.json        listing budgets        never
quality/crate-count.json        listing budgets        never
quality/heap-bytes.json         listing budgets        never
quality/prompt-bytes.json       listing budgets        never
TABLE
}

# classify <path>: the table row whose pattern matches <path>, without its
# pattern ("<kind> [<counter> <empty>]"), or nothing.
classify() {
  local pattern kind counter empty
  while read -r pattern kind counter empty; do
    # shellcheck disable=SC2053 # the pattern is a glob on purpose
    if [[ "$1" == $pattern ]]; then
      printf '%s%s%s\n' "$kind" "${counter:+ $counter}" "${empty:+ $empty}"
      return 0
    fi
  done < <(quality_table)
}

# entries <counter> <file>: how many entries <file> holds, or nothing when
# the counter cannot read it.
entries() {
  local pattern
  case "$1" in
    crap-entries) jq -e '.entries | length' "$2" 2> /dev/null; return 0 ;;
    fingerprints) jq -e '.fingerprints | length' "$2" 2> /dev/null; return 0 ;;
    budgets) jq -e '(.budgets // {}) | objects | [.[] | numbers] | length' "$2" 2> /dev/null; return 0 ;;
    file-lines) pattern='^ *[0-9]+ [^ ]+$' ;;
    long-functions) pattern='^ *[0-9]+ [^ ]+:[0-9]+( [A-Za-z0-9_]+)?$' ;;
    suppressions) pattern='^ *[0-9]+ (expect|allow) +[^ ]+$' ;;
    skips) pattern='^[A-Za-z0-9_-]+@[0-9][^ ]*$' ;;
    public-items | lines) pattern='^[^#[:space:]]' ;;
    *) return 0 ;;
  esac
  grep -cE "$pattern" "$2" || true
}

# every_quality_path <rev>: every file under quality/ here or at <rev>, once.
every_quality_path() {
  { find quality -type f; git ls-tree -r --name-only "$1" -- quality/; } | sort -u
}

# table_guard: every path under quality/ is in the table, and no listing's
# head reads zero entries where the base had some, or ever when its policy
# is never. Offenses go to $scratch/malformed.
table_guard() {
  local path row kind counter empty here was
  while IFS= read -r path; do
    row="$(classify "$path")"
    [ -n "$row" ] || { printf '%s: not in ratchet.sh'"'"'s table of baselines\n' "$path" >> "$scratch/malformed"; continue; }
    read -r kind counter empty <<< "$row"
    [ "$kind" = listing ] && [ -e "$path" ] || continue
    here="$(entries "$counter" "$path")"
    [ -n "$here" ] || { printf '%s: its entries cannot be counted (here)\n' "$path" >> "$scratch/malformed"; continue; }
    was=0
    base_file "$rev" "$path" "$scratch/base"
    [ -f "$scratch/base" ] && was="$(entries "$counter" "$scratch/base")"
    [ -n "$was" ] || { printf '%s: its entries cannot be counted (at %s)\n' "$path" "$rev" >> "$scratch/malformed"; continue; }
    if [ "$here" -eq 0 ] && { [ "$was" -gt 0 ] || [ "$empty" = never ]; }; then
      printf '%s: no entry parsed here, where %s had %s\n' "$path" "$rev" "$was" >> "$scratch/malformed"
    fi
  done < <(every_quality_path "$rev")
}

# listings: the table resolved against this tree, one file per line.
listings() {
  local path row
  while IFS= read -r path; do
    row="$(classify "$path")"
    printf '%s %s\n' "$path" "${row:-unknown}"
  done < <(find quality -type f | sort)
}

# Every raised baseline since <rev>, one line each, into $scratch/raised, and
# every baseline this check cannot read, into $scratch/malformed.
raised_since() {
  local cc scope path crate before after
  rev="$1"
  cc="$(ceiling ccNewFunction)"
  : > "$scratch/raised"
  : > "$scratch/malformed"
  table_guard
  # The measuring rules themselves: every rule row of the table.
  for path in $(quality_table | awk '$2 == "rule" { print $1 }'); do
    base_file "$rev" "$path" "$scratch/base"
    if [ -f "$scratch/base" ] && ! cmp -s "$scratch/base" "$path"; then
      printf '%s: the measuring rules changed\n' "$path" >> "$scratch/raised"
    fi
  done
  # Every baseline present at <rev> must still be here. A removed one is
  # recorded here, and skipped by the comparisons below.
  git ls-tree -r --name-only "$rev" -- quality/ | while IFS= read -r path; do
    [ -e "$path" ] || printf '%s: removed\n' "$path"
  done >> "$scratch/raised"
  # Complexity: a function over the ceiling that is new or grew, read by the
  # judge's contract and paired as the judge pairs it (crap_twins).
  if pair quality/crap-baseline.json && crap_holds quality/crap-baseline.json; then
    jq -r -n --argjson cc "$cc" --slurpfile base "$scratch/base" --slurpfile head "$out/crap-baseline.json" "$crap_twins"'
      ($base[0] | by_twin) as $b
      | $head[0] | twins[] | $b[twin_key].cyclomatic as $was
      | select(.cyclomatic > $cc and ($was // -1) < .cyclomatic)
      | "crap-baseline.json: \(.file) \(.function) #\(.twin) at CC \(.cyclomatic) (was \($was // "absent"))"' >> "$scratch/raised"
  fi
  # File size: a file over its ceiling that is new or grew, its ceiling
  # following its path.
  if pair quality/file-lines.txt; then
    parse_file_lines "$scratch/base" "file-lines.txt at $rev" "baseline entry" "$scratch/base-lines"
    parse_file_lines "$out/file-lines.txt" "file-lines.txt" "baseline entry" "$scratch/head-lines"
    cat "$scratch/base-lines.offenses" "$scratch/head-lines.offenses" >> "$scratch/malformed"
    awk 'FILENAME == ARGV[1] { base[$2] = $1; next }
      $1 > $3 && (!($2 in base) || $1 > base[$2]) {
        printf "file-lines.txt: %s at %d lines (was %s)\n", $2, $1, ($2 in base) ? base[$2] : "absent"
      }' "$scratch/base-lines" "$scratch/head-lines" >> "$scratch/raised"
  fi
  # Function length (#337's reference): an entry that is new or grew.
  if pair quality/too-many-lines.txt; then
    too_many_lines_keyed "$scratch/base" "too-many-lines.txt at $rev" > "$scratch/base-long"
    too_many_lines_keyed "$out/too-many-lines.txt" too-many-lines.txt > "$scratch/head-long"
    awk 'FILENAME == ARGV[1] { base[$1 " " $2 " " $3] = $4; next }
      {
        key = $1 " " $2 " " $3
        if (!(key in base) || $4 > base[key])
          printf "too-many-lines.txt: %s at %d lines (was %s)\n", key, $4, (key in base) ? base[key] : "absent"
      }' "$scratch/base-long" "$scratch/head-long" >> "$scratch/raised"
  fi
  # Duplication: any fingerprint not in the earlier baseline.
  for scope in prod tests data; do
    path="quality/jscpd-baseline-$scope.json"
    pair "$path" && json_holds "$path" '(.fingerprints | type) == "object"
      and all(.fingerprints[]; type == "number")' "no fingerprints object of counts" || continue
    jq -r -n --arg scope "$scope" --slurpfile base "$scratch/base" --slurpfile head "$path" '
      $head[0].fingerprints | to_entries[] | select(.value > ($base[0].fingerprints[.key] // 0))
      | "jscpd-baseline-\($scope).json: new clone \(.key)"' >> "$scratch/raised"
  done
  # Suppressions (#337): a lint's count that rose, per section and kind.
  if pair quality/suppressions.txt; then
    listing_holds quality/suppressions.txt '^ *[0-9]+ (expect|allow) +[^ ]+$' '"<count> <expect|allow> <lint>"'
    awk '
      /^# (production|test)$/ { section = substr($0, 3); next }
      /^#/ || !NF { next }
      FILENAME == ARGV[1] { base[section " " $2 " " $3] = $1; next }
      {
        key = section " " $2 " " $3; was = (key in base) ? base[key] : 0
        if ($1 > was) printf "suppressions.txt: %s at %d (was %d)\n", key, $1, was
      }' "$scratch/base" "$out/suppressions.txt" >> "$scratch/raised"
  fi
  # Duplicate crate versions (#337): a skip the earlier list did not hold.
  # An emptied list is a shrink, so this one list may be empty.
  base_file "$rev" quality/duplicate-skips.txt "$scratch/base"
  if [ -f "$scratch/base" ] && [ -f "$out/duplicate-skips.txt" ]; then
    listing_holds quality/duplicate-skips.txt '^[A-Za-z0-9_-]+@[0-9][^ ]*$' '"<crate>@<version>"'
    { grep -v '^#' "$out/duplicate-skips.txt" || true; } | { grep -vxF -f "$scratch/base" || true; } |
      sed 's/^/duplicate-skips.txt: new skip /' >> "$scratch/raised"
  fi
  # Mutation allow-lists (#289): a miss the earlier list did not name.
  for path in quality/mutants/*.missed.txt; do
    [ -e "$path" ] || continue
    base_file "$rev" "$path" "$scratch/base"
    [ -f "$scratch/base" ] || { [ -s "$path" ] && printf '%s: a new allow-list (was absent)\n' "$path" >> "$scratch/raised"; continue; }
    { grep -vxF -f "$scratch/base" "$path" || true; } | { grep -E '^[^#[:space:]]' || true; } |
      sed "s|^|$path: new miss |" >> "$scratch/raised"
  done
  # Budgets (#342): a ceiling that rose, or a new one, in a file whose gate
  # holds the tree to it. A file new since <rev> raises every ceiling in it.
  for path in $(quality_table | awk '$3 == "budgets" { print $1 }'); do
    [ -e "$path" ] || continue
    base_file "$rev" "$path" "$scratch/base"
    [ -f "$scratch/base" ] || printf '{"budgets": {}}\n' > "$scratch/base"
    json_holds "$path" '(.budgets | type) == "object"
      and all(.budgets[]; type == "number" and . >= 0 and . == floor)' "no budgets object of whole numbers" || continue
    jq -r -n --arg path "${path#quality/}" --slurpfile base "$scratch/base" --slurpfile head "$path" '
      $head[0].budgets | to_entries[] | select(.value > ($base[0].budgets[.key] // -1))
      | "\($path): \(.key) at \(.value) (was \($base[0].budgets[.key] // "absent"))"' >> "$scratch/raised"
  done
  # Public API: each crate's public items, and serde_json::Value in
  # brokkr-core's signatures (decision 0071 ruling 3). Every library crate
  # has public items, so a snapshot that lists none, on either side, is one
  # this check cannot read.
  for path in "$out"/public-api/*.txt; do
    [ -e "$path" ] || continue
    crate="$(basename "$path" .txt)"
    after="$(grep -vc '^#' "$path" || true)"
    [ "$after" -gt 0 ] || { printf '%s: no public item parsed (here)\n' "$path" >> "$scratch/malformed"; continue; }
    base_file "$rev" "$path" "$scratch/base"
    if [ ! -f "$scratch/base" ]; then
      printf 'public-api/%s.txt: %s public items (was absent)\n' "$crate" "$after" >> "$scratch/raised"
      continue
    fi
    pair "$path" || continue
    before="$(grep -vc '^#' "$scratch/base" || true)"
    [ "$before" -gt 0 ] || { printf '%s: no public item parsed (at %s)\n' "$path" "$rev" >> "$scratch/malformed"; continue; }
    [ "$after" -le "$before" ] ||
      printf 'public-api/%s.txt: %s public items (was %s)\n' "$crate" "$after" "$before" >> "$scratch/raised"
  done
  if pair quality/public-api/brokkr-core.txt; then
    before="$(grep -c 'serde_json::value::Value' "$scratch/base" || true)"
    after="$(grep -c 'serde_json::value::Value' "$out/public-api/brokkr-core.txt" || true)"
    [ "$after" -le "$before" ] ||
      printf 'public-api/brokkr-core.txt: %s items name serde_json::Value (was %s)\n' "$after" "$before" >> "$scratch/raised"
  fi
}

baselines() {
  rev="${1:-}"
  [ -n "$rev" ] || refuse "baselines needs the revision to compare with"
  git rev-parse --verify --quiet "$rev^{commit}" > /dev/null || refuse "cannot resolve $rev"
  raised_since "$rev"
  if [ -s "$scratch/malformed" ]; then
    sed 's/^/  /' "$scratch/malformed" >&2
    refuse "a baseline this check cannot read; no ruling passes it"
  fi
  if [ ! -s "$scratch/raised" ]; then
    printf 'ratchet: no baseline raised since %s\n' "$rev"
    return 0
  fi
  sed 's/^/  /' "$scratch/raised" >&2
  # A raised baseline passes only when the pull request names the ruling
  # that allowed it, on a line of its own: "Ruling: <where it was ruled>".
  # A web form sends the body with CRLF line ends, so each \r is dropped
  # first, and the ruling must name something that is not white space.
  local ruling
  ruling="$(printf '%s\n' "${PR_BODY:-}" | tr -d '\r' | grep -E '^Ruling:[[:space:]]+[^[:space:]]' | head -n 1 || true)"
  if [ -n "$ruling" ]; then
    printf 'ratchet: raised baselines allowed by: %s\n' "$ruling"
    return 0
  fi
  refuse "a baseline was raised or a measuring rule changed; name the ruling in the pull request as \"Ruling: <reference>\""
}

case "${1:-}" in
  crap) shift; crap "$@" ;;
  crap-judge) shift; crap_judge "${1:?crap-judge needs a report}" "${2:?crap-judge needs the baseline}" ;;
  files) files ;;
  clones) clones ;;
  api) api ;;
  baselines) shift; baselines "$@" ;;
  listings) listings ;;
  table) quality_table ;;
  *) refuse "usage: ratchet.sh crap [lcov] | crap-judge <report> <baseline> | files | clones | api | baselines <rev> | listings | table" ;;
esac
