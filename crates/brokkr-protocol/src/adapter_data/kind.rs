//! The built-in adapter kinds: `brokkr driver <word>`, one kind per word.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdapterKind {
    Claude,
    Lanetally,
    Codex,
    Dsh,
    /// Qoder CLI, a provisional harness at level 1 (#1178; decision 0075):
    /// unboxed, never a gate, and never resumed.
    Qoder,
    /// Antigravity CLI, a trusted harness (#1200; decision 0075): unboxed,
    /// except where its site boxes its hands (level 3, #1224). An unboxed or
    /// boxed work seat rejoins the conversation it kept when the engine offers
    /// it (#1227 slices 3 and 4, #1492, rules R5 and R6).
    Agy,
    Exec,
}

impl AdapterKind {
    pub fn parse(name: &str) -> Option<AdapterKind> {
        match name {
            "claude" => Some(Self::Claude),
            "lanetally" => Some(Self::Lanetally),
            "codex" => Some(Self::Codex),
            "dsh" => Some(Self::Dsh),
            "qoder" => Some(Self::Qoder),
            "agy" => Some(Self::Agy),
            "exec" => Some(Self::Exec),
            _ => None,
        }
    }

    /// Every kind, for the suites that walk them.
    #[cfg(any(test, feature = "test-support"))]
    pub const ALL: &[Self] = &[
        Self::Claude,
        Self::Lanetally,
        Self::Codex,
        Self::Dsh,
        Self::Qoder,
        Self::Agy,
        Self::Exec,
    ];

    /// The word `brokkr driver <word>` names this kind by.
    pub fn command_name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Lanetally => "lanetally",
            Self::Codex => "codex",
            Self::Dsh => "dsh",
            Self::Qoder => "qoder",
            Self::Agy => "agy",
            Self::Exec => "exec",
        }
    }
}
