# 0145 — Detached Ed25519 signing and offline verification for recovery bundles

Status: accepted — operator ruled in chat 2026-12-12
Date: 2026-12-08
Built: built
Amends: 0141

## Context

Decision 0141
introduced `brokkr.recovery-bundle.v1`, retention pruning, and the offline
restore drill, and explicitly distinguished internal consistency checks
(`verification.kind = "integrity-only"`, `authenticated_provenance = false`)
from cryptographically authenticated provenance. An adversary with write access
to backup storage who can rewrite both payload files and `bundle.json` together
can satisfy SHA-256 integrity checks without holding any signing key.

This decision proposes opt-in detached Ed25519 signing and completely offline
verification for `brokkr.recovery-bundle.v1` recovery bundles (#1606), keeping
unsigned bundles 100% byte-identical and using `ring`, `base64`, and `zeroize`
already present in `Cargo.lock` and `brokkr-cli`'s production graph with zero
new registry dependencies.

## Proposed rulings

1. **Canonical detached signature sidecar (`bundle.json.sig`).** When
   `brokkr journal backup --sign-key <path>` is supplied (which implies
   `--bundle`), Brokkr writes a detached JSON sidecar at `bundle.json.sig`
   beside `bundle.json` with closed fields (`deny_unknown_fields`):
   - `schema`: `"brokkr.recovery-bundle-signature.v1"`
   - `algorithm`: `"ed25519"`
   - `key_id`: 64-character lowercase hex SHA-256 digest of the raw 32-byte
     Ed25519 public key
   - `manifest_sha256`: 64-character lowercase hex SHA-256 digest of the exact
     `bundle.json` bytes
   - `signature_base64`: standard base64 of the 64-byte Ed25519 signature over
     the domain-separated byte string `"brokkr.recovery-bundle.v1\n" ||
     bundle.json_bytes`

   Unsigned `brokkr.recovery-bundle.v1` bundles remain 100% byte-identical and
   do not write `bundle.json.sig`. A signed bundle's `bundle.json` intentionally
   keeps the v1 `integrity-only` verification notice (`verification.kind =
   "integrity-only"`, `authenticated_provenance = false`, no `key_id`) for
   byte-identical compatibility with unsigned v1 bundles, and the v1
   `bundle.json` reader rejects any other `verification` object. Readers enforce
   a 16 KiB bound and exact canonical JSON formatting on `bundle.json.sig` and
   refuse symbolic links, FIFOs, and non-regular files.

2. **Self-contained key formats and private-key hygiene (decision 0012
   parity).** `--sign-key <path>` accepts an unencrypted Ed25519 PKCS#8 v1 or
   v2 private key (PEM `PRIVATE KEY` or raw DER) or a raw 32-byte Ed25519 seed,
   bounded to 64 KiB. Opening `--sign-key` uses `O_NOFOLLOW | O_NONBLOCK` and
   checks on the opened file descriptor that it is a regular file with no group
   or world permission bits (`mode & 0o077 == 0`), failing closed before
   touching `--to`. Key-file read buffers and decoded PEM/seed buffers are
   wrapped in `zeroize::Zeroizing` so those buffers are zeroized on drop
   (without claiming zeroization of `ring::Ed25519KeyPair` internals or
   intermediate `Vec`/`String` reallocation copies). `SigningKey` has no
   `Display` and a redacted `Debug`, error messages never echo key bytes, and
   private key material is never copied into the bundle (refusing any retained
   artifact whose opened descriptor shares `(dev, ino)` with `--sign-key` or
   whose SHA-256 matches the `--sign-key` file bytes, decoded PKCS#8 DER bytes,
   or decoded 32-byte seed, while storing only those SHA-256 digests and zero
   key bytes) or written into the journal. `--verify-key <path>` accepts a raw
   32-byte Ed25519 public key (checked before PEM heuristics), a raw 44-byte
   RFC 8410 SPKI DER public key, or a PEM file containing one or more
   `PUBLIC KEY` blocks (supporting multi-key rotation keyrings with `#`
   comments and blank lines), bounded to 64 KiB, refusing symlinks and
   non-regular files, and rejecting non-canonical (`y >= 2^255 - 19`),
   off-curve, and all 8 small-order Ed25519 torsion points at keyring load
   time.

3. **Atomic publication with inode-guarded rollback.** During signed backup,
   `bundle.json.sig` is staged and fsynced alongside `bundle.json`, published
   via noclobber hard link before `bundle.json`, and `bundle.json` remains the
   final file published to seal the bundle. Staging and destination directories
   are both pinned by `O_DIRECTORY | O_NOFOLLOW` handles so `linkat` never
   re-resolves parent paths from CWD. If directory sync or final `bundle.json`
   publication fails, `bundle.json.sig` and `bundle.json` are rolled back via
   the pinned destination directory descriptor (`statat` + `unlinkat`) only when
   their Unix `(dev, ino)` identity still matches the published inode (narrowing
   POSIX's non-atomic unlink boundary), followed by a parent-directory `fsync`
   even when an entry was already absent or concurrently replaced so crash
   recovery cannot resurrect a previously synced orphan sidecar. Unsigned
   recovery bundles pass through the same pinned-directory seal publisher
   (`SealFileExists` on a racing `bundle.json` and rollback on final directory
   sync failure) while keeping unsigned bundle bytes 100% byte-identical.

4. **Offline verification across `restore`, `restore-drill`, and
   `verify-backup`.** `brokkr journal restore --verify-key <path>`,
   `brokkr journal restore-drill --verify-key <path>`, and
   `brokkr journal verify-backup --from <dir> [--verify-key <path>]` read
   `bundle.json` once into memory and authenticate `bundle.json.sig` against
   those exact bytes before parsing or trusting `bundle.json`, eliminating
   manifest swap TOCTOU. Verification fails closed on missing `bundle.json.sig`
   when `--verify-key` is supplied, legacy journal-only backups when
   `--verify-key` is supplied, symlinked or oversized sidecars, unknown schema
   or algorithm, untrusted `key_id`, `manifest_sha256` mismatch, invalid
   Ed25519 signature, or any single-byte modification of `bundle.json`,
   `bundle.json.sig` (verified by re-rendering the parsed sidecar via the
   canonical serializer and comparing byte-for-byte against the raw sidecar
   bytes), or any pinned bundle member. Reports explicitly state
   `authenticity_status`: `"verified (ed25519 key <key_id>)"` (with
   `verification.kind = "verified-ed25519"`, `authenticated_provenance = true`,
   `key_id = "<key_id>"`), `"integrity-only (unverified signature present)"` when
   `bundle.json.sig` exists without `--verify-key`, or `"integrity-only
   (unsigned)"` when no sidecar exists (both with `verification.kind =
   "integrity-only"` and `authenticated_provenance = false`). When probing
   `bundle.json.sig` without `--verify-key`, only `io::ErrorKind::NotFound`
   maps to `"integrity-only (unsigned)"`; all other metadata errors propagate
   fail-closed. `total_bundle_bytes` counts `bundle.json.sig`'s regular-file
   byte length whenever the sidecar is present, matching `prune`'s
   `dir_regular_bytes`.

## Consequences

Operators can authenticate recovery bundles completely offline using standard
Ed25519 keys (including `openssl genpkey -algorithm ED25519` and multi-key PEM
keyrings for key rotation) while unsigned recovery bundles and decision 0100
journal-only backups remain backward-compatible and byte-identical. All
cryptographic operations stay inside `brokkr-cli` (`brokkr-core` and
`brokkr-view` remain pure) with zero new crates in `Cargo.lock`.
