# 0165 — opencode 2.5.1

Status: proposed
Date: 2026-12-13
Built: built
Amends: 0150, 0159, 0160
Supersedes in part: 0161

The controller measured OpenCode 2.5.1 at levels 1, 2 and 3. This decision
implements the operator's rulings R1–R4 and R6. Decision 0149's shared
major-version check reads the new `opencode v2.5.1` banner and refuses
a measured 2.x seat on 1.19.
[Controller's record](../evidence/adapters/opencode-cli-2-5.md#changed-since-119)

1. Every driver invocation uses `--standalone` and `--print-logs`.
   The private config directory holds `service.json` with
   `{"disabled":true}` before it becomes read-only. The driver refuses
   managed configuration files or a background service state file.
   The seat builds its environment, disables project and Claude config
   and sets `OPENCODE_PTY_SOCKET_DIR` under its private temporary
   storage. The standalone server and PTY daemon may start their own
   sessions. The existing attempt-tree cleanup covers those descendants.
   [Service and process measurements](../evidence/adapters/opencode-cli-2-5.md#service-and-processes-new-in-2x)
2. Turn argv pins `provider/model#effort` in `-m`. The existing catalog
   supplies the endpoints and model set. The driver disables fetching
   and free models, and enables only the pinned provider. DeepSeek's
   admitted efforts stay low, high and max.
   [Measured seat shape](../evidence/adapters/opencode-cli-2-5.md#the-level-1-seat-shape-for-2x-measured-2026-12-12)
3. The level 1 permission block starts at deny and allows the measured
   native read, write, edit, glob, grep and skill actions. Shell grants
   become ordered globs. As measured in the record (question 4), output
   redirection can pass a shell grant (`ls -1 > redir.txt`), so a program
   whose output redirection matters is not granted at an unboxed office;
   the driver writes operator deny globs after the grants as defence in
   depth, and whether OpenCode's parser matches them against redirections
   is unmeasured.
   External-directory requests and native dotenv reads remain denied. Web tools,
   `question` and Code Mode `execute` are denied. OpenCode 2.5.1 cannot
   report its offered tool set to the driver at runtime, so a boxed seat
   relies on its measured configuration (catch-all deny before the exact
   engine MCP tool allowance, with `execute`, `external_directory` and
   `doom_loop` denied and only the engine's MCP server configured) and
   the version pin. The driver refuses any `mcp connect failed`
   diagnostic in a boxed turn (naming the server) or a completed call to
   a different tool; a boxed turn that calls no tool may still answer.
   [Permission and MCP measurements](../evidence/adapters/opencode-cli-2-5.md#level-3-native-tools-off-the-engines-mcp-server-on)
4. Configuration normalization warnings, auto-rejected permission
   requests and error rows refuse the turn. A `provider.no-route`
   refusal names the pinned model and its provider key. The 2.x usage
   rows omit `total`. The driver sums the five buckets (input, output,
   reasoning, cache read and cache write) across steps. Journal input
   includes cache reads, output includes reasoning, and cache writes
   are recorded separately. The driver uses input plus output to
   distinguish a reported zero cost from an unavailable cost.
   An answering turn's `session export` must be readable and agree with
   the pinned session, model and effort in its session info and every
   message model object.
   [Stream and export measurements](../evidence/adapters/opencode-cli-2-5.md#facts)
5. Level 2 uses the 2.x SQLite store under the site home governed by
   decision 0161. Cold turns use an engine-chosen `-s` ID. A kept
   offer needs a live export containing the recorded history and a
   final export containing the pre-turn history and the streamed
   assistant finish. The 2.x export retains assistant message IDs and
   the final idle outcome. This supersedes decision 0161 ruling 5's
   refusal-and-retraction rule for OpenCode 2.5: as measured in the
   record (question 5), OpenCode 2.5 silently creates a new empty
   session with an unknown `-s` ID rather than refusing with "Session
   not found", so missing or changed pre-turn history in the export is
   the only guard. A missing or changed history found before the turn
   declines as `instance-changed` and starts cold with a replacement
   root; found after the warm turn runs, it journals the
   `instance-changed` decline and retracts the offered root immediately,
   refusing the attempt without re-running inside it so the next offer
   is cold. Other qualification rules
   still apply. The private export and root use the existing transcript
   and launch fields. [Level 2 measurements](../evidence/adapters/opencode-cli-2-5.md#level-2-sessions-and-resume)
6. Every harness's attempt deadline now shares one `CLOCK_MONOTONIC`
   target resolved before the fork: an attempt's length is counted from
   that pre-fork sample, so fork, pipe and reader setup time comes out of
   the timeout, and on macOS the watchdog counts through host sleep where
   `std::time::Instant` (`CLOCK_UPTIME_RAW`) paused. The OpenCode driver
   compares that same absolute deadline directly on `CLOCK_MONOTONIC`
   rather than converting it to `std::time::Instant`. Linux is unchanged.

## Addendum 2026-12-29 — OpenCode 2.6.4 boxed rejoin (#1825)

Status: proposed

For OpenCode, amend decisions 0161 and 0176 to keep a namespace work
seat with boxed hands in the site's protected tree. Require the exact
[measured version](../evidence/adapters/opencode-cli-2-6.md) and sealed
resume shape for each standing. The same export proof applies to both.
A boxed replacement rebuilds the cold store with the same hands.
A failed MCP connection or completed native tool refuses either visit.

Separate store names bind native, boxed API-key and boxed Ultra visits
under the directory lease. An offer across these boundaries starts cold.
For a kept Ultra seat the private mode-0600 database holds the credential
and its masking history for the lifetime of the kept store. Refresh the
single active row transactionally from the operator snapshot before
launch, preserving session rows and checking the history triggers.
Reattach the credential watch to a fresh database on cold replacement.
Without a kept home the database still expires with the launch.

## Addendum 2026-12-29 — Kept-store integrity (#1825)

Status: proposed

The sealed boundary and hands must match both standing markers before
the driver can use the descriptor's resume shape. A mismatch declines
the offer as `restrictions-unavailable` and starts cold. Require a
nonempty regular mode-0600 database under the lease. Only a fresh store
may initialize Ultra history. A warm refresh must validate the existing
history and its triggers before writing, and seed the watch with every
previous secret and the new credential. A damaged Ultra database refuses
launch. Publish a cold decline only after replacement staging succeeds.
Prepare each checkpoint before calling the live emitter so it can refresh
the credential watch and result cleanup can run.
