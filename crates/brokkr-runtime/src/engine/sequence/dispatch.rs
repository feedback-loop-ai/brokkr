//! Dispatch a compiled step and collect its evidence for settlement.

use super::super::carry::{
    outcome_under,
    record::{settled_members, PanelSpan},
};
use super::super::cooldown::refused_members;
use super::*;
use crate::bundle::{Aggregate, Invocation, PanelJoin, PanelMember};

/// A step form's outcome, the sites that failed to start should the step
/// be the one that fails the attempt, and the sites whose reports carried
/// a typed rate-limit refusal.
pub(in crate::engine) struct StepRun {
    pub(super) record: Option<PanelRecord>,
    pub(super) outcome: AttemptOutcome,
    /// Candidate-ending failures, in declared order.
    pub(super) site_failures: SiteFailures,
    /// Sites that failed to start with a typed rate limit, in declared order.
    pub(super) refused: Vec<RefusedMember>,
    /// What the step's terminal event carries when its tree is not
    /// proven over (#403).
    pub(super) unproven: Unproven,
    /// A single or dialect step driver's retained stderr. A panel step
    /// or a driver that never spawned has no single stream to name.
    pub(super) stderr: Option<String>,
    /// Site labels in this step that ran past acceptance — every single step,
    /// dialect step, or panel member whose driver did not fail to start,
    /// whether it succeeded, failed, or was refused (#434).
    pub(super) executed_sites: Vec<String>,
    /// Whether any driver in this step exceeded a decision 0079 transport limit.
    pub(super) transport_limit_exceeded: bool,
}

/// The engine and the sequence facts for one dispatch. All three forms
/// share the step's identity and deadline through the end of the run.
pub(super) struct StepDispatch<'a> {
    pub(super) engine: &'a mut Engine,
    pub(super) run: &'a SequenceRun<'a>,
    pub(super) at: &'a StepAt<'a>,
}

impl StepDispatch<'_> {
    pub(super) fn dispatch_step(
        self,
        carried: &mut Carried,
    ) -> Result<StepVerdict<StepRun>, EngineError> {
        match &self.at.step.body {
            StepBody::Invocation(Invocation::Single { command, .. }) => {
                self.single_step(command).map(StepVerdict::Goes)
            }
            StepBody::Invocation(Invocation::Panel { members, aggregate }) => {
                Ok(match self.panel_step(members, *aggregate)? {
                    Some(ran) => StepVerdict::Goes(ran),
                    None => StepVerdict::Ended,
                })
            }
            StepBody::Dialect { execution } => self
                .engine
                .dialect_step(self.run, self.at, execution, carried),
        }
    }

    /// A single-driver step: the step's own driver, under its own site.
    fn single_step(self, command: &[String]) -> Result<StepRun, EngineError> {
        let Self { engine, run, at } = self;
        let site = Some(at.step.name.clone());
        let mut input = run.driver_input(at, &at.meta["role_path"], StepInputKind::Model);
        super::super::agents_md::strip_if_exec(
            &mut input,
            super::super::argv_for(run.selection, &site, command),
        );
        let gate = at.step.class == SeatClass::Gate;
        let composition = StepComposition {
            label: &at.label,
            effect_id: run.effect_id,
            attempt_id: run.attempt_id,
            gate,
            command,
            site: &site,
            selection: run.selection,
        };
        let (spawn, input) = engine.compose_step(composition, input);
        // A sequence step now HAS such an identity: proposed
        // decision 0056 ruling 1 gives it a structural site
        // key, so a work-class step rejoins its own session
        // and a gate-class step never does. Under decision
        // 0030 alone there was nothing to match a step's
        // session by, and every step started cold.
        let mut driven = engine.run_driver(
            run.effect_id,
            run.attempt_id,
            &at.label,
            &spawn,
            input,
            run.bound.remaining,
            Some(&at.step.name),
            run.selection.plan(&site),
        )?;
        run.bound.deadline.name(&mut driven);
        engine
            .attempt
            .usage
            .step(run.attempt_id, &at.step.name, &driven);
        let stderr = retained_stderr(&driven);
        Ok(match driven {
            DriverRun::SpawnFailed(error) => StepRun {
                record: None,
                outcome: AttemptOutcome::Failed { error },
                site_failures: SiteFailures::spawn_failed(site),
                refused: Vec::new(),
                unproven: Unproven::Proven,
                stderr,
                executed_sites: Vec::new(),
                transport_limit_exceeded: false,
            },
            DriverRun::Ran(report) => {
                let mut site_failures = SiteFailures::default();
                site_failures.observe(site, &report);
                let began = site_failures.start.is_empty();
                let executed_sites = if began {
                    vec![at.label.clone()]
                } else {
                    Vec::new()
                };
                let refused = refused_members(
                    std::slice::from_ref(&(at.step.name.clone(), report.clone())),
                    "",
                );
                let transport_limit_exceeded = report.transport_limit_exceeded;
                StepRun {
                    record: None,
                    site_failures,
                    refused,
                    unproven: Unproven::seat(&report),
                    outcome: report.settled_outcome(),
                    stderr,
                    executed_sites,
                    transport_limit_exceeded,
                }
            }
        })
    }

    /// A panel step: its members run as a seat-level panel's do, tagged
    /// `<step>:<member>`, and joined by the step's declared aggregate.
    fn panel_step(
        self,
        members: &[PanelMember],
        aggregate: Aggregate,
    ) -> Result<Option<StepRun>, EngineError> {
        let Self { engine, run, at } = self;
        let active = engine.active_checkout_pin();
        let mut span =
            PanelSpan::open_under(&engine.repo, engine.hands_boundary(), active.as_ref());
        let tag_prefix = format!("{}:", at.step.name);
        let mut step_input = run.input.clone();
        step_input["allowed_results"] = step_allowed_results(run.input, at.index, run.is_last(at));
        let runs = engine.member_runs(
            crate::engine::AttemptIds::new(run.effect_id, run.attempt_id),
            &at.label,
            members,
            &at.meta["members"],
            &step_input,
            &at.context,
            run.selection,
            &tag_prefix,
            at.step.class == SeatClass::Gate,
        );
        let (effect_id, attempt_id) = (run.effect_id, run.attempt_id);
        // One line, as panel.rs's callsites: the exact-coverage gate reads a
        // multi-line call's `?` edge as its own region.
        let remaining = run.bound.remaining;
        let (reports, stamped) =
            engine.run_panel(effect_id, attempt_id, &runs, remaining, &tag_prefix)?;
        engine
            .attempt
            .usage
            .panel_step(attempt_id, &tag_prefix, &reports);
        engine.journal_panel_members(effect_id, attempt_id, &reports, &runs, &tag_prefix)?;
        if !engine.check_close_before_host(effect_id, attempt_id)? {
            return Ok(None);
        }
        let active = engine.active_checkout_pin();
        span.close_under(&engine.repo, engine.hands_boundary(), active.as_ref());
        let record = PanelRecord {
            span,
            settled_members: settled_members((&reports, &stamped), Some(&at.step.name)),
        };
        let plan = (at.index == 0)
            .then_some(run.selection.carry.as_ref())
            .flatten();
        let site_failures = SiteFailures::members(&reports, &tag_prefix);
        let executed_sites = super::super::effect_replay::panel_executed_sites(&at.label, &reports);
        let refused = refused_members(&reports, &tag_prefix);
        let unproven = Unproven::panel(&reports);
        let transport_limit_exceeded = reports.iter().any(|(_, r)| r.transport_limit_exceeded);
        let name = run.bound.deadline.panel_namer(&reports);
        let (join, members) = (PanelJoin::of(aggregate, members), (reports, stamped));
        let mut outcome = outcome_under(&join, plan, members, &record.span, run.attempt_id)?;
        name(&mut outcome);
        Ok(Some(StepRun {
            record: Some(record),
            site_failures,
            refused,
            unproven,
            outcome: outcome.outcome(),
            stderr: None,
            executed_sites,
            transport_limit_exceeded,
        }))
    }
}
