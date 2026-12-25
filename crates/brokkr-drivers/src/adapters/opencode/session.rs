use std::path::PathBuf;
use std::time::Duration;

use brokkr_protocol::process::MonoInstant;

use brokkr_core::seat::{
    is_clean_transcript_path, OPENCODE_TRANSCRIPT_KIND, TRANSCRIPT_SOURCE_CAP,
};

use super::super::escapes::without_ansi;
use super::super::{
    lost, stop_harness, AdapterKind, Invocation, LaunchHold, LaunchPlan, RootSession,
};
use super::export::{Export, WarmExport};
use super::{
    check_logs, decline_diagnostic, post_turn_result_error, result_path, Emitted, Fold, Plan,
    TurnError,
};
use crate::adapters::spawn::{
    read_bounded_pipe, spawn_draining_clean, wait_bounded_exit_with, BoundedStdout, CleanCommand,
    Spawned, StderrCapture,
};
use crate::adapters::stderr::{CapturedStderr, StderrEnd};

/// Independent wall-clock bound for one unarmed `opencode session export`
/// invocation (`attempt_deadline == None`): 30 s leaves ample margin over the
/// slowest recorded 2.5.1 export (`export-thinking-turn`, 5.78 s) while still
/// stopping a hung export when no runtime attempt deadline is armed.
///
/// When the runtime arms an attempt deadline (`ATTEMPT_DEADLINE_MONO_MS` in
/// `Start.input`), [`export_deadline`] gives the export the full remaining
/// monotonic budget ahead of [`crate::drivers::opencode::WATCHDOG_RESERVE`]
/// without clamping to 30 s.
const EXPORT_DEADLINE: Duration = Duration::from_secs(30);

/// Effective cutoff for `opencode session export` on `CLOCK_MONOTONIC`:
/// - Armed (`Some(usable)`): uses the full remaining usable budget ahead of
///   `WATCHDOG_RESERVE`, even when more than 30 s (or days) remain, so the
///   driver never cuts short an export the watchdog still allows.
/// - Unarmed (`None`): uses the independent `unarmed_limit`
///   (`EXPORT_DEADLINE`) counted from `started`.
fn export_deadline(
    started: MonoInstant,
    unarmed_limit: Duration,
    attempt_deadline: Option<MonoInstant>,
) -> MonoInstant {
    match attempt_deadline {
        Some(usable) => usable,
        None => started.saturating_add(unarmed_limit),
    }
}

/// Byte bound for one `opencode session export` stdout stream, matching the
/// workspace's single transcript source cap (`TRANSCRIPT_SOURCE_CAP`).
const EXPORT_OUTPUT_CAP: usize = TRANSCRIPT_SOURCE_CAP as usize;

#[derive(Clone, Copy, Debug)]
struct ExportLimits {
    deadline: Duration,
    output_cap: usize,
}

impl ExportLimits {
    const DEFAULT: Self = Self {
        deadline: EXPORT_DEADLINE,
        output_cap: EXPORT_OUTPUT_CAP,
    };
}
use crate::drivers::kept_rejoin::{
    checked_decline, checked_retraction, masks, publish_decline, settle_launch, Decline,
};
use crate::drivers::opencode::launch::{LaunchError, Store, INVOCATION_FLAGS, REJOIN};
use crate::drivers::{ArgvBuilder, LaunchContext};
use crate::{secret, transcript::Transcript};

pub(crate) fn kept_directory(store: &Store, id: &str) -> Result<PathBuf, LaunchError> {
    let bytes = store.retained_export().map_err(LaunchError::KeptStore)?;
    let export = Export::read(&bytes, id).map_err(|_| LaunchError::Target)?;
    let directory = export.directory().ok_or(LaunchError::Target)?;
    if !directory.is_absolute() || !directory.to_str().is_some_and(is_clean_transcript_path) {
        return Err(LaunchError::Target);
    }
    Ok(directory.to_path_buf())
}

pub(super) struct RejoinProof {
    version: String,
    before: Export,
    retraction: Emitted,
}

enum TurnMode {
    Cold { version: Option<String> },
    Warm(Box<RejoinProof>),
}

pub(super) struct TurnProof {
    mode: TurnMode,
    attempt_deadline: Option<MonoInstant>,
}

impl TurnProof {
    pub(super) fn prepare(
        plan: &mut Plan,
        ctx: &LaunchContext<'_>,
        observed_version: Option<String>,
        attempt_deadline: Option<MonoInstant>,
    ) -> Result<Self, TurnError> {
        let observed = REJOIN.observed(plan.qualify, observed_version);
        let mode = match plan.offered.clone() {
            None => TurnMode::Cold {
                version: observed.ok(),
            },
            Some(id) => match observed {
                Err(reason) => {
                    plan.decline_rejoin(ctx.bin, reason)?;
                    TurnMode::Cold { version: None }
                }
                Ok(version) => match preflight(plan, ctx, &id, attempt_deadline) {
                    Ok(before) => prepare_warm(plan, ctx, &id, version, before)?,
                    Err(error) if is_preflight_decline(&error) => {
                        plan.decline_rejoin(ctx.bin, Decline::instance_changed(error))?;
                        TurnMode::Cold {
                            version: Some(version),
                        }
                    }
                    Err(error) => return Err(error),
                },
            },
        };
        Ok(Self {
            mode,
            attempt_deadline,
        })
    }

    pub(super) fn complete(
        &self,
        plan: &Plan,
        ctx: &LaunchContext<'_>,
        fold: &Fold,
        emit: &mut dyn FnMut(&Emitted),
    ) -> Result<ConfirmedTurn, TurnError> {
        let fetched = export_bytes(plan, ctx, &fold.session, self.attempt_deadline);
        let (bytes, export) = self.verify_post_turn(fetched, plan, ctx, fold, emit)?;
        export.verify_pin(&plan.pin)?;
        if plan.transcript {
            plan.store.publish(&bytes).map_err(TurnError::Keep)?;
        }
        Ok(ConfirmedTurn {
            version: self.version(),
        })
    }

    fn verify_post_turn(
        &self,
        fetched: Result<Vec<u8>, TurnError>,
        plan: &Plan,
        ctx: &LaunchContext<'_>,
        fold: &Fold,
        emit: &mut dyn FnMut(&Emitted),
    ) -> Result<(Vec<u8>, Export), TurnError> {
        let message = fold.finished_message.as_deref();
        match &self.mode {
            TurnMode::Cold { .. } => {
                let bytes = fetched?;
                let export = Export::read(&bytes, &fold.session)?;
                if plan.transcript {
                    plan.store.require_database()?;
                    export.verify_turn(&plan.directory, None, message)?;
                }
                Ok((bytes, export))
            }
            TurnMode::Warm(rejoin) => {
                match Export::check_warm(
                    fetched,
                    &fold.session,
                    &plan.directory,
                    &rejoin.before,
                    message,
                )? {
                    WarmExport::Confirmed(bytes, export) => {
                        plan.store.require_database()?;
                        Ok((bytes, export))
                    }
                    WarmExport::Declined(mismatch) => {
                        let decline = Decline::instance_changed(mismatch.error());
                        decline_after_turn(
                            &rejoin.retraction,
                            &decline,
                            &ctx.secrets.current(),
                            emit,
                        )?;
                        Err(post_turn_result_error(result_path(ctx.input), mismatch))
                    }
                }
            }
        }
    }

    fn version(&self) -> Option<String> {
        match &self.mode {
            TurnMode::Cold { version } => version.clone(),
            TurnMode::Warm(rejoin) => Some(rejoin.version.clone()),
        }
    }
}

fn prepare_warm(
    plan: &mut Plan,
    ctx: &LaunchContext<'_>,
    id: &str,
    version: String,
    before: Export,
) -> Result<TurnMode, TurnError> {
    let decline_probe = Decline::instance_changed(TurnError::ExportHistory);
    let bindings = ctx.secrets.current();
    let retraction = checked_retraction(
        AdapterKind::Opencode,
        OPENCODE_TRANSCRIPT_KIND,
        id,
        &version,
        &bindings,
        TurnError::MaskedAddress,
    );
    let decline_ok = checked_decline(
        AdapterKind::Opencode,
        OPENCODE_TRANSCRIPT_KIND,
        &decline_probe,
        &bindings,
        TurnError::MaskedAddress,
    );
    match (retraction, decline_ok) {
        (Ok(retraction), Ok(_)) => Ok(TurnMode::Warm(Box::new(RejoinProof {
            version,
            before,
            retraction,
        }))),
        _ => {
            plan.decline_rejoin(ctx.bin, Decline::Restrictions)?;
            Ok(TurnMode::Cold {
                version: Some(version),
            })
        }
    }
}

fn is_preflight_decline(error: &TurnError) -> bool {
    matches!(
        error,
        TurnError::ExportMissing
            | TurnError::ExportSession
            | TurnError::ExportDirectory
            | TurnError::ExportHistory
            | TurnError::ExportModel
            | TurnError::Substitution { .. }
            | TurnError::Keep(_)
    )
}

fn decline_after_turn(
    retraction: &Emitted,
    decline: &Decline,
    bindings: &[secret::BoundSecret],
    emit: &mut dyn FnMut(&Emitted),
) -> Result<(), TurnError> {
    eprintln!("{}", decline_diagnostic(decline, bindings));
    emit(retraction);
    publish_decline(
        AdapterKind::Opencode,
        OPENCODE_TRANSCRIPT_KIND,
        Some(decline),
        bindings,
        emit,
        TurnError::MaskedAddress,
    )
}

pub(super) fn preflight(
    plan: &Plan,
    ctx: &LaunchContext<'_>,
    id: &str,
    attempt_deadline: Option<MonoInstant>,
) -> Result<Export, TurnError> {
    let bytes = lost::observing(|| export_bytes(plan, ctx, id, attempt_deadline))?;
    let export = Export::read(&bytes, id)?;
    if export.directory() != Some(plan.directory.as_path()) {
        return Err(TurnError::ExportDirectory);
    }
    let retained = plan.store.retained_export().map_err(TurnError::Keep)?;
    let retained = Export::read(&retained, id)?;
    export.require_history(&retained)?;
    export.verify_pin(&plan.pin)?;
    Ok(export)
}

fn launch_hold(plan: &Plan) -> LaunchHold {
    let refusal = plan.decline.as_ref().map(Decline::token);
    let mut launch = LaunchPlan::cold(Vec::new(), OPENCODE_TRANSCRIPT_KIND, refusal);
    launch.rejoining = plan.offered.clone();
    LaunchHold::new("opencode", launch)
}

/// Construct and publish a root only after both provider surfaces agree.
pub(super) struct ConfirmedTurn {
    version: Option<String>,
}

type AddressCheck<'a> =
    dyn FnMut(&Emitted, &Transcript, &[secret::BoundSecret]) -> Result<(), TurnError> + 'a;

impl ConfirmedTurn {
    pub(super) fn publish(
        &self,
        plan: &Plan,
        ctx: &LaunchContext<'_>,
        id: String,
        invocation: &mut Invocation,
        emit: &mut dyn FnMut(&Emitted),
    ) -> Result<(), TurnError> {
        self.publish_with(plan, ctx, id, invocation, emit, &mut check_address)
    }

    fn publish_with(
        &self,
        plan: &Plan,
        ctx: &LaunchContext<'_>,
        id: String,
        invocation: &mut Invocation,
        emit: &mut dyn FnMut(&Emitted),
        check: &mut AddressCheck<'_>,
    ) -> Result<(), TurnError> {
        let mut hold = launch_hold(plan);
        let mut transcript = Transcript::none();
        let mut root = None;
        let mut address = None;
        if plan.transcript {
            transcript = Transcript::opencode(plan.store.home.clone(), id.clone());
            let value = transcript.value();
            root = self.version.as_ref().map(|version| {
                RootSession::new(OPENCODE_TRANSCRIPT_KIND, id.clone(), version.clone(), true)
            });
            address = Some(value);
        }
        hold.confirm_deferred(&crate::adapters::row::Ident::from_offered(&id));
        let launch = hold.settle(root, address);
        check(&launch, &transcript, &ctx.secrets.current())?;
        settle_launch(&launch, &mut transcript, &mut invocation.session_meta, emit);
        invocation.launch = hold.terminal();
        Ok(())
    }
}

fn check_address(
    launch: &Emitted,
    transcript: &Transcript,
    bindings: &[secret::BoundSecret],
) -> Result<(), TurnError> {
    if masks(AdapterKind::Opencode, launch, bindings)
        || masks(AdapterKind::Opencode, &transcript.emitted(), bindings)
    {
        return Err(TurnError::MaskedAddress);
    }
    Ok(())
}

fn export_bytes(
    plan: &Plan,
    ctx: &LaunchContext<'_>,
    id: &str,
    attempt_deadline: Option<MonoInstant>,
) -> Result<Vec<u8>, TurnError> {
    export_bytes_with(plan, ctx, id, attempt_deadline, ExportLimits::DEFAULT)
}

fn export_bytes_with(
    plan: &Plan,
    ctx: &LaunchContext<'_>,
    id: &str,
    attempt_deadline: Option<MonoInstant>,
    limits: ExportLimits,
) -> Result<Vec<u8>, TurnError> {
    let started = MonoInstant::now();
    let deadline = export_deadline(started, limits.deadline, attempt_deadline);
    if started >= deadline {
        return Err(TurnError::ExportTimedOut);
    }
    let argv = ArgvBuilder::new(ctx.bin)
        .args(["session", "export"])
        .args(INVOCATION_FLAGS)
        .arg(id)
        .build();
    plan.check_isolation()?;
    let (mut child, stderr) = spawn_draining_clean(CleanCommand {
        command: &argv,
        workdir: &plan.directory,
        env: &plan.env,
        bindings: &ctx.secrets.current(),
    })?;
    let mut stdout = child.stdout.take().expect("piped");
    let read = read_bounded_pipe(&mut stdout, deadline, limits.output_cap);
    drop(stdout);
    finish_export(&mut child, stderr, read, deadline, plan.boxed, id)
}

fn finish_export(
    child: &mut Spawned,
    stderr: StderrCapture,
    read: BoundedStdout,
    deadline: MonoInstant,
    boxed: bool,
    id: &str,
) -> Result<Vec<u8>, TurnError> {
    finish_export_with(
        child,
        stderr,
        read,
        deadline,
        boxed,
        id,
        StderrCapture::take_until,
    )
}

fn finish_export_with(
    child: &mut Spawned,
    stderr: StderrCapture,
    read: BoundedStdout,
    deadline: MonoInstant,
    boxed: bool,
    id: &str,
    take_stderr: impl FnOnce(StderrCapture, MonoInstant) -> CapturedStderr,
) -> Result<Vec<u8>, TurnError> {
    let outcome = match read {
        BoundedStdout::Complete(bytes) => {
            match wait_bounded_exit_with(|| child.try_wait(), deadline) {
                Some(status) => Ok((bytes, status)),
                None => Err(TurnError::ExportTimedOut),
            }
        }
        BoundedStdout::TimedOut => Err(TurnError::ExportTimedOut),
        BoundedStdout::ExceededCap => Err(TurnError::ExportTooLarge),
        BoundedStdout::ReadError => Err(TurnError::Export),
    };
    let captured = match &outcome {
        Ok(_) => take_stderr(stderr, deadline),
        Err(_) => {
            let _ = stop_harness(child);
            stderr.take(true)
        }
    };
    check_logs(captured.bytes(), boxed)?;
    let (bytes, status) = outcome?;
    if !matches!(captured.end(), StderrEnd::Eof) {
        return Err(TurnError::Export);
    }
    if !status.success() {
        return Err(failed_export(captured.bytes(), id));
    }
    Ok(bytes)
}

fn failed_export(stderr: &[u8], id: &str) -> TurnError {
    let text = without_ansi(&String::from_utf8_lossy(stderr));
    let missing = format!("Session not found: {id}");
    if text.lines().any(|line| line == missing) {
        TurnError::ExportMissing
    } else {
        TurnError::Export
    }
}

#[cfg(test)]
mod tests;
