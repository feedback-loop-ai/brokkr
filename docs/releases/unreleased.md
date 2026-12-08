# Unreleased

Changes merged since v0.18.0 that the next release's notes carry.

## Added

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
