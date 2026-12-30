//! Detached Ed25519 signing and offline verification for `brokkr.recovery-bundle.v1`
//! recovery bundles (decision 0145, #1606).
//!
//! Private key hygiene follows decision 0012 parity: symlinks, non-regular files,
//! and group/world-accessible private keys (`mode & 0o077 != 0`) are refused on
//! the opened file descriptor, key-file read buffers and decoded PEM/seed buffers
//! are wrapped in `zeroize::Zeroizing`, and private key bytes never appear in
//! `Display`, `Debug`, error messages, bundles, or journals.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use brokkr_core::canonical::{is_sha256_hex, sha256_bytes};
use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use zeroize::Zeroizing;

use super::bundle::{
    open_regular_file_with_stat, open_regular_under, read_bounded_handle, read_bounded_into,
    read_bounded_regular, BackupLayout, BundleError, BUNDLE_MANIFEST_FILE, RECOVERY_BUNDLE_FORMAT,
};

/// Filename of the detached signature sidecar beside `bundle.json`.
pub(crate) const BUNDLE_SIGNATURE_FILE: &str = "bundle.json.sig";
/// Schema version carried inside `bundle.json.sig`.
pub(crate) const BUNDLE_SIGNATURE_SCHEMA: &str = "brokkr.recovery-bundle-signature.v1";
/// Closed signature algorithm identifier carried inside `bundle.json.sig`.
pub(crate) const BUNDLE_SIGNATURE_ALGORITHM: &str = "ed25519";
/// Domain-separation prefix prepended to exact `bundle.json` bytes before Ed25519 signing.
const BUNDLE_SIGNATURE_DOMAIN: &[u8] = b"brokkr.recovery-bundle.v1\n";
/// Maximum bytes read from `bundle.json.sig` (16 KiB).
pub(crate) const SIGNATURE_SIDECAR_MAX_BYTES: u64 = 16 * 1024;
/// Maximum bytes read from a private signing key or public verify-key/keyring file (64 KiB).
pub(crate) const KEY_FILE_MAX_BYTES: u64 = 64 * 1024;

const ED25519_SEED_LEN: usize = 32;
const ED25519_PUBLIC_KEY_LEN: usize = 32;
const ED25519_SIGNATURE_LEN: usize = 64;
/// Fixed RFC 8410 ASN.1 DER SubjectPublicKeyInfo prefix for id-Ed25519 (12 bytes).
const ED25519_SPKI_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];
/// Fixed DER sequence inside every RFC 8410 Ed25519 PKCS#8 v1/v2 private key
/// (`AlgorithmIdentifier(id-Ed25519)` + `OCTET STRING(34)` + `OCTET STRING(32)`),
/// immediately followed by the 32-byte Ed25519 seed.
const ED25519_PKCS8_SEED_MARKER: [u8; 11] = [
    0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];
/// Canonical compressed `y`-coordinates (bit 255 cleared) of all 8 Ed25519
/// torsion points `E[8]` (orders 1, 2, 4, and 8). Clearing the sign bit covers
/// both signs of every torsion point, including the non-canonical sign-bit
/// encodings of the two `x = 0` torsion points (`y = 1` and `y = p - 1`).
const ED25519_SMALL_ORDER_Y: [[u8; ED25519_PUBLIC_KEY_LEN]; 5] = [
    // Order 4 (y = 0; covers 00..00 and 00..80)
    [0x00; ED25519_PUBLIC_KEY_LEN],
    // Order 1 identity (y = 1; covers canonical 01..00 and non-canonical 01..80)
    [
        0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00,
    ],
    // Order 2 (y = p - 1 = 2^255 - 20; covers canonical ec ff..ff 7f and non-canonical ec ff..ff ff)
    [
        0xec, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xff, 0x7f,
    ],
    // Order 8 pair A (covers ...7a and ...fa)
    [
        0xc7, 0x17, 0x6a, 0x70, 0x3d, 0x4d, 0xd8, 0x4f, 0xba, 0x3c, 0x0b, 0x76, 0x0d, 0x10, 0x67,
        0x0f, 0x2a, 0x20, 0x53, 0xfa, 0x2c, 0x39, 0xcc, 0xc6, 0x4e, 0xc7, 0xfd, 0x77, 0x92, 0xac,
        0x03, 0x7a,
    ],
    // Order 8 pair B (covers ...05 and ...85)
    [
        0x26, 0xe8, 0x95, 0x8f, 0xc2, 0xb2, 0x27, 0xb0, 0x45, 0xc3, 0xf4, 0x89, 0xf2, 0xef, 0x98,
        0xf0, 0xd5, 0xdf, 0xac, 0x05, 0xd3, 0xc6, 0x33, 0x39, 0xb1, 0x38, 0x02, 0x88, 0x6d, 0x53,
        0xfc, 0x05,
    ],
];
/// Ed25519 twisted Edwards curve constant `d = -121665 / 121666 mod (2^255 - 19)`
/// in five 51-bit little-endian limbs.
pub(super) const ED25519_D_LIMBS: [u64; 5] = [
    0x34dca135978a3,
    0x1a8283b156ebd,
    0x5e7a26001c029,
    0x739c663a03cbb,
    0x52036cee2b6ff,
];
const FE_MASK51: u64 = (1 << 51) - 1;
const PEM_PRIVATE_HEADER: &str = "-----BEGIN PRIVATE KEY-----";
const PEM_PRIVATE_FOOTER: &str = "-----END PRIVATE KEY-----";
const PEM_PUBLIC_HEADER: &str = "-----BEGIN PUBLIC KEY-----";
const PEM_PUBLIC_FOOTER: &str = "-----END PUBLIC KEY-----";

/// Typed errors for detached recovery-bundle signing and offline verification.
#[derive(Debug, Error)]
pub(crate) enum SignatureError {
    #[error(
        "recovery bundle at '{0}' has no {BUNDLE_SIGNATURE_FILE}: --verify-key requires a \
         detached signature"
    )]
    MissingSignature(PathBuf),
    #[error("detached signature '{path}' is invalid: {detail}")]
    InvalidSignatureFile { path: PathBuf, detail: String },
    #[error(
        "detached signature schema is '{found}'; this build reads '{BUNDLE_SIGNATURE_SCHEMA}'"
    )]
    UnknownSignatureSchema { found: String },
    #[error(
        "detached signature algorithm '{found}' is unsupported; expected \
         '{BUNDLE_SIGNATURE_ALGORITHM}'"
    )]
    UnsupportedAlgorithm { found: String },
    #[error("detached signature manifest_sha256 is {expected}; bundle.json sha256 is {found}")]
    ManifestDigestMismatch { found: String, expected: String },
    #[error("detached signature key_id '{key_id}' is not in the trusted --verify-key set")]
    UntrustedKey { key_id: String },
    #[error("detached Ed25519 signature verification failed for key '{key_id}'")]
    InvalidCryptographicSignature { key_id: String },
    #[error(
        "refused: private key '{path}' has permissions {mode:04o}; group/other access is not \
         allowed (use chmod 600)"
    )]
    PrivateKeyPermissionsTooOpen { path: PathBuf, mode: u32 },
    #[error("refused: private key '{path}' is invalid: {detail}")]
    InvalidPrivateKey { path: PathBuf, detail: &'static str },
    #[error("refused: verify key '{path}' is invalid: {detail}")]
    InvalidVerifyKey { path: PathBuf, detail: &'static str },
    #[error("refused: verify key '{path}' is invalid: {reason}")]
    RejectedVerifyKey {
        path: PathBuf,
        reason: PublicKeyRejection,
    },
    #[error("refused: {role} key file '{path}' is missing")]
    MissingKeyFile { role: KeyFileRole, path: PathBuf },
    #[error("refused: {role} key file '{path}' is a symbolic link")]
    KeyFileSymlink { role: KeyFileRole, path: PathBuf },
    #[error("refused: {role} key file '{path}' is not a regular file")]
    KeyFileNotRegular { role: KeyFileRole, path: PathBuf },
    #[error("refused: {role} key file '{path}' exceeds the {bound}-byte bound")]
    KeyFileTooLarge {
        role: KeyFileRole,
        path: PathBuf,
        bound: u64,
    },
    #[error(
        "refused: bundle payload candidate '{path}' matches --sign-key and cannot be collected \
         into a recovery bundle"
    )]
    SigningKeyInBundlePayload { path: PathBuf },
    #[error(
        "refused: '{0}' has no {BUNDLE_MANIFEST_FILE} (legacy journal-only backup or non-bundle \
         directory); --verify-key requires a signed {RECOVERY_BUNDLE_FORMAT} recovery bundle"
    )]
    LegacyBackupNotSignable(PathBuf),
}

/// Why an Ed25519 public key encoding was rejected at verify-keyring admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub(crate) enum PublicKeyRejection {
    #[error("Ed25519 public key encoding is non-canonical (y >= 2^255 - 19)")]
    NonCanonicalEncoding,
    #[error("Ed25519 public key is a small-order point")]
    SmallOrderPoint,
    #[error("Ed25519 public key is not a valid curve point")]
    OffCurvePoint,
}

/// Which key-file CLI flag (`--sign-key` vs `--verify-key`) a key-file I/O
/// refusal pertains to.
#[derive(Debug)]
pub(crate) enum KeyFileRole {
    Signing,
    Verify,
}

impl std::fmt::Display for KeyFileRole {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Signing => f.write_str("signing"),
            Self::Verify => f.write_str("verify"),
        }
    }
}

/// Canonical detached JSON sidecar written to `bundle.json.sig`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BundleSignature {
    pub(crate) schema: String,
    pub(crate) algorithm: String,
    pub(crate) key_id: String,
    pub(crate) manifest_sha256: String,
    pub(crate) signature_base64: String,
}

impl BundleSignature {
    /// Serialize this sidecar in the single canonical pretty JSON format
    /// written to and enforced byte-for-byte on `bundle.json.sig`.
    pub(crate) fn to_canonical_bytes(&self) -> Result<Vec<u8>, BundleError> {
        Ok(serde_json::to_vec_pretty(self)?)
    }
}

/// Outcome of a verified detached `bundle.json.sig` signature.
#[derive(Debug)]
pub(crate) struct VerifiedSignature {
    pub(crate) key_id: String,
    pub(crate) sidecar_bytes: u64,
}

/// Observed state of `bundle.json.sig` during offline verification, restore, or
/// restore drill.
#[derive(Debug)]
pub(crate) enum SignatureStatus {
    /// No `bundle.json.sig` sidecar exists in the backup directory.
    Unsigned,
    /// `bundle.json.sig` exists, but `--verify-key` was not supplied to
    /// authenticate it. `sidecar_bytes` holds its regular-file length (`0` for
    /// non-regular entries, matching `dir_regular_bytes`).
    UnverifiedPresent { sidecar_bytes: u64 },
    /// `bundle.json.sig` was cryptographically verified against `--verify-key`.
    Verified(VerifiedSignature),
}

impl SignatureStatus {
    /// Regular-file byte length of `bundle.json.sig` when present, or `0`.
    pub(crate) fn sidecar_bytes(&self) -> u64 {
        match self {
            Self::Unsigned => 0,
            Self::UnverifiedPresent { sidecar_bytes } => *sidecar_bytes,
            Self::Verified(sig) => sig.sidecar_bytes,
        }
    }
}

/// Refuse `--verify-key` on a legacy journal-only backup (or directory without
/// `bundle.json`) with a dedicated domain error rather than reporting an
/// interrupted recovery bundle.
pub(crate) fn refuse_verify_key_on_legacy_layout(
    from: &Path,
    layout: BackupLayout,
    verify_key: Option<&Path>,
) -> Result<(), BundleError> {
    if layout == BackupLayout::JournalOnly && verify_key.is_some() {
        return Err(SignatureError::LegacyBackupNotSignable(from.to_path_buf()).into());
    }
    Ok(())
}

/// Inspect `from/bundle.json.sig` via `symlink_metadata` without reading or
/// verifying it when `--verify-key` was not supplied. Only `NotFound` maps to
/// [`SignatureStatus::Unsigned`]; all other metadata errors propagate fail-closed.
pub(crate) fn probe_unverified_signature(from: &Path) -> Result<SignatureStatus, BundleError> {
    match std::fs::symlink_metadata(from.join(BUNDLE_SIGNATURE_FILE)) {
        Ok(meta) if meta.file_type().is_file() => Ok(SignatureStatus::UnverifiedPresent {
            sidecar_bytes: meta.len(),
        }),
        Ok(_) => Ok(SignatureStatus::UnverifiedPresent { sidecar_bytes: 0 }),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(SignatureStatus::Unsigned),
        Err(err) => Err(err.into()),
    }
}

/// Non-secret exclusion fingerprint derived from `--sign-key` (Unix `(dev, ino)`
/// plus SHA-256 digests of the raw key file, decoded PKCS#8 DER when PEM, and
/// decoded 32-byte seed). Stores zero key bytes.
#[derive(Debug)]
pub(crate) struct SigningKeyGuard {
    identity: (u64, u64),
    forbidden_digests: Vec<String>,
}

impl SigningKeyGuard {
    /// Whether an opened artifact candidate shares the `--sign-key` inode.
    pub(crate) fn matches_identity(&self, identity: (u64, u64)) -> bool {
        self.identity == identity
    }

    /// Whether an artifact candidate's SHA-256 matches the `--sign-key` file,
    /// decoded PKCS#8 DER, or decoded 32-byte Ed25519 seed.
    pub(crate) fn matches_digest(&self, sha256: &str) -> bool {
        self.forbidden_digests.iter().any(|digest| digest == sha256)
    }
}

/// Loaded Ed25519 private signing key with redacted `Debug` and no `Display`.
pub(crate) struct SigningKey {
    key_pair: Ed25519KeyPair,
    key_id: String,
    guard: SigningKeyGuard,
}

impl std::fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SigningKey(REDACTED)")
    }
}

impl SigningKey {
    /// Load and validate an Ed25519 private key from `path`, refusing symlinks,
    /// non-regular files, group/world-accessible modes (`mode & 0o077 != 0`),
    /// and files exceeding [`KEY_FILE_MAX_BYTES`].
    pub(crate) fn load(path: &Path) -> Result<Self, BundleError> {
        let (file, stat) = open_regular_file_with_stat(path)
            .map_err(|err| map_key_file_error(KeyFileRole::Signing, err))?;
        if stat.mode & 0o077 != 0 {
            return Err(SignatureError::PrivateKeyPermissionsTooOpen {
                path: path.to_path_buf(),
                mode: stat.mode,
            }
            .into());
        }
        let mut raw = Zeroizing::new(Vec::with_capacity(KEY_FILE_MAX_BYTES as usize + 1));
        read_bounded_into(path, file, KEY_FILE_MAX_BYTES, &mut raw)
            .map_err(|err| map_key_file_error(KeyFileRole::Signing, err))?;
        let (key_pair, mut forbidden_digests) = parse_signing_key(path, &raw)?;
        let raw_sha256 = sha256_bytes(&raw);
        if !forbidden_digests.iter().any(|d| d == &raw_sha256) {
            forbidden_digests.push(raw_sha256);
        }
        let key_id = sha256_bytes(key_pair.public_key().as_ref());
        Ok(Self {
            key_pair,
            key_id,
            guard: SigningKeyGuard {
                identity: stat.identity,
                forbidden_digests,
            },
        })
    }

    /// Non-secret `(dev, ino)` and SHA-256 guard used to refuse collecting the
    /// signing key file or its decoded seed/DER into a recovery bundle.
    pub(crate) fn guard(&self) -> &SigningKeyGuard {
        &self.guard
    }

    pub(crate) fn key_id(&self) -> &str {
        &self.key_id
    }

    pub(crate) fn verifier(&self) -> VerifyKeyring {
        let mut public = [0; ED25519_PUBLIC_KEY_LEN];
        public.copy_from_slice(self.key_pair.public_key().as_ref());
        VerifyKeyring {
            keys: BTreeMap::from([(self.key_id.clone(), public)]),
        }
    }

    pub(crate) fn sign_detached(&self, message: &[u8]) -> String {
        STANDARD.encode(self.key_pair.sign(message).as_ref())
    }

    /// Produce the canonical detached [`BundleSignature`] over exact `bundle.json` bytes.
    pub(crate) fn sign_manifest(&self, manifest_bytes: &[u8]) -> BundleSignature {
        let message = domain_separated_message(manifest_bytes);
        let signature_base64 = self.sign_detached(&message);
        BundleSignature {
            schema: BUNDLE_SIGNATURE_SCHEMA.into(),
            algorithm: BUNDLE_SIGNATURE_ALGORITHM.into(),
            key_id: self.key_id.clone(),
            manifest_sha256: sha256_bytes(manifest_bytes),
            signature_base64,
        }
    }
}

/// Trusted set of one or more Ed25519 public keys indexed by `key_id`.
#[derive(Debug, Clone)]
pub(crate) struct VerifyKeyring {
    keys: BTreeMap<String, [u8; ED25519_PUBLIC_KEY_LEN]>,
}

impl VerifyKeyring {
    /// Load a single Ed25519 public key (raw 32-byte key, raw 44-byte SPKI DER,
    /// or PEM `PUBLIC KEY`) or a multi-key PEM keyring from `path`.
    pub(crate) fn load(path: &Path) -> Result<Self, BundleError> {
        let raw = read_bounded_regular(path, KEY_FILE_MAX_BYTES)
            .map_err(|err| map_key_file_error(KeyFileRole::Verify, err))?;
        parse_verify_keyring(path, &raw)
    }

    /// Verify `from/bundle.json.sig` offline against the exact `manifest_bytes`
    /// already read from `from/bundle.json`.
    pub(crate) fn verify_manifest_signature(
        &self,
        from: &Path,
        manifest_bytes: &[u8],
    ) -> Result<VerifiedSignature, BundleError> {
        let (sig_path, file) = match open_regular_under(from, BUNDLE_SIGNATURE_FILE) {
            Ok(opened) => opened,
            Err(BundleError::MissingBundleEntry(_)) => {
                return Err(SignatureError::MissingSignature(from.to_path_buf()).into());
            }
            Err(err) => return Err(err),
        };
        let sig_bytes = read_bounded_handle(&sig_path, file, SIGNATURE_SIDECAR_MAX_BYTES)?;
        let sig: BundleSignature = serde_json::from_slice(&sig_bytes).map_err(|err| {
            SignatureError::InvalidSignatureFile {
                path: sig_path.clone(),
                detail: err.to_string(),
            }
        })?;
        let canonical = sig.to_canonical_bytes()?;
        if sig_bytes != canonical {
            return Err(SignatureError::InvalidSignatureFile {
                path: sig_path,
                detail: "sidecar is not in canonical JSON format".into(),
            }
            .into());
        }
        let raw_sig = validate_signature_fields(&sig_path, &sig)?;
        let found_sha = sha256_bytes(manifest_bytes);
        if found_sha != sig.manifest_sha256 {
            return Err(SignatureError::ManifestDigestMismatch {
                found: found_sha,
                expected: sig.manifest_sha256,
            }
            .into());
        }
        let message = domain_separated_message(manifest_bytes);
        self.verify_detached(&sig.key_id, &message, &raw_sig)?;
        Ok(VerifiedSignature {
            key_id: sig.key_id,
            sidecar_bytes: sig_bytes.len() as u64,
        })
    }

    pub(crate) fn verify_detached(
        &self,
        key_id: &str,
        message: &[u8],
        signature: &[u8],
    ) -> Result<(), SignatureError> {
        let pub_key = self
            .keys
            .get(key_id)
            .ok_or_else(|| SignatureError::UntrustedKey {
                key_id: key_id.to_owned(),
            })?;
        UnparsedPublicKey::new(&ED25519, pub_key)
            .verify(message, signature)
            .map_err(|_| SignatureError::InvalidCryptographicSignature {
                key_id: key_id.to_owned(),
            })
    }
}

fn map_key_file_error(role: KeyFileRole, err: BundleError) -> BundleError {
    match err {
        BundleError::MissingBundleEntry(path) => {
            SignatureError::MissingKeyFile { role, path }.into()
        }
        BundleError::SymlinkNotAllowed(path) => {
            SignatureError::KeyFileSymlink { role, path }.into()
        }
        BundleError::NotRegularFile(path) => {
            SignatureError::KeyFileNotRegular { role, path }.into()
        }
        BundleError::FileTooLarge { path, bound } => {
            SignatureError::KeyFileTooLarge { role, path, bound }.into()
        }
        other => other,
    }
}

fn domain_separated_message(manifest_bytes: &[u8]) -> Vec<u8> {
    let mut message = Vec::with_capacity(BUNDLE_SIGNATURE_DOMAIN.len() + manifest_bytes.len());
    message.extend_from_slice(BUNDLE_SIGNATURE_DOMAIN);
    message.extend_from_slice(manifest_bytes);
    message
}

fn is_pem_like(bytes: &[u8]) -> bool {
    let trimmed = bytes.trim_ascii_start();
    trimmed.starts_with(b"-----BEGIN ") || trimmed.starts_with(b"#")
}

fn extract_pkcs8_seed_sha256(der: &[u8]) -> String {
    // `der` was already validated by `Ed25519KeyPair::from_pkcs8_maybe_unchecked`,
    // which requires `AlgorithmIdentifier(id-Ed25519)` followed immediately by
    // `OCTET STRING(34) { OCTET STRING(32) { <seed> } }`; fewer than 11 bytes
    // precede `AlgorithmIdentifier` so the first marker match is always the seed
    // header (bound by `signing_key_accepts_raw_seed_and_pkcs8_formats_and_redacts_debug`).
    let start = der
        .windows(ED25519_PKCS8_SEED_MARKER.len())
        .position(|window| window == ED25519_PKCS8_SEED_MARKER)
        .expect("validated Ed25519 PKCS#8 DER contains id-Ed25519 seed marker")
        + ED25519_PKCS8_SEED_MARKER.len();
    sha256_bytes(&der[start..start + ED25519_SEED_LEN])
}

fn parse_signing_key(
    path: &Path,
    raw: &[u8],
) -> Result<(Ed25519KeyPair, Vec<String>), BundleError> {
    let map_err = |detail: &'static str| -> BundleError {
        SignatureError::InvalidPrivateKey {
            path: path.to_path_buf(),
            detail,
        }
        .into()
    };
    if raw.len() == ED25519_SEED_LEN {
        // `raw.len() == 32` is the sole precondition checked by
        // `Ed25519KeyPair::from_seed_unchecked` (bound by
        // `signing_key_accepts_raw_seed_and_pkcs8_formats_and_redacts_debug`).
        let key_pair = Ed25519KeyPair::from_seed_unchecked(raw)
            .expect("32-byte slice is a valid Ed25519 seed");
        return Ok((key_pair, vec![sha256_bytes(raw)]));
    }
    if is_pem_like(raw) {
        let blocks =
            parse_pem_blocks(raw, PEM_PRIVATE_HEADER, PEM_PRIVATE_FOOTER).map_err(map_err)?;
        let [der] = blocks.as_slice() else {
            return Err(map_err("expected exactly one PRIVATE KEY PEM block"));
        };
        let key_pair = Ed25519KeyPair::from_pkcs8_maybe_unchecked(der)
            .map_err(|_| map_err("expected an Ed25519 PKCS#8 private key inside PEM"))?;
        return Ok((
            key_pair,
            vec![extract_pkcs8_seed_sha256(der), sha256_bytes(der)],
        ));
    }
    let key_pair = Ed25519KeyPair::from_pkcs8_maybe_unchecked(raw)
        .map_err(|_| map_err("expected an Ed25519 PKCS#8 PEM/DER key or raw 32-byte seed"))?;
    Ok((key_pair, vec![extract_pkcs8_seed_sha256(raw)]))
}

fn parse_verify_keyring(path: &Path, raw: &[u8]) -> Result<VerifyKeyring, BundleError> {
    let map_err = |detail: &'static str| -> BundleError {
        SignatureError::InvalidVerifyKey {
            path: path.to_path_buf(),
            detail,
        }
        .into()
    };
    let map_reject = |reason: PublicKeyRejection| -> BundleError {
        SignatureError::RejectedVerifyKey {
            path: path.to_path_buf(),
            reason,
        }
        .into()
    };
    let mut keys = BTreeMap::new();
    // No valid SPKI PEM can be 32 bytes, so mirror `--sign-key`'s raw 32-byte
    // rule before applying PEM parsing.
    if let Ok(key) = <[u8; ED25519_PUBLIC_KEY_LEN]>::try_from(raw) {
        insert_public_key(&mut keys, key).map_err(map_reject)?;
        return Ok(VerifyKeyring { keys });
    }
    if let Ok(key) = extract_ed25519_spki_key(raw) {
        insert_public_key(&mut keys, key).map_err(map_reject)?;
        return Ok(VerifyKeyring { keys });
    }
    let blocks = parse_pem_blocks(raw, PEM_PUBLIC_HEADER, PEM_PUBLIC_FOOTER).map_err(map_err)?;
    for der in blocks {
        let key = extract_ed25519_spki_key(&der).map_err(map_err)?;
        insert_public_key(&mut keys, key).map_err(map_reject)?;
    }
    Ok(VerifyKeyring { keys })
}

fn insert_public_key(
    keys: &mut BTreeMap<String, [u8; ED25519_PUBLIC_KEY_LEN]>,
    key: [u8; ED25519_PUBLIC_KEY_LEN],
) -> Result<(), PublicKeyRejection> {
    validate_ed25519_public_key(&key)?;
    keys.insert(sha256_bytes(&key), key);
    Ok(())
}

fn validate_ed25519_public_key(
    key: &[u8; ED25519_PUBLIC_KEY_LEN],
) -> Result<(), PublicKeyRejection> {
    let mut y = *key;
    y[31] &= 0x7f;
    if is_non_canonical_ed25519_y(&y) {
        return Err(PublicKeyRejection::NonCanonicalEncoding);
    }
    if ED25519_SMALL_ORDER_Y.iter().any(|small| small == &y) {
        return Err(PublicKeyRejection::SmallOrderPoint);
    }
    if !is_on_ed25519_curve(&y) {
        return Err(PublicKeyRejection::OffCurvePoint);
    }
    Ok(())
}

fn is_non_canonical_ed25519_y(y: &[u8; ED25519_PUBLIC_KEY_LEN]) -> bool {
    y[31] == 0x7f && y[0] >= 0xed && y[1..31].iter().all(|&b| b == 0xff)
}

fn load_le_u64(bytes: &[u8; ED25519_PUBLIC_KEY_LEN], start: usize) -> u64 {
    u64::from_le_bytes([
        bytes[start],
        bytes[start + 1],
        bytes[start + 2],
        bytes[start + 3],
        bytes[start + 4],
        bytes[start + 5],
        bytes[start + 6],
        bytes[start + 7],
    ])
}

pub(super) fn fe_from_y_bytes(y: &[u8; ED25519_PUBLIC_KEY_LEN]) -> [u64; 5] {
    [
        load_le_u64(y, 0) & FE_MASK51,
        (load_le_u64(y, 6) >> 3) & FE_MASK51,
        (load_le_u64(y, 12) >> 6) & FE_MASK51,
        (load_le_u64(y, 19) >> 1) & FE_MASK51,
        (load_le_u64(y, 24) >> 12) & FE_MASK51,
    ]
}

fn fe_reduce(mut h: [u128; 5]) -> [u64; 5] {
    let mask = u128::from(FE_MASK51);
    for _ in 0..2 {
        let c0 = h[0] >> 51;
        h[0] &= mask;
        h[1] += c0;
        let c1 = h[1] >> 51;
        h[1] &= mask;
        h[2] += c1;
        let c2 = h[2] >> 51;
        h[2] &= mask;
        h[3] += c2;
        let c3 = h[3] >> 51;
        h[3] &= mask;
        h[4] += c3;
        let c4 = h[4] >> 51;
        h[4] &= mask;
        h[0] += 19 * c4;
    }
    let c0 = h[0] >> 51;
    h[0] &= mask;
    h[1] += c0;
    [
        h[0] as u64,
        h[1] as u64,
        h[2] as u64,
        h[3] as u64,
        h[4] as u64,
    ]
}

pub(super) fn fe_canon(a: [u64; 5]) -> [u64; 5] {
    let mut h = fe_reduce([
        u128::from(a[0]),
        u128::from(a[1]),
        u128::from(a[2]),
        u128::from(a[3]),
        u128::from(a[4]),
    ]);
    let q = (h[0] + 19) >> 51;
    let q = (h[1] + q) >> 51;
    let q = (h[2] + q) >> 51;
    let q = (h[3] + q) >> 51;
    let q = (h[4] + q) >> 51;
    h[0] += 19 * q;
    let c0 = h[0] >> 51;
    h[0] &= FE_MASK51;
    h[1] += c0;
    let c1 = h[1] >> 51;
    h[1] &= FE_MASK51;
    h[2] += c1;
    let c2 = h[2] >> 51;
    h[2] &= FE_MASK51;
    h[3] += c2;
    let c3 = h[3] >> 51;
    h[3] &= FE_MASK51;
    h[4] = (h[4] + c3) & FE_MASK51;
    h
}

pub(super) fn fe_add(a: [u64; 5], b: [u64; 5]) -> [u64; 5] {
    fe_reduce([
        u128::from(a[0]) + u128::from(b[0]),
        u128::from(a[1]) + u128::from(b[1]),
        u128::from(a[2]) + u128::from(b[2]),
        u128::from(a[3]) + u128::from(b[3]),
        u128::from(a[4]) + u128::from(b[4]),
    ])
}

pub(super) fn fe_sub(a: [u64; 5], b: [u64; 5]) -> [u64; 5] {
    const TWO_P_0: u128 = (1 << 52) - 38;
    const TWO_P_HI: u128 = (1 << 52) - 2;
    fe_reduce([
        u128::from(a[0]) + TWO_P_0 - u128::from(b[0]),
        u128::from(a[1]) + TWO_P_HI - u128::from(b[1]),
        u128::from(a[2]) + TWO_P_HI - u128::from(b[2]),
        u128::from(a[3]) + TWO_P_HI - u128::from(b[3]),
        u128::from(a[4]) + TWO_P_HI - u128::from(b[4]),
    ])
}

pub(super) fn fe_mul(a: [u64; 5], b: [u64; 5]) -> [u64; 5] {
    let mut t = [0u128; 5];
    for i in 0..5 {
        for j in 0..5 {
            let prod = u128::from(a[i]) * u128::from(b[j]);
            if i + j < 5 {
                t[i + j] += prod;
            } else {
                t[i + j - 5] += 19 * prod;
            }
        }
    }
    fe_reduce(t)
}

/// Verify `y` (already canonical `< p` and excluding `y = ±1` via the
/// small-order table) satisfies Euler's criterion for `-x^2 + y^2 = 1 + d x^2 y^2`
/// over `GF(2^255 - 19)`: since `v = d*y^2 + 1 != 0` and `u = y^2 - 1 != 0`,
/// `u / v` is a non-zero square iff `(u * v)^((p - 1) / 2) == 1 mod p`.
fn is_on_ed25519_curve(y_bytes: &[u8; ED25519_PUBLIC_KEY_LEN]) -> bool {
    const ONE: [u64; 5] = [1, 0, 0, 0, 0];
    let y = fe_from_y_bytes(y_bytes);
    let y2 = fe_mul(y, y);
    let u = fe_sub(y2, ONE);
    let v = fe_add(fe_mul(ED25519_D_LIMBS, y2), ONE);
    let uv = fe_mul(u, v);
    // `(p - 1) / 2 = 2^254 - 10`: bits 253..=4 are 1, bits 3..=0 are `0110`.
    let mut acc = ONE;
    for bit in (0..254).rev() {
        acc = fe_mul(acc, acc);
        if bit >= 4 || bit == 2 || bit == 1 {
            acc = fe_mul(acc, uv);
        }
    }
    fe_canon(acc) == ONE
}

fn extract_ed25519_spki_key(der: &[u8]) -> Result<[u8; ED25519_PUBLIC_KEY_LEN], &'static str> {
    let raw = der
        .strip_prefix(&ED25519_SPKI_PREFIX)
        .ok_or("expected an Ed25519 SubjectPublicKeyInfo (SPKI) DER public key")?;
    raw.try_into()
        .map_err(|_| "expected a 32-byte Ed25519 public key inside SPKI DER")
}

fn parse_pem_blocks(
    bytes: &[u8],
    header: &str,
    footer: &str,
) -> Result<Vec<Zeroizing<Vec<u8>>>, &'static str> {
    let text = std::str::from_utf8(bytes).map_err(|_| "PEM file is not valid UTF-8")?;
    let mut blocks = Vec::new();
    let mut current: Option<Zeroizing<String>> = None;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if let Some(buf) = current.as_mut() {
            if line == footer {
                // Decode directly into a `Zeroizing<Vec<u8>>` so a base64 error
                // after a valid secret prefix still wipes any partially decoded
                // PKCS#8 seed bytes on drop.
                let mut decoded = Zeroizing::new(Vec::new());
                STANDARD
                    .decode_vec(buf.as_bytes(), &mut decoded)
                    .map_err(|_| "invalid base64 inside PEM block")?;
                blocks.push(decoded);
                current = None;
            } else {
                buf.push_str(line);
            }
        } else if line.is_empty() || line.starts_with('#') {
            continue;
        } else if line == header {
            current = Some(Zeroizing::new(String::with_capacity(bytes.len())));
        } else {
            return Err("unexpected line outside PEM block");
        }
    }
    if current.is_some() {
        return Err("unterminated PEM block");
    }
    if blocks.is_empty() {
        return Err("no PEM blocks found");
    }
    Ok(blocks)
}

fn validate_signature_fields(
    sig_path: &Path,
    sig: &BundleSignature,
) -> Result<[u8; ED25519_SIGNATURE_LEN], BundleError> {
    if sig.schema != BUNDLE_SIGNATURE_SCHEMA {
        return Err(SignatureError::UnknownSignatureSchema {
            found: sig.schema.clone(),
        }
        .into());
    }
    if sig.algorithm != BUNDLE_SIGNATURE_ALGORITHM {
        return Err(SignatureError::UnsupportedAlgorithm {
            found: sig.algorithm.clone(),
        }
        .into());
    }
    if !is_sha256_hex(&sig.key_id) {
        return Err(SignatureError::InvalidSignatureFile {
            path: sig_path.to_path_buf(),
            detail: "key_id must be a 64-character lowercase hex SHA-256 digest".into(),
        }
        .into());
    }
    if !is_sha256_hex(&sig.manifest_sha256) {
        return Err(SignatureError::InvalidSignatureFile {
            path: sig_path.to_path_buf(),
            detail: "manifest_sha256 must be a 64-character lowercase hex SHA-256 digest".into(),
        }
        .into());
    }
    let decoded = STANDARD
        .decode(sig.signature_base64.as_bytes())
        .map_err(|err| SignatureError::InvalidSignatureFile {
            path: sig_path.to_path_buf(),
            detail: format!("signature_base64 is not valid standard base64: {err}"),
        })?;
    decoded.try_into().map_err(|_| {
        SignatureError::InvalidSignatureFile {
            path: sig_path.to_path_buf(),
            detail: "decoded Ed25519 signature must be exactly 64 bytes".into(),
        }
        .into()
    })
}
