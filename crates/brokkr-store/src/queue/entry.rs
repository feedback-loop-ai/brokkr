//! The queue's entry vocabulary (decision 0068 ruling 1): what an entry
//! waits on, where it stands, the latch admission keeps on it, and the
//! operator commands that move it. Its words are read from the queue tables
//! into these types, and a word this binary does not know refuses the read.

use brokkr_core::ending::Ending;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use thiserror::Error;

use super::Wait;

/// A word a queue table holds that this binary does not know. Only the
/// store's own writers write these columns, so reading one is a journal
/// written by something else, refused rather than guessed at.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("queue column {column} holds '{word}', which this brokkr does not know")]
pub(super) struct UnknownWord {
    pub(crate) column: &'static str,
    pub(crate) word: String,
}

/// Read one word of a closed vocabulary: the member whose `word` it is.
pub(super) fn read_word<T: Copy>(
    value: ValueRef<'_>,
    column: &'static str,
    all: &[T],
    word: fn(T) -> &'static str,
) -> FromSqlResult<T> {
    let text = value.as_str()?;
    all.iter()
        .copied()
        .find(|known| word(*known) == text)
        .ok_or_else(|| {
            FromSqlError::Other(Box::new(UnknownWord {
                column,
                word: text.to_string(),
            }))
        })
}

/// What an entry waits on in the entry it names (decision 0068 ruling 2):
/// its run completed, ended, or ended a named ending of decision 0064,
/// built by #317 and waited on since #1192, or its work merged, as the
/// operator recorded it (#1192).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WaitOn {
    /// The awaited entry's run completed.
    Completed,
    /// The awaited entry's run reached any terminal status.
    Ended,
    /// The awaited entry's run is over and ended this ending, read afresh
    /// on every judgement, as a later `classify` moves it. `unclassified`
    /// is the journal not saying, not an ending a run comes to, so it is
    /// never one: [`WaitOn::ALL`] leaves it out.
    Named(Ending),
    /// The awaited entry started a run, and the operator recorded its
    /// work merged with `brokkr queue merged`: the record is the fact,
    /// whatever its run came to, and nothing reads the code host.
    Merged,
}

impl WaitOn {
    /// Every condition, `completed` and `ended` first, then each ending in
    /// decision 0064 ruling 2's order but `unclassified`, then `merged`:
    /// the one list the parser, the column's reader and the refusal read.
    pub const ALL: [WaitOn; 14] = [
        WaitOn::Completed,
        WaitOn::Ended,
        WaitOn::Named(Ending::Shipped),
        WaitOn::Named(Ending::ShippedFlagged),
        WaitOn::Named(Ending::Refused),
        WaitOn::Named(Ending::Failed),
        WaitOn::Named(Ending::Blocked),
        WaitOn::Named(Ending::Exhausted),
        WaitOn::Named(Ending::Superseded),
        WaitOn::Named(Ending::Infrastructure),
        WaitOn::Named(Ending::DeliveredElsewhere),
        WaitOn::Named(Ending::Withdrawn),
        WaitOn::Named(Ending::OperatorStopped),
        WaitOn::Merged,
    ];

    pub fn word(self) -> &'static str {
        match self {
            WaitOn::Completed => "completed",
            WaitOn::Ended => "ended",
            WaitOn::Named(ending) => ending.word(),
            WaitOn::Merged => QueueCommand::Merged.word(),
        }
    }
}

impl FromSql for WaitOn {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        read_word(value, "queue_waits.condition", &WaitOn::ALL, WaitOn::word)
    }
}

/// Text that is not a `Wait`.
#[derive(Debug, Error, PartialEq, Eq)]
#[error(
    "'{0}' is not ENTRY:CONDITION, with CONDITION one of {words}",
    words = WaitOn::ALL.map(WaitOn::word).join(", ")
)]
pub struct NotAWait(pub String);

/// The stored state word. Claimed is not one: an entry is claimed exactly
/// when it names a run, and that column is its one home.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Standing {
    Queued,
    Held,
    Dropped,
    Launching,
}

impl Standing {
    const ALL: [Standing; 4] = [
        Standing::Queued,
        Standing::Held,
        Standing::Dropped,
        Standing::Launching,
    ];

    pub(super) fn word(self) -> &'static str {
        match self {
            Standing::Queued => "queued",
            Standing::Held => "held",
            Standing::Dropped => "dropped",
            Standing::Launching => "launching",
        }
    }
}

impl FromSql for Standing {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        read_word(value, "queue_entries.state", &Standing::ALL, Standing::word)
    }
}

/// Where an entry stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryState {
    /// Waiting its turn.
    Queued,
    /// Kept in its place, and not to be started until released.
    Held,
    /// Claimed by the dispatcher, in its place, before its run exists
    /// (decision 0095 ruling 1): linked to the run it starts, or returned
    /// to the queue or held, before any other entry is claimed.
    Launching,
    /// Started: the run it produced, recorded once, and whether a `merged`
    /// record of its work stands, read with its standing.
    Claimed { run: String, merged: bool },
    /// Taken out of the queue by the operator.
    Dropped,
}

impl EntryState {
    /// The state as the queue's readouts name it.
    pub fn word(&self) -> &'static str {
        match self {
            EntryState::Queued => Standing::Queued.word(),
            EntryState::Held => Standing::Held.word(),
            EntryState::Launching => Standing::Launching.word(),
            EntryState::Claimed { .. } => "claimed",
            EntryState::Dropped => Standing::Dropped.word(),
        }
    }

    /// The run a claimed entry started.
    pub fn run(&self) -> Option<&str> {
        match self {
            EntryState::Claimed { run, .. } => Some(run),
            EntryState::Queued | EntryState::Held | EntryState::Launching | EntryState::Dropped => {
                None
            }
        }
    }

    pub(super) fn of(standing: Standing, run: Option<String>, merged: bool) -> EntryState {
        match (run, standing) {
            (
                Some(run),
                Standing::Queued | Standing::Held | Standing::Dropped | Standing::Launching,
            ) => EntryState::Claimed { run, merged },
            (None, Standing::Queued) => EntryState::Queued,
            (None, Standing::Held) => EntryState::Held,
            (None, Standing::Launching) => EntryState::Launching,
            (None, Standing::Dropped) => EntryState::Dropped,
        }
    }
}

/// A realm-drift hold admission latched on an entry (#430): the `latch`
/// command that recorded it, and what admission found, as the runtime
/// encoded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Latch {
    pub(crate) seq: i64,
    pub finding: String,
}

impl Latch {
    /// The revision of the command that recorded this finding.
    pub fn seq(&self) -> i64 {
        self.seq
    }

    /// Construct a [`Latch`] from an external storage port backend.
    pub fn new(seq: i64, finding: String) -> Self {
        Self { seq, finding }
    }
}

/// A new entry.
#[derive(Debug, Clone, Copy)]
pub struct NewEntry<'a> {
    pub payload: &'a str,
    pub priority: i64,
    pub waits: &'a [Wait],
}

/// The operator commands that change an entry already queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueCommand {
    /// Put the entry at this place, from 1.
    Move {
        to: u32,
    },
    Hold,
    Release,
    Drop,
    /// Record that the work of an entry that started a run merged; its
    /// place and standing do not move.
    Merged,
}

impl QueueCommand {
    pub(super) fn word(self) -> &'static str {
        match self {
            QueueCommand::Move { .. } => "move",
            QueueCommand::Hold => "hold",
            QueueCommand::Release => "release",
            QueueCommand::Drop => "drop",
            QueueCommand::Merged => "merged",
        }
    }
}
