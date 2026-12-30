//! The closed transcript kind vocabulary the built-in drivers write
//! (decision 0032). The drivers' transcript law lives above, with them.

use super::AdapterKind;

/// Subdirectory under `<HOME>/.local/state/brokkr/` holding staged engine-only
/// DSH homes (`engine-home-*`, decision 0180).
pub const DSH_HOMES_DIR: &str = "dsh-homes";

/// Entry-name prefix every engine-only DSH home carries (decision 0180).
pub const DSH_ENTRY_PREFIX: &str = "engine-home-";

/// Subdirectory under `<HOME>/.local/state/brokkr/` holding kept Antigravity
/// CLI conversations (`<uuid>/`, #1227, decision 0180).
pub const AGY_CONVERSATIONS_DIR: &str = "agy-conversations";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    ClaudeSession,
    CodexThread,
    DshSession,
    AgyConversation,
    PiSession,
    OpencodeSession,
    QoderSession,
    GrokSession,
    MuseSession,
    VibeSession,
    None,
}

impl Kind {
    pub const fn label(self) -> &'static str {
        match self {
            Kind::ClaudeSession => "claude-session",
            Kind::CodexThread => "codex-thread",
            Kind::DshSession => "dsh-session",
            Kind::AgyConversation => brokkr_core::seat::AGY_TRANSCRIPT_KIND,
            Kind::PiSession => brokkr_core::seat::PI_TRANSCRIPT_KIND,
            Kind::OpencodeSession => brokkr_core::seat::OPENCODE_TRANSCRIPT_KIND,
            Kind::QoderSession => brokkr_core::seat::QODER_TRANSCRIPT_KIND,
            Kind::GrokSession => brokkr_core::seat::GROK_TRANSCRIPT_KIND,
            Kind::MuseSession => brokkr_core::seat::MUSE_TRANSCRIPT_KIND,
            Kind::VibeSession => brokkr_core::seat::VIBE_TRANSCRIPT_KIND,
            Kind::None => "none",
        }
    }
}

/// The kinds the built-in drivers declare by writing them (decision 0075
/// ruling 2): each harness's transcript kind, which is also the kind of
/// the root session its driver confirms. `none` needs no declaration.
pub fn driver_kinds() -> [&'static str; 3] {
    [Kind::ClaudeSession, Kind::CodexThread, Kind::DshSession].map(Kind::label)
}

/// The one kind `driver` writes, as its transcript's and its confirmed
/// root session's (decision 0075 ruling 2): LaneTally wraps claude, so it
/// writes claude's, and `exec`, `qoder` and `agy` write none by driver alone:
/// `agy-conversation` and `qoder-session` are admitted only where the seat's
/// loaded adapter declares them in `record_kinds` (#1227 U2, decision 0075
/// level 2).
pub fn driver_kind(driver: AdapterKind) -> Option<&'static str> {
    crate::native_controls::descriptor::of(driver)
        .transcript_kind
        .map(Kind::label)
}
