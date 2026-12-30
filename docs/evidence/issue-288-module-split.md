# Issue 288 — engine, bundle, CLI and driver decomposition

The comparison starts at `7ee211efef`. At that revision `execute_sequence`
lived in `runtime/engine/sequence.rs` and the adapter implementation lived
in `drivers/adapters.rs`. The protocol crate had no `adapters.rs`. The
longest function in the five named responsibilities was `run_seat_with`.
The bundle, CLI and TUI roots had no functions longer than 250 lines.

## File sizes

Paths below omit the `crates/brokkr-` prefix and the `src/` directory.
For existing files the first column counts physical lines, including
comments and blanks. The second uses `quality/rs-lines.py`, the file
ratchet's Rust-aware counter (decision 0071 ruling 4). A dash marks a new
module. The table covers all 51 Rust paths in `git diff --name-only
7ee211efef -- '*.rs'`, including existing suites above the test ceiling.

| File | Physical lines, before → after | Code lines, before → after |
|---|---:|---:|
| `cli/lib.rs` | 1290 → 1050 | 892 → 704 |
| `cli/tests.rs` | 4506 → 4475 | 3770 → 3739 |
| `cli/transcript.rs` | – → 171 | – → 139 |
| `cli/tui.rs` | 359 → 269 | 208 → 139 |
| `cli/tui/fixtures.rs` | – → 91 | – → 66 |
| `cli/tui/fleet_tests.rs` | 1561 → 1560 | 1312 → 1311 |
| `cli/tui/held_tests.rs` | 350 → 350 | 273 → 273 |
| `cli/tui/reader_tests.rs` | 469 → 468 | 374 → 373 |
| `cli/tui/tests.rs` | 6857 → 6857 | 5638 → 5638 |
| `cli/verbs/readouts.rs` | 797 → 794 | 619 → 616 |
| `cli/verbs/readouts/tests.rs` | 954 → 951 | 774 → 771 |
| `cli/watch.rs` | – → 137 | – → 107 |
| `cli/tests/layering/harness_dispersion.rs` | 1021 → 1027 | 885 → 891 |
| `cli/tests/machine_proof/output_edge.rs` | 222 → 222 | 166 → 166 |
| `drivers/adapters.rs` | 4138 → 1071 | 2719 → 718 |
| `drivers/adapters/dsh_execution.rs` | – → 256 | – → 180 |
| `drivers/adapters/dsh_files.rs` | – → 337 | – → 194 |
| `drivers/adapters/dsh_fold.rs` | – → 465 | – → 267 |
| `drivers/adapters/dsh_plan.rs` | – → 423 | – → 335 |
| `drivers/adapters/dsh_store.rs` | – → 334 | – → 225 |
| `drivers/adapters/launch.rs` | – → 487 | – → 277 |
| `drivers/adapters/launch_controls.rs` | – → 250 | – → 163 |
| `drivers/adapters/mcp/tests/brokers.rs` | 650 → 648 | 528 → 526 |
| `drivers/adapters/seat.rs` | – → 691 | – → 527 |
| `drivers/adapters/start/tests.rs` | 301 → 300 | 270 → 269 |
| `drivers/adapters/tests.rs` | 18598 → 18597 | 15330 → 15329 |
| `drivers/adapters/tests/decision_0114a.rs` | 683 → 682 | 643 → 642 |
| `runtime/bundle.rs` | 4515 → 1178 | 2956 → 765 |
| `runtime/bundle/addresses.rs` | – → 217 | – → 122 |
| `runtime/bundle/agent_site.rs` | – → 225 | – → 172 |
| `runtime/bundle/assemble.rs` | 748 → 764 | 550 → 565 |
| `runtime/bundle/binding.rs` | – → 794 | – → 502 |
| `runtime/bundle/chain/flatten.rs` | 690 → 685 | 643 → 638 |
| `runtime/bundle/charter_verification.rs` | – → 326 | – → 188 |
| `runtime/bundle/compose/layers.rs` | 358 → 360 | 266 → 268 |
| `runtime/bundle/declarations.rs` | – → 125 | – → 102 |
| `runtime/bundle/local_tools.rs` | – → 460 | – → 331 |
| `runtime/bundle/manifest.rs` | – → 462 | – → 306 |
| `runtime/bundle/sandbox_admission.rs` | – → 370 | – → 252 |
| `runtime/bundle/site_policy.rs` | – → 458 | – → 313 |
| `runtime/bundle/tests.rs` | 2032 → 2034 | 1743 → 1745 |
| `runtime/engine.rs` | 1164 → 1012 | 898 → 800 |
| `runtime/engine/attempt_stderr.rs` | 125 → 117 | 92 → 84 |
| `runtime/engine/checkpoints.rs` | 734 → 668 | 453 → 400 |
| `runtime/engine/contention.rs` | – → 235 | – → 177 |
| `runtime/engine/contention_tests.rs` | 2077 → 2077 | 1666 → 1666 |
| `runtime/engine/drive_end.rs` | – → 42 | – → 24 |
| `runtime/engine/fence.rs` | 420 → 420 | 288 → 288 |
| `runtime/engine/sequence.rs` | 952 → 774 | 761 → 609 |
| `runtime/engine/sequence/dispatch.rs` | – → 200 | – → 167 |
| `runtime/engine/verdict/inspect_tests.rs` | 799 → 799 | 631 → 631 |

## Function measurements

The spans include the signature and closing brace. A scratch scan of
`git show 7ee211efef:<path>` and the working files used syn 2.0.119 with
proc-macro2 span locations. The cyclomatic estimate starts at one and
adds one for each `if`, `for`, `while`, `&&`, `||` and `?`, each match
arm after the first and each guard, including closures. It counts syntax before macro
expansion. The coverage job's cargo-crap report is the authority for
the ratchet.

Cognitive scores come from Clippy with `cognitive-complexity-threshold = 0`
in a scratch copy of `clippy.toml`. The original production report used
the first command below without `--lib`. The current production report
uses `--lib`. The second command builds the CLI library with its test
configuration.

```sh
CLIPPY_CONF_DIR="$PWD/.forge" cargo clippy --locked -p brokkr-runtime -p brokkr-drivers -p brokkr-cli --lib --message-format=json -- -W clippy::cognitive_complexity -W clippy::too_many_lines
CLIPPY_CONF_DIR="$PWD/.forge" cargo clippy --locked -p brokkr-cli --lib --profile test --message-format=json -- -W clippy::cognitive_complexity -W clippy::too_many_lines
```

The table follows functions across moves. A dash indicates a new function.
A zero means Clippy emitted no cognitive diagnostic at the function
signature with the threshold set to zero. Closure diagnostics are separate.

| Function | Physical lines | Cyclomatic estimate | Clippy cognitive |
|---|---:|---:|---:|
| `run_seat_with` | 374 → 97 | 33 → 8 | 19 → 5 |
| `report_probe` | – → 32 | – → 3 | – → 3 |
| `admit_bindings` | – → 39 | – → 5 | – → 3 |
| `SeatAttempt::settle` | – → 88 | – → 6 | – → 4 |
| `report_outcome` | – → 97 | – → 6 | – → 5 |
| `finish_session` | – → 63 | – → 4 | – → 4 |
| `read_delivery` | – → 20 | – → 6 | – → 3 |
| `build_launch_row` | 49 → 35 | 9 → 6 | 9 → 6 |
| `record_resume` | – → 17 | – → 4 | – → 4 |
| `SeatInvocation::invoke_with_stager` | 57 → 60 | 5 → 5 | 3 → 3 |
| `serve_with` | 93 → 93 | 15 → 15 | 4 → 4 |
| `effort_split_as` | 39 → 39 | 10 → 10 | 8 → 8 |
| `manifest_for` | 91 → 20 | 12 → 2 | 11 → 1 |
| `manifest_files` | – → 27 | – → 6 | – → 5 |
| `ManifestRecords::pin` | – → 43 | – → 5 | – → 5 |
| `pin_hands` | – → 19 | – → 3 | – → 3 |
| `assemble` | 118 → 113 | 13 → 13 | 2 → 2 |
| `merge_instance_bundle` | 93 → 93 | 13 → 13 | 9 → 9 |
| `expressed_sandbox` | 125 → 125 | 15 → 15 | 4 → 4 |
| `observe` | 75 → 75 | 15 → 15 | 5 → 5 |
| `enforce_hands_boundary` | 69 → 69 | 14 → 14 | 4 → 4 |
| `advance_turn` | 45 → 19 | 9 → 8 | 2 → 1 |
| `lawful_end_under_contention` | 55 → 6 | 12 → 1 | 0 → 1 |
| `Contention::recover` | – → 17 | – → 1 | – → 0 |
| `Contention::settle` | – → 57 | – → 12 | – → 1 |
| `ContentionStep::decide` | – → 30 | – → 6 | – → 3 |
| `HeldOutcome::land` | – → 35 | – → 3 | – → 1 |
| `with_attempt_stderr` | – → 10 | – → 1 | – → 1 |
| `append_clear_of` | 82 → 82 | 14 → 14 | 10 → 10 |
| `execute_sequence` | 43 → 31 | 5 → 5 | 3 → 3 |
| `sequence_step` | 51 → 42 | 13 → 6 | 4 → 2 |
| `StepDispatch::dispatch_step` | – → 16 | – → 4 | – → 2 |
| `StepDispatch::single_step` | 78 → 75 | 5 → 5 | 3 → 3 |
| `StepDispatch::panel_step` | 60 → 60 | 4 → 4 | 1 → 1 |
| `step_result` | 60 → 60 | 10 → 10 | 4 → 4 |
| `run_with` | 64 → 64 | 37 → 37 | 2 → 2 |
| `watch_loop` | 64 → 27 | 12 → 9 | 6 → 4 |
| `redraw` | – → 21 | – → 4 | – → 1 |
| `unreadable` | – → 18 | – → 3 | – → 2 |
| `transcript_command` | 69 → 69 | 12 → 12 | 5 → 5 |
| `live_frame_for_test` | 26 → 25 | 1 → 1 | unmeasured → 0 |

The original report omitted test targets. In the CLI test build, Clippy
reported a score of 1 for each of the closures at `tui/fixtures.rs` lines
68, 72 and 77. The function itself had no diagnostic at line 59.

The only estimate above 15 in the changed production files was the
existing exhaustive CLI dispatcher `run_with`, at 37 both times. Its
committed cargo-crap allowance is 38. The largest cognitive score in
the changed production files fell from 19 to 10. The longest physical
span fell from 374 to 125 lines. Clippy uses code lines for its separate
100-line lint.

## Boundaries and checks

- The sequence owns carried state and step settlement. `StepDispatch`
  binds the engine, sequence and current step for all three compiled
  forms. `Contention` takes the held outcome and kept stderr for one
  recovery. `HeldOutcome` owns its journal retry and refusal handling.
  Sequence settlement and both recovery paths scope active stderr to the
  append or settlement. `DriveEnd` collects the best-effort references
  at a conclusion. These boundaries follow decision 0071 ruling 4 and
  decision 0135 ruling 3.
- The manifest keeps ancestor identity and the file walk together.
  Standalone and chain compiles share the projection of site facts.
  The harness dispersion test tracks the original seven bundle literals
  across the four files that now contain them.
- Seat admission precedes invocation. `SeatInvocation` binds the pins,
  start, prompt, session and secrets for every harness. Its staging
  seam takes the emitter and stager (decision 0071 rulings 4 and 10).
  Probe and ordinary completion use
  the same live checkpoint buffer. Ordinary settlement checks a refusal
  before accepting and checks launch settlement before publishing the
  finishing row. Result-file handling retains the staged handle through
  the terminal write.
- Watch owns the last drawn head and consecutive unreadable polls.
  Headless TUI tests share the terminal constructor. The existing
  `tests::watch_redraws_on_seq_and_on_a_hash_only_change_and_leaves_the_journal_alone`
  failed when the head comparison used only the sequence number. It
  drew one frame instead of two at equal sequence with a different
  hash. The restored comparison passed the focused run.

The focused library runs passed 75 CLI, 117 driver and 247 runtime tests.
The five additional sequence tests covered spawn failure, panel aggregation,
storage errors, step results and malformed dialect input.

```sh
cargo test --locked -p brokkr-drivers -p brokkr-runtime -p brokkr-cli --lib -- adapters::refusal_tests adapters::probe_tests adapters::result_artifact adapters::tests::invoke_with_stager adapters::mcp::tests::brokers adapters::tests::decision_0114a adapters::start::tests tests::watch_ tui::held_tests tui::fleet_tests tui::reader_tests tui::coverage_tests tests::transcript
cargo test --locked -p brokkr-drivers -p brokkr-runtime -p brokkr-cli --lib -- engine::sequence engine::contention engine::fence engine::tests::driver_stderr engine::verdict::inspect_tests engine::cooldown::tests::rows engine::dispatch::deadline_tests bundle::tests::
cargo test --locked -p brokkr-runtime -p brokkr-drivers -p brokkr-cli --lib -- engine::tests::sequence_execution_covers_spawn_failure_and_indeterminate_terminal_shapes engine::tests::panel_sequence_and_aggregation_cover_all_terminal_shapes engine::tests::panel_and_sequence_storage_failures_propagate engine::tests::a_sequence_fake_driver_sees_step_results_then_the_seat_results engine::tests::a_sequence_fences_a_malformed_change_before_the_dialect_tool_runs
```

The combined library run timed out at 60 seconds during runtime tests.
The separate runs above completed. The first attempt at the five sequence
tests timed out compiling `brokkr-runtime`. The workspace package selection
above reused the focused build.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --locked -p brokkr-cli --test it -- layering:: suppressions:: ratchets:: machine_proof::output_edge
quality/ratchet.sh files
quality/ratchet.sh baselines 7ee211efef
cargo run --locked -p brokkr-cli -- library compile --bundle recipes/self
git diff --name-only 7ee211efef -- contracts fixtures policy reference
```

The integration run passed 69 tests with one CI-only suppression check
ignored. The first run reported 15 expected and 14 actual production
`too_many_arguments` suppressions. Regenerating with
`BROKKR_REGENERATE_SUPPRESSIONS=1 cargo test --locked -p brokkr-cli --test it suppressions::`
recorded the decrease. The file and baseline ratchets passed after moving
the line counter's Python cache from `quality/` into `.forge/`. The self
bundle reported 48 valuations, 11 groups and zero unruled. The frozen
path diff was empty.

```sh
cargo doc --locked -p brokkr-runtime --no-deps --document-private-items
rg -o 'href="[^"]*SETTLING_PATIENCES[^"]*"' target/doc/brokkr_runtime/engine/contention/struct.*.html
ls target/doc/brokkr_runtime/engine/checkpoints/constant.SETTLING_PATIENCES.html
```

Both `Contention` and `HeldOutcome` link to the generated
`../checkpoints/constant.SETTLING_PATIENCES.html`. The private doc build
reported 60 warnings. With `RUSTDOCFLAGS="-D rustdoc::broken_intra_doc_links"`
it failed with 34 unrelated link errors, including `Store::load` in
`engine/replay.rs` and the ambiguous `protected` in `engine/broker.rs`.

`cargo test --workspace --locked` timed out at 60 seconds during the CLI
suite after 23 bridge tests passed. Full workspace tests, exact coverage,
CRAP, clone and public API checks remain pending for verification.
