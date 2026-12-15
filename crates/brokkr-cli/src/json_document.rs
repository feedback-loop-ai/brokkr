//! CLI documents whose byte order was established by JSON map serialization.

use brokkr_view::transcript::{TranscriptRead, Turn, Unavailable, TRANSCRIPT_SCHEMA};
use brokkr_view::{Summary, Transcript};
use serde::Serialize;

#[derive(Serialize)]
pub(crate) struct Replay {
    pub(crate) chain: &'static str,
    pub(crate) events: usize,
    pub(crate) replay: &'static str,
    #[serde(serialize_with = "sorted")]
    pub(crate) state: Summary,
}

#[derive(Serialize)]
pub(crate) struct TranscriptDocument<'a> {
    full_session: &'a Option<String>,
    legacy: bool,
    notices: &'a [String],
    path: &'a Option<String>,
    run_id: &'a str,
    schema: &'static str,
    seat: &'a str,
    skipped_lines: u64,
    #[serde(serialize_with = "sorted")]
    transcript: &'a Option<Transcript>,
    truncated: bool,
    turn: Option<u64>,
    #[serde(serialize_with = "sorted")]
    turns: &'a [Turn],
    unavailable: Option<Unavailable>,
    unrecognized_records: u64,
}

impl<'a> TranscriptDocument<'a> {
    pub(crate) fn new(
        run: &'a str,
        seat: &'a str,
        read: &'a TranscriptRead,
        turn: Option<u64>,
    ) -> Self {
        Self {
            full_session: &read.full_session,
            legacy: read.legacy,
            notices: &read.notices,
            path: &read.path,
            run_id: run,
            schema: TRANSCRIPT_SCHEMA,
            seat,
            skipped_lines: read.skipped_lines,
            transcript: &read.reference,
            truncated: read.truncated,
            turn,
            turns: &read.turns,
            unavailable: read.unavailable,
            unrecognized_records: read.unrecognized_records,
        }
    }
}

/// The previous outer JSON map sorted nested object keys, too.
fn sorted<S: serde::Serializer>(value: &impl Serialize, serializer: S) -> Result<S::Ok, S::Error> {
    serde_json::to_value(value)
        .expect("the document field serializes")
        .serialize(serializer)
}
