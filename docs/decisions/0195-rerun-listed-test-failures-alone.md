# 0195 — Rerun listed test failures alone

Status: proposed
Date: 2026-12-28
Built: built

## Context

Issue #1642 asks the verifier to judge an intermittent failure without
sending a model back to edit the test. The self and landing recipes inherit
brokkr-fast's verifier. The Linux and macOS test jobs use the same shard
script. A CI machine can have several failed targets across several shards.

## Ruling

1. Review changes to `quality/quarantine.json` with the code. Each row
   identifies one package, Cargo target and full libtest name, an issue,
   the observed context and a limit of one to five additional runs. The
   context describes the observation. The identity determines eligibility.
2. Collect the whole verifier run or the CI machine's ordinary test shards
   before retrying. Cargo must report exit 101 and its failed targets must
   agree with the failed test lines, the final failure lists and their counts.
   Any unlisted failure, ambiguous output, lost runner or other refusal
   leaves the gate failed. Coverage keeps its original verdict.
3. Ask Cargo for the workspace test artifacts with `--workspace --no-run`
   and the suite's feature selection. CI retains `--all-features` and the
   shard runner's bounds. Resolve each failed package and target to one
   test executable before starting any retry. Run it in its package directory
   with `--exact` and one test thread. A successful exit must show exactly
   one passing test with the expected name. Only a confirmed failure of
   that test consumes another attempt.
4. When every test recovers, record each issue, test, attempt and context
   in the verifier notes or CI log. The remaining checks still decide the
   gate. Landing continues to observe the resulting CI conclusion under
   decision 0117.

## 2026-12-28 review

Cargo's package-qualified target hints delimit the outer test results.
The first failure block starts captured output and the last lists the
failures. A child process can print its own diagnostics and test results
inside the captured output. The isolated executable reports its verdict
through libtest and its exit status.

The list uses the linked-worktree tests identified by a8ed978c4b for
#1438 and the named admission and readiness failures in aaa467bcc5 for
#1124. For #1319 it names driver-backed verdict tests isolated in
00a77067f8, including the resumed review and the reviewed head checks.
The timeout configuration test only reads the bundle. The issue numbers
#1370 and #742 lack identifiable test names in the task and repository
history available here. Their failures require ordinary review until a
specific test and context can be recorded.

## 2026-12-28 review follow-up

Only a suite outside captured output can start at a Cargo banner. A failed
suite ends at its target hint. The duration in each summary must be finite
and nonnegative. The isolated command takes its package and manifest identity
from the selected target. A later bundle failure keeps the recovery notes.

Before the first failures block, each inherited child harness header
requires a passing summary. A target hint there or an unfinished child
refuses the batch. The first target hint after the block still bounds
the suite. Libtest's should-panic marker belongs to the result, so the
test name must agree with the failure list and the isolated command.
Only quarantine stdout supplies recovery notes. Stderr joins the test log.

The #1110 entries include the held settlement wall-clock step and the inline
member retry. Commit b365df0056 describes the loaded inline runs. Both rows
use the same two-attempt limit as the other cooldown tests.
