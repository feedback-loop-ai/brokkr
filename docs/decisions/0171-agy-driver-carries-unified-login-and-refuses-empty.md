# 0171 — Agy driver carries unified login and refuses empty login files

Status: proposed
Date: 2026-12-14

Built: built

## Context

In [#1720](https://github.com/feedback-loop-ai/brokkr/issues/1720), Antigravity
CLI 1.5.30 sign-in writes
`~/.gemini/antigravity-cli/antigravity-oauth-token-unified` and leaves
`~/.gemini/antigravity-cli/antigravity-oauth-token` empty, while `agy` still
reads `antigravity-oauth-token`. Previously, `home::made()` checked only that
`antigravity-oauth-token` existed (regardless of byte length) and linked that
path into the engine HOME. As a result, every seat on 1.5.30 launched signed
out, and a 0-byte `antigravity-oauth-token` with no unified login passed
preflight only to wait 60 seconds before failing signed out.

Alternatives weighed:

1. **Read or parse token file contents.** Rejected: the driver must never read
   operator credentials.
2. **Link both filenames into the engine HOME.** Rejected: `agy` 1.5.30 reads
   `antigravity-oauth-token`, so linking the chosen file at
   `antigravity-oauth-token` is the smallest surface that carries the login.
3. **Keep existence-only preflight on the legacy name.** Rejected: a 0-byte
   legacy file with no unified file would still pass preflight and fail after
   launch instead of refusing before an engine HOME is created.

## Rulings

1. **Non-empty login file selection.** Before creating an engine HOME,
   `home::made()` chooses the operator's login file by inspecting metadata
   length only (never reading either file's content): if
   `~/.gemini/antigravity-cli/antigravity-oauth-token` exists with nonzero
   length, it is chosen; otherwise, if
   `~/.gemini/antigravity-cli/antigravity-oauth-token-unified` exists with
   nonzero length, the unified file is chosen. `home::furnished()` continues to
   link the chosen target at
   `<engine HOME>/.gemini/antigravity-cli/antigravity-oauth-token`.
   Enforcement binding: `crates/brokkr-drivers/src/adapters/agy/home.rs`
   (`made`, `operator_login`, `furnished`) and
   `crates/brokkr-drivers/src/adapters/agy/tests.rs`
   (`the_engine_home_login_selection_carries_unified_and_refuses_empty`).
2. **Pre-launch refusal of empty or absent logins.** When neither
   `antigravity-oauth-token` nor `antigravity-oauth-token-unified` exists with
   nonzero length under the operator's HOME, `home::made()` refuses the launch
   with the existing `LaunchError::SignedOut` variant before creating the
   engine HOME parent or directory. Both the pre-launch `LaunchError::SignedOut`
   message and the post-stream `not_logged_in` refusal (`fold::signed_out`)
   instruct the operator to run `agy` and sign in and name both
   `antigravity-oauth-token` and `antigravity-oauth-token-unified` (with the
   pre-launch error naming `~/.gemini/antigravity-cli/` and `fold::signed_out`
   staying within `REFUSAL_TEXT_LIMIT` behind any `NAMED` 40-char status).
   Enforcement binding: `crates/brokkr-drivers/src/adapters/agy/home.rs`,
   `crates/brokkr-drivers/src/adapters/agy/errors.rs`,
   `crates/brokkr-drivers/src/adapters/agy/fold.rs`,
   `crates/brokkr-drivers/src/adapters/agy/tests.rs`,
   `crates/brokkr-drivers/src/adapters/agy/tests/resolved.rs`, and
   `crates/brokkr-cli/tests/agy_driver.rs`.
3. **Unchanged boundaries.** Neither login file's content is read or logged, no
   new public error variant or API item is added, no frozen contract changes,
   and all other harnesses are untouched.

## Consequences

- Operators signed in on Antigravity CLI 1.5.30 (where the legacy file is empty
  and the unified file is non-empty) have the unified file linked into the
  engine HOME at `antigravity-oauth-token` without manual workarounds.
- An empty legacy `antigravity-oauth-token` with no non-empty
  `antigravity-oauth-token-unified` is now refused immediately as
  `LaunchError::SignedOut` before any engine HOME directory is created.
- The `not_logged_in` refusal text fits whole inside `REFUSAL_TEXT_LIMIT`
  behind any `NAMED` (40-char) status, keeping both login filenames intact.
