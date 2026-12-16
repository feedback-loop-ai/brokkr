# 0166 — Boxed pi seats on Google AI Ultra

Status: proposed
Date: 2026-12-12
Built: built

## Context

Pi 1.9.0 can use Google's third-party AI Ultra pilot, ending 2027-01-09,
for Gemini 4 Neon, Carbon and Hydrogen. Pi reads and refreshes the
credential in its configured agent directory. The refresh token and DPoP
private key let the user renew access. Pi's unboxed native read tool can
reach that directory. Pi refreshed the credential entry copy in place
and kept the refresh token.
[Pi 1.9.0 Ultra measurements](../evidence/adapters/pi-cli-1-9-google-ai-ultra.md)

## Rulings

1. List Neon, Carbon and Hydrogen as provisional work aliases (O2, O3).
   The example adapter lists no judges, and the provisional admission rules
   require a listed office and refuse gates. Repository content may go to
   the wager and provisional seats. Its use after promotion is an
   operator decision.
2. Require boxed hands for pi's Ultra route (O1). The compiler checks
   resolved offices and inline pins. The driver requires the sealed
   workspace hands before staging a credential or launching any child.
   An unboxed seat needs a later, explicit operator grant.
3. Stage only the Ultra entry from the parent's pi agent directory into
   a new private auth.json with mode 0600 (O3). The driver opens the source
   for reading, creates the private stage directory (mode 0700), opens it
   with `O_DIRECTORY | O_NOFOLLOW`, guards the path resolved from that
   descriptor against every workspace mount source and seat path, and writes
   auth.json relative to that descriptor with `O_CREAT | O_EXCL | O_NOFOLLOW`.
   Missing or unreadable credentials refuse with fixed sign-in advice.
   While a child runs and the staged file has changed and does not parse,
   live checkpoints are held in order up to a 64-row bound rather than
   published under a stale mask; exceeding 64 held rows drops them and
   latches a `HoldLimitExceeded` refusal. Every unparseable snapshot seen in
   a stale window is kept as a byte prefix of the version that may recover
   it; a stale window ends only when a refresh parses a version whose digest
   has not been seen in that turn and that byte-extends every unparseable
   snapshot seen in the window, adding its secrets before publishing held
   rows (including before a lost attempt's failure if a final refresh
   recovers it). Returning to any previously parsed digest, including the
   staged original, or recovering with a version that does not extend the
   torn snapshot never ends the window and refuses the turn without
   publishing held rows. Every parseable staged document walks and collects
   every secret string leaf it reaches, even when it also latches a
   violation, and a parseable document that is not the single valid entry is
   refused rather than treated as unparseable. After a child
   exits (after the version probe, before spawning the turn, and after the
   turn), any missing, symlinked, non-regular, oversized, unreadable,
   unparseable, reverted, entry-less, invalid-typed or short-secret staged file refuses
   the turn naming the path, never its bytes.
4. Admit the recorded thinking levels in the driver's Ultra model table.
   The JSONL fold still requires the pinned provider, model and effort.
   Pi supplies its own selected model identifier for this route.
5. Classify an Ultra 429 by the hint pi appends. The allowance hint
   yields a quota-exhausted refusal (O3) in decision 0103's rate-limit class.
   The not-on-plan hint for the requested model yields the same refusal class
   as the corresponding 400. An unmarked 429 before the turn emits work also
   carries decision 0103's rate-limit class, which parks for the operator
   when a cooldown is configured because pi does not advertise the one-turn
   probe; a 429 after the turn emits work is a lost attempt. The fold omits
   the catalogue cost and carries output tokens as reported, with reasoning
   tokens already included in that count.

## Consequences

The example adapter remains provisional. Pi refreshes its per-launch copy
without writing back to the operator's file. Boxed turns use the existing
cold launch with the engine workspace tool. The existing wire and seat
record carry the turn's refusal or answer.
