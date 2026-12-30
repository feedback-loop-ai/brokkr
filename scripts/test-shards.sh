#!/usr/bin/env bash
# The workspace suite as shards (#633). This script runs the tests `cargo
# test --workspace` runs, each exactly once, as shards run one after
# another in plan order, each with its own output and its own exit status.
# With --parallel-heaps, only the three single-test heap binaries overlap;
# the other shards still run alone. Broader parallelism cost deadline-bound
# tests their margins on hosted runners (operator ruling 2026-10-11).
# The run fails when any shard fails, and only after every shard has run.
#
# The test jobs spread the shards over machines (operator ruling
# 2026-11-01): each shard names its machine in each system's layout, and a
# run whose BROKKR_TEST_MACHINE names one, `linux/<n>` or `macos/<n>`, runs
# that machine's shards alone, one after another as above, so a shard still
# never shares its runner. Unset, every shard runs, as a local run does. The
# variable is read once and unset, so no test a shard runs inherits it. Each
# system's machines are numbered from 1 with none left empty, which is
# checked before anything runs.
#
#   scripts/test-shards.sh test [--parallel-heaps]     the test jobs' suite, doctests included
#   scripts/test-shards.sh coverage <nightly> [--parallel-heaps]   the exact coverage gate's instrumented run
#   scripts/test-shards.sh coverage-build <nightly>   that run's build alone, for the gate's report
#   scripts/test-shards.sh plan test|coverage   the partition check and each shard's command
#   scripts/test-shards.sh machines test|coverage   each machine and the shards it runs
#
# Every shard selects workspace-wide (`--workspace --all-features`), never by
# package: Cargo unifies features over the selected packages, so a shard of
# one package would build, and test, another binary than the suite does.
# capability_broker's real-box tests are deadline-bound by design and must
# not share the runner with another heavy binary, so they are their own
# shards, the last; the shard before runs `it` with them skipped. A libtest
# `--skip F` and the filter `F` select complementary tests, so that split
# runs each of `it`'s tests exactly once. The broker's tests split once more
# the same way: `only:F skip:G` and `only:G`, where G extends F, so a test
# whose name holds G holds F too, and each runs in exactly one of the three.
# Its enabled suite splits again by submodule (2026-11-24): libtest runs a
# test whose name holds any one of a shard's filters, so `only:G1 only:G2`
# runs two submodules, and the suite's last shard, `only:G skip:G1 skip:G2
# ...`, runs every one the others leave, a new submodule included.
#
# Before anything runs, the shards are held to `cargo metadata`: every test
# target `cargo test --workspace` runs (every target with `test = true`,
# and in the test mode every library's doctests) is selected by shards
# whose filters run each of its tests exactly once, as the partition check
# below reads them: one shard with no filter, or several whose `only:` and
# `skip:` texts split its tests. A target no shard selects, a test two
# shards would run, a selector that names no target, a shard that runs a
# target the suite does not, and a selector the plan cannot read are each
# refused by name. Every shard's output is ruled on as scripts/run-it-tests.sh
# rules on a run's: a shard that prints a `test result:` summary the
# grammar cannot read, or none at all, is refused, and so is a filtered
# shard whose run shows no executed test, since its filter matches nothing
# (#543). A shard's command runs in the foreground under
# scripts/shard-runner.py, which owns its output and process group: it copies
# every output byte unchanged, reads the group's process table, and gives
# every `deps` executable and `rustdoc` run with the --test flag it finds a
# clock from that process's first sight to the bound, judging it after
# argv's own exit too through the settle window, whose survivors are
# unproven; no line a test prints can move it.
# The runner's one-line status is read after it ends: `exit <code>` is the
# shard's exit, `bound` fails it by the name in the bound record, and
# `unproven <reason>` or no status file at all is a lost shard, whose logs
# are kept and whose later shards are never started, since its command may
# still be running. The
# group is only shown ended by a process-table read that succeeds and finds
# none, so a failed read also keeps the logs and starts no later shard. A
# shard that merely fails stops nothing:
# every later shard still runs, as `--no-fail-fast` would. The threat model is
# the operator's of 2026-09-26: realistic accidental misuse is caught, and
# what cannot be read is refused.
set -euo pipefail

# The per-binary bound, in seconds: a test binary that runs past it is
# named, its shard's process group is ended, and the run fails. The slowest
# binary measured is capability_broker's enabled suite on a slow hosted
# Linux runner: 1,186 s and 1,708 s on #1027's runs, and 82 of its 98 tests
# done when a 1,800 s bound ended it in the merge queue (2026-11-08), so
# about 2,200 s whole; under coverage it took 1,156 s to 1,723 s. Its shard
# starts about three minutes into its machine's 45-minute job, so 2,400 s
# lets it finish and still names a hang before the job's own timeout. A
# shard that merely fails still stops nothing (below).
BINARY_BOUND_SECONDS=2400

refuse() {
  printf 'test shards: %s\n' "$1" >&2
  exit 1
}

usage() {
  printf 'test shards: usage: %s test [--parallel-heaps] | coverage <nightly> [--parallel-heaps] | coverage-build <nightly> | plan test|coverage | machines test|coverage\n' "$0" >&2
  exit 2
}

# The shards, in the order they run, each with its machine on Linux's test
# machines, on Linux's coverage machines and on macOS. A selector is `lib`
# (every library's unit tests), `bin:<name>`, `test:<name>` or `doc` (every
# library's doctests, alone in its shard); `skip:<filter>` and
# `only:<filter>` pass libtest a skip or a filter. A shard's filters are
# `only:`s alone, which libtest runs a test for holding any one of, `skip:`s
# alone, or one `only:F` and `skip:`s that each extend F.
# Hosted runners took about 11, 3, 1, 4, 13, 0 and 20 minutes (the
# broker's two together) for them on Linux, half as long again under
# coverage, and 9, 8, 3, 19 (the two heap shards together), 0 and 0 on
# macOS, where the broker's boundary proofs skip (2026-11-01). By 2026-11-02
# macOS's libraries took 27 minutes and its `it` binaries 10, so macos/1
# reached its 45-minute limit; the `it` binaries and the heap measurements
# moved to a third macOS machine (operator ruling 2026-11-03). On 2026-11-03 a
# slow runner took macos/2's three heap views 1,124, 875 and 264 s, past its
# limit, so the run and seat views moved to a fourth (operator ruling
# 2026-11-04). On 2026-11-11 macos/1's libraries took 2,390 s, 1,480 of
# them brokkr-cli's, three quarters of whose test time is run_pages's
# large-journal reads, and two merge-queue runs that day ran past its
# 45-minute limit while macos/2 to 4 took 15 to 18 minutes. The operator
# ruled the macOS limit 60 and the layout rebalanced (2026-11-11): the
# libraries' run_pages tests are their own shard, on macos/2 with the heap
# measurements; the fleet heap view joins the it binaries on macos/3; and
# the other own-process binaries join the run and seat views on macos/4.
# A libtest filter is a substring of a test's whole path, so `run_pages::`
# selects the tests under brokkr-cli's run_pages module and no other
# library's. On Linux the run_pages shard runs on linux/5, before the
# broker's skipped suite, since exact coverage on linux/1 reached its own
# 45-minute limit too (41.5 minutes in #1051's pull-request run, cancelled
# at 45.0 in merge-queue run 43093798270) while linux/5 took about 14. The
# broker's enabled suite is Linux's alone (`#![cfg(target_os = "linux")]`), so macOS
# never runs its shards, whose filters would match nothing there.
#
# On 2026-11-23 (#1295, pull-request run 45106858213 and merge-queue run
# 45121257648) the slowest machines took 34 minutes on Linux, 39 under
# coverage and 37 on macOS, each about 3 to 4 of them checkout, cache and
# build. In seconds, Linux, coverage and macOS: the broker's enabled suite
# 1,803, 1,753 and none; the run and seat heap views 1,337, 1,622 and
# 1,323; the fleet heap view 367, 511 and 541; the libraries, run_pages
# skipped, 1,015, 1,014 and 1,744; run_pages 204, 378 and 385; the broker's
# skipped suite 501, 759 and macos/1's few minutes; the it binaries 303,
# 318 and 748; the heap measurements 70, 90 and 212; the other own-process
# binaries 357, 459 and 417; the doctests 3. The operator ruled more
# machines (2026-11-23), and #1295's third part aims at most about 8 on
# Linux, 8 for coverage and 5 on macOS, GitHub's cap there, whose shards
# sum at most about 14, 15 and 18 minutes; the heavy shards split along
# libtest's own seams (2026-11-24). Measured on a workstation,
# the libraries' wall time was brokkr-cli's (537 of 859 s), and that was
# one test's, fleet::kept_tests's a_refresh_reads_what_landed_since_the_last
# _one_and_not_the_journal (525 s), so fleet::kept_tests is its own shard:
# cargo cannot select one package's library without building it with other
# features. The run view took 671 s to the seat view's 346, so they are
# two shards. The run view's tests hold one lock, so its wall time is
# their sum: run one at a time on the workstation (2026-11-24) its seven
# took 606 s, its run level's and detail pane's 302 of them and the other
# five 304, so it splits in two by those two tests' names. The broker's
# enabled suite runs its tests one at a time too, so its parts sum their
# tests, split here by count: reach and sites hold 16 of its 98, windows
# 19, matrix, bounds and dispatch 19, and the rest 44. Coverage gets its
# own column, since its run_pages, skipped broker and heap shards grow by
# half or more where the rest do not.
#
# Placed first from those shares, #1320's pull-request run 45330356690
# (2026-11-24) took 35.7 minutes: macos/3 35.5, linux/2 29.8 and
# coverage's linux/5 25.0, the rest of the libraries far over its share.
# Its shards, in seconds, Linux, coverage and macOS: the rest of the
# libraries 974, 802 and 1,115 (brokkr-protocol's 422 of Linux's);
# fleet::kept_tests 411, 821 and 617; run_pages 199, 381 and 399; the it
# binaries 306, 258 and 890; the heap measurements 80, 71 and 169; the
# own-process binaries 421, 437 and 478; the fleet view 530, 512 and 594;
# the run view's first half 383, 261 and 640, its rest 367, 458 and 484;
# the seat view 586, 334 and 494; the doctests 4, none and 6; the broker's
# enabled parts 201, 325, 216 and 902 on Linux, 325, 227, 148 and 865
# under coverage; its skipped suite 525, 384 and 8. Placed again from
# those, by hand, the machines' shard sums are, in seconds:
#   linux 974, 906, 953, 913, 936, 746, 602 and 400
#   coverage 865, 821, 802, 846, 839, 821, 813 and 477
#   macos 1,298, 1,289, 1,118, 1,101 and 1,088
# so the slowest machines should take about 21, 19 and 28 minutes whole,
# each machine's checkout, cache and build about 4 to 6 of them, and the
# coverage gate's 5 follow its machines. The rest of the libraries is
# Linux's floor and macOS's, the broker's enabled rest coverage's: only a
# finer split of those moves them.
shard_name=()
shard_linux=()
shard_coverage=()
shard_macos=()
shard_selectors=()
shard() {
  shard_name+=("$1")
  shard_linux+=("$2")
  shard_coverage+=("$3")
  shard_macos+=("$4")
  shift 4
  shard_selectors+=("$*")
}
shard 'every library, run_pages, fleet::kept_tests and hands::git::tests skipped' 1 3 1 lib skip:run_pages:: skip:fleet::kept_tests:: skip:hands::git::tests:: skip:direction_box_tests::
shard "the libraries' run_pages tests" 8 5 5 lib only:run_pages::
shard "the libraries' fleet::kept_tests tests" 5 2 4 lib only:fleet::kept_tests::
shard "the libraries' hands::git::tests sweep and census tests" 8 2 5 lib only:hands::git::tests::sweep:: only:hands::git::tests::census::
shard "the libraries' other hands::git::tests tests" 2 1 4 lib only:hands::git::tests:: skip:hands::git::tests::sweep:: skip:hands::git::tests::census::
shard "the it binaries, capability_broker and heavy suites skipped" 7 8 2 test:it skip:capability_broker:: skip:machine_proof:: skip:hands:: skip:store_ports_cli:: skip:init_doctor:: skip:init_stacks:: skip:writer_lease::
shard "the it binaries' heavy suites" 6 6 3 test:it only:machine_proof:: only:hands:: only:store_ports_cli:: only:init_doctor:: only:init_stacks:: only:writer_lease::
shard 'the heap measurements' 7 8 1 test:heap_claude test:heap_codex test:heap_dsh test:heap_agy
shard 'the other own-process binaries' 6 6 3 bin:brokkr test:driver_conformance test:transcript_surfaces \
  test:hands_exits test:secret_drop test:capability_launch test:operated_repo test:queued_launch test:snapshot_env \
  test:seatbelt_lifetime_probe test:summary_heap test:heap_open test:heap_costs test:heap_pi test:heap_opencode test:heap_muse
shard 'the fleet heap view' 4 4 5 test:heap_fleet
shard "the run heap view's run level and detail pane" 4 7 3 test:heap_run_view \
  only:the_console_s_run_level_holds_its_trail_and_no_checkpoint \
  only:the_detail_pane_holds_a_window_however_deep_the_scroll
shard 'the rest of the run heap view' 3 5 4 test:heap_run_view \
  skip:the_console_s_run_level_holds_its_trail_and_no_checkpoint \
  skip:the_detail_pane_holds_a_window_however_deep_the_scroll
shard 'the seat heap view' 3 4 5 test:heap_seat_view
shard 'the doctests' 2 - 1 doc
shard "capability_broker's enabled suite, its first part, alone" 8 7 - test:it \
  only:capability_broker::enabled::reach:: only:capability_broker::enabled::sites::
shard "capability_broker's enabled suite, its second part, alone" 6 7 - test:it \
  only:capability_broker::enabled::windows::
shard "capability_broker's enabled suite, its third part, alone" 7 8 - test:it \
  only:capability_broker::enabled::matrix:: only:capability_broker::enabled::bounds:: \
  only:capability_broker::enabled::dispatch::
shard "capability_broker's enabled suite, the rest of it, alone" 2 1 - test:it only:capability_broker::enabled:: \
  skip:capability_broker::enabled::reach:: skip:capability_broker::enabled::sites:: \
  skip:capability_broker::enabled::windows:: skip:capability_broker::enabled::matrix:: \
  skip:capability_broker::enabled::bounds:: skip:capability_broker::enabled::dispatch::
shard "capability_broker, its enabled suite skipped, alone" 5 6 1 test:it only:capability_broker:: skip:capability_broker::enabled::
shard "the libraries' direction_box_tests tests" 4 5 - lib only:direction_box_tests::

# The machine this run is, read once and unset (above).
machine="${BROKKR_TEST_MACHINE:-}"
unset BROKKR_TEST_MACHINE
# The per-binary bound, read once and unset so no shard inherits it; the
# tests set it below 1,800 to prove a hang without waiting half an hour. A
# value that is not a whole number above 0 refuses by name.
bound="${BROKKR_TEST_SHARD_BOUND_SECONDS:-$BINARY_BOUND_SECONDS}"
unset BROKKR_TEST_SHARD_BOUND_SECONDS
[[ "$bound" =~ ^[1-9][0-9]*$ ]] ||
  refuse "BROKKR_TEST_SHARD_BOUND_SECONDS '$bound' is not a whole number of seconds above 0"

parallel_heaps=false
if [ "$#" -gt 0 ] && [ "${!#}" = --parallel-heaps ]; then
  parallel_heaps=true
  set -- "${@:1:$(($# - 1))}"
fi
mode="${1:-}"
case "$mode" in
  test)
    [ "$#" -eq 1 ] || usage
    prefix=(cargo test --workspace --all-features --locked --no-fail-fast)
    doctests=true
    ;;
  coverage | coverage-build)
    [ "$#" -eq 2 ] || usage
    [ "$mode" = coverage ] || ! "$parallel_heaps" || usage
    [[ "$2" =~ ^nightly-[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] || refuse "the coverage toolchain '$2' is not nightly-YYYY-MM-DD"
    # cargo-llvm-cov runs no doctests unless asked, and the gate never asks.
    # `--no-fail-fast` runs a shard's every binary past a failing one, as
    # the test mode does; the shard still exits non-zero.
    prefix=(cargo "+$2" llvm-cov --no-report --workspace --all-features --locked --branch --no-fail-fast)
    doctests=false
    ;;
  plan | machines)
    ! "$parallel_heaps" || usage
    [ "$#" -eq 2 ] || usage
    case "$2" in
      test) doctests=true ;;
      coverage) doctests=false ;;
      *) usage ;;
    esac
    prefix=()
    ;;
  *) usage ;;
esac

# The shards this mode runs: the coverage mode has no doctests to run.
planned=()
for index in "${!shard_name[@]}"; do
  if [ "${shard_selectors[$index]}" = doc ] && ! "$doctests"; then continue; fi
  planned+=("$index")
done

# The machine shard $2 runs on in system $1's layout: on Linux the test
# machines' or, in the modes that measure coverage, the coverage machines'.
machine_of() {
  case "$1" in
    linux)
      if "$doctests"; then printf '%s' "${shard_linux[$2]}"; else printf '%s' "${shard_coverage[$2]}"; fi
      ;;
    macos) printf '%s' "${shard_macos[$2]}" ;;
  esac
}
# Each system's layout over the shards this mode plans: every machine is a
# number from 1, or `-` for a shard whose tests that system never compiles,
# and the machines run from 1 with none left empty, so a machine the test
# job lists runs something and no shard waits on a machine no job is.
for system in linux macos; do
  highest=0
  used=' '
  for index in "${planned[@]}"; do
    number="$(machine_of "$system" "$index")"
    if [ "$number" = - ]; then continue; fi
    [[ "$number" =~ ^[1-9][0-9]?$ ]] ||
      refuse "${shard_name[$index]} names the $system machine '$number', which is not a number from 1"
    used+="$number "
    if [ "$number" -gt "$highest" ]; then highest="$number"; fi
  done
  for ((number = 1; number <= highest; number++)); do
    [[ "$used" == *" $number "* ]] || refuse "the $system layout leaves machine $number with no shard"
  done
done
# The shards this run runs: the named machine's, or every planned one this
# host's system compiles. The report's build is every machine's, so it
# names none.
if [ "$mode" = coverage-build ] && [ -n "$machine" ]; then
  refuse "coverage-build builds for the gate's report, and BROKKR_TEST_MACHINE names $machine"
fi
case "$(uname -s)" in
  Linux) host=linux ;;
  Darwin) host=macos ;;
  *) host='' ;;
esac
running=()
for index in "${planned[@]}"; do
  if [ -z "$host" ] || [ "$(machine_of "$host" "$index")" != - ]; then running+=("$index"); fi
done
if [ -n "$machine" ]; then
  [[ "$machine" =~ ^(linux|macos)/([1-9][0-9]?)$ ]] ||
    refuse "BROKKR_TEST_MACHINE '$machine' is not linux/<n> or macos/<n>"
  system="${BASH_REMATCH[1]}" number="${BASH_REMATCH[2]}"
  running=()
  for index in "${planned[@]}"; do
    if [ "$(machine_of "$system" "$index")" = "$number" ]; then running+=("$index"); fi
  done
  [ "${#running[@]}" -gt 0 ] || refuse "BROKKR_TEST_MACHINE names $machine, which runs no shard"
fi

for tool in jq cargo python3; do
  command -v "$tool" >/dev/null 2>&1 ||
    refuse "$tool is required to hold the shards to the workspace and run them"
done
cd "$(git rev-parse --show-toplevel)"

# The partition check, read from Cargo's own typed account of the targets.
# A test runs in a shard when one of the shard's `only:` texts, if it has
# any, is in its name and none of its `skip:` texts is. Which shards run a
# test so turns only on which of its target's filter texts its name holds,
# and a name holds every text that a text it holds holds. Where no test
# name holds two texts neither of which holds the other, as a module path
# holds one chain of modules, each test is represented by the longest text
# its name holds, or by "" where it holds none, and each of those must run
# in exactly one shard.
plan_lines=()
for index in "${planned[@]}"; do
  plan_lines+=("${shard_name[$index]}	${shard_selectors[$index]}")
done
# jq evaluates its filter once for each JSON value it reads, so output that
# holds no value would pass every check below without reading a target:
# the read is refused unless it is exactly one object with a packages array.
metadata="$(cargo metadata --format-version 1 --no-deps --locked)" \
  || refuse 'cargo metadata could not be read'
jq -s -e 'length == 1 and (.[0] | type == "object" and (.packages | type) == "array")' \
  >/dev/null 2>&1 <<<"$metadata" || refuse 'cargo metadata could not be read'
problems="$(jq -r --argjson doctests "$doctests" '
  def kind: .kind as $kinds
    | if ($kinds | any(. == "lib" or . == "rlib" or . == "dylib" or . == "cdylib"
                         or . == "staticlib" or . == "proc-macro")) then "lib"
      elif ($kinds | any(. == "bin" or . == "test" or . == "example" or . == "bench"))
      then ($kinds | map(select(. == "bin" or . == "test" or . == "example" or . == "bench")) | first)
      else ($kinds | join(",")) end;
  [.packages[] | .name as $package | .targets[]
    | {package: $package, kind: kind, name, test, doctest}] as $targets
  | ([$targets[] | select(.test) | "\(.package) \(.kind) \(.name)"]
     + if $doctests then [$targets[] | select(.kind == "lib" and .doctest) | "\(.package) doc \(.name)"]
       else [] end) as $suite
  | [$ARGS.positional[] | split("\t") | {shard: .[0], words: (.[1] | split(" "))}] as $shards
  | def text: sub("^(skip|only):"; "");
  [$shards[] | .shard as $shard
      | ([.words[] | select(startswith("skip:") or startswith("only:"))]) as $filters
      | ([$filters[] | select(startswith("only:")) | text]) as $only
      | ([$filters[] | select(startswith("skip:")) | text]) as $skip
      | (if ($filters | length) < 2 then empty
         elif ($skip | length) == 0 or ($only | length) == 0 then empty
         elif ($only | length) == 1 and ($filters[0] | startswith("only:"))
              and ($skip | all(startswith($only[0]) and . != $only[0]))
         then empty
         else "\($shard): more than one filter: \($filters | join(" "))" end),
        (.words[] | select((startswith("skip:") or startswith("only:")) | not) as $word
          | ($word | capture("^(?<kind>bin|test):(?<name>[A-Za-z0-9_-]+)$") // null) as $named
          | if $word == "lib" or $word == "doc" or $named != null then empty
            else "\($shard): a selector the plan cannot read: \($word)" end)]
    as $unread
  | [$shards[] | .shard as $shard
      | ([.words[] | select(startswith("skip:") or startswith("only:"))]) as $filters
      | ($filters | join(" ") | if . == "" then "none" else . end) as $filter
      | ([$filters[] | select(startswith("only:")) | text]) as $only
      | ([$filters[] | select(startswith("skip:")) | text]) as $skip
      | .words[] | select((startswith("skip:") or startswith("only:")) | not) as $word
      | ($word | capture("^(?<kind>bin|test):(?<name>.*)$") // null) as $named
      | [if $word == "lib" then $targets[] | select(.kind == "lib") | "\(.package) lib \(.name)"
         elif $word == "doc" then $targets[] | select(.kind == "lib" and .doctest) | "\(.package) doc \(.name)"
         elif $named != null then $targets[] | select(.kind == $named.kind and .name == $named.name)
           | "\(.package) \(.kind) \(.name)"
         else empty end] as $units
      | {shard: $shard, word: $word, filter: $filter, only: $only, skip: $skip} as $run
      | if ($units | length) == 0 then $run + {unit: null}
        else $units[] | $run + {unit: .} end]
    as $selected
  | $unread[],
    ($selected[] | select(.unit == null and (.word | test("^(lib|doc|(bin|test):[A-Za-z0-9_-]+)$")))
      | "\(.shard): \(.word) selects no target"),
    ($selected[] | select(.unit != null) | .unit as $unit | select($suite | index($unit) | not)
      | "\(.shard) runs \($unit), which cargo test --workspace does not"),
    # Each test as the longest filter text its name holds, or "" (above).
    ($suite[] as $unit
      | [$selected[] | select(.unit == $unit)] as $runs
      | if ($runs | length) == 0 then "no shard runs \($unit)"
        elif ([""] + [$runs[] | (.only + .skip)[]] | unique) as $names
             | all($names[]; . as $name
                 | [$runs[] | select((.only == [] or any(.only[]; . as $text | $name | contains($text)))
                                     and all(.skip[]; . as $text | $name | contains($text) | not))]
                 | length == 1)
        then empty
        else "\($unit) does not run exactly once: \($runs | map("\(.shard) (\(.filter))") | join(", "))"
        end)
' --args "${plan_lines[@]}" <<<"$metadata")" || refuse 'cargo metadata could not be read'
if [ -n "$problems" ]; then
  printf '%s\n' "$problems" >&2
  refuse 'the shards are not the whole suite, each test exactly once'
fi

# One shard's whole command, into `argv`.
argv_of() {
  local word libtest=()
  argv=(${prefix[@]+"${prefix[@]}"})
  for word in ${shard_selectors[$1]}; do
    case "$word" in
      lib) argv+=(--lib) ;;
      doc) argv+=(--doc) ;;
      # `bin:<name>` passes `--bin <name>`, `test:<name>` the test target.
      bin:* | test:*) argv+=("--${word%%:*}" "${word#*:}") ;;
      skip:*) libtest+=(--skip "${word#skip:}") ;;
      only:*) libtest+=("${word#only:}") ;;
    esac
  done
  if [ "${#libtest[@]}" -gt 0 ]; then argv+=(-- "${libtest[@]}"); fi
}

if [ "$mode" = plan ]; then
  for index in "${planned[@]}"; do
    argv_of "$index"
    printf '%s:%s\n' "${shard_name[$index]}" "$(printf ' %s' "${argv[@]}")"
  done
  exit 0
fi
if [ "$mode" = machines ]; then
  for system in linux macos; do
    number=1
    while :; do
      names=''
      for index in "${planned[@]}"; do
        if [ "$(machine_of "$system" "$index")" = "$number" ]; then
          names+="${names:+ | }${shard_name[$index]}"
        fi
      done
      [ -n "$names" ] || break
      printf '%s/%s: %s\n' "$system" "$number" "$names"
      number=$((number + 1))
    done
  done
  exit 0
fi
if [ -n "$machine" ]; then
  printf 'test shards: machine %s runs %s of the %s shards\n' "$machine" "${#running[@]}" "${#planned[@]}"
fi

# Every test binary is built once, before any shard runs, so a compile
# error is reported once and no shard's tests, some of them bound to a
# wall-clock deadline, run beside a build. cargo-llvm-cov cannot build
# without running, so the coverage mode runs every binary once with
# libtest's `--list`, which executes no test and runs no workspace code
# before `main`, so it adds no count to the report.
if [ "$mode" = test ]; then
  "${prefix[@]}" --no-run
else
  "${prefix[@]}" -- --list >/dev/null
fi
# The gate's report builds what every machine measured, and runs no shard.
if [ "$mode" = coverage-build ]; then exit 0; fi

# The protected system set the broker's boundary proofs read, prepared in
# the background while the build ran (#647): where setup-bubblewrap's
# `protect-system-tree: background` named its directory in
# BROKKR_SYSTEM_SET, no shard starts until the preparation's `status` there
# records exit 0. A directory that is not there, a status that does not
# arrive within BROKKR_SYSTEM_SET_WAIT_SECONDS (600 unless set), one that
# cannot be read and a non-zero exit are each refused with its log printed:
# the set may be half protected. Where nothing names a set, nothing waits.
# An exit status and its seconds as a runner records them: the status is
# what `$?` can be, 0 to 255 written plainly, so a record outside that is
# refused as unreadable, never compared as a number a shell cannot hold.
exit_status_re='^(0|[1-9][0-9]?|1[0-9]{2}|2[0-4][0-9]|25[0-5]) [0-9]+$'
# The record in the file $1, into `record`, or '' where the file is not
# exactly one record and its newline, byte for byte. Bash drops a NUL from
# what it reads, with a warning, and strips every trailing newline, so the
# file is compared whole with the record read from it; a file that cannot
# be read is never read, since a failed redirection would end the script
# before any refusal.
read_record() {
  record=''
  if [ -r "$1" ] && { record="$(<"$1")"; } 2>/dev/null && [[ "$record" =~ $exit_status_re ]] &&
    printf '%s\n' "$record" | cmp -s - "$1"; then
    return
  fi
  record=''
}
await_system_set() {
  local dir="$1" limit="${BROKKR_SYSTEM_SET_WAIT_SECONDS:-600}" started="$SECONDS"
  local record='' status='' seconds='' refusal=''
  if ! [[ "$limit" =~ ^[0-9]+$ ]]; then
    printf '\n==> the protected system set: not awaited\n'
    if [ -f "$dir/log" ]; then cat "$dir/log"; fi
    refuse "BROKKR_SYSTEM_SET_WAIT_SECONDS '$limit' is not a number of seconds"
  fi
  [ -d "$dir" ] || refuse "the protected system set's directory $dir is not there, so its preparation was never started"
  while [ ! -e "$dir/status" ] && [ "$((SECONDS - started))" -lt "$limit" ]; do sleep 1; done
  # The whole record is read, a line it does not end with included: a
  # second record or any other byte refuses as unreadable.
  read_record "$dir/status"
  if [ ! -e "$dir/status" ]; then
    refusal="recorded no exit status within ${limit}s"
  elif [ -z "$record" ]; then
    refusal='recorded an exit status the guard cannot read'
  else
    status="${record%% *}" seconds="${record#* }"
    [ "$status" = 0 ] || refusal="failed with exit $status after ${seconds}s"
  fi
  printf '\n==> the protected system set: %s\n' "${refusal:-exit 0 after ${seconds}s, awaited for $((SECONDS - started))s}"
  if [ -f "$dir/log" ]; then cat "$dir/log"; fi
  [ -z "$refusal" ] || refuse "the protected system set's preparation $refusal, so the boundary proofs would read a set it may have left half protected"
}
if [ -n "${BROKKR_SYSTEM_SET:-}" ]; then await_system_set "$BROKKR_SYSTEM_SET"; fi

# shellcheck source=scripts/test-summary.sh
source scripts/test-summary.sh

# Why the output $1 of the shard $2 refuses it, or nothing: as
# scripts/run-it-tests.sh refuses a run, a summary the grammar cannot read
# anywhere, or no summary at all; and a filtered shard whose summaries show
# no test executed. A shard runs many binaries, and one a filter leaves
# empty prints a summary of none, so one executed test is enough.
summary_refusal() {
  summaries_read "$1"
  if [ "$unread" -eq 1 ]; then
    printf 'printed a test result: summary the guard cannot read, so no test is shown to have run'
  elif [ "$summaries" -eq 0 ]; then
    printf 'printed no test result: summary, so no test is shown to have run'
  elif [[ " ${shard_selectors[$2]}" == *" skip:"* || " ${shard_selectors[$2]}" == *" only:"* ]] &&
    [ "$executed" -eq 0 ]; then
    printf 'executed no test, so its filter matches none'
  fi
}

work="$(mktemp -d "${TMPDIR:-/tmp}/brokkr-test-shards.XXXXXX")"
# The logs are removed on exit only once every shard's runner has been
# reaped and each recorded its status: a runner that died first may leave
# its command still writing, and a run cut short leaves a runner going.
settled=false
trap 'if "$settled"; then rm -rf "$work"; fi' EXIT

failed=()
quarantine_logs=()
quarantine_indices=()
shard_status=()
shard_seconds=()
shard_bound_name=()
shard_bound_seconds=()
lost=false

# The one line in the file $1 and its newline, byte for byte, into `line`,
# or '' where the file is not exactly one line and its newline. Bash drops
# a NUL and strips every trailing newline from what it reads, so the file is
# compared whole with the record read from it.
read_line() {
  line=''
  [ -r "$1" ] || return 0
  local record=''
  { record="$(<"$1")"; } 2>/dev/null || return 0
  [[ "$record" == *$'\n'* ]] && return 0
  printf '%s\n' "$record" | cmp -s - "$1" || return 0
  line="$record"
}

# The runner's one-line status in the file $1, into `status_kind`,
# `status_code` and `status_reason`: `exit <code>`, `bound`, or
# `unproven <reason>`. Anything else, including no file, is `none`.
read_status() {
  status_kind=none
  status_code=''
  status_reason=''
  read_line "$1"
  [ -n "$line" ] || return 0
  case "$line" in
    exit\ *)
      status_code="${line#exit }"
      [[ "$status_code" =~ ^(0|[1-9][0-9]?|1[0-9]{2}|2[0-4][0-9]|25[0-5])$ ]] || return 0
      status_kind='exit'
      ;;
    bound) status_kind=bound ;;
    unproven\ ?*) status_kind=unproven status_reason="${line#unproven }" ;;
  esac
}

# The bound record in the file $1, into `bound_name` and `bound_seconds`,
# or empty where the file is not a name line and a seconds line. The name
# comes first, so a doctest's `Doc-tests <crate>` keeps its space whole.
read_bound() {
  bound_name=''
  bound_seconds=''
  local file="$1" record='' name='' seconds=''
  [ -r "$file" ] || return 0
  record="$(<"$file")" || return 0
  [[ "$record" == *$'\n'* ]] || return 0
  name="${record%%$'\n'*}"
  seconds="${record#*$'\n'}"
  [[ -n "$name" && "$seconds" != *$'\n'* && "$seconds" =~ ^[1-9][0-9]*$ ]] || return 0
  bound_name="$name"
  bound_seconds="$seconds"
}

# The reason a later shard is not started, set when a shard is lost.
lost_reason='an earlier runner recorded no exit status'
# Records the shard $1 lost for `reason`, with status `kind`, prints the
# shard's log and adds `failure` to the run's failures. The logs are kept
# and no later shard starts.
lose_shard() {
  local index="$1" kind="$2" reason="$3" failure="$4"
  lost=true
  shard_status[$index]="$kind"
  case "$kind" in
    unproven) lost_reason='an earlier shard could not be shown to have ended' ;;
    unreadbound) lost_reason="an earlier shard's bound record could not be read" ;;
  esac
  printf '\n==> %s: %s; the logs are kept in %s\n' "${shard_name[$index]}" "$reason" "$work"
  if [ -f "$work/$index.log" ]; then cat "$work/$index.log"; fi
  failed+=("$failure")
}

# Runs the shard $1 in the foreground under the runner that owns its output
# and process group, then reads the runner's one status line: an `exit`
# records the shard's code, a `bound` names the binary in the record, and an
# `unproven` or absent status is lost, keeping the logs and starting nothing
# later. The heap shard keeps its own launcher and per-child bound; the
# runner does not wrap it, so the shell records the launcher's exit here.
run_shard() {
  local index="$1" waited=0 start=0 seconds=0 refusal=''
  local bound_name='' bound_seconds=''
  local status_kind=none status_code='' status_reason=''
  local heap=false
  argv_of "$index"
  if "$parallel_heaps" && [ "${shard_name[$index]}" = 'the heap measurements' ]; then
    heap=true
    argv=(python3 scripts/parallel-heaps.py)
    if [ "$mode" = coverage ]; then argv+=(--nightly "${prefix[1]#+}"); fi
    argv+=(--binary-bound "$bound" --bound-record "$work/$index.heap.bound")
  else
    argv=(python3 scripts/shard-runner.py --binary-bound "$bound" \
      --bound-record "$work/$index.bound" --status "$work/$index.status" -- "${argv[@]}")
  fi
  printf 'test shards: runs %s:%s\n' "${shard_name[$index]}" "$(printf ' %s' "${argv[@]}")"
  # The runner runs in the foreground, so a non-interactive shell never
  # starts it in the background with SIGINT ignored: the runner itself puts
  # argv in a session of its own and forwards INT and TERM to that group.
  start="$SECONDS"
  # A shard killed by the runner's signal would otherwise print the shell's
  # "Killed" notice beside the status the guard reads.
  { "${argv[@]}" >"$work/$index.log" 2>&1; } 2>/dev/null || waited=$?
  seconds=$((SECONDS - start))
  if "$heap"; then
    # The launcher bounds its own children and records the bound it fired;
    # the shell records the launcher's exit, as the runner would.
    printf 'exit %s\n' "$waited" >"$work/$index.status"
    read_bound "$work/$index.heap.bound"
  fi
  read_status "$work/$index.status"
  if "$heap" && [ -n "$bound_name" ]; then
    shard_bound_name[$index]="$bound_name"
    shard_bound_seconds[$index]="$bound_seconds"
    failed+=("$bound_name ran past $bound_seconds s")
    printf '\n==> %s: %s ran past %s s\n' "${shard_name[$index]}" "$bound_name" "$bound_seconds"
    cat "$work/$index.log"
    return
  fi
  case "$status_kind" in
    exit)
      shard_status[$index]="$status_code"
      shard_seconds[$index]="$seconds"
      printf '\n==> %s: exit %s after %ss\n' "${shard_name[$index]}" "$status_code" "$seconds"
      cat "$work/$index.log"
      if [ "$mode" = test ] && ! "$heap" && [ "$status_code" = 101 ]; then
        quarantine_logs+=("$work/$index.log")
        quarantine_indices+=("$index")
      elif [ "$status_code" != 0 ]; then
        failed+=("${shard_name[$index]} failed with exit $status_code")
      fi
      refusal="$(summary_refusal "$work/$index.log" "$index")"
      if [ -n "$refusal" ]; then failed+=("${shard_name[$index]} $refusal"); fi
      ;;
    bound)
      read_bound "$work/$index.bound"
      if [ -z "$bound_name" ]; then
        lose_shard "$index" unreadbound \
          "the bound record of ${shard_name[$index]} could not be read" \
          "the bound record of ${shard_name[$index]} could not be read, so it is not shown to have passed"
        return
      fi
      shard_status[$index]=bound
      shard_seconds[$index]="$seconds"
      shard_bound_name[$index]="$bound_name"
      shard_bound_seconds[$index]="$bound_seconds"
      failed+=("$bound_name ran past $bound_seconds s")
      printf '\n==> %s: %s ran past %s s\n' "${shard_name[$index]}" "$bound_name" "$bound_seconds"
      cat "$work/$index.log"
      ;;
    unproven)
      lose_shard "$index" unproven \
        "could not show its process group ended: $status_reason" \
        "could not show ${shard_name[$index]}'s process group ended: $status_reason"
      return
      ;;
    *)
      lose_shard "$index" none \
        "no exit status recorded, its runner ended with exit $waited" \
        "${shard_name[$index]} recorded no exit status (its runner ended with exit $waited), so it is not shown to have passed"
      return
      ;;
  esac
}

for index in "${running[@]}"; do
  if ! "$lost"; then
    run_shard "$index"
    continue
  fi
  shard_status[$index]=unstarted
  failed+=("${shard_name[$index]} was not started: $lost_reason, so its command may still be running and the shard cannot be shown to run alone")
done
# Only a settled machine with no other refusal can ask for isolated runs.
# The same runner owns their group and bounds each test binary.
if [ "${#quarantine_logs[@]}" -gt 0 ] && [ "${#failed[@]}" -eq 0 ]; then
  waited=0
  python3 scripts/shard-runner.py --binary-bound "$bound" \
    --bound-record "$work/quarantine.bound" --status "$work/quarantine.status" -- \
    bash scripts/quarantine.sh ci "${quarantine_logs[@]}" >"$work/quarantine.log" 2>&1 || waited=$?
  read_status "$work/quarantine.status"
  cat "$work/quarantine.log"
  if [ "$status_kind" != exit ]; then
    lost=true
    failed+=("quarantine recorded $status_kind, logs kept in $work")
  elif [ "$status_code" = 0 ] && [ "$waited" = 0 ] && grep -q '^flake #' "$work/quarantine.log"; then
    quarantine_indices=()
  fi
fi
for index in "${quarantine_indices[@]+"${quarantine_indices[@]}"}"; do
  failed+=("${shard_name[$index]} failed with exit 101")
done
if ! "$lost"; then settled=true; fi

printf '\n'
for index in "${running[@]}"; do
  if [ -n "${shard_bound_name[$index]:-}" ]; then
    printf 'test shards: %s: %s ran past %s s\n' "${shard_name[$index]}" \
      "${shard_bound_name[$index]}" "${shard_bound_seconds[$index]}"
    continue
  fi
  case "${shard_status[$index]}" in
    none) printf 'test shards: %s: no exit status recorded\n' "${shard_name[$index]}" ;;
    unproven) printf 'test shards: %s: could not show its process group ended\n' "${shard_name[$index]}" ;;
    unreadbound) printf 'test shards: the bound record of %s could not be read\n' "${shard_name[$index]}" ;;
    unstarted) printf 'test shards: %s: not started\n' "${shard_name[$index]}" ;;
    *)
      printf 'test shards: %s: exit %s after %ss\n' "${shard_name[$index]}" \
        "${shard_status[$index]}" "${shard_seconds[$index]}"
      ;;
  esac
done
if [ "${#failed[@]}" -gt 0 ]; then
  printf 'test shards: %s\n' "${failed[@]}" >&2
  exit 1
fi
