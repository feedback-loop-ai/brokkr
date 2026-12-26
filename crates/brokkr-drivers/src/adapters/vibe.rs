//! Fold Mistral Vibe's stream and export.json into one verified seat turn.

use std::fs::{File, Metadata, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;

use serde_json::{json, Map, Value};

use self::fold::Fold;
use self::wire::{Export, Outcome};
use super::escapes::{plain_evidence, without_ansi};
use super::spawn::{spawn_null_clean, CleanCommand, ConcludeError, Unstarted};
use super::stderr::{CapturedStderr, StderrEnd};
use super::step::{Emitted, Step};
use super::stream_turn::{streamed_lines, Line};
use super::{AdapterKind, Invocation, LaunchHold, LaunchPlan, LaunchTerminal, RootSession};
use crate::drivers::kept_rejoin::{masks, publish_decline, settle_launch, track_launch, Decline};
use crate::drivers::secret_mask::StagedRefreshError;
use crate::drivers::vibe::launch::{self, Plan};
use crate::drivers::vibe::VERSION;
use crate::drivers::LaunchContext;
use crate::secret;
use crate::PreSessionRefusal;
use brokkr_core::seat::VIBE_TRANSCRIPT_KIND;

mod export;
mod fold;
mod wire;

#[cfg(test)]
mod oidc_tests;
#[cfg(test)]
mod tests;

const EXPORT_LIMIT: u64 = 4 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub(crate) enum TurnError {
    #[error("vibe wrote an unreadable stream row")]
    Row,
    #[error("vibe stream row content is not a string")]
    Content,
    #[error("vibe stream does not name one valid session")]
    Session,
    #[error("vibe stream session differs from the offered session")]
    OfferedSession,
    #[error("vibe export could not be read for the turn")]
    Export,
    #[error("vibe export schema version {0} is not 1")]
    SchemaVersion(u32),
    #[error("vibe export version '{found}' differs from measured {measured}")]
    Version {
        found: String,
        measured: &'static str,
    },
    #[error("vibe installed version '{observed}' differs from export version '{export}'")]
    ProbeVersion { observed: String, export: String },
    #[error("vibe export session id does not match the turn")]
    ExportSession,
    #[error("vibe export outcome '{outcome}' does not match exit code {exit_code}")]
    OutcomeExit {
        outcome: &'static str,
        exit_code: i32,
    },
    #[error("vibe export usage is inconsistent")]
    Usage,
    #[error("vibe export finished without a step")]
    NoSteps,
    #[error("vibe served model '{served}', expected '{expected}'")]
    Substitution { expected: String, served: String },
    #[error("vibe stream could not be read to its end")]
    Unread,
    #[error("vibe stream did not reach stderr EOF")]
    Stderr,
    #[error("vibe result path already existed before the turn started")]
    StaleResult,
    #[error("vibe result path is not a regular file")]
    NonFileResult,
    #[error("vibe could not stage or verify the OIDC credential: {0}")]
    Staged(#[from] StagedRefreshError),
    #[error("vibe stream did not confirm the offered session")]
    UnconfirmedResume,
    #[error("vibe rejoin or publication address is masked by a bound secret")]
    MaskedAddress,
    #[error(transparent)]
    Launch(#[from] launch::Error),
    #[error(transparent)]
    Spawn(#[from] Unstarted),
    #[error(transparent)]
    Conclude(#[from] ConcludeError),
}

/// Run one planned Vibe launch to its settled invocation.
pub(crate) fn invoke(
    mut plan: Plan,
    ctx: &LaunchContext<'_>,
    observed_version: Option<String>,
    emit: &mut dyn FnMut(&Emitted),
) -> Result<Invocation, TurnError> {
    let (outcome, started) = track_launch(emit, |emit| {
        run_turn(&mut plan, ctx, observed_version, emit)
    });
    plan.absorb_oidc_masks(ctx);
    let decline = if !started {
        let bindings = ctx.secrets.current();
        publish_decline(
            AdapterKind::Vibe,
            VIBE_TRANSCRIPT_KIND,
            plan.decline.as_ref(),
            &bindings,
            &mut *emit,
            TurnError::MaskedAddress,
        )
    } else {
        Ok(())
    };
    let verified = ctx.secrets.verify_staged().map_err(TurnError::Staged);
    plan.sync_oidc_reverted(ctx);
    plan.sync_refreshed_oidc();
    decline?;
    verified?;
    outcome
}

fn run_turn(
    plan: &mut Plan,
    ctx: &LaunchContext<'_>,
    observed_version: Option<String>,
    emit: &mut dyn FnMut(&Emitted),
) -> Result<Invocation, TurnError> {
    if plan.offered.is_some() && observed_version.as_deref() != Some(VERSION) {
        plan.decline_rejoin(ctx.bin, ctx, Decline::Version)?;
    }
    if let Some(decline) = &plan.decline {
        eprintln!("{}", decline_diagnostic(decline, &ctx.secrets.current()));
    }
    require_absent(ctx.input)?;
    plan.prepare_oidc_for_turn(ctx);
    let _oidc_watch = plan.start_oidc_watch();
    let bindings = ctx.secrets.current();
    let child = spawn_null_clean(CleanCommand {
        command: &plan.argv,
        env: &plan.env,
        workdir: &plan.directory,
        bindings: &bindings,
    })?;
    drop(bindings);
    let mut fold = Fold::new(&plan.session_id, plan.offered.as_deref(), &plan.seen_turns);
    let mut fault = None;
    let mut read = |fold: &mut Fold, bytes: &[u8]| {
        plan.absorb_oidc_masks(ctx);
        let result = fold.read_settled(bytes, emit, &mut |turn_id| {
            plan.record_turn_id(turn_id).map_err(TurnError::from)
        });
        plan.sync_oidc_reverted(ctx);
        plan.sync_refreshed_oidc();
        match result {
            Ok(()) => Line::Read,
            Err(error) => {
                fault = Some(error);
                Line::Unsettled
            }
        }
    };
    let turn = streamed_lines(child, &mut fold, &mut read, |_| false)?;
    ctx.secrets.refresh();
    plan.sync_oidc_reverted(ctx);
    drop(_oidc_watch);
    plan.absorb_oidc_masks(ctx);
    if let Some(error) = fault {
        return Err(error);
    }
    settle_turn(plan, ctx, &fold, &turn, observed_version, emit)
}

fn settle_turn(
    plan: &Plan,
    ctx: &LaunchContext<'_>,
    fold: &Fold,
    turn: &super::stream_turn::Turn,
    observed_version: Option<String>,
    emit: &mut dyn FnMut(&Emitted),
) -> Result<Invocation, TurnError> {
    require_stream(turn)?;
    // Authoritatively verify the staged credential before any child-derived
    // text is masked or printed, so a truncated refresh cannot leak a token
    // through a warning or stderr under the previous mask.
    if let Err(err) = ctx.secrets.verify_staged() {
        plan.sync_oidc_reverted(ctx);
        return Err(TurnError::Staged(err));
    }
    let stderr = {
        let bindings = ctx.secrets.current();
        masked_stderr(turn, &bindings)
    };
    // A rejoin the stream never confirmed ends lost for every exit path,
    // including a failure or a refusal the child classified itself: an
    // unconfirmed rejoin is never a retryable pre-session refusal.
    if plan.offered.is_some() && !fold.confirmed() {
        return Err(TurnError::UnconfirmedResume);
    }
    if turn.exit_code < 0 {
        return Ok(signal_invocation(turn.exit_code, stderr));
    }
    let export = read_export(plan)?;
    if let Some(observed) = observed_version.as_deref() {
        if observed != export.vibe_version {
            return Err(TurnError::ProbeVersion {
                observed: observed.to_owned(),
                export: export.vibe_version.clone(),
            });
        }
    }
    export::verify(&export, plan.pin.served, &plan.session_id, turn.exit_code)?;
    log_warnings(&export, &ctx.secrets.current());
    if export.outcome != Outcome::Finished {
        return settle_non_finished(
            plan,
            ctx,
            fold,
            NonFinished {
                exit_code: turn.exit_code,
                export: &export,
                observed_version: observed_version.as_deref(),
                stderr,
            },
            emit,
        );
    }
    let answer = secret::mask_projected(fold.answer(), &ctx.secrets.current());
    let mut invocation = crate::drivers::success_invocation(
        export::session_meta(&export),
        stderr,
        Some(Value::String(answer)),
    );
    publish(
        plan,
        ctx,
        &export.session_id,
        observed_version.as_deref(),
        &mut invocation,
        emit,
    )?;
    emit(&Emitted::new(Step::TurnCompleted, json!({"turn": 1})));
    Ok(invocation)
}

struct NonFinished<'a> {
    exit_code: i32,
    export: &'a wire::Export,
    observed_version: Option<&'a str>,
    stderr: String,
}

fn settle_non_finished(
    plan: &Plan,
    ctx: &LaunchContext<'_>,
    fold: &Fold,
    turn: NonFinished<'_>,
    emit: &mut dyn FnMut(&Emitted),
) -> Result<Invocation, TurnError> {
    let worked = fold.started() || export::shows_work(turn.export);
    if worked || matches!(turn.export.outcome, Outcome::Aborted | Outcome::Terminated) {
        let bindings = ctx.secrets.current();
        let diagnostic = export::diagnostic(turn.export, &bindings);
        let session_meta = export::failure_meta(turn.export, &diagnostic, fold.started());
        let mut invocation =
            failure_invocation(turn.exit_code, session_meta, diagnostic, turn.stderr);
        if plan.transcript && fold.confirmed() {
            publish(
                plan,
                ctx,
                &turn.export.session_id,
                turn.observed_version,
                &mut invocation,
                emit,
            )?;
        }
        return Ok(invocation);
    }
    let bindings = ctx.secrets.current();
    let refusal = export::refusal(turn.export, &bindings);
    Ok(refusal_invocation(turn.exit_code, refusal, turn.stderr))
}

fn publish(
    plan: &Plan,
    ctx: &LaunchContext<'_>,
    session_id: &str,
    observed_version: Option<&str>,
    invocation: &mut Invocation,
    emit: &mut dyn FnMut(&Emitted),
) -> Result<(), TurnError> {
    let mut launch = LaunchPlan::cold(
        Vec::new(),
        VIBE_TRANSCRIPT_KIND,
        plan.decline.as_ref().map(Decline::token),
    );
    launch.rejoining = plan.offered.clone();
    let mut hold = LaunchHold::new("vibe", launch);
    let mut transcript = crate::transcript::Transcript::none();
    let mut root = None;
    let mut address = None;
    if plan.transcript {
        transcript = crate::transcript::Transcript::vibe(plan.vibe_home.clone(), session_id);
        let value = transcript.value();
        // A turn that observed no identifier has nothing that would filter
        // replayed history, and an unqualified rejoin or a missing declared
        // root kind must not advertise a persistent root to offer.
        root = launch::REJOIN
            .observed(plan.qualify, observed_version.map(str::to_owned))
            .ok()
            .filter(|_| !plan.seen_turns.is_empty())
            .map(|version| {
                RootSession::new(VIBE_TRANSCRIPT_KIND, session_id.to_owned(), version, true)
            });
        address = Some(value);
    }
    let row = hold.build_launch_row(plan.offered.is_some(), root.as_ref(), address.as_ref());
    {
        let bindings = ctx.secrets.current();
        let row_masked = masks(AdapterKind::Vibe, &row, &bindings);
        let transcript_masked = masks(AdapterKind::Vibe, &transcript.emitted(), &bindings);
        if row_masked || transcript_masked {
            return Err(TurnError::MaskedAddress);
        }
    }
    settle_launch(
        &mut hold,
        &mut transcript,
        root,
        address,
        session_id,
        &mut invocation.session_meta,
        emit,
    );
    invocation.launch = hold.terminal();
    Ok(())
}

fn require_stream(turn: &super::stream_turn::Turn) -> Result<(), TurnError> {
    if turn.unread {
        return Err(TurnError::Unread);
    }
    require_eof(&turn.captured)
}

fn require_eof(captured: &CapturedStderr) -> Result<(), TurnError> {
    if matches!(captured.end(), StderrEnd::Eof) {
        Ok(())
    } else {
        Err(TurnError::Stderr)
    }
}

fn read_export(plan: &Plan) -> Result<Export, TurnError> {
    let path = plan.out_dir.join("export.json");
    let meta = std::fs::symlink_metadata(&path).map_err(|_| TurnError::Export)?;
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)
        .map_err(|_| TurnError::Export)?;
    let bytes = read_export_buffer(&meta, &mut file)?;
    export::read_export(&bytes)
}

/// Refuse an export that is not a regular file or is too large before
/// reading a byte, then read at most one byte past the limit so a sparse or
/// growing file can never allocate past the bound.
fn read_export_buffer(meta: &Metadata, file: &mut File) -> Result<Vec<u8>, TurnError> {
    if !meta.file_type().is_file() || meta.len() > EXPORT_LIMIT {
        return Err(TurnError::Export);
    }
    let mut bytes = Vec::new();
    (&mut *file)
        .take(EXPORT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| TurnError::Export)?;
    if bytes.len() as u64 > EXPORT_LIMIT {
        return Err(TurnError::Export);
    }
    Ok(bytes)
}

fn require_absent(input: &Value) -> Result<(), TurnError> {
    let Some(path) = input.get("result_path").and_then(Value::as_str) else {
        return Ok(());
    };
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(meta) if meta.file_type().is_file() => Err(TurnError::StaleResult),
        Ok(_) => Err(TurnError::NonFileResult),
        Err(_) => Err(TurnError::StaleResult),
    }
}

fn log_warnings(export: &Export, bindings: &[secret::BoundSecret]) {
    for warning in &export.warnings {
        let words = without_ansi(warning);
        eprintln!("vibe warning: {}", secret::mask_projected(&words, bindings));
    }
}

fn masked_stderr(turn: &super::stream_turn::Turn, bindings: &[secret::BoundSecret]) -> String {
    turn.captured.evidence(|raw| plain_evidence(raw, bindings))
}

fn decline_diagnostic(decline: &Decline, bindings: &[secret::BoundSecret]) -> String {
    let words = without_ansi(&decline.to_string());
    format!(
        "vibe rejoin declined: {}",
        secret::mask_projected(&words, bindings)
    )
}

fn terminal_invocation(
    exit_code: i32,
    session_meta: Map<String, Value>,
    failure_diagnostic: String,
    stderr: String,
    refusal: Option<PreSessionRefusal>,
) -> Invocation {
    Invocation {
        exit_code,
        session_meta,
        notes: String::new(),
        failure_diagnostic,
        stderr,
        state: None,
        refusal,
        answer: None,
        launch: LaunchTerminal::Cold,
        result_exists: None,
    }
}

fn signal_invocation(exit_code: i32, stderr: String) -> Invocation {
    terminal_invocation(exit_code, Map::new(), String::new(), stderr, None)
}

fn failure_invocation(
    exit_code: i32,
    session_meta: Map<String, Value>,
    diagnostic: String,
    stderr: String,
) -> Invocation {
    terminal_invocation(exit_code, session_meta, diagnostic, stderr, None)
}

fn refusal_invocation(exit_code: i32, refusal: PreSessionRefusal, stderr: String) -> Invocation {
    terminal_invocation(exit_code, Map::new(), String::new(), stderr, Some(refusal))
}
