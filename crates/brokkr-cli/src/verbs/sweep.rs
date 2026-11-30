//! `brokkr queue sweep` (decision 0104 ruling 9, as R3 amends it): one pass
//! under the journal's dispatch lock, or a dry run that opens the journal
//! read-only, takes no hold and writes nothing. The verdicts and their
//! lines are brokkr-runtime's; this handler resolves the journal, takes
//! the lock for a pass, and paints each line through [`Safe`].

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{anyhow, Result};
use brokkr_protocol::hands::Keyed;
use brokkr_runtime::places::{PlacesError, FOLDER, STATE};
use brokkr_runtime::sweep::{self as sweep_run, SweepError};

use crate::cli_args::SweepArgs;
use crate::render::Safe;
use crate::{open_journal, Access, Exit};

/// Run one sweep command.
pub(crate) fn sweep(
    workspace: &Path,
    SweepArgs { dry, journal }: SweepArgs,
    out: &mut impl Write,
) -> Result<ExitCode> {
    let local = report_workspace(workspace, out)?;
    let db = journal.journal(workspace)?;
    let state = local
        .as_ref()
        .map(|(state, keyed)| (state.as_path(), keyed));
    let report = match dry {
        true => {
            let store = open_journal(&db, Access::Read)?;
            sweep_run::plan(&store, state)?
        }
        false => match pass(&db, state, out)? {
            Some(report) => report,
            None => return Ok(Exit::Failed.into()),
        },
    };
    out.write_all(report.lines_with(safe, dry).as_bytes())?;
    Ok(Exit::Completed.into())
}

/// One pass under the journal's dispatch lock. `None` is a removal that
/// completed while its sweep row did not: the report of every removal made
/// beside the refusal is painted here, and the caller exits non-zero rather
/// than claiming the pass recorded it.
fn pass(
    db: &Path,
    state: Option<sweep_run::Workspace<'_>>,
    out: &mut impl Write,
) -> Result<Option<sweep_run::Swept>> {
    let mut store = open_journal(db, Access::Append)?;
    let held = match brokkr_runtime::dispatch::take_dispatch(&mut store)? {
        Ok(held) => held,
        Err(refused) => return Err(anyhow!(refused)),
    };
    match sweep_run::pass_in(&mut store, &held, state) {
        Err(SweepError::Record { report, .. }) => {
            out.write_all(report.lines_with(safe, false).as_bytes())?;
            Ok(None)
        }
        // A report, or any other refusal, which is the caller's.
        passed => passed.map(Some).map_err(Into::into),
    }
}

/// Report a legacy link even when that link invalidates layout discovery
/// and the sweep cannot open a journal.
fn report_workspace(workspace: &Path, out: &mut impl Write) -> Result<Option<(PathBuf, Keyed)>> {
    let found = workspace_state(workspace);
    if let Some(state) = found.as_ref().err().and_then(refused_legacy_state) {
        out.write_all(sweep_run::legacy_lines_with(&state, safe).as_bytes())?;
    }
    found.map_err(Into::into)
}

/// A root whose adopter folder refused is still a name for the legacy
/// listing. The opener decides whether that component is a link.
pub(crate) fn refused_legacy_state(refused: &PlacesError) -> Option<PathBuf> {
    if let PlacesError::NotADirectory { root } = refused {
        return Some(root.join(FOLDER).join(STATE));
    }
    None
}

/// The invoking workspace's run state and its keyed root, whichever
/// journal it uses. A workspace without a layout has no session root.
pub(crate) fn workspace_state(workspace: &Path) -> Result<Option<(PathBuf, Keyed)>, PlacesError> {
    match brokkr_runtime::places::run_state(workspace) {
        Ok(state) => {
            let keyed = Keyed::of(&crate::hands::home(), &state);
            Ok(Some((state, keyed)))
        }
        Err(PlacesError::NoPlace { .. }) => Ok(None),
        Err(refused) => Err(refused),
    }
}

/// The safe renderer every operator line uses (#468).
fn safe(text: &str) -> String {
    Safe::new(text).as_str().to_string()
}

#[cfg(test)]
pub(super) mod tests;
