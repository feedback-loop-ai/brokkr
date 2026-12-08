# Unreleased

Changes merged since v0.18.0 that the next release's notes carry.

## Added

- **Boxed Codex resume (`boxed-workspace`) and `codex-cli 0.166.0` qualification**
  (proposed decision 0056 addendum of 2026-12-08): `brokkr_protocol::adapter_data`
  now defines `CodexRejoinStanding` and `CODEX_REJOIN_STANDINGS` binding
  `("harness", "none")` and `("not applicable", "none")` to `work-site` and
  `("namespace", "boxed")` to `boxed-workspace`. `adapters/codex.json` pins both
  shapes to `codex-cli 0.166.0` with all four MCP/confinement axes measured on
  Linux (`docs/evidence/adapters/codex-resume-0-166.md`, recording `0.174.0`
  beside it) and `-c web_search="disabled"` measured on resume. Boxed Codex
  rejoins require sealed serving inputs, sealed `namespace` boxed hands, the
  `read-only` sandbox class, and verified engine-origin `Origin::Hands`
  provenance for the three `mcp_servers.brokkr.*` `-c` pairs; `codex_resume_blocker`
  stays unchanged for all non-hands tokens and `check_final` / `serving_command`
  rebuilds the exact boxed `exec resume` command.

## Changed

## Fixed

- **Prevent cumulative `turn.completed.usage` double-counting on `codex exec resume`**
  (proposed decision 0056 addendum of 2026-12-08): `codex-cli 0.166.0` and
  `0.174.0` emit session-cumulative `total_token_usage` in `turn.completed.usage`
  during `codex exec resume --json`. `CodexDriver` now snapshots the unique
  pre-resume rollout's last `token_count` `total_token_usage` via a bounded,
  non-symlink-following walk under `CODEX_HOME/sessions`, subtracts the prior
  baseline with strict `u64` `checked_sub` across every counter on each resumed
  `turn.completed`, advances the baseline after each accepted turn, fails closed
  (emitting no token counts) on missing, duplicate, symlinked, oversize,
  malformed, or regressing data, and resets to `Cold` on a rejected rejoin's
  cold replacement.
