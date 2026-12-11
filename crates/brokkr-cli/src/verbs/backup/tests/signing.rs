//! Unit tests for detached Ed25519 recovery-bundle signing and offline
//! verification (proposed decision 0155, #1606).

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use brokkr_core::canonical::sha256_bytes;
use brokkr_store::backup::{backup as snapshot_legacy, BackupOptions, JOURNAL_BACKUP_FORMAT};
use brokkr_store::Store;
use ring::rand::SystemRandom;
use ring::signature::{Ed25519KeyPair, KeyPair};
use tempfile::TempDir;

use zeroize::Zeroizing;

use super::super::bundle::{
    dir_regular_bytes, parse_bundle_manifest, BundleError, VerificationKind, BUNDLE_MANIFEST_FILE,
    DEFAULT_MAX_ARTIFACT_BYTES, INVENTORY_FILE, MANIFESTS_DIR, RECOVERY_BUNDLE_FORMAT,
};
use super::super::collect::{read_artifact_bytes, take_bundle_signed, BundleOptions};
use super::super::drill::run_restore_drill;
use super::super::restore::{restore_bundle, verify_bundle_offline, BundleRestoreOptions};
use super::super::signature::{
    fe_add, fe_canon, fe_from_y_bytes, fe_mul, fe_sub, probe_unverified_signature, BundleSignature,
    KeyFileRole, PublicKeyRejection, SignatureError, SignatureStatus, SigningKey, VerifyKeyring,
    BUNDLE_SIGNATURE_ALGORITHM, BUNDLE_SIGNATURE_FILE, BUNDLE_SIGNATURE_SCHEMA, ED25519_D_LIMBS,
    KEY_FILE_MAX_BYTES, SIGNATURE_SIDECAR_MAX_BYTES,
};
use super::super::{
    backup, restore, restore_drill, verify_backup, verify_backup_report, verify_backup_report_with,
    BackupArgs, RestoreArgs, RestoreDrillArgs, VerifyBackupArgs,
};
use super::bundle_tests::{init_repo_with_commit, plant_cited_run, write_artifact};
use crate::cli_args::JournalArgs;

const PKCS8_V1_ED25519_PREFIX: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];
const SPKI_ED25519_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

fn encode_pem(label: &str, der: &[u8]) -> String {
    let b64 = STANDARD.encode(der);
    let mut out = format!("-----BEGIN {label}-----\n");
    for chunk in b64.as_bytes().chunks(64) {
        out.push_str(std::str::from_utf8(chunk).unwrap());
        out.push('\n');
    }
    out.push_str(&format!("-----END {label}-----\n"));
    out
}

fn write_mode(path: &Path, bytes: &[u8], mode: u32) {
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

struct TestKeyMaterial {
    seed: [u8; 32],
    pkcs8_v1_der: Vec<u8>,
    pkcs8_v2_der: Vec<u8>,
    pub_raw: [u8; 32],
    spki_der: Vec<u8>,
    key_id: String,
}

impl TestKeyMaterial {
    fn from_seed(seed: [u8; 32]) -> Self {
        let kp = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
        let pub_raw: [u8; 32] = kp.public_key().as_ref().try_into().unwrap();
        let mut pkcs8_v1_der = PKCS8_V1_ED25519_PREFIX.to_vec();
        pkcs8_v1_der.extend_from_slice(&seed);
        let rng = SystemRandom::new();
        let pkcs8_v2_der = Ed25519KeyPair::generate_pkcs8(&rng)
            .unwrap()
            .as_ref()
            .to_vec();
        let mut spki_der = SPKI_ED25519_PREFIX.to_vec();
        spki_der.extend_from_slice(&pub_raw);
        let key_id = sha256_bytes(&pub_raw);
        Self {
            seed,
            pkcs8_v1_der,
            pkcs8_v2_der,
            pub_raw,
            spki_der,
            key_id,
        }
    }

    fn private_pem(&self) -> String {
        encode_pem("PRIVATE KEY", &self.pkcs8_v1_der)
    }

    fn public_pem(&self) -> String {
        encode_pem("PUBLIC KEY", &self.spki_der)
    }
}

fn copy_dir_all(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if src_path.is_dir() {
            copy_dir_all(&src_path, &dst_path);
        } else {
            fs::copy(&src_path, &dst_path).unwrap();
        }
    }
}

fn flip_first_byte(path: &Path) {
    let mut bytes = fs::read(path).unwrap();
    bytes[0] ^= 0x01;
    fs::write(path, bytes).unwrap();
}

#[test]
fn signing_key_accepts_raw_seed_and_pkcs8_formats_and_redacts_debug() {
    let dir = TempDir::new().unwrap();
    let mat = TestKeyMaterial::from_seed([0x42; 32]);
    let payload = br#"{"format":"brokkr.recovery-bundle.v1"}"#;

    let seed_path = dir.path().join("seed.key");
    write_mode(&seed_path, &mat.seed, 0o600);
    let der_v1_path = dir.path().join("v1.der");
    write_mode(&der_v1_path, &mat.pkcs8_v1_der, 0o400);
    let pem_v1_path = dir.path().join("v1.pem");
    write_mode(
        &pem_v1_path,
        format!("# backup signing key\n\n{}\n", mat.private_pem()).as_bytes(),
        0o600,
    );
    let der_v2_path = dir.path().join("v2.der");
    write_mode(&der_v2_path, &mat.pkcs8_v2_der, 0o600);
    let pem_v2_path = dir.path().join("v2.pem");
    write_mode(
        &pem_v2_path,
        encode_pem("PRIVATE KEY", &mat.pkcs8_v2_der).as_bytes(),
        0o600,
    );

    let k_seed = SigningKey::load(&seed_path).unwrap();
    let k_v1_der = SigningKey::load(&der_v1_path).unwrap();
    let k_v1_pem = SigningKey::load(&pem_v1_path).unwrap();
    let k_v2_der = SigningKey::load(&der_v2_path).unwrap();
    let k_v2_pem = SigningKey::load(&pem_v2_path).unwrap();

    let dbg = format!("{k_seed:?}");
    assert_eq!(dbg, "SigningKey(REDACTED)");
    assert!(!dbg.contains(&mat.key_id));

    let s_seed = k_seed.sign_manifest(payload);
    assert_eq!(s_seed, k_v1_der.sign_manifest(payload));
    assert_eq!(s_seed, k_v1_pem.sign_manifest(payload));
    assert_eq!(s_seed.schema, BUNDLE_SIGNATURE_SCHEMA);
    assert_eq!(s_seed.algorithm, BUNDLE_SIGNATURE_ALGORITHM);
    assert_eq!(s_seed.key_id, mat.key_id);
    assert_eq!(s_seed.manifest_sha256, sha256_bytes(payload));
    assert_eq!(
        k_v2_der.sign_manifest(payload),
        k_v2_pem.sign_manifest(payload)
    );
}

#[test]
fn signed_sidecar_fits_within_sidecar_byte_bound() {
    let dir = TempDir::new().unwrap();
    let mat = TestKeyMaterial::from_seed([0x43; 32]);
    let seed_path = dir.path().join("seed.key");
    write_mode(&seed_path, &mat.seed, 0o600);
    let key = SigningKey::load(&seed_path).unwrap();
    let sig = key.sign_manifest(br#"{"format":"brokkr.recovery-bundle.v1"}"#);
    let sidecar_json = sig.to_canonical_bytes().unwrap();
    assert!((sidecar_json.len() as u64) <= SIGNATURE_SIDECAR_MAX_BYTES);
}

#[test]
fn raw_seed_starting_with_pem_prefix_loads_as_ed25519_seed() {
    let dir = TempDir::new().unwrap();
    let mut seed = [0u8; 32];
    seed[..11].copy_from_slice(b"-----BEGIN ");
    let mat = TestKeyMaterial::from_seed(seed);
    let seed_path = dir.path().join("pem-prefix-seed.key");
    write_mode(&seed_path, &seed, 0o600);
    let pub_path = dir.path().join("pub.raw");
    fs::write(&pub_path, mat.pub_raw).unwrap();

    let signer = SigningKey::load(&seed_path).unwrap();
    let payload = br#"{"format":"brokkr.recovery-bundle.v1"}"#;
    let sig = signer.sign_manifest(payload);
    assert_eq!(sig.key_id, mat.key_id);
    let bundle_dir = dir.path().join("bundle");
    fs::create_dir(&bundle_dir).unwrap();
    fs::write(
        bundle_dir.join(BUNDLE_SIGNATURE_FILE),
        sig.to_canonical_bytes().unwrap(),
    )
    .unwrap();
    let ring = VerifyKeyring::load(&pub_path).unwrap();
    let verified = ring
        .verify_manifest_signature(&bundle_dir, payload)
        .unwrap();
    assert_eq!(verified.key_id, mat.key_id);
}

#[test]
fn private_key_hygiene_refuses_open_modes_symlinks_non_regular_and_oversized() {
    let dir = TempDir::new().unwrap();
    let mat = TestKeyMaterial::from_seed([0x11; 32]);

    for open_mode in [0o644, 0o640, 0o604, 0o660, 0o601] {
        let p = dir.path().join(format!("open-{open_mode:o}.pem"));
        write_mode(&p, mat.private_pem().as_bytes(), open_mode);
        let err = SigningKey::load(&p).unwrap_err();
        assert!(matches!(
            err,
            BundleError::Signature(SignatureError::PrivateKeyPermissionsTooOpen { mode, .. })
            if mode == open_mode
        ));
    }

    let good = dir.path().join("good.pem");
    write_mode(&good, mat.private_pem().as_bytes(), 0o600);
    let link = dir.path().join("link.pem");
    symlink(&good, &link).unwrap();
    assert!(matches!(
        SigningKey::load(&link).unwrap_err(),
        BundleError::Signature(SignatureError::KeyFileSymlink {
            role: KeyFileRole::Signing,
            ..
        })
    ));

    let subdir = dir.path().join("keydir");
    fs::create_dir(&subdir).unwrap();
    assert!(matches!(
        SigningKey::load(&subdir).unwrap_err(),
        BundleError::Signature(SignatureError::KeyFileNotRegular {
            role: KeyFileRole::Signing,
            ..
        })
    ));
    let absent_err = SigningKey::load(&dir.path().join("absent.pem")).unwrap_err();
    assert!(matches!(
        absent_err,
        BundleError::Signature(SignatureError::MissingKeyFile {
            role: KeyFileRole::Signing,
            ..
        })
    ));
    assert!(!absent_err.to_string().contains("bundle entry"));
    assert!(matches!(
        SigningKey::load(&good.join("not-a-dir.pem")).unwrap_err(),
        BundleError::NotDirectory(_)
    ));

    let huge = dir.path().join("huge.key");
    write_mode(&huge, &vec![b'A'; (KEY_FILE_MAX_BYTES + 1) as usize], 0o600);
    assert!(matches!(
        SigningKey::load(&huge).unwrap_err(),
        BundleError::Signature(SignatureError::KeyFileTooLarge {
            role: KeyFileRole::Signing,
            bound,
            ..
        }) if bound == KEY_FILE_MAX_BYTES
    ));

    let db_path = dir.path().join("hygiene.db");
    plant_cited_run(&db_path, "run-hygiene", &[], &[]);
    let store = Store::open_read_only(&db_path).unwrap();
    let open_key = dir.path().join("open-for-bundle.pem");
    write_mode(&open_key, mat.private_pem().as_bytes(), 0o644);
    let dest = dir.path().join("must-not-be-created");
    let err = take_bundle_signed(
        &store,
        BundleOptions {
            to: &dest,
            now: "2026-12-06T00:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
            artifacts_root: None,
            repo: None,
            max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
            sign_key: Some(&open_key),
        },
    )
    .unwrap_err();
    assert!(matches!(
        err,
        BundleError::Signature(SignatureError::PrivateKeyPermissionsTooOpen { mode: 0o644, .. })
    ));
    assert!(!dest.exists(), "refused --sign-key must not create --to");
}

#[test]
fn private_key_parser_refuses_malformed_inputs_without_leaking_bytes() {
    let dir = TempDir::new().unwrap();
    let mat = TestKeyMaterial::from_seed([0x12; 32]);
    let secret_marker = "TOP_SECRET_PRIVATE_KEY_BYTES_999";
    let partial_pkcs8_b64 = STANDARD.encode(&mat.pkcs8_v1_der);
    let bad_cases: [(&str, Vec<u8>); 9] = [
        (
            "non-utf8.pem",
            b"#\xff\xfe-----BEGIN PRIVATE KEY-----".to_vec(),
        ),
        (
            "bad-b64.pem",
            format!(
                "-----BEGIN PRIVATE KEY-----\n***{secret_marker}***\n-----END PRIVATE KEY-----\n"
            )
            .into_bytes(),
        ),
        (
            "partial-secret-bad-b64.pem",
            format!(
                "-----BEGIN PRIVATE KEY-----\n{partial_pkcs8_b64}***\n-----END PRIVATE KEY-----\n"
            )
            .into_bytes(),
        ),
        (
            "unterminated.pem",
            format!("-----BEGIN PRIVATE KEY-----\n{secret_marker}\n").into_bytes(),
        ),
        ("empty-comments.pem", b"# only a comment\n\n".to_vec()),
        (
            "two-blocks.pem",
            format!("{}{}", mat.private_pem(), mat.private_pem()).into_bytes(),
        ),
        ("wrong-label.pem", mat.public_pem().into_bytes()),
        (
            "bad-der-in-pem.pem",
            encode_pem("PRIVATE KEY", b"not-a-pkcs8-der").into_bytes(),
        ),
        (
            "bad-raw-der.bin",
            format!("raw-{secret_marker}").into_bytes(),
        ),
    ];
    for (name, bytes) in bad_cases {
        let p = dir.path().join(name);
        write_mode(&p, &bytes, 0o600);
        let err = SigningKey::load(&p).unwrap_err();
        assert!(
            matches!(
                err,
                BundleError::Signature(SignatureError::InvalidPrivateKey { .. })
            ),
            "{name}: expected InvalidPrivateKey, got {err:?}"
        );
        assert!(
            !err.to_string().contains(secret_marker),
            "{name}: error Display leaked private key bytes: {err}"
        );
    }
}

#[test]
fn verify_keyring_accepts_raw_spki_and_multi_key_pem() {
    let dir = TempDir::new().unwrap();
    let mat_a = TestKeyMaterial::from_seed([0x21; 32]);
    let mat_b = TestKeyMaterial::from_seed([0x22; 32]);

    let key_a_path = dir.path().join("a.pem");
    let key_b_path = dir.path().join("b.pem");
    write_mode(&key_a_path, mat_a.private_pem().as_bytes(), 0o600);
    write_mode(&key_b_path, mat_b.private_pem().as_bytes(), 0o600);
    let signer_a = SigningKey::load(&key_a_path).unwrap();
    let signer_b = SigningKey::load(&key_b_path).unwrap();

    let manifest_bytes = br#"{"format":"brokkr.recovery-bundle.v1","test":1}"#;
    let bundle_a = dir.path().join("bundle-a");
    let bundle_b = dir.path().join("bundle-b");
    fs::create_dir(&bundle_a).unwrap();
    fs::create_dir(&bundle_b).unwrap();
    fs::write(
        bundle_a.join(BUNDLE_SIGNATURE_FILE),
        serde_json::to_vec_pretty(&signer_a.sign_manifest(manifest_bytes)).unwrap(),
    )
    .unwrap();
    fs::write(
        bundle_b.join(BUNDLE_SIGNATURE_FILE),
        serde_json::to_vec_pretty(&signer_b.sign_manifest(manifest_bytes)).unwrap(),
    )
    .unwrap();

    let raw_pub = dir.path().join("a.pub.raw");
    fs::write(&raw_pub, mat_a.pub_raw).unwrap();
    let ring_raw = VerifyKeyring::load(&raw_pub).unwrap();
    assert_eq!(
        ring_raw
            .verify_manifest_signature(&bundle_a, manifest_bytes)
            .unwrap()
            .key_id,
        mat_a.key_id
    );

    let spki_pub = dir.path().join("a.pub.der");
    fs::write(&spki_pub, &mat_a.spki_der).unwrap();
    let ring_spki = VerifyKeyring::load(&spki_pub).unwrap();
    assert_eq!(
        ring_spki
            .verify_manifest_signature(&bundle_a, manifest_bytes)
            .unwrap()
            .key_id,
        mat_a.key_id
    );

    let keyring_path = dir.path().join("keyring.pem");
    fs::write(
        &keyring_path,
        format!(
            "# 2026 primary\n{}\n# 2027 rotation\n{}\n",
            mat_a.public_pem(),
            mat_b.public_pem()
        ),
    )
    .unwrap();
    let multi = VerifyKeyring::load(&keyring_path).unwrap();
    assert_eq!(
        multi
            .verify_manifest_signature(&bundle_a, manifest_bytes)
            .unwrap()
            .key_id,
        mat_a.key_id
    );
    assert_eq!(
        multi
            .verify_manifest_signature(&bundle_b, manifest_bytes)
            .unwrap()
            .key_id,
        mat_b.key_id
    );
}

#[test]
fn verify_keyring_refuses_symlinks_and_malformed_public_keys() {
    let dir = TempDir::new().unwrap();
    let mat = TestKeyMaterial::from_seed([0x23; 32]);
    let good = dir.path().join("good.pub.pem");
    fs::write(&good, mat.public_pem()).unwrap();
    let sym_pub = dir.path().join("sym.pub");
    symlink(&good, &sym_pub).unwrap();
    assert!(matches!(
        VerifyKeyring::load(&sym_pub).unwrap_err(),
        BundleError::Signature(SignatureError::KeyFileSymlink {
            role: KeyFileRole::Verify,
            ..
        })
    ));
    let missing_vk = VerifyKeyring::load(&dir.path().join("absent.pub")).unwrap_err();
    assert!(matches!(
        missing_vk,
        BundleError::Signature(SignatureError::MissingKeyFile {
            role: KeyFileRole::Verify,
            ..
        })
    ));
    assert!(!missing_vk.to_string().contains("bundle entry"));
    let pub_dir = dir.path().join("pubdir");
    fs::create_dir(&pub_dir).unwrap();
    assert!(matches!(
        VerifyKeyring::load(&pub_dir).unwrap_err(),
        BundleError::Signature(SignatureError::KeyFileNotRegular {
            role: KeyFileRole::Verify,
            ..
        })
    ));
    let huge_pub = dir.path().join("huge.pub");
    fs::write(&huge_pub, vec![b'B'; (KEY_FILE_MAX_BYTES + 1) as usize]).unwrap();
    assert!(matches!(
        VerifyKeyring::load(&huge_pub).unwrap_err(),
        BundleError::Signature(SignatureError::KeyFileTooLarge {
            role: KeyFileRole::Verify,
            bound,
            ..
        }) if bound == KEY_FILE_MAX_BYTES
    ));

    let mut short_spki = SPKI_ED25519_PREFIX.to_vec();
    short_spki.extend_from_slice(&[0x99; 31]);
    let bad_pubs: [(&str, Vec<u8>); 6] = [
        ("empty.pem", b"".to_vec()),
        ("garbage.pem", b"not a pem block\n".to_vec()),
        (
            "unterminated.pem",
            b"-----BEGIN PUBLIC KEY-----\nAAAAAAAA\n".to_vec(),
        ),
        (
            "bad-prefix.pem",
            encode_pem("PUBLIC KEY", &[0x30; 44]).into_bytes(),
        ),
        (
            "short-spki.pem",
            encode_pem("PUBLIC KEY", &short_spki).into_bytes(),
        ),
        ("non-utf8.pub", vec![0xff; 40]),
    ];
    for (name, bytes) in bad_pubs {
        let p = dir.path().join(name);
        fs::write(&p, bytes).unwrap();
        let err = VerifyKeyring::load(&p).unwrap_err();
        assert!(
            matches!(
                err,
                BundleError::Signature(SignatureError::InvalidVerifyKey { .. })
            ),
            "{name}: expected InvalidVerifyKey, got {err:?}"
        );
    }

    // Bind stray-line and unterminated-PEM checks independently of `no PEM blocks found`.
    for (name, body, expected_detail) in [
        (
            "valid-plus-stray.pem",
            format!("{}stray garbage line\n", mat.public_pem()),
            "unexpected line outside PEM block",
        ),
        (
            "valid-plus-unterminated.pem",
            format!("{}-----BEGIN PUBLIC KEY-----\nAAAAAAAA\n", mat.public_pem()),
            "unterminated PEM block",
        ),
    ] {
        let p = dir.path().join(name);
        fs::write(&p, body).unwrap();
        let err = VerifyKeyring::load(&p).unwrap_err();
        assert!(
            matches!(
                err,
                BundleError::Signature(SignatureError::InvalidVerifyKey { detail, .. })
                    if detail.contains(expected_detail)
            ),
            "{name}: expected detail containing '{expected_detail}', got {err:?}"
        );
    }
}

fn setup_signed_store(
    dir: &Path,
    run_id: &str,
    seed: [u8; 32],
) -> (PathBuf, Store, TestKeyMaterial, PathBuf, PathBuf) {
    let db_path = dir.join("journal.db");
    plant_cited_run(&db_path, run_id, &[], &[]);
    let store = Store::open_read_only(&db_path).unwrap();
    let mat = TestKeyMaterial::from_seed(seed);
    let priv_key = dir.join("signing.pem");
    let pub_key = dir.join("verify.pem");
    write_mode(&priv_key, mat.private_pem().as_bytes(), 0o600);
    fs::write(&pub_key, mat.public_pem()).unwrap();
    (db_path, store, mat, priv_key, pub_key)
}

fn assert_signing_key_in_payload_refused(
    dir: &Path,
    db_name: &str,
    run_id: &str,
    art_root: &Path,
    cited_sha: &str,
    sign_key: &Path,
    now: &str,
) -> BundleError {
    let db_path = dir.join(db_name);
    plant_cited_run(&db_path, run_id, &[cited_sha], &[]);
    let store = Store::open_read_only(&db_path).unwrap();
    let dest = dir.join("bundle-out");
    let err = take_bundle_signed(
        &store,
        BundleOptions {
            to: &dest,
            now,
            projection: brokkr_view::VIEW_VERSION,
            artifacts_root: Some(art_root),
            repo: None,
            max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
            sign_key: Some(sign_key),
        },
    )
    .unwrap_err();
    assert!(matches!(
        err,
        BundleError::Signature(SignatureError::SigningKeyInBundlePayload { .. })
    ));
    assert!(!dest.join(BUNDLE_MANIFEST_FILE).exists());
    assert!(!dest.join(BUNDLE_SIGNATURE_FILE).exists());
    err
}

#[test]
fn signed_bundle_round_trip_and_unsigned_byte_identical() {
    let dir = TempDir::new().unwrap();
    let (_db_path, store, mat, priv_key, pub_key) =
        setup_signed_store(dir.path(), "run-roundtrip", [0x55; 32]);

    let now = "2026-12-06T12:00:00Z";
    let unsigned_dir = dir.path().join("unsigned");
    let signed_dir = dir.path().join("signed");
    let (u_manifest, u_sig) = take_bundle_signed(
        &store,
        BundleOptions {
            to: &unsigned_dir,
            now,
            projection: brokkr_view::VIEW_VERSION,
            artifacts_root: None,
            repo: None,
            max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
            sign_key: None,
        },
    )
    .unwrap();
    let (s_manifest, s_sig) = take_bundle_signed(
        &store,
        BundleOptions {
            to: &signed_dir,
            now,
            projection: brokkr_view::VIEW_VERSION,
            artifacts_root: None,
            repo: None,
            max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
            sign_key: Some(&priv_key),
        },
    )
    .unwrap();

    assert!(u_sig.is_none());
    assert!(!unsigned_dir.join(BUNDLE_SIGNATURE_FILE).exists());
    assert_eq!(s_sig.unwrap().key_id, mat.key_id);
    assert_eq!(u_manifest, s_manifest);
    assert_eq!(
        fs::read(unsigned_dir.join(BUNDLE_MANIFEST_FILE)).unwrap(),
        fs::read(signed_dir.join(BUNDLE_MANIFEST_FILE)).unwrap(),
    );

    let u_drill = run_restore_drill(&unsigned_dir, None, None).unwrap();
    assert_eq!(u_drill.authenticity_status, "integrity-only (unsigned)");
    assert_eq!(u_drill.verification.kind, VerificationKind::IntegrityOnly);
    assert!(!u_drill.verification.authenticated_provenance);
    assert!(matches!(
        run_restore_drill(&unsigned_dir, None, Some(&pub_key)).unwrap_err(),
        BundleError::Signature(SignatureError::MissingSignature(_))
    ));
    assert!(matches!(
        verify_bundle_offline(&unsigned_dir, Some(&pub_key)).unwrap_err(),
        BundleError::Signature(SignatureError::MissingSignature(_))
    ));

    let sig_len = fs::metadata(signed_dir.join(BUNDLE_SIGNATURE_FILE))
        .unwrap()
        .len();
    let expected_status = format!("verified (ed25519 key {})", mat.key_id);
    let (_, offline_sig) = verify_bundle_offline(&signed_dir, Some(&pub_key)).unwrap();
    assert!(matches!(
        offline_sig,
        SignatureStatus::Verified(ref sig) if sig.key_id == mat.key_id && sig.sidecar_bytes == sig_len
    ));
    assert!(matches!(
        verify_bundle_offline(&signed_dir, None).unwrap().1,
        SignatureStatus::UnverifiedPresent { sidecar_bytes } if sidecar_bytes == sig_len
    ));

    let s_drill = run_restore_drill(&signed_dir, None, Some(&pub_key)).unwrap();
    assert_eq!(s_drill.authenticity_status, expected_status);
    assert_eq!(s_drill.verification.kind, VerificationKind::VerifiedEd25519);
    assert!(s_drill.verification.authenticated_provenance);
    assert_eq!(
        s_drill.verification.key_id.as_deref(),
        Some(mat.key_id.as_str())
    );
    assert_eq!(
        s_drill.total_bundle_bytes,
        u_drill.total_bundle_bytes + sig_len
    );
    assert_eq!(
        s_drill.total_bundle_bytes,
        dir_regular_bytes(&signed_dir).unwrap()
    );

    let restored = restore_bundle(BundleRestoreOptions {
        from: &signed_dir,
        to: &dir.path().join("restored.db"),
        manifests_to: None,
        artifacts_to: None,
        repo_to: None,
        verify_key: Some(&pub_key),
    })
    .unwrap();
    assert_eq!(restored.authenticity_status, expected_status);
    assert!(restored.verification.authenticated_provenance);
}

#[test]
fn signed_bundle_without_verify_key_reports_unverified_and_keeps_byte_total() {
    let dir = TempDir::new().unwrap();
    let (signed_dir, pub_key, _, _, _) = make_signed_bundle_fixture(dir.path());
    let unverified_status = "integrity-only (unverified signature present)";

    let verified_drill = run_restore_drill(&signed_dir, None, Some(&pub_key)).unwrap();
    let unverified_drill = run_restore_drill(&signed_dir, None, None).unwrap();
    assert_eq!(unverified_drill.authenticity_status, unverified_status);
    assert_eq!(
        unverified_drill.verification.kind,
        VerificationKind::IntegrityOnly
    );
    assert!(!unverified_drill.verification.authenticated_provenance);
    assert_eq!(unverified_drill.verification.key_id, None);
    assert_eq!(
        unverified_drill.total_bundle_bytes,
        verified_drill.total_bundle_bytes
    );
    assert_eq!(
        unverified_drill.total_bundle_bytes,
        dir_regular_bytes(&signed_dir).unwrap()
    );

    let vb_unverified = verify_backup_report(&signed_dir, None).unwrap();
    assert_eq!(vb_unverified.authenticity_status, unverified_status);
    assert_eq!(
        vb_unverified.verification.kind,
        VerificationKind::IntegrityOnly
    );
    assert!(!vb_unverified.verification.authenticated_provenance);

    let restored_unverified = restore_bundle(BundleRestoreOptions {
        from: &signed_dir,
        to: &dir.path().join("restored-unverified.db"),
        manifests_to: None,
        artifacts_to: None,
        repo_to: None,
        verify_key: None,
    })
    .unwrap();
    assert_eq!(restored_unverified.authenticity_status, unverified_status);
    assert!(!restored_unverified.verification.authenticated_provenance);

    let sym_sig_bundle = dir.path().join("signed-sym-sig");
    copy_dir_all(&signed_dir, &sym_sig_bundle);
    let moved_sig = dir.path().join("external-moved.sig");
    fs::rename(sym_sig_bundle.join(BUNDLE_SIGNATURE_FILE), &moved_sig).unwrap();
    symlink(&moved_sig, sym_sig_bundle.join(BUNDLE_SIGNATURE_FILE)).unwrap();
    let sym_drill = run_restore_drill(&sym_sig_bundle, None, None).unwrap();
    assert_eq!(sym_drill.authenticity_status, unverified_status);
    assert_eq!(
        sym_drill.total_bundle_bytes,
        dir_regular_bytes(&sym_sig_bundle).unwrap()
    );
}

#[test]
fn backup_cli_handlers_cover_signed_bundle_and_legacy_verify_key_refusal() {
    let dir = TempDir::new().unwrap();
    let (db_path, store, _mat, priv_key, pub_key) =
        setup_signed_store(dir.path(), "run-cli", [0x56; 32]);

    let cli_signed = dir.path().join("cli-signed");
    backup(
        dir.path(),
        BackupArgs {
            to: cli_signed.clone(),
            journal: JournalArgs {
                realms: None,
                db: Some(db_path),
            },
            bundle: false,
            artifacts_root: None,
            repo: None,
            max_artifact_bytes: None,
            sign_key: Some(priv_key),
        },
    )
    .unwrap();
    assert!(cli_signed.join(BUNDLE_MANIFEST_FILE).is_file());
    assert!(cli_signed.join(BUNDLE_SIGNATURE_FILE).is_file());
    verify_backup(VerifyBackupArgs {
        from: cli_signed.clone(),
        verify_key: Some(pub_key.clone()),
    })
    .unwrap();
    restore_drill(RestoreDrillArgs {
        from: cli_signed.clone(),
        work_dir: None,
        verify_key: Some(pub_key.clone()),
    })
    .unwrap();
    restore(RestoreArgs {
        from: cli_signed,
        to: dir.path().join("cli-restored.db"),
        manifests_to: None,
        artifacts_to: None,
        repo_to: None,
        verify_key: Some(pub_key.clone()),
    })
    .unwrap();

    let legacy_dir = dir.path().join("legacy");
    snapshot_legacy(
        &store,
        BackupOptions {
            to: &legacy_dir,
            now: "2026-12-06T12:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
        },
    )
    .unwrap();
    verify_backup(VerifyBackupArgs {
        from: legacy_dir.clone(),
        verify_key: None,
    })
    .unwrap();
    for err in [
        verify_backup(VerifyBackupArgs {
            from: legacy_dir.clone(),
            verify_key: Some(pub_key.clone()),
        })
        .unwrap_err(),
        restore(RestoreArgs {
            from: legacy_dir.clone(),
            to: dir.path().join("legacy-must-stay-absent.db"),
            manifests_to: None,
            artifacts_to: None,
            repo_to: None,
            verify_key: Some(pub_key.clone()),
        })
        .unwrap_err(),
    ] {
        assert!(matches!(
            err.downcast_ref::<BundleError>(),
            Some(BundleError::Signature(
                SignatureError::LegacyBackupNotSignable(_)
            ))
        ));
    }
    assert!(matches!(
        run_restore_drill(&legacy_dir, None, Some(&pub_key)).unwrap_err(),
        BundleError::Signature(SignatureError::LegacyBackupNotSignable(_))
    ));
}

fn make_signed_bundle_fixture(
    dir: &Path,
) -> (
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
    super::super::bundle::BundleManifest,
    BundleSignature,
) {
    let (repo, commit) = init_repo_with_commit(dir);
    let artifacts_root = dir.join("artifacts-root");
    let art_sha_1 = write_artifact(&artifacts_root, b"signed-artifact-payload-1");
    let art_sha_2 = write_artifact(&artifacts_root, b"signed-artifact-payload-2");
    let art_sha_3 = write_artifact(&artifacts_root, b"signed-artifact-payload-3");
    let db_path = dir.join("tamper.db");
    plant_cited_run(
        &db_path,
        "run-signed-1",
        &[&art_sha_1, &art_sha_2],
        &[&commit],
    );
    plant_cited_run(&db_path, "run-signed-2", &[&art_sha_3], &[]);
    let store = Store::open_read_only(&db_path).unwrap();

    let mat = TestKeyMaterial::from_seed([0x77; 32]);
    let other_mat = TestKeyMaterial::from_seed([0x88; 32]);
    let priv_key = dir.join("k.pem");
    let pub_key = dir.join("k.pub.pem");
    let other_pub = dir.join("other.pub.pem");
    write_mode(&priv_key, mat.private_pem().as_bytes(), 0o600);
    fs::write(&pub_key, mat.public_pem()).unwrap();
    fs::write(&other_pub, other_mat.public_pem()).unwrap();

    let clean_bundle = dir.join("clean");
    let (manifest, sig) = take_bundle_signed(
        &store,
        BundleOptions {
            to: &clean_bundle,
            now: "2026-12-06T12:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
            artifacts_root: Some(&artifacts_root),
            repo: Some(&repo),
            max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
            sign_key: Some(&priv_key),
        },
    )
    .unwrap();
    (clean_bundle, pub_key, other_pub, manifest, sig.unwrap())
}

#[test]
fn tampered_manifest_signature_members_and_untrusted_key_fail_closed() {
    let dir = TempDir::new().unwrap();
    let (clean_bundle, pub_key, other_pub, manifest, orig_sig) =
        make_signed_bundle_fixture(dir.path());

    let dest = dir.path().join("out-untrusted.db");
    let err = restore_bundle(BundleRestoreOptions {
        from: &clean_bundle,
        to: &dest,
        manifests_to: None,
        artifacts_to: None,
        repo_to: None,
        verify_key: Some(&other_pub),
    })
    .unwrap_err();
    assert!(matches!(
        err,
        BundleError::Signature(SignatureError::UntrustedKey { .. })
    ));
    assert!(!dest.exists());

    let b_flip_manifest = dir.path().join("flip-manifest");
    copy_dir_all(&clean_bundle, &b_flip_manifest);
    flip_first_byte(&b_flip_manifest.join(BUNDLE_MANIFEST_FILE));
    assert!(matches!(
        verify_bundle_offline(&b_flip_manifest, Some(&pub_key)).unwrap_err(),
        BundleError::Signature(SignatureError::ManifestDigestMismatch { .. })
    ));

    let b_rewritten_sha = dir.path().join("rewritten-sha");
    copy_dir_all(&clean_bundle, &b_rewritten_sha);
    let mut m_bytes = fs::read(b_rewritten_sha.join(BUNDLE_MANIFEST_FILE)).unwrap();
    m_bytes.push(b'\n');
    fs::write(b_rewritten_sha.join(BUNDLE_MANIFEST_FILE), &m_bytes).unwrap();
    let mut forged = orig_sig.clone();
    forged.manifest_sha256 = sha256_bytes(&m_bytes);
    fs::write(
        b_rewritten_sha.join(BUNDLE_SIGNATURE_FILE),
        serde_json::to_vec_pretty(&forged).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        verify_bundle_offline(&b_rewritten_sha, Some(&pub_key)).unwrap_err(),
        BundleError::Signature(SignatureError::InvalidCryptographicSignature { .. })
    ));

    let b_flip_sig = dir.path().join("flip-sig");
    copy_dir_all(&clean_bundle, &b_flip_sig);
    let mut bad_sig = orig_sig;
    let mut raw_sig = STANDARD.decode(&bad_sig.signature_base64).unwrap();
    raw_sig[0] ^= 0x01;
    bad_sig.signature_base64 = STANDARD.encode(&raw_sig);
    fs::write(
        b_flip_sig.join(BUNDLE_SIGNATURE_FILE),
        serde_json::to_vec_pretty(&bad_sig).unwrap(),
    )
    .unwrap();
    assert!(matches!(
        verify_bundle_offline(&b_flip_sig, Some(&pub_key)).unwrap_err(),
        BundleError::Signature(SignatureError::InvalidCryptographicSignature { .. })
    ));

    let b_flip_art = dir.path().join("flip-art");
    copy_dir_all(&clean_bundle, &b_flip_art);
    flip_first_byte(&b_flip_art.join(&manifest.artifacts[0].path));
    assert!(matches!(
        verify_bundle_offline(&b_flip_art, Some(&pub_key)).unwrap_err(),
        BundleError::EntryChecksumMismatch { .. }
    ));
}

#[test]
fn sidecar_symlink_oversized_and_closed_schema_fields_fail_closed() {
    let dir = TempDir::new().unwrap();
    let (clean_bundle, pub_key, _, _, orig_sig) = make_signed_bundle_fixture(dir.path());

    let b_sym = dir.path().join("sym-sig");
    copy_dir_all(&clean_bundle, &b_sym);
    let target_sig = dir.path().join("external.sig");
    fs::rename(b_sym.join(BUNDLE_SIGNATURE_FILE), &target_sig).unwrap();
    symlink(&target_sig, b_sym.join(BUNDLE_SIGNATURE_FILE)).unwrap();
    assert!(matches!(
        verify_bundle_offline(&b_sym, Some(&pub_key)).unwrap_err(),
        BundleError::SymlinkNotAllowed(_)
    ));

    let b_over = dir.path().join("over-sig");
    copy_dir_all(&clean_bundle, &b_over);
    fs::write(
        b_over.join(BUNDLE_SIGNATURE_FILE),
        vec![b' '; (SIGNATURE_SIDECAR_MAX_BYTES + 1) as usize],
    )
    .unwrap();
    assert!(matches!(
        verify_bundle_offline(&b_over, Some(&pub_key)).unwrap_err(),
        BundleError::FileTooLarge { bound, .. } if bound == SIGNATURE_SIDECAR_MAX_BYTES
    ));

    let check_bad_sig = |name: &str, content: Vec<u8>| -> BundleError {
        let b = dir.path().join(name);
        copy_dir_all(&clean_bundle, &b);
        fs::write(b.join(BUNDLE_SIGNATURE_FILE), content).unwrap();
        verify_bundle_offline(&b, Some(&pub_key)).unwrap_err()
    };

    assert!(matches!(
        check_bad_sig("bad-json", b"{not-json".to_vec()),
        BundleError::Signature(SignatureError::InvalidSignatureFile { .. })
    ));
    assert!(matches!(
        check_bad_sig(
            "unknown-field",
            format!(
                r#"{{"schema":"{BUNDLE_SIGNATURE_SCHEMA}","algorithm":"{BUNDLE_SIGNATURE_ALGORITHM}","key_id":"{}","manifest_sha256":"{}","signature_base64":"{}","extra":1}}"#,
                orig_sig.key_id, orig_sig.manifest_sha256, orig_sig.signature_base64
            )
            .into_bytes()
        ),
        BundleError::Signature(SignatureError::InvalidSignatureFile { .. })
    ));

    let mut wrong_schema = orig_sig.clone();
    wrong_schema.schema = "brokkr.recovery-bundle-signature.v99".into();
    assert!(matches!(
        check_bad_sig(
            "wrong-schema",
            serde_json::to_vec_pretty(&wrong_schema).unwrap()
        ),
        BundleError::Signature(SignatureError::UnknownSignatureSchema { .. })
    ));

    let mut wrong_alg = orig_sig.clone();
    wrong_alg.algorithm = "rsa".into();
    assert!(matches!(
        check_bad_sig("wrong-alg", serde_json::to_vec_pretty(&wrong_alg).unwrap()),
        BundleError::Signature(SignatureError::UnsupportedAlgorithm { .. })
    ));

    for (name, mut mutated) in [
        (
            "bad-key-id",
            BundleSignature {
                key_id: "not-hex".into(),
                ..orig_sig.clone()
            },
        ),
        (
            "bad-msha",
            BundleSignature {
                manifest_sha256: "not-hex".into(),
                ..orig_sig.clone()
            },
        ),
        (
            "bad-b64",
            BundleSignature {
                signature_base64: "***invalid***".into(),
                ..orig_sig.clone()
            },
        ),
        (
            "short-sig",
            BundleSignature {
                signature_base64: STANDARD.encode([0u8; 63]),
                ..orig_sig
            },
        ),
    ] {
        mutated.schema = BUNDLE_SIGNATURE_SCHEMA.into();
        assert!(matches!(
            check_bad_sig(name, serde_json::to_vec_pretty(&mutated).unwrap()),
            BundleError::Signature(SignatureError::InvalidSignatureFile { .. })
        ));
    }
}

#[test]
fn signature_error_display_pins_operator_text() {
    let p = std::path::PathBuf::from("/tmp/example");
    let cases = [
        (
            SignatureError::MissingSignature(p.clone()),
            "recovery bundle at '/tmp/example' has no bundle.json.sig: --verify-key requires a \
             detached signature",
        ),
        (
            SignatureError::InvalidSignatureFile {
                path: p.clone(),
                detail: "bad".into(),
            },
            "detached signature '/tmp/example' is invalid: bad",
        ),
        (
            SignatureError::UnknownSignatureSchema { found: "v9".into() },
            "detached signature schema is 'v9'; this build reads \
             'brokkr.recovery-bundle-signature.v1'",
        ),
        (
            SignatureError::UnsupportedAlgorithm {
                found: "rsa".into(),
            },
            "detached signature algorithm 'rsa' is unsupported; expected 'ed25519'",
        ),
        (
            SignatureError::ManifestDigestMismatch {
                found: "aa".into(),
                expected: "bb".into(),
            },
            "detached signature manifest_sha256 is bb; bundle.json sha256 is aa",
        ),
        (
            SignatureError::UntrustedKey {
                key_id: "cc".into(),
            },
            "detached signature key_id 'cc' is not in the trusted --verify-key set",
        ),
        (
            SignatureError::InvalidCryptographicSignature {
                key_id: "dd".into(),
            },
            "detached Ed25519 signature verification failed for key 'dd'",
        ),
    ];
    for (err, expected) in cases {
        assert_eq!(err.to_string(), expected);
    }
    let sig = BundleSignature {
        schema: BUNDLE_SIGNATURE_SCHEMA.into(),
        algorithm: BUNDLE_SIGNATURE_ALGORITHM.into(),
        key_id: "a".repeat(64),
        manifest_sha256: "b".repeat(64),
        signature_base64: STANDARD.encode([0u8; 64]),
    };
    assert_eq!(sig, sig.clone());
}

#[test]
fn key_file_error_display_pins_operator_text() {
    let p = std::path::PathBuf::from("/tmp/example");
    let cases = [
        (
            SignatureError::PrivateKeyPermissionsTooOpen {
                path: p.clone(),
                mode: 0o644,
            },
            "refused: private key '/tmp/example' has permissions 0644; group/other access is not \
             allowed (use chmod 600)",
        ),
        (
            SignatureError::InvalidPrivateKey {
                path: p.clone(),
                detail: "bad key",
            },
            "refused: private key '/tmp/example' is invalid: bad key",
        ),
        (
            SignatureError::InvalidVerifyKey {
                path: p.clone(),
                detail: "bad pub",
            },
            "refused: verify key '/tmp/example' is invalid: bad pub",
        ),
        (
            SignatureError::RejectedVerifyKey {
                path: p.clone(),
                reason: PublicKeyRejection::NonCanonicalEncoding,
            },
            "refused: verify key '/tmp/example' is invalid: Ed25519 public key encoding is non-canonical (y >= 2^255 - 19)",
        ),
        (
            SignatureError::RejectedVerifyKey {
                path: p.clone(),
                reason: PublicKeyRejection::SmallOrderPoint,
            },
            "refused: verify key '/tmp/example' is invalid: Ed25519 public key is a small-order point",
        ),
        (
            SignatureError::RejectedVerifyKey {
                path: p.clone(),
                reason: PublicKeyRejection::OffCurvePoint,
            },
            "refused: verify key '/tmp/example' is invalid: Ed25519 public key is not a valid curve point",
        ),
        (
            SignatureError::MissingKeyFile {
                role: KeyFileRole::Signing,
                path: p.clone(),
            },
            "refused: signing key file '/tmp/example' is missing",
        ),
        (
            SignatureError::KeyFileSymlink {
                role: KeyFileRole::Verify,
                path: p.clone(),
            },
            "refused: verify key file '/tmp/example' is a symbolic link",
        ),
        (
            SignatureError::KeyFileNotRegular {
                role: KeyFileRole::Signing,
                path: p.clone(),
            },
            "refused: signing key file '/tmp/example' is not a regular file",
        ),
        (
            SignatureError::KeyFileTooLarge {
                role: KeyFileRole::Verify,
                path: p.clone(),
                bound: KEY_FILE_MAX_BYTES,
            },
            "refused: verify key file '/tmp/example' exceeds the 65536-byte bound",
        ),
        (
            SignatureError::SigningKeyInBundlePayload { path: p.clone() },
            "refused: bundle payload candidate '/tmp/example' matches --sign-key and cannot be \
             collected into a recovery bundle",
        ),
        (
            SignatureError::LegacyBackupNotSignable(p),
            "refused: '/tmp/example' has no bundle.json (legacy journal-only backup or non-bundle \
             directory); --verify-key requires a signed brokkr.recovery-bundle.v1 recovery bundle",
        ),
    ];
    for (err, expected) in cases {
        assert_eq!(err.to_string(), expected);
    }
}

#[test]
fn cli_flag_implication_and_verify_backup_with_git_cover_all_handler_branches() {
    let dir = TempDir::new().unwrap();
    let (clean_bundle, pub_key, _, _, _) = make_signed_bundle_fixture(dir.path());
    let db_path = dir.path().join("tamper.db");

    // `verify_backup` via `BackupCmd::VerifyBackup` dispatch on a bundle carrying Git refs.
    super::super::run(
        dir.path(),
        super::super::BackupCmd::VerifyBackup(VerifyBackupArgs {
            from: clean_bundle,
            verify_key: Some(pub_key),
        }),
    )
    .unwrap();

    // `--max-artifact-bytes` alone and `--bundle` alone both trigger bundle mode.
    let by_max = dir.path().join("by-max-bytes");
    backup(
        dir.path(),
        BackupArgs {
            to: by_max.clone(),
            journal: JournalArgs {
                realms: None,
                db: Some(db_path.clone()),
            },
            bundle: false,
            artifacts_root: None,
            repo: None,
            max_artifact_bytes: Some(DEFAULT_MAX_ARTIFACT_BYTES),
            sign_key: None,
        },
    )
    .unwrap();
    assert!(by_max.join(BUNDLE_MANIFEST_FILE).is_file());

    let by_flag = dir.path().join("by-bundle-flag");
    backup(
        dir.path(),
        BackupArgs {
            to: by_flag.clone(),
            journal: JournalArgs {
                realms: None,
                db: Some(db_path.clone()),
            },
            bundle: true,
            artifacts_root: None,
            repo: None,
            max_artifact_bytes: None,
            sign_key: None,
        },
    )
    .unwrap();
    assert!(by_flag.join(BUNDLE_MANIFEST_FILE).is_file());

    // `--repo-to` on a legacy journal-only backup triggers bundle mode and fails closed.
    let store = Store::open_read_only(&db_path).unwrap();
    let legacy = dir.path().join("legacy-repo-to");
    snapshot_legacy(
        &store,
        BackupOptions {
            to: &legacy,
            now: "2026-12-06T12:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
        },
    )
    .unwrap();
    let err = restore(RestoreArgs {
        from: legacy,
        to: dir.path().join("legacy-repo-out.db"),
        manifests_to: None,
        artifacts_to: None,
        repo_to: Some(dir.path().join("legacy-repo-git")),
        verify_key: None,
    })
    .unwrap_err();
    assert!(matches!(
        err.downcast_ref::<BundleError>(),
        Some(BundleError::MissingBundleManifest(_))
    ));
}

#[test]
fn signing_key_hardlinked_as_cited_artifact_is_refused_without_publishing() {
    let dir = TempDir::new().unwrap();
    let seed = [0x6b; 32];
    let seed_sha = sha256_bytes(&seed);
    let sign_key = dir.path().join("signing-seed.key");
    write_mode(&sign_key, &seed, 0o600);

    let art_root = dir.path().join("run-local");
    let sha_dir = art_root.join("artifacts").join("sha256");
    fs::create_dir_all(&sha_dir).unwrap();
    let linked_artifact = sha_dir.join(&seed_sha);
    fs::hard_link(&sign_key, &linked_artifact).unwrap();

    let err = assert_signing_key_in_payload_refused(
        dir.path(),
        "exfil.db",
        "run-exfil",
        &art_root,
        &seed_sha,
        &sign_key,
        "2026-12-08T00:00:00Z",
    );
    let rendered = err.to_string();
    assert!(!rendered.contains(&STANDARD.encode(seed)));
}

#[test]
fn legacy_verify_backup_reads_inventory_once_and_reports_exact_fields() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("legacy.db");
    plant_cited_run(&db_path, "run-legacy-vb", &[], &[]);
    let store = Store::open_read_only(&db_path).unwrap();
    let legacy_dir = dir.path().join("legacy-backup");
    snapshot_legacy(
        &store,
        BackupOptions {
            to: &legacy_dir,
            now: "2026-12-08T01:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
        },
    )
    .unwrap();

    let report = verify_backup_report_with(&legacy_dir, None, &mut || {
        fs::remove_file(legacy_dir.join(INVENTORY_FILE)).unwrap();
    })
    .unwrap();
    assert_eq!(report.format, JOURNAL_BACKUP_FORMAT);
    assert_eq!(report.from, legacy_dir.display().to_string());
    assert_eq!(report.runs, 1);
    assert_eq!(report.events, 4);
    assert_eq!(report.manifests_verified, 0);
    assert_eq!(report.artifacts_verified, 0);
    assert_eq!(report.git_refs_verified, 0);
    assert_eq!(report.authenticity_status, "integrity-only (unsigned)");
    assert_eq!(report.verification.kind, VerificationKind::IntegrityOnly);
    assert!(!report.verification.authenticated_provenance);
    assert_eq!(report.verification.key_id, None);

    // Bind `recheck_legacy_layout` inside legacy `verify-backup` for both a
    // racing `bundle.json` and a racing `manifests/` directory.
    let legacy_race_src = dir.path().join("legacy-race-src");
    snapshot_legacy(
        &store,
        BackupOptions {
            to: &legacy_race_src,
            now: "2026-12-08T01:00:00Z",
            projection: brokkr_view::VIEW_VERSION,
        },
    )
    .unwrap();
    let legacy_race_dir = dir.path().join("legacy-race-manifests");
    copy_dir_all(&legacy_race_src, &legacy_race_dir);
    let err_manifest_appeared = verify_backup_report_with(&legacy_race_src, None, &mut || {
        fs::write(legacy_race_src.join(BUNDLE_MANIFEST_FILE), b"{}").unwrap();
    })
    .err()
    .expect("racing bundle.json must fail legacy verify-backup");
    assert!(matches!(
        err_manifest_appeared,
        BundleError::BundleManifestAppeared { .. }
    ));
    let err_partial = verify_backup_report_with(&legacy_race_dir, None, &mut || {
        fs::create_dir(legacy_race_dir.join(MANIFESTS_DIR)).unwrap();
    })
    .err()
    .expect("racing manifests/ must fail legacy verify-backup");
    assert!(matches!(
        err_partial,
        BundleError::PartialBundleLayout { ref entry, .. } if entry == MANIFESTS_DIR
    ));

    let (signed_bundle, pub_key, _, _manifest, sig) = make_signed_bundle_fixture(dir.path());
    let signed_report = verify_backup_report(&signed_bundle, Some(&pub_key)).unwrap();
    assert_eq!(signed_report.format, RECOVERY_BUNDLE_FORMAT);
    assert_eq!(signed_report.from, signed_bundle.display().to_string());
    assert_eq!(signed_report.runs, 2);
    assert_eq!(signed_report.events, 14);
    assert_eq!(signed_report.manifests_verified, 2);
    assert_eq!(signed_report.artifacts_verified, 3);
    assert_eq!(signed_report.git_refs_verified, 1);
    assert_eq!(
        signed_report.authenticity_status,
        format!("verified (ed25519 key {})", sig.key_id)
    );
    assert_eq!(
        signed_report.verification.kind,
        VerificationKind::VerifiedEd25519
    );
    assert!(signed_report.verification.authenticated_provenance);
    assert_eq!(
        signed_report.verification.key_id.as_deref(),
        Some(sig.key_id.as_str())
    );
}

#[test]
fn sidecar_single_byte_whitespace_mutations_fail_closed_across_all_verbs() {
    let dir = TempDir::new().unwrap();
    let (clean_bundle, pub_key, _, _, _) = make_signed_bundle_fixture(dir.path());
    let raw_sig = fs::read_to_string(clean_bundle.join(BUNDLE_SIGNATURE_FILE)).unwrap();

    let space_to_tab = raw_sig.replacen(' ', "\t", 1);
    assert_ne!(space_to_tab, raw_sig);
    let newline_to_space = raw_sig.replacen('\n', " ", 1);
    assert_ne!(newline_to_space, raw_sig);

    for (label, mutated) in [
        ("space-to-tab", space_to_tab),
        ("newline-to-space", newline_to_space),
    ] {
        let b = dir.path().join(label);
        copy_dir_all(&clean_bundle, &b);
        fs::write(b.join(BUNDLE_SIGNATURE_FILE), mutated.as_bytes()).unwrap();

        let vb_err = verify_backup_report(&b, Some(&pub_key))
            .err()
            .expect("non-canonical sidecar must fail");
        assert!(
            matches!(
                vb_err,
                BundleError::Signature(SignatureError::InvalidSignatureFile { .. })
            ),
            "{label} verify-backup: {vb_err:?}"
        );
        let drill_err = run_restore_drill(&b, None, Some(&pub_key)).unwrap_err();
        assert!(
            matches!(
                drill_err,
                BundleError::Signature(SignatureError::InvalidSignatureFile { .. })
            ),
            "{label} restore-drill: {drill_err:?}"
        );
        let dest = dir.path().join(format!("{label}-restored.db"));
        let restore_err = restore_bundle(BundleRestoreOptions {
            from: &b,
            to: &dest,
            manifests_to: None,
            artifacts_to: None,
            repo_to: None,
            verify_key: Some(&pub_key),
        })
        .unwrap_err();
        assert!(
            matches!(
                restore_err,
                BundleError::Signature(SignatureError::InvalidSignatureFile { .. })
            ),
            "{label} restore: {restore_err:?}"
        );
        assert!(!dest.exists());
    }
}

#[test]
fn bundle_manifest_verification_reader_rejects_verified_ed25519_and_true_provenance() {
    let dir = TempDir::new().unwrap();
    let (clean_bundle, _, _, _, _) = make_signed_bundle_fixture(dir.path());
    let doc: serde_json::Value =
        serde_json::from_slice(&fs::read(clean_bundle.join(BUNDLE_MANIFEST_FILE)).unwrap())
            .unwrap();

    // Pin the exact wire-frozen INTEGRITY_ONLY_NOTE literal (decision 0141/0145).
    let expected_note = "Integrity verification only: SHA-256 digests, SQLite integrity_check, \
        journal hash chains, pinned manifests, retained artifacts, and bundled Git \
        objects are verified for internal consistency. This format does not provide \
        cryptographically authenticated provenance against an adversary who can \
        rewrite the bundle and its inventory together.";
    assert_eq!(
        doc["verification"]["note"],
        serde_json::json!(expected_note)
    );

    // Closed v1 `verification` contract rejects positional array and scalar forms.
    for (label, bad_shape) in [
        (
            "array-form",
            serde_json::json!(["integrity-only", true, false, expected_note]),
        ),
        ("scalar-form", serde_json::json!("integrity-only")),
    ] {
        let mut bad = doc.clone();
        bad["verification"] = bad_shape;
        let err = parse_bundle_manifest(&serde_json::to_vec_pretty(&bad).unwrap()).unwrap_err();
        assert!(
            matches!(err, BundleError::InvalidBundleManifest { .. }),
            "{label}: expected InvalidBundleManifest, got {err:?}"
        );
    }

    let mut forged_ed = doc.clone();
    forged_ed["verification"] = serde_json::json!({
        "kind": "verified-ed25519",
        "integrity_verified": true,
        "authenticated_provenance": true,
        "key_id": "a".repeat(64),
        "note": "forged"
    });
    let err_ed =
        parse_bundle_manifest(&serde_json::to_vec_pretty(&forged_ed).unwrap()).unwrap_err();
    assert!(matches!(err_ed, BundleError::InvalidBundleManifest { .. }));

    let mut extra_field = doc.clone();
    extra_field["verification"]["key_id"] = serde_json::json!("a".repeat(64));
    let err_extra =
        parse_bundle_manifest(&serde_json::to_vec_pretty(&extra_field).unwrap()).unwrap_err();
    assert!(matches!(
        err_extra,
        BundleError::InvalidBundleManifest { .. }
    ));

    for (label, field, value) in [
        (
            "true-provenance",
            "authenticated_provenance",
            serde_json::json!(true),
        ),
        (
            "wrong-type-provenance",
            "authenticated_provenance",
            serde_json::json!(0),
        ),
        (
            "false-integrity",
            "integrity_verified",
            serde_json::json!(false),
        ),
        (
            "wrong-type-integrity",
            "integrity_verified",
            serde_json::json!("yes"),
        ),
        (
            "altered-note",
            "note",
            serde_json::json!("altered integrity note"),
        ),
        ("wrong-type-note", "note", serde_json::json!(123)),
    ] {
        let mut bad = doc.clone();
        bad["verification"][field] = value;
        let err = parse_bundle_manifest(&serde_json::to_vec_pretty(&bad).unwrap()).unwrap_err();
        assert!(
            matches!(err, BundleError::InvalidBundleManifest { .. }),
            "{label}: expected InvalidBundleManifest, got {err:?}"
        );
    }
}

fn ed25519_canonical_torsion_cases() -> [(&'static str, [u8; 32], u8); 8] {
    let mut order_1 = [0u8; 32];
    order_1[0] = 0x01;
    let mut order_2 = [0xffu8; 32];
    order_2[0] = 0xec;
    order_2[31] = 0x7f;
    let order_4_pos = [0x00u8; 32];
    let mut order_4_neg = [0x00u8; 32];
    order_4_neg[31] = 0x80;
    let order_8_a_pos: [u8; 32] = [
        0xc7, 0x17, 0x6a, 0x70, 0x3d, 0x4d, 0xd8, 0x4f, 0xba, 0x3c, 0x0b, 0x76, 0x0d, 0x10, 0x67,
        0x0f, 0x2a, 0x20, 0x53, 0xfa, 0x2c, 0x39, 0xcc, 0xc6, 0x4e, 0xc7, 0xfd, 0x77, 0x92, 0xac,
        0x03, 0x7a,
    ];
    let mut order_8_a_neg = order_8_a_pos;
    order_8_a_neg[31] |= 0x80;
    let order_8_b_pos: [u8; 32] = [
        0x26, 0xe8, 0x95, 0x8f, 0xc2, 0xb2, 0x27, 0xb0, 0x45, 0xc3, 0xf4, 0x89, 0xf2, 0xef, 0x98,
        0xf0, 0xd5, 0xdf, 0xac, 0x05, 0xd3, 0xc6, 0x33, 0x39, 0xb1, 0x38, 0x02, 0x88, 0x6d, 0x53,
        0xfc, 0x05,
    ];
    let mut order_8_b_neg = order_8_b_pos;
    order_8_b_neg[31] |= 0x80;
    [
        ("order-1-identity", order_1, 1),
        ("order-2", order_2, 2),
        ("order-4-pos", order_4_pos, 4),
        ("order-4-neg", order_4_neg, 4),
        ("order-8-a-pos", order_8_a_pos, 8),
        ("order-8-a-neg", order_8_a_neg, 8),
        ("order-8-b-pos", order_8_b_pos, 8),
        ("order-8-b-neg", order_8_b_neg, 8),
    ]
}

fn assert_verify_key_rejected_all_formats(
    dir: &Path,
    genuine: &TestKeyMaterial,
    label: &str,
    bad_key: [u8; 32],
    expected_reason: PublicKeyRejection,
) {
    let mut spki = SPKI_ED25519_PREFIX.to_vec();
    spki.extend_from_slice(&bad_key);
    let pem = format!(
        "# genuine key\n{}\n# bad key ({label})\n{}\n",
        genuine.public_pem(),
        encode_pem("PUBLIC KEY", &spki)
    );
    for (encoding, file_name, bytes) in [
        ("raw 32-byte key", format!("{label}.raw"), bad_key.to_vec()),
        ("raw SPKI DER key", format!("{label}.der"), spki),
        (
            "rotation PEM keyring",
            format!("{label}-keyring.pem"),
            pem.into_bytes(),
        ),
    ] {
        let key_path = dir.join(file_name);
        fs::write(&key_path, bytes).unwrap();
        assert!(
            matches!(
                VerifyKeyring::load(&key_path).unwrap_err(),
                BundleError::Signature(SignatureError::RejectedVerifyKey { reason, .. })
                    if reason == expected_reason
            ),
            "{label}: {encoding} must be rejected with {expected_reason:?}"
        );
    }
}

#[test]
fn verify_keyring_rejects_small_order_non_canonical_and_off_curve_points() {
    let dir = TempDir::new().unwrap();
    let genuine = TestKeyMaterial::from_seed([0x91; 32]);
    let torsion = ed25519_canonical_torsion_cases();

    // Mathematically verify all 8 canonical torsion encodings sit on Ed25519
    // with exact order 1, 2, 4, or 8, and reject every one specifically as SmallOrderPoint.
    for (label, enc, expected_order) in torsion {
        assert_eq!(ed25519_small_point_order(&enc), Some(expected_order));
        assert_verify_key_rejected_all_formats(
            dir.path(),
            &genuine,
            label,
            enc,
            PublicKeyRejection::SmallOrderPoint,
        );
    }

    let mut order_1_noncanon = torsion[0].1;
    order_1_noncanon[31] = 0x80;
    let mut order_2_noncanon = torsion[1].1;
    order_2_noncanon[31] = 0xff;
    let mut y_eq_p_pos = [0xffu8; 32];
    y_eq_p_pos[0] = 0xed;
    y_eq_p_pos[31] = 0x7f;
    let mut y_eq_p_neg = y_eq_p_pos;
    y_eq_p_neg[31] = 0xff;
    let mut y_p1_pos = [0xffu8; 32];
    y_p1_pos[0] = 0xee;
    y_p1_pos[31] = 0x7f;
    let mut y_p1_neg = y_p1_pos;
    y_p1_neg[31] = 0xff;
    let mut off_curve_y2 = [0u8; 32];
    off_curve_y2[0] = 0x02;
    assert_eq!(ed25519_small_point_order(&off_curve_y2), None);
    assert_eq!(ed25519_small_point_order(&genuine.pub_raw), None);

    // Canonical y < p with y[31] == 0x7f && y[0] >= 0xed && y[1..31] != 0xff (off-curve).
    let mut near_p_canonical = [0u8; 32];
    near_p_canonical[0] = 0xed;
    near_p_canonical[31] = 0x7f;

    for (label, bad_key, expected_reason) in [
        (
            "order-1-noncanon-sign",
            order_1_noncanon,
            PublicKeyRejection::SmallOrderPoint,
        ),
        (
            "order-2-noncanon-sign",
            order_2_noncanon,
            PublicKeyRejection::SmallOrderPoint,
        ),
        (
            "noncanon-y-eq-p-pos",
            y_eq_p_pos,
            PublicKeyRejection::NonCanonicalEncoding,
        ),
        (
            "noncanon-y-eq-p-neg",
            y_eq_p_neg,
            PublicKeyRejection::NonCanonicalEncoding,
        ),
        (
            "noncanon-y-p1-pos",
            y_p1_pos,
            PublicKeyRejection::NonCanonicalEncoding,
        ),
        (
            "noncanon-y-p1-neg",
            y_p1_neg,
            PublicKeyRejection::NonCanonicalEncoding,
        ),
        (
            "noncanon-y-max",
            [0xffu8; 32],
            PublicKeyRejection::NonCanonicalEncoding,
        ),
        (
            "off-curve-y-eq-2",
            off_curve_y2,
            PublicKeyRejection::OffCurvePoint,
        ),
        (
            "canonical-near-p-off-curve",
            near_p_canonical,
            PublicKeyRejection::OffCurvePoint,
        ),
    ] {
        assert_verify_key_rejected_all_formats(
            dir.path(),
            &genuine,
            label,
            bad_key,
            expected_reason,
        );
    }
}

#[test]
fn raw_32_byte_verify_key_starting_with_pem_prefix_loads_as_raw_key() {
    let dir = TempDir::new().unwrap();
    // Valid canonical Ed25519 curve point whose 32 raw bytes begin with `-----BEGIN `.
    let key: [u8; 32] = *b"-----BEGIN \x04\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
    let key_id = sha256_bytes(&key);
    let raw_path = dir.path().join("pem-prefix-raw.pub");
    fs::write(&raw_path, key).unwrap();

    let keyring = VerifyKeyring::load(&raw_path).unwrap();
    let payload = br#"{"format":"brokkr.recovery-bundle.v1"}"#;
    let sig_dir = dir.path().join("bundle");
    fs::create_dir(&sig_dir).unwrap();

    // A sidecar referencing this exact `key_id` passes trust lookup and fails
    // only on the cryptographic signature (proving the exact 32 bytes were loaded).
    let dummy_sig = BundleSignature {
        schema: BUNDLE_SIGNATURE_SCHEMA.into(),
        algorithm: BUNDLE_SIGNATURE_ALGORITHM.into(),
        key_id: key_id.clone(),
        manifest_sha256: sha256_bytes(payload),
        signature_base64: STANDARD.encode([0u8; 64]),
    };
    fs::write(
        sig_dir.join(BUNDLE_SIGNATURE_FILE),
        dummy_sig.to_canonical_bytes().unwrap(),
    )
    .unwrap();
    assert!(matches!(
        keyring.verify_manifest_signature(&sig_dir, payload).unwrap_err(),
        BundleError::Signature(SignatureError::InvalidCryptographicSignature { key_id: ref k })
            if k == &key_id
    ));
}

#[test]
fn signing_key_separate_inode_copies_and_decoded_seed_are_refused() {
    let dir = TempDir::new().unwrap();
    let mat = TestKeyMaterial::from_seed([0x6c; 32]);
    let raw_seed_key = dir.path().join("raw-seed.key");
    let pem_key = dir.path().join("pkcs8.pem");
    let der_key = dir.path().join("pkcs8.der");
    write_mode(&raw_seed_key, &mat.seed, 0o600);
    let pem_text = mat.private_pem();
    write_mode(&pem_key, pem_text.as_bytes(), 0o600);
    write_mode(&der_key, &mat.pkcs8_v1_der, 0o600);

    let cases: [(&str, &Path, &[u8]); 5] = [
        ("raw-seed-copy", &raw_seed_key, &mat.seed),
        ("pem-file-copy", &pem_key, pem_text.as_bytes()),
        ("pem-decoded-seed-copy", &pem_key, &mat.seed),
        ("pem-decoded-der-copy", &pem_key, &mat.pkcs8_v1_der),
        ("der-decoded-seed-copy", &der_key, &mat.seed),
    ];

    for (label, sign_key_path, leaked_bytes) in cases {
        let case_dir = dir.path().join(label);
        let art_root = case_dir.join("run-local");
        let sha_dir = art_root.join("artifacts").join("sha256");
        fs::create_dir_all(&sha_dir).unwrap();
        let leaked_sha = sha256_bytes(leaked_bytes);
        // Separate inode ordinary file copy (not a hard link).
        fs::write(sha_dir.join(&leaked_sha), leaked_bytes).unwrap();

        let db_path = case_dir.join("exfil.db");
        plant_cited_run(&db_path, "run-exfil-copy", &[leaked_sha.as_str()], &[]);
        let store = Store::open_read_only(&db_path).unwrap();
        let dest = case_dir.join("bundle-out");

        let err = take_bundle_signed(
            &store,
            BundleOptions {
                to: &dest,
                now: "2026-12-08T02:00:00Z",
                projection: brokkr_view::VIEW_VERSION,
                artifacts_root: Some(&art_root),
                repo: None,
                max_artifact_bytes: DEFAULT_MAX_ARTIFACT_BYTES,
                sign_key: Some(sign_key_path),
            },
        )
        .unwrap_err();
        assert!(
            matches!(
                err,
                BundleError::Signature(SignatureError::SigningKeyInBundlePayload { .. })
            ),
            "{label}: expected SigningKeyInBundlePayload, got {err:?}"
        );
        assert!(!dest.join(BUNDLE_MANIFEST_FILE).exists());
        assert!(!dest.join(BUNDLE_SIGNATURE_FILE).exists());
    }
}

#[test]
fn probe_unverified_signature_propagates_non_not_found_errors() {
    let dir = TempDir::new().unwrap();
    let empty = dir.path().join("unsigned");
    fs::create_dir(&empty).unwrap();
    assert!(matches!(
        probe_unverified_signature(&empty).unwrap(),
        SignatureStatus::Unsigned
    ));

    let with_file = dir.path().join("with-file");
    fs::create_dir(&with_file).unwrap();
    fs::write(with_file.join(BUNDLE_SIGNATURE_FILE), b"12345").unwrap();
    assert!(matches!(
        probe_unverified_signature(&with_file).unwrap(),
        SignatureStatus::UnverifiedPresent { sidecar_bytes: 5 }
    ));

    let with_sym = dir.path().join("with-sym");
    fs::create_dir(&with_sym).unwrap();
    symlink(
        with_file.join(BUNDLE_SIGNATURE_FILE),
        with_sym.join(BUNDLE_SIGNATURE_FILE),
    )
    .unwrap();
    assert!(matches!(
        probe_unverified_signature(&with_sym).unwrap(),
        SignatureStatus::UnverifiedPresent { sidecar_bytes: 0 }
    ));

    // Non-directory `from` produces ENOTDIR (not NotFound), which must fail closed.
    let regular_file = dir.path().join("not-a-dir");
    fs::write(&regular_file, b"file").unwrap();
    let err_notdir = probe_unverified_signature(&regular_file).unwrap_err();
    assert!(
        matches!(err_notdir, BundleError::Io(ref io) if io.kind() != std::io::ErrorKind::NotFound)
    );

    // Overlong path component produces ENAMETOOLONG (not NotFound), which must fail closed.
    let overlong = dir.path().join("a".repeat(300));
    let err_nametoolong = probe_unverified_signature(&overlong).unwrap_err();
    assert!(
        matches!(err_nametoolong, BundleError::Io(ref io) if io.kind() != std::io::ErrorKind::NotFound)
    );
}

#[test]
fn read_artifact_bytes_wraps_candidate_in_zeroizing_and_refuses_tampered_key_copy() {
    let dir = TempDir::new().unwrap();
    let seed = [0x37u8; 32];
    let sign_key = dir.path().join("sign.seed");
    write_mode(&sign_key, &seed, 0o600);
    let copy = dir.path().join("copy.bin");
    fs::write(&copy, seed).unwrap();

    // Statically bind that `read_artifact_bytes` returns `Zeroizing<Vec<u8>>` so
    // candidate artifact bytes (including separate-inode key copies) are wiped on drop.
    let buf: Zeroizing<Vec<u8>> =
        read_artifact_bytes(&copy, DEFAULT_MAX_ARTIFACT_BYTES, None).unwrap();
    assert_eq!(buf.as_slice(), &seed);

    // Even when a cited artifact's filename digest disagrees with its contents,
    // finding signing-key bytes fails with SigningKeyInBundlePayload (not CorruptSourceArtifact).
    let art_root = dir.path().join("run-local");
    let sha_dir = art_root.join("artifacts").join("sha256");
    fs::create_dir_all(&sha_dir).unwrap();
    let decoy_sha = sha256_bytes(b"benign-payload");
    fs::write(sha_dir.join(&decoy_sha), seed).unwrap();
    let _ = assert_signing_key_in_payload_refused(
        dir.path(),
        "tampered-art.db",
        "run-tampered",
        &art_root,
        &decoy_sha,
        &sign_key,
        "2026-12-08T02:30:00Z",
    );
}

#[test]
fn known_answer_test_pins_domain_separation_prefix() {
    let dir = TempDir::new().unwrap();
    let seed = [0x42u8; 32];
    let payload = br#"{"format":"brokkr.recovery-bundle.v1","kat":true}"#;
    let seed_path = dir.path().join("kat.seed");
    write_mode(&seed_path, &seed, 0o600);
    let signer = SigningKey::load(&seed_path).unwrap();
    let emitted = signer.sign_manifest(payload);

    // Independent RFC 8032 computation over the exact literal prefix from decision 0145 R1.
    let kp = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
    let mut domain_msg = b"brokkr.recovery-bundle.v1\n".to_vec();
    domain_msg.extend_from_slice(payload);
    let expected_sig = kp.sign(&domain_msg);
    let expected_b64 = STANDARD.encode(expected_sig.as_ref());
    assert_eq!(emitted.signature_base64, expected_b64);

    // Undomain-separated signature over raw `payload` must differ and be rejected.
    let raw_sig = kp.sign(payload);
    let raw_b64 = STANDARD.encode(raw_sig.as_ref());
    assert_ne!(raw_b64, expected_b64);

    let pub_path = dir.path().join("kat.pub");
    fs::write(&pub_path, kp.public_key().as_ref()).unwrap();
    let keyring = VerifyKeyring::load(&pub_path).unwrap();
    let bundle_dir = dir.path().join("kat-bundle");
    fs::create_dir(&bundle_dir).unwrap();
    fs::write(
        bundle_dir.join(BUNDLE_SIGNATURE_FILE),
        emitted.to_canonical_bytes().unwrap(),
    )
    .unwrap();
    keyring
        .verify_manifest_signature(&bundle_dir, payload)
        .unwrap();

    let mut undomain = emitted;
    undomain.signature_base64 = raw_b64;
    fs::write(
        bundle_dir.join(BUNDLE_SIGNATURE_FILE),
        undomain.to_canonical_bytes().unwrap(),
    )
    .unwrap();
    assert!(matches!(
        keyring
            .verify_manifest_signature(&bundle_dir, payload)
            .unwrap_err(),
        BundleError::Signature(SignatureError::InvalidCryptographicSignature { .. })
    ));
}

const TEST_FE_ONE: [u64; 5] = [1, 0, 0, 0, 0];
const TEST_FE_ZERO: [u64; 5] = [0; 5];
const TEST_SQRT_M1: [u64; 5] = [
    0x61b274a0ea0b0,
    0x0d5a5fc8f189d,
    0x7ef5e9cbd0c60,
    0x78595a6804c9e,
    0x2b8324804fc1d,
];

fn test_gf_pow(base: [u64; 5], bits: usize, bit_set: fn(usize) -> bool) -> [u64; 5] {
    let mut acc = TEST_FE_ONE;
    for bit in (0..bits).rev() {
        acc = fe_mul(acc, acc);
        if bit_set(bit) {
            acc = fe_mul(acc, base);
        }
    }
    acc
}

fn test_gf_inv(a: [u64; 5]) -> [u64; 5] {
    test_gf_pow(a, 255, |b| b >= 5 || matches!(b, 3 | 1 | 0))
}

/// Test-only Ed25519 curve decoder and torsion-order checker over
/// `GF(2^255 - 19)` proving all 8 rejected canonical encodings are the exact
/// `E[8]` torsion subgroup (orders 1, 2, 4, and 8), while also pinning
/// `121666 * d == -121665 (mod p)` and `sqrt(-1)^2 == -1 (mod p)`.
fn ed25519_small_point_order(enc: &[u8; 32]) -> Option<u8> {
    assert_eq!(
        fe_canon(fe_mul(ED25519_D_LIMBS, [121_666, 0, 0, 0, 0])),
        fe_canon(fe_sub(TEST_FE_ZERO, [121_665, 0, 0, 0, 0]))
    );
    assert_eq!(
        fe_canon(fe_mul(TEST_SQRT_M1, TEST_SQRT_M1)),
        fe_canon(fe_sub(TEST_FE_ZERO, TEST_FE_ONE))
    );
    let sign = enc[31] >> 7;
    let mut y_bytes = *enc;
    y_bytes[31] &= 0x7f;
    let y = fe_from_y_bytes(&y_bytes);
    let y2 = fe_mul(y, y);
    let u = fe_sub(y2, TEST_FE_ONE);
    let v = fe_add(fe_mul(ED25519_D_LIMBS, y2), TEST_FE_ONE);
    let x2 = fe_mul(u, test_gf_inv(v));
    let mut x = test_gf_pow(x2, 252, |b| b >= 1);
    if fe_canon(fe_mul(x, x)) != fe_canon(x2) {
        x = fe_mul(x, TEST_SQRT_M1);
    }
    if fe_canon(fe_mul(x, x)) != fe_canon(x2) {
        return None;
    }
    x = fe_canon(x);
    if x == TEST_FE_ZERO && sign == 1 {
        return None;
    }
    if (x[0] & 1) as u8 != sign {
        x = fe_canon(fe_sub(TEST_FE_ZERO, x));
    }
    let lhs = fe_canon(fe_sub(y2, fe_mul(x, x)));
    let rhs = fe_canon(fe_add(
        TEST_FE_ONE,
        fe_mul(ED25519_D_LIMBS, fe_mul(fe_mul(x, x), y2)),
    ));
    assert_eq!(lhs, rhs);

    let p_pt = (x, fe_canon(y));
    let mut acc = (TEST_FE_ZERO, TEST_FE_ONE);
    for k in 1u8..=8 {
        let (x1, y1) = acc;
        let (x2, y2) = p_pt;
        let dxy = fe_mul(ED25519_D_LIMBS, fe_mul(fe_mul(x1, x2), fe_mul(y1, y2)));
        acc = (
            fe_canon(fe_mul(
                fe_add(fe_mul(x1, y2), fe_mul(y1, x2)),
                test_gf_inv(fe_add(TEST_FE_ONE, dxy)),
            )),
            fe_canon(fe_mul(
                fe_add(fe_mul(y1, y2), fe_mul(x1, x2)),
                test_gf_inv(fe_sub(TEST_FE_ONE, dxy)),
            )),
        );
        if acc == (TEST_FE_ZERO, TEST_FE_ONE) {
            return Some(k);
        }
    }
    None
}
