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

## Fixed
