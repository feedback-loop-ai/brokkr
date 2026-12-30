# 0176 — Boxed opencode seats on Google AI Ultra with Gemini Helium

Status: proposed
Date: 2026-12-20
Built: built

## Context

OpenCode 2.5.1 and 2.6.4 can use Google's third-party AI Ultra pilot,
ending 2027-01-09, for Gemini 4 Neon, Carbon and Hydrogen, and for Gemini
Helium when its model declaration is added to the seat's pinned
`opencode.json`. The measured wire, export and credential shape are
recorded in [the opencode 2.5 evidence](../evidence/adapters/opencode-cli-2-5.md#addendum-2026-12-18-google-ai-plangemini-helium-on-opencode-251-and-264).
OpenCode stores the Google AI Ultra OAuth credential in the same SQLite
database as its sessions (`credential` row for `integration_id =
'google-ai-plan'`). Its refresh token and DPoP private key can renew
access. Native read tools of an unboxed seat can reach that database.

## Rulings

1. List Neon, Carbon, Hydrogen and Helium as provisional opencode work
   aliases under decision 0075. The example adapter lists no judges, and
   `google-ai-plan/gemini-helium` is declared in the seat's pinned
   `opencode.json` exactly as measured.
2. Require boxed hands (level 3) for every `google-ai-plan/*` alias at
   compilation and launch. An unboxed seat needs a later, explicit
   operator grant. The driver refuses an unboxed Ultra seat with a typed
   refusal before reading any credential or spawning a child.
3. Stage only the single active `credential` row for `integration_id =
   'google-ai-plan'` into a fresh mode-0600 `OPENCODE_DB` inside the
   seat's private mode-0700 launch directory, removed on drop; never link
   or point `OPENCODE_DB` at the operator's database. Reject a symlinked
   or non-regular operator database or WAL sidecar. Open the operator's
   database without modifying it by always copying the main file and its
   WAL (empty, missing or non-empty) as a stable pair whose metadata does
   not change across the copy, retrying on any change, so a logout
   committed to a previously empty or missing WAL cannot be ignored. An
   active row must be an exactly integer `1` active flag and contain the
   measured OAuth discriminator (`type = "oauth"`, `methodID = "google"`)
   and `refresh` and `access` strings; a metadata-only or contradicted
   login is malformed and refuses before launch. Replay only tables and
   indexes (never operator triggers or views) plus a private append-only
   credential history table and update/insert/delete triggers so an
   operator audit trigger cannot add rows during staging.
4. Watch the staged database through its path on every live checkpoint
   and on the authoritative post-exit check. Every read requires exactly
   one active `google-ai-plan` row with the OAuth discriminator and a
   wired history table and triggers, and learns every credential value
   and label version from that history so a transient in-turn refresh
   token cannot pass unmasked between two reads. A live checkpoint is
   masked with every credential string learned before it is published;
   an unreadable, malformed, invalid-JSON, missing, inactive or
   entry-less refreshed database latches a refusal and the turn refuses
   with a typed error instead of publishing notes, answers or rows under
   a stale mask. The authoritative staged-refresh refusal keeps its typed
   driver error both before spawn and after the turn, and the child's
   result file is replaced with its masked copy for a staged-credential
   attempt so no workspace artifact retains a redacted credential.
5. Classify the measured Google AI Ultra plan-limit and quota signatures
   (including inside `provider.no-route`) into the rate-limit
   refusal class (`quota_exhausted`), and omit cost as not reported.
6. `brokkr-drivers` may depend on `rusqlite` solely to stage and re-read
   the operator's opencode credential row into the seat's private store
   (#1705). It never keeps journal, queue or projection storage; that
   storage remains behind `brokkr-store`. This is the scoped exception
   to decision 0071 ruling 1 recorded in `deny.toml`.

## Consequences

- The example adapter remains provisional and requires boxed hands for
  all four Ultra aliases.
- Ultra turns never retain an L2 store (decision 0077's kept-store rule
  for credentials).
- `deny.toml` lists `brokkr-drivers` as a `rusqlite` wrapper for this
  single credential-staging role only.

## Addendum 2026-12-27 — Private seat state service (#1814)

Status: proposed

The CLI supplies `OpenCodeSeatState` from `brokkr-provider-io` through
`DriverServices`. The two operations share a service boundary with the
OpenCode process (decision 0071 ruling 2). Preparation stages the single
active credential under the driver's private directory lease. Completion
reads the entire rotation history at each live checkpoint and before the
final result. The driver owns validation, masking, continuity checks and
cleanup. Neither a database connection nor SQL crosses this boundary.

Preparation must leave a readable SQLite header with a fresh generation
in `user_version` and `application_id`. The driver checks continuity before
the version probe and again before the turn. An invalid staged database
refuses the launch before any harness child starts.

A boxed Google AI Ultra launch or driver probe without the service refuses
before credential lookup with `opencode google-ai-plan requires an OpenCode seat state service`.
Other routes and harnesses require no OpenCode service. The standalone
conformance probe continues to exclude OpenCode.

## Addendum 2026-12-28 — Staged identity at spawn (#1814)

Status: proposed

Only a regular file with both generation words nonzero can establish
the staged identity. If the identity check fails, the driver refuses
without asking the service to reopen the path. The version probe and
the turn each use the mask from their last successful verification.
A violation during that verification prevents the child from starting.

## Addendum 2026-12-28 — Staged credentials at export and probe (#1814)

Status: proposed

OpenCode verifies the staged database again before each session export.
The driver and the SQLite service both require a regular database file
and reject symlinks or other nonregular files at its journal, WAL and
shared-memory paths. SQLite can block on a writerless journal even for
a read-only connection.

Before any live version probe, the driver verifies its staged credentials
and supplies the same mask to the probe. This includes Pi's inherited
environment and Vibe's isolated home. A failure keeps the driver's own
refusal and prevents the probe from starting.
