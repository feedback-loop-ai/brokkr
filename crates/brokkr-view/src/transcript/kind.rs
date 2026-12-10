//! The kinds the local transcript reader recognizes.

use serde::{Deserialize, Serialize};

/// The closed transcript-kind vocabulary.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TranscriptKind {
    ClaudeSession,
    CodexThread,
    DshSession,
    AgyConversation,
    PiSession,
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
            TranscriptKind::None => "none",
        }
    }
}
