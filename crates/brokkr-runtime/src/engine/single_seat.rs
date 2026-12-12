//! Single-seat driver invocation collaborator (`#288`, decision 0135).
//!
//! [`DriverCall`] packages one site's driver-invocation arguments as a
//! parameter object (decision 0071 ruling 10), and [`DriverRunner`] owns the
//! execution of one spawned site process and its live checkpoint streaming
//! into the run's [`EngineStore`] and [`JournalFence`].

use std::path::Path;
use std::time::Duration;

use brokkr_core::realms::Boundary;
use brokkr_protocol::AttemptReport;
use serde_json::Value;

use super::broker::fold::Begun;
use super::broker::Held;
use super::capability_calls::Calls;
use super::checkpoints::{self, Checkpoints};
use super::dispatch::Door;
use super::error::EngineError;
use super::journal::{EngineStore, JournalFence};
use super::phase_guard::tag_member;
use super::resume;
use super::selection::{received, DriverRun, SitePlan};
use super::site_spawn::{stamp_boundary, SiteSpawn};
use super::{verdict, Engine};
use crate::agents::kinds::UNDECLARED;
use crate::bundle::{Bundle, ENGINE_VERSION};

/// Parameters for spawning one driver attempt (decision 0071 ruling 10).
pub(super) struct DriverCall<'a> {
    pub(super) effect_id: &'a str,
    pub(super) attempt_id: &'a str,
    pub(super) driver_seat: &'a str,
    pub(super) spawn: &'a SiteSpawn,
    pub(super) input: Value,
    pub(super) deadline: Duration,
    pub(super) member_tag: Option<&'a str>,
    pub(super) plan: Option<&'a SitePlan>,
}

/// Borrowed execution environment for spawning a single driver and streaming
/// its live checkpoints into the journal.
pub(super) struct DriverRunner<'a> {
    pub(super) bundle: &'a Bundle,
    pub(super) run_id: &'a str,
    pub(super) workdir: &'a Path,
    pub(super) boundary: Option<Boundary>,
    pub(super) held: Option<&'a Held>,
    pub(super) begun: Option<&'a Begun>,
    pub(super) store: &'a mut EngineStore,
    pub(super) fence: &'a mut JournalFence,
    pub(super) idempotency_key: &'a mut Option<String>,
}

/// Outcome of running a single driver process before broker settlement folding.
pub(super) enum RawDriverRun {
    SpawnFailed(String),
    Ran {
        report: Box<AttemptReport>,
        stamp: Option<Box<resume::SiteContext>>,
        egress: Option<brokkr_core::egress::EgressEvidence>,
    },
}

impl DriverRunner<'_> {
    /// Spawn the site process for `call`, stream its live checkpoints through
    /// [`Checkpoints`] into `self.store`, and return the raw [`AttemptReport`]
    /// together with the site's structural stamp for post-run broker folding.
    pub(super) fn run(self, mut call: DriverCall<'_>) -> Result<RawDriverRun, EngineError> {
        let session_ref = call
            .plan
            .and_then(|plan| plan.offer.as_ref())
            .map(|offer| offer.provider_id.clone());
        if let Some(plan) = call.plan {
            plan.attach_resume_context(&mut call.input);
        }
        let stamp = call.plan.map(|plan| plan.context.clone());
        let door = self
            .held
            .map(|held| Door::of(held, call.driver_seat, self.begun));
        let site = (self.bundle, call.driver_seat);
        let crate::snapshot::IsolatedSite {
            process,
            input,
            _verify_tmp,
            proxy,
        } = match crate::snapshot::spawn_site_isolated(
            site,
            call.spawn,
            &call.input,
            self.workdir,
            call.deadline,
            door,
        ) {
            Err(e) => {
                return Ok(RawDriverRun::SpawnFailed(format!(
                    "driver did not spawn: {e}"
                )))
            }
            Ok(started) => started,
        };
        let key = self
            .idempotency_key
            .take()
            .filter(|_| call.member_tag.is_none());
        let process = process.with_idempotency_key(key);
        let attempt = checkpoints::Attempt {
            run_id: self.run_id,
            effect_id: call.effect_id,
            attempt_id: call.attempt_id,
        };
        let facts = self.bundle.sites.get(call.driver_seat);
        let kinds = stamp.as_ref().map_or(&UNDECLARED, |context| &context.kinds);
        let declared = checkpoints::Declared {
            kinds,
            seat: call.driver_seat,
        };
        let mut calls = Calls::of(facts, call.spawn, call.attempt_id, stamp.as_ref());
        let sink = Checkpoints::new(self.store, &mut self.fence.current_cause, attempt);
        let mut egress = None;
        let evidence = &mut egress;
        let report = sink.drive(
            move |forward| {
                let report = received(process.run_attempt_resuming(
                    ENGINE_VERSION,
                    call.effect_id,
                    call.attempt_id,
                    call.driver_seat,
                    input,
                    session_ref,
                    forward,
                ));
                *evidence = proxy.map(brokkr_hands::egress::EgressProxy::shutdown_evidence);
                report
            },
            |sink, mut checkpoint| {
                let observed_call = calls.consume(&mut checkpoint);
                let checkpoint = match call.member_tag {
                    None => checkpoint,
                    Some(tag) => tag_member(checkpoint, tag),
                };
                let checkpoint = stamp_boundary(checkpoint, self.boundary);
                let checkpoint = match &stamp {
                    Some(context) => context.stamp(checkpoint),
                    None => resume::unstamped(checkpoint),
                };
                sink.offer_live("", checkpoint, observed_call, stamp.as_ref(), declared);
            },
        )?;
        Ok(RawDriverRun::Ran {
            report: Box::new(report),
            stamp: stamp.map(Box::new),
            egress,
        })
    }
}

impl Engine {
    /// Spawn one driver and run one attempt, journaling its live
    /// checkpoints as they stream — member-tagged when `member_tag`
    /// names a sequence step. `plan` is this site's resume plan: the
    /// session it may rejoin, offered to a driver that declares it can
    /// receive one (decision 0030, proposed 0056 ruling 4), and the two
    /// engine stamps every checkpoint of a planned site carries. Every
    /// structural site of a body is planned — an exec single or member
    /// included, whose rows name `not applicable` as their model and are
    /// stamped like any other and never offered anything, since no root
    /// is ever confirmed on them. `None` only for a dialect step, which
    /// spawns no driver and is stamped with neither. Appends NO terminal
    /// effect event: the caller owns the attempt's conclusion.
    #[expect(clippy::too_many_arguments, reason = "baseline 2026-09, #288")]
    pub(super) fn run_driver(
        &mut self,
        effect_id: &str,
        attempt_id: &str,
        driver_seat: &str,
        spawn: &SiteSpawn,
        input: Value,
        deadline: std::time::Duration,
        member_tag: Option<&str>,
        plan: Option<&SitePlan>,
    ) -> Result<DriverRun, EngineError> {
        let (workdir, begun) = (self.workdir(), self.begun(spawn)?);
        let boundary = self.site_boundary(driver_seat);
        let runner = DriverRunner {
            bundle: &self.bundle,
            run_id: &self.run_id,
            workdir: &workdir,
            boundary,
            held: self.held.as_ref(),
            begun: begun.as_ref(),
            store: &mut self.store,
            fence: &mut self.fence,
            idempotency_key: &mut self.active_idempotency_key,
        };
        let call = DriverCall {
            effect_id,
            attempt_id,
            driver_seat,
            spawn,
            input,
            deadline,
            member_tag,
            plan,
        };
        let (report, stamp) = match runner.run(call)? {
            RawDriverRun::SpawnFailed(msg) => return Ok(DriverRun::SpawnFailed(msg)),
            RawDriverRun::Ran {
                report,
                stamp,
                egress,
            } => {
                self.record_egress([effect_id, attempt_id, driver_seat], egress)?;
                (*report, stamp.map(|s| *s))
            }
        };
        let report = self.folded([effect_id, attempt_id, driver_seat], spawn, begun, report)?;
        let judged = verdict::judged(report, stamp.as_ref(), driver_seat);
        Ok(DriverRun::Ran(judged.journaled()))
    }
}
