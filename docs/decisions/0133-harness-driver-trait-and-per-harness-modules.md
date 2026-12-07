# 0133 — HarnessDriver trait, SeatArgv seam, and per-harness driver modules

Status: accepted — operator ruled in chat 2026-12-06
Date: 2026-12-01

Built: built — #347: ruling 7 slices 1, 2, and 3 and ruling 6 are landed (proposed decision, `HarnessDriver` trait, `DriverError`, `SeatArgv` parser and `ArgvBuilder`, `run_held` / `stream_turn` shared driver loops, total static `Driver::of(AdapterKind)` dispatch, all seven built-in harnesses migrated under `crates/brokkr-drivers/src/drivers/`, single-source `session+probe` MCP admission on `agy`, fake-harness locality proof, shipped-recipe argv regression suite, cross-crate harness-dispersion gate, and unified per-harness descriptor tables in `brokkr-protocol::native_controls::descriptor` and `brokkr-cli::init::adapters`)

## Context

Decision 0075 ruling 1 sets the target for harness onboarding: a harness is a
declarative adapter file plus at most one module, with no edits scattered
across the workspace. Decision 0071 ruling 10 names the shape in code:
strategy over the closed `AdapterKind` enum, one module per harness.
Decision 0129 (#348) completed the prerequisite crate split so `brokkr-protocol`
keeps the wire, transport, `native_controls`, and pure `adapter_data`,
`brokkr-hands` keeps the sandbox, and `brokkr-drivers` holds every driver
implementation while `brokkr-runtime` carries no normal dependency on
`brokkr-drivers`.

Even after the crate split, onboarding or changing a harness still touches
about twenty call sites spread across `brokkr-drivers`, `brokkr-protocol`, and
`brokkr-cli` (#347):

1. `crates/brokkr-drivers/src/adapters.rs` is a single ~6,500-line file holding
   every harness's launch planner, resume qualifier, argv splitter, stream
   reader, and dispatch match arms (`supports`, `driver_name`,
   `invoke_with_stager`, `serving_command`).
2. Incoming seat arguments after `--` are re-scanned multiple times by
   ad-hoc per-harness splitters (`pinned_model`, `split_effort`,
   `split_codex_sandbox`, `split_dsh_model`, `split_dsh_patch`) instead of
   being parsed once into a typed carrier and rendered through an ordered argv
   builder.
3. `adapters/refusal.rs`, `adapters/probe.rs`, and `overrides.rs` each repeat
   exhaustive `AdapterKind` switches for provider identity, probe support,
   probe-answer recognition, default telemetry sentinels, and `BROKKR_<H>_BIN`
   overrides.
4. Model-harness stream loops (`invoke_stream_json`, `invoke_codex`, and
   siblings) duplicate the `LaunchHold` + fed-spawn + JSONL-line-fold +
   probe-stop + fold-finish + stderr-mask + hold-finish lifecycle.
5. Per-harness `native_controls` tables (`crates/brokkr-protocol/src/native_controls/`)
   and `brokkr init` adapter scaffolds (`crates/brokkr-cli/src/init/adapters.rs`)
   each maintain separate per-harness lists rather than plugging into one
   per-harness descriptor boundary (as re-baselined on #347 on 2026-11-24).

## Rulings

1. **`HarnessDriver` is the one per-harness process-boundary trait in
   `brokkr-drivers`, returning typed `DriverError`.** Under decision 0071
   ruling 2, a trait is introduced only for a seam whose contract spans
   multiple operations that must stay mutually consistent across a process or
   service boundary, and its doc comment names that seam. Every built-in
   harness CLI is reached across an OS child-process boundary over
   stdin/stdout/stderr, and one harness module must keep these operations
   consistent with one another:
   - **Identity and binary override resolution:** `AdapterKind`, `BROKKR_<H>_BIN`
     (or `BROKKR_EXEC_NAME`) override selection, `capabilities.driver` name,
     provider attribution name, resume advertisement, probe advertisement,
     default transcript kind, and default telemetry sentinels.
   - **Launch planning and argv construction:** validating seat arguments
     before emitting checkpoints, staging files, or spawning any child;
     composing `native_controls` and MCP isolation; qualifying session start
     versus rejoin; constructing the outgoing argv with `ArgvBuilder`; and
     running the `check_final` serving verification.
   - **Stream folding, tokenomics extraction, and execution:** running the
     spawned child (for model harnesses, through the shared `run_held` driver
     loop), folding stdout/stderr events into checkpoints and `session_meta`
     tokenomics, recognizing probe answers, and settling `LaunchHold`.
   - **Pre-session refusal classification:** classifying provider-level
     pre-session refusals from the harness's own machine fields (decisions 0053
     and 0103), invoked directly by `run_held_on` during live stream folding
     and by `is_probe_answer` so refusal classification has one live home.

   `plan_launch` and `execute` return `Result<_, DriverError>`, a `thiserror`
   enum preserving the exact operator-facing refusal text (decision 0071
   ruling 8). No default method on `HarnessDriver` claims a capability
   (decision 0075 ruling 1): every harness module states its own facts
   explicitly.

2. **Static dispatch over `AdapterKind`, never a trait-object registry.** Under
   decision 0071 rulings 2 and 10, `AdapterKind` is a closed enum matched
   exhaustively without wildcards, and a trait-object registry for a closed set
   is rejected. During Slice 1, `crates/brokkr-drivers/src/drivers.rs` exposes
   `Dispatch::of(AdapterKind)` mapping each variant exhaustively to either
   `Dispatch::Migrated(Driver)` (`Claude` / `Lanetally` and `Exec`) or
   `Dispatch::Legacy(LegacyKind)` (`Codex`, `Dsh`, `Qoder`, `Agy`). In Slice 2,
   once the remaining four harnesses migrate under
   `crates/brokkr-drivers/src/drivers/<harness>.rs`, `LegacyKind` and
   `Dispatch` collapse into a single total `Driver::of(AdapterKind)` enum.
   `brokkr-runtime` continues to depend only on `brokkr-protocol::adapter_data`
   and never takes a normal dependency on `brokkr-drivers` (proposed decision
   0129 ruling 8).

3. **Parse incoming seat argv once into `SeatArgv`; build outgoing argv with
   `ArgvBuilder`.** `SeatArgv::parse_for(AdapterKind, &[String])` is a
   non-refusing single-pass slot extractor under each harness's admitted
   spellings (capturing the first valid `model`, `effort`, and `patch`, and
   last-wins `sandbox` for `codex`, while keeping `exec` templates verbatim in
   `passthrough`) into `SeatArgv { model, effort, sandbox, patch, passthrough }`
   alongside the once-parsed native grammar `placed()` and `raw()` for sealed
   `native_controls` verification and exact-token `check_final` checks.
   Duplicate flags, disallowed or joined spellings (such as `-s=…`,
   `--patch=…`, or joined `--model=`/`--reasoning-effort=` on harnesses that
   admit only separate forms), empty values, and dangling or flag-shaped slots
   are left in `passthrough` rather than refused by `SeatArgv`; refusal of
   those spellings remains owned by each harness's launch planner and refusing
   splitters (`claude_restriction_conflict`, `codex_launch` /
   `codex_resume_blocker`, `split_dsh_model`, `split_dsh_patch`, `qoder`, and
   `agy`). In Slice 1,
   migrated drivers (`exec`, `claude`, `lanetally`) receive `SeatArgv` (with
   `invoke_with_stager` reading `seat.model` for migrated route attribution,
   `exec` reading `seat.passthrough`, and `claude` checking selector and
   restriction conflicts from `seat.placed()` while preserving recipe token
   order via `seat.raw()`), while `codex`, `dsh`, `agy`, and `qoder` remain
   untouched on `probe::pinned_model` and their legacy splitters until Slice 2
   wires `codex`, `dsh`, `agy`, and `qoder` onto `SeatArgv`'s `model`,
   `effort`, `sandbox`, `patch`, and `passthrough` slots. Outgoing per-harness
   command lines are assembled through `ArgvBuilder` (decision 0071 ruling 10),
   keeping **100% byte-identical launch argv** for every shipped recipe and
   every `check_final` verification.

4. **One shared spawn prologue and `run_held` loop execute held model
   harnesses.** The shared stdin-fed spawn prologue in
   `crates/brokkr-drivers/src/adapters/spawn.rs` (`spawn_fed_in` / `spawn_fed`
   returning `FedChild`) applies uniformly across every stdin-fed model harness
   (`claude`/`lanetally`, `codex`, `qoder`, and `agy`; `dsh` passes its prompt
   without piped stdin while sharing fallible stderr capture through
   `spawn_draining`, and `exec` runs a bounded command through `run_cli` and
   `wait_with_output`): it builds the command through `harness_command_in`,
   starts both the stderr drain thread and the concurrent prompt writer
   fallibly (`std::thread::Builder::spawn`, killing and reaping the child and
   settling any already-started thread if pipe or thread creation fails), drives
   both background workers with non-blocking `poll` returning a 3-state
   `WaitReady` (`Ready`, `Cancelled`, `Error(io::Error)`), retrying only on
   timeout and `EINTR` while surfacing any non-`EINTR` poll error as a fatal
   prompt error + child kill on stdin and as `StderrEnd::Unreadable` on stderr
   (with Qoder failing closed on any non-EOF stderr capture after a confirmed
   init and exit 0) and a cancel pipe so bounded settling (`PromptFeed::settle` on
   every path, and `StderrCapture::settle` on stopped, aborted, and error
   paths) cancels and joins both threads cleanly without detaching live
   workers or hanging on descendants inheriting stdin or stderr, while an ended
   harness's `StderrCapture::finish` (`take(false)`) intentionally joins to
   stderr EOF without cancelling so complete startup reports (`StderrEnd::Eof`,
   decision 0098 ruling 4; `#430 H1`) are never truncated into
   `StderrEnd::Incomplete`; arms a guarded `ChildKillGate` kept active across
   `waitid(WNOWAIT)` retries on `EINTR` and disarmed unconditionally before
   `wait()` (even when `waitid` fails with a non-`EINTR` error, as well as on
   `FedChild::drop` during unwind) so a non-`BrokenPipe` prompt-write error
   kills a live child immediately even after stdout EOF without ever reaping a
   PID while the kill gate is still armed; and concludes every child through
   `FedChild::conclude` or `FedChild::abort` / `Drop`. Every stdin-fed model
   harness reports its live stdout fold through one shared `FoldDisposition`
   (`Stopped`, `ObservedOutcome`, or `Empty`): `FedChild::conclude` absorbs
   prompt `BrokenPipe` (or post-exit descendant cancellation) only on `Stopped`,
   `ObservedOutcome` (a typed refusal or concluded work/result row on stdout),
   or a non-zero child exit code (preserving its exit status and stderr rather
   than racing into `Unstarted::Prompt`), and surfaces non-`BrokenPipe` or
   unabsorbed `BrokenPipe` / cancellation errors as `Unstarted::Prompt`. On top
   of `FedChild`, `run_held` (backed by `run_held_on`) in
   `crates/brokkr-drivers/src/drivers.rs` owns the held noise-skipping JSONL
   stream-folding lifecycle for `claude`/`lanetally` and `codex` (while `agy`
   and `qoder` share strict byte-line streaming through
   `stream_turn::streamed_lines` and `stream_turn::turn_read` on top of
   `FedChild` — with `qoder` entering `turn_read` via `invoke_on` and
   `turn_read` halting on `unread` stdout for both `qoder` and `agy` in
   `crates/brokkr-drivers/src/adapters/stream_turn.rs` — and `dsh` shares
   `spawn_draining` + `LaunchHold`
   without piped stdin): creating
   `LaunchHold`, streaming stdout lines live (skipping non-JSON and invalid
   UTF-8 noise lines per decision 0001 while surfacing genuine stdout
   `io::Error`s as `DriverError::StdoutRead` rather than silent EOF) through
   the driver's fold callback, `HarnessDriver::classify_refusal`, and
   `ProbeAnswer` bound, dropping the stdout reader before concluding or
   aborting `FedChild`, running `fold.finish` immediately after child
   conclusion (before taking stderr so closing transcript rows emit in base
   order), masking stderr, finishing `LaunchHold`, and stamping
   `Invocation.launch`.

5. **`seat-record` `transcript.kind` stays an open validated string (no new
   contract version).** Decision 0075 ruling 2 and its operator-accepted
   2026-11-21 addendum (`seat-record/v8`) already opened both `transcript.kind`
   and `root_session.kind` to a validated lowercase word matching
   `^[a-z][a-z0-9]*(-[a-z0-9]+)*$` (at most 40 bytes, with `"none"` reserved
   for the empty transcript locator and never admitted on `root_session`),
   validated at append against the seat's loaded adapter's `record_kinds` (or
   the built-in driver's declared default kind). This decision affirms that
   ruling directly:
   - Adding a new harness requires **no new frozen contract version** (and
     Slice 1 bumps no frozen contract under `contracts/`).
   - In Slice 1, `HarnessDriver` carries `transcript_kind(&self) -> TranscriptKind`
     for each driver's default kind (`TranscriptKind::ClaudeSession` for
     `claude`/`lanetally`, `TranscriptKind::None` for `exec`), while transcript
     home resolution remains in `crate::transcript::Transcript::resolve`. In
     Slice 2, `codex`, `dsh`, `agy`, and `qoder` implement `transcript_kind`
     (returning `TranscriptKind::None` where transcript persistence is governed
     strictly by adapter `record_kinds`, as for level-2 `agy` and level-1
     `qoder`) alongside any per-harness transcript handling that moves into
     their driver modules.
   - Built-in pure-data metadata in `brokkr-protocol::adapter_data` remains
     consistent with each driver's declared kind (held by tests) so
     `brokkr-runtime` validates seat records without importing
     `brokkr-drivers`.

6. **`native_controls` and `brokkr init` plug into the per-harness descriptor
   boundary in Slice 2.** Following the 2026-11-24 re-baseline on #347, pure
   per-harness metadata that crosses crate boundaries stays data in
   `brokkr-protocol::adapter_data` and `brokkr-protocol::native_controls`:
   - `native_controls` descriptors (CLI option grammar, serving shape, MCP
     isolation rules, and any harness-specific overlay grammar such as `dsh`'s)
     are indexed through one per-harness descriptor table keyed by
     `AdapterKind` rather than ad-hoc string matches across submodules.
   - `crates/brokkr-cli/src/init/adapters.rs` reads its scaffoldable harness
     descriptors through one table aligned with that boundary instead of
     hard-coding parallel per-CLI branches, while preserving the byte-exact
     scaffolded JSON tested by `init_doctor` and `init_stacks`.

7. **Three-slice rollout.** The migration lands in three bounded slices under
   #347, each independently verifiable and keeping every shipped recipe's
   launch argv byte-identical:
   - **Slice 1 (landed):** Proposed Decision 0133; `HarnessDriver` trait,
     `DriverError`, `SeatArgv` parser and `ArgvBuilder`, `run_held` shared
     driver loop, and static `Dispatch::of` (`Driver` / `LegacyKind`) dispatch
     in `crates/brokkr-drivers/src/drivers.rs`; `exec` and `claude` (including
     the `lanetally` wrapper shape) migrated into
     `crates/brokkr-drivers/src/drivers/{exec,claude}.rs` as proving
     implementations with byte-identical argv proofs.
   - **Slice 2 (landed — `347b1`):** All seven built-in kinds migrated onto
     `HarnessDriver` (`codex`, `dsh`, `agy`, and `qoder` in
     `crates/brokkr-drivers/src/drivers/{codex,dsh,agy,qoder}.rs`, with `codex`
     on `run_held_on`, `agy` and `qoder` on `stream_turn::streamed_lines`, and
     `dsh` on `spawn_draining` + `LaunchHold`); `Dispatch` and `LegacyKind`
     collapsed into total `Driver::of(AdapterKind)` with zero wildcards; all
     seven kinds wired onto `SeatArgv` and `ArgvBuilder`; legacy per-harness
     switches and `probe::pinned_model` removed from `adapters.rs`,
     `refusal.rs`, `probe.rs`, and `overrides.rs`; and the three `347a3`
     pipe/lifecycle residuals closed (`waitid` `EINTR` loop, `wait_ready`
     non-`EINTR` poll exit, and ended-path stderr wait semantics documented).
   - **Slice 3 (landed — `347c1`):** Fix Agy's `session + probe` single-source
     MCP isolation admission (`HarnessDriver::plan_launch` receives
     `run.probe.requested()`, `StartMode::offered_session` / `is_offered` is
     the single offered predicate shared by `AgyDriver::plan_launch` and
     `restore::plan_launch_with`, and `AgyPlan` pins that exact flag into
     `execute`), add the self-contained fake fifth-harness acceptance test
     (`FakeHarnessDriver` in `crates/brokkr-drivers/src/drivers/tests/fake_harness.rs`)
     proving end-to-end onboarding via `SeatArgv` + `ArgvBuilder` + `run_held`
     with zero further edits outside `drivers/` (after widening `Row::count`
     and `Row::text` to `pub(crate)`), add the NUL-delimited byte-identical
     launch argv regression test across all seven shipped recipe harness shapes
     through `Driver::of(AdapterKind)`, and add the standing cross-crate
     harness-dispersion gate (`crates/brokkr-cli/tests/layering/harness_dispersion.rs`)
     bound to `AdapterKind::ALL` and pinning exact sorted per-file hit lists across
     all non-driver/non-protocol crates (binding decision 0075 ruling 1 and this
     decision).
   - **Ruling 6 (landed — `347r6`):** Consolidated every duplicated
     per-harness metadata table across `brokkr-protocol::adapter_data` and
     `brokkr-protocol::native_controls` (`grammar`, `mcp`, `known_powers`,
     `ServingShape`, `ColdCommand`, `driver_kind`, `served_route`, composition,
     delivery checks, and sandbox flag) behind one exhaustive
     `HarnessDescriptor` table keyed by `AdapterKind` in
     `crates/brokkr-protocol/src/native_controls/descriptor.rs` (zero public
     API drift, zero I/O), and unified `brokkr-cli`'s scaffoldable harness
     descriptors behind `ScaffoldDescriptor` / `DESCRIPTORS` in
     `crates/brokkr-cli/src/init/adapters.rs` (preserving byte-identical
     scaffolded JSON while removing `init/choice.rs` and `init/claims.rs` from
     `harness_dispersion.rs`'s `ALLOWED_FILES` and shrinking `init.rs` and
     `init/adapters.rs`).

## Consequences

- Adding a harness requires one `HarnessDriver` module under
  `crates/brokkr-drivers/src/drivers/`, one exhaustive arm in `Driver::of`, one
  entry in `brokkr-protocol::native_controls::descriptor`'s exhaustive
  `AdapterKind` table, and its declarative `adapters/<harness>.json` file (plus
  one row in `brokkr-cli::init::adapters::DESCRIPTORS` if `brokkr init`
  scaffolds it).
- `HarnessDriver`, `DriverError`, `SeatArgv`, `ArgvBuilder`, `run_held`, and
  `Driver` stay crate-private (`pub(crate)`) inside `brokkr-drivers` (decision
  0071 ruling 6), keeping `quality/public-api/brokkr-drivers.txt` unchanged and
  preserving the `brokkr-runtime` crate boundary established by proposed
  decision 0129.
- Every shipped `exec`, `claude`, `lanetally`, `codex`, `dsh`, `agy`, and
  `qoder` launch argv remains byte-for-byte identical, verified by unit tests
  and `check_final`.
- No frozen contract under `contracts/`, `fixtures/`, `reference/`, or
  `policy/phase-machine.json` is edited or version-bumped.
