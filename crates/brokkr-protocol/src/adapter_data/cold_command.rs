//! The kinds whose adapter-level cold command a driver reads (design D8):
//! the one list of them (decision 0132 slice 2B). The engine asks for a
//! reading of these alone, and `brokkr-cli` answers for each of them, so a
//! kind that gains or loses a reading changes here and nowhere else.

use super::AdapterKind;

/// A built-in kind whose adapter-level cold command a driver reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColdCommand {
    Claude,
    Lanetally,
    Codex,
    Dsh,
}

impl ColdCommand {
    /// `kind`'s reading, none for a kind no driver reads a cold command of.
    pub fn of(kind: AdapterKind) -> Option<ColdCommand> {
        match kind {
            AdapterKind::Claude => Some(ColdCommand::Claude),
            AdapterKind::Lanetally => Some(ColdCommand::Lanetally),
            AdapterKind::Codex => Some(ColdCommand::Codex),
            AdapterKind::Dsh => Some(ColdCommand::Dsh),
            AdapterKind::Qoder | AdapterKind::Agy | AdapterKind::Exec => None,
        }
    }
}

#[cfg(test)]
mod tests;
