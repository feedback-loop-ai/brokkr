//! Decision 0186. Sign the exact snapshot the drive returned, outside the
//! journal. A receipt authenticates a terminal head and the exported bytes.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use brokkr_core::canonical::sha256_bytes;
use brokkr_core::fold::{concluded, fold, RunState};
use brokkr_core::EventEnvelope;
use rustix::fs::{openat, renameat, unlinkat, AtFlags, Dir, Mode, OFlags};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::backup::bundle::{
    open_dir_no_follow, open_regular_file_at_with_stat, publish_noclobber_dir_at,
    read_bounded_handle, read_bounded_regular, sync_dir_file, unlink_if_same_at, BundleError,
};
use super::backup::signature::{SigningKey, VerifyKeyring, BUNDLE_SIGNATURE_ALGORITHM};
use crate::cli_args::SigningArgs;

const SCHEMA: &str = "brokkr.journal-signature.v1";
const CHECKPOINT: &[u8] = b"brokkr.journal-checkpoint.v1\n";
const RECEIPT: &[u8] = b"brokkr.run-receipt.v1\n";

#[derive(Debug, Error)]
pub(crate) enum ReceiptError {
    #[error("--sign-key and --receipt-dir must be supplied together")]
    IncompleteConfiguration,
    #[error("journal head changed after the drive returned")]
    HeadChanged,
    #[error("signed resume requires a prior journal proof in --receipt-dir")]
    MissingPrior,
    #[error("stored journal does not match the previously signed prefix")]
    PrefixChanged,
    #[error("invalid journal signature sidecar")]
    InvalidSidecar,
    #[error("retained checkpoint signature does not match the signing key")]
    WrongSigningKey,
    #[error("receipt directory moved or was replaced during publication")]
    DirectoryChanged,
    #[error("journal signature key ID does not match --key-id")]
    WrongKeyId,
    #[error("journal checkpoint count does not match the event count")]
    CheckpointCount,
    #[error("invalid journal checkpoint signature at event {0}")]
    InvalidCheckpoint(u64),
    #[error("a signed final run receipt is required")]
    MissingReceipt,
    #[error("invalid final run receipt signature")]
    InvalidReceipt,
    #[error(transparent)]
    File(#[from] BundleError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Export(#[from] brokkr_store::StoreError),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Proof {
    schema: String,
    algorithm: String,
    key_id: String,
    checkpoints: Vec<String>,
    receipt: Option<String>,
}

fn checkpoint_message(key_id: &str, event: &EventEnvelope) -> Vec<u8> {
    let mut message = CHECKPOINT.to_vec();
    serde_json::to_writer(
        &mut message,
        &(key_id, &event.run_id, event.seq, &event.event_hash),
    )
    .expect("serializing tuple to Vec cannot fail");
    message
}

fn receipt_message(key_id: &str, state: &RunState, ndjson: &str) -> Option<Vec<u8>> {
    let status = concluded(state)?;
    let mut message = RECEIPT.to_vec();
    serde_json::to_writer(
        &mut message,
        &(
            key_id,
            &state.run_id,
            state.seq,
            &state.last_hash,
            status.as_str(),
            sha256_bytes(ndjson.as_bytes()),
        ),
    )
    .expect("serializing tuple to Vec cannot fail");
    Some(message)
}

fn sidecar(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".sig");
    name.into()
}

fn stem(run_id: &str) -> String {
    format!("{}-", sha256_bytes(run_id.as_bytes()))
}

/// Keep the directory inode pinned while the view holds the final frame.
pub(crate) struct Published {
    dir: File,
    directory: PathBuf,
    path: PathBuf,
}

impl Published {
    pub(crate) fn reportable_path(&self) -> Option<&Path> {
        check_directory(&self.dir, &self.directory).ok()?;
        Some(&self.path)
    }
}

fn check_directory(dir: &File, directory: &Path) -> Result<(), ReceiptError> {
    let pinned = dir.metadata()?;
    let current = open_dir_no_follow(directory)?.metadata()?;
    if (pinned.dev(), pinned.ino()) != (current.dev(), current.ino()) {
        return Err(ReceiptError::DirectoryChanged);
    }
    Ok(())
}

pub(crate) struct Signer {
    key: SigningKey,
    directory: PathBuf,
    dir: File,
    resumed_head: Option<(usize, String)>,
}

impl Signer {
    pub(crate) fn load(args: SigningArgs) -> Result<Option<Self>, ReceiptError> {
        match (args.sign_key, args.receipt_dir) {
            (None, None) => Ok(None),
            (Some(path), Some(directory)) => {
                let key = SigningKey::load(&path)?;
                let dir = open_dir_no_follow(&directory)?;
                Ok(Some(Self {
                    key,
                    directory,
                    dir,
                    resumed_head: None,
                }))
            }
            (None, Some(_)) | (Some(_), None) => Err(ReceiptError::IncompleteConfiguration),
        }
    }

    /// Check every retained snapshot, including one beyond a truncated store.
    /// Either half of a pair makes the other mandatory.
    pub(crate) fn resume(&mut self, events: &[EventEnvelope]) -> Result<(), ReceiptError> {
        self.resumed_head = None;
        let head = events.last().ok_or(ReceiptError::MissingPrior)?;
        let stem = stem(&head.run_id);
        let counts = self.snapshots(&stem)?;
        if counts.last() != Some(&events.len()) {
            return Err(ReceiptError::PrefixChanged);
        }
        let keys = self.key.verifier();
        for count in counts {
            let result =
                self.verify_prefix(&format!("{stem}{count}.ndjson"), &events[..count], &keys);
            // A terminal head with all checkpoints intact can finish its receipt.
            if count == events.len() && matches!(result, Err(ReceiptError::MissingReceipt)) {
                continue;
            }
            result?;
        }
        self.resumed_head = Some((events.len(), head.event_hash.clone()));
        Ok(())
    }

    fn snapshots(&self, stem: &str) -> Result<BTreeSet<usize>, ReceiptError> {
        let mut counts = BTreeSet::new();
        for entry in Dir::read_from(&self.dir).map_err(io::Error::from)? {
            let entry = entry.map_err(io::Error::from)?;
            let Some(name) = entry.file_name().to_bytes().strip_prefix(stem.as_bytes()) else {
                continue;
            };
            let name = name.strip_suffix(b".sig").unwrap_or(name);
            if let Some(seq) = name.strip_suffix(b".ndjson") {
                let count = std::str::from_utf8(seq)
                    .ok()
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|count| *count > 0 && count.to_string().as_bytes() == seq)
                    .ok_or(ReceiptError::InvalidSidecar)?;
                counts.insert(count);
            }
        }
        if counts.is_empty() {
            return Err(ReceiptError::MissingPrior);
        }
        Ok(counts)
    }

    fn verify_prefix(
        &self,
        name: &str,
        prefix: &[EventEnvelope],
        keys: &VerifyKeyring,
    ) -> Result<(), ReceiptError> {
        let ndjson = brokkr_store::ports::export_canonical_ndjson(prefix)?;
        match self.read(name, ndjson.len() as u64) {
            Ok(bytes) if bytes == ndjson.as_bytes() => {}
            Ok(_) | Err(ReceiptError::File(BundleError::FileTooLarge { .. })) => {
                return Err(ReceiptError::PrefixChanged);
            }
            Err(error) => return Err(error),
        }
        let bytes = self.read(&format!("{name}.sig"), proof_bound(prefix.len()))?;
        let proof = Proof::parse(&bytes, prefix.len())?;
        if proof.key_id != self.key.key_id() {
            return Err(ReceiptError::WrongSigningKey);
        }
        proof.verify_checkpoints(prefix, keys, None)?;
        let state = fold(prefix).map_err(|_| ReceiptError::PrefixChanged)?;
        proof.verify_receipt(&state, &ndjson, keys)
    }

    fn read(&self, name: &str, bound: u64) -> Result<Vec<u8>, ReceiptError> {
        let path = self.directory.join(name);
        let (file, _) = open_regular_file_at_with_stat(self.dir.as_fd(), OsStr::new(name), &path)?;
        Ok(read_bounded_handle(&path, file, bound)?)
    }

    fn proof(&self, state: &RunState, events: &[EventEnvelope], ndjson: &str) -> Proof {
        let key_id = self.key.key_id();
        let checkpoints = events
            .iter()
            .map(|event| self.key.sign_detached(&checkpoint_message(key_id, event)))
            .collect();
        let receipt =
            receipt_message(key_id, state, ndjson).map(|message| self.key.sign_detached(&message));
        Proof {
            schema: SCHEMA.into(),
            algorithm: BUNDLE_SIGNATURE_ALGORITHM.into(),
            key_id: key_id.into(),
            checkpoints,
            receipt,
        }
    }

    pub(crate) fn publish_for_report(
        self,
        state: &RunState,
        events: &[EventEnvelope],
    ) -> Result<Published, ReceiptError> {
        let path = self.publish(state, events)?;
        Ok(Published {
            dir: self.dir,
            directory: self.directory,
            path,
        })
    }

    pub(crate) fn publish(
        &self,
        state: &RunState,
        events: &[EventEnvelope],
    ) -> Result<PathBuf, ReceiptError> {
        let events = events
            .get(..state.seq as usize)
            .ok_or(ReceiptError::HeadChanged)?;
        if !events.last().is_some_and(|head| {
            head.run_id == state.run_id
                && head.seq == state.seq
                && head.event_hash == state.last_hash
        }) {
            return Err(ReceiptError::HeadChanged);
        }
        if self.resumed_head.as_ref().is_some_and(|(count, hash)| {
            events.get(count - 1).map(|event| &event.event_hash) != Some(hash)
        }) {
            return Err(ReceiptError::PrefixChanged);
        }
        let name = format!("{}{}.ndjson", stem(&state.run_id), state.seq);
        if self
            .resumed_head
            .as_ref()
            .is_some_and(|(count, _)| *count == events.len())
        {
            self.reuse(&name, state, events)?;
        } else {
            self.publish_pair(&name, state, events)?;
        }
        check_directory(&self.dir, &self.directory)?;
        Ok(self.directory.join(name))
    }

    fn reuse(
        &self,
        name: &str,
        state: &RunState,
        events: &[EventEnvelope],
    ) -> Result<(), ReceiptError> {
        match self.verify_prefix(name, events, &self.key.verifier()) {
            Err(ReceiptError::MissingReceipt) => {
                let ndjson = brokkr_store::ports::export_canonical_ndjson(events)?;
                let proof = self.proof(state, events, &ndjson);
                let staged = Staged::write(&self.dir, &proof.to_bytes())?;
                renameat(
                    &self.dir,
                    staged.name.as_str(),
                    &self.dir,
                    format!("{name}.sig"),
                )
                .map_err(io::Error::from)?;
                sync_dir_file(&self.dir)?;
                Ok(())
            }
            result => result,
        }
    }

    fn publish_pair(
        &self,
        name: &str,
        state: &RunState,
        events: &[EventEnvelope],
    ) -> Result<(), ReceiptError> {
        let ndjson = brokkr_store::ports::export_canonical_ndjson(events)?;
        let proof = self.proof(state, events, &ndjson);
        let signature = proof.to_bytes();
        let journal = Staged::write(&self.dir, ndjson.as_bytes())?;
        let sidecar = Staged::write(&self.dir, &signature)?;
        journal.publish(name)?;
        if let Err(error) =
            sync_dir_file(&self.dir).and_then(|()| sidecar.publish(&format!("{name}.sig")))
        {
            let meta = journal.file.metadata()?;
            unlink_if_same_at(self.dir.as_fd(), OsStr::new(name), (meta.dev(), meta.ino()))?;
            sync_dir_file(&self.dir)?;
            return Err(error.into());
        }
        sync_dir_file(&self.dir)?;
        Ok(())
    }
}

/// Keep each staged inode open until the pair has committed or rolled back.
struct Staged<'a> {
    dir: &'a File,
    name: String,
    file: File,
}

impl<'a> Staged<'a> {
    fn write(dir: &'a File, bytes: &[u8]) -> io::Result<Self> {
        let random = ring::rand::generate::<[u8; 16]>(&ring::rand::SystemRandom::new())
            .expect("system RNG cannot fail");
        let name = format!(
            ".receipt-{}",
            STANDARD.encode(random.expose()).replace('/', "_")
        );
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW;
        let fd = openat(dir, name.as_str(), flags, Mode::RUSR | Mode::WUSR)?;
        let mut staged = Self {
            dir,
            name,
            file: File::from(fd),
        };
        staged.file.write_all(bytes)?;
        staged.file.sync_all()?;
        Ok(staged)
    }

    fn publish(&self, name: &str) -> io::Result<()> {
        let dir = self.dir.as_fd();
        publish_noclobber_dir_at(dir, OsStr::new(&self.name), dir, OsStr::new(name))
    }
}

impl Drop for Staged<'_> {
    fn drop(&mut self) {
        let _ = unlinkat(self.dir, self.name.as_str(), AtFlags::empty());
    }
}

fn proof_bound(count: usize) -> u64 {
    // Each 64-byte signature takes 88 base64 characters plus JSON punctuation.
    1024 + 91 * count as u64
}

impl Proof {
    fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("serializing Proof to Vec cannot fail")
    }

    fn parse(bytes: &[u8], count: usize) -> Result<Self, ReceiptError> {
        let proof: Self =
            serde_json::from_slice(bytes).map_err(|_| ReceiptError::InvalidSidecar)?;
        if proof.schema != SCHEMA
            || proof.algorithm != BUNDLE_SIGNATURE_ALGORITHM
            || bytes != proof.to_bytes()
        {
            return Err(ReceiptError::InvalidSidecar);
        }
        if proof.checkpoints.len() != count {
            return Err(ReceiptError::CheckpointCount);
        }
        Ok(proof)
    }

    fn read(file: &Path, count: usize) -> Result<Self, ReceiptError> {
        let bytes = read_bounded_regular(&sidecar(file), proof_bound(count))?;
        Self::parse(&bytes, count)
    }

    fn verify_checkpoints(
        &self,
        events: &[EventEnvelope],
        keys: &VerifyKeyring,
        key_id: Option<&str>,
    ) -> Result<(), ReceiptError> {
        if key_id.is_some_and(|id| id != self.key_id) {
            return Err(ReceiptError::WrongKeyId);
        }
        for (event, signature) in events.iter().zip(&self.checkpoints) {
            if !self.valid(keys, &checkpoint_message(&self.key_id, event), signature) {
                return Err(ReceiptError::InvalidCheckpoint(event.seq));
            }
        }
        Ok(())
    }

    fn verify_receipt(
        &self,
        state: &RunState,
        ndjson: &str,
        keys: &VerifyKeyring,
    ) -> Result<(), ReceiptError> {
        match (
            receipt_message(&self.key_id, state, ndjson),
            self.receipt.as_deref(),
        ) {
            (None, None) => Ok(()),
            (Some(_), None) => Err(ReceiptError::MissingReceipt),
            (None, Some(_)) => Err(ReceiptError::InvalidReceipt),
            (Some(message), Some(signature)) => {
                if self.valid(keys, &message, signature) {
                    Ok(())
                } else {
                    Err(ReceiptError::InvalidReceipt)
                }
            }
        }
    }

    fn valid(&self, keys: &VerifyKeyring, message: &[u8], encoded: &str) -> bool {
        STANDARD.decode(encoded).is_ok_and(|signature| {
            keys.verify_detached(&self.key_id, message, &signature)
                .is_ok()
        })
    }
}

pub(super) fn authenticate(
    file: &Path,
    ndjson: &str,
    events: &[EventEnvelope],
    state: &RunState,
    verify_key: &Path,
    key_id: Option<&str>,
) -> Result<String, ReceiptError> {
    let keys = VerifyKeyring::load(verify_key)?;
    let proof = Proof::read(file, events.len())?;
    proof.verify_checkpoints(events, &keys, key_id)?;
    proof.verify_receipt(state, ndjson, &keys)?;
    if proof.receipt.is_none() {
        return Err(ReceiptError::MissingReceipt);
    }
    Ok(proof.key_id)
}

#[cfg(test)]
pub(crate) mod tests;
