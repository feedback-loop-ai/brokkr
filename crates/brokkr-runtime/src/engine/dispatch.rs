//! The dispatch of one requested effect: its rebuilt input checked against
//! the digest recorded at request time, the attempt planned from journaled
//! facts, started durably, provisioned, and its selected body run (#288).
//!
//! [`Engine::execute`] reads as that sequence, in order; the pieces it is
//! split into stand beside it here, in the order it reaches them.

use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, Instant};

use brokkr_core::envelope::EventType;
use brokkr_core::fold::RunState;
use brokkr_core::park::Park;
use brokkr_core::EventEnvelope;
use brokkr_hands::hands::HandsSpec;
use brokkr_protocol::native_controls::{Origin, SealedBroker};
use brokkr_protocol::process::DriverProcess;
use serde_json::{json, Value};
use uuid::Uuid;

use super::broker::fold::Begun;
use super::broker::{admission, observed, settlement, Held, Observed};
use super::carry::{CarryPlan, CarryRefusal};
use super::gate_read::{ActiveGateRead, GateReadRequest};
use super::panel::PanelAt;
use super::selection::ChainFailures;
use super::sequence::SequenceAt;
use super::{
    argv_for, arms_effect_gate_head, invocation_sites, phase_of, select_candidates, site_label,
    verify_record, Engine, EngineError, Selection, SiteSpawn,
};
use crate::bundle::{
    layer_drift, site_charter_text, Bundle, ExecutableBody, Invocation, Seat, SeatClass,
};
use deadline::RouteRefusal;

pub(super) mod deadline;
mod kill;
pub(super) use kill::{ProbeDeadline, SpawnDeadline, Unspawned};

/// Why a verify snapshot could not ready its attempt before the driver
/// started: the snapshot itself, or the private store's resync to it. Both
/// fail the attempt the same way, with the cause's own words.
#[derive(Debug, thiserror::Error)]
enum SnapshotSetup {
    #[error(transparent)]
    Snapshot(#[from] crate::snapshot::SnapshotError),
    #[error(transparent)]
    Resync(#[from] brokkr_hands::hands::StoreError),
}

/// One attempt of a requested effect, as [`Engine::execute`] names it
/// before anything spawns: the effect, the attempt, the seat and the case
/// its selector chose, the site label it is composed and marked under,
/// the selected body, and whether that body is a gate.
pub(super) struct Dispatch<'a> {
    pub(super) effect_id: &'a str,
    pub(super) attempt_id: &'a str,
    pub(super) seat_name: &'a str,
    pub(super) case: Option<&'a str>,
    pub(super) site_name: &'a str,
    pub(super) body: ExecutableBody<'a>,
    pub(super) gate: bool,
    pub(super) events: &'a [EventEnvelope],
}

/// How an attempt's provisioning is done: normally [`Engine::provision`],
/// and substitutable so a test can spend a share of the budget without a
/// real broker plan.
type Provision<'a> = dyn FnOnce(
        &mut Engine,
        [&str; 3],
        &mut Selection,
        (Instant, &mut Duration),
        Observed,
    ) -> Result<bool, EngineError>
    + 'a;

/// A launched site whose routes could not be established for a retry.
#[derive(Debug, thiserror::Error)]
#[error("refusing cooled retry at site '{site}': {reason}")]
struct RetryRefusal {
    site: String,
    #[source]
    reason: RouteRefusal,
}

/// The label a seat's attempt is composed under, and so its probe, its
/// carry's judgment and a cleanup refusal's match: the seat, or
/// `<seat>:<case>` where the selector chose a case (the one derivation,
/// decision 0071 ruling 5).
pub(super) fn site_name(seat: &str, case: Option<&str>) -> String {
    case.map_or_else(|| seat.to_owned(), |case| format!("{seat}:{case}"))
}

impl Engine {
    pub(super) fn execute(
        &mut self,
        events: &[EventEnvelope],
        state: &RunState,
        effect_id: &str,
        seat_name: &str,
    ) -> Result<(), EngineError> {
        self.execute_at(events, state, effect_id, seat_name, Instant::now())
    }

    /// [`Engine::execute`] with the instant the attempt began given, so a
    /// test can hold provisioning to a real share of the attempt's budget
    /// without sleeping through it first, and with provisioning itself
    /// substitutable (the house's closure seam) so that test can spend the
    /// share without a real broker plan.
    fn execute_at(
        &mut self,
        events: &[EventEnvelope],
        state: &RunState,
        effect_id: &str,
        seat_name: &str,
        began: Instant,
    ) -> Result<(), EngineError> {
        self.execute_with(
            events,
            state,
            effect_id,
            seat_name,
            began,
            Box::new(
                |engine: &mut Engine,
                 ids: [&str; 3],
                 selection: &mut Selection,
                 timed: (Instant, &mut Duration),
                 observed: Observed| {
                    engine.provision(ids, selection, timed, observed)
                },
            ),
        )
    }

    /// [`Engine::execute_at`] with `provision` given: the attempt's plans
    /// provisioned and its remaining budget written down, normally by
    /// [`Engine::provision`].
    fn execute_with(
        &mut self,
        events: &[EventEnvelope],
        state: &RunState,
        effect_id: &str,
        seat_name: &str,
        began: Instant,
        provision: Box<Provision<'_>>,
    ) -> Result<(), EngineError> {
        let failures = match ChainFailures::read(events, effect_id) {
            Ok(failures) => failures,
            Err(detail) => return self.park_unreadable(effect_id, detail),
        };
        let phase = phase_of(state, "effect without a phase")?;
        let requested_digest = requested_digest(events, effect_id)?;
        let Some((gate_read_plan, mut input)) =
            self.load_dispatched_input(events, state, &phase, effect_id, &requested_digest)?
        else {
            return Ok(());
        };

        // The journal is an execution resource, not part of the durable seat
        // request: equivalent --db spellings on resume must rebuild the same
        // input digest. Only the deterministic ship script receives it.
        self.attach_ship_journal(&phase, &mut input);

        let carry = match self.carry_selection(events, state, effect_id) {
            Ok(plan) => plan,
            Err(refusal) => return self.refuse_carry(effect_id, refusal),
        };
        let mut seat = self.bundle.seats[seat_name].clone();
        let strategy = state.strategy_for(&phase);
        if let Some(plan) = &carry {
            plan.narrow(&mut seat.body, strategy);
        }
        // `seat_input` above has already refused an unresolved selector
        // against this same folded state.
        let (body, selected_case) = seat
            .body
            .selected(strategy)
            .expect("seat input resolved the selector");
        let site_name = site_name(seat_name, selected_case);
        let attempt_id = Uuid::new_v4().to_string();
        let at = Dispatch {
            effect_id,
            attempt_id: &attempt_id,
            seat_name,
            case: selected_case,
            site_name: &site_name,
            body,
            gate: seat.body.selected_is_gate(strategy, seat.has_gate()),
            events,
        };
        let Some((selection, started)) = self.plan_attempt(&at, &mut input, carry, &failures)?
        else {
            return Ok(());
        };
        let protected = self.bundle.is_protected_phase(&phase);
        let snapshot_cfg = self.verify_snapshot_for(&phase);
        self.active_gate_read = gate_read_plan
            .as_ref()
            .map(|request| ActiveGateRead::from_plan(&request.plan));
        let Some((gate_effect, container_ro)) = self.start_dispatch(
            &at,
            &seat,
            (strategy, protected),
            (snapshot_cfg.is_some(), gate_read_plan.as_ref()),
            &selection,
            started,
        )?
        else {
            self.active_gate_read = None;
            return Ok(());
        };
        let deadline = deadline::Deadline::of(
            self.cooldown.host.as_deref(),
            &self.bundle.sites,
            at.site_name,
            &selection,
            seat.limits.timeout_seconds,
        );
        let ids = [effect_id, attempt_id.as_str(), site_name.as_str()];
        // U8a2a (CR2, MB3): the attempt's whole writer reach is reserved on
        // its worktree before anything of it is provisioned or spawns, and
        // released only once its owned processes are proven settled. Both
        // admission and provisioning decide on one observation of the host
        // and spend one startup deadline from here.
        let observed = observed();
        if !self.admit(
            ids,
            (body, at.gate),
            &selection,
            (began, deadline.bound()),
            &observed,
        )? {
            return Ok(());
        }
        let timed = (began, deadline);
        let ran = self.run_with_snapshot(
            (snapshot_cfg.as_ref(), &at),
            (gate_effect, protected, container_ro),
            input,
            timed,
            (observed, selection),
            provision,
        );
        self.settle(&attempt_id, ran)
    }

    fn attach_ship_journal(&self, phase: &str, input: &mut Value) {
        if let Some(journal) = self.ship_journal_path(phase) {
            input["context"]["journal"] = Value::String(journal.to_string_lossy().into_owned());
        }
    }

    fn verify_snapshot_for(&self, phase: &str) -> Option<crate::snapshot::SnapshotConfig> {
        if phase != crate::phase_name::VERIFY {
            return None;
        }
        crate::snapshot::verify_snapshot(&self.bundle).cloned()
    }

    fn run_with_snapshot(
        &mut self,
        (snapshot_cfg, at): (Option<&crate::snapshot::SnapshotConfig>, &Dispatch<'_>),
        (gate_effect, protected, container_ro): (bool, bool, bool),
        input: Value,
        timed: (Instant, deadline::Deadline),
        (observed, selection): (Observed, Selection),
        provision: Box<Provision<'_>>,
    ) -> Result<(), EngineError> {
        if let Some(cfg) = snapshot_cfg {
            if let Err(err) = self.snapshot_and_resync(cfg) {
                return self.record_attempt_setup_failure(at, &err.to_string());
            }
            self.arm_observation(&at.body, gate_effect, protected, container_ro);
            if let Err(refusal) = self.verify_armed_delta_head(super::heads::Span::Effect) {
                return self.abort_gate_read_ids(at.effect_id, at.attempt_id, &refusal.to_string());
            }
        }
        self.provisioned_body(at, input, timed, observed, selection, provision)
    }

    fn record_unready(
        &mut self,
        at: &Dispatch<'_>,
        err: &impl std::fmt::Display,
    ) -> Result<(), EngineError> {
        self.record_attempt_setup_failure(at, &err.to_string())
    }

    /// Commit the verify snapshot, then bring a staged private store up to
    /// the commit it made, inside the same directory identities admission
    /// sealed (decision 0139).
    fn snapshot_and_resync(
        &mut self,
        cfg: &crate::snapshot::SnapshotConfig,
    ) -> Result<(), SnapshotSetup> {
        crate::snapshot::run(&self.repo, cfg)?;
        let Some((scope, store)) = self.private_git.as_mut() else {
            return Ok(());
        };
        Ok(store.resync_from_host(scope)?)
    }

    pub(super) fn check_single_gate_private_head(
        &mut self,
        at: &Dispatch<'_>,
        run: &super::DriverRun,
    ) -> Result<bool, EngineError> {
        let super::DriverRun::Ran(report) = run else {
            return Ok(false);
        };
        if !self.judges_private_head(super::private_git::settled(&report.cleanup)) {
            return Ok(false);
        }
        self.usage.seat(at.attempt_id, run);
        self.stderr.active = Some(report.stderr.clone());
        let defect = self.private_head_defect(at.effect_id, at.attempt_id)?;
        self.stderr.active = None;
        Ok(defect)
    }

    fn record_attempt_setup_failure(
        &mut self,
        at: &Dispatch<'_>,
        error: &str,
    ) -> Result<(), EngineError> {
        self.spans.abandon();
        let payload = super::payloads::effect_failed(at.effect_id, at.attempt_id, error);
        let attempt = Some(at.attempt_id.to_string());
        self.append(EventType::EffectFailed, payload, attempt)
            .map(drop)
    }

    /// A retry is admitted over every route it launches, from the
    /// selection its launch runs (fix round 0106b1r15, R1). If a route
    /// cannot be established, park before arming or journaling the start.
    /// When the `verify` seat opts into deterministic snapshotting (#1571),
    /// preflight the repository root, active content filters, and in-progress
    /// Git state *before* arming the pre-attempt observation span so `git diff`
    /// never invokes an untrusted `clean` filter on a same-size edited file.
    fn prepare_dispatch_guard(
        &mut self,
        at: &Dispatch<'_>,
        seat: &Seat,
        strategy: Option<&str>,
    ) -> Result<Option<(bool, bool)>, EngineError> {
        let gate_effect = arms_effect_gate_head(&at.body, seat, strategy);
        let container_ro = match self.container_body_read_only(&at.body, at.site_name, gate_effect)
        {
            Ok(ro) => ro,
            Err(refusal) => {
                self.park(&Park::ruled(refusal.to_string()))?;
                return Ok(None);
            }
        };
        if let Err(err) = self.ensure_results_dir() {
            self.park(&Park::ruled(format!(
                "workspace scratch/results directory preparation failed: {err}"
            )))?;
            return Ok(None);
        }
        Ok(Some((gate_effect, container_ro)))
    }

    fn start_dispatch(
        &mut self,
        at: &Dispatch<'_>,
        seat: &Seat,
        (strategy, protected): (Option<&str>, bool),
        (snapshot_opted_in, gate_read): (bool, Option<&GateReadRequest>),
        selection: &Selection,
        started: Value,
    ) -> Result<Option<(bool, bool)>, EngineError> {
        let launched = match self.launch_routes(at, selection) {
            Ok(launched) => launched,
            Err(refusal) => {
                self.park(&Park::ruled(refusal.to_string()))?;
                return Ok(None);
            }
        };
        let Some((gate_effect, container_ro)) = self.prepare_dispatch_guard(at, seat, strategy)?
        else {
            return Ok(None);
        };
        let preflight_err = if snapshot_opted_in {
            crate::snapshot::preflight(&self.repo).err()
        } else {
            None
        };
        // The container baseline must include the engine's patch publication.
        // Arm the gate's Git span first so it can still refuse a stale patch.
        let defer_ro = container_ro && gate_read.is_some();
        if preflight_err.is_none() {
            // A crash between the durable start and spawn recovers the
            // attempt as indeterminate.
            self.arm_observation(&at.body, gate_effect, protected, container_ro && !defer_ro);
        }
        if !self.start_admitted(started, at.attempt_id, &launched)? {
            return Ok(None);
        }
        self.finish_admitted_dispatch(
            at,
            preflight_err,
            gate_read,
            (gate_effect, container_ro, defer_ro),
        )
    }

    fn finish_admitted_dispatch(
        &mut self,
        at: &Dispatch<'_>,
        preflight_err: Option<crate::snapshot::SnapshotError>,
        gate_read: Option<&GateReadRequest>,
        (gate_effect, container_ro, defer_ro): (bool, bool, bool),
    ) -> Result<Option<(bool, bool)>, EngineError> {
        if let Some(err) = preflight_err {
            self.record_unready(at, &err)?;
            return Ok(None);
        }
        if !self.prepare_gate_read_patch(at, gate_read)? {
            return Ok(None);
        }
        if defer_ro {
            self.arm_effect_container_ro();
        }
        Ok(Some((gate_effect, container_ro)))
    }

    /// Arm the effect's one observation source, and its covering when it
    /// has a gate. Every protected effect has exactly one observation
    /// source (decision 0109 ruling 7, fix round 0109a1r3): a sequence with
    /// a gate step observes through its gate steps' own spans, and any
    /// other protected effect, a sequence of work steps included, is a
    /// checked span of its own, whatever its class. Only a gate records
    /// `covered`: a sequence's gate steps from their own spans, an all-gate
    /// body from the effect's. Covering is armed only for an effect with a
    /// gate body or a gate step (fix round 0109a1r4, K3), so a work-only
    /// protected effect journals its `checked_head` and no `covered`.
    fn arm_observation(
        &mut self,
        body: &ExecutableBody<'_>,
        gate_effect: bool,
        protected: bool,
        container_ro: bool,
    ) {
        let gate_steps = matches!(body, ExecutableBody::Sequence { steps }
            if steps.iter().any(|step| step.class == SeatClass::Gate));
        self.begin_effect_span(
            gate_effect || (protected && !gate_steps),
            protected,
            container_ro,
        );
        self.covering =
            (gate_effect || gate_steps).then(|| super::verdict::Covering::of(protected));
        self.observe_active_gate_read_cleanliness();
    }

    /// The admitted attempt's plans provisioned by `provision` on the host
    /// as `observed`, and its body run on what provisioning left of its
    /// `deadline`, which began at `began`.
    fn provisioned_body(
        &mut self,
        at: &Dispatch<'_>,
        mut input: Value,
        (began, deadline): (Instant, deadline::Deadline),
        observed: Observed,
        mut selection: Selection,
        provision: Box<Provision<'_>>,
    ) -> Result<(), EngineError> {
        let ids = [at.effect_id, at.attempt_id, at.site_name];
        let mut remaining = deadline.bound();
        if !provision(self, ids, &mut selection, (began, &mut remaining), observed)? {
            return Ok(());
        }
        if !self.verify_approved_target_before_launch(at)? {
            return Ok(());
        }
        selection.kept_sessions = match super::kept_sessions::prepare(self, at, &selection, &input)
        {
            Ok(homes) => homes,
            Err(error) => return self.record_unready(at, &error),
        };
        let hands = self.runtime_hands(at.site_name);
        // Sealed once its plans are provisioned, as members and steps are
        // (U7d2): the brokers it is served with are their pins. The probe
        // serves none, and takes this same compose-and-mark path.
        let brokers = selection.brokers(at.site_name);
        let single = self.composed_single(at, &selection, &mut input, hands.as_ref(), brokers);
        self.run_body(at, input, &deadline, remaining, &selection, single)
    }

    /// The world changed between request and execution (bundle edit,
    /// repo move). Never run something other than what was requested:
    /// the attempt starts on no driver and fails, saying why.
    fn refuse_changed_input(&mut self, effect_id: &str) -> Result<(), EngineError> {
        let attempt_id = self.start_refusal(effect_id)?;
        let payload = super::payloads::effect_failed(
            effect_id,
            &attempt_id,
            "rebuilt seat input does not match the digest recorded \
             at request time; refusing to execute a different effect",
        );
        self.append(EventType::EffectFailed, payload, Some(attempt_id))?;
        Ok(())
    }

    fn start_refusal(&mut self, effect_id: &str) -> Result<String, EngineError> {
        let attempt_id = Uuid::new_v4().to_string();
        let payload = super::payloads::effect_started(effect_id, &attempt_id, "none");
        self.append(EventType::EffectStarted, payload, Some(attempt_id.clone()))?;
        Ok(attempt_id)
    }

    fn refuse_carry(&mut self, effect_id: &str, refusal: CarryRefusal) -> Result<(), EngineError> {
        self.refuse_dispatch_precondition(effect_id, &refusal.to_string())
    }

    fn load_dispatched_input(
        &mut self,
        events: &[EventEnvelope],
        state: &RunState,
        phase: &str,
        effect_id: &str,
        requested_digest: &str,
    ) -> Result<Option<(Option<GateReadRequest>, Value)>, EngineError> {
        let gate_read_plan =
            match super::gate_read::plan_for_existing_effect(events, phase, effect_id) {
                Ok(plan) => plan,
                Err(err) => {
                    self.refuse_dispatch_precondition(effect_id, &err.to_string())?;
                    return Ok(None);
                }
            };
        let input =
            self.seat_input_with_gate_read(state, phase, effect_id, gate_read_plan.as_ref())?;
        if brokkr_core::canonical::sha256_hex(&input) != requested_digest {
            self.refuse_changed_input(effect_id)?;
            return Ok(None);
        }
        if let Some(request) = &gate_read_plan {
            if let Err(refusal) = self.verify_delta_dispatch_head(&request.plan) {
                self.refuse_dispatch_precondition(effect_id, &refusal.to_string())?;
                return Ok(None);
            }
        }
        Ok(Some((gate_read_plan, input)))
    }

    fn prepare_gate_read_patch(
        &mut self,
        at: &Dispatch<'_>,
        request: Option<&GateReadRequest>,
    ) -> Result<bool, EngineError> {
        let Some(request) = request else {
            return Ok(true);
        };
        if let Err(refusal) = self.verify_armed_delta_head(super::heads::Span::Effect) {
            self.abort_gate_read_ids(at.effect_id, at.attempt_id, &refusal.to_string())?;
            return Ok(false);
        }
        let patch_path = request.patch_path(&self.run_local(), at.effect_id);
        if let Err(err) = super::gate_read::write_patch_summary(
            &self.repo,
            super::gate_read::GitTrust::for_bundle(&self.bundle),
            &request.plan,
            &patch_path,
        ) {
            self.abort_gate_read_ids(at.effect_id, at.attempt_id, &err.to_string())?;
            return Ok(false);
        }
        Ok(true)
    }

    pub(super) fn refuse_dispatch_precondition(
        &mut self,
        effect_id: &str,
        reason: &str,
    ) -> Result<(), EngineError> {
        let attempt_id = self.start_refusal(effect_id)?;
        let payload = super::payloads::effect_indeterminate(effect_id, &attempt_id, reason);
        self.append(EventType::EffectIndeterminate, payload, Some(attempt_id))?;
        Ok(())
    }

    /// The single driver's spawn, composed for the attempt `at` once it was
    /// admitted, as its members and steps are, so its box is built from the
    /// reach its admission sealed (U8a2c); none for a panel or a sequence.
    /// The candidate it serves was selected before the durable start.
    fn compose_single(
        &mut self,
        at: &Dispatch<'_>,
        selection: &Selection,
        input: &Value,
        hands: Option<&HandsSpec>,
    ) -> Option<SiteSpawn> {
        let ExecutableBody::Invocation(Invocation::Single { command, .. }) = at.body else {
            return None;
        };
        Some(self.compose_at(
            Some(at.site_name),
            crate::engine::AttemptIds::new(at.effect_id, at.attempt_id),
            at.gate,
            argv_for(selection, &None, command).to_vec(),
            hands,
            selection.get(&None),
            input["result_path"].as_str().unwrap_or_default(),
        ))
    }

    /// The single driver's spawn composed and marked for `at`, its site
    /// served by `brokers`: one compose-and-mark path for the attempt and
    /// the cool-down probe, which passes no brokers (decision 0103 ruling
    /// 4(a): its one invocation is never served a broker).
    pub(super) fn composed_single(
        &mut self,
        at: &Dispatch<'_>,
        selection: &Selection,
        input: &mut Value,
        hands: Option<&HandsSpec>,
        brokers: &[SealedBroker],
    ) -> Option<SiteSpawn> {
        let mut single = self.compose_single(at, selection, input, hands);
        let link = selection.get(&None);
        self.mark_serving(at.site_name, link, (brokers, hands), single.as_mut(), input);
        selection.kept_sessions.stamp(&None, input);
        single
    }

    /// The routes a retry is admitted over. The selected body names its
    /// launch sites and the selection names each agent-backed site's link.
    /// Inline sites serve their own compiled pins. Keep the refused routes
    /// as well, including those reported by an inline driver with no pins.
    fn launch_routes(
        &self,
        at: &Dispatch<'_>,
        selection: &Selection,
    ) -> Result<Vec<(String, String)>, RetryRefusal> {
        if self.cooldown.refused.is_empty() {
            return Ok(Vec::new());
        }
        let mut routes: BTreeSet<(String, String)> =
            self.cooldown.refused.iter().cloned().collect();
        for (site, _) in invocation_sites(at.body) {
            let label = site_label(at.site_name, &site);
            // The capability walk seals facts for each executable site
            // under its launch label, including dialect validators.
            let served = self
                .bundle
                .sites
                .get(&label)
                .ok_or(RouteRefusal::MissingFacts)
                .and_then(|facts| deadline::served_routes(facts, selection.get(&site)))
                .map_err(|reason| RetryRefusal {
                    site: label,
                    reason,
                })?;
            routes.extend(served.into_iter().flat_map(|(provider, served)| {
                served.map(move |route| (provider.to_string(), route.to_string()))
            }));
        }
        Ok(routes.into_iter().collect())
    }

    /// Everything the attempt decides before its durable start: the
    /// selection, the executing site's marks on `input`, and the `started`
    /// payload, with each site's resume plan set on the selection.
    fn plan_attempt(
        &mut self,
        at: &Dispatch<'_>,
        input: &mut Value,
        carry: Option<CarryPlan>,
        failures: &ChainFailures,
    ) -> Result<Option<(Selection, Value)>, EngineError> {
        let driver_label = driver_label(at.body);
        // Which link of each agent's chain runs this attempt, decided
        // from journaled facts before anything spawns. The existing
        // `driver` label is untouched: a display string is not a control
        // channel, and five consumers plus the engine would otherwise
        // have to parse a packed grammar to make a control decision.
        let (mut selection, provenance, chains) = select_candidates(failures, at.body);
        let Some(agents_md) = super::agents_md::prepare_dispatch(self, at, &selection, input)?
        else {
            return Ok(None);
        };
        // The delivery door is a spawn-time fact of the selected link
        // (decision 0046 ruling 4): it rides the input the driver reads,
        // beside the journal path a ship seat receives, and outside the
        // requested digest — a chain fallback moves the door, and a
        // digest that moved with it would refuse the retry as a
        // different effect.
        //
        // The executing single's confinement markers are composed HERE,
        // from the selected label rather than the seat's phase label
        // (design D10 F1): `seat_input` marked the phase, and a selector's
        // phase label owns no facts, so re-marking `site_name` is what
        // publishes the selected body's own boundary and hands. It sits
        // beside the delivery door, after the requested digest was checked,
        // so a chain fallback or a selector move cannot refuse the retry
        // as a different effect.
        self.marks()
            .site(at.site_name, at.gate, selection.get(&None), input);
        let mut started =
            super::payloads::effect_started(at.effect_id, at.attempt_id, &driver_label);
        self.record_sites(&mut started, provenance, at.body, at.site_name, at.gate);
        // Which session — if any — each EXECUTING MODEL SITE of this
        // attempt may rejoin, decided from journaled facts before
        // anything spawns (decision 0030, generalised by proposed
        // decision 0056 ruling 1 to all four work topologies). The
        // `started` payload is what the legacy comparison is judged
        // against, which is why the question is asked here, after the
        // driver label and the provenance are in it.
        //
        // The offer itself adds no field to the payload. It is a pure
        // function of this journal and the pinned bundle, so recording
        // it would record a derivation, not a fact — and the fact, what
        // the driver DID with the offer, is the driver's own checkpoint
        // to journal. The engine widens no event vocabulary to say
        // something the record already answers.
        let started_here = self.store.started_here(&self.run_id)?;
        selection.plans = self.site_plans(super::SitePlanRequest {
            events: at.events,
            body: at.body,
            seat_name: at.seat_name,
            case: at.case,
            site_name: at.site_name,
            gate: at.gate,
            selection: &selection,
            chains: &chains,
            started: &started,
            started_here,
        });
        if let Some(plan) = &carry {
            let carried = plan.carried();
            if !carried.is_empty() {
                started["carried"] = json!(carried);
            }
        }
        // Decision 0103 ruling 4(a): the probes answered before this retry,
        // so their answers are the wait's end, journaled here as `probes`.
        // A single seat writes one entry; a panel writes one per answered
        // member, in the wait's declared order (decision 0103 slice 4c2a).
        let answers = std::mem::take(&mut self.cooldown.answers);
        if !answers.is_empty() {
            started["probes"] =
                serde_json::to_value(&answers).expect("a probe answer is four serializable fields");
        }
        selection.carry = carry;
        super::kept_sessions::record_sites(&selection, &mut started);
        agents_md.stamp_started(&mut started);
        Ok(Some((selection, started)))
    }

    /// Run the attempt's selected body: a panel's members, a sequence's
    /// steps, or the single driver [`Engine::plan_attempt`] composed. The
    /// body runs on `remaining`, what provisioning left of the attempt's
    /// `deadline`; the deadline itself keeps the effective length and its
    /// source for the words.
    fn run_body(
        &mut self,
        at: &Dispatch<'_>,
        input: Value,
        deadline: &deadline::Deadline,
        remaining: std::time::Duration,
        selection: &Selection,
        single: Option<SiteSpawn>,
    ) -> Result<(), EngineError> {
        match at.body {
            ExecutableBody::Invocation(Invocation::Panel { members, aggregate }) => self
                .execute_panel(
                    &PanelAt::new(at.effect_id, at.attempt_id, at.site_name, at.gate),
                    members,
                    *aggregate,
                    &input,
                    deadline::AttemptBound::new(deadline, remaining),
                    selection,
                ),
            ExecutableBody::Sequence { steps } => self.execute_sequence(
                at.events,
                &SequenceAt::new(at.effect_id, at.attempt_id, at.site_name),
                steps,
                &input,
                deadline::AttemptBound::new(deadline, remaining),
                selection,
            ),
            // Agents choose the argv (model selection); composition
            // decides what is mounted — a composed bundle spans every
            // recipe directory in its chain, not one dir. Both were
            // settled above, where the session question needed them.
            ExecutableBody::Invocation(Invocation::Single { .. }) => {
                let spawn = single.expect("a single seat composed its command");
                let plan = selection.plan(&None);
                self.active_idempotency_key =
                    super::effect_replay::requested_idempotency_key(at.events, at.effect_id);
                let mut run = self.run_driver(
                    at.effect_id,
                    at.attempt_id,
                    at.site_name,
                    &spawn,
                    input,
                    remaining,
                    None,
                    plan,
                )?;
                deadline.name(&mut run);
                self.conclude_single_run(at, run, selection)
            }
        }
    }

    /// Conclude a single seat's finished run: a gate whose private `HEAD`
    /// moved ends there as indeterminate; otherwise the private store is
    /// promoted or kept onto the report before the attempt concludes.
    pub(super) fn conclude_single_run(
        &mut self,
        at: &Dispatch<'_>,
        mut run: super::DriverRun,
        selection: &Selection,
    ) -> Result<(), EngineError> {
        if self.check_single_gate_private_head(at, &run)? {
            return Ok(());
        }
        super::private_git::apply_to_single(self.private_git.take(), &mut run);
        let boundary = self.site_boundary(at.site_name);
        self.conclude_single_at(
            super::effect_replay::SingleTarget {
                events: at.events,
                site_label: at.site_name,
                effect_id: at.effect_id,
                attempt_id: at.attempt_id,
                boundary,
            },
            run,
            selection,
        )
    }
}

/// The lease a driver's attempt was admitted under, the label of the site
/// the driver is spawned for and where its fold begins, none where its
/// site was sealed no broker: what the door rechecks the lease by and
/// writes the driver's own settlement record with (U8e2).
#[derive(Clone, Copy)]
pub(crate) struct Door<'a> {
    pub(super) held: &'a Held,
    pub(super) site: &'a str,
    pub(super) begun: Option<&'a Begun>,
}

impl<'a> Door<'a> {
    /// The door of the driver at the site `site` under the lease `held`,
    /// its fold beginning where `begun` says.
    pub(super) fn of(held: &'a Held, site: &'a str, begun: Option<&'a Begun>) -> Door<'a> {
        Door { held, site, begun }
    }
}

/// Every driver-bearing site uses this door, including concurrent panel
/// members. Re-walk immediately before spawning; the interval to exec is
/// the accepted residual of decision 0046 ruling 4. Moved here from
/// `engine.rs` by U8a2a, which rechecks at it that the lease its attempt
/// was admitted under still stands (CR2, MB3): every dispatch admits its
/// attempt before its body runs, and only a test that calls a body or this
/// door directly holds none. Once every check passed, and before the
/// driver spawns, its own settlement record is written Settling under the
/// lease ([`settlement::spawning`]; U8e2); a record that cannot be written
/// refuses the driver.
pub(crate) fn spawn_site(
    bundle: &Bundle,
    spawn: &SiteSpawn,
    input: &Value,
    workdir: &Path,
    deadline: std::time::Duration,
    door: Option<Door<'_>>,
) -> Result<(DriverProcess, Value), String> {
    let deadline = SpawnDeadline::After(deadline);
    spawn_site_by(bundle, spawn, input, workdir, deadline, door).map_err(|not| not.to_string())
}

/// [`spawn_site`] under `deadline`, which a probe gives as its one
/// absolute instant: checked again immediately before the fork, and the
/// instant its watchdog kills at (fix round 0106b1r6, D1).
pub(super) fn spawn_site_by(
    bundle: &Bundle,
    spawn: &SiteSpawn,
    input: &Value,
    workdir: &Path,
    deadline: SpawnDeadline<'_>,
    door: Option<Door<'_>>,
) -> Result<(DriverProcess, Value), Unspawned> {
    let mut input = checked_input(bundle, spawn, input, door)?;
    deadline.seal_lock(spawn, &mut input);
    let process = spawned(spawn, workdir, deadline, door)?;
    if kill::receives_attempt_deadline(spawn) {
        kill::attach_attempt_deadline(&mut input, process.deadline_mono_ms());
    }
    Ok((process, input))
}

/// Every check [`spawn_site`] takes before its driver is spawned, and the
/// input it is told: the door's recheck, the launch record, the charter
/// and the layer's re-walk. A check that refuses is
/// [`Unspawned::Refused`] in its own words (fix round 0106b1r9, E5).
fn checked_input(
    bundle: &Bundle,
    spawn: &SiteSpawn,
    input: &Value,
    door: Option<Door<'_>>,
) -> Result<Value, Unspawned> {
    if let Some(reason) = &spawn.refusal {
        return Err(Unspawned::Refused(reason.clone()));
    }
    if let Some(door) = door {
        admission::recheck(door.held).map_err(|refusal| Unspawned::Refused(refusal.to_string()))?;
    }
    // The input arrives here after its last merge: the launch record in it
    // must be the one sealed for this spawn, and reassemble the argv about
    // to be launched (design D5.7).
    verify_record(spawn, input).map_err(|refusal| Unspawned::Refused(refusal.to_string()))?;
    // Decision 0066 ruling 5: the driver renders the prompt from the role
    // file it is handed, so the file is judged here, against the pin the
    // compile took, immediately before the driver that will read it.
    //
    // Second council H6: and the TEXT that read produced rides the input
    // from here, because a driver that reopened the path would read
    // whatever it said by then. An exec site has no charter to load into
    // a prompt; everything else answers to a pin, the layer's file map or
    // the library record.
    //
    // Rebuild unit 18 (design D7): the charter checked is the one the
    // compile bound to THIS site, carried on its spawn, through its owner's
    // bound read — owner, target and bytes — and the text handed over is
    // that read's buffer, written here after every merge. An input that
    // arrives already carrying charter text refuses rather than being
    // overwritten into looking verified: a recipe, a result or a context
    // cannot supply what the seat is told.
    if input
        .get(brokkr_protocol::native_controls::ROLE_TEXT)
        .is_some()
    {
        return Err(Unspawned::Refused(format!(
            "dispatch refused: the input arrived carrying charter text ('{}') before the \
             dispatch door read one; what a seat is told is read only here, from the charter \
             the compile bound to its site (decision 0066 ruling 5)",
            brokkr_protocol::native_controls::ROLE_TEXT
        )));
    }
    let mut input = input.clone();
    let role = input["role_path"].as_str().unwrap_or_default().to_string();
    if !role.is_empty() || spawn.charter.is_some() {
        match site_charter_text(bundle, spawn.charter.as_ref(), Path::new(&role)) {
            Err((owner, key)) => {
                return Err(Unspawned::Refused(format!(
                    "dispatch refused: a charter of {owner} moved since the compile ({key}); \
                     what a seat is told must be the bytes the bundle's identity names \
                     (decision 0066 ruling 5)"
                )))
            }
            Ok(text) => input[brokkr_protocol::native_controls::ROLE_TEXT] = Value::String(text),
        }
    }
    if let Some(layer) = &spawn.rewalk {
        if let Some(moved) = layer_drift(bundle, layer) {
            return Err(Unspawned::Refused(rewalk_refusal(bundle, spawn, moved)));
        }
    }
    Ok(input)
}

/// The driver `spawn` names, spawned. Under a door, its settlement record
/// is written Settling first ([`settlement::spawning`]; U8e2), and its own
/// process group is recorded on that record before it is told anything, so
/// a later release asks the host about every driver that is not settled and
/// never about a sibling's group (decision 0108 ruling 3). A seal that fails
/// leaves this driver without a group: the release refuses for it and never
/// guesses. A probe's deadline is read last, at the fork itself.
fn spawned(
    spawn: &SiteSpawn,
    workdir: &Path,
    deadline: SpawnDeadline<'_>,
    door: Option<Door<'_>>,
) -> Result<DriverProcess, Unspawned> {
    if let Some(Door { held, site, begun }) = door {
        settlement::spawning(held, site, begun)
            .map_err(|refusal| Unspawned::Refused(refusal.to_string()))?;
    }
    let process = deadline.spawn(&spawn.argv, workdir, &spawn.env)?;
    if let Some(Door { held, site, .. }) = door {
        settlement::release::spawned(held, site, process.group());
    }
    Ok(process)
}

/// Decision 0048's walk refusal, worded for the spawn it refused (#832).
/// Under a boxed boundary the engine composes no unboxed exec dispatch with
/// hands, so a spawn there led by a `hands` segment, the box's own prefix
/// as composition carried it, is boxed; every other one, a hands-less site
/// in a boxed realm among them, is unboxed and keeps 0048's own text.
fn rewalk_refusal(bundle: &Bundle, spawn: &SiteSpawn, (layer, key): (String, String)) -> String {
    let led = spawn.segments.first().map(|segment| segment.origin);
    match bundle.boundary.is_boxed() && led == Some(Origin::Hands) {
        true => format!(
            "boxed exec dispatch refused: layer '{layer}' moved since the compile ({key}); the \
             bytes a gate runs must be the bytes its digest names (decision 0046 ruling 4, \
             decision 0048, #832)"
        ),
        false => format!(
            "unboxed exec dispatch refused: layer '{layer}' moved since the compile ({key}); \
             the bytes an unboxed gate runs must be the bytes its digest names (decision 0046 ruling 4)"
        ),
    }
}

/// The input digest recorded when `effect_id` was requested.
fn requested_digest(events: &[EventEnvelope], effect_id: &str) -> Result<String, EngineError> {
    super::effect_replay::requested_field(events, effect_id, "input_digest")
        .map(str::to_string)
        .ok_or_else(|| {
            let detail = format!("no requested event for {effect_id}");
            EngineError::Invariant("effect requested", detail)
        })
}

/// The attempt's `driver` label, as every consumer displays it.
fn driver_label(body: ExecutableBody<'_>) -> String {
    match body {
        ExecutableBody::Invocation(Invocation::Single { command, .. }) => command[0].clone(),
        ExecutableBody::Invocation(Invocation::Panel { members, aggregate }) => {
            format!("panel[{}]:{}", members.len(), aggregate.input_word())
        }
        ExecutableBody::Sequence { steps } => format!("sequence[{}]", steps.len()),
    }
}

#[cfg(test)]
mod deadline_tests;
#[cfg(test)]
mod remote_journal_tests;
