# 0149 — Seat launches refuse an installed harness of another major version

Status: accepted — operator ruled in chat 2026-12-11
Date: 2026-12-09

Built: partial (#1240)

## Context

Each built-in harness adapter records the `measured_on.version` strings its MCP
shapes were measured against. Before #1240, `brokkr doctor` surfaced drift only
on operator demand (slice 1), while a seat's launch still ran whatever harness
binary the host resolved even after a major-version upgrade whose flags,
isolation behaviour, or stream format could break backwards compatibility.

The operator settled the rule in two rulings on #1240:

- **2026-11-21:** "warn, as the versioning is semantic. If it is backwards
  incompatible, refuse."
- **2026-12-08:** on a seat launch, another major version refuses the launch;
  the same major version not measured, or a version that cannot be read or
  compared, lets the launch go on. One extra `--version` child per launch is
  accepted. Where the launch goes on, slice 2 records nothing new: a journaled
  warning needs a seat-record change that is not yet ruled and belongs to the
  next slice. `brokkr doctor` (slice 1) remains where such a version is
  reported today.

## Rulings

1. **One shared compatibility rule across doctor and drivers.** The version
   aggregation over an adapter record's distinct `measured_on.version` values
   lives once in `brokkr-protocol` (`adapter_data::assess_harness_versions`),
   and extraction of distinct `measured_on.version` values from an adapter's
   MCP support lives once in the workspace-internal
   `brokkr-runtime` accessor `McpSupport::measured_versions`.
   Both `brokkr doctor` and every model harness driver call the shared rule so
   the two surfaces cannot disagree. Doctor's output stays byte for byte
   unchanged.
   *Enforcement binding:* `brokkr_protocol::adapter_data::assess_harness_versions`
   and `brokkr_runtime::agents::McpSupport::measured_versions`, pinned by unit
   tests in `brokkr-protocol`, `brokkr-cli` (`doctor`), and `brokkr-drivers`.

2. **Private sealing of measured versions into the launch plan.** During
   compilation and dispatch, `brokkr-runtime` seals the serving adapter's
   distinct `measured_on.version` values into `SealedIsolation.measured_versions`
   within `serving_inputs` without modifying any frozen file under `contracts/`.
   An adapter with no declared shapes (`legacy`, `inapplicable`, or empty) seals
   an empty list and is exempt from the major-version guard.
   *Enforcement binding:* `brokkr_protocol::native_controls::SealedIsolation`
   closed decode (rejecting malformed shapes with a typed `FieldFault`),
   runtime sealing tests in `crates/brokkr-runtime/tests/measured_versions.rs`,
   and layering tests in `crates/brokkr-cli/tests/layering/`.

3. **Major-version refusal before any session spawns.** When a non-probe launch
   carries sealed `measured_versions`, the driver runs the shared guard
   (`drivers::version_check::check_launch_version`) for every built-in model
   harness (`claude`, `lanetally`, `codex`, `dsh`, `agy`, `qoder`, `opencode`, and
   `pi`). If `assess_harness_versions` answers `Incompatible` (a different
   semantic major against any measured shape), the launch is refused before
   any session process spawns via `DriverError::IncompatibleHarnessVersion`, naming the
   harness, the installed version, and the incompatible measured versions
   masked through the seat's secret bindings. On `dsh` hands seats, another
   major version receives this shared masked refusal rather than the hands
   exact-version allowlist diagnostic, while a same-major version outside the
   allowlist still receives the hands allowlist refusal.
   *Enforcement binding:* `crates/brokkr-drivers/src/drivers.rs`
   (`invoke_driver`), `crates/brokkr-drivers/src/drivers/version_check.rs`,
   `crates/brokkr-drivers/src/adapters.rs` (`dsh_launch_with_gate`),
   and driver tests in `crates/brokkr-drivers/src/drivers/version_check/tests.rs`.

4. **Same-major unmeasured, unreadable, and probe starts proceed.** A
   same-major unmeasured version, a version that cannot be read or compared
   (including a probe that hits its wall-clock deadline or output cap), or a
   probe start (`EngineMessage::Start` with `probe` set, as used by
   `brokkr system probe harness`) lets the launch go on unchanged so
   re-measuring a new major stays possible. No seat-record schema change or
   journaled warning is emitted by this slice.
   *Enforcement binding:* `check_launch_version` probe-start early return and
   compatibility match, bound by tests in
   `crates/brokkr-drivers/src/drivers/version_check/tests.rs`.

5. **Exact session context, pre-spawn refusal precedence, and bounded
   single-probe execution.** The `--version` probe runs through the same
   command builder, resolved executable (resolving relative slash paths against
   the seat's working directory), working directory, staged environment (such
   as `DSH_HOME` and `agy`'s owned `HOME`/`PWD`/`AGY_CLI_DISABLE_AUTO_UPDATE`),
   bound environment variables, and credential removals as the session process.
   OpenCode uses the same clean environment and engine-owned configuration as
   its session. Pi passes the same staged `--agent-dir` to both commands.
   Every refusal the driver makes before spawning a harness child on main
   (including `agy`'s workspace-configuration check, `dsh`'s fixed-environment
   binding check, and `claude`/`codex`'s transcript-home resolution) still runs
   before the major-version probe and spawns no harness child. A scoped
   per-launch cache (`VersionCacheGuard`) ensures at most one `--version` child
   per launch even when `dsh` hands selection, `agy` cold roots, or live resume
   qualification also read the version. The probe enforces both a wall-clock
   deadline (5 seconds) and a stdout byte cap (8 KiB) under the active CPU
   budget, closing stdout and killing and reaping the probe child via
   `stop_harness` on breach and treating the answer as unreadable.
   *Enforcement binding:* `crates/brokkr-drivers/src/adapters/spawn/version.rs`,
   `HarnessDriver::pre_spawn_check`, `HarnessDriver::version_probe_target`, and
   tests in `crates/brokkr-drivers/src/adapters/spawn/version_tests.rs` and
   `crates/brokkr-drivers/src/drivers/version_check/tests.rs`.

## Consequences

- With measured versions sealed, the guard refuses another installed major of
  `claude`, `lanetally`, `codex`, `dsh`, `agy`, `qoder`, `opencode`, and `pi`
  before any session process runs. Probe starts bypass the guard so
  `brokkr system probe harness` can still re-measure the harnesses it supports.
- A hung or runaway `--version` binary cannot stall a seat launch or leak
  unreaped child processes.
- Slice 3 of #1240 remains open to decide whether and how same-major unmeasured
  or unreadable versions are journaled on a seat record.
