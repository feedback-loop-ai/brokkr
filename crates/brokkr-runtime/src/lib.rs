//! Durable runtime: bundles, the engine loop, recovery, and operator
//! commands. Decision authority stays in brokkr-core's evaluator; this
//! crate only performs journaled effects around it.

#![forbid(unsafe_code)]

pub mod admission;
pub mod agents;
pub mod anchor;
pub mod argv;
pub mod boundary;
pub mod container;
#[macro_use]
pub mod bundle;
pub mod capabilities;
pub mod dialect;
pub mod dispatch;
pub mod engine;
pub mod keep_refs;
pub mod launch;
mod lock_file;
mod lock_identity;
mod phase_name;
pub mod places;
pub mod realms;
mod run_lock;
pub(crate) mod snapshot;
pub mod sweep;
pub mod worktree;

pub use agents::{
    report as report_agent, resolve as resolve_agent, resolve_route, Adapters, Availability,
    Candidate, EgressClass, HarnessHands, Library, LibraryError, Presence, ResolveError,
    ResultDoor, TrustTier,
};
pub use anchor::{anchor, verify as verify_anchor, AnchorError};
pub use bundle::compose::Ancestor;
pub use bundle::{
    Aggregate, ApprovalCompileError, Bundle, CompileError, Invocation, PanelMember, Seat, SeatBody,
    SeatClass, SequenceStep, StepBody, ENGINE_VERSION,
};
pub use engine::{
    apply_fenced_operator_command, conclude, conclude_in_journal, git_head, named_cause,
    operator_approve, operator_classify, operator_classify_in_journal, operator_command,
    operator_command_in_journal, operator_reject, operator_repair, operator_repair_in_journal,
    operator_settle, operator_stop, operator_stop_in_journal, operator_supersede,
    operator_supersede_in_journal, ApprovalOpRefusal, ApproveAsk, CarryRefusal, Cause,
    CauseRefusal, CitedStore, CommandWord, ConcludeRefusal, DriveEnd, Engine, EngineError,
    EngineStore, FencedCommand, FencedCommandOutcome, Flag, Live, MemberRetryOutcome, Named,
    RejectAsk, Repair, Settle, SettleRefusal, Supersede, UnprovenWhy, Verb,
};
pub use keep_refs::{
    delete as delete_keep_refs, list as list_keep_refs, plant as plant_keep_refs, plant_or_report,
    KeepRefsError, Planted,
};
pub use realms::{World, WorldError};
pub use run_lock::{Holder, RunLockError};

// The workspace's shared test support (#357).
#[cfg(test)]
#[path = "../../../tests/support/child.rs"]
mod child;
#[cfg(test)]
#[path = "../../../tests/support/citation_token.rs"]
mod citation_token;
#[cfg(test)]
#[path = "../../../tests/support/contract_lifecycle.rs"]
mod contract_lifecycle;
#[cfg(test)]
#[path = "../../../tests/support/dispatch.rs"]
mod dispatch_fixture;
#[cfg(test)]
#[path = "../../../tests/support/dsh_adapter.rs"]
mod dsh_adapter;
#[cfg(test)]
#[path = "../../../tests/support/env_guard.rs"]
mod env_guard;
#[cfg(test)]
#[path = "../../../tests/support/envelope.rs"]
mod envelope_builder;
#[cfg(test)]
#[path = "bundle/gate_read/invocation_tests.rs"]
mod gate_read_invocation_fixture;
#[cfg(test)]
#[path = "../../../tests/support/journal_alias.rs"]
mod journal_alias;
#[cfg(test)]
#[path = "../../../tests/support/late.rs"]
mod late;
#[cfg(test)]
#[path = "../../../tests/support/reaped.rs"]
mod reaped;
#[cfg(test)]
#[path = "../../../tests/support/run_state.rs"]
mod run_state;
#[cfg(test)]
#[path = "../../../tests/support/witness.rs"]
mod witness;

#[cfg(test)]
#[path = "../../../tests/support/entry_records.rs"]
mod entry_records;

/// Owner-only temporary directory on an ancestor chain that satisfies the agy
/// workspace-chain guard (#1217), even when `/tmp` is world-writable (`01777`).
#[cfg(all(test, unix))]
pub(crate) fn agy_safe_tempdir() -> tempfile::TempDir {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::PathBuf;

    let exe = std::env::current_exe().unwrap();
    let uid = std::fs::metadata(&exe).unwrap().uid();
    let base = [
        std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
        exe.parent().map(std::path::Path::to_path_buf),
        Some(std::env::temp_dir()),
    ]
    .into_iter()
    .flatten()
    .filter_map(|p| std::fs::canonicalize(p).ok())
    .find(|root| {
        root.ancestors().all(|dir| {
            std::fs::symlink_metadata(dir).is_ok_and(|m| {
                m.file_type().is_dir()
                    && (m.uid() == uid || m.uid() == 0)
                    && (m.mode() & 0o022 == 0)
            }) && !dir.join(".agents").exists()
        })
    })
    .expect("no operator-protected ancestor chain for agy test tempdir");
    let td = tempfile::tempdir_in(base).unwrap();
    std::fs::set_permissions(td.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    td
}
