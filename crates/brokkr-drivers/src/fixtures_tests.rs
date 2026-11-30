//! Fixtures the drivers' suites read, shared with the protocol's suites
//! through `tests/support/` so each has one home (decision 0129 slice 2B).

/// The DSH capability plan.
#[path = "../../../tests/support/dsh_plan.rs"]
pub(crate) mod dsh_plan;

/// The capability-grammar fixtures the final check's suite shares.
#[path = "../../../tests/support/native_fixtures.rs"]
pub(crate) mod native;

/// A seat's shell under dsh's credential scrub.
#[path = "../../../tests/support/seat_git_shell.rs"]
pub(crate) mod seat_git_shell;

/// The web row a DSH launch writes with both tools off.
pub(crate) const OFF_ROW: &str = "- id: tool-web\n  config:\n    fetch: false\n    search: false\n";
