//! A drive's final state and best-effort journal and exhibit references.

use super::{Engine, RunState};

#[derive(Debug)]
pub struct DriveEnd {
    pub state: RunState,
    /// The best-effort acts at a conclusion that fell short — an anchor
    /// or keep-ref gap, one line each. Never fatal; the caller reports
    /// them, because the engine writes to no stream of its own.
    pub gaps: Vec<String>,
}

impl DriveEnd {
    pub(super) fn anchored(engine: &Engine, state: RunState) -> Self {
        // Best-effort tamper-evidence: anchor the journal head
        // in refs/forge/<run>. Gaps are reported, never fatal
        // (the referee-era anchor-gap lore).
        let mut gaps = Vec::new();
        let hb = engine.hands_boundary();
        if let Err(e) =
            crate::anchor::anchor_in_store(&engine.store, &engine.repo, &engine.run_id, hb)
        {
            gaps.push(format!("anchor gap for {}: {e}", engine.run_id));
        }
        // And the exhibits the journal cites, kept
        // reachable past the branch delete and the gc
        // that follow a landing (decision 0028). Same
        // shape of act as the anchor: derived entirely
        // from the journal, writing refs and never
        // branches, so it crosses into no authority the
        // operator keeps. Best-effort in the same way —
        // a ref-planting gap is reported, never fatal.
        gaps.extend(crate::keep_refs::plant_or_report_in_store(
            &engine.store,
            &engine.repo,
            &engine.run_id,
            hb,
        ));
        Self { state, gaps }
    }
}
