# Unreleased

Changes merged since v0.18.0 that the next release's notes carry.

## Added

- **Native `dsh 0.2.2-rc.5` `--json --session-id` session resume (`headless-boxed` and `headless-work`)**
  (proposed decision 0056 addendum of 2026-12-08, `docs/evidence/adapters/dsh-resume-0-2-2.md`):
  `brokkr driver dsh` now supports native `0.2.2-rc.5` headless session resume
  via `DshStreamMode::NativeJson` (`--json`, `--session-id <id>`, and
  `--approval-policy never`, preserving inherited `DSH_PERMISSION_MODE` per
  decision 0054 ruling 2) bound to the typed standing table `DshRejoinStanding`
  / `DSH_REJOIN_STANDINGS` and shared `plain_dsh_session_id` grammar in
  `brokkr-protocol` (`HeadlessBoxedNamespace` -> `headless-boxed`,
  `HeadlessWork` -> `headless-work`). Each visit stages a brand-new empty
  engine-only `DSH_HOME` (cleaned up on drop for warm visits while retaining
  Visit 1's transcript-owning home), validates the originating retained
  `session.v4.jsonl` root under `ENGINE_HOMES` with symlink/TOCTOU `(dev, ino)`
  protection, enforces `originating_boundary` (no cross-standing rejoin),
  gates warm spawn on the pre-spawn census and continues post-confirmation
  sibling-root censusing through exit, keeps 102-row `--dump-config` composition gating
  (`tool-agent-team`, `tool-executor-ptc`, and 10 native tool rows disabled)
  and post-run `startup_gate` active on cold and warm boxed launches, and
  refuses seat-authored `--session-id`, `--permission-mode`,
  `--approval-policy`, `--add-dir`, and `--json` before any provider work. The
  legacy `0.1.5-rc.1` `extensions/dsh/plugin-cli-session/` route remains intact
  when `identity.wrapper_digest` is declared. `adapters/dsh.json` pins
  `headless-boxed` (all four MCP confinement axes `measured`) and
  `headless-work` (`store_read: unsupported`) to `0.2.2-rc.5` on Linux.
  Both require an explicit `deepseek-official/deepseek-flash` pin on the
  built-in route, and `headless-work` also admits `dashscope/qwen4-max` with
  the byte-identical measured overlay. Non-Linux hosts and unlisted routes
  decline cold with `resume_refusal: "restrictions-unavailable"`. An absent or
  different model pin on an admitted route or an unverified overlay declines
  with `unverified-harness`.

## Changed

## Fixed
