# Unreleased

Changes merged since v0.17.0 that the next release's notes carry.

## Added

## Changed

- **The journal-only queue commands accept `--store` and fail closed on a
  storage backend** (#1531, decision 0131 R5): `brokkr queue judge`, `move`,
  `hold`, `release`, `repin`, `drop` and `merged` now accept `--store <TARGET>`
  (conflicting with `--db`, with the same precedence over `BROKKR_STORE_URL` as
  `queue list`). Passing `--store sqlite:<path>` acts on that SQLite journal;
  passing `--store fs:<dir>` or `--store postgres://<user>@<host>/<db>` exits
  non-zero before opening any journal or backend, naming the redacted backend
  and whether `--store` or `BROKKR_STORE_URL` named it and citing decision 0131
  R5. The `queue add --store` stderr notice also cites decision 0131 R5.
- **The reserved secret names grow to the loader and start-up classes**
  (#1461, decision 0012 R1): a name is never bindable if it is `PATH`, `IFS`,
  `BASH_ENV`, `ENV` or `NODE_OPTIONS`, or starts with `LD_`, `DYLD_` or
  `BROKKR_`. An operator whose bundle or adapter already declares such a name,
  for example `LD_AUDIT` or `NODE_OPTIONS`, sees it refused at compile or load,
  and `brokkr system secrets set` refuses to store one. No shipped adapter or
  agent declares one.

## Fixed
