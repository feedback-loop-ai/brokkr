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
    /// A provisional, unboxed harness with no resume or gate admission.
    Opencode,
    /// Antigravity CLI, a trusted harness (#1200; decision 0075): unboxed,
    /// except where its site boxes its hands (level 3, #1224). An unboxed or
    /// boxed work seat rejoins the conversation it kept when the engine offers
    /// it (#1227 slices 3 and 4, #1492, rules R5 and R6).
    Agy,
    Exec,
    /// A provisional, unboxed harness with no gate or resume surface (#1649).
    Pi,
}

impl AdapterKind {
    pub fn parse(name: &str) -> Option<AdapterKind> {
        crate::native_controls::descriptor::ALL
            .iter()
            .find(|entry| entry.command_name == name)
            .map(|entry| entry.kind)
    }

    /// Every kind, for the suites that walk them.
    #[cfg(any(test, feature = "test-support"))]
    pub const ALL: &[Self] = &[
        Self::Claude,
        Self::Lanetally,
        Self::Codex,
        Self::Dsh,
        Self::Qoder,
        Self::Opencode,
        Self::Agy,
        Self::Exec,
        Self::Pi,
    ];

    /// The word `brokkr driver <word>` names this kind by.
    pub fn command_name(self) -> &'static str {
        crate::native_controls::descriptor::of(self).command_name
    }

    /// The built-in capability label, before any host display override.
    pub fn capability_name(self) -> &'static str {
        crate::native_controls::descriptor::of(self)
            .driver_names
            .capability
    }

    /// The finish step written to journals, independent of host configuration.
    pub fn session_finished(self) -> &'static str {
        crate::native_controls::descriptor::of(self)
            .driver_names
            .finished
    }

    /// The harness identity carried by checkpoint metadata.
    pub fn checkpoint_harness(self) -> &'static str {
        let descriptor = crate::native_controls::descriptor::of(self);
        descriptor
            .checkpoint_harness
            .unwrap_or(descriptor.command_name)
    }
}
