# 0151 — Boxed hands for opencode

Status: proposed
Date: 2026-12-10
Built: built

Decision 0075 ruling 4 admits a harness to boxed offices when it can turn
off its native tools and take an MCP server. The opencode 1.19.6 Linux
record shows engine-only MCP carriage on cold and replacement turns
(iso-08 and iso-09), a hands-only tool catalog under either of the
level 3 wildcard controls, and refusal of the scripted native calls in
`l3-scripted-native-slip`.

1. Under decisions 0043 and 0046, a boxed opencode launch requires the
   admitted hands set and uses the existing local `brokkr hands serve`
   binding. The level 3 configuration applies both wildcard controls,
   admits `brokkr_workspace` and keeps external-directory and doom-loop
   requests denied. The standard hands paragraph names that tool.
2. The launch adds `--print-logs`. The driver refuses a captured
   `server unavailable` diagnostic keyed to its hands server before
   accepting the result or checking the export. The refusal carries
   fixed text through existing masking. A turn that uses no tool may
   succeed if its other checks pass.
3. The declaration covers the opencode tool surface measured with the
   sentinel. The real box's reach and a hands server dying mid-turn
   remain unmeasured.
4. The unboxed level 1 launch keeps its configuration and argument
   bytes. The provisional office rules stand. Boxed rejoin is out of
   scope. This change adds no public Rust API or contract version.

[Controller's opencode 1.19.6 record](../evidence/adapters/opencode-cli-1-19.md)
