//! `brokkr sweep` (decision 0104 ruling 9, as R3 amends it): one pass
//! under the journal's dispatch lock, or a dry run that opens the journal
//! read-only, takes no hold and writes nothing. The verdicts and their
//! lines are brokkr-runtime's; this handler resolves the journal, takes
//! the lock for a pass, and paints each line through [`Safe`].

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{anyhow, Result};
use brokkr_protocol::hands::Keyed;
use brokkr_runtime::places::PlacesError;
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
    let db = journal.journal(workspace)?;
    // #1091 ar12, M1: the workspace's own run state, wherever its journal
    // lives; a workspace with no place for one has none to reap.
    let state = match brokkr_runtime::places::run_state(workspace) {
        Ok(state) => Some(state),
        Err(PlacesError::NoPlace { .. }) => None,
        Err(refused) => return Err(refused.into()),
    };
    // #1091 ar14, W2: and its root under the person's protected per-user
    // root, where its hands and scratch stand.
    let keyed = state
        .as_deref()
        .map(|state| Keyed::of(&crate::hands::home(), state));
    let state = state.as_deref().zip(keyed.as_ref());
    let report = match dry {
        true => {
            let store = open_journal(&db, Access::Read)?;
            sweep_run::plan(&store, state)?
        }
        false => {
            let mut store = open_journal(&db, Access::Append)?;
            let held = match brokkr_runtime::dispatch::take_dispatch(&mut store)? {
                Ok(held) => held,
                Err(refused) => return Err(anyhow!(refused)),
            };
            match sweep_run::pass_in(&mut store, &held, state) {
                // The removal completed but its sweep row did not: paint
                // the report of every removal made beside the refusal, and
                // exit non-zero rather than claiming the pass recorded it.
                Err(SweepError::Record { report, .. }) => {
                    out.write_all(report.lines_with(safe, dry).as_bytes())?;
                    return Ok(Exit::Failed.into());
                }
                // A report, or any other refusal, which is the caller's.
                passed => passed?,
            }
        }
    };
    out.write_all(report.lines_with(safe, dry).as_bytes())?;
    Ok(Exit::Completed.into())
}

/// The safe renderer every operator line uses (#468).
fn safe(text: &str) -> String {
    Safe::new(text).as_str().to_string()
}

#[cfg(test)]
mod tests;
