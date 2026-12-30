# 0190 — A member retry can accept only at its deciding head

Status: proposed
Date: 2026-12-28
Built: built

## Context

A member retry checks the panel's records and repository against one
journal prefix (0093). A peer may move the head during those checks
(0108 ruling 2). The SQLite path used to append the command before
rechecking the fold. The port path could decide the retry from a new
fold with the old panel plan. Issue #1813 requires one outcome for both.

## Rulings

1. Fence the command and disposition together on the sequence and hash
   used for member admission. Keep one command ID through all attempts.
   Return the disposition's own sequence and hash after verifying the
   journal folds. SQLite commits the carried summary in that same
   transaction (0089 ruling 3). Split and served journals keep their
   existing batch and projection semantics (0148 ruling 4).
2. After a conflict, the old plan cannot authorize an acceptance. A
   terminal fold refuses with `AfterTerminal` and writes nothing. At a
   live head record the request and a `lost_fence` rejection. If all
   four fenced attempts lose, report `JournalMoved` with the last
   expected and observed sequences. Only a head conflict permits another
   attempt. A projection error can follow a committed pair.
3. Keep `EngineStore::as_sqlite_mut` available for existing SQLite-only
   callers, including approval and recovery clients. It has no general
   replacement for them yet. Defer formal deprecation until those callers
   can migrate and a removal release can be named (0071 ruling 6).
   Production operator code cannot use that accessor.

## Enforcement

The runtime's `engine::operator::retry::tests` compare the journal and
receipt through separate connections. The CLI layering suite checks the
production operator sources for backend access.
