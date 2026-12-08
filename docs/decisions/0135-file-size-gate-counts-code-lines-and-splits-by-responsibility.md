# 0135 — File-size gate counts Rust code lines and requires responsibility-driven splits

Status: accepted — operator ruled in chat 2026-12-06
Date: 2026-12-04

Built: built — #1518: `quality/rs-lines.py` counts Rust code lines, `quality/file-lines.txt` is re-baselined, `docs/house-rules.md` and the implementer/correctness-review charters forbid doc-comment trimming and mechanical `impl` scatter, and `crates/brokkr-protocol/src/process.rs` docs are restored
Amends: 0071

## Context

Decision 0071 ruling 4 sets file-size
ceilings of 800 lines per production file and 2,000 lines per test file,
ratcheted by `quality/ratchet.sh` against `quality/file-lines.txt`. Until
#1518, `quality/lib.sh` measured raw line counts (`wc -l`), counting
documentation comments and blank lines against the ceiling.

Counting comments against the file-size ceiling created two perverse
incentives (#1518):

1. Implementers trimmed doc comments or compressed identifiers to squeeze a
   file under 800 raw lines (as happened in
   `crates/brokkr-protocol/src/process.rs`), erasing design rationale without
   reducing complexity.
2. When a file crossed the ceiling, implementers mechanically sliced one
   type's `impl Foo` methods across sibling files instead of extracting a
   cohesive, state-owning responsibility boundary.

A first pass replaced `wc -l` with a line-based `awk` regex that skipped lines
matching `//`. Review found two defects in a line-based regex:

- **Fail-open on multi-line literals:** a line inside a multi-line string or
  raw string (`r#"..."#`) that begins with `//` (for example,
  `//server/share"#; fn run() {}`) was dropped as a comment, allowing an
  801-code-line file to measure 800.
- **Block doc comments counted as code:** `/*! ... */` and `/** ... */` block
  comments (and nested `/* ... */` comments) were still counted as code.

## Decision

This decision amends decision 0071 ruling 4's file-size ceiling with four rules:

1. **Code lines only, measured by a Rust-aware scanner.** The 800-line
   production ceiling and 2,000-line test ceiling in `quality/ceilings.json`
   measure code lines, not raw lines. A line counts as a code line iff it
   contains at least one non-whitespace character outside comments.
   `quality/lib.sh` delegates counting to `quality/rs-lines.py`, a
   state-machine scanner that tracks:
   - line comments (`//`, `///`, `//!`),
   - nested block comments (`/* ... */`, `/** ... */`, `/*! ... */`),
   - normal, byte, and C string literals (`"..."`, `b"..."`, `c"..."`) with
     backslash escapes and line continuations,
   - raw, raw-byte, and raw-C string literals (`r"..."`, `r#"..."#`,
     `br#"..."#`, `cr#"..."#`),
   - char and byte literals (`'a'`, `'"'`, `'\''`, `'\x22'`, `'\u{0022}'`)
     distinguished from lifetimes (`'a`, `'_`, `'static`).

   Lines inside multi-line strings or raw strings that begin with `//` count
   as code. Lines containing only comments and whitespace do not. Unterminated
   block comments or string literals, unreadable files, and invalid UTF-8 are
   refused fail-closed.

2. **Never trim documentation or compress identifiers for a ceiling.**
   `docs/house-rules.md`, `agents/charters/implementer.md`, and
   `agents/charters/implementer-sdd.md` forbid trimming doc comments or
   compressing identifiers to clear a file-size ceiling. Because comments are
   excluded from the count, deleting docs buys zero headroom.

3. **Split along cohesive responsibility and state-owning boundaries.** When a
   file grows past its ceiling, split it by giving the new module its own
   type, invariants, or clean seam — never by mechanically slicing one type's
   `impl` blocks across sibling files. `agents/charters/review-correctness.md`
   and `docs/house-rules.md` rate doc-comment trimming and god-struct `impl`
   scatter as `medium` findings under decision 0071 ruling 4.

4. **Baseline migration.** `quality/file-lines.txt` is re-baselined on the
   code-line metric via `quality/measure.sh` / `quality/lib.sh`. Existing
   files above their ceiling remain grandfathered at their baseline and may
   not grow past it. `quality/rs-lines.py` is registered as a `rule` in
   `quality/ratchet.sh`'s table so changes to the scanner require a `Ruling:`
   line.

## Consequences

- Adding or restoring doc comments never trips `quality/ratchet.sh files`, and
  deleting doc comments never creates headroom.
- Comment-like tokens inside multi-line raw or normal strings cannot make the
  file-size gate fail open.
- `crates/brokkr-protocol/src/process.rs` keeps its full documentation at 608
  code lines, well within the 800-code-line ceiling.
