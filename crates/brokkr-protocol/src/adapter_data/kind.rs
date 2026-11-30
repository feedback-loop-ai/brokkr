//! The built-in adapter kinds: `brokkr driver <word>`, one kind per word.

/// Define the kinds, their wire names, and the test inventory together.
macro_rules! adapter_kinds {
    ($($(#[$meta:meta])* $kind:ident => $name:literal),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum AdapterKind { $($(#[$meta])* $kind),+ }

        impl AdapterKind {
            pub fn parse(name: &str) -> Option<AdapterKind> {
                match name {
                    $($name => Some(Self::$kind),)+
                    _ => None,
                }
            }

            /// Every kind, for the suites that walk them.
            #[cfg(any(test, feature = "test-support"))]
            pub const ALL: &[Self] = &[$(Self::$kind),+];

            /// The word `brokkr driver <word>` names this kind by.
            pub fn command_name(self) -> &'static str {
                match self { $(Self::$kind => $name),+ }
            }
        }
    };
}

adapter_kinds! {
    Claude => "claude",
    Lanetally => "lanetally",
    Codex => "codex",
    Dsh => "dsh",
    /// Qoder CLI, a provisional harness at level 1 (#1178; decision 0075):
    /// unboxed, never a gate, and never resumed.
    Qoder => "qoder",
    /// Antigravity CLI, a provisional harness at level 1 (#1200; decision
    /// 0075): unboxed, never a gate, never resumed, under the engine's HOME.
    Agy => "agy",
    Exec => "exec",
}
