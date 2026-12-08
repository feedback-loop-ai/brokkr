# 0143 — Extend seat-record v1–v7 and dialect v1–v2 reader windows through 0.19

Status: accepted — operator ruled in chat 2026-12-08 (extend nine 0.17-expiring readers to 0.19 ahead of v0.18.0)
Date: 2026-12-08

Built: built — docs-only lifecycle extension in `docs/guides/versioning.md`; existing readers in `brokkr_store::SeatRecordVersion` and `brokkr_runtime::dialect::SCHEMAS` remain active through the `0.19` minor line
Extends the reader of: contracts/seat-record.v1.schema.json to 0.19
Extends the reader of: contracts/seat-record.v2.schema.json to 0.19
Extends the reader of: contracts/seat-record.v3.schema.json to 0.19
Extends the reader of: contracts/seat-record.v4.schema.json to 0.19
Extends the reader of: contracts/seat-record.v5.schema.json to 0.19
Extends the reader of: contracts/seat-record.v6.schema.json to 0.19
Extends the reader of: contracts/seat-record.v7.schema.json to 0.19
Extends the reader of: contracts/dialect.v1.schema.json to 0.19
Extends the reader of: contracts/dialect.v2.schema.json to 0.19

## Context

Decision 0082 ruling 3 sets a three-minor-line reader window for superseded
journal contracts, with landing floor `0.17` enforced by
`contract_lifecycle::windows::every_reader_window_and_retirement_obeys_ruling_three`
(landed in `#361` / PR `#1580`). During `v0.18.0` “Svalinn” release
preparation, bumping the workspace from `0.17.0` to `0.18.0` surfaced nine
superseded journal contract rows whose `Reader until` deadline stood at `0.17`:

- `contracts/seat-record.v1.schema.json` through `contracts/seat-record.v7.schema.json`
- `contracts/dialect.v1.schema.json` and `contracts/dialect.v2.schema.json`

Retiring those readers inside the `v0.18.0` release cut would drop readability
of older journals carrying pre-`v8` seat records or `v1`/`v2` dialect pins and
require a breaking product refactor (`brokkr_store::SeatRecordVersion` and
`brokkr_runtime::dialect::SCHEMAS`) plus store refusal tests and public API
changes.

## Ruling

1. **Extend the nine reader windows through `0.19`.** All seven legacy
   `seat-record` schemas (`v1`–`v7`) and both legacy `brokkr.dialect` schemas
   (`v1`–`v2`) keep their existing readers active through the `0.19` minor line
   (`Reader until: 0.19 (decision 0143)` in `docs/guides/versioning.md`).
2. **No frozen schema bytes change.** All nine files under `contracts/` keep
   their exact frozen SHA-256 digests.
3. **Revisit before `0.20`.** Actual reader retirement (or a further extension)
   is scheduled as an explicit slice before bumping the workspace past `0.19`.

## Consequences

- `v0.18.0` “Svalinn” remains a non-breaking minor release for existing
  journals holding `seat-record/v1`–`v7` or `brokkr.dialect/v1`–`v2` records.
- `contract_lifecycle::windows::every_reader_window_and_retirement_obeys_ruling_three`
  passes on both `0.17.x` and `0.18.x` (and will fail again upon bumping to
  `0.20.0` unless the readers are retired or extended again).
- The two existing `0.17` deprecation notices (flat CLI aliases in `#1169` and
  `brokkr_hands::hands::mcp_config`) are likewise carried into `v0.18.0` and
  documented in its release notes for removal in a follow-up slice.
