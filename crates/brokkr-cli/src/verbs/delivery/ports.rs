//! Decoupled storage-port (`fs:<dir>` / `postgres://`) handlers for `conclude`
//! and `operator` verbs (`#1455` Slice 2B, decision 0148).

use std::path::Path;
use std::process::ExitCode;

use anyhow::{bail, ensure, Result};
use brokkr_core::fold::OperatorCommand;
use brokkr_runtime::launch;
use brokkr_runtime::{
    conclude_in_journal, operator_classify_in_journal, operator_command_in_journal,
    operator_repair_in_journal, operator_stop_in_journal, operator_supersede_in_journal, Cause,
    CitedStore, Named, Repair, Supersede,
};
use brokkr_store::ports::DynJournal;
use brokkr_store::Store;

use super::{
    citation_journal, disposition_with_store, operator_name, print_skipped_annotations, request,
};
use crate::cli_args::{JournalArgs, MemberRetryArgs};
use crate::folder::Layout;
use crate::store_target::journal::{open_port_journal, resolve_run_in_journal, PortTarget};
use crate::{finish, Exit};

/// Open an optional verified cited SQLite hearth when `--by-realm` is named.
/// Fails closed if `--by-realm` names an unknown realm.
fn open_cited_realm(
    workspace: &Path,
    journal: &JournalArgs,
    by_realm: Option<&str>,
) -> Result<Option<Store>> {
    let Some(realm) = by_realm else {
        return Ok(None);
    };
    let cited = citation_journal(
        workspace,
        journal.realms.clone(),
        journal.db.clone(),
        Some(realm),
    );
    let (_, cited_path) = cited?;
    Ok(Some(Store::open_read_only(&cited_path)?))
}

fn cited_ref<'a>(port: &'a DynJournal, external: &'a Option<Store>) -> CitedStore<'a> {
    match external {
        Some(store) => CitedStore::Sqlite(store),
        None => CitedStore::Journal(port),
    }
}

pub(super) fn conclude(
    workspace: &Path,
    target: &PortTarget,
    journal: &JournalArgs,
    run: &str,
    named: &Named<'_>,
) -> Result<ExitCode> {
    let external = open_cited_realm(workspace, journal, named.cause.by_realm)?;
    let (port_journal, local_path) = open_port_journal(target)?;
    let run = resolve_run_in_journal(&port_journal, run)?;
    let cited = cited_ref(&port_journal, &external);
    let state = conclude_in_journal(&port_journal, &cited, local_path.as_deref(), &run, named)?;
    let events = port_journal.load_verified(&run)?;
    Ok(finish(&state, &events))
}

fn with_ending<T>(
    workspace: &Path,
    target: &PortTarget,
    journal: &JournalArgs,
    (run, reason, cause): (&str, &str, Cause<'_>),
    apply: impl FnOnce(&DynJournal, &CitedStore<'_>, &str, &Named<'_>) -> Result<T>,
) -> Result<(String, T)> {
    let external = open_cited_realm(workspace, journal, cause.by_realm)?;
    let (port_journal, _) = open_port_journal(target)?;
    let run = resolve_run_in_journal(&port_journal, run)?;
    let operator = operator_name();
    let named = Named {
        cause,
        reason,
        operator: &operator,
    };
    let cited = cited_ref(&port_journal, &external);
    let value = apply(&port_journal, &cited, &run, &named)?;
    Ok((run, value))
}

pub(super) fn stop(
    workspace: &Path,
    target: &PortTarget,
    journal: &JournalArgs,
    run: &str,
    reason: &str,
    cause: Cause<'_>,
) -> Result<ExitCode> {
    let (run, outcome) = with_ending(
        workspace,
        target,
        journal,
        (run, reason, cause),
        |j, c, r, n| Ok(operator_stop_in_journal(j, c, r, n)?),
    )?;
    disposition_with_store(
        outcome,
        OperatorCommand::Stop.as_str(),
        &run,
        Some(&target.display_flag()),
    )
}

pub(super) fn classify(
    workspace: &Path,
    target: &PortTarget,
    journal: &JournalArgs,
    run: &str,
    reason: &str,
    cause: Cause<'_>,
) -> Result<ExitCode> {
    let (run, written) = with_ending(
        workspace,
        target,
        journal,
        (run, reason, cause),
        |j, c, r, n| Ok(operator_classify_in_journal(j, c, r, n)?),
    )?;
    let flag = target.display_flag();
    eprintln!(
        "recorded classify at seq {} on {run}; the run's status is untouched. Read it with: \
         brokkr runs inspect --run {run} --store {flag}",
        written.seq
    );
    Ok(Exit::Completed.into())
}

pub(super) fn supersede(
    workspace: &Path,
    target: &PortTarget,
    journal: &JournalArgs,
    (run, reason): (&str, &str),
    findings: &[u64],
    by: (Option<String>, Option<u64>, Option<String>),
) -> Result<ExitCode> {
    let (by_run, by_seq, by_realm) = by;
    ensure!(
        !findings.is_empty(),
        "supersede needs --findings: the sequence numbers of the rulings whose \
         residual findings this closes"
    );
    let (Some(by_run), Some(by_seq)) = (by_run, by_seq) else {
        bail!(
            "supersede needs --by-run and --by-seq: the run that closed the \
             findings, and the ruling in it that did"
        );
    };
    let external = open_cited_realm(workspace, journal, by_realm.as_deref())?;
    let (port_journal, _) = open_port_journal(target)?;
    let run = resolve_run_in_journal(&port_journal, run)?;
    let operator = operator_name();
    let cited = cited_ref(&port_journal, &external);
    let sup = Supersede {
        findings,
        by_realm: by_realm.as_deref(),
        by_run: &by_run,
        by_seq,
        reason,
        operator: &operator,
    };
    let written = operator_supersede_in_journal(&port_journal, &cited, &run, &sup)?;
    let flag = target.display_flag();
    eprintln!(
        "recorded supersede at seq {} on {run}; the findings stay in the journal, \
         marked, and the run's status is untouched. Read it with: brokkr runs \
         inspect --run {run} --store {flag}",
        written.seq
    );
    Ok(Exit::Completed.into())
}

pub(super) fn repair(target: &PortTarget, run: &str, reason: &str) -> Result<ExitCode> {
    let (port_journal, _) = open_port_journal(target)?;
    let run = resolve_run_in_journal(&port_journal, run)?;
    let before = port_journal.load_verified(&run)?;
    let operator = operator_name();
    let rep = Repair {
        reason,
        operator: &operator,
    };
    let written = operator_repair_in_journal(&port_journal, &run, &rep)?;
    let flag = target.display_flag();
    eprintln!(
        "recorded repair at seq {} on {run}; the late tail is kept, shown, and never applied, \
         and the run folds as it ended. Read it with: brokkr runs inspect --run {run} --store \
         {flag}",
        written.seq
    );
    print_skipped_annotations(&before, &written)?;
    Ok(Exit::Completed.into())
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum OperatorRefusal {
    #[error("operator '{verb}' is not supported on store backend {backend} (requires the monolithic SQLite \
             journal; decision 0148)")]
    RequiresMonolithicSqlite { verb: String, backend: String },
}

pub(super) fn unsupported(target: &PortTarget, verb: &str) -> Result<ExitCode> {
    Err(OperatorRefusal::RequiresMonolithicSqlite {
        verb: verb.to_owned(),
        backend: target.display_flag(),
    }
    .into())
}

pub(super) fn command(
    workspace: &Path,
    target: &PortTarget,
    (run, reason): (&str, &str),
    member: MemberRetryArgs,
    (verb, word): (OperatorCommand, &str),
) -> Result<ExitCode> {
    let flag = target.display_flag();
    let (port_journal, local_path) = open_port_journal(target)?;
    let run = resolve_run_in_journal(&port_journal, run)?;
    let operator = operator_name();
    if !member.member.is_empty() {
        let layout = Layout::discover(workspace)?;
        let placeholder = workspace.join(".forge/forge.db");
        let req = request(&layout, member.delivery, (placeholder, false), member.repo)?;
        let res = launch::operator_retry_members_in_journal(
            req,
            &run,
            &member.member,
            &operator,
            reason,
            port_journal,
            local_path,
        );
        return super::member_retry::report_outcome(res?, &run, Some(&flag));
    }
    let res = operator_command_in_journal(
        &port_journal,
        local_path.as_deref(),
        &run,
        verb,
        &operator,
        reason,
    );
    let outcome = res?;
    disposition_with_store(outcome, word, &run, Some(&flag))
}
