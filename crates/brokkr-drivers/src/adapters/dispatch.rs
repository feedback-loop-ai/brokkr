//! Pin a single attempt to its executable and the host's provider services.

use super::{
    lost, prompt_stage::stage_prompt_for, run_seat_with, AdapterKind, Body, SeatInvocation,
    SeatStart,
};
use std::path::Path;

/// The executable a seat runs, as `run_seat` read it through
/// `overrides::read`, beside the argv its recipe added.
#[derive(Clone)]
pub(super) struct Pinned<'a> {
    pub(super) services: crate::DriverServices,
    pub(super) binary: &'a str,
    pub(super) extra: &'a [String],
    pub(super) idempotency_key: Option<&'a str>,
}

/// `session` is the prior session the engine handed back for this seat
/// (decision 0030), or `None` for the cold start every attempt was
/// before it. Resuming drivers pass it to their launch.
/// Only Exec declares no `resume` receipt. `start::reoffered` refuses it.
/// Whether the start sent a result: one that did not ends the driver.
pub(super) fn run_seat(
    services: &crate::DriverServices,
    kind: AdapterKind,
    extra: &[String],
    start: SeatStart,
    session: Option<&str>,
    send: &mut impl FnMut(Body),
) -> bool {
    // The driver's override is read once, here, and the launch runs what
    // was read. A refused read never reaches the closure: `run_seat_with`
    // fails the start before it invokes anything, so the empty default is
    // never launched (`a_current_override_that_is_not_unicode_runs_nothing`).
    let pin = crate::drivers::binary(kind, extra);
    let gate = pin.clone().map(drop);
    let binary = pin.unwrap_or_default();
    lost::answered(send, |mut send| {
        run_seat_with(
            kind,
            gate,
            start,
            &mut send,
            |prompt, start, bound, mut emit| {
                let pinned = Pinned {
                    services: services.clone(),
                    binary: &binary,
                    extra,
                    idempotency_key: start.idempotency_key.as_deref(),
                };
                let workdir = start.site.workdir.as_deref().unwrap_or_default();
                let scratch = start.site.scratch_dir.as_deref().map(Path::new);
                SeatInvocation {
                    kind,
                    pinned,
                    prompt,
                    start,
                    session,
                    secrets: bound.clone(),
                }
                .invoke_with_stager(&mut emit, |prompt| {
                    stage_prompt_for(prompt, workdir, scratch)
                })
            },
        );
    })
}

#[cfg(test)]
impl<'a> Pinned<'a> {
    pub(super) fn of(binary: &'a str, extra: &'a [String]) -> Self {
        Self {
            services: crate::DriverServices::default(),
            binary,
            extra,
            idempotency_key: None,
        }
    }
}
