use std::io::Read;
use std::path::{Path, PathBuf};

use brokkr_core::seat::{
    is_clean_transcript_path, OPENCODE_TRANSCRIPT_KIND, TRANSCRIPT_SOURCE_CAP,
};

use super::super::{AdapterKind, Ident, Invocation, LaunchHold, LaunchPlan, RootSession};
use super::export::Export;
use super::{check_logs, decline_diagnostic, spawn_fed_clean, Emitted, Fold, Plan, TurnError};
use crate::adapters::spawn::FoldDisposition;
use crate::adapters::stderr::StderrEnd;
use crate::drivers::kept_rejoin::{checked_retraction, masks, publish_decline, Decline};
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
            Ok(before) => {
                let retraction = checked_retraction(
                    AdapterKind::Opencode,
                    OPENCODE_TRANSCRIPT_KIND,
                    &id,
                    &version,
                    ctx.bindings,
                    TurnError::MaskedAddress,
                )?;
                Ok(Self::Warm(Box::new(RejoinProof {
                    version,
                    before,
                    retraction,
                })))
            }
            Err(error) => {
                plan.decline_rejoin(ctx.bin, Decline::instance_changed(error))?;
                Ok(Self::Cold {
                    version: Some(version),
                })
            }
        }
    }

    pub(super) fn complete(
        &self,
        plan: &Plan,
        ctx: &LaunchContext<'_>,
        fold: &Fold,
        emit: &mut dyn FnMut(&Emitted),
    ) -> Result<ConfirmedTurn, TurnError> {
        let bytes = export_bytes(plan, ctx, &fold.session)?;
        let export = Export::read(&bytes, &fold.session)?;
        if plan.transcript {
            plan.store.require_database()?;
            self.verify_turn(
                &export,
                &plan.directory,
                fold.finished_message.as_deref(),
                ctx.bindings,
                emit,
            )?;
        }
        export.verify_pin(&plan.pin)?;
        if plan.transcript {
            plan.store.publish(&bytes).map_err(TurnError::Keep)?;
        }
        Ok(ConfirmedTurn {
            version: self.version(),
        })
    }

    fn verify_turn(
        &self,
        export: &Export,
        directory: &Path,
        message: Option<&str>,
        bindings: &[secret::BoundSecret],
        emit: &mut dyn FnMut(&Emitted),
    ) -> Result<(), TurnError> {
        match self {
            Self::Cold { .. } => export.verify_turn(directory, None, message),
            Self::Warm(rejoin) => {
                match export.verify_turn(directory, Some(&rejoin.before), message) {
                    Err(TurnError::ExportHistory) => {
                        decline_after_turn(&rejoin.retraction, bindings, emit)?;
                        Err(TurnError::ExportHistory)
                    }
                    other => other,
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

fn decline_after_turn(
    retraction: &Emitted,
    bindings: &[secret::BoundSecret],
    emit: &mut dyn FnMut(&Emitted),
) -> Result<(), TurnError> {
    let decline = Decline::instance_changed(TurnError::ExportHistory);
    eprintln!("{}", decline_diagnostic(&decline, bindings));
    publish_decline(
        AdapterKind::Opencode,
        OPENCODE_TRANSCRIPT_KIND,
        Some(&decline),
        bindings,
        &mut *emit,
        TurnError::MaskedAddress,
    )?;
    emit(retraction);
    Ok(())
}

fn preflight(plan: &Plan, ctx: &LaunchContext<'_>, id: &str) -> Result<Export, TurnError> {
    let bytes = export_bytes(plan, ctx, id)?;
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
    let captured = stderr.take(halted);
    complete_capture(halted, captured.end())?;
    check_logs(captured.bytes(), plan.boxed)?;
    status.success().then_some(output).ok_or(TurnError::Export)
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
