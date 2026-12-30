//! The verbs that move a run's evidence across this machine's edge:
//! `journal anchor`, `journal export`, `journal import`, `journal verify`
//! and the Looper `bridge`.

use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result};
use brokkr_bridge::SyncReport;
use brokkr_core::fold::RunState;
use brokkr_core::EventEnvelope;
use brokkr_store::{Adoption, Store};
use serde::Serialize;
use serde_json::{json, Value};

use crate::cli_args::{AnchorArgs, BridgeArgs, ExportArgs, ImportArgs, VerifyRunArgs};
use crate::store_target::journal::{open_port_journal, resolve_run_backend, RunBackend};
use crate::store_target::read::Source;
use crate::{journal_of, open_journal, render, selector, summarize, Access, Exit};

/// `brokkr journal anchor`: plant the journal head in refs/forge/<run>, or verify
/// the one planted with `--check`.
pub(crate) fn anchor(
    workspace: &Path,
    AnchorArgs {
        run,
        journal,
        repo,
        check,
    }: AnchorArgs,
) -> Result<ExitCode> {
    let store = Store::open(&journal.journal(workspace)?)?;
    let run = selector::resolve_run(&store, &run)?;
    if check {
        let report = brokkr_runtime::verify_anchor(&store, &repo, &run)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        let sha = brokkr_runtime::anchor(&store, &repo, &run)?;
        eprintln!("anchored {run} at {sha}");
    }
    Ok(Exit::Completed.into())
}

/// `brokkr journal export`: the canonical NDJSON journal and its pinned manifest,
/// and with `--redact` a marked, scrubbed copy of both.
pub(crate) fn export(
    workspace: &Path,
    ExportArgs {
        run,
        out,
        target,
        redact,
    }: ExportArgs,
) -> Result<ExitCode> {
    let (run, ndjson, manifest) = match target.read(workspace)? {
        Source::Sqlite(journal) => {
            let db = journal_of(workspace, journal.realms, journal.db)?;
            let store = open_journal(&db, Access::Read)?;
            let id = selector::resolve_run(&store, &run)?;
            let text = store.export_ndjson(&id)?;
            let manifest = store.manifest(&id)?;
            (id, text, manifest)
        }
        Source::Port(port) => {
            let (id, events) = port.selected(&run)?;
            brokkr_store::admit_run_id(&id)?;
            let text = brokkr_store::ports::export_canonical_ndjson(&events)?;
            let manifest = port.manifest(&id)?;
            (id, text, manifest)
        }
    };
    write_export(&out, &run, &ndjson, &manifest, redact)
}

fn write_export(
    out: &Path,
    run: &str,
    ndjson: &str,
    manifest: &Value,
    redact: bool,
) -> Result<ExitCode> {
    std::fs::create_dir_all(out)?;
    let journal_path = out.join(format!("{run}.ndjson"));
    std::fs::write(&journal_path, ndjson)?;
    std::fs::write(
        out.join(format!("{run}.manifest.json")),
        serde_json::to_string_pretty(manifest)?,
    )?;
    eprintln!("exported {}", journal_path.display());
    if redact {
        export_redacted(out, run, ndjson, manifest)?;
    }
    Ok(Exit::Completed.into())
}

/// The `--redact` half of `journal export`, written beside the verbatim pair.
fn export_redacted(out: &Path, run: &str, ndjson: &str, manifest: &Value) -> Result<()> {
    // A sanitized copy that could pass as verbatim evidence
    // would be a forgery, so the copy is marked twice: in
    // its filenames and in its manifest, which also names
    // the consequence — redaction breaks the recorded event
    // hashes, and hash verification applies only to the
    // verbatim export.
    //
    // Journal and manifest are scrubbed through ONE
    // redaction, in that order: the manifest states the
    // bundle a run was invoked with and, in a mapped world,
    // the map file and the realm paths it named — operator-
    // machine detail the journal beside it is published to
    // withhold. Sharing the table also keeps `[path-1]`
    // naming one path across the pair.
    let raw_manifest = serde_json::to_string(manifest)?;
    let mut redactor = brokkr_store::Redactor::learn(&[ndjson, &raw_manifest]);
    let redacted = redactor.journal(ndjson)?;
    let redacted_path = out.join(format!("{run}.redacted.ndjson"));
    std::fs::write(&redacted_path, &redacted)?;
    let mut fields = redactor
        .document(manifest)
        .as_object()
        .cloned()
        .unwrap_or_default();
    fields.insert("redacted".into(), json!(true));
    fields.insert(
        "redaction".into(),
        json!({
            "scheme": "absolute filesystem paths — POSIX, drive-letter, \
                       and UNC — in event payload string fields, and in \
                       this manifest, rewritten to stable placeholders \
                       ([path-N]), usernames to [user-N]; scheme URLs \
                       survive as a declared bound",
            "hashes": "recorded event hashes predate redaction and no \
                       longer match; a pinned realms map's sha256 is \
                       likewise the digest of the map as it was, not of \
                       the scrubbed copy printed here; hash verification \
                       applies only to the verbatim export",
        }),
    );
    std::fs::write(
        out.join(format!("{run}.redacted.manifest.json")),
        serde_json::to_string_pretty(&Value::Object(fields))?,
    )?;
    eprintln!("exported {} (redacted)", redacted_path.display());
    Ok(())
}

/// `brokkr journal import`: adopt an exported run byte-identically.
pub(crate) fn import(
    workspace: &Path,
    ImportArgs { from, target }: ImportArgs,
) -> Result<ExitCode> {
    let crate::JournalArgs { realms, db } = target.journal;
    crate::validate_realms(workspace, realms.as_deref())?;
    let backend = resolve_run_backend(
        workspace,
        target.store.as_deref(),
        db,
        realms.is_some(),
        target.secrets_file.as_deref(),
    )?;
    // The sidecar is required, not optional: it is where an
    // export declares itself redacted, and an import that
    // shrugged at a missing manifest would accept exactly the
    // pair whose declaration went missing.
    let manifest_path = manifest_beside(&from);
    let ndjson = std::fs::read_to_string(&from).context(format!("reading {}", from.display()))?;
    let raw = std::fs::read_to_string(&manifest_path)
        .context(format!("reading {}", manifest_path.display()))?;
    let manifest: brokkr_store::ImportSidecar =
        serde_json::from_str(&raw).context(format!("parsing {}", manifest_path.display()))?;
    let (adoption, destination) = match backend {
        RunBackend::Sqlite(db) => {
            let db = journal_of(workspace, realms, db)?;
            let mut store = open_journal(&db, Access::Append)?;
            (
                store.import_run(&ndjson, &manifest, &from)?,
                db.display().to_string(),
            )
        }
        RunBackend::Port(port) => {
            let (journal, _) = open_port_journal(&port)?;
            (
                journal.import_run(&ndjson, &manifest, &from)?,
                port.display_flag(),
            )
        }
    };
    println!("{}", serde_json::to_string_pretty(&adopted(&adoption))?);
    // `import_run`'s run_id gate already refuses anything a
    // terminal could not print plainly, so this is belt over
    // braces — but the house rule is that a journal string
    // reaching a tty goes through `Safe`, and the one line
    // telling an operator the adoption happened is a poor place
    // to start making exceptions.
    eprintln!(
        "imported {} into {} ({} events)",
        render::Safe::new(&adoption.run_id).as_str(),
        render::Safe::new(&destination).as_str(),
        adoption.events
    );
    Ok(Exit::Completed.into())
}

// Every document below declares its fields in byte order, the order its
// keys were printed in when it was a `json!` map (#346).

/// `brokkr journal import`'s document: what the adoption did.
#[derive(Serialize)]
struct Adopted<'a> {
    adopted: &'static str,
    chain: &'static str,
    events: usize,
    imported_at: &'a str,
    imported_from: &'a str,
    journal_head_hash: &'a str,
    run_id: &'a str,
}

fn adopted(adoption: &Adoption) -> Adopted<'_> {
    Adopted {
        adopted: "byte-identical",
        chain: "verified",
        events: adoption.events,
        imported_at: &adoption.arrival.imported_at,
        imported_from: &adoption.arrival.imported_from,
        journal_head_hash: &adoption.head_hash,
        run_id: &adoption.run_id,
    }
}

#[derive(Debug, thiserror::Error)]
#[error("supply either a journal file or --db, and use --key-id only with --verify-key on a file")]
struct InvalidVerification;

/// `brokkr journal verify`: verify an exported `<run>.ndjson` journal's
/// chain, envelopes and fold, or with `--db` verify a standalone SQLite
/// journal read-only (SQLite `PRAGMA integrity_check`, every run's envelopes,
/// hash chain, SQL row identity, and projections; #1000).
pub(crate) fn verify_run(args: VerifyRunArgs) -> Result<ExitCode> {
    let VerifyRunArgs {
        file,
        db,
        verify_key,
        key_id,
    } = args;
    if (file.is_some() && db.is_some())
        || (db.is_some() && verify_key.is_some())
        || (key_id.is_some() && verify_key.is_none())
    {
        return Err(InvalidVerification.into());
    }
    if let Some(db) = db {
        let (runs, events) = brokkr_store::backup::verify_journal_file(&db)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&verified_journal(&db, runs, events))?
        );
        return Ok(Exit::Completed.into());
    }
    let file = file.ok_or(InvalidVerification)?;
    let ndjson = std::fs::read_to_string(&file).context(format!("reading {}", file.display()))?;
    let (events, state) = brokkr_store::verified_events(&ndjson)?;
    let trusted = verify_key
        .as_deref()
        .map(|key| {
            super::receipt::authenticate(&file, &ndjson, &events, &state, key, key_id.as_deref())
        })
        .transpose()?;
    println!(
        "{}",
        serde_json::to_string_pretty(&verified(&state, &events, trusted))?
    );
    Ok(Exit::Completed.into())
}

/// `brokkr journal verify`'s document: the chain verified, and the state the
/// verified journal folds to.
#[derive(Serialize)]
struct Verified {
    chain: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    key_id: Option<String>,
    state: Value,
    verification: &'static str,
}

fn verified(state: &RunState, events: &[EventEnvelope], key_id: Option<String>) -> Verified {
    Verified {
        chain: "verified",
        verification: if key_id.is_some() {
            "authenticated"
        } else {
            "integrity-only"
        },
        key_id,
        state: summarize(state, events),
    }
}

/// `brokkr journal verify --db`'s document: SQLite integrity, every run's
/// chain and projections verified, and the counts read from the file.
#[derive(Serialize)]
struct VerifiedJournal {
    chains: &'static str,
    events: u64,
    integrity: &'static str,
    journal: String,
    projections: &'static str,
    runs: u64,
}

fn verified_journal(db: &Path, runs: u64, events: u64) -> VerifiedJournal {
    VerifiedJournal {
        chains: "verified",
        events,
        integrity: "ok",
        journal: db.display().to_string(),
        projections: "verified",
        runs,
    }
}

/// The pinned manifest an export wrote beside its journal, named the
/// way `Cmd::Export` names it: `<run>.ndjson` is paired with
/// `<run>.manifest.json`, and — since the stem carries the marker —
/// `<run>.redacted.ndjson` with `<run>.redacted.manifest.json`, so a
/// redacted pair can be named in full and refused by name.
fn manifest_beside(journal: &Path) -> std::path::PathBuf {
    let stem = journal
        .file_stem()
        .unwrap_or(journal.as_os_str())
        .to_string_lossy()
        .to_string();
    journal.with_file_name(format!("{stem}.manifest.json"))
}

/// `brokkr bridge`: synchronize a Looper-bound run, once or following,
/// for at most `bridge_iteration_limit` rounds when a test bounds it.
pub(crate) fn bridge(
    workspace: &Path,
    BridgeArgs {
        run,
        journal,
        looper_url,
        token_env,
        follow,
        interval_ms,
    }: BridgeArgs,
    bridge_iteration_limit: Option<usize>,
) -> Result<ExitCode> {
    let db = journal.journal(workspace)?;
    let token = std::env::var(&token_env)
        .with_context(|| format!("reading producer credential from {token_env}"))?;
    anyhow::ensure!(!token.trim().is_empty(), "producer credential is empty");
    let run = selector::resolve_run(&open_journal(&db, Access::Read)?, &run)?;
    let transport = brokkr_bridge::HttpTransport::new(looper_url, token);
    let mut bridge = brokkr_bridge::Bridge::new(transport);
    let mut command_cursor = 0;
    let mut iteration = 0usize;
    loop {
        let mut store = open_journal(&db, Access::Append)?;
        let report = bridge.sync_once(
            &mut store,
            &run,
            time::OffsetDateTime::now_utc(),
            command_cursor,
        )?;
        command_cursor = report.last_command_cursor;
        println!("{}", serde_json::to_string(&round(&run, &report))?);
        iteration += 1;
        if !follow || bridge_iteration_limit.is_some_and(|limit| iteration >= limit) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(interval_ms.max(100)));
    }
    Ok(Exit::Completed.into())
}

/// One `brokkr bridge` round, printed as one compact line.
#[derive(Serialize)]
struct Round<'a> {
    commands: usize,
    last_forge_sequence: u64,
    registered: bool,
    replayed: usize,
    run_id: &'a str,
    submitted: usize,
}

fn round<'a>(run: &'a str, report: &SyncReport) -> Round<'a> {
    Round {
        commands: report.commands,
        last_forge_sequence: report.last_forge_sequence,
        registered: report.registered,
        replayed: report.replayed,
        run_id: run,
        submitted: report.submitted,
    }
}

#[cfg(test)]
mod tests;
