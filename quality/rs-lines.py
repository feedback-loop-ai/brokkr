#!/usr/bin/env python3
r"""Count Rust code lines (excluding comments and blank lines) per file.

Reads repository-relative file paths from stdin (one path per line) and
prints ``%6d %s`` lines matching ``quality/file-lines.txt``.

A line counts as a code line iff it contains at least one non-whitespace
character (per Rust ``Pattern_White_Space``) outside comments and any
leading ``rustc`` shebang line (after an optional UTF-8 BOM). The scanner
tracks Rust line comments (``//``, ``///``, ``//!``), nested block comments
(``/* ... */``, ``/** ... */``, ``/*! ... */``), normal/byte/C string
literals with backslash escapes and line continuations, raw/raw-byte/raw-C
string literals (``r"..."``, ``r#"..."#``, ``br#"..."#``, ``cr#"..."#``),
and char/byte literals (``'a'``, ``'"'``, ``'\''``, ``'\x22'``,
``'\u{0022}'``) without confusing them with lifetimes (``'a``, ``'_``,
``'static``). Unterminated comments or string literals are refused
fail-closed.
"""

from __future__ import annotations

import sys

_NORMAL = 0
_BLOCK_COMMENT = 1
_STRING = 2
_RAW_STRING = 3

# Rust Pattern_White_Space (The Rust Reference, § Whitespace).
_RUST_WHITESPACE = frozenset("\t\n\x0b\x0c\r \u0085\u200e\u200f\u2028\u2029")


def _shebang_end(src: str, n: int) -> int:
    """If ``src`` begins with a Rust shebang, return the index past line 1, else 0.

    Matches ``rustc_lexer::strip_shebang``: a leading ``#!`` (with no preceding
    whitespace) is stripped to the end of its line unless the first token after
    ``#!`` that is neither Rust ``Pattern_White_Space`` nor a non-doc comment
    is ``[``.
    """
    if not src.startswith("#!"):
        return 0
    j = 2
    while j < n:
        ch = src[j]
        if ch in _RUST_WHITESPACE:
            j += 1
        elif src.startswith("//", j):
            # Non-doc line comment iff not `//!` and not `///` (unless `////...`).
            if j + 2 < n and src[j + 2] == "!":
                break
            if j + 2 < n and src[j + 2] == "/" and (j + 3 >= n or src[j + 3] != "/"):
                break
            nl = src.find("\n", j + 2)
            if nl == -1:
                j = n
                break
            j = nl + 1
        elif src.startswith("/*", j):
            # Non-doc block comment iff not `/*!` and not `/**` (unless `/**/`, `/***...`).
            if j + 2 < n and src[j + 2] == "!":
                break
            if (
                j + 2 < n
                and src[j + 2] == "*"
                and (j + 3 >= n or src[j + 3] not in ("*", "/"))
            ):
                break
            depth = 1
            j += 2
            while j < n and depth > 0:
                if src.startswith("/*", j):
                    depth += 1
                    j += 2
                elif src.startswith("*/", j):
                    depth -= 1
                    j += 2
                else:
                    j += 1
            if depth > 0:
                break
        else:
            break
    if j < n and src[j] == "[":
        return 0
    nl = src.find("\n", 2)
    return n if nl == -1 else nl + 1


def _raw_string_open(src: str, i: int, n: int) -> tuple[int, int] | None:
    """If src[i:] opens a Rust raw string (r, br, cr + #* + "), return (hashes, next_i)."""
    ch = src[i]
    if ch == "r":
        j = i + 1
    elif ch in ("b", "c") and i + 1 < n and src[i + 1] == "r":
        j = i + 2
    else:
        return None
    hashes = 0
    while j < n and src[j] == "#":
        hashes += 1
        j += 1
    if j < n and src[j] == '"':
        return hashes, j + 1
    return None


def _char_literal_end(src: str, i: int, n: int) -> int | None:
    """If src[i:] is a Rust char literal ('...' starting at i), return index past closing '."""
    if i + 2 >= n:
        return None
    nxt = src[i + 1]
    if nxt == "\\":
        j = i + 2
        esc = src[j]
        if esc == "u" and j + 1 < n and src[j + 1] == "{":
            k = j + 2
            while k < n and src[k] not in ("}", "\n", "\r"):
                k += 1
            if k + 1 < n and src[k] == "}" and src[k + 1] == "'":
                return k + 2
            return None
        if esc == "x":
            if (
                j + 3 < n
                and src[j + 1] not in ("\n", "\r")
                and src[j + 2] not in ("\n", "\r")
                and src[j + 3] == "'"
            ):
                return j + 4
            return None
        if esc not in ("\n", "\r") and j + 1 < n and src[j + 1] == "'":
            return j + 2
        return None
    if nxt not in ("'", "\n", "\r") and src[i + 2] == "'":
        return i + 3
    return None


def count_code_lines(src: str) -> int:
    """Count lines in Rust source ``src`` with non-whitespace outside comments."""
    if src.startswith("\ufeff"):
        src = src[1:]
    n = len(src)
    i = _shebang_end(src, n)
    state = _NORMAL
    block_depth = 0
    raw_end = ""
    has_code = False
    prev_is_ident = False
    code_lines = 0

    while i < n:
        ch = src[i]
        if ch == "\n":
            if has_code:
                code_lines += 1
                has_code = False
            if state == _NORMAL:
                prev_is_ident = False
            i += 1
            continue

        if state == _NORMAL:
            if ch == "/" and i + 1 < n:
                nxt = src[i + 1]
                if nxt == "/":
                    nl = src.find("\n", i + 2)
                    if nl == -1:
                        break
                    i = nl
                    prev_is_ident = False
                    continue
                if nxt == "*":
                    state = _BLOCK_COMMENT
                    block_depth = 1
                    i += 2
                    prev_is_ident = False
                    continue
            if ch == '"':
                state = _STRING
                has_code = True
                prev_is_ident = False
                i += 1
                continue
            if ch == "'":
                end = _char_literal_end(src, i, n)
                has_code = True
                prev_is_ident = False
                i = end if end is not None else i + 1
                continue
            if not prev_is_ident and ch in ("r", "b", "c"):
                opened = _raw_string_open(src, i, n)
                if opened is not None:
                    hashes, i = opened
                    raw_end = "#" * hashes
                    state = _RAW_STRING
                    has_code = True
                    prev_is_ident = False
                    continue
            if ch in _RUST_WHITESPACE:
                prev_is_ident = False
            else:
                has_code = True
                prev_is_ident = ch.isalnum() or ch == "_"
            i += 1
        elif state == _BLOCK_COMMENT:
            if ch == "/" and i + 1 < n and src[i + 1] == "*":
                block_depth += 1
                i += 2
            elif ch == "*" and i + 1 < n and src[i + 1] == "/":
                block_depth -= 1
                i += 2
                if block_depth == 0:
                    state = _NORMAL
                    prev_is_ident = False
            else:
                i += 1
        elif state == _STRING:
            if ch == "\\":
                has_code = True
                i += 2 if (i + 1 < n and src[i + 1] not in ("\n", "\r")) else 1
            elif ch == '"':
                has_code = True
                state = _NORMAL
                prev_is_ident = False
                i += 1
            else:
                if ch not in _RUST_WHITESPACE:
                    has_code = True
                i += 1
        else:  # _RAW_STRING
            if ch == '"' and src.startswith(raw_end, i + 1):
                has_code = True
                i += 1 + len(raw_end)
                state = _NORMAL
                prev_is_ident = False
            else:
                if ch not in _RUST_WHITESPACE:
                    has_code = True
                i += 1

    if state == _BLOCK_COMMENT:
        raise ValueError("unterminated block comment")
    if state == _STRING:
        raise ValueError("unterminated string literal")
    if state == _RAW_STRING:
        raise ValueError("unterminated raw string literal")
    if has_code:
        code_lines += 1
    return code_lines


def main() -> int:
    for raw in sys.stdin:
        path = raw.rstrip("\r\n")
        if not path:
            continue
        try:
            with open(path, "r", encoding="utf-8", newline="") as handle:
                count = count_code_lines(handle.read())
        except (OSError, UnicodeDecodeError, ValueError) as exc:
            sys.stderr.write(f"rs-lines: {path}: {exc}\n")
            return 1
        sys.stdout.write(f"{count:6d} {path}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
