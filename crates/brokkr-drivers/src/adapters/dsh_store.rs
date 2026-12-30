use super::*;

/// A DSH session id in the grammar the pinned plugin mints
/// (`session-<uuid>`) and seat-record v5 admits. Anything else is refused
/// rather than passed as a `--session` value that could read as a flag.
pub(super) struct DshStoredId {
    pub(super) ident: Ident,
    #[cfg(test)]
    pub(super) display: String,
}

pub(super) type DshCensus = Vec<(DshStoredId, std::path::PathBuf)>;

/// What one stored `session.v3.jsonl`'s first line states. `None` is unsafe
/// evidence — absent, unreadable, truncated, over budget, non-JSON, not a
/// session header at all, or a depth-zero header with no string id — and
/// declines the whole admission rather than being skipped in favour of a
/// convenient match (design D6; task 8.8(d)).
pub(super) enum DshStoredSession {
    /// A complete header a delegated child wrote under the owned root.
    Delegated,
    /// A complete depth-zero header naming its own session id.
    DepthZero(DshStoredId),
}

/// Classify a transcript's first line. The line must be complete within a
/// finite budget: a prefix cut at the budget, or a valid JSON prefix
/// padded to the budget and followed by further bytes, is not a header
/// (task 8.8(d)).
pub(super) fn dsh_stored_session(candidate: &std::path::Path) -> Option<DshStoredSession> {
    dsh_stored_session_with(candidate, DSH_HEADER_LIMIT)
}

/// `dsh_stored_session` over an injected line budget, so the admission
/// bound is reachable from a test without a 4 KiB file.
pub(super) fn dsh_stored_session_with(
    candidate: &std::path::Path,
    budget: u64,
) -> Option<DshStoredSession> {
    let file = std::fs::File::open(candidate).ok()?;
    let mut reader = std::io::BufReader::new(file);
    let mut header = Vec::new();
    let read = reader
        .by_ref()
        .take(budget)
        .read_until(b'\n', &mut header)
        .ok()?;
    // A newline within the budget is the only complete line: `read_until`
    // stops at the budget without it, so a longer or padded row cannot
    // present its prefix as the whole header.
    if read == 0 || header.last() != Some(&b'\n') {
        return None;
    }
    let event = serde_json::from_slice::<Value>(&header).ok()?;
    let row = Row::new(&event, &[]);
    if !row.is("/type", "session") {
        return None;
    }
    // Malformed depth is not a depth-zero header (design D6; task 8.8(d)).
    if row.unsigned_count("/delegationDepth")? != 0 {
        return Some(DshStoredSession::Delegated);
    }
    row.ident("/id").map(|ident| {
        DshStoredSession::DepthZero(DshStoredId {
            ident,
            #[cfg(test)]
            display: row.text("/id").expect("the id was read as a string"),
        })
    })
}

/// The one stored depth-zero session file under a retained root whose
/// header names `expected`, or a refusal. Exactly one candidate is
/// required: a missing or ambiguous set is unreadable rather than resolved
/// to a substitute. Each project/session directory and the selected
/// `session.v3.jsonl` is canonicalized and required to stay inside the
/// retained root, and the whole walk is charged against a finite
/// enumeration budget. A directory, file or header that cannot be admitted
/// fails the whole selection rather than being skipped for a convenient
/// match: an escaping symlink, an unreadable candidate or an
/// invalid/truncated header cannot supply the one valid depth-zero header
/// (design D6; task 8.8(d)).
pub(super) fn dsh_session_file(
    root: &std::path::Path,
    expected: &str,
) -> Result<PathBuf, DshStoreError> {
    dsh_session_file_for(root, expected, DSH_TRANSCRIPT)
}

pub(super) fn dsh_session_file_for(
    root: &std::path::Path,
    expected: &str,
    filename: &str,
) -> Result<PathBuf, DshStoreError> {
    dsh_session_file_reading_for(
        root,
        expected,
        DSH_DIRECTORY_ENTRIES,
        filename,
        &read_session_dir,
    )
}

/// One directory's entries as `std::fs::read_dir` yields them, in a shape a
/// test can substitute a failing iterator for. The real reader stays the
/// production read.
pub(super) type SessionDirEntries = Box<dyn Iterator<Item = std::io::Result<std::fs::DirEntry>>>;

fn read_session_dir(path: &std::path::Path) -> std::io::Result<SessionDirEntries> {
    Ok(Box::new(std::fs::read_dir(path)?))
}

/// `dsh_session_file` over an injected enumeration budget, so the finite
/// bound is reachable from a test with a handful of entries.
#[cfg(test)]
pub(super) fn dsh_session_file_with(
    root: &std::path::Path,
    expected: &str,
    budget: usize,
) -> Result<PathBuf, DshStoreError> {
    dsh_session_file_reading(root, expected, budget, &read_session_dir)
}

/// `dsh_session_file_with` over an injected directory reader, so the
/// per-entry iterator error arms are reachable from a test without a
/// filesystem that fails mid-enumeration.
#[cfg(test)]
pub(super) fn dsh_session_file_reading(
    root: &std::path::Path,
    expected: &str,
    budget: usize,
    read_dir: &dyn Fn(&std::path::Path) -> std::io::Result<SessionDirEntries>,
) -> Result<PathBuf, DshStoreError> {
    dsh_session_file_reading_for(root, expected, budget, DSH_TRANSCRIPT, read_dir)
}

fn dsh_session_file_reading_for(
    root: &std::path::Path,
    expected: &str,
    budget: usize,
    filename: &str,
    read_dir: &dyn Fn(&std::path::Path) -> std::io::Result<SessionDirEntries>,
) -> Result<PathBuf, DshStoreError> {
    let census = dsh_depth_zero_sessions_reading_for(root, budget, filename, read_dir)?;
    dsh_baseline_header(&census, expected, filename).cloned()
}

/// Every stored depth-zero session under a retained root, as `(id, file)`
/// pairs in enumeration order.
///
/// This is the one walk: `dsh_session_file_reading` filters it for the
/// offered id, and Pass C's launch confirmation counts its `(id, file)`
/// occurrences against the ones the store held before the child spawned,
/// so a plugin that opened a FRESH sibling session instead of rejoining
/// the offered one is visible as an entry that was not there before —
/// even when it reuses an id the store already held at another address
/// (task 8.8(d); design D6/D7). Every occurrence is reported, repeated ids
/// and repeated canonical addresses included. Every containment, budget and header rule below is the
/// admission's own: a directory, file or header that cannot be admitted
/// fails the whole walk rather than being skipped for a convenient match.
fn dsh_depth_zero_sessions_reading_for(
    root: &std::path::Path,
    budget: usize,
    filename: &str,
    read_dir: &dyn Fn(&std::path::Path) -> std::io::Result<SessionDirEntries>,
) -> Result<DshCensus, DshStoreError> {
    let root = std::fs::canonicalize(root).map_err(|_| DshStoreError::RootUnreadable)?;
    let mut walk = DshStoreWalk {
        root,
        budget,
        visited: 0,
        filename,
        read_dir,
        found: Vec::new(),
    };
    for project in walk.listing(&walk.root)? {
        let project = walk.charged(project)?;
        walk.project(&project)?;
    }
    Ok(walk.found)
}

/// The level a walked path stands at under the retained root, which names
/// the refusals its containment rule answers with.
#[derive(Clone, Copy)]
enum DshStoreLevel {
    Project,
    Session,
    File,
}

impl DshStoreLevel {
    /// The refusals for an unreadable path, a path that escapes the owned
    /// root, and a path of the wrong kind, in that order.
    pub(super) fn refusals(self) -> [DshStoreError; 3] {
        match self {
            Self::Project => [
                DshStoreError::ProjectUnreadable,
                DshStoreError::ProjectEscape,
                DshStoreError::ProjectNotDirectory,
            ],
            Self::Session => [
                DshStoreError::SessionUnreadable,
                DshStoreError::SessionEscape,
                DshStoreError::SessionNotDirectory,
            ],
            Self::File => [
                DshStoreError::FileUnreadable,
                DshStoreError::FileEscape,
                DshStoreError::FileNotRegular,
            ],
        }
    }

    /// Whether a canonical path is of the kind this level holds: a
    /// directory for a project or a session, a regular file for the store.
    pub(super) fn holds(self, path: &std::path::Path) -> bool {
        match self {
            Self::Project | Self::Session => path.is_dir(),
            Self::File => path.is_file(),
        }
    }
}

/// One walk of a canonical retained root: the enumeration budget it charges
/// every directory entry against, and every depth-zero session found so far.
struct DshStoreWalk<'a> {
    root: std::path::PathBuf,
    budget: usize,
    visited: usize,
    filename: &'a str,
    read_dir: &'a dyn Fn(&std::path::Path) -> std::io::Result<SessionDirEntries>,
    found: DshCensus,
}

impl DshStoreWalk<'_> {
    /// The entries of one admitted directory.
    pub(super) fn listing(
        &self,
        dir: &std::path::Path,
    ) -> Result<SessionDirEntries, DshStoreError> {
        (self.read_dir)(dir).map_err(|_| DshStoreError::RootUnreadable)
    }

    /// One directory entry, charged against the enumeration budget.
    pub(super) fn charged(
        &mut self,
        entry: std::io::Result<std::fs::DirEntry>,
    ) -> Result<std::path::PathBuf, DshStoreError> {
        let entry = entry.map_err(|_| DshStoreError::RootUnreadable)?;
        self.visited += 1;
        if self.visited > self.budget {
            return Err(DshStoreError::EnumerationBudget);
        }
        Ok(entry.path())
    }

    /// The canonical path, admitted only under the owned root and only of
    /// the kind its level holds.
    pub(super) fn admit(
        &self,
        path: &std::path::Path,
        level: DshStoreLevel,
    ) -> Result<std::path::PathBuf, DshStoreError> {
        let [unreadable, escape, wrong_kind] = level.refusals();
        let admitted = std::fs::canonicalize(path).map_err(|_| unreadable)?;
        if !admitted.starts_with(&self.root) {
            return Err(escape);
        }
        if !level.holds(&admitted) {
            return Err(wrong_kind);
        }
        Ok(admitted)
    }

    /// Every session under one project directory.
    pub(super) fn project(&mut self, project: &std::path::Path) -> Result<(), DshStoreError> {
        let project_dir = self.admit(project, DshStoreLevel::Project)?;
        for session in self.listing(&project_dir)? {
            let session = self.charged(session)?;
            self.session(&session)?;
        }
        Ok(())
    }

    /// One session directory's stored file, recorded when its header names
    /// a depth-zero session.
    pub(super) fn session(&mut self, session: &std::path::Path) -> Result<(), DshStoreError> {
        let session_dir = self.admit(session, DshStoreLevel::Session)?;
        let candidate = self.admit(&session_dir.join(self.filename), DshStoreLevel::File)?;
        match dsh_stored_session(&candidate) {
            None => Err(DshStoreError::HeaderUnreadable),
            Some(DshStoredSession::Delegated) => Ok(()),
            Some(DshStoredSession::DepthZero(id)) => {
                self.found.push((id, candidate));
                Ok(())
            }
        }
    }
}

/// Every stored depth-zero session under a retained root, read through
/// production's own directory reader and enumeration budget.
pub(super) fn dsh_depth_zero_sessions_for(
    root: &std::path::Path,
    filename: &str,
) -> Result<DshCensus, DshStoreError> {
    dsh_depth_zero_sessions_reading_for(root, DSH_DIRECTORY_ENTRIES, filename, &read_session_dir)
}

/// The highest sequence number stored in a session file — the owned
/// pre-followup boundary a warm invocation folds past — or `None` when the
/// file cannot be read inside the finite admission budget. An unreadable,
/// over-budget, truncated or malformed row refuses the offer rather than
/// guessing a baseline; a truncated boundary is never a zero or a
/// partial-prefix maximum (design D8; task 8.8(d)).
///
/// The first row is the header, read inside the header budget; every later
/// row is one whole serialized provider event, so it gets the file-sized
/// event budget instead. A normal user message or tool result serializes
/// into ONE row and easily exceeds a header-sized line while staying far
/// below the file budget, so the event rows must not be cut at the header
/// bound (design D6; task 8.8(d)).
#[cfg(test)]
pub(super) fn dsh_session_last_seq(path: &std::path::Path) -> Option<u64> {
    dsh_session_last_seq_with(path, DSH_SESSION_FILE_LIMIT)
}

/// `dsh_session_last_seq` over an injected event budget, so an over-budget
/// event row is reachable from a test without a 64 MiB file.
#[cfg(test)]
pub(super) fn dsh_session_last_seq_with(path: &std::path::Path, event_budget: u64) -> Option<u64> {
    dsh_native::read_sequence(std::fs::File::open(path).ok()?, event_budget)?.complete()
}
