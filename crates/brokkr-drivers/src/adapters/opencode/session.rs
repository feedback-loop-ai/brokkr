use std::io::Read;
use std::path::PathBuf;

use brokkr_core::seat::{
    is_clean_transcript_path, OPENCODE_TRANSCRIPT_KIND, TRANSCRIPT_SOURCE_CAP,
};

use super::super::escapes::without_ansi;
use super::super::{lost, AdapterKind, Ident, Invocation, LaunchHold, LaunchPlan, RootSession};
use super::export::{Export, WarmExport};
use super::{
    check_logs, decline_diagnostic, post_turn_result_error, result_path, spawn_fed_clean, Emitted,
    Fold, Plan, TurnError,
};
use crate::adapters::spawn::FoldDisposition;
use crate::adapters::stderr::StderrEnd;
use crate::drivers::kept_rejoin::{
    checked_decline, checked_retraction, masks, publish_decline, Decline,
};
use crate::drivers::opencode::launch::{LaunchError, Store, INVOCATION_FLAGS, REJOIN};
use crate::drivers::{ArgvBuilder, LaunchContext};
use crate::{secret, transcript::Transcript};

pub(crate) fn kept_directory(store: &Store, id: &str) -> Result<PathBuf, LaunchError> {
    let bytes = store.retained_export().map_err(LaunchError::KeptStore)?;
    let export = Export::read(&bytes, id).map_err(|_| LaunchError::Target)?;
    let directory = export.directory();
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

pub(super) enum TurnProof {
    Cold { version: Option<String> },
    Warm(Box<RejoinProof>),
}

impl TurnProof {
    pub(super) fn prepare(
        plan: &mut Plan,
        ctx: &LaunchContext<'_>,
        observed_version: Option<String>,
    ) -> Result<Self, TurnError> {
        let observed = REJOIN.observed(plan.qualify, observed_version);
        let Some(id) = plan.offered.clone() else {
            return Ok(Self::Cold {
                version: observed.ok(),
            });
        };
        let version = match observed {
            Ok(version) => version,
            Err(reason) => {
                plan.decline_rejoin(ctx.bin, reason)?;
                return Ok(Self::Cold { version: None });
            }
        };
        match preflight(plan, ctx, &id) {
            Ok(before) => prepare_warm(plan, ctx, &id, version, before),
            Err(error) if is_preflight_decline(&error) => {
                plan.decline_rejoin(ctx.bin, Decline::instance_changed(error))?;
                Ok(Self::Cold {
                    version: Some(version),
                })
            }
            Err(error) => Err(error),
        }
    }

    pub(super) fn complete(
        &self,
        plan: &Plan,
        ctx: &LaunchContext<'_>,
        fold: &Fold,
        emit: &mut dyn FnMut(&Emitted),
    ) -> Result<ConfirmedTurn, TurnError> {
        let fetched = export_bytes(plan, ctx, &fold.session);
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
        match self {
            Self::Cold { .. } => {
                let bytes = fetched?;
                let export = Export::read(&bytes, &fold.session)?;
                if plan.transcript {
                    plan.store.require_database()?;
                    export.verify_turn(&plan.directory, None, message)?;
                }
                Ok((bytes, export))
            }
            Self::Warm(rejoin) => {
                match Export::check_warm(fetched, &fold.session, &plan.directory, &rejoin.before)? {
                    WarmExport::Confirmed(bytes, export) => {
                        plan.store.require_database()?;
                        export.verify_appended(Some(&rejoin.before), message)?;
                        Ok((bytes, export))
                    }
                    WarmExport::Declined(mismatch) => {
                        let decline = Decline::instance_changed(mismatch.error());
                        decline_after_turn(&rejoin.retraction, &decline, ctx.bindings, emit)?;
                        Err(post_turn_result_error(result_path(ctx.input), mismatch))
                    }
                }
            }
        }
    }

    fn version(&self) -> Option<String> {
        match self {
            Self::Cold { version } => version.clone(),
            Self::Warm(rejoin) => Some(rejoin.version.clone()),
        }
    }
}

fn prepare_warm(
    plan: &mut Plan,
    ctx: &LaunchContext<'_>,
    id: &str,
    version: String,
    before: Export,
) -> Result<TurnProof, TurnError> {
    let decline_probe = Decline::instance_changed(TurnError::ExportHistory);
    let retraction = checked_retraction(
        AdapterKind::Opencode,
        OPENCODE_TRANSCRIPT_KIND,
        id,
        &version,
        ctx.bindings,
        TurnError::MaskedAddress,
    );
    let decline_ok = checked_decline(
        AdapterKind::Opencode,
        OPENCODE_TRANSCRIPT_KIND,
        &decline_probe,
        ctx.bindings,
        TurnError::MaskedAddress,
    );
    match (retraction, decline_ok) {
        (Ok(retraction), Ok(_)) => Ok(TurnProof::Warm(Box::new(RejoinProof {
            version,
            before,
            retraction,
        }))),
        _ => {
            plan.decline_rejoin(ctx.bin, Decline::Restrictions)?;
            Ok(TurnProof::Cold {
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

fn preflight(plan: &Plan, ctx: &LaunchContext<'_>, id: &str) -> Result<Export, TurnError> {
    let bytes = lost::observing(|| export_bytes(plan, ctx, id))?;
    let export = Export::read(&bytes, id)?;
    if export.directory() != plan.directory {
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

impl ConfirmedTurn {
    pub(super) fn publish(
        &self,
        plan: &Plan,
        ctx: &LaunchContext<'_>,
        id: String,
        invocation: &mut Invocation,
        emit: &mut dyn FnMut(&Emitted),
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
        let resumed = plan.offered.is_some();
        let launch = hold.build_launch_row(resumed, root.as_ref(), address.as_ref());
        check_address(&launch, &transcript, ctx.bindings)?;
        hold.confirm_deferred(&Ident::from_offered(&id));
        hold.publish_settled(root, address, &mut |row| emit(row));
        transcript.finish(&mut invocation.session_meta, &mut |row| emit(row));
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

fn export_bytes(plan: &Plan, ctx: &LaunchContext<'_>, id: &str) -> Result<Vec<u8>, TurnError> {
    let argv = ArgvBuilder::new(ctx.bin)
        .args(["session", "export"])
        .args(INVOCATION_FLAGS)
        .arg(id)
        .build();
    plan.check_isolation()?;
    let mut fed = spawn_fed_clean(&argv, "", &plan.directory, &plan.env, ctx.bindings)?;
    let (output, halted) = read_export(fed.take_stdout());
    let (status, stderr) = fed.conclude(FoldDisposition::of(halted, true))?;
    // Export descendants can keep the pipe open after the direct child exits.
    let captured = stderr.take(true);
    check_logs(captured.bytes(), plan.boxed)?;
    complete_capture(halted, captured.end())?;
    if !status.success() {
        return Err(failed_export(captured.bytes(), id));
    }
    Ok(output)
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

fn read_export(stdout: impl Read) -> (Vec<u8>, bool) {
    let mut output = Vec::new();
    let read = stdout
        .take(TRANSCRIPT_SOURCE_CAP + 1)
        .read_to_end(&mut output);
    let halted = read.is_err() || output.len() as u64 > TRANSCRIPT_SOURCE_CAP;
    (output, halted)
}

fn complete_capture(halted: bool, end: &StderrEnd) -> Result<(), TurnError> {
    if halted || !matches!(end, StderrEnd::Eof) {
        return Err(TurnError::Export);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
