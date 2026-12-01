//! The journal rows plain `inspect`'s verdicts block reads, and the line
//! that says where it left rows unread.

use brokkr_store::{Store, StoreError};

/// The journal rows plain `inspect`'s verdicts block reads at most, ending
/// at its frame's head (decision 0089 ruling 9, #1212): the frame reads
/// the run's trail and no checkpoint, so the verdicts its checkpoints
/// hold are read from this many of the newest rows alone.
pub(super) const VERDICT_ROWS: u64 = 1_000;

/// The rows a verdicts block reads, and how many of the run's rows up to
/// the frame's head it left unread for verdicts.
#[derive(Debug)]
pub(super) struct VerdictRows {
    pub(super) events: Vec<brokkr_core::EventEnvelope>,
    pub(super) unread: u64,
}

impl VerdictRows {
    /// Every row of `events`, none left unread.
    pub(super) fn whole(events: Vec<brokkr_core::EventEnvelope>) -> Self {
        VerdictRows { events, unread: 0 }
    }

    /// The verdicts `block` paints, and where rows were left unread, the
    /// one line that says how many of the `head` rows were not read and
    /// which verbs read the run whole, so a cut is never silent.
    pub(super) fn with_its_cut(&self, block: String, head: u64) -> String {
        if self.unread == 0 {
            return block;
        }
        let read = head - self.unread;
        let line = format!(
            "  … runs inspect read the newest {read} of the run's {head} journal rows for \
             verdicts; the first {} were not read, and `runs inspect --phase <phase>` or \
             `--seat <seat>` reads the run whole\n",
            self.unread
        );
        match block.is_empty() {
            true => format!("\nverdicts\n{line}"),
            false => format!("{block}{line}"),
        }
    }
}

/// The rows of `run` plain `inspect`'s verdicts block reads, through
/// `head` and never past it: `trail`, the frame's read, beside the engine's
/// own markers among the newest [`VERDICT_ROWS`], the only checkpoints that
/// hold a verdict or a member's mark, read by key, and beside the
/// member markers of an attempt whose verdict is inside that window,
/// read by key even where the window's cut dropped them. A journal whose
/// event index is not read is read whole, as the frame reads it (decision
/// 0089 ruling 8). The view alone decides which of these rows shows
/// ([`brokkr_view::gate_records_within`]) and which attempts a marker is
/// read for ([`brokkr_view::verdict_attempts_within`]); this reads what it
/// may need. Each checkpoint is read after the frame's opening verified
/// the chain (ruling 5).
pub(super) fn verdict_rows(
    store: &Store,
    run: &str,
    head: u64,
    trail: Vec<brokkr_core::EventEnvelope>,
) -> Result<VerdictRows, StoreError> {
    let cut = head.saturating_sub(VERDICT_ROWS);
    if !store.reads_index()? {
        return Ok(VerdictRows::whole(store.load(run)?));
    }
    let mut rows: std::collections::BTreeMap<u64, brokkr_core::EventEnvelope> =
        trail.into_iter().map(|event| (event.seq, event)).collect();
    for event in store.envelopes_of_engine_markers(run, cut + 1, head)? {
        rows.insert(event.seq, event);
    }
    // A window's every marker is already read, its members' included; only
    // a cut can leave a verdict's marker behind it.
    if cut > 0 {
        let window: Vec<&brokkr_core::EventEnvelope> = rows.values().collect();
        let attempts = brokkr_view::verdict_attempts_within(&window, cut);
        let named: Vec<&str> = attempts.iter().map(String::as_str).collect();
        for event in store.envelopes_of_member_markers(run, &named, head)? {
            rows.insert(event.seq, event);
        }
    }
    Ok(VerdictRows {
        events: rows.into_values().collect(),
        unread: cut,
    })
}
