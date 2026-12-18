# 0174 — Extend seat-record v1–v8, dialect v1–v2 and provider-wait v1 reader windows through 0.21

Status: accepted — operator ruled in chat 2026-12-18 (extend eleven 0.19-expiring readers to 0.21 ahead of v0.20.0)
Date: 2026-12-18

Built: built — docs-only lifecycle extension in `docs/guides/versioning.md`; existing readers in `brokkr_store::SeatRecordVersion`, `brokkr_runtime::dialect::SCHEMAS` and `brokkr_core::provider_waits` remain active through the `0.21` minor line
Supersedes in part: 0143
Extends the reader of: contracts/seat-record.v1.schema.json to 0.21
Extends the reader of: contracts/seat-record.v2.schema.json to 0.21
Extends the reader of: contracts/seat-record.v3.schema.json to 0.21
Extends the reader of: contracts/seat-record.v4.schema.json to 0.21
Extends the reader of: contracts/seat-record.v5.schema.json to 0.21
Extends the reader of: contracts/seat-record.v6.schema.json to 0.21
Extends the reader of: contracts/seat-record.v7.schema.json to 0.21
Extends the reader of: contracts/seat-record.v8.schema.json to 0.21
Extends the reader of: contracts/dialect.v1.schema.json to 0.21
Extends the reader of: contracts/dialect.v2.schema.json to 0.21
Extends the reader of: contracts/provider-wait.v1.schema.json to 0.21

## Context

Decision 0082 ruling 3 gives each superseded journal contract a reader window
of three minor lines; the test
`contract_lifecycle::windows::every_reader_window_and_retirement_obeys_ruling_three`
(landed in `#361`, PR `#1580`) computes each deadline and enforces the `0.17`
landing floor. When the workspace moved from `0.19.0` to `0.20.0` for
`v0.20.0` “Bilskirnir”, eleven journal rows whose `Reader until` stood at
`0.19` came due:

- `contracts/seat-record.v1.schema.json` through `contracts/seat-record.v8.schema.json`
- `contracts/dialect.v1.schema.json` and `contracts/dialect.v2.schema.json`
- `contracts/provider-wait.v1.schema.json`

Decision 0143 extended nine of those rows (`seat-record` v1–v7 and
`brokkr.dialect` v1–v2) from `0.17` to `0.19` ahead of `v0.18.0`, with
ruling 3 scheduling reader retirement or a further extension before bumping
past `0.19`. `seat-record/v8` and `provider-wait/v1` reached their `0.19`
deadline by the computed window.

Retiring those readers inside the `v0.20.0` release cut would drop
readability of older journals carrying pre-`v9` seat records, `v1`/`v2`
dialect pins or `v1` provider waits, and require a breaking product refactor
(`brokkr_store::SeatRecordVersion`, `brokkr_runtime::dialect::SCHEMAS` and
`brokkr_core::provider_waits`) plus store refusal tests and public API
changes. The operator weighed that slice against a docs-only lifecycle
extension and ruled to extend all eleven windows through `0.21` ahead of
`v0.20.0`.

## Ruling

1. **Extend the eleven reader windows through `0.21`.** All eight legacy
   `seat-record` schemas (`v1`–`v8`), both legacy `brokkr.dialect` schemas
   (`v1`–`v2`) and `provider-wait/v1` keep their existing readers active
   through the `0.21` minor line (`Reader until: 0.21 (decision 0174)` in
   `docs/guides/versioning.md`). This replaces the `0.19` deadline decision
   0143 set for the nine rows it extended.
2. **No frozen schema bytes change.** All eleven files under `contracts/`
   keep their exact frozen SHA-256 digests.
3. **Revisit before `0.22`.** Actual reader retirement (or a further
   extension) is scheduled as an explicit slice before bumping the workspace
   past `0.21`.

## Consequences

- `v0.20.0` “Bilskirnir” remains a non-breaking minor release for existing
  journals holding `seat-record/v1`–`v8`, `brokkr.dialect/v1`–`v2` or
  `provider-wait/v1` records.
- `contract_lifecycle::windows::every_reader_window_and_retirement_obeys_ruling_three`
  passes on both `0.20.x` and `0.21.x` (and will fail again upon bumping to
  `0.22.0` unless the readers are retired or extended again).
- Readers in `brokkr_store::SeatRecordVersion`,
  `brokkr_runtime::dialect::SCHEMAS` and `brokkr_core::provider_waits` are
  unchanged, and no product source or contract byte moves in this docs-only
  decision.
