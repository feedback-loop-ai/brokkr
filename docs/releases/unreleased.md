# Unreleased

Changes merged since v0.18.0 that the next release's notes carry.

## Added

- **Antigravity CLI tool calls in the journal**
  ([#1269](https://github.com/feedback-loop-ai/brokkr/issues/1269), slice 2).
  A native tool call of an `agy` seat enters the journal as a `seat-turn` row
  only once its step reads a terminal state (`DONE`, or `ERROR` after the gate
  admitted it; a call left at `ACTIVE` yields no row), and a `search_web` call
  is stamped with its tool, capability, dialect and attempt-owned call id only
  under a held `web-search` capability (an unheld call is refused and yields no
  checkpoint). Its search query and tool arguments are not journaled, by the
  seat record's rule, and MCP calls through `call_mcp_tool` are not observed
  by this reader. The step reader reads `tool_name` strictly (rejecting any
  non-string, including `null`, when present), no longer reads `tool_info` or
  cold-turn `step_update.usage` (still reading `usage` on a confirmed rejoin),
  and counts any emitted tool `seat-turn` row as work begun on the seat
  alongside a finished answer.

## Changed

## Fixed
