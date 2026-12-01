//! The CLI suites' one reading of whether a real box can be built here,
//! shared by the library's tests and the integration tests.

#[path = "../../../../tests/support/namespace.rs"]
mod probe;

pub(crate) use probe::namespace_probe;

/// A real namespace can be built here: bubblewrap answers, and this
/// process is not itself inside a box (`BROKKR_HANDS_BOX`), where a
/// box-building test skips explicitly rather than nesting. Nesting is
/// refused by the engine-owned marker, not by an accidental kernel policy
/// or namespace nesting limit (decision 0043).
pub(crate) fn can_create_namespace() -> bool {
    std::env::var_os(brokkr_hands::hands::HANDS_BOX_ENV).is_none() && namespace_probe("bwrap")
}
