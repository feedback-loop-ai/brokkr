//! The supported transcript kinds and their locator grammars.

use serde::{Deserialize, Serialize};

use super::{valid_claude_id, valid_codex_id, valid_dsh_locator};

/// The closed transcript-kind vocabulary.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TranscriptKind {
    ClaudeSession,
    CodexThread,
    DshSession,
    AgyConversation,
    PiSession,
    OpencodeSession,
    None,
}

impl TranscriptKind {
    /// The kind a recorded `kind` string names, or `None` when unlisted.
    pub fn parse(word: &str) -> Option<TranscriptKind> {
        match word {
            "claude-session" => Some(TranscriptKind::ClaudeSession),
            "codex-thread" => Some(TranscriptKind::CodexThread),
            "dsh-session" => Some(TranscriptKind::DshSession),
            brokkr_core::seat::AGY_TRANSCRIPT_KIND => Some(TranscriptKind::AgyConversation),
            brokkr_core::seat::PI_TRANSCRIPT_KIND => Some(TranscriptKind::PiSession),
            brokkr_core::seat::OPENCODE_TRANSCRIPT_KIND => Some(TranscriptKind::OpencodeSession),
            "none" => Some(TranscriptKind::None),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TranscriptKind::ClaudeSession => "claude-session",
            TranscriptKind::CodexThread => "codex-thread",
            TranscriptKind::DshSession => "dsh-session",
            TranscriptKind::AgyConversation => brokkr_core::seat::AGY_TRANSCRIPT_KIND,
            TranscriptKind::PiSession => brokkr_core::seat::PI_TRANSCRIPT_KIND,
            TranscriptKind::OpencodeSession => brokkr_core::seat::OPENCODE_TRANSCRIPT_KIND,
            TranscriptKind::None => "none",
        }
    }
}

/// The locator language one supported kind requires. `None` has no
/// locator language and is refused before this point; spelling that arm
/// as a plain refusal keeps the table total without an unreachable panic.
pub(super) fn locator_matches_kind(kind: TranscriptKind, locator: &str) -> bool {
    match kind {
        TranscriptKind::ClaudeSession => valid_claude_id(locator),
        TranscriptKind::CodexThread => valid_codex_id(locator),
        TranscriptKind::DshSession => valid_dsh_locator(locator),
        TranscriptKind::AgyConversation => brokkr_core::seat::is_agy_uuid(locator),
        TranscriptKind::OpencodeSession => brokkr_core::seat::is_opencode_session_id(locator),
        TranscriptKind::PiSession => brokkr_core::seat::pi_session_file_id(locator).is_some(),
        TranscriptKind::None => false,
    }
}

#[cfg(test)]
mod tests;
