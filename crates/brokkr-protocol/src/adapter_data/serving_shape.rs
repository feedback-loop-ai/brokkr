//! The serving command shapes, moved out of `adapters.rs` unchanged so it
//! stays inside its measured ceiling as Antigravity's shape joins (#1200).

/// The serving command shapes the built-in drivers spawn, one per builder
/// the drivers' `serving_command` calls and Qoder's and Agy's, each composed
/// whole in its driver's one home (#1178, #1200). LaneTally is served
/// Claude's. `exec` and an opaque driver have none
/// ([`crate::native_controls::grammar::grammar`] models no grammar of
/// theirs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServingShape {
    Claude,
    Codex,
    Dsh,
    Qoder,
    Opencode,
    Agy,
    Pi,
    Grok,
    Muse,
    Vibe,
}

impl ServingShape {
    pub fn of(harness: &str) -> Option<ServingShape> {
        crate::native_controls::descriptor::by_name(harness)?.serving_shape
    }
}
