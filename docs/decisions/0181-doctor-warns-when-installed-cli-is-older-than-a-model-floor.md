# 0181 — Doctor warns when an installed CLI is older than a model's minimum version floor

Status: proposed
Date: 2026-12-27
Built: built

## Context

Some harness models require a newer CLI version than other models served by the
same adapter. When a host carries an older CLI, `brokkr doctor` previously gave
no advance warning: the seat started, the harness failed a few seconds into its
first turn, and the engine recorded an indeterminate effect and parked the run
on `awaiting_operator`, leaving the cause visible only in the harness's own
session file (issue #1715).

Measured on Linux with a ChatGPT login on 2026-12-12: `gpt-6.3-astra` answers
on Codex CLI 0.177.1 and 0.177.3, while 0.174.0 and 0.177.0 refuse it with
`model_not_found` ("The 'gpt-6.3-astra' model is not supported when using Codex
with a ChatGPT account"); `gpt-6.2-sol` answers on 0.166.0. Issue #1700 moved
Codex's `astra` alias to `gpt-6.3-astra`, and on 2026-12-13 the operator ruled
that `brokkr doctor` warns when the installed Codex CLI is older than a model
the adapter names needs.

## Rulings

1. **Per-model `min_cli_version` declaration and load-time validation.** An
   adapter's `models` map may represent a model alias either as a bare concrete
   model id string or as a closed object carrying `"id"` alongside an optional
   `"min_cli_version"` and an optional `"measured"` prose note. Every declared
   `min_cli_version` is validated at adapter load as a plain, canonical
   major.minor.patch version (ASCII digits with no leading zeros on multi-digit
   components, no pre-release or build suffix, within `recordable_version`'s
   80-byte bound). Invalid floors fail adapter load closed with a typed error.
   *Enforcement binding:* `brokkr_protocol::adapter_data::is_plain_version`,
   `crates/brokkr-runtime/src/agents/load/models.rs`, and adapter loader tests
   in `crates/brokkr-runtime/tests/library_data.rs`.

2. **One protocol floor comparator with semantic pre-release ordering.** Floor
   comparison lives once in `brokkr-protocol` (`compare_version_floor`,
   returning `VersionFloor::{Meets, Older, CannotCompare}`), reusing the same
   comparable major.minor.patch grammar and `recordable_version` gate as
   `compare_harness_version` (decision 0071 ruling 5). Numeric components
   compare as unbounded non-negative integers so 0.174.0 < 0.177.1 and
   0.177.1 < 0.1000.0. When the numeric triple equals the floor, a `-`
   pre-release suffix answers `Older` (`0.177.1-rc.1` < `0.177.1`) while a `+`
   build metadata suffix answers `Meets` (`0.177.1+build.2` >= `0.177.1`). Any
   observed version that fails `recordable_version` or the comparable grammar,
   or any floor that fails `is_plain_version`, answers `CannotCompare`.
   *Enforcement binding:* `crates/brokkr-protocol/src/adapter_data/version.rs`
   and unit tests in `crates/brokkr-protocol/src/adapter_data/version/tests.rs`.

3. **Advisory `brokkr doctor` warnings across all `VersionFloor` outcomes.**
   `brokkr doctor` checks every model alias declaring `min_cli_version` in
   alias order and matches `VersionFloor` exhaustively (decision 0071 ruling 2).
   It emits an advisory `warn` row (never `MISSING`, leaving `doctor` healthy,
   consistent with decision 0149's same-major drift rule) naming the alias,
   `Safe`-escaped concrete model id, declared floor, and observed reason:
   - `VersionFloor::Meets`: silent.
   - `VersionFloor::Older`: `(installed <token>)`.
   - `VersionFloor::CannotCompare`: `(observed '<token>' cannot be compared)`.
   - Unreadable version (`token == None`): `(no version could be read from the
     binary's answer)`.
   For an adapter with model floors and no measured MCP shapes, a blank-first-line
   `--version` answer with a parsed token on a later line stays answered so the
   floor is checked, while a blank, tokenless answer downgrades to
   `Probed::Silent` ("printed no version") so doctor never prints a version-less
   `ok` row.
   *Enforcement binding:* `crates/brokkr-cli/src/doctor/providers.rs`,
   `crates/brokkr-cli/src/doctor/providers/version_check.rs`, and tests in
   `crates/brokkr-cli/src/doctor/providers/version_tests.rs`.

4. **Shipped Codex `astra` floor and scaffold parity.** `adapters/codex.json`
   declares `"min_cli_version": "0.177.1"` with the 2026-12-12 measurement on
   `astra` (`gpt-6.3-astra`), and `brokkr init`'s Codex scaffold carries the
   same model entry verbatim, held equal to `adapters/codex.json` by tests
   (decision 0071 ruling 5).
   *Enforcement binding:* `adapters/codex.json`,
   `crates/brokkr-cli/src/init/adapters.rs`,
   `crates/brokkr-cli/src/init/tests.rs`
   (`scaffolded_model_entries_and_cli_floors_match_shipped_adapters`), and
   `crates/brokkr-cli/tests/init_doctor.rs` (`assert_shipped_mcp_facts`).

## Consequences

- Operators running `brokkr doctor` against Codex CLI 0.174.0, 0.177.0, or
  0.177.1-rc.1 see a clear warning before launching a run that `astra`
  (`gpt-6.3-astra`) needs CLI 0.177.1 or later, while doctor stays healthy.
- Unreadable or non-comparable `--version` answers never silently pass a
  declared model floor.
- Seat launch-time floor reporting (the optional third item in issue #1715) is
  outside this ruling and requires no change under `contracts/`.
