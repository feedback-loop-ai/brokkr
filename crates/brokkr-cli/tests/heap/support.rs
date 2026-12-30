//! Shared by the heap-budget binaries (#342): one deterministic transcript
//! per kind at the reader's source cap, and the peak heap its projection
//! holds, measured by dhat. dhat allows one profiler per process, so each
//! kind is its own test binary and this module is its whole body. The
//! binaries live here, in the crate that serves the transcript, rather than
//! in brokkr-view: a pure crate's dependency set is closed (decision 0071
//! ruling 1), and a heap profiler clocks, walks stacks and writes a file,
//! which no pure crate may name, even in its tests.

use brokkr_view::transcript::{project, Snapshot, TranscriptKind, SOURCE_CAP};

#[path = "budgets.rs"]
mod budgets;

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

/// A Grok Build session: alternating user prompts and assistant turns.
fn grok_row(index: usize) -> String {
    match index % 2 {
        0 => format!(
            "{{\"type\":\"user\",\"content\":[{{\"type\":\"text\",             \"text\":\"question {index}: why does the fold refuse this journal?\"}}],\"prompt_index\":{index}}}\n"
        ),
        _ => format!(
            "{{\"type\":\"assistant\",\"content\":\"answer {index}: the replay rejected the hash chain.\",             \"model_id\":\"grok-4.7-build\",\"model_fingerprint\":\"fp\",\"reasoning_effort\":\"high\"}}\n"
        ),
    }
}

/// A Claude session: a user question, then an assistant answer that calls
/// a tool, alternating.
fn claude_row(index: usize) -> String {
    match index % 2 {
        0 => format!(
            "{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"text\",\
             \"text\":\"question {index}: why does the fold refuse this journal?\"}}]}}}}\n"
        ),
        _ => format!(
            "{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[\
             {{\"type\":\"text\",\"text\":\"answer {index}: the sequence is not contiguous\"}},\
             {{\"type\":\"tool_use\",\"name\":\"Read\",\"input\":{{\"file_path\":\"src/fold.rs\"}}}}]}},\
             \"timestamp\":\"2026-09-26T00:00:00Z\"}}\n"
        ),
    }
}

/// A Codex thread: a message, a reasoning summary, a call and its output.
fn codex_row(index: usize) -> String {
    let payload = match index % 4 {
        0 => format!(
            "{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\
             \"text\":\"request {index}: run the suite\"}}]}}"
        ),
        1 => format!(
            "{{\"type\":\"reasoning\",\"summary\":[{{\"type\":\"summary_text\",\
             \"text\":\"thinking {index} about the suite\"}}]}}"
        ),
        2 => format!(
            "{{\"type\":\"function_call\",\"name\":\"shell\",\"call_id\":\"c{index}\",\
             \"arguments\":\"{{}}\"}}"
        ),
        _ => format!(
            "{{\"type\":\"function_call_output\",\"call_id\":\"c{}\",\
             \"output\":\"test result: ok. {index} passed\"}}",
            index - 1
        ),
    };
    let second = index % 60;
    format!(
        "{{\"timestamp\":\"2026-01-01T00:00:{second:02}Z\",\"type\":\"response_item\",\"payload\":{payload}}}\n"
    )
}

/// A DSH session streaming its answer: a user message, then text deltas,
/// which is the shape that once took a console to 1.8 GiB (#277).
fn dsh_row(index: usize) -> String {
    let turn = index / 64;
    match index % 64 {
        0 => format!(
            "{{\"type\":\"user/message\",\"data\":{{\"content\":[{{\"type\":\"text\",\
             \"text\":\"question {turn}\"}}]}},\"time\":{index}}}\n"
        ),
        step => format!(
            "{{\"type\":\"assistant/chunk\",\"seq\":{index},\"time\":{index},\"data\":\
             {{\"turn\":{turn},\"step\":1,\"chunk\":{{\"type\":\"text-delta\",\
             \"text\":\"delta {step} of turn {turn} \"}}}}}}\n"
        ),
    }
}

fn agy_row(index: usize) -> String {
    if index.is_multiple_of(2) {
        format!(
            "{{\"step_index\":{index},\"source\":\"USER_EXPLICIT\",\"type\":\"USER_INPUT\",\"status\":\"DONE\",\"content\":\"question {index}\"}}\n"
        )
    } else {
        format!(
            "{{\"step_index\":{index},\"source\":\"MODEL\",\"type\":\"PLANNER_RESPONSE\",\"status\":\"DONE\",\"content\":\"answer {index}\"}}\n"
        )
    }
}

fn pi_row(index: usize) -> String {
    format!(
        "{{\"type\":\"message\",\"id\":\"{index}\",\"parentId\":\"{}\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"question {index}\"}}]}}}}\n",
        index.saturating_sub(1),
    )
}

/// Committed run events in the Muse session envelope, alternating prompts and answers.
fn muse_row(index: usize) -> String {
    let (kind, field, text) = if index.is_multiple_of(2) {
        ("started", "prompt", "question")
    } else {
        ("assistant_message_committed", "text", "answer")
    };
    format!(
        r#"{{"schema_version":1,"stream":{{"kind":"session","id":"0199cccc-0000-7000-8000-000000000001"}},"sequence":{index},"payload_type":"runtime.session","payload":{{"kind":"run","event":{{"kind":"{kind}","{field}":"{text} {index}"}}}}}}"#
    ) + "\n"
}

fn opencode_message(index: usize) -> String {
    format!(
        "{{\"info\":{{\"role\":\"user\"}},\"parts\":[{{\"type\":\"text\",\"text\":\"question {index}\"}}]}}"
    )
}

/// The largest source of `kind` the reader admits whole: rows until the
/// next would pass `SOURCE_CAP`.
fn source(kind: TranscriptKind) -> Vec<u8> {
    type RenderRecord = fn(usize) -> String;
    let (header, row, separator, closing): (&str, RenderRecord, &str, &str) = match kind {
        TranscriptKind::ClaudeSession => ("", claude_row, "", ""),
        TranscriptKind::CodexThread => ("", codex_row, "", ""),
        TranscriptKind::DshSession => ("{\"type\":\"session\",\"version\":0}\n", dsh_row, "", ""),
        TranscriptKind::AgyConversation => ("", agy_row, "", ""),
        TranscriptKind::PiSession => ("{\"type\":\"session\",\"version\":3}\n", pi_row, "", ""),
        TranscriptKind::OpencodeSession => (
            "{\"info\":{\"id\":\"ses_heap\"},\"messages\":[",
            opencode_message,
            ",",
            "]}",
        ),
        TranscriptKind::MuseSession => ("", muse_row, "", ""),
        TranscriptKind::QoderSession => ("", claude_row, "", ""),
        TranscriptKind::GrokSession => ("", grok_row, "", ""),
        TranscriptKind::None => panic!("the `None` kind names no transcript to measure"),
    };
    let cap = usize::try_from(SOURCE_CAP).expect("the cap fits in memory");
    let mut text = String::with_capacity(cap);
    text.push_str(header);
    for index in 0.. {
        let next = row(index);
        let separator = if index == 0 { "" } else { separator };
        if text.len() + separator.len() + next.len() + closing.len() > cap {
            break;
        }
        text.push_str(separator);
        text.push_str(&next);
    }
    text.push_str(closing);
    text.into_bytes()
}

/// The committed budget of `kind`, read from `quality/heap-bytes.json` by
/// the kind's own name. A kind with no whole-number budget refuses.
fn budget(kind: TranscriptKind) -> u64 {
    let name = serde_json::to_value(kind).expect("a kind serializes");
    budgets::budget_named(name.as_str().expect("a kind serializes to its name"))
}

/// Project the largest admitted source of `kind` under dhat and hold its
/// peak heap to the committed budget. The source is built before the
/// profiler starts, so only the projection's own allocations count. The
/// measurement is printed for `scripts/measure-budgets.sh`.
pub(crate) fn assert_within(kind: TranscriptKind) {
    let bytes = source(kind);
    let profiler = dhat::Profiler::builder().testing().build();
    let snapshot = Snapshot {
        bytes: &bytes,
        overflow: false,
        eof: true,
    };
    let projection = project(kind, &snapshot);
    let peak = dhat::HeapStats::get().max_bytes as u64;
    drop(profiler);
    assert!(projection.unavailable.is_none(), "the source projects");
    assert!(!projection.turns.is_empty(), "the projection holds turns");
    if kind == TranscriptKind::MuseSession {
        use brokkr_view::transcript::{Block, Role};
        assert_eq!(projection.skipped_lines, 0);
        assert_eq!(projection.turns[0].role, Role::User);
        assert_eq!(projection.turns[0].blocks, [Block::text("question 0")]);
        assert_eq!(projection.turns[1].role, Role::Assistant);
        assert_eq!(projection.turns[1].blocks, [Block::text("answer 1")]);
    }
    let name = serde_json::to_value(kind).expect("a kind serializes");
    println!(
        "heap\t{}\t{peak}",
        name.as_str().expect("a kind serializes to its name")
    );
    let budget = budget(kind);
    assert!(
        peak <= budget,
        "projecting {} bytes of {kind:?} into {} turns held {peak} heap bytes at its peak; \
         the budget is {budget}",
        bytes.len(),
        projection.turns.len()
    );
}
