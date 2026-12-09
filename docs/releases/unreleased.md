# Unreleased

Changes merged since v0.18.0 that the next release's notes carry.

## Added

- **Antigravity CLI tool calls in the journal**
  ([#1269](https://github.com/feedback-loop-ai/brokkr/issues/1269), slice 2).
  Each native tool call of an `agy` seat that runs (or fails after the gate
  admitted it) enters the journal as a `seat-turn` row, and each `search_web`
  call under a `web-search` grant is stamped with its tool, capability,
  dialect and attempt-owned call id. Its search query and tool arguments are
  not journaled, by the seat record's rule, and MCP calls through
  `call_mcp_tool` are not observed by this reader.

## Changed

- **Seat launches refuse installed harnesses of another major version**
  ([#1240](https://github.com/feedback-loop-ai/brokkr/issues/1240)
  slice 2). During compilation and dispatch, `brokkr-runtime` seals each
  serving adapter's distinct `measured_on.version` values into
  `SealedIsolation.measured_versions` (empty when an adapter declares no
  MCP shapes). Before spawning a session, every built-in model driver
  (`claude`, `lanetally`, `codex`, `dsh`, `agy` and `qoder`) checks the
  installed executable once with the bounded `--version` probe — reusing
  any single `--version` probe already taken for `dsh` hands selection,
  `agy` cold roots or live resume qualification — through the shared
  `brokkr_protocol::adapter_data::assess_harness_versions` rule also
  called by `brokkr doctor`. A different semantic major against any
  measured shape refuses the launch before any session spawns, naming the
  harness, installed version and incompatible measured versions masked
  through the seat's secret bindings. Same-major unmeasured versions and
  unreadable `--version` answers continue launching without recording
  anything new; probe starts (`EngineMessage::Start` with `probe` set)
  are never refused so re-measuring a new major stays possible; plans
  with no measured versions are exempt from the major-version guard
  (spawning no major-guard probe); the launch `--version` probe runs in
  the session's exact resolved executable, working directory, staged
  environment, and bindings after pre-spawn refusals under a 5-second
  wall-clock deadline and 8 KiB output cap; on `dsh` hands seats another
  major receives the shared masked refusal while a same-major version
  outside the allowlist still receives `dsh`'s exact-version refusal;
  and `doctor`'s output is unchanged.

## Fixed
