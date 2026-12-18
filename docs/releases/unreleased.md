# Unreleased

Changes merged since v0.20.0 that the next release's notes carry.

## Added

- **A Qoder CLI seat holds boxed hands** (#1235). The example adapter
  declares `"hands": {"workspace": []}` and its cold and replacement
  shapes boxed, measured on Qoder CLI 1.1.95 on Linux; its shapes without
  hands and its carriage now cite 1.1.95 too. Where a site boxes its
  hands, `brokkr driver qoder` launches `--permission-mode dont_ask`,
  `--tools ""` and one grant, the engine's `workspace` tool, beside the
  engine's server alone; a boxed seat that passes `--allowed-tools` of
  its own is refused before Qoder starts. Qoder does not fail closed, so
  the driver does: a boxed turn whose init does not show the engine's
  server `connected`, or shows any other server or tool, is refused, and
  one that records a permission denial, or a tool error saying the
  engine's server is not connected on a call of the engine's tool, fails;
  it succeeds only on a result row whose `permission_denials` is an empty
  list. A boxed seat on a host or shape with no measured boxed shape is
  refused when its bundle compiles, whichever way the MCP fence stands, and
  again at launch, never launched with Qoder's own tools; under the standing
  fence macOS refuses it while a seat without hands waits on the fence as
  before. The shared major-version guard refuses a different major and lets
  a same-major drift such as 1.1.101 launch, with `brokkr doctor` warning
  against the measured 1.1.95 for the controller to re-measure. The unboxed
  seat is unchanged, the seat stays provisional and untrusted, its egress
  stays `uncontracted` and its `judges` stay empty; decision 0115 (proposed)
  records the rules ([Qoder boxed
  hands](../guides/provider-adapters.md#qoder-boxed-hands)).

## Changed

## Fixed
