//! Participant selection and rendering for the transcript command and browser.

use super::{
    cli_args::{JournalArgs, TranscriptArgs},
    hearths_of, json_document, local_projects_home, local_transcript, now_rfc3339, render,
    resolve_in_hearths, run_pages, store_target, Exit,
};
use anyhow::Result;
use brokkr_store::Store;
use brokkr_view::transcript::{TranscriptRead, Unavailable};
use std::process::ExitCode;

/// An exact participant key wins; otherwise an exact label selects only
/// when unique. Prefixes and fuzzy labels never match, and an ambiguous
/// label names every matching key so the operator can choose.
fn select_transcript_participant<'a>(
    participants: &'a [brokkr_view::Participant],
    seat: &str,
) -> Result<&'a brokkr_view::Participant> {
    if let Some(exact) = participants.iter().find(|part| part.key == seat) {
        return Ok(exact);
    }
    let matched: Vec<&brokkr_view::Participant> = participants
        .iter()
        .filter(|part| part.label == seat)
        .collect();
    match matched.as_slice() {
        [only] => Ok(only),
        [] => Err(anyhow::anyhow!(
            "no participant key or label {} in this run",
            render::Safe::new(seat).as_str()
        )),
        many => {
            // Every candidate key is sanitized, not only the requested
            // label: a provider-recorded key can carry terminal controls.
            let keys: Vec<String> = many
                .iter()
                .map(|part| render::Safe::new(&part.key).as_str().to_string())
                .collect();
            Err(anyhow::anyhow!(
                "participant label {} is ambiguous; choose one of: {}",
                render::Safe::new(seat).as_str(),
                keys.join(", ")
            ))
        }
    }
}

/// Apply `--turn` only after every cap, diagnostic and refusal: a
/// retained index keeps its original turn and the whole read's metadata;
/// an index beyond the prefix becomes `turn-not-retained` unless the read
/// already refused for a stronger reason.
pub(super) fn select_transcript_turn(read: TranscriptRead, turn: Option<u64>) -> TranscriptRead {
    let Some(index) = turn else {
        return read;
    };
    if !read.is_readable() {
        return read;
    }
    // Compare and index in the recorded width: a u64-to-usize narrowing
    // could wrap on a 32-bit target and select an unrelated retained turn.
    if index >= 1 && index <= read.turns.len() as u64 {
        let position = (index - 1) as usize;
        let mut selected = read;
        selected.turns = vec![selected.turns[position].clone()];
        return selected;
    }
    let explanation = if read.truncated {
        "the requested turn is outside the retained prefix; the bounded read does not establish whether it exists later"
    } else {
        "the requested turn is beyond the retained projection"
    };
    TranscriptRead::refused(
        read.reference.clone(),
        read.legacy,
        Unavailable::TurnNotRetained,
        explanation,
        read.path.clone(),
        read.truncated,
        read.skipped_lines,
        read.unrecognized_records,
        read.full_session.clone(),
    )
}

/// The complete `brokkr.transcript/v1` document, every member present
/// even when null or empty, serialized from the shared result alone: the
/// bytes `brokkr runs transcript --json` prints and the browser's transcript
/// route serves (#352).
pub(super) fn transcript_document(
    run: &str,
    seat: &str,
    read: &TranscriptRead,
    turn: Option<u64>,
) -> String {
    let document = json_document::TranscriptDocument::new(run, seat, read, turn);
    serde_json::to_string_pretty(&document).expect("a JSON value serializes")
}

/// `brokkr runs transcript`: resolve the run read-only, select exactly one
/// participant, run the shared local derivation and render it. Nothing
/// is launched, written or resumed.
pub(super) fn transcript_command(
    workspace: &std::path::Path,
    TranscriptArgs {
        run,
        seat,
        turn,
        json,
        target,
    }: TranscriptArgs,
) -> Result<ExitCode> {
    use store_target::read::Source;
    let (run, key, read) = match target.read(workspace)? {
        Source::Port(port) => {
            let (view, id, ..) = port.inspect(&run, &now_rfc3339())?;
            let participant = select_transcript_participant(&view.participants, &seat)?;
            (id, participant.key.clone(), port.transcript_refusal())
        }
        Source::Sqlite(JournalArgs { realms, db }) => {
            let hearths = hearths_of(workspace, realms, db)?;
            // Consult every distinct existing hearth read-only and apply the one
            // established exact/prefix/`latest` rule; a read never opens a journal
            // read-write, even when `--db` names a sole hearth.
            let (hearth, run) = resolve_in_hearths(&hearths, run)?;
            let store = Store::open_read_only(&hearths[hearth].journal)?;
            let now = crate::now_rfc3339();
            let participants = run_pages::participants(&store, &run, &now)??;
            let participant = select_transcript_participant(&participants, &seat)?;
            // Only the subject's reference, provenance and legacy id reach the
            // reader; the hearth index keeps it the console's shape.
            let subject = brokkr_view::Subject::of(hearth, None, run.clone(), participant);
            let pinned = local_transcript::pinned_store(&store, &run);
            let read = local_transcript::read_local_masked(
                &subject,
                local_projects_home().as_deref(),
                pinned.as_ref().map(Option::as_deref),
                &hearths[hearth].journal,
            );
            (run, participant.key.clone(), read)
        }
    };
    let read = select_transcript_turn(read, turn);
    Ok(emit_transcript(&run, &key, &read, turn, json))
}

fn emit_transcript(
    run: &str,
    key: &str,
    read: &TranscriptRead,
    turn: Option<u64>,
    json: bool,
) -> ExitCode {
    if json {
        println!("{}", transcript_document(run, key, read, turn));
    }
    match read.unavailable {
        None => {
            if !json {
                print!(
                    "{}",
                    render::transcript(run, key, read, turn, &render::Style::detect())
                );
            }
            Exit::Completed.into()
        }
        Some(reason) => {
            // The refusal explanation and notices reach stderr in both
            // modes: JSON still carries the document on stdout, and the
            // operator still needs the sanitized reason.
            let explanation = read.explanation.clone().unwrap_or_default();
            let mut line = brokkr_view::transcript::status_line(
                reason,
                render::Safe::new(&explanation).as_str(),
            );
            for notice in local_transcript::further_notices(read) {
                line.push_str("; ");
                line.push_str(render::Safe::new(notice).as_str());
            }
            eprintln!("{line}");
            Exit::Failed.into()
        }
    }
}
