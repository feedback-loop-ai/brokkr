# 0197 — DSH transcript version admission snapshot

Status: proposed
Date: 2026-12-27
Built: unbuilt (#1737) — pending operator adoption of the restatement
Supersedes in part: 0055, 0061, 0062, 0086

## Context

The paths from 0030 through 0032 and 0055 to 0086 via 0061 and 0062
reach the limit in 0186. Only the version admission question is restated
here. This proposal changes no reader.

## Rulings

1. **Admit exactly versions 0, 3 and 4.** After unique ownership and
   bounded UTF-8 acquisition, require the opening header's numeric version
   from exactly one top-level member whose decoded name is `version`.
   Bind its recorded number token. Remove the decimal point and strip
   leading and trailing zeros from the mantissa digits, excluding the
   exponent. The resulting signature must be empty for parsed zero, `3`
   for parsed three or `4` for parsed four. Refuse repeated `version` members,
   unbound tokens, signature mismatches and missing, mistyped or
   foreign versions. Return `unsupported-format`, the confirmed path and hint,
   no turns, zero counts and source-only truncation. No later header repairs
   it. Version never selects among owned roots. The evidence is the
   0.1.2-rc.1 capture, the 0.1.5-rc.1 read with 0.1.5-rc.2 session packages
   and the 0.2.0-rc.2 read respectively.
2. **Admit an additional version only on a measured writer.** The reading
   seat must reach source itself and record package identity and file
   digests, vocabulary, field mapping for all projected payloads, fragment
   storage, header semantics, physical envelope, surface operations and
   source sequences, inherited seeded rows, each type's disposition and
   preservation of meanings. Record any unread part and how to reach it.
   Admission covers the parts read. Neither a binary, a filename, a header
   number nor similar samples establish a writer's meaning.

## Consequences

The header matrices and token tests in brokkr-view enforce the closed
set. Review judges the evidence for any extension. Discovery, compression,
per-version projection, association, display limits and live tailing keep
their existing authorities. Acceptance changes the route to this answer.
