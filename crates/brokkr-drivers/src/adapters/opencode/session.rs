use std::io::Read;
use std::path::PathBuf;

use brokkr_core::seat::{
    is_clean_transcript_path, OPENCODE_TRANSCRIPT_KIND, TRANSCRIPT_SOURCE_CAP,
};

use super::super::{Ident, Invocation, LaunchHold, LaunchPlan, RootSession};
use super::export::Export;
use super::{spawn_fed_clean, without_ansi, Emitted, Fold, Plan, TurnError};
use crate::adapters::spawn::FoldDisposition;
use crate::adapters::stderr::{CapturedStderr, StderrEnd};
use crate::drivers::opencode::launch::{
    check_managed, measured_version, Decline, LaunchError, Store,
};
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

pub(super) fn session_missing(stderr: &[u8]) -> bool {
    without_ansi(&String::from_utf8_lossy(stderr))
        .lines()
        .any(|line| line.trim() == "Error: Session not found")
}

pub(super) struct TurnProof {
    before: Option<Export>,
    version: Option<String>,
}

impl TurnProof {
    pub(super) fn prepare(plan: &mut Plan, ctx: &LaunchContext<'_>) -> Result<Self, TurnError> {
        let version = observed_version(plan, ctx);
        let Some(id) = &plan.offered else {
            return Ok(Self {
                before: None,
                version,
            });
        };
        if version.is_none() {
            plan.decline_rejoin(ctx.bin, Decline::Version)?;
            return Ok(Self {
                before: None,
                version,
            });
        }
        let before = match preflight(plan, ctx, id) {
            Ok(export) => Some(export),
            Err(TurnError::UnknownSession) => return Err(TurnError::UnknownSession),
            Err(error) => {
                plan.decline_rejoin(ctx.bin, Decline::Export(error))?;
                None
            }
        };
        Ok(Self { before, version })
    }

    pub(super) fn complete(
        self,
        plan: &Plan,
        ctx: &LaunchContext<'_>,
        fold: &Fold,
    ) -> Result<ConfirmedTurn, TurnError> {
        let bytes = export_bytes(plan, ctx, &fold.session)?;
        let export = Export::read(&bytes, &fold.session)?;
        export.verify_pin(&plan.pin)?;
        if plan.transcript {
            plan.store.require_database()?;
            export.verify_turn(
                &plan.directory,
                self.before.as_ref(),
                fold.finished_part.as_ref(),
            )?;
            plan.store.publish(&bytes).map_err(TurnError::Keep)?;
        }
        Ok(ConfirmedTurn {
            version: self.version,
        })
    }
}

fn preflight(plan: &Plan, ctx: &LaunchContext<'_>, id: &str) -> Result<Export, TurnError> {
    let bytes = export_bytes(plan, ctx, id)?;
    let export = Export::read(&bytes, id)?;
    if export.directory() != plan.directory {
        return Err(TurnError::ExportDirectory);
    }
    export.verify_pin(&plan.pin)?;
    // The snapshot includes any unfinished work since the last confirmed turn.
    plan.store.publish(&bytes).map_err(TurnError::Keep)?;
    Ok(export)
}

fn launch_hold(plan: &Plan) -> LaunchHold {
    let refusal = plan.decline.as_ref().map(Decline::token);
    let mut launch = LaunchPlan::cold(Vec::new(), OPENCODE_TRANSCRIPT_KIND, refusal);
    launch.rejoining = plan.offered.clone();
    LaunchHold::new("opencode", launch)
}

pub(super) fn publish_decline(
    plan: &Plan,
    bindings: &[secret::BoundSecret],
    mut emit: impl FnMut(&Emitted),
) -> Result<(), TurnError> {
    if plan.decline.is_some() {
        let mut hold = launch_hold(plan);
        check_address(
            &hold.build_launch_row(false, None, None),
            &Transcript::none(),
            bindings,
        )?;
        hold.finish(&mut emit);
    }
    Ok(())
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
    let mut row = launch.row.clone();
    secret::mask_json(&mut row, bindings);
    let mut address = transcript.value();
    secret::mask_json(&mut address, bindings);
    if row != launch.row || address != transcript.value() {
        return Err(TurnError::MaskedAddress);
    }
    Ok(())
}

fn observed_version(plan: &Plan, ctx: &LaunchContext<'_>) -> Option<String> {
    if !plan.qualify {
        return None;
    }
    let argv = ArgvBuilder::new(ctx.bin).arg("--version").build();
    let (success, bytes, _) = super::super::lost::observing(|| capture(plan, ctx, &argv)).ok()?;
    super::super::parse_observed_version(&bytes)
        .filter(|version| success && version == measured_version())
}

fn export_bytes(plan: &Plan, ctx: &LaunchContext<'_>, id: &str) -> Result<Vec<u8>, TurnError> {
    let argv = ArgvBuilder::new(ctx.bin).args(["export", id]).build();
    let (success, bytes, stderr) = capture(plan, ctx, &argv)?;
    if !success && plan.offered.is_some() && session_missing(stderr.bytes()) {
        return Err(TurnError::UnknownSession);
    }
    success.then_some(bytes).ok_or(TurnError::Export)
}

fn capture(
    plan: &Plan,
    ctx: &LaunchContext<'_>,
    argv: &[String],
) -> Result<(bool, Vec<u8>, CapturedStderr), TurnError> {
    check_managed(&plan.managed)?;
    let mut fed = spawn_fed_clean(argv, "", &plan.directory, &plan.env, ctx.bindings)?;
    let mut output = Vec::new();
    let read = fed
        .take_stdout()
        .take(TRANSCRIPT_SOURCE_CAP + 1)
        .read_to_end(&mut output);
    let halted = read.is_err() || output.len() as u64 > TRANSCRIPT_SOURCE_CAP;
    let (status, stderr) = fed.conclude(FoldDisposition::of(halted, true))?;
    let captured = stderr.take(halted);
    complete_capture(halted, captured.end())?;
    Ok((status.success(), output, captured))
}

fn complete_capture(halted: bool, end: &StderrEnd) -> Result<(), TurnError> {
    if halted || !matches!(end, StderrEnd::Eof) {
        return Err(TurnError::Export);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::tests::binding;
    use crate::adapters::Step;

    #[test]
    fn opencode_export_capture_requires_unhalted_stdout_and_stderr_eof() {
        for (halted, end) in [(true, StderrEnd::Eof), (false, StderrEnd::Incomplete)] {
            assert!(matches!(
                complete_capture(halted, &end),
                Err(TurnError::Export)
            ));
        }
        complete_capture(false, &StderrEnd::Eof).unwrap();
    }

    #[test]
    fn opencode_refuses_to_publish_a_masked_session_address() {
        let home = PathBuf::from("/owned/open-code");
        let id = "ses_d9fec988dffegkFyftU7NRmQvj";
        let transcript = Transcript::opencode(home, id.into());
        let launch = Emitted::new(Step::HarnessStarted, serde_json::json!({"launch": "cold"}));
        assert!(matches!(
            check_address(&launch, &transcript, &[binding("SESSION", id)]),
            Err(TurnError::MaskedAddress)
        ));
    }
}
