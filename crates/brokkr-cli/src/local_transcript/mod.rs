//! The one local transcript reader (decision 0055, D2) that
//! `brokkr runs transcript`, the terminal and the browser all consume: select
//! and validate a participant's reference, discover its one safe source,
//! bound-read it and project it, then mask its prose on the way out.
//!
//! It reads no environment. The local Claude projects home a legacy flat
//! id is synthesized against is the shell's to resolve, once per read, and
//! arrives here as an argument (#351).

use std::path::{Path, PathBuf};

use brokkr_view::transcript::{Snapshot, TranscriptRead, Unavailable};
use brokkr_view::Subject;

mod discover;
mod mask;
pub(crate) use mask::{further_notices, pinned_store, PinnedStoreError};
mod safe_fs;

use discover::acquisition_is_current;
pub(crate) use discover::{discover, source_size, Discovery};
#[cfg(test)]
pub(crate) use safe_fs::fault;

/// Select, validate, safely discover, bound-read and project `subject`'s
/// local transcript: the one read path every local surface consumes (D2).
/// `projects_home` is the local Claude projects root a legacy flat id is
/// synthesized against, or `None` when the shell has none.
/// Read and mask `subject`'s local transcript in one step so Qoder auth
/// bindings are loaded and identity-checked before the transcript bytes are
/// read, and re-verified after the read before masking.
pub(crate) fn read_local_masked(
    subject: &Subject,
    projects_home: Option<&str>,
    pinned: Result<Option<&Path>, &PinnedStoreError>,
    journal: &Path,
) -> TranscriptRead {
    read_local_masked_with(subject, projects_home, pinned, journal, || {})
}

fn read_local_masked_with(
    subject: &Subject,
    projects_home: Option<&str>,
    pinned: Result<Option<&Path>, &PinnedStoreError>,
    journal: &Path,
    before_snapshot: impl FnOnce(),
) -> TranscriptRead {
    let (read, preloaded) = read_local_inner(subject, projects_home, true, before_snapshot);
    mask::mask_run_secrets_with_qoder(read, pinned, journal, preloaded)
}

pub fn read_local(subject: &Subject, projects_home: Option<&str>) -> TranscriptRead {
    read_local_inner(subject, projects_home, false, || {}).0
}

fn read_local_inner(
    subject: &Subject,
    projects_home: Option<&str>,
    preload_qoder_auth: bool,
    before_snapshot: impl FnOnce(),
) -> (TranscriptRead, Option<mask::PreloadedQoderAuth>) {
    let selection = brokkr_view::transcript::select_reference(
        subject.reference.as_ref(),
        subject.provenance,
        subject.legacy_id.as_deref(),
        projects_home,
    );
    let valid = match &selection.outcome {
        Ok(valid) => valid.clone(),
        Err(reason) => {
            return (
                TranscriptRead::refused(
                    selection.reference.clone(),
                    selection.legacy,
                    *reason,
                    brokkr_view::transcript::explanation_for(*reason),
                    None,
                    false,
                    0,
                    0,
                    None,
                ),
                None,
            )
        }
    };
    match discover(&valid) {
        Discovery::Refused(reason, explanation) => {
            let hint = brokkr_view::transcript::full_session(&valid, None);
            let text =
                explanation.unwrap_or_else(|| brokkr_view::transcript::explanation_for(reason));
            let mut read = TranscriptRead::refused(
                selection.reference.clone(),
                selection.legacy,
                reason,
                text.clone(),
                None,
                false,
                0,
                0,
                hint,
            );
            if reason == Unavailable::Reaped {
                read.notices.push(text);
            }
            (read, None)
        }
        Discovery::Admitted(source) => read_admitted(
            &selection,
            &valid,
            source,
            preload_qoder_auth,
            before_snapshot,
        ),
    }
}

/// An admitted source's bounded body snapshot: its bytes, whether the
/// source holds more than the cap, and whether the read reached its end.
/// A compressed DSH session is decompressed first, in the realm's one
/// decoder (decision 0086 ruling 3): at most [`SOURCE_CAP`]
/// compressed bytes are read and at most [`SOURCE_CAP`] decompressed bytes
/// kept, and passing either bound is the same source truncation a plain
/// source past the cap has. A failed read and a refused frame are `None`.
///
/// [`SOURCE_CAP`]: brokkr_view::transcript::SOURCE_CAP
fn read_snapshot(source: &discover::AdmittedSource) -> Option<(Vec<u8>, bool, bool)> {
    let cap = brokkr_view::transcript::SOURCE_CAP;
    let read = source.file.read_bounded(cap).ok()?;
    match source.encoding {
        discover::Encoding::Plain => Some(read),
        discover::Encoding::Zstd => {
            let (packed, cut, _eof) = read;
            let unpacked = brokkr_protocol::zstd::unpack(&packed, cut, cap).ok()?;
            Some((unpacked.bytes, unpacked.past_bound, !unpacked.past_bound))
        }
    }
}

/// The operator's secrets store a read surface masks against: the one
/// beside the journal it reads, which is where the defaults put both
/// (`.brokkr/state/`, or a library's `.forge/`; decision 0083).
pub(crate) fn store_beside(journal: &Path) -> PathBuf {
    journal.with_file_name("secrets.env")
}

/// Mask a read's prose against every value the store holds now (#380).
///
/// The harness writes its own session file, so a value the model echoed
/// is plaintext there; decision 0012's layer 5 is kept on the way out
/// instead, before any surface prints a block. The journal records no
/// seat's declared names, so every held value is a needle — a superset of
/// what any seat could have bound from this store. A value rotated or
/// removed since the run is no longer here and cannot be masked, which is
/// why the notice names what was masked against and says so. A store that
/// is absent or holds no values masks nothing and says so, naming the path,
/// never the contents. One that stands and cannot be read refuses the read,
/// so nothing of it is shown unmasked (#1461). [`mask::mask_against`] is the
/// path, here with the one store.
#[cfg(test)]
pub(crate) fn mask_secrets(read: TranscriptRead, store: &Path) -> TranscriptRead {
    mask::mask_against(read, &[store.to_path_buf()])
}

fn read_admitted(
    selection: &brokkr_view::transcript::Selection,
    valid: &brokkr_view::transcript::ValidReference,
    source: discover::AdmittedSource,
    preload_qoder_auth: bool,
    before_snapshot: impl FnOnce(),
) -> (TranscriptRead, Option<mask::PreloadedQoderAuth>) {
    let source_identity = brokkr_view::transcript::SourceIdentity {
        device: source.identity.device,
        inode: source.identity.inode,
    };
    let hint = brokkr_view::transcript::full_session(valid, Some(&source.path));
    // Re-derive the unique safe candidate through the retained
    // root and require the same recorded path and identity: a
    // swapped name, changed opening header or new ambiguity fails
    // closed rather than reading the old handle's bytes.
    if !acquisition_is_current(valid, &source) {
        return (refused_source(selection, source.path, hint), None);
    }
    // Recheck the held leaf's checked lossless identity at the read
    // boundary. The handle is already the verified source, so this
    // never reopens a display path; a widening failure or a
    // mismatch is a bounded fail-closed `unreadable`.
    if source.file.identity().ok() != Some(source.identity) {
        return (refused_source(selection, source.path, hint), None);
    }
    let preloaded = match maybe_preload_qoder_auth(preload_qoder_auth, valid, &source) {
        Ok(auth) => auth,
        Err(reason) => {
            let base = refused_source(selection, source.path, hint);
            return (mask::qoder_auth_refusal(base, &reason), None);
        }
    };
    before_snapshot();
    let Some((bytes, overflow, eof)) = read_snapshot(&source) else {
        return (refused_source(selection, source.path, hint), None);
    };
    if let Err(reason) = check_preloaded_qoder_auth(preloaded.as_ref()) {
        let base = refused_source(selection, source.path, hint);
        return (mask::qoder_auth_refusal(base, &reason), None);
    }
    let snapshot = Snapshot {
        bytes: &bytes,
        overflow,
        eof,
    };
    // `project` re-admits the snapshot; a UTF-8 failure becomes an
    // `unreadable` projection with zero counts and source-only
    // truncation, exactly as the failure-stage matrix fixes.
    let projection = brokkr_view::transcript::project_reference(valid, &snapshot);
    if let Some(reason) = projection.unavailable {
        let mut read = TranscriptRead::refused(
            selection.reference.clone(),
            selection.legacy,
            reason,
            brokkr_view::transcript::explanation_for(reason),
            Some(source.path),
            projection.truncated,
            projection.skipped_lines,
            projection.unrecognized_records,
            hint,
        );
        read.source_identity = Some(source_identity);
        return (read, None);
    }
    let mut read = TranscriptRead::readable(
        selection.reference.clone(),
        selection.legacy,
        valid.kind,
        Some(source.path),
        projection.turns,
        projection.truncated,
        projection.skipped_lines,
        projection.unrecognized_records,
    );
    read.notices.extend(projection.notices);
    read.source_identity = Some(source_identity);
    (read, preloaded)
}

fn maybe_preload_qoder_auth(
    enabled: bool,
    valid: &brokkr_view::transcript::ValidReference,
    source: &discover::AdmittedSource,
) -> Result<Option<mask::PreloadedQoderAuth>, mask::QoderAuthError> {
    if !enabled || valid.kind != brokkr_view::transcript::TranscriptKind::QoderSession {
        return Ok(None);
    }
    mask::load_qoder_auth_for_source(&valid.home, &source.path, source.identity).map(Some)
}

fn check_preloaded_qoder_auth(
    preloaded: Option<&mask::PreloadedQoderAuth>,
) -> Result<(), mask::QoderAuthError> {
    match preloaded {
        Some(auth) => mask::verify_qoder_auth_unchanged(auth),
        None => Ok(()),
    }
}

/// The fail-closed read-boundary refusal: a fresh acquisition that no
/// longer matches the admitted source, a held-handle identity that cannot
/// be rechecked, or a bounded read that failed all present the same
/// `unreadable` result with the recorded path and hint.
fn refused_source(
    selection: &brokkr_view::transcript::Selection,
    path: String,
    hint: Option<String>,
) -> TranscriptRead {
    TranscriptRead::refused(
        selection.reference.clone(),
        selection.legacy,
        Unavailable::Unreadable,
        brokkr_view::transcript::explanation_for(Unavailable::Unreadable),
        Some(path),
        false,
        0,
        0,
        hint,
    )
}

#[cfg(test)]
mod agy_tests;
#[cfg(test)]
pub(crate) mod fault_tests;
#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
mod v4_tests;
