//! Shared synthetic bundle fixture helpers for engine unit tests.

use std::collections::BTreeMap;
use std::path::Path;

use brokkr_core::realms::Boundary;
use brokkr_store::ports::{
    DynJournal, EventLog, FsEventLog, SqliteCoordinationStore, SqliteProjectionStore,
};
use serde_json::json;

use super::{machine, single_body};
use crate::bundle::{Bundle, Limits, Seat, SeatBody, ENGINE_VERSION};

pub(in crate::engine) fn bundle(dir: &Path, body: SeatBody) -> Bundle {
    let mut seats = BTreeMap::new();
    seats.insert(
        "work".into(),
        Seat {
            gate: crate::bundle::GateAssessment::ContainsWork(crate::bundle::WorkSite::seat()),
            results: vec!["complete".into()],
            // An attempt's bound is also its admission's, within the
            // engine's 30-second startup deadline; a two-second fixture
            // bound let admission expire under full-suite parallel load
            // before any scripted driver ran (#1319, #1088).
            limits: Limits {
                max_attempts: 2,
                timeout_seconds: 30,
            },
            inputs: vec!["fixes_applied".into()],
            secrets: Vec::new(),
            body,
            gate_read: None,
        },
    );
    for (phase, result) in [("review", "clean"), ("ship", "shipped")] {
        seats.insert(
            phase.into(),
            Seat {
                gate: crate::bundle::GateAssessment::ContainsWork(crate::bundle::WorkSite::seat()),
                results: vec![result.into()],
                limits: Limits::default(),
                inputs: Vec::new(),
                secrets: Vec::new(),
                body: single_body(vec!["missing-driver".into()]),
                gate_read: None,
            },
        );
    }
    Bundle {
        dialect_prompts: Default::default(),
        approvals: Default::default(),
        declared_kinds: Default::default(),
        name: "test".into(),
        description: String::new(),
        cost: String::new(),
        dir: dir.to_path_buf(),
        roots: vec![dir.to_path_buf()],
        origins: Vec::new(),
        boundary: Boundary::Namespace,
        executable: crate::argv::tests::ENGINE.clone(),
        chain: Vec::new(),
        folder: None,
        machine: machine(),
        seats,
        manifest: json!({"engine":ENGINE_VERSION, "event_schema":1, "database_schema":1,
            "driver_protocol":1, "bundle_name":"test", "files":{"bundle.json":"a".repeat(64)}}),
        protected_phase: "review".into(),
        protected_phases: vec!["review".into()],
        container_profile: None,
        outline: brokkr_core::chain::RecipeOutline::default(),
        chain_state: crate::bundle::chain::ChainState::default(),
        crew_record: None,
        hands: BTreeMap::new(),
        inline_resume: BTreeMap::new(),
        sites: Default::default(),
        charters: Default::default(),
    }
}

/// Test-only: register a site's hands in both the canonical family table
/// and its `hands` projection, as the compiler does. The engine's marker
/// composition reads the table, its boundary readers the projection.
pub(in crate::engine) fn set_site_hands(
    bundle: &mut Bundle,
    label: &str,
    spec: brokkr_hands::hands::HandsSpec,
) {
    bundle.hands.insert(label.into(), spec.clone());
    bundle.sites.insert(
        label.into(),
        crate::bundle::SiteFacts {
            hands: crate::bundle::HandsState::Hands(spec),
            ..Default::default()
        },
    );
}

/// Test-only: a journal over `log` with its projection and coordination
/// stores beside it under `root`, as an `fs:` journal lays them out.
pub(in crate::engine) fn journal_over(root: &Path, log: Box<dyn EventLog + Send>) -> DynJournal {
    let projections = SqliteProjectionStore::open(root.join("index.db")).unwrap();
    let coordination = SqliteCoordinationStore::open(root.join("queue.db")).unwrap();
    DynJournal::new(log, Box::new(projections), Box::new(coordination)).unwrap()
}

/// Test-only: an `fs:` journal under `root`.
pub(in crate::engine) fn fs_journal(root: &Path) -> DynJournal {
    std::fs::create_dir_all(root).unwrap();
    journal_over(root, Box::new(FsEventLog::open(root.join("runs")).unwrap()))
}
