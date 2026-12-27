//! Admission and live observation of the exact root named by a DSH launch.

use super::*;
use dsh_native::{file_identity, DshSequence, FileIdentity};

/// Which reading of the stream-json child an observation sits behind. The
/// watcher treats a line it could not decode differently on either side of
/// the init event, so the kind travels with the observation it produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DshStreamLine {
    /// A line that decoded as JSON, init event or not.
    Event,
    /// A line that is not JSON.
    Malformed,
    /// A line the reader could not return at all (non-UTF-8 stdout).
    Unreadable,
    /// A poll between stdout lines (430s4a3 M2).
    Idle,
    /// The final settle, including a clean child exit.
    End,
    /// The child ended unsuccessfully on its own.
    FailedExit,
    /// The probe stopped the child at its first answer.
    ProbeStopped,
}

impl DshStreamLine {
    fn ended(self) -> bool {
        matches!(self, Self::End | Self::FailedExit | Self::ProbeStopped)
    }
}

/// Where one observation left the confirmation (design D7's state table).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DshDisposition {
    /// A cold launch: no offer, so nothing to confirm or to contradict.
    Cold,
    /// Readable, consistent evidence that is not yet all four facts.
    Pending,
    /// Permanently refused: this invocation can no longer confirm.
    Refused,
    /// The child named a different root.
    Mismatched,
    /// All four facts agreed and the hold released.
    Confirmed,
}

/// One COMPLETED production observation: the exact census and boundary the
/// watcher consumed, and the disposition it reached from them. The
/// invocation's observer is handed it only after the decision and every
/// read of that snapshot are done, on every outcome, so a child that waits
/// on the observer cannot repair a store the watcher is still reading. A
/// reading the watcher did not take — it had already settled, or the line
/// itself refused — reports no census.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DshObservation {
    pub(super) line: DshStreamLine,
    #[cfg(test)]
    pub(super) census: Option<Vec<(String, std::path::PathBuf)>>,
    pub(super) last_seq: Option<u64>,
    pub(super) disposition: DshDisposition,
}

/// What the store the plan settled on held BEFORE the child spawned. It is
/// read once and never refreshed: a later census cannot supply history the
/// launch did not start with, and never becomes a new baseline.
struct DshBaseline {
    /// The boundary the prior depth-zero header produced (fact 1).
    first_seq: u64,
    /// The canonical address and inode of the ONE header that named the offer.
    offered_file: FileIdentity,
    /// Every admitted `(header id, canonical file)` occurrence, repeated
    /// ids and repeated addresses included.
    entries: DshCensus,
}

/// The launch-root confirmation a DSH rejoin has to pass before ANYTHING
/// about its session is published (task 8.8(d), Pass C; design D6/D7).
///
/// The plugin's `session_id` is request-derived: it is the value this
/// driver asked for, echoed back, so by itself it confirms nothing. Four
/// mechanically observable facts have to agree before the hold releases:
///
/// 1. a valid prior depth-zero header retained at the resolved locator for
///    the offered id — read BEFORE the spawn (it is what produced
///    `first_seq`) and required to still be exactly one header, at that
///    same address;
/// 2. the pinned plugin's post-`await agents.resume` init event, read from
///    the stream-json child, naming that same root;
/// 3. no fresh depth-zero storage entry in the retained store — an entry
///    the store did not hold before the spawn is the plugin opening a NEW
///    session instead of rejoining the offered one. Entries are counted by
///    `(header id, canonical file)` occurrence and never by distinct id: a
///    second `session-9` at a new address is a new session, whatever it
///    calls itself;
/// 4. new sequence activity past the recorded `firstSeq` in that same
///    root.
///
/// Same-root nonce continuity is 10.7's probe-only model-recall device
/// (design D6): it is never planted in a prompt and never read here.
///
/// Confirmation is a LATCH, not a predicate that may be asked again until
/// it answers yes. Evidence that is readable and consistent but incomplete
/// waits. Evidence that contradicts the offered root — or a required
/// reading that could not be taken — refuses the invocation for good, on
/// either side of the init event: no later store, init event, clean exit
/// or delivered result file reopens it.
///
/// Until all four agree this publishes nothing at all — no transcript
/// locator, no launch row, no `root_session` AND no folded work row — so
/// a missing or different root followed by a clean exit, or by an
/// otherwise valid delivered result file, stays failed or indeterminate
/// under D7 and authorizes no cold replacement by itself.
///
/// The work row is the half the ordering turns on. The fold reads the
/// retained store, which the child is writing as the stream is read, so
/// leaving it ungated would let a child drain its work into the journal
/// while the hold was still closed and then emit the init event behind
/// it — publishing the locator and launch row AFTER their own work rows,
/// and returning a confirmed rejoin built on work that was never
/// confirmed. `may_fold` withholds the fold until the hold releases.
pub(super) struct DshRootWatch {
    /// The exact root this launch was built to rejoin. `None` is a cold
    /// launch, which has no offer to confirm and publishes as it always
    /// did.
    offered: Option<String>,
    /// The retained root the plan settled on, and the only store this
    /// confirmation reads.
    root: std::path::PathBuf,
    /// The stored transcript filename this watch censuses (`session.v4.jsonl`
    /// for native `0.2.2-rc.5`, `session.v3.jsonl` for legacy plugin).
    transcript_name: &'static str,
    /// The selected transcript of a fresh native session, checked at exit.
    pub(super) cold_file: Option<std::path::PathBuf>,
    /// The pre-spawn store. Its absence beside an offer — no boundary, a
    /// store this driver could not census, or anything but exactly one
    /// header naming the offer — is missing fact 1, which no later reading
    /// can supply: that launch is refused before it spawns.
    baseline: Option<DshBaseline>,
    /// The locator row, held until confirmation on a rejoin.
    locator: String,
    transcript: Transcript,
    /// The session id the child's init or session event named, keeping raw
    /// identity separate from its masked display spelling (decision 0114).
    pub(super) named_offer: Option<CapturedId>,
    /// Latched once the outcome is settled: a confirmation publishes once,
    /// and a refusal or a mismatch is not revisited by a later reading.
    /// Nothing clears it.
    pub(super) settled: bool,
    /// The hold has released and the confirmed root remains valid.
    /// A rejoin folds its transcript only while this is true.
    released: bool,
    /// Whether the settled outcome is the hold's mismatch, which keeps its
    /// own terminal reason.
    pub(super) mismatched: bool,
}

impl DshRootWatch {
    /// Open the watch over a settled launch, censusing the retained store
    /// BEFORE the child can touch it. A census is taken only where there
    /// is an offer to confirm; a cold launch reads nothing.
    pub(super) fn new(launch: &DshLaunch, transcript: Transcript) -> DshRootWatch {
        let transcript_name = dsh_native::stream_transcript_name(launch.stream_mode);
        let native = transcript_name == DSH_TRANSCRIPT_V4;
        let offered = launch
            .stream_mode
            .is_some()
            .then(|| launch.rejoining.clone())
            .flatten();
        let baseline = offered.as_deref().and_then(|offered| {
            let first_seq = launch.first_seq?;
            let entries = dsh_depth_zero_sessions_for(&launch.root, transcript_name).ok()?;
            let path = dsh_baseline_header(&entries, offered, transcript_name).ok()?;
            let offered_file = file_identity(path).ok()?;
            if native && launch.engine_file.as_ref() != Some(&offered_file) {
                return None;
            }
            if offered_file.last_seq() != Some(first_seq) {
                return None;
            }
            Some(DshBaseline {
                first_seq,
                offered_file,
                entries,
            })
        });
        let mut watch = DshRootWatch {
            offered,
            root: launch.root.clone(),
            transcript_name,
            cold_file: None,
            baseline,
            locator: launch.locator.clone(),
            transcript,
            named_offer: None,
            settled: false,
            released: false,
            mismatched: false,
        };
        if watch.confirming() && watch.baseline.is_none() {
            watch.refuse();
        }
        watch
    }

    /// Whether this launch is holding its locator and launch rows for a
    /// confirmation. A cold launch is not, and publishes before the spawn
    /// exactly as it always has.
    pub(super) fn confirming(&self) -> bool {
        self.offered.is_some()
    }

    /// Whether the retained transcript may be folded into the journal yet.
    /// A cold launch always may. A rejoin may only once its confirmation
    /// released the hold: work published before that would name a session
    /// this driver has not established it is in, and would reach the
    /// journal ahead of the locator and launch rows D7 orders in front of
    /// it.
    pub(super) fn may_fold(&self) -> bool {
        !self.confirming() || self.released
    }

    pub(super) fn confirmed_file(&self) -> Option<&std::path::Path> {
        self.baseline
            .as_ref()
            .map_or(self.cold_file.as_deref(), |b| {
                Some(b.offered_file.canonical.as_path())
            })
    }

    pub(super) fn native(&self) -> bool {
        self.transcript_name == DSH_TRANSCRIPT_V4
    }

    pub(super) fn confirmed_session_id(&self) -> Option<&Ident> {
        self.named_offer.as_ref().map(|named| &named.ident)
    }

    /// Finalize a native cold root once all session directories have flushed.
    fn settle_cold_native(
        &mut self,
        line: DshStreamLine,
        hold: &mut LaunchHold,
        emit: &mut impl FnMut(&Emitted),
    ) {
        let Some(named) = self.named_offer.as_ref().filter(|_| !self.mismatched) else {
            return;
        };
        match dsh_depth_zero_sessions_for(&self.root, self.transcript_name).as_deref() {
            Ok([(stored, file)]) if stored.ident == named.ident => {
                hold.confirm(&named.ident, &named.display, emit);
                self.cold_file = Some(file.clone());
            }
            // An unsuccessful child can die before creating or flushing the
            // session header. Without a competing root, its exit speaks for it.
            Ok([]) | Err(_) if line == DshStreamLine::FailedExit => {}
            Ok(_) | Err(_) => self.mismatched = true,
        }
    }

    /// The ONE absorbing refusal: settled, never released. The hold keeps
    /// no outcome, so the attempt ends `Unconfirmed` — no locator, no
    /// launch row, no `root_session`, and no cold replacement authorized.
    /// Every contradiction and every required reading that could not be
    /// taken arrives here, and nothing leaves.
    pub(super) fn refuse(&mut self) {
        self.settled = true;
    }

    /// Where the confirmation stands, for the observation that reports it.
    fn disposition(&self) -> DshDisposition {
        match (self.confirming(), self.settled, self.released) {
            (false, ..) => DshDisposition::Cold,
            (true, false, _) => DshDisposition::Pending,
            (true, true, true) => DshDisposition::Confirmed,
            (true, true, false) if self.mismatched => DshDisposition::Mismatched,
            (true, true, false) => DshDisposition::Refused,
        }
    }

    /// Publish the retained locator row, and hand the launch hold the
    /// exact address it recorded. DSH is the one built-in provider whose
    /// session identifier is not its own locator: a root is rejoinable
    /// only through the retained directory it was opened in, so the
    /// launch row that confirms the root carries that address on the same
    /// row (design D6).
    pub(super) fn record_locator(
        &mut self,
        hold: &mut LaunchHold,
        session_meta: &mut Map<String, Value>,
        emit: &mut impl FnMut(&Emitted),
    ) {
        let locator = self.locator.clone();
        let address = self
            .transcript
            .record(Locator::Retained(&locator), session_meta, emit);
        hold.address(address);
    }

    /// The child named a session. A DIFFERENT one settles at once —
    /// there is nothing left to wait for and nothing to publish, and the
    /// hold latches the mismatch — while the offered one still has to
    /// survive the retained-store reads below. A contradictory name
    /// after confirmation retracts the warm root and preserves its ID
    /// in the metadata. An earlier refusal keeps its disposition.
    /// For a native cold launch the first name owns the session metadata;
    /// a conflicting event excludes the root and leaves that name intact.
    pub(super) fn named(
        &mut self,
        id: &Ident,
        display: &str,
        hold: &mut LaunchHold,
        emit: &mut impl FnMut(&Emitted),
    ) -> bool {
        if self.native() && !self.confirming() {
            let first = self.named_offer.get_or_insert_with(|| CapturedId {
                ident: id.clone(),
                display: display.to_owned(),
            });
            self.mismatched |= &first.ident != id;
            return !self.mismatched;
        }
        if self.settled {
            let contradicts_offer = self
                .offered
                .as_deref()
                .is_some_and(|offered| !id.is_offered(offered));
            if self.released && contradicts_offer {
                self.invalidate_rejoin(hold, emit);
            }
            return !contradicts_offer && !self.mismatched;
        }
        if self
            .offered
            .as_deref()
            .is_some_and(|offered| id.is_offered(offered))
        {
            self.named_offer = Some(CapturedId {
                ident: id.clone(),
                display: display.to_owned(),
            });
        } else {
            self.mismatched = hold.confirm(id, display, emit) == Confirmation::Mismatch;
            self.settled = true;
        }
        true
    }

    /// Retract a released root and close its transcript fold together.
    fn invalidate_rejoin(&mut self, hold: &mut LaunchHold, emit: &mut impl FnMut(&Emitted)) {
        self.released = false;
        self.mismatched = true;
        hold.invalidate_rejoin(emit);
    }

    /// One stream line the driver could not decode, or could not read at
    /// all.
    ///
    /// Before the init event such a line is output this driver could not
    /// read ahead of the confirmation. It may have been anything, and an
    /// unread line is never a satisfied one: it refuses, whether or not
    /// the store has visibly moved, because a store that has not moved YET
    /// says nothing about what the child does behind the line. A line the
    /// reader could not return at all refuses on either side of the init
    /// event — the stream ends there, and the settle behind the child's
    /// exit must not rescue what was never read. After the init event a
    /// malformed line is noise that supplies no fact, and the settle
    /// behind it still reads the store.
    ///
    /// A cold launch has no offer to contradict and keeps its noise
    /// handling exactly as it was.
    pub(super) fn unread(&mut self, line: DshStreamLine) {
        if self.settled || !self.confirming() {
            return;
        }
        if line == DshStreamLine::Unreadable || self.named_offer.is_none() {
            self.refuse();
        }
    }

    /// Take one required-store observation, and release the hold if — and
    /// only if — all four facts agree. Called before every transcript
    /// drain, so the locator and launch rows reach the journal ahead of
    /// the first work row (design D7's order). The observer is told what
    /// the reading consumed once it is complete, on every outcome.
    pub(super) fn settle(
        &mut self,
        line: DshStreamLine,
        hold: &mut LaunchHold,
        session_meta: &mut Map<String, Value>,
        emit: &mut impl FnMut(&Emitted),
        observer: &mut impl FnMut(&DshObservation),
    ) {
        let mut observation = DshObservation {
            line,
            #[cfg(test)]
            census: None,
            last_seq: None,
            disposition: self.disposition(),
        };
        match (&self.offered, &self.baseline) {
            (Some(offered), Some(baseline)) if !self.settled => {
                let offered = offered.clone();
                let reading = dsh_read_offered_store(
                    &self.root,
                    self.transcript_name,
                    &offered,
                    baseline,
                    self.named_offer.is_some(),
                    &mut observation,
                );
                match reading {
                    DshDisposition::Pending => {}
                    DshDisposition::Confirmed => {
                        self.settled = true;
                        self.released = true;
                        self.record_locator(hold, session_meta, emit);
                        let named = self
                            .named_offer
                            .as_ref()
                            .expect("a confirmed dsh store has a matching init");
                        hold.confirm(&named.ident, &named.display, emit);
                    }
                    DshDisposition::Cold | DshDisposition::Refused | DshDisposition::Mismatched => {
                        self.refuse();
                    }
                }
                observation.disposition = self.disposition();
            }
            (Some(offered), Some(baseline)) if self.released && line.ended() => {
                let reading = dsh_read_offered_store(
                    &self.root,
                    self.transcript_name,
                    offered,
                    baseline,
                    true,
                    &mut observation,
                );
                if reading != DshDisposition::Confirmed {
                    self.invalidate_rejoin(hold, emit);
                }
                observation.disposition = self.disposition();
            }
            (None, _) if self.native() && line.ended() => {
                self.settle_cold_native(line, hold, emit);
            }
            _ => {}
        }
        observer(&observation);
    }
}

/// The one required-store rule, on either side of the init event and during
/// post-confirmation containment checks.
fn dsh_read_offered_store(
    root: &Path,
    transcript_name: &str,
    offered: &str,
    baseline: &DshBaseline,
    named_the_offer: bool,
    observation: &mut DshObservation,
) -> DshDisposition {
    let Ok(sessions) = dsh_depth_zero_sessions_for(root, transcript_name) else {
        return DshDisposition::Refused;
    };
    #[cfg(test)]
    {
        observation.census = Some(super::tests::dsh_census_display(&sessions));
    }
    if !dsh_offered_census_holds(&sessions, offered, baseline) {
        return DshDisposition::Refused;
    }
    let native = transcript_name == DSH_TRANSCRIPT_V4;
    let live_native = native && !observation.line.ended();
    let last = match baseline.offered_file.sequence() {
        Some(DshSequence::Complete(last)) => last,
        Some(DshSequence::Partial(last)) if live_native && last >= baseline.first_seq => {
            return DshDisposition::Pending;
        }
        // A deliberately stopped native probe may leave one unfinished
        // append. The census, identity and all complete rows still bind.
        Some(DshSequence::Partial(last))
            if native && observation.line == DshStreamLine::ProbeStopped =>
        {
            last
        }
        Some(DshSequence::Partial(_)) | None => return DshDisposition::Refused,
    };
    observation.last_seq = Some(last);
    if last < baseline.first_seq {
        return DshDisposition::Refused;
    }
    dsh_offer_ruling(last > baseline.first_seq, named_the_offer, live_native)
}

/// The census half of the required-store rule: exactly one depth-zero
/// header names the offer, it is the very file the baseline admitted, and
/// no session stands beside the ones the baseline held.
fn dsh_offered_census_holds(sessions: &DshCensus, offered: &str, baseline: &DshBaseline) -> bool {
    let Ok(file) = dsh_only_header(sessions, offered) else {
        return false;
    };
    file_identity(file).ok().as_ref() == Some(&baseline.offered_file)
        && dsh_census_within(sessions, &baseline.entries)
}

/// The ruling on an offered file whose census holds and whose sequence
/// did not fall below the baseline: whether it moved past the baseline,
/// and whether the harness named the offer.
fn dsh_offer_ruling(advanced: bool, named_the_offer: bool, live_native: bool) -> DshDisposition {
    match (advanced, named_the_offer) {
        (false, _) => DshDisposition::Pending,
        (true, true) => DshDisposition::Confirmed,
        (true, false) if live_native => DshDisposition::Pending,
        (true, false) => DshDisposition::Refused,
    }
}

/// Native admission and the pre-spawn watch agree on the same baseline:
/// one depth-zero root in the whole census. Legacy permits other root IDs.
pub(super) fn dsh_baseline_header<'a>(
    census: &'a DshCensus,
    id: &str,
    transcript_name: &str,
) -> Result<&'a PathBuf, DshStoreError> {
    if transcript_name == DSH_TRANSCRIPT_V4 && census.len() > 1 {
        return Err(DshStoreError::MultipleNativeRoots);
    }
    dsh_only_header(census, id)
}

/// The address of the only header in a census that names `id`.
fn dsh_only_header<'a>(census: &'a DshCensus, id: &str) -> Result<&'a PathBuf, DshStoreError> {
    let mut named = census
        .iter()
        .filter(|(header, _)| header.ident.is_offered(id));
    let (_, file) = named.next().ok_or(DshStoreError::NoOfferedHeader)?;
    if named.next().is_some() {
        return Err(DshStoreError::AmbiguousOfferedHeader);
    }
    Ok(file)
}

/// Sub-multiset containment: every `(header id, canonical file)` occurrence in
/// `current` consumes one occurrence of its own in `baseline`.
fn dsh_census_within(current: &DshCensus, baseline: &DshCensus) -> bool {
    let mut unspent: Vec<_> = baseline.iter().collect();
    current.iter().all(|(current, file)| {
        let held = unspent
            .iter()
            .position(|(stored, path)| (&stored.ident, path) == (&current.ident, file));
        held.map(|at| unspent.swap_remove(at)).is_some()
    })
}
