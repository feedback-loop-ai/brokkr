# 0192 — Detached Ed25519 journal checkpoints and final run receipts

Status: proposed
Date: 2026-12-28
Built: built
Amends: 0008

## Context

A writer with storage access can recompute a journal's hash chain and
replace its unsigned anchor. Issue #602 calls for offline authentication.
A detached proof keeps the journal schema and the bytes consumed by
existing readers intact.

## Rulings

1. **Operator custody.** On `run`, `resume` and `runs rerun`, supply
   `--sign-key FILE --receipt-dir DIR` together. Keep both outside the
   worktree and seats' reach. The CLI loads the private key before launch
   using decision 0145's bounded, no-follow, owner-only loader (raw seed
   or unencrypted Ed25519 PKCS#8 DER/PEM). It zeroizes input and decoded
   secret buffers on drop. As in 0145, ring's internal key representation
   is outside that guarantee. Neither the key nor its path enters the
   run request. Without these flags the drive writes no proof.

2. **Publication.** At drive return the CLI checks the loaded journal
   against the returned head and writes its canonical NDJSON and a detached
   `.sig` in the operator's existing directory. The basename is the SHA-256
   hex of the UTF-8 run ID followed by a hyphen and decimal head sequence.
   The proof publishes last. Every event head is a checkpoint. Only completed
   and stopped runs receive a final receipt.

   **2026-12-28 addendum.** A signed resume requires a prior snapshot and
   proof in the same directory. With the run lock held, verify every
   retained pair against the engine's replay using the signing key's
   public key. The highest verified checkpoint must cover the entire
   replay, including the final event hash. Refuse any unsigned suffix,
   missing pair, truncation or mismatch. Authenticate before applying
   provider cooldowns, clearing pending markers or carrying the replay
   into the store. The first drive turn must see the same head before it
   acts. Once admitted, the turn follows the usual contention recovery
   rules. A fresh start has no resume history to pin.

   At publication check that the authenticated head still occurs at its
   sequence. Export only the prefix through the returned sequence and
   require its hash to match the returned head. Later classification or
   conclusion belongs to the live journal. Reuse an unchanged verified
   pair. If all checkpoints verify and the terminal head alone lacks a
   receipt, atomically complete its sidecar. Stage and publish relative
   to the pinned directory and roll back the new journal if the proof
   cannot be published. Report the path only while it names that directory.

   Capture and publish the signed snapshot before the view holds its
   final frame. After the view closes, report anchor and keep-ref gaps
   before returning any publication error. Recheck the directory identity
   at reporting time and omit the path if it has moved or been replaced.
   For an unsigned drive read the live journal after the
   view closes so the summary includes any intervening classification.

3. **Signing inputs.** The compact JSON sidecar has ordered fields
   `schema` (`brokkr.journal-signature.v1`), `algorithm` (`ed25519`),
   `key_id` (lowercase SHA-256 hex of the raw public key), `checkpoints`
   (ordered standard padded base64 signatures) and `receipt` (base64 or
   null). Sign the ASCII domain and LF followed by compact UTF-8 serde_json
   of the indicated tuple, with no trailing newline.

   - `brokkr.journal-checkpoint.v1` signs
     `[key_id, run_id, seq, event_hash]`.
   - `brokkr.run-receipt.v1` signs
     `[key_id, run_id, seq, event_hash, status, ndjson_sha256]`.
     The digest covers every byte including the final LF.

4. **Offline verification.** `brokkr journal verify FILE --verify-key PUB`
   reads the journal once, performs the existing chain, seat and fold checks,
   and requires the sibling `FILE.sig` and a terminal receipt. The 0145
   public key or keyring loader selects the trusted key by ID. Optional
   `--key-id` pins one ID. The verifier refuses missing or noncanonical
   proofs, wrong counts, untrusted keys and any invalid signature. Only
   success reports `authenticated`. Without a trust key, verification
   reports `integrity-only`.

## Consequences

The receipt authenticates the exported journal at the signed head. Operators
must retain the desired snapshot and trust key independently. The proof
does not establish freshness, cover external artifacts or prevent replay
of a previously signed snapshot. Storage and signing work scale with the
event count.
