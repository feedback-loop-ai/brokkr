//! Known-journal ownership scanning for kept DSH homes and Antigravity CLI
//! conversations (decision 0180 rulings 1 and 3). Every journal is opened
//! read-only, every run is loaded and folded, and any unreadable journal or
//! unfoldable run fails closed before anything is removed.

use std::collections::{BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};

use brokkr_core::envelope::EventEnvelope;
use brokkr_core::fold::{fold, Run};
use brokkr_core::seat::{transcript_of, Transcript, AGY_TRANSCRIPT_KIND};
use brokkr_hands::protected::STATE;
use brokkr_protocol::adapter_data::TranscriptKind;
use brokkr_store::Store;

use super::tombstone::{KeptKind, AGY_CONVERSATIONS_DIR, DSH_HOMES_DIR};
use super::ReapError;

const DSH_TRANSCRIPT_KIND: &str = TranscriptKind::DshSession.label();

/// One journal path handed to the kept-session reaper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalSource {
    pub path: PathBuf,
    /// Explicitly named `--db` paths must stand on disk; ambient or realm
    /// hearth paths that have never been created may be absent.
    pub required: bool,
}

/// The host's kept-session directories under `<HOME>/.local/state/brokkr/`,
/// with optional canonical forms so symlinked `$HOME` roots still match
/// recorded journal paths.
pub(super) struct KeptRoots {
    pub(super) state_dir: PathBuf,
    pub(super) dsh_homes: PathBuf,
    dsh_homes_canon: Option<PathBuf>,
    pub(super) agy_conversations: PathBuf,
    agy_conversations_canon: Option<PathBuf>,
}

impl KeptRoots {
    pub(super) fn under(home: &Path) -> Self {
        let state_dir = STATE
            .iter()
            .fold(home.to_path_buf(), |acc, part| acc.join(part));
        let dsh_homes = state_dir.join(DSH_HOMES_DIR);
        let agy_conversations = state_dir.join(AGY_CONVERSATIONS_DIR);
        let dsh_homes_canon = std::fs::canonicalize(&dsh_homes).ok();
        let agy_conversations_canon = std::fs::canonicalize(&agy_conversations).ok();
        Self {
            state_dir,
            dsh_homes,
            dsh_homes_canon,
            agy_conversations,
            agy_conversations_canon,
        }
    }

    pub(super) fn root_for(&self, kind: KeptKind) -> &Path {
        match kind {
            KeptKind::DshSession => &self.dsh_homes,
            KeptKind::AgyConversation => &self.agy_conversations,
        }
    }

    fn matches_dir(candidate: &Path, raw: &Path, canon: Option<&Path>) -> bool {
        candidate == raw
            || canon.is_some_and(|resolved| {
                std::fs::canonicalize(candidate).is_ok_and(|cand_canon| cand_canon == resolved)
            })
    }

    /// Map a recorded transcript or root-session reference to the host-wide
    /// kept entry it names, or `None` when it names another root or harness.
    pub(super) fn match_transcript(&self, transcript: &Transcript) -> Option<(KeptKind, String)> {
        if transcript.kind == DSH_TRANSCRIPT_KIND {
            let home_path = Path::new(&transcript.home);
            let parent = home_path.parent()?;
            if !Self::matches_dir(parent, &self.dsh_homes, self.dsh_homes_canon.as_deref()) {
                return None;
            }
            let entry = home_path.file_name()?.to_str()?;
            return KeptKind::DshSession
                .is_valid_entry(entry)
                .then(|| (KeptKind::DshSession, entry.to_string()));
        }
        if transcript.kind == AGY_TRANSCRIPT_KIND {
            let home_path = Path::new(&transcript.home);
            if !Self::matches_dir(
                home_path,
                &self.agy_conversations,
                self.agy_conversations_canon.as_deref(),
            ) {
                return None;
            }
            return KeptKind::AgyConversation
                .is_valid_entry(&transcript.locator)
                .then(|| (KeptKind::AgyConversation, transcript.locator.clone()));
        }
        None
    }
}

/// Which runs across every scanned journal reference one kept entry.
#[derive(Debug, Default)]
pub(super) struct Ownership {
    pub(super) live_runs: BTreeSet<String>,
    pub(super) terminal_runs: BTreeSet<String>,
}

/// The ownership index derived from all known journals.
#[derive(Debug, Default)]
pub(super) struct JournalIndex {
    pub(super) owners: HashMap<(KeptKind, String), Ownership>,
    pub(super) scanned: usize,
}

/// Open every known journal read-only, load and fold every run, and index all
/// kept DSH and Antigravity CLI session references. Any unreadable journal or
/// unfoldable run fails closed.
pub(super) fn scan_journals(
    journals: &[JournalSource],
    roots: &KeptRoots,
) -> Result<JournalIndex, ReapError> {
    let mut index = JournalIndex::default();
    for source in journals {
        match std::fs::symlink_metadata(&source.path) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if source.required {
                    return Err(ReapError::MissingJournal(source.path.clone()));
                }
                continue;
            }
            Err(err) => {
                return Err(ReapError::JournalStat {
                    path: source.path.clone(),
                    source: err,
                });
            }
            Ok(_) => {}
        }
        scan_one_journal(&source.path, roots, &mut index)?;
        index.scanned += 1;
    }
    Ok(index)
}

fn journal_err(path: &Path) -> impl FnOnce(brokkr_store::StoreError) -> ReapError + '_ {
    move |source| ReapError::Journal {
        path: path.to_path_buf(),
        source,
    }
}

fn scan_one_journal(
    path: &Path,
    roots: &KeptRoots,
    index: &mut JournalIndex,
) -> Result<(), ReapError> {
    let store = Store::open_read_only(path).map_err(journal_err(path))?;
    let runs = store.list_runs().map_err(journal_err(path))?;
    for (run_id, _, _) in runs {
        let events = store.load(&run_id).map_err(|source| ReapError::RunLoad {
            path: path.to_path_buf(),
            run_id: run_id.clone(),
            source,
        })?;
        let state = fold(&events).map_err(|source| ReapError::RunFold {
            path: path.to_path_buf(),
            run_id: run_id.clone(),
            source,
        })?;
        let terminal = matches!(state.run, Run::Completed | Run::Stopped);
        for key in referenced_sessions(&events, roots) {
            let entry = index.owners.entry(key).or_default();
            if terminal {
                entry.terminal_runs.insert(run_id.clone());
            } else {
                entry.live_runs.insert(run_id.clone());
            }
        }
    }
    Ok(())
}

fn referenced_sessions(
    events: &[EventEnvelope],
    roots: &KeptRoots,
) -> BTreeSet<(KeptKind, String)> {
    let mut out = BTreeSet::new();
    for event in events {
        if let Some(checkpoint) = event.payload.get("checkpoint") {
            collect_transcript(checkpoint, roots, &mut out);
            collect_root_session(checkpoint, &mut out);
            if let Some(result) = checkpoint.get("result") {
                collect_transcript(result, roots, &mut out);
            }
        }
        if let Some(result) = event.payload.get("result") {
            collect_transcript(result, roots, &mut out);
        }
    }
    out
}

fn collect_transcript(
    parent: &serde_json::Value,
    roots: &KeptRoots,
    out: &mut BTreeSet<(KeptKind, String)>,
) {
    if let Some(transcript) = parent.get("transcript").and_then(transcript_of) {
        if let Some(key) = roots.match_transcript(&transcript) {
            out.insert(key);
        }
    }
}

fn collect_root_session(checkpoint: &serde_json::Value, out: &mut BTreeSet<(KeptKind, String)>) {
    let Some(root) = checkpoint.get("root_session") else {
        return;
    };
    if let (Some(AGY_TRANSCRIPT_KIND), Some(id)) = (
        root.get("kind").and_then(serde_json::Value::as_str),
        root.get("id").and_then(serde_json::Value::as_str),
    ) {
        if KeptKind::AgyConversation.is_valid_entry(id) {
            out.insert((KeptKind::AgyConversation, id.to_string()));
        }
    }
}
