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
    /// A provisional harness with unboxed resume and boxed hands.
    Opencode,
    /// Antigravity CLI, a trusted harness (#1200; decision 0075): unboxed,
    /// except where its site boxes its hands (level 3, #1224). An unboxed or
    /// boxed work seat rejoins the conversation it kept when the engine offers
    /// it (#1227 slices 3 and 4, #1492, rules R5 and R6).
    Agy,
    Exec,
    /// A provisional harness with unboxed resume and boxed hands (#1649).
    Pi,
    /// Muse Code, a provisional level-one harness (#1682).
    Muse,
}

impl AdapterKind {
    pub fn parse(name: &str) -> Option<AdapterKind> {
        crate::native_controls::descriptor::ALL
            .iter()
            .find(|entry| entry.command_name == name)
            .map(|entry| entry.kind)
    }

    /// Every built-in kind, in descriptor order.
    pub const ALL: &[Self] = &{
        use crate::native_controls::descriptor::ALL;
        let mut kinds = [Self::Exec; ALL.len()];
        let mut index = 0;
        while index < ALL.len() {
            kinds[index] = ALL[index].kind;
            index += 1;
        }
        kinds
    };

    /// Whether this driver uses the engine's keyed tree to keep its sessions.
    pub fn keeps_sessions_in_engine_tree(self) -> bool {
        self.kept_rejoin_standing().is_some()
    }

    /// The measured boundary and hands, paired with the shape for rejoining a kept root.
    pub const fn kept_rejoin_standing(
        self,
    ) -> Option<((&'static str, &'static str), &'static str)> {
        crate::native_controls::descriptor::of(self).kept_rejoin_standing
    }

    /// Whether this harness serves only offices admitted to the provisional tier.
    pub fn requires_provisional_office(self) -> bool {
        crate::native_controls::descriptor::of(self).requires_provisional_office
    }

    /// Driver argument flag that carries the adapter's declared binary, if any.
    pub fn binary_flag(self) -> Option<&'static str> {
        crate::native_controls::descriptor::of(self).binary_flag
    }

    /// Driver input key carrying the login-lock deadline in Unix milliseconds, if any.
    pub fn lock_deadline_key(self) -> Option<&'static str> {
        crate::native_controls::descriptor::of(self).lock_deadline_key
    }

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
