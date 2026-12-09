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

- **Claude Code `2.1.336` session resumption qualified on Linux** (#226):
  `adapters/claude.json` qualifies `resume.boxed-workspace` on Linux
  `namespace` for Claude Code `2.1.336`. The declaration omits `container`
  (built per decision 0142) and macOS `seatbelt`. The engine refuses boxed
  `seatbelt` runs with `EngineError::UnbuiltBoundary` before launch.
  A fresh, unoffered visit that reaches the driver on an omitted boundary
  retains no root and launches cold with no offer or `resume_refusal`.
  The same version qualifies `resume.work-site` (`not applicable`,
  `hands: "none"`). Both shapes have matching `mcp.shapes` resume rows
  backed by the 4-axis live qualification record in
  `docs/evidence/adapters/claude-resume-2-1-336.md`. The `brokkr init`
  scaffolds keep both shapes `unmeasured` (`boxed-workspace` with
  `boundaries: ["namespace", "seatbelt", "container"]` and `work-site` with
  `boundaries: ["not applicable"]`).
  The driver declines an offered kept root and launches cold with
  `resume_refusal: "restrictions-unavailable"` on an omitted boundary or when a
  restriction prerequisite is missing, such as the MCP isolation row on a
  supported `namespace` standing.

## Changed

## Fixed
