use std::fs;
use std::os::unix::fs::PermissionsExt;

use brokkr_core::{fold, EventType};
use brokkr_store::{verified_events, Store};
use ring::signature::{Ed25519KeyPair, KeyPair, UnparsedPublicKey, ED25519};
use serde_json::json;

use super::*;

pub(crate) fn signing(dir: &Path) -> (SigningArgs, PathBuf) {
    let private = dir.join("seed");
    let public = dir.join("public");
    let seed = [42; 32];
    fs::write(&private, seed).unwrap();
    fs::set_permissions(&private, fs::Permissions::from_mode(0o600)).unwrap();
    let key = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
    fs::write(&public, key.public_key().as_ref()).unwrap();
    (
        SigningArgs {
            sign_key: Some(private),
            receipt_dir: Some(dir.into()),
        },
        public,
    )
}

pub(crate) fn rewrite(events: &mut [EventEnvelope]) {
    let mut previous = events[0].previous_hash.clone();
    events[0].payload["feature"] = json!("rewritten");
    for event in events {
        event.previous_hash = previous;
        event.event_hash = event.compute_hash();
        previous = event.event_hash.clone();
    }
}

struct Snapshot {
    dir: tempfile::TempDir,
    file: PathBuf,
    public: PathBuf,
    signer: Signer,
    events: Vec<EventEnvelope>,
    state: RunState,
}

impl Snapshot {
    fn new(terminal: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (args, public) = signing(dir.path());
        let signer = Signer::load(args).unwrap().unwrap();
        let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
        store
            .create_run("run", "feature", "bundle", &json!({"bundle_name":"bundle"}))
            .unwrap();
        store
            .append_next(
                "run",
                EventType::RunStarted,
                json!({"feature":"feature"}),
                None,
                None,
            )
            .unwrap();
        if terminal {
            store
                .append_next("run", EventType::RunStopped, json!({}), None, None)
                .unwrap();
        }
        let events = store.load("run").unwrap();
        let state = fold(&events).unwrap();
        let file = signer.publish(&state, &events).unwrap();
        Self {
            dir,
            file,
            public,
            signer,
            events,
            state,
        }
    }

    fn verify(&self, pin: Option<&str>) -> Result<String, ReceiptError> {
        let ndjson = fs::read_to_string(&self.file).unwrap();
        let (events, state) = verified_events(&ndjson).unwrap();
        authenticate(&self.file, &ndjson, &events, &state, &self.public, pin)
    }

    fn write_proof(&self, proof: &Proof) {
        fs::write(sidecar(&self.file), serde_json::to_vec(proof).unwrap()).unwrap();
    }
}

#[test]
fn rejects_rehashed_payload_and_truncated_chain() {
    let mut snapshot = Snapshot::new(true);
    let original = fs::read_to_string(&snapshot.file).unwrap();
    rewrite(&mut snapshot.events);
    let rewritten = brokkr_store::ports::export_canonical_ndjson(&snapshot.events).unwrap();
    fs::write(&snapshot.file, rewritten).unwrap();
    assert!(matches!(
        snapshot.verify(None),
        Err(ReceiptError::InvalidCheckpoint(1))
    ));
    let truncated = original.lines().next().unwrap();
    fs::write(&snapshot.file, truncated).unwrap();
    assert!(matches!(
        snapshot.verify(None),
        Err(ReceiptError::CheckpointCount)
    ));
}

#[test]
fn rejects_substitution_and_missing_receipt_even_with_valid_checkpoints() {
    let snapshot = Snapshot::new(true);
    let mut proof = Proof::read(&snapshot.file, 2).unwrap();
    let receipt = proof.receipt.take().unwrap();
    snapshot.write_proof(&proof);
    assert!(matches!(
        snapshot.verify(None),
        Err(ReceiptError::MissingReceipt)
    ));
    proof.receipt = Some(proof.checkpoints[1].clone());
    snapshot.write_proof(&proof);
    assert!(matches!(
        snapshot.verify(None),
        Err(ReceiptError::InvalidReceipt)
    ));
    proof.receipt = Some(receipt);
    proof.checkpoints.swap(0, 1);
    snapshot.write_proof(&proof);
    assert!(matches!(
        snapshot.verify(None),
        Err(ReceiptError::InvalidCheckpoint(1))
    ));
}

#[test]
fn requires_trust_and_canonical_sidecar() {
    let snapshot = Snapshot::new(true);
    assert!(matches!(
        snapshot.verify(Some("wrong")),
        Err(ReceiptError::WrongKeyId)
    ));
    let wrong = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
    fs::write(&snapshot.public, wrong.public_key().as_ref()).unwrap();
    assert!(matches!(
        snapshot.verify(None),
        Err(ReceiptError::InvalidCheckpoint(1))
    ));
    let path = sidecar(&snapshot.file);
    let mut bytes = fs::read(&path).unwrap();
    let mut proof = Proof::read(&snapshot.file, 2).unwrap();
    let schema = std::mem::take(&mut proof.schema);
    snapshot.write_proof(&proof);
    assert!(matches!(
        snapshot.verify(None),
        Err(ReceiptError::InvalidSidecar)
    ));
    proof.schema = schema;
    proof.algorithm.clear();
    snapshot.write_proof(&proof);
    assert!(matches!(
        snapshot.verify(None),
        Err(ReceiptError::InvalidSidecar)
    ));
    bytes.push(b'\n');
    fs::write(&path, bytes).unwrap();
    assert!(matches!(
        snapshot.verify(None),
        Err(ReceiptError::InvalidSidecar)
    ));
    fs::remove_file(path).unwrap();
    assert!(matches!(
        snapshot.verify(None),
        Err(ReceiptError::File(BundleError::MissingBundleEntry(_)))
    ));
}

#[test]
fn signs_only_the_returned_head_and_reserves_receipts_for_terminal_runs() {
    let mut snapshot = Snapshot::new(false);
    assert!(matches!(
        snapshot.signer.resume(&[]),
        Err(ReceiptError::MissingPrior)
    ));
    assert!(matches!(
        Signer::load(SigningArgs {
            sign_key: None,
            receipt_dir: Some(snapshot.dir.path().into()),
        }),
        Err(ReceiptError::IncompleteConfiguration)
    ));
    assert!(matches!(
        snapshot.verify(None),
        Err(ReceiptError::MissingReceipt)
    ));
    assert!(matches!(
        snapshot.signer.publish(&snapshot.state, &[]),
        Err(ReceiptError::HeadChanged)
    ));
    assert!(
        matches!(snapshot.signer.publish(&snapshot.state, &snapshot.events),
        Err(ReceiptError::Io(err)) if err.kind() == std::io::ErrorKind::AlreadyExists)
    );
    let mut mismatch = snapshot.events.clone();
    mismatch[0].run_id = "other".into();
    assert!(matches!(
        snapshot.signer.publish(&snapshot.state, &mismatch),
        Err(ReceiptError::HeadChanged)
    ));
    mismatch[0].run_id = snapshot.state.run_id.clone();
    mismatch[0].seq += 1;
    assert!(matches!(
        snapshot.signer.publish(&snapshot.state, &mismatch),
        Err(ReceiptError::HeadChanged)
    ));
    mismatch[0].seq = snapshot.state.seq;
    rewrite(&mut mismatch);
    assert!(matches!(
        snapshot.signer.publish(&snapshot.state, &mismatch),
        Err(ReceiptError::HeadChanged)
    ));
    assert_eq!(Proof::read(&snapshot.file, 1).unwrap().receipt, None);
    let stopped = Snapshot::new(true);
    assert!(matches!(
        stopped.signer.publish(&stopped.state, &stopped.events[..1]),
        Err(ReceiptError::HeadChanged)
    ));
}

#[test]
fn resume_requires_a_signed_parked_prefix_and_rechecks_it_at_publication() {
    let mut snapshot = Snapshot::new(false);
    let mut store = Store::open(&snapshot.dir.path().join("forge.db")).unwrap();
    let park = brokkr_core::park::Park::ruled("waiting");
    store
        .append_next(
            "run",
            EventType::RunParked,
            park.payload(json!({})),
            None,
            None,
        )
        .unwrap();
    let mut events = store.load("run").unwrap();
    let state = fold(&events).unwrap();
    assert_eq!(
        state.run.status(),
        brokkr_core::fold::Status::AwaitingOperator
    );
    let file = snapshot.signer.publish(&state, &events).unwrap();
    fs::write(
        snapshot.dir.path().join(format!("{}notes", stem("run"))),
        b"",
    )
    .unwrap();
    assert!(matches!(
        snapshot.signer.resume(&events[..1]),
        Err(ReceiptError::PrefixChanged)
    ));
    snapshot.signer.resume(&events).unwrap();
    let original = fs::read(&file).unwrap();
    fs::write(&file, vec![b' '; original.len()]).unwrap();
    assert!(matches!(
        snapshot.signer.resume(&events),
        Err(ReceiptError::PrefixChanged)
    ));
    fs::remove_file(&file).unwrap();
    assert!(matches!(
        snapshot.signer.resume(&events),
        Err(ReceiptError::File(BundleError::MissingBundleEntry(_)))
    ));
    fs::write(&file, original).unwrap();
    let mut proof = Proof::read(&file, events.len()).unwrap();
    proof.receipt = Some(proof.checkpoints[0].clone());
    fs::write(sidecar(&file), serde_json::to_vec(&proof).unwrap()).unwrap();
    assert!(matches!(
        snapshot.signer.resume(&events),
        Err(ReceiptError::InvalidReceipt)
    ));
    proof.receipt = None;
    fs::write(sidecar(&file), serde_json::to_vec(&proof).unwrap()).unwrap();
    snapshot.signer.resume(&events).unwrap();
    rewrite(&mut events);
    assert!(matches!(
        snapshot.signer.publish(&fold(&events).unwrap(), &events),
        Err(ReceiptError::PrefixChanged)
    ));
    fs::write(
        &file,
        brokkr_store::ports::export_canonical_ndjson(&events).unwrap(),
    )
    .unwrap();
    fs::remove_file(sidecar(&snapshot.file)).unwrap();
    fs::remove_file(&snapshot.file).unwrap();
    assert!(matches!(
        snapshot.signer.resume(&events),
        Err(ReceiptError::InvalidCheckpoint(1))
    ));
    fs::remove_file(sidecar(&file)).unwrap();
    assert!(matches!(
        snapshot.signer.resume(&events),
        Err(ReceiptError::File(BundleError::MissingBundleEntry(_)))
    ));
    fs::remove_file(file).unwrap();
    assert!(matches!(
        snapshot.signer.resume(&events),
        Err(ReceiptError::MissingPrior)
    ));
    fs::write(
        snapshot.dir.path().join(format!("{}0.ndjson", stem("run"))),
        b"",
    )
    .unwrap();
    assert!(matches!(
        snapshot.signer.resume(&events),
        Err(ReceiptError::InvalidSidecar)
    ));
}

#[test]
fn unchanged_terminal_head_completes_only_a_missing_receipt() {
    let mut snapshot = Snapshot::new(true);
    let mut proof = Proof::read(&snapshot.file, 2).unwrap();
    let receipt = proof.receipt.take().unwrap();
    snapshot.write_proof(&proof);
    snapshot.signer.resume(&snapshot.events).unwrap();
    let publish = || snapshot.signer.publish(&snapshot.state, &snapshot.events);
    assert_eq!(publish().unwrap(), snapshot.file);
    assert_eq!(snapshot.verify(None).unwrap(), snapshot.signer.key.key_id());
    let repaired = Proof::read(&snapshot.file, 2).unwrap();
    assert_eq!(repaired.checkpoints, proof.checkpoints);
    assert_eq!(repaired.receipt, Some(receipt));
    let inode = fs::metadata(sidecar(&snapshot.file)).unwrap().ino();
    assert_eq!(publish().unwrap(), snapshot.file);
    assert_eq!(fs::metadata(sidecar(&snapshot.file)).unwrap().ino(), inode);
    proof.receipt = Some(proof.checkpoints[0].clone());
    snapshot.write_proof(&proof);
    assert!(matches!(publish(), Err(ReceiptError::InvalidReceipt)));
}

#[test]
fn failed_sidecar_publication_rolls_back_the_journal_and_allows_retry() {
    let snapshot = Snapshot::new(true);
    let sig = sidecar(&snapshot.file);
    fs::remove_file(&snapshot.file).unwrap();
    let publish = || snapshot.signer.publish(&snapshot.state, &snapshot.events);
    assert!(
        matches!(publish(), Err(ReceiptError::Io(err)) if err.kind() == io::ErrorKind::AlreadyExists)
    );
    assert!(!snapshot.file.exists());
    fs::remove_file(sig).unwrap();
    assert_eq!(publish().unwrap(), snapshot.file);
    assert_eq!(snapshot.verify(None).unwrap(), snapshot.signer.key.key_id());
}

#[test]
fn publication_stays_in_the_pinned_directory_after_a_path_swap() {
    let snapshot = Snapshot::new(true);
    let original = snapshot.dir.path().join("receipts");
    fs::create_dir(&original).unwrap();
    let mut args = signing(snapshot.dir.path()).0;
    args.receipt_dir = Some(original.clone());
    let mut signer = Signer::load(args).unwrap().unwrap();
    let pinned = snapshot.dir.path().join("moved");
    fs::rename(&original, &pinned).unwrap();
    fs::create_dir(&original).unwrap();
    assert!(matches!(
        signer.publish(&snapshot.state, &snapshot.events),
        Err(ReceiptError::DirectoryChanged)
    ));
    assert_eq!(fs::read_dir(&original).unwrap().count(), 0);
    let file = pinned.join(snapshot.file.file_name().unwrap());
    assert_eq!(fs::read(&file).unwrap(), fs::read(&snapshot.file).unwrap());
    signer.resume(&snapshot.events).unwrap();
    let mut args = signing(snapshot.dir.path()).0;
    args.receipt_dir = Some(pinned);
    fs::write(args.sign_key.as_ref().unwrap(), [7; 32]).unwrap();
    let mut wrong = Signer::load(args).unwrap().unwrap();
    let error = wrong.resume(&snapshot.events).unwrap_err();
    assert!(matches!(error, ReceiptError::WrongSigningKey));
    assert_eq!(
        error.to_string(),
        "retained checkpoint signature does not match the signing key"
    );
}

#[test]
fn receipt_binds_exact_bytes_even_when_the_fold_is_identical() {
    let snapshot = Snapshot::new(true);
    let mut ndjson = fs::read_to_string(&snapshot.file).unwrap();
    let proof = Proof::read(&snapshot.file, 2).unwrap();
    let key = UnparsedPublicKey::new(&ED25519, fs::read(&snapshot.public).unwrap());
    let head = snapshot.events.last().unwrap();
    let checkpoint = format!(
        "brokkr.journal-checkpoint.v1\n[\"{}\",\"run\",2,\"{}\"]",
        proof.key_id, head.event_hash
    );
    let receipt = format!(
        "brokkr.run-receipt.v1\n[\"{}\",\"run\",2,\"{}\",\"stopped\",\"{}\"]",
        proof.key_id,
        head.event_hash,
        sha256_bytes(ndjson.as_bytes())
    );
    key.verify(
        checkpoint.as_bytes(),
        &STANDARD.decode(&proof.checkpoints[1]).unwrap(),
    )
    .unwrap();
    key.verify(
        receipt.as_bytes(),
        &STANDARD.decode(proof.receipt.unwrap()).unwrap(),
    )
    .unwrap();
    ndjson.push('\n');
    fs::write(&snapshot.file, ndjson).unwrap();
    assert!(matches!(
        snapshot.verify(None),
        Err(ReceiptError::InvalidReceipt)
    ));
}
