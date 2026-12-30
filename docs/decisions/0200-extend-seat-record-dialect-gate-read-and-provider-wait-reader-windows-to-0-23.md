# 0200 — Extend seat-record v1–v8, dialect v1–v2, gate-read v1 and provider-wait v1 reader windows through 0.23

Status: accepted — operator ruled in chat 2026-12-30 (extend twelve 0.21-expiring readers to 0.23 ahead of v0.22.0)
Date: 2026-12-30

Built: built — docs-only lifecycle extension in `docs/guides/versioning.md`; existing readers in `brokkr_store::SeatRecordVersion`, `brokkr_runtime::dialect::SCHEMAS`, `brokkr_core::gate_read::GateReadRecord::read` and `brokkr_core::provider_waits` remain active through the `0.23` minor line
Supersedes in part: 0174
Extends the reader of: contracts/seat-record.v1.schema.json to 0.23
Extends the reader of: contracts/seat-record.v2.schema.json to 0.23
Extends the reader of: contracts/seat-record.v3.schema.json to 0.23
Extends the reader of: contracts/seat-record.v4.schema.json to 0.23
Extends the reader of: contracts/seat-record.v5.schema.json to 0.23
Extends the reader of: contracts/seat-record.v6.schema.json to 0.23
Extends the reader of: contracts/seat-record.v7.schema.json to 0.23
Extends the reader of: contracts/seat-record.v8.schema.json to 0.23
Extends the reader of: contracts/dialect.v1.schema.json to 0.23
Extends the reader of: contracts/dialect.v2.schema.json to 0.23
Extends the reader of: contracts/gate-read.v1.schema.json to 0.23
Extends the reader of: contracts/provider-wait.v1.schema.json to 0.23

## Context

Decision 0082 ruling 3 gives each superseded journal contract a reader window
of three minor lines and enforces it in
`contract_lifecycle::windows::every_reader_window_and_retirement_obeys_ruling_three`.
When the workspace moved from `0.21.0` to `0.22.0` for `v0.22.0` “Huginn”,
twelve journal rows whose `Reader until` stood at `0.21` came due:

- `contracts/seat-record.v1.schema.json` through `contracts/seat-record.v8.schema.json`
- `contracts/dialect.v1.schema.json` and `contracts/dialect.v2.schema.json`
- `contracts/gate-read.v1.schema.json`
- `contracts/provider-wait.v1.schema.json`

Decision 0174 extended eleven of those rows (`seat-record` v1–v8,
`brokkr.dialect` v1–v2 and `provider-wait/v1`) from `0.19` to `0.21` ahead of
`v0.20.0`, scheduling reader retirement or a further extension before bumping
past `0.21`. `gate-read/v1` (last written in `0.18`) reached its `0.21`
deadline by its natural three-minor window.

Retiring those readers inside the `v0.22.0` release cut would drop
readability of existing journals carrying pre-`v9` seat records, `v1`/`v2`
dialect pins, `v1` gate reads or `v1` provider waits, and would require a
breaking product refactor across `brokkr_store::SeatRecordVersion`,
`brokkr_runtime::dialect::SCHEMAS`, `brokkr_core::gate_read::GateReadRecord::read`
and `brokkr_core::provider_waits`. Following decisions 0143 and 0174, the
operator ruled on 2026-12-30 to extend all twelve windows through `0.23`.

## Ruling

1. **Extend the twelve reader windows through `0.23`.** All eight legacy
   `seat-record` schemas (`v1`–`v8`), both legacy `brokkr.dialect` schemas
   (`v1`–`v2`), `gate-read/v1` and `provider-wait/v1` keep their existing
   readers active through the `0.23` minor line
   (`Reader until: 0.23 (decision 0200)` in `docs/guides/versioning.md`).
   This replaces the `0.21` deadline decision 0174 set for the eleven rows
   it extended.
2. **No frozen schema bytes change.** All twelve files under `contracts/`
   keep their exact frozen SHA-256 digests.
3. **Revisit before `0.24`.** Actual reader retirement (or a further
   extension) is scheduled as an explicit slice before bumping the workspace
   past `0.23`.

## Consequences

- `v0.22.0` “Huginn” remains a non-breaking minor release for existing
  journals holding `seat-record/v1`–`v8`, `brokkr.dialect/v1`–`v2`,
  `gate-read/v1` or `provider-wait/v1` records.
- `contract_lifecycle::windows::every_reader_window_and_retirement_obeys_ruling_three`
  passes on `0.22.x` and `0.23.x` (and will fail again upon bumping to
  `0.24.0` unless the readers are retired or extended again).
- Readers in `brokkr_store::SeatRecordVersion`,
  `brokkr_runtime::dialect::SCHEMAS`,
  `brokkr_core::gate_read::GateReadRecord::read` and
  `brokkr_core::provider_waits` are unchanged, and no product source or
  contract byte moves in this docs-only decision.
