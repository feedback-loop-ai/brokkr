//! C1-C5 and D1-D6: derive the expected shape tree directly from the level 1
//! seat recordings and assert exact two-way equality against the product schema table.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use serde_json::{json, Value};

use super::{
    assert_malformed_bytes, boxed_tests, default_pin, fold_lines_for, fold_record,
    live_wire_tests::{list_dir_rows, ruled_tool_rows, LIVE_TOOL_ROWS},
    record,
    shape::{fields_to_shape, schema_to_shape, Obs, Shape},
    split_record, ID, SERVED,
};
use crate::{
    adapters::stream_turn::Line,
    drivers::grok::{
        boxed::{self, ToolSurface},
        fold, gate, launch, rows, session,
        wire::{Object, Schema},
    },
};

fn evidence_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/evidence/adapters/grok-build-1-0")
}

/// F1: Every `stream-json` recording whose parsed flag list equals the
/// production launch builder (`launch::command`), prompt, `--rules` text and paths aside.
const SEAT_STREAM_RECORDINGS: &[(&str, &str)] = &[
    (
        "seat-hook-gate",
        "controller level 1 seat shape with PreToolUse gate, shell, and write",
    ),
    (
        "seat-hook-missing",
        "controller level 1 seat shape with failClosed missing-gate denial",
    ),
    (
        "seat-read-edit",
        "controller level 1 seat shape with PreToolUse gate, read_file, and search_replace",
    ),
];

/// E1 / R1: Separate corpus for process error envelopes (R1's two envelopes: the
/// `type: "error"` JSON row and the `Error: Internal error: { ... }` stderr envelope).
/// Admissible because the record (`grok-build-1-0.md:86`, `:99`, `:218`) shows the
/// process writes `Error: <message>` on stderr identically across output formats
/// (compare `l1-err-unknown-model` under `stream-json` and `l1-err-unknown-model-json`
/// under `json`), and `ctx-extraction-prompt-refused-403` is the sole recorded provider
/// HTTP error envelope.
const ERROR_ENVELOPE_RECORDINGS: &[(&str, &str)] = &[
    (
        "ctx-extraction-prompt-refused-403",
        "R1 recorded provider HTTP 403 error row and stderr Internal error JSON envelope (grok-build-1-0.md:218)",
    ),
    (
        "l1-effort-4.5-xhigh",
        "level 1 invalid-effort refusal error row and stderr envelope (grok-build-1-0.md:99)",
    ),
    (
        "l1-effort-4.7-bogus",
        "level 1 invalid-effort refusal error row and stderr envelope (grok-build-1-0.md:99)",
    ),
    (
        "l1-effort-4.7-max",
        "level 1 invalid-effort refusal error row and stderr envelope (grok-build-1-0.md:99)",
    ),
    (
        "l1-effort-4.7-minimal",
        "level 1 invalid-effort refusal error row and stderr envelope (grok-build-1-0.md:99)",
    ),
    (
        "l1-effort-4.7-none",
        "level 1 invalid-effort refusal error row and stderr envelope (grok-build-1-0.md:99)",
    ),
    (
        "l1-err-unknown-model-json",
        "level 1 unknown-model refusal error row matching stream-json stderr (grok-build-1-0.md:86)",
    ),
    (
        "l2-chosen-id-again",
        "level 2 duplicate -s session-id error envelope (grok-build-1-0.md:331)",
    ),
    (
        "l2-chosen-id-not-uuid",
        "level 2 non-UUID -s session-id error envelope (grok-build-1-0.md:332)",
    ),
    (
        "l2-resume-unknown-id",
        "level 2 unknown -r session-id error envelope (grok-build-1-0.md:337)",
    ),
];

/// D1: Every recording outside the level 1 seat launch shape, each with its reason.
const EXCLUDED_RECORDINGS: &[(&str, &str)] = &[
    (
        "ctx-after-trust-no-flag",
        "--output-format json single document, not stream-json",
    ),
    (
        "ctx-compat-off",
        "--output-format json single document, not stream-json",
    ),
    (
        "ctx-hooks-and-rules-flag",
        "--output-format json single document, not stream-json",
    ),
    (
        "ctx-inspect",
        "grok inspect plain-text subcommand, not a seat turn",
    ),
    (
        "ctx-inspect-json",
        "grok inspect --json subcommand, not a seat turn",
    ),
    (
        "ctx-inspect-trusted-after",
        "grok inspect plain-text subcommand, not a seat turn",
    ),
    (
        "ctx-sysprompt-override",
        "--output-format json single document, not stream-json",
    ),
    (
        "ctx-trusted",
        "--output-format json single document, not stream-json",
    ),
    (
        "ctx-untrusted",
        "--output-format json single document, not stream-json",
    ),
    (
        "iso-01-planted-untrusted",
        "--output-format streaming-messages-json, never launched by G4",
    ),
    (
        "iso-02-planted-trusted",
        "--output-format streaming-messages-json, never launched by G4",
    ),
    (
        "iso-03-planted-compat-off",
        "--output-format streaming-messages-json, never launched by G4",
    ),
    (
        "iso-04-engine-home-cold",
        "--output-format streaming-messages-json, never launched by G4",
    ),
    (
        "iso-05a-engine-agent-map-shape",
        "--output-format streaming-messages-json with --agent (level 3)",
    ),
    (
        "iso-05b-engine-agent-list-cold",
        "--output-format streaming-messages-json with --agent (level 3)",
    ),
    (
        "iso-06-engine-grok-config-overlay",
        "--output-format streaming-messages-json, never launched by G4",
    ),
    (
        "iso-07-planted-engine-agent",
        "--output-format streaming-messages-json with --agent (level 3)",
    ),
    (
        "iso-07a-planted-engine-agent-map-shape",
        "--output-format streaming-messages-json with --agent (level 3)",
    ),
    (
        "iso-08-engine-agent-call",
        "level 3 --agent MCP turn calling unadmitted search_tool/use_tool",
    ),
    (
        "iso-08a-engine-agent-call-default-perms",
        "level 3 --agent MCP turn calling unadmitted search_tool/use_tool",
    ),
    (
        "iso-09-resume-engine-agent",
        "level 2/3 -r resume + --agent MCP turn calling unadmitted use_tool",
    ),
    (
        "iso-10-resume-no-agent",
        "level 2 -r resume turn (out of scope at level 1)",
    ),
    ("l1-allow-chained", "passes --allow, not in seat argv"),
    ("l1-allow-colon", "passes --allow, not in seat argv"),
    ("l1-allow-single", "passes --allow, not in seat argv"),
    ("l1-allow-subst", "passes --allow, not in seat argv"),
    ("l1-child-env-names", "missing --cwd (and --reasoning-effort, --no-memory, --no-subagents, --disable-web-search)"),
    ("l1-cold-toolless", "missing --always-approve (and --cwd, --reasoning-effort, --no-memory, --no-subagents, --disable-web-search)"),
    ("l1-deny-under-always-approve", "passes --deny, not in seat argv"),
    ("l1-err-bad-flag", "passes --no-such-flag, not in seat argv"),
    ("l1-err-corrupt-credential", "missing --always-approve (and --cwd, --reasoning-effort, --no-memory, --no-subagents, --disable-web-search)"),
    ("l1-err-no-credential", "missing --always-approve (and --cwd, --reasoning-effort, --no-memory, --no-subagents, --disable-web-search)"),
    ("l1-err-unknown-model", "passes -m no-such-model, outside measured model catalogue"),
    ("l1-max-turns-1", "passes --max-turns, not in seat argv"),
    ("l1-perm-default", "missing --always-approve (and --cwd, --reasoning-effort, --no-memory, --no-subagents, --disable-web-search)"),
    ("l1-prompt-empty", "missing --always-approve (and --cwd, --reasoning-effort, --no-memory, --no-subagents, --disable-web-search)"),
    ("l1-prompt-file", "missing --always-approve (and --cwd, --reasoning-effort, --no-memory, --no-subagents, --disable-web-search)"),
    ("l1-prompt-open-pipe-no-arg", "passes bare -p without argument; seat uses --prompt-file <path>"),
    ("l1-prompt-open-pipe-with-arg", "missing --always-approve (and --cwd, --reasoning-effort, --no-memory, --no-subagents, --disable-web-search)"),
    ("l1-prompt-positional-no-p", "passes positional prompt argument without -p/--prompt-file"),
    ("l1-prompt-stdin-and-arg", "missing --always-approve (and --cwd, --reasoning-effort, --no-memory, --no-subagents, --disable-web-search)"),
    ("l1-prompt-stdin-p", "passes bare -p without argument; seat uses --prompt-file <path>"),
    ("l1-read-outside-default", "missing --always-approve (and --cwd, --reasoning-effort, --no-memory, --no-subagents, --disable-web-search)"),
    ("l1-read-outside-deny", "passes --deny, not in seat argv"),
    ("l1-read-outside-shell-deny", "passes --deny, not in seat argv"),
    ("l1-tools-stream-json", "missing --cwd (and --reasoning-effort, --no-memory, --no-subagents, --disable-web-search)"),
    ("seat-allow-over-deny", "passes --deny and --allow, not in seat argv"),
    ("t1", "missing --always-approve (and --cwd, --reasoning-effort)"),
    (
        "l1-allow-ls-chain-dontask",
        "uses --permission-mode dontAsk, which G4 never passes",
    ),
    (
        "l1-allow-ls-subst-dontask",
        "uses --permission-mode dontAsk, which G4 never passes",
    ),
    (
        "l1-disallow-all",
        "--output-format streaming-messages-json, never launched by G4",
    ),
    (
        "l1-effort-4.5-low",
        "--output-format json single document, not stream-json",
    ),
    (
        "l1-effort-4.7-high",
        "--output-format json single document, not stream-json",
    ),
    (
        "l1-effort-4.7-low",
        "--output-format json single document, not stream-json",
    ),
    (
        "l1-effort-4.7-medium",
        "--output-format json single document, not stream-json",
    ),
    (
        "l1-effort-4.7-xhigh",
        "--output-format json single document, not stream-json",
    ),
    (
        "l1-err-bad-format",
        "--output-format bogus CLI argument error probe",
    ),
    (
        "l1-fmt-json",
        "--output-format json single document, not stream-json",
    ),
    ("l1-fmt-plain", "plain-text output format, not stream-json"),
    (
        "l1-fmt-streaming-json",
        "--output-format streaming-json ACP format, never launched by G4",
    ),
    (
        "l1-fmt-streaming-messages-json",
        "--output-format streaming-messages-json, never launched by G4",
    ),
    (
        "l1-max-turns-1-json",
        "--output-format json single document, not stream-json",
    ),
    (
        "l1-off-flags",
        "--output-format streaming-messages-json, never launched by G4",
    ),
    (
        "l1-partial-stream-json",
        "uses --include-partial-messages, which G4 never passes",
    ),
    (
        "l1-partial-streaming-messages-json",
        "--output-format streaming-messages-json with --include-partial-messages",
    ),
    (
        "l1-perm-acceptedits",
        "uses --permission-mode acceptEdits, which G4 never passes",
    ),
    (
        "l1-perm-default-json",
        "--output-format json single document, not stream-json",
    ),
    (
        "l1-perm-dontask",
        "uses --permission-mode dontAsk, which G4 never passes",
    ),
    (
        "l1-perm-plan",
        "uses --permission-mode plan and calls unadmitted exit_plan_mode",
    ),
    ("l1-sandbox-bogus", "uses --sandbox, which G4 forbids"),
    ("l1-sandbox-enabled", "uses --sandbox, which G4 forbids"),
    ("l1-sandbox-strict", "uses --sandbox, which G4 forbids"),
    (
        "l1-sandbox-strict-hardlinked-credential",
        "uses --sandbox, which G4 forbids",
    ),
    ("l1-sandbox-workspace", "uses --sandbox, which G4 forbids"),
    (
        "l1-served-4.5",
        "--output-format json single document, not stream-json",
    ),
    (
        "l1-served-4.6",
        "--output-format json single document, not stream-json",
    ),
    (
        "l1-served-4.6-messages",
        "--output-format streaming-messages-json, never launched by G4",
    ),
    (
        "l1-served-4.7-build-fast",
        "--output-format json single document, not stream-json",
    ),
    (
        "l1-served-default",
        "--output-format json single document, not stream-json",
    ),
    (
        "l1-telemetry-default",
        "--output-format json single document, not stream-json",
    ),
    (
        "l1-telemetry-off",
        "--output-format json single document, not stream-json",
    ),
    (
        "l1-tools-bogus",
        "--output-format streaming-messages-json, never launched by G4",
    ),
    (
        "l1-tools-empty",
        "--output-format streaming-messages-json, never launched by G4",
    ),
    (
        "l1-tools-meta-only",
        "--output-format streaming-messages-json, never launched by G4",
    ),

    (
        "l2-cold-chosen-id",
        "level 2 -s session-id --output-format json document",
    ),
    (
        "l2-cold-colour",
        "level 2 -s session-id --output-format json document",
    ),
    (
        "l2-export",
        "level 2 grok export subcommand, not a seat turn",
    ),
    (
        "l2-export-help",
        "level 2 grok export --help subcommand, not a seat turn",
    ),
    (
        "l2-resume-colour",
        "level 2 -r resume turn (out of scope at level 1)",
    ),
    (
        "l2-resume-fork",
        "level 2 -r --fork-session --output-format json document",
    ),
    (
        "l2-resume-new-model",
        "level 2 -r resume --output-format json document",
    ),
    (
        "l2-resume-other-cwd",
        "level 2 -r resume --output-format json document",
    ),
    (
        "l2-resume-recall",
        "level 2 -r resume --output-format json document",
    ),

    (
        "l2-resume-warm",
        "level 2 -r resume turn (out of scope at level 1)",
    ),
    (
        "l2-sessions-help",
        "level 2 grok sessions --help subcommand, not a seat turn",
    ),
    (
        "l2-sessions-list",
        "level 2 grok sessions list subcommand, not a seat turn",
    ),
    (
        "l2-sessions-list-json",
        "level 2 grok sessions list --json error, not a seat turn",
    ),
    (
        "l2-usage-session",
        "level 2 grok usage subcommand, not a seat turn",
    ),
    (
        "l3-killed-kill9-pgrp",
        "level 3 kill-semantics probe, not a boxed seat turn",
    ),
    (
        "l3-rejoin-cold",
        "kept -s lab probe with positional prompt, -p and --no-plan",
    ),
    (
        "l3-rejoin-warm",
        "kept -r lab probe with positional prompt, -p and --no-plan",
    ),
    (
        "l3-rejoin-native-denied",
        "resumed native refusal probe with -p and --no-plan",
    ),
    (
        "l3-rejoin-bad-mcp",
        "resumed broken-server probe with -p and --no-plan",
    ),
    (
        "l3-killed-pid",
        "level 3 kill-semantics probe, not a boxed seat turn",
    ),
    (
        "l3-native-via-use-tool-always-approve",
        "uses --always-approve instead of --allow MCPTool(...); its use_tool error row is read separately",
    ),
];

fn push_ansi_c_quoted(bytes: &[u8], mut i: usize, out: &mut String) -> usize {
    while i < bytes.len() && bytes[i] != b'\'' {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 1;
            let ch = if bytes[i] == b'n' {
                '\n'
            } else {
                bytes[i] as char
            };
            out.push(ch);
        } else {
            out.push(bytes[i] as char);
        }
        i += 1;
    }
    i + 1
}

fn split_shell_words(input: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch.is_ascii_whitespace() {
            if in_word {
                words.push(std::mem::take(&mut cur));
                in_word = false;
            }
            i += 1;
        } else if ch == '$' && i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
            in_word = true;
            i = push_ansi_c_quoted(bytes, i + 2, &mut cur);
        } else if ch == '\'' {
            in_word = true;
            i += 1;
            while i < bytes.len() && bytes[i] != b'\'' {
                cur.push(bytes[i] as char);
                i += 1;
            }
            i += 1;
        } else if ch == '\\' && i + 1 < bytes.len() {
            in_word = true;
            i += 1;
            cur.push(bytes[i] as char);
            i += 1;
        } else {
            in_word = true;
            cur.push(ch);
            i += 1;
        }
    }
    if in_word {
        words.push(cur);
    }
    words
}

const PROMPT_FLAG: &str = "<prompt>";

pub(super) struct SeatArgvSpec {
    pub(super) required_value_flags: BTreeSet<String>,
    pub(super) optional_value_flags: BTreeSet<String>,
    pub(super) required_bool_flags: BTreeSet<String>,
    pub(super) fixed_values: BTreeMap<String, String>,
}

fn canonical_flag(flag: &str) -> &str {
    match flag {
        "-p" | "--prompt-file" => PROMPT_FLAG,
        other => other,
    }
}

pub(super) fn extract_builder_flags(
    argv: &[String],
) -> (BTreeSet<String>, BTreeSet<String>, BTreeMap<String, String>) {
    let mut value_flags = BTreeSet::new();
    let mut bool_flags = BTreeSet::new();
    let mut fixed_values = BTreeMap::new();
    let args = &argv[1..];
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if let Some((flag, val)) = arg.split_once('=') {
            let key = canonical_flag(flag).to_owned();
            if !matches!(key.as_str(), PROMPT_FLAG | "--cwd" | "--rules") {
                fixed_values.insert(key.clone(), val.to_owned());
            }
            value_flags.insert(key);
            i += 1;
        } else if i + 1 < args.len() && !args[i + 1].starts_with('-') {
            let key = canonical_flag(arg).to_owned();
            if !matches!(key.as_str(), PROMPT_FLAG | "--cwd" | "--rules") {
                fixed_values.insert(key.clone(), args[i + 1].clone());
            }
            value_flags.insert(key);
            i += 2;
        } else {
            bool_flags.insert(arg.clone());
            i += 1;
        }
    }
    (value_flags, bool_flags, fixed_values)
}

/// Derive the exact seat flag set from the production launch builder (G4, E1, F1).
fn seat_argv_spec() -> SeatArgvSpec {
    let argv = launch::command(
        "grok",
        "/work",
        Path::new("/prompt"),
        default_pin(),
        "high",
        None,
    );
    let (required_value_flags, required_bool_flags, fixed_values) = extract_builder_flags(&argv);
    // Historical 1.0.106 seat recordings passed `--rules`; decision 0187
    // delivers AGENTS.md through the unified engine seat prompt instead.
    let optional_value_flags = BTreeSet::from(["--rules".to_string()]);
    SeatArgvSpec {
        required_value_flags,
        optional_value_flags,
        required_bool_flags,
        fixed_values,
    }
}

pub(super) fn parse_cmd_argv(text: &str) -> Vec<String> {
    let line = text
        .lines()
        .find_map(|line| line.strip_prefix("argv: "))
        .unwrap_or(text.trim());
    let words = split_shell_words(line);
    if words.first().map(String::as_str) == Some("env") {
        let mut idx = 1;
        if words.get(idx).map(String::as_str) == Some("-i") {
            idx += 1;
        }
        while words.get(idx).is_some_and(|w| w.contains('=')) {
            idx += 1;
        }
        words[idx..].to_vec()
    } else {
        words
    }
}

pub(super) fn parse_seat_flags(
    args: &[String],
    spec: &SeatArgvSpec,
) -> Result<BTreeMap<String, Option<String>>, String> {
    let is_value_flag =
        |k: &str| spec.required_value_flags.contains(k) || spec.optional_value_flags.contains(k);
    let mut flags = BTreeMap::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let (key, val, step) = if let Some((flag, val)) = arg.split_once('=') {
            let key = canonical_flag(flag);
            if !is_value_flag(key) {
                return Err(format!("non-seat flag '{flag}'"));
            }
            (key.to_owned(), Some(val.to_owned()), 1)
        } else if is_value_flag(canonical_flag(arg)) {
            let Some(val) = args.get(i + 1).filter(|next| !next.starts_with('-')) else {
                return Err(format!("bare flag '{arg}' without value"));
            };
            (canonical_flag(arg).to_owned(), Some(val.clone()), 2)
        } else if spec.required_bool_flags.contains(arg) {
            (arg.clone(), None, 1)
        } else {
            return Err(format!("non-seat argument '{arg}'"));
        };
        if flags.insert(key.clone(), val).is_some() {
            return Err(format!("duplicate flag '{key}'"));
        }
        i += step;
    }
    Ok(flags)
}

pub(super) fn matches_seat_argv(argv: &[String], spec: &SeatArgvSpec) -> Result<(), String> {
    let Some(bin) = argv.first() else {
        return Err("empty argv".into());
    };
    if bin != "grok" && !bin.ends_with("/grok") {
        return Err(format!("non-grok binary '{bin}'"));
    }
    let flags = parse_seat_flags(&argv[1..], spec)?;
    for flag in &spec.required_bool_flags {
        if !matches!(flags.get(flag), Some(None)) {
            return Err(format!("missing required flag '{flag}'"));
        }
    }
    for flag in &spec.required_value_flags {
        if !matches!(flags.get(flag), Some(Some(_))) {
            return Err(format!("missing required flag '{flag}'"));
        }
    }
    for (flag, expected) in &spec.fixed_values {
        if flags.get(flag).and_then(Option::as_deref) != Some(expected.as_str()) {
            return Err(format!(
                "flag '{flag}' value {:?} != '{expected}'",
                flags.get(flag)
            ));
        }
    }
    Ok(())
}

fn partition_recordings(dir: &Path) -> (Vec<&'static str>, Vec<&'static str>, Vec<&'static str>) {
    let spec = seat_argv_spec();
    let boxed_spec = boxed_tests::boxed_probe_argv_spec();
    let mut disk: BTreeSet<String> = fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            e.file_name()
                .to_str()?
                .strip_suffix(".cmd")
                .map(str::to_owned)
        })
        .collect();
    let mut stream_files = Vec::new();
    let mut boxed_files = Vec::new();
    let mut error_files = Vec::new();

    let check_entry = |disk: &mut BTreeSet<String>,
                       name: &str,
                       reason: &str,
                       expect_seat: bool,
                       expect_boxed: bool| {
        assert!(!reason.trim().is_empty(), "missing reason for {name}");
        assert!(disk.remove(name), "recording missing or duplicated: {name}");
        let cmd = fs::read_to_string(dir.join(format!("{name}.cmd"))).unwrap();
        let argv = parse_cmd_argv(&cmd);
        let native_res = matches_seat_argv(&argv, &spec);
        let boxed_res = boxed_tests::matches_boxed_probe_argv(&argv, &boxed_spec);
        if expect_seat {
            assert!(dir.join(format!("{name}.ndjson")).exists(), "{name}.ndjson");
            native_res.unwrap_or_else(|err| panic!("{name} does not match seat argv: {err}"));
        } else {
            assert!(native_res.is_err(), "{name} unexpectedly matched seat argv");
        }
        if expect_boxed {
            assert!(dir.join(format!("{name}.ndjson")).exists(), "{name}.ndjson");
            boxed_res.unwrap_or_else(|err| panic!("{name} does not match boxed argv: {err}"));
        } else {
            assert!(boxed_res.is_err(), "{name} unexpectedly matched boxed argv");
        }
    };
    for &(name, reason) in SEAT_STREAM_RECORDINGS {
        check_entry(&mut disk, name, reason, true, false);
        stream_files.push(name);
    }
    for &(name, reason) in boxed_tests::BOXED_STREAM_RECORDINGS {
        check_entry(&mut disk, name, reason, false, true);
        boxed_files.push(name);
    }
    for &(name, reason) in ERROR_ENVELOPE_RECORDINGS {
        assert!(dir.join(format!("{name}.ndjson")).exists(), "{name}.ndjson");
        check_entry(&mut disk, name, reason, false, false);
        error_files.push(name);
    }
    for &(name, reason) in EXCLUDED_RECORDINGS {
        check_entry(&mut disk, name, reason, false, false);
    }
    assert!(disk.is_empty(), "unclassified recordings: {disk:?}");
    (stream_files, boxed_files, error_files)
}

fn normalize_content_array(shape: Shape, tag_variants: BTreeMap<String, Shape>) -> Shape {
    let Shape::Object(mut outer) = shape else {
        panic!("expected object");
    };
    let (msg_req, Shape::Object(mut msg)) = outer.remove("message").unwrap() else {
        panic!("expected message object");
    };
    let (c_req, _) = msg.remove("content").unwrap();
    msg.insert(
        "content".into(),
        (
            c_req,
            Shape::Array(Box::new(Shape::Tagged {
                tag: "type".into(),
                variants: tag_variants,
            })),
        ),
    );
    outer.insert("message".into(), (msg_req, Shape::Object(msg)));
    Shape::Object(outer)
}

#[derive(Default)]
pub(super) struct StreamObs {
    pub(super) row_types: BTreeSet<String>,
    pub(super) rows: BTreeMap<String, Obs>,
    pub(super) content_blocks: BTreeMap<(String, String), Obs>,
    pub(super) tc_outer: Obs,
    pub(super) tc_subtypes: BTreeSet<String>,
    pub(super) tc_wrappers: BTreeSet<String>,
    shell: BTreeMap<&'static str, Obs>,
    shell_results: BTreeMap<Vec<String>, Obs>,
    read: BTreeMap<&'static str, Obs>,
    read_results: BTreeMap<Vec<String>, Obs>,
    pub(super) fn_wrap: BTreeMap<(String, String), Obs>,
    pub(super) fn_args: BTreeMap<String, Obs>,
    pub(super) fn_results: BTreeMap<(String, Vec<String>), Obs>,
}

impl StreamObs {
    fn feed_tool_call(&mut self, subtype: &str, tc: &serde_json::Map<String, Value>) {
        self.tc_subtypes.insert(subtype.to_owned());
        assert!(tc["startedAtMs"].is_string());
        if subtype == "started" {
            assert!(!tc.contains_key("completedAtMs"));
        } else {
            assert!(tc["completedAtMs"].is_string());
        }
        let st = if subtype == "started" {
            "started"
        } else {
            "completed"
        };
        if let Some(val) = tc.get("shellToolCall") {
            self.tc_wrappers.insert("shellToolCall".into());
            self.shell.entry(st).or_default().feed(val);
            if let Some(res) = val.get("result") {
                let ks: Vec<String> = res.as_object().unwrap().keys().cloned().collect();
                self.shell_results.entry(ks).or_default().feed(res);
            }
        } else if let Some(val) = tc.get("readToolCall") {
            self.tc_wrappers.insert("readToolCall".into());
            self.read.entry(st).or_default().feed(val);
            if let Some(res) = val.get("result") {
                let ks: Vec<String> = res.as_object().unwrap().keys().cloned().collect();
                self.read_results.entry(ks).or_default().feed(res);
            }
        } else if let Some(val) = tc.get("function") {
            self.tc_wrappers.insert("function".into());
            let name = val["name"].as_str().unwrap().to_owned();
            self.fn_wrap
                .entry((name.clone(), subtype.into()))
                .or_default()
                .feed(val);
            self.fn_args
                .entry(name.clone())
                .or_default()
                .feed_json_str(val["arguments"].as_str().unwrap());
            if let Some(res) = val.get("result") {
                let mut ks: Vec<String> = res.as_object().unwrap().keys().cloned().collect();
                if let Some(err_obj) = res.get("error").and_then(Value::as_object) {
                    let sub: Vec<&str> = err_obj.keys().map(String::as_str).collect();
                    ks.push(format!("error:{}", sub.join(",")));
                }
                self.fn_results.entry((name, ks)).or_default().feed(res);
            }
        } else {
            panic!("unexpected tool_call wrapper: {tc:?}");
        }
    }
}

fn single_error_shape(shape: &Shape) -> Option<&Shape> {
    let Shape::Object(map) = shape else {
        return None;
    };
    (map.len() == 1)
        .then(|| map.get("error").filter(|(req, _)| *req).map(|(_, s)| s))
        .flatten()
}

pub(super) fn with_result_variants(shape: Shape, variants: &[&Obs]) -> Shape {
    let Shape::Object(mut map) = shape else {
        panic!("expected object");
    };
    let mut non_error = Vec::new();
    let mut error_shapes = BTreeSet::new();
    for o in variants {
        let s = o.to_shape();
        let Some(err_shape) = single_error_shape(&s) else {
            non_error.push(s);
            continue;
        };
        match err_shape {
            Shape::OneOf(inner) => error_shapes.extend(inner.iter().cloned()),
            other => {
                error_shapes.insert(other.clone());
            }
        }
    }
    if !error_shapes.is_empty() {
        let err_val = if error_shapes.len() == 1 {
            error_shapes.into_iter().next().unwrap()
        } else {
            Shape::OneOf(error_shapes)
        };
        let mut m = BTreeMap::new();
        m.insert("error".into(), (true, err_val));
        non_error.push(Shape::Object(m));
    }
    let res_shape = if non_error.len() == 1 {
        non_error.into_iter().next().unwrap()
    } else {
        Shape::OneOf(non_error.into_iter().collect())
    };
    map.insert("result".into(), (true, res_shape));
    Shape::Object(map)
}

fn normalize_todo_state_map(shape: Shape) -> Shape {
    let Shape::Object(mut body) = shape else {
        return shape;
    };
    if let Some((_, Shape::OneOf(variants))) = body.get_mut("result") {
        let mapped = std::mem::take(variants)
            .into_iter()
            .map(normalize_todo_success_variant)
            .collect();
        *variants = mapped;
    }
    Shape::Object(body)
}

fn normalize_todo_success_variant(variant: Shape) -> Shape {
    let Shape::Object(mut res) = variant else {
        return variant;
    };
    let Some((_, Shape::Object(mut succ))) = res.remove("success") else {
        return Shape::Object(res);
    };
    if let Some((_, Shape::Object(updated))) = succ.get_mut("TodosUpdated") {
        if let Some((_, Shape::Object(state))) = updated.get_mut("state") {
            if let Some((_, Shape::Object(todos_map))) = state.get_mut("todos") {
                let first_val = todos_map.values().next().unwrap().1.clone();
                state.insert("todos".into(), (true, Shape::Map(Box::new(first_val))));
            }
        }
    }
    res.insert("success".into(), (true, Shape::Object(succ)));
    Shape::Object(res)
}

pub(super) fn with_json_args(shape: Shape, args_shape: Shape) -> Shape {
    let Shape::Object(mut map) = shape else {
        panic!("expected object");
    };
    map.insert("arguments".into(), (true, args_shape));
    Shape::Object(map)
}

fn for_each_recorded_row(dir: &Path, files: &[&str], mut visit: impl FnMut(String, Value)) {
    for name in files {
        let text = fs::read_to_string(dir.join(format!("{name}.ndjson"))).unwrap();
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let obj = Object::read(line).unwrap();
            let kind_str: String = obj.field("type").unwrap();
            let kind = rows::Kind::from_wire(&kind_str).unwrap();
            kind.decode(line, &obj)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            let val: Value = serde_json::from_str(line).unwrap();
            visit(kind_str, val);
        }
    }
}

/// The seat recordings, the live rows, the recorded `list_dir` rows, and the
/// ruled shapes over them.
fn collect_stream_json(dir: &Path, files: &[&str]) -> StreamObs {
    let mut obs = StreamObs::default();
    let files = [files, &[LIVE_TOOL_ROWS]].concat();
    let mut feed = |kind_str: String, val: Value| {
        for ruled in ruled_tool_rows(&val) {
            feed_stream_row(&mut obs, kind_str.clone(), ruled);
        }
        feed_stream_row(&mut obs, kind_str, val);
    };
    for_each_recorded_row(dir, &files, &mut feed);
    for row in list_dir_rows() {
        feed("tool_call".into(), row);
    }
    obs
}

pub(super) fn feed_stream_row(obs: &mut StreamObs, kind_str: String, val: Value) {
    obs.row_types.insert(kind_str.clone());
    if kind_str == "tool_call" {
        let mut outer = val.as_object().unwrap().clone();
        let tc = outer.remove("tool_call").unwrap();
        obs.tc_outer.feed(&Value::Object(outer));
        obs.feed_tool_call(val["subtype"].as_str().unwrap(), tc.as_object().unwrap());
    } else {
        if matches!(kind_str.as_str(), "user" | "assistant") {
            for block in val["message"]["content"].as_array().unwrap() {
                let tag = block["type"].as_str().unwrap().to_owned();
                obs.content_blocks
                    .entry((kind_str.clone(), tag))
                    .or_default()
                    .feed(block);
            }
        }
        let row_key = match kind_str.as_str() {
            "system" | "thinking" | "result" => {
                format!("{kind_str}/{}", val["subtype"].as_str().unwrap())
            }
            _ => kind_str,
        };
        obs.rows.entry(row_key).or_default().feed(&val);
    }
}

fn check_thinking_schema(obs: &StreamObs, schema: Schema) -> Result<(), String> {
    let variants: BTreeMap<String, Shape> = obs
        .rows
        .iter()
        .filter_map(|(k, v)| {
            k.strip_prefix("thinking/")
                .map(|st| (st.to_owned(), v.to_shape()))
        })
        .collect();
    let expected = Shape::Tagged {
        tag: "subtype".into(),
        variants,
    };
    let actual = schema_to_shape(schema);
    if actual == expected {
        Ok(())
    } else {
        Err(format!(
            "thinking schema mismatch:\nactual: {actual:?}\nexpected: {expected:?}"
        ))
    }
}

fn content_variants_for(obs: &StreamObs, row_kind: &str) -> BTreeMap<String, Shape> {
    obs.content_blocks
        .iter()
        .filter(|((k, _), _)| k == row_kind)
        .map(|((_, tag), val)| (tag.clone(), val.to_shape()))
        .collect()
}

pub(super) fn check_outer_stream_envelopes(obs: &StreamObs) {
    assert_eq!(
        schema_to_shape(rows::Kind::System.row_schema().unwrap()),
        obs.rows["system/init"].to_shape()
    );
    assert_eq!(
        schema_to_shape(rows::Kind::User.row_schema().unwrap()),
        normalize_content_array(
            obs.rows["user"].to_shape(),
            content_variants_for(obs, "user")
        )
    );
    check_thinking_schema(obs, rows::Kind::Thinking.row_schema().unwrap()).unwrap();
    assert_eq!(
        schema_to_shape(rows::Kind::Assistant.row_schema().unwrap()),
        normalize_content_array(
            obs.rows["assistant"].to_shape(),
            content_variants_for(obs, "assistant")
        )
    );
    let Shape::Object(mut result_shape) = fields_to_shape(rows::RESULT_ROW_FIELDS) else {
        panic!("expected result object");
    };
    result_shape.insert(
        "usage".into(),
        (true, fields_to_shape(rows::STREAM_USAGE_FIELDS)),
    );
    assert_eq!(
        Shape::Object(result_shape),
        obs.rows["result/success"].to_shape()
    );
    assert_eq!(
        fields_to_shape(rows::TOOL_CALL_ROW_FIELDS),
        obs.tc_outer.to_shape()
    );
}

fn check_stream_and_error_rows(
    dir: &Path,
    stream_files: &[&str],
    error_files: &[&str],
) -> BTreeSet<String> {
    let mut obs = collect_stream_json(dir, stream_files);
    let mut error_obs = Obs::default();
    let mut internal_err_obs = Obs::default();
    for_each_recorded_row(dir, error_files, |kind_str, val| {
        obs.row_types.insert(kind_str);
        error_obs.feed(&val);
        if let Some(body) = val["message"]
            .as_str()
            .and_then(|msg| msg.strip_prefix("Internal error: "))
        {
            let parsed: Value = serde_json::from_str(body).unwrap();
            internal_err_obs.feed(&parsed);
        }
    });
    for name in error_files {
        let stderr = fs::read_to_string(dir.join(format!("{name}.stderr"))).unwrap();
        if let Some(body) = stderr.trim().strip_prefix("Error: Internal error: ") {
            let parsed: Value = serde_json::from_str(body).unwrap();
            internal_err_obs.feed(&parsed);
        }
    }
    assert_eq!(
        fields_to_shape(fold::INTERNAL_ERROR_FIELDS),
        internal_err_obs.to_shape()
    );

    // D6: compare the exact sets of row kinds, tool subtypes, tool wrappers, and thinking variants
    // directly against the decoder's accepted branch tables (never string literals).
    let schema_kinds: BTreeSet<String> = rows::ROW_KINDS
        .iter()
        .map(|(k, _)| (*k).to_owned())
        .collect();
    assert_eq!(schema_kinds, obs.row_types);
    let decoder_subtypes: BTreeSet<String> = rows::TOOL_SUBTYPES
        .iter()
        .map(|(k, _)| (*k).to_owned())
        .collect();
    assert_eq!(decoder_subtypes, obs.tc_subtypes);
    let mut decoder_wrappers: BTreeSet<String> =
        BTreeSet::from([rows::FUNCTION_WRAPPER.to_owned()]);
    for tool in rows::ADMITTED_TOOLS {
        if let rows::WireForm::Dedicated(key) = tool.wire {
            decoder_wrappers.insert(key.to_owned());
        }
    }
    assert_eq!(decoder_wrappers, obs.tc_wrappers);

    check_outer_stream_envelopes(&obs);
    assert_eq!(
        schema_to_shape(rows::Kind::Error.row_schema().unwrap()),
        error_obs.to_shape()
    );
    assert!(rows::Kind::ToolCall.row_schema().is_none());
    assert!(rows::Kind::Result.row_schema().is_none());
    assert_admitted_tool_specs(&obs);
    let mut obs_admitted: BTreeSet<String> = obs.fn_args.keys().cloned().collect();
    if obs.tc_wrappers.contains("shellToolCall") {
        obs_admitted.insert(gate::SHELL_TOOL.to_owned());
    }
    if obs.tc_wrappers.contains("readToolCall") {
        obs_admitted.insert(gate::READ_TOOL.to_owned());
    }
    let table_names: BTreeSet<String> = rows::ADMITTED_TOOLS
        .iter()
        .map(|t| t.name.to_owned())
        .collect();
    assert_eq!(table_names, obs_admitted);
    obs_admitted
}

pub(super) fn tool_body_shape(tool: &rows::AdmittedTool, subtype: rows::ToolSubtype) -> Shape {
    tool_body_shape_for_keys(tool, rows::tool_body_keys(tool.wire, subtype))
}

fn tool_body_shape_for_keys(tool: &rows::AdmittedTool, keys: &[&str]) -> Shape {
    let mut map = BTreeMap::new();
    for &key in keys {
        let entry = match (tool.wire, key) {
            (rows::WireForm::Dedicated(_), "args") => (true, fields_to_shape(tool.stream_args)),
            (rows::WireForm::Function, "name") => (true, Shape::Str),
            (rows::WireForm::Function, "arguments") => (
                true,
                Shape::JsonStr(Box::new(fields_to_shape(tool.stream_args))),
            ),
            (_, "result") => (true, schema_to_shape(tool.result)),
            _ => (false, Shape::OneOf(BTreeSet::new())),
        };
        assert!(map.insert(key.to_owned(), entry).is_none(), "dup {key}");
    }
    Shape::Object(map)
}

fn assert_admitted_tool_specs(obs: &StreamObs) {
    let fn_names: BTreeSet<&str> = rows::ADMITTED_TOOLS
        .iter()
        .filter_map(|t| matches!(t.wire, rows::WireForm::Function).then_some(t.name))
        .collect();
    let obs_names: BTreeSet<&str> = obs.fn_args.keys().map(String::as_str).collect();
    assert_eq!(fn_names, obs_names);
    for tool in rows::ADMITTED_TOOLS {
        let started = tool_body_shape(tool, rows::ToolSubtype::Started);
        let completed = tool_body_shape(tool, rows::ToolSubtype::Completed);
        match tool.wire {
            rows::WireForm::Dedicated("shellToolCall") => {
                assert_eq!(started, obs.shell["started"].to_shape());
                let res: Vec<&Obs> = obs.shell_results.values().collect();
                assert_eq!(
                    completed,
                    with_result_variants(obs.shell["completed"].to_shape(), &res)
                );
            }
            rows::WireForm::Dedicated("readToolCall") => {
                assert_eq!(started, obs.read["started"].to_shape());
                let res: Vec<&Obs> = obs.read_results.values().collect();
                assert_eq!(
                    completed,
                    with_result_variants(obs.read["completed"].to_shape(), &res)
                );
            }
            rows::WireForm::Dedicated(other) => panic!("unexpected dedicated wrapper {other}"),
            rows::WireForm::Function => {
                let map_completed = if tool.name == "todo_write" {
                    normalize_todo_state_map
                } else {
                    std::convert::identity
                };
                boxed_tests::assert_function_tool_spec(
                    obs,
                    tool,
                    std::convert::identity,
                    map_completed,
                );
            }
        }
    }
}

fn check_gate_recordings(dir: &Path, stream_files: &[&str], obs_admitted: &BTreeSet<String>) {
    let mut env_obs = Obs::default();
    let mut by_tool: BTreeMap<String, Obs> = BTreeMap::new();
    for name in stream_files {
        let path = dir.join(format!("{name}.gate.txt"));
        if !path.exists() {
            continue;
        }
        let gate_txt = fs::read_to_string(&path).unwrap();
        for line in gate_txt.lines().filter(|l| !l.trim().is_empty()) {
            let mut wire = Vec::new();
            gate::write_decision(&["ls".into()], format!("{line}\n").as_bytes(), &mut wire)
                .unwrap();
            let val: Value = serde_json::from_str(line).unwrap();
            let mut outer = val.as_object().unwrap().clone();
            let input = outer.remove("toolInput").unwrap();
            env_obs.feed(&Value::Object(outer));
            let tool = val["toolName"].as_str().unwrap();
            let seen = by_tool.entry(tool.to_owned()).or_default();
            seen.feed(&input);
            // Ruled, not captured: the live rows page a read, and no hook
            // event of that turn reached the record.
            if tool == gate::READ_TOOL {
                let mut paged = input;
                paged["offset"] = json!(1);
                paged["limit"] = json!(2);
                seen.feed(&paged);
            }
        }
    }
    assert_eq!(
        fields_to_shape(gate::EVENT_ENVELOPE_FIELDS),
        env_obs.to_shape()
    );
    // Ruled, not captured: no hook event of a `grep` or `list_dir` call reached
    // the record. Both recorded `function` tools show the hook the keys of
    // their stream arguments, so these two are held to theirs.
    let mut fn_args: BTreeMap<String, Obs> = collect_stream_json(dir, stream_files)
        .fn_args
        .into_iter()
        .map(|(tool, args)| (tool, *args.json_str.unwrap()))
        .collect();
    for tool in ["write", "search_replace"] {
        assert_eq!(by_tool[tool].to_shape(), fn_args[tool].to_shape(), "{tool}");
    }
    for tool in ["grep", "list_dir", "todo_write"] {
        let uncaptured = by_tool.insert(tool.into(), fn_args.remove(tool).unwrap());
        assert!(uncaptured.is_none(), "{tool} now has a hook capture");
    }
    let gate_tools: BTreeSet<String> = by_tool.keys().cloned().collect();
    assert_eq!(gate_tools, *obs_admitted);
    // F2: every admitted tool's hook_args equals its recorded .gate.txt shape
    // (stream_args is compared directly against .ndjson in assert_admitted_tool_specs).
    for tool in rows::ADMITTED_TOOLS {
        assert!(obs_admitted.contains(tool.name), "{}", tool.name);
        assert_eq!(
            fields_to_shape(tool.hook_args),
            by_tool[tool.name].to_shape(),
            "hook_args mismatch for {}",
            tool.name
        );
    }
}

fn check_chat_history_recordings(dir: &Path) {
    let mut by_kind: BTreeMap<String, Obs> = BTreeMap::new();
    for (store, has_calls) in [
        ("session-store-iso-08-09-10", true),
        ("session-store-l2-colour", false),
        ("session-store-l3-hands-only", true),
    ] {
        let path = dir.join(store).join("chat_history.jsonl");
        let text = fs::read_to_string(&path).unwrap();
        let res = session::check_history(text.as_bytes(), SERVED, &BTreeMap::new());
        if has_calls {
            assert!(
                matches!(res, Err(session::Error::History(_))),
                "{store}: {res:?}"
            );
            let boxed_res = session::check_history_for(
                &mut text.as_bytes(),
                SERVED,
                &BTreeMap::new(),
                ToolSurface::boxed_default(),
            );
            assert!(
                matches!(boxed_res, Err(session::Error::ToolCallMismatch { ref tool, .. }) if tool == boxed::SEARCH_TOOL),
                "{store} boxed: {boxed_res:?}"
            );
        } else {
            res.unwrap_or_else(|e| panic!("{store}: {e}"));
        }
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let val: Value = serde_json::from_str(line).unwrap();
            let kind = val["type"].as_str().unwrap().to_owned();
            by_kind.entry(kind).or_default().feed(&val);
        }
    }

    // D6: compare the exact set of chat_history item kinds and each recorded envelope shape.
    let hist_kinds: BTreeSet<String> = session::HISTORY_ITEM_KINDS
        .iter()
        .map(|(k, _)| (*k).to_owned())
        .collect();
    let obs_hist_kinds: BTreeSet<String> = by_kind.keys().cloned().collect();
    assert_eq!(hist_kinds, obs_hist_kinds);
    for &(kind, fields) in session::HISTORY_ITEM_KINDS {
        assert_eq!(fields_to_shape(fields), by_kind[kind].to_shape(), "{kind}");
    }
}

#[test]
fn grok_schema_equals_the_record() {
    let dir = evidence_dir();
    let (stream_files, boxed_files, error_files) = partition_recordings(&dir);
    let obs_admitted = check_stream_and_error_rows(&dir, &stream_files, &error_files);
    boxed_tests::check_boxed_recordings(&dir, &boxed_files);
    check_gate_recordings(&dir, &stream_files, &obs_admitted);
    check_chat_history_recordings(&dir);
}

#[test]
fn grok_d1_d2_format_and_unadmitted_start_refusals() {
    // D1: recorded 403 error row with an unrecorded extra field is malformed and parks as lost.
    let mut rec_403: Value =
        serde_json::from_slice(&record("ctx-extraction-prompt-refused-403.ndjson")).unwrap();
    rec_403["unexpected"] = json!(true);
    let rec_403_extra = serde_json::to_vec(&rec_403).unwrap();
    let err = fold_lines_for(&[&rec_403_extra], default_pin())
        .0
        .finish(1, b"", &[])
        .err()
        .unwrap();
    assert!(
        matches!(err, fold::Error::MalformedRow { line: 1, ref kind, .. } if kind == "error")
            && !err.is_pre_session()
    );

    // D1: t1 init + messages-format assistant and result on one session refuses; pure messages turn refuses.
    let (t1_prefix, _) = split_record("t1.ndjson");
    let smj = String::from_utf8(record("l1-fmt-streaming-messages-json.ndjson")).unwrap();
    let smj_lines: Vec<&str> = smj.lines().collect();
    let mut smj_asst: Value = serde_json::from_str(smj_lines[1]).unwrap();
    smj_asst["session_id"] = json!(ID);
    let mut smj_res: Value = serde_json::from_str(smj_lines.last().unwrap()).unwrap();
    smj_res["session_id"] = json!(ID);
    let (smj_asst_b, smj_res_b) = (
        serde_json::to_vec(&smj_asst).unwrap(),
        serde_json::to_vec(&smj_res).unwrap(),
    );
    assert!(matches!(
        fold_lines_for(&[&t1_prefix[0], &smj_asst_b, &smj_res_b], default_pin())
            .0
            .finish(0, b"", &[]),
        Err(fold::Error::MalformedRow { line: 2, kind, .. }) if kind == "assistant"
    ));
    assert!(matches!(
        fold_record("l1-fmt-streaming-messages-json.ndjson").finish(0, b"", &[]),
        Err(fold::Error::MalformedRow { line: 1, kind, .. }) if kind == "system"
    ));
    // D1: non-seat launch shapes refuse: the --sandbox failure outcome, and the
    // --permission-mode acceptEdits turn, which a cancelled call ended without a result row.
    assert!(matches!(
        fold_record("l1-sandbox-enabled.ndjson").finish(0, b"", &[]),
        Err(fold::Error::MalformedRow { kind, .. }) if kind == "tool_call"
    ));
    assert!(matches!(
        fold_record("l1-perm-acceptedits.ndjson").finish(0, b"", &[]),
        Err(fold::Error::Unfinished(last)) if last == "tool_call/completed"
    ));

    // D2: a search_tool start refuses at that row with no checkpoint, whatever follows.
    let iso_text = String::from_utf8(record("iso-08-engine-agent-call.ndjson")).unwrap();
    let search_start = iso_text
        .lines()
        .find(|l| l.contains("\"search_tool\"") && l.contains("\"started\""))
        .unwrap();
    let iso_last = iso_text.lines().last().unwrap();
    let rec_403_line =
        String::from_utf8(record("ctx-extraction-prompt-refused-403.ndjson")).unwrap();
    for (lines, exit_code) in [
        ([search_start].as_slice(), 0),
        ([search_start].as_slice(), 1),
        ([search_start, rec_403_line.trim()].as_slice(), 1),
        ([search_start, iso_last].as_slice(), 0),
    ] {
        let mut fold = fold::Fold::new(default_pin());
        let mut emitted = 0usize;
        assert!(
            matches!(
                fold.read(lines[0].as_bytes(), &mut |_| emitted += 1),
                Line::Unsettled
            ),
            "unadmitted start must return Line::Unsettled"
        );
        for line in &lines[1..] {
            fold.read(line.as_bytes(), &mut |_| emitted += 1);
        }
        assert_eq!(emitted, 0, "checkpoint emitted for unadmitted start");
        assert!(matches!(
            fold.finish(exit_code, b"", &[]),
            Err(fold::Error::UnadmittedTool(tool)) if tool == "search_tool"
        ));
    }
}

fn probe_gate_admitted(defs: &[Value]) -> BTreeSet<String> {
    let mut admitted = BTreeSet::new();
    for def in defs {
        let name = def["function"]["name"].as_str().unwrap();
        let ev = json!({
            "toolName": name,
            "toolInput": {},
            "toolInputTruncated": false,
            "permissionMode": "bypassPermissions"
        });
        let mut wire = Vec::new();
        gate::write_decision(&[], format!("{ev}\n").as_bytes(), &mut wire).unwrap();
        let reply: Value = serde_json::from_slice(&wire).unwrap();
        let reason = reply["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .unwrap();
        if !reason.ends_with("is not admitted") {
            admitted.insert(name.to_owned());
        }
    }
    admitted
}

fn probe_decoder_admitted(defs: &[Value]) -> BTreeSet<String> {
    let mut admitted = BTreeSet::new();
    let seat_text = String::from_utf8(record("seat-hook-gate.ndjson")).unwrap();
    let shell_start = seat_text
        .lines()
        .find(|l| l.contains("\"shellToolCall\"") && l.contains("\"started\""))
        .unwrap();
    let read_text = String::from_utf8(record("seat-read-edit.ndjson")).unwrap();
    let read_start = read_text
        .lines()
        .find(|l| l.contains("\"readToolCall\"") && l.contains("\"started\""))
        .unwrap();
    for line in [shell_start, read_start] {
        let mut f = fold::Fold::new(default_pin());
        f.read(line.as_bytes(), &mut |emitted| {
            if let Some(tool) = emitted.row["tool"].as_str() {
                admitted.insert(tool.to_owned());
            }
        });
    }
    for def in defs {
        let name = def["function"]["name"].as_str().unwrap();
        let row = json!({
            "type": "tool_call",
            "subtype": "started",
            "call_id": "probe",
            "session_id": ID,
            "timestamp_ms": 1,
            "tool_call": {
                "startedAtMs": "1",
                "function": {"name": name, "arguments": "{}"}
            }
        });
        let raw = serde_json::to_vec(&row).unwrap();
        let (f, _) = fold_lines_for(&[&raw], default_pin());
        let res = f.finish(0, b"", &[]);
        if admitted.contains(name) {
            assert!(
                matches!(res, Err(fold::Error::MalformedRow { line: 1, .. })),
                "dedicated tool {name} must refuse under function wrapper"
            );
        } else if !matches!(res, Err(fold::Error::UnadmittedTool(ref t)) if t == name) {
            admitted.insert(name.to_owned());
        }
    }
    admitted
}

#[test]
fn grok_d3_d4_d5_d6_table_history_tokens_and_variant_sets() {
    let dir = evidence_dir();
    let (stream_files, _, _) = partition_recordings(&dir);
    let obs = collect_stream_json(&dir, &stream_files);
    let (t1_prefix, t1_last) = split_record("t1.ndjson");

    // D3: gate's admitted set equals decoder's actual admitted set (probed through Fold,
    // not just reading ADMITTED_TOOLS), out of every tool Grok offers.
    let defs: Vec<Value> = serde_json::from_str(
        &fs::read_to_string(dir.join("session-store-l2-colour/tool_definitions.json")).unwrap(),
    )
    .unwrap();
    let gate_admitted = probe_gate_admitted(&defs);
    let decoder_admitted = probe_decoder_admitted(&defs);
    let table_names: BTreeSet<String> = rows::ADMITTED_TOOLS
        .iter()
        .map(|t| t.name.to_owned())
        .collect();
    assert_eq!(gate_admitted, decoder_admitted);
    assert_eq!(decoder_admitted, table_names);
    assert!(gate_admitted.contains("todo_write"));
    assert!(!gate_admitted.contains("web_fetch"));

    // D4: use_tool tool_input.command and unadmitted tool names (web_fetch) in chat_history.jsonl refuse.
    let bad_use_hist = format!(
        "{{\"type\":\"assistant\",\"content\":\"\",\"model_id\":\"{SERVED}\",\"model_fingerprint\":\"fp\",\"reasoning_effort\":\"high\",\"tool_calls\":[{{\"id\":\"c1\",\"name\":\"use_tool\",\"arguments\":\"{{\\\"tool_name\\\":\\\"engine__ping\\\",\\\"tool_input\\\":{{\\\"command\\\":\\\"ls\\\"}}}}\"}}]}}\n"
    );
    let unadmitted_fetch_hist = format!(
        "{{\"type\":\"assistant\",\"content\":\"\",\"model_id\":\"{SERVED}\",\"model_fingerprint\":\"fp\",\"reasoning_effort\":\"high\",\"tool_calls\":[{{\"id\":\"c1\",\"name\":\"web_fetch\",\"arguments\":\"{{\\\"url\\\":\\\"x\\\"}}\"}}]}}\n"
    );
    for bad_hist in [&bad_use_hist, &unadmitted_fetch_hist] {
        assert!(matches!(
            session::check_history(bad_hist.as_bytes(), SERVED, &BTreeMap::new()),
            Err(session::Error::History(_))
        ));
    }
    // E3: admitted tool (write) in history with no matching stream call refuses as ToolCallMismatch.
    let unrecorded_write_hist = format!(
        "{{\"type\":\"assistant\",\"content\":\"\",\"model_id\":\"{SERVED}\",\"model_fingerprint\":\"fp\",\"reasoning_effort\":\"high\",\"tool_calls\":[{{\"id\":\"c1\",\"name\":\"write\",\"arguments\":\"{{\\\"file_path\\\":\\\"a.txt\\\",\\\"content\\\":\\\"hi\\\"}}\"}}]}}\n"
    );
    assert!(matches!(
        session::check_history(unrecorded_write_hist.as_bytes(), SERVED, &BTreeMap::new()),
        Err(session::Error::ToolCallMismatch { id, tool }) if id == "c1" && tool == "write"
    ));

    // D5: negative token counts refuse the result row.
    for key in [
        "inputTokens",
        "outputTokens",
        "cacheReadTokens",
        "cacheWriteTokens",
        "reasoningTokens",
    ] {
        let mut neg_res: Value = serde_json::from_slice(&t1_last).unwrap();
        neg_res["usage"][key] = json!(-1);
        let raw = serde_json::to_vec(&neg_res).unwrap();
        assert!(
            matches!(
                fold_lines_for(&[&t1_prefix[0], &raw], default_pin())
                    .0
                    .finish(0, b"", &[]),
                Err(fold::Error::MalformedRow { line: 2, kind, .. }) if kind == "result"
            ),
            "{key}"
        );
    }

    // D6: unrecorded thinking variant ("summary"), tool subtype ("queued"), and wrapper ("grepToolCall") fail.
    let extra_thinking = Schema::Tagged {
        tag: "subtype",
        variants: &[
            ("delta", &rows::THINKING_DELTA),
            ("completed", &rows::THINKING_COMPLETED),
            ("summary", &rows::THINKING_COMPLETED),
        ],
    };
    assert!(check_thinking_schema(&obs, extra_thinking).is_err());
    let queued_row = format!(
        r#"{{"type":"tool_call","subtype":"queued","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"startedAtMs":"1","shellToolCall":{{"args":{{"command":"ls","description":"list"}}}}}}}}"#
    );
    assert!(matches!(
        fold_lines_for(&[queued_row.as_bytes(), &t1_last], default_pin())
            .0
            .finish(0, b"", &[]),
        Err(fold::Error::MalformedRow { line: 1, kind, .. }) if kind == "tool_call"
    ));
    let unknown_wrapper = format!(
        r#"{{"type":"tool_call","subtype":"started","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"startedAtMs":"1","grepToolCall":{{"args":{{}}}}}}}}"#
    );
    assert!(matches!(
        fold_lines_for(&[unknown_wrapper.as_bytes(), &t1_last], default_pin())
            .0
            .finish(0, b"", &[]),
        Err(fold::Error::InvalidToolObject { line: 1, .. })
    ));

    // J3: adding an unrecorded key to tool_body_keys breaks the equality check.
    let shell_tool = rows::admitted_tool(gate::SHELL_TOOL).unwrap();
    let res: Vec<&Obs> = obs.shell_results.values().collect();
    let recorded_shell = with_result_variants(obs.shell["completed"].to_shape(), &res);
    assert_eq!(
        tool_body_shape(shell_tool, rows::ToolSubtype::Completed),
        recorded_shell
    );
    assert_ne!(
        tool_body_shape_for_keys(shell_tool, &["args", "result", "thought"]),
        recorded_shell
    );
}

fn assert_c1_tool_refusals(seat_lines: &[&str], seat_last: &[u8], t1_last: &[u8]) {
    let mut shell_ok: Value = serde_json::from_str(
        seat_lines
            .iter()
            .find(|l| l.contains("\"shellToolCall\"") && l.contains("\"success\""))
            .unwrap(),
    )
    .unwrap();
    shell_ok["tool_call"]["shellToolCall"]["result"]["success"] = json!({});
    assert_malformed_bytes(
        &serde_json::to_vec(&shell_ok).unwrap(),
        seat_last,
        "tool_call",
    );

    let tools_text = String::from_utf8(record("l1-tools-stream-json.ndjson")).unwrap();
    let mut sr_row: Value = serde_json::from_str(
        tools_text
            .lines()
            .find(|l| l.contains("\"search_replace\"") && l.contains("\"started\""))
            .unwrap(),
    )
    .unwrap();
    sr_row["tool_call"]["function"]["arguments"] =
        json!(r#"{"command":"ls -1","description":"list"}"#);
    assert_malformed_bytes(&serde_json::to_vec(&sr_row).unwrap(), t1_last, "tool_call");

    let mut write_ok: Value = serde_json::from_str(seat_lines[31]).unwrap();
    assert_eq!(write_ok["tool_call"]["function"]["name"], "write");
    write_ok["tool_call"]["function"]["result"]["success"] = json!({
        "type": "ListDir",
        "Content": {"content": "a", "absolute_root_path": "/"}
    });
    assert_malformed_bytes(
        &serde_json::to_vec(&write_ok).unwrap(),
        seat_last,
        "tool_call",
    );

    let mut write_arr_args: Value = serde_json::from_str(seat_lines[30]).unwrap();
    assert_eq!(write_arr_args["subtype"], "started");
    write_arr_args["tool_call"]["function"]["arguments"] = json!("[]");
    assert_malformed_bytes(
        &serde_json::to_vec(&write_arr_args).unwrap(),
        seat_last,
        "tool_call",
    );
}

#[test]
fn grok_c1_c3_c4_schema_refusals_and_unadmitted_starts() {
    let (_, seat_last) = split_record("seat-hook-gate.ndjson");
    let (t1_prefix, t1_last) = split_record("t1.ndjson");
    let seat_text = String::from_utf8(record("seat-hook-gate.ndjson")).unwrap();
    let seat_lines: Vec<&str> = seat_text.lines().collect();
    assert_c1_tool_refusals(&seat_lines, &seat_last, &t1_last);

    for bad_hist in [
        format!(
            "{{\"type\":\"assistant\",\"content\":\"\",\"model_id\":\"{SERVED}\",\"model_fingerprint\":\"fp\",\"reasoning_effort\":\"high\",\"tool_calls\":[{{\"id\":\"c1\",\"name\":\"search_tool\",\"arguments\":\"{{\\\"query\\\":\\\"ping\\\",\\\"limit\\\":5}}\"}}]}}\n"
        ),
        format!(
            "{{\"type\":\"assistant\",\"content\":\"\",\"model_id\":\"{SERVED}\",\"model_fingerprint\":\"fp\",\"reasoning_effort\":\"high\",\"tool_calls\":[{{\"id\":\"c1\",\"name\":\"search_tool\",\"arguments\":\"[]\"}}]}}\n"
        ),
        format!(
            "{{\"type\":\"assistant\",\"content\":\"\",\"model_id\":\"{SERVED}\",\"model_fingerprint\":\"fp\",\"reasoning_effort\":\"high\",\"tool_calls\":[{{\"id\":\"c1\",\"name\":\"write\",\"arguments\":\"[]\"}}]}}\n"
        ),
    ] {
        assert!(matches!(
            session::check_history(bad_hist.as_bytes(), SERVED, &BTreeMap::new()),
            Err(session::Error::History(_))
        ));
    }

    let mut thought_res: Value = serde_json::from_slice(&t1_last).unwrap();
    thought_res["thought"] = json!("x");
    let (f, _) = fold_lines_for(&[&serde_json::to_vec(&thought_res).unwrap()], default_pin());
    assert!(
        matches!(f.finish(0, b"", &[]), Err(fold::Error::MalformedRow { line: 1, kind, .. }) if kind == "result")
    );

    let mut bad_start: Value = serde_json::from_str(seat_lines[30]).unwrap();
    bad_start["tool_call"]["function"]["name"] = json!("web_search");
    bad_start["tool_call"]["function"]["result"] = json!([]);
    assert_malformed_bytes(
        &serde_json::to_vec(&bad_start).unwrap(),
        &seat_last,
        "tool_call",
    );

    let mut c4_fold = fold::Fold::new(default_pin());
    for line in &t1_prefix {
        c4_fold.read(line, &mut |_| {});
    }
    c4_fold.read(
        br#"{"type":"error","message":{},"cwd":"/tmp"}"#,
        &mut |_| {},
    );
    c4_fold.read(&t1_last, &mut |_| {});
    assert!(matches!(
        c4_fold.finish(0, b"", &[]),
        Err(fold::Error::MalformedRow { line: 4, kind, .. }) if kind == "error"
    ));

    assert_extra_decoder_error_arms(&t1_last);
}

fn assert_extra_decoder_error_arms(t1_last: &[u8]) {
    for bad in [
        format!(
            r#"{{"type":"tool_call","subtype":"started","call_id":"c1","session_id":"{ID}","timestamp_ms":1}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"started","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"startedAtMs":"1","completedAtMs":"2","shellToolCall":{{"args":{{"command":"ls","description":"list"}}}}}}}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"completed","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"startedAtMs":"1","shellToolCall":{{"args":{{"command":"ls","description":"list"}},"result":{{"spawnError":{{"command":"ls","error":"no"}}}}}}}}}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"started","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"shellToolCall":{{"args":{{"command":"ls","description":"list"}}}}}}}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"started","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"startedAtMs":123,"shellToolCall":{{"args":{{"command":"ls","description":"list"}}}}}}}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"started","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"startedAtMs":"1","function":{{"name":"write","arguments":123}}}}}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"started","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"startedAtMs":"1","shellToolCall":{{}}}}}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"started","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"startedAtMs":"1","shellToolCall":{{"args":{{"command":"ls","description":"list"}},"extra":1}}}}}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"completed","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"startedAtMs":"1","completedAtMs":"2","shellToolCall":{{"args":{{"command":"ls","description":"list"}}}}}}}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"completed","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"startedAtMs":"1","completedAtMs":999,"shellToolCall":{{"args":{{"command":"ls","description":"list"}},"result":{{"spawnError":{{"command":"ls","error":"no"}}}}}}}}}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"completed","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"startedAtMs":"1","completedAtMs":"2","function":{{"name":"web_search","arguments":"{{}}"}}}}}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"completed","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"startedAtMs":"1","completedAtMs":"2","function":{{"name":"web_search","arguments":"{{}}","result":"scalar"}}}}}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"completed","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"startedAtMs":"1","completedAtMs":"2","function":{{"name":"web_search","arguments":123,"result":{{}}}}}}}}"#
        ),
        format!(
            r#"{{"type":"thinking","subtype":"unknown","session_id":"{ID}","timestamp_ms":1}}"#
        ),
        format!(r#"{{"type":"thinking","session_id":"{ID}","timestamp_ms":1}}"#),
        format!(
            r#"{{"type":"assistant","session_id":"{ID}","message":{{"role":"assistant","content":[{{"type":"bogus"}}]}}}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"unknown","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"startedAtMs":"1"}}}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"started","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":123}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"started","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"startedAtMs":"1","shellToolCall":42}}}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"started","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"startedAtMs":"1","function":42}}}}"#
        ),
        format!(
            r#"{{"type":"tool_call","subtype":"started","call_id":"c1","session_id":"{ID}","timestamp_ms":1,"tool_call":{{"startedAtMs":"1","function":{{"name":42}}}}}}"#
        ),
        format!(
            r#"{{"type":"result","subtype":"success","session_id":"{ID}","is_error":false,"result":"ok","duration_ms":1,"duration_api_ms":1,"request_id":"r1"}}"#
        ),
        format!(
            r#"{{"type":"result","subtype":"success","session_id":"{ID}","is_error":false,"result":"ok","duration_ms":1,"duration_api_ms":1,"request_id":"r1","usage":[]}}"#
        ),
        format!(
            r#"{{"type":"result","subtype":"success","session_id":"{ID}","is_error":false,"result":"ok","duration_ms":1,"duration_api_ms":1,"request_id":"r1","usage":{{"inputTokens":1,"outputTokens":1,"cacheReadTokens":0,"cacheWriteTokens":0,"reasoningTokens":0,"extra":1}}}}"#
        ),
        format!(
            r#"{{"type":"result","subtype":"success","session_id":"{ID}","is_error":false,"result":"ok","duration_ms":1,"duration_api_ms":1,"request_id":"r1","usage":{{"inputTokens":1,"outputTokens":1,"cacheReadTokens":0,"cacheWriteTokens":0}}}}"#
        ),
    ] {
        let (f, _) = fold_lines_for(&[bad.as_bytes(), t1_last], default_pin());
        assert!(
            matches!(
                f.finish(0, b"", &[]),
                Err(fold::Error::MalformedRow { line: 1, .. })
            ),
            "{bad}"
        );
    }
    let mut non_utf8 = fold::Fold::new(default_pin());
    non_utf8.read(b"\xff", &mut |_| {});
    assert!(matches!(
        non_utf8.finish(0, b"", &[]),
        Err(fold::Error::UnreadableRow { line: 1 })
    ));
    let _ = fold_record("t1.ndjson");
}

fn gate_allows(tool: &str, input: Value) -> bool {
    let ev = json!({
        "toolName": tool,
        "toolInput": input,
        "toolInputTruncated": false,
        "permissionMode": "bypassPermissions"
    });
    let mut wire = Vec::new();
    gate::write_decision(&["ls".into()], format!("{ev}\n").as_bytes(), &mut wire).unwrap();
    let reply: Value = serde_json::from_slice(&wire).unwrap();
    reply["hookSpecificOutput"]["permissionDecision"] == "allow"
}

fn decoder_accepts_args(tool: &rows::AdmittedTool, input: Value) -> bool {
    let body = match tool.wire {
        rows::WireForm::Dedicated(key) => json!({ "startedAtMs": "1", key: { "args": input } }),
        rows::WireForm::Function => json!({
            "startedAtMs": "1",
            "function": { "name": tool.name, "arguments": input.to_string() }
        }),
    };
    let row = json!({
        "type": "tool_call",
        "subtype": "started",
        "call_id": "probe-args",
        "session_id": ID,
        "timestamp_ms": 1,
        "tool_call": body
    });
    let raw = serde_json::to_vec(&row).unwrap();
    let mut f = fold::Fold::new(default_pin());
    matches!(f.read(&raw, &mut |_| {}), Line::Read)
}

#[test]
fn grok_f1_argv_equality_and_seat_admitted_tools() {
    // F1: matches_seat_argv enforces argv equality, rejecting t1 and l1-read-outside-default,
    // and ADMITTED_TOOLS equals the four seat tools and the two decision 0172 ruling 9 adds.
    let dir = evidence_dir();
    let spec = seat_argv_spec();
    for name in ["t1", "l1-read-outside-default"] {
        let cmd = fs::read_to_string(dir.join(format!("{name}.cmd"))).unwrap();
        let err = matches_seat_argv(&parse_cmd_argv(&cmd), &spec).unwrap_err();
        assert!(err.contains("--always-approve"), "{name}: {err}");
    }
    // Changing --reasoning-effort or -m away from the seat builder's values is rejected.
    let seat_argv = parse_cmd_argv(&fs::read_to_string(dir.join("seat-read-edit.cmd")).unwrap());
    matches_seat_argv(&seat_argv, &spec).unwrap();
    for (flag, other) in [("--reasoning-effort", "low"), ("-m", "grok-4.6")] {
        let mut mutated = seat_argv.clone();
        let idx = mutated.iter().position(|a| a == flag).unwrap();
        mutated[idx + 1] = other.into();
        let err = matches_seat_argv(&mutated, &spec).unwrap_err();
        assert!(err.contains(flag), "{flag}={other}: {err}");
    }
    let admitted_names: BTreeSet<&str> = rows::ADMITTED_TOOLS.iter().map(|t| t.name).collect();
    assert_eq!(
        admitted_names,
        BTreeSet::from([
            gate::SHELL_TOOL,
            "write",
            gate::READ_TOOL,
            "search_replace",
            "grep",
            "list_dir",
            "todo_write",
        ])
    );
    assert!(rows::admitted_tool("exit_plan_mode").is_none());
    assert!(!gate_allows("exit_plan_mode", json!({"path": "."})));
}

#[test]
fn grok_f2_two_column_hook_and_stream_args() {
    // F2: each admitted tool's gate hook_args and decoder stream_args match their seat recordings.
    let hook_samples: BTreeMap<&str, Value> = BTreeMap::from([
        (
            gate::SHELL_TOOL,
            json!({"command": "ls -1", "description": "list"}),
        ),
        (gate::READ_TOOL, json!({"target_file": "seed.txt"})),
        ("write", json!({"file_path": "a.txt", "content": "hi"})),
        (
            "search_replace",
            json!({"file_path": "a.txt", "old_string": "a", "new_string": "b"}),
        ),
        ("grep", json!({"pattern": "a"})),
        ("list_dir", json!({"target_directory": "."})),
        ("todo_write", json!({"todos": [{"id": "1"}]})),
    ]);
    let mut stream_samples = hook_samples.clone();
    stream_samples.insert(gate::READ_TOOL, json!({"path": "seed.txt"}));
    let unrecorded_extras = [
        ("replace_all", json!(false)),
        ("limit", json!(5)),
        ("offset", json!(1)),
        ("pages", json!("1-2")),
        ("format", json!("text")),
        ("block_until_ms", json!(1000)),
        ("extra", json!(1)),
    ];
    assert!(gate_allows(
        gate::READ_TOOL,
        json!({"target_file": "seed.txt"})
    ));
    assert!(!gate_allows(gate::READ_TOOL, json!({"path": "seed.txt"})));
    assert!(decoder_accepts_args(
        rows::admitted_tool(gate::READ_TOOL).unwrap(),
        json!({"path": "seed.txt"})
    ));
    assert!(!decoder_accepts_args(
        rows::admitted_tool(gate::READ_TOOL).unwrap(),
        json!({"target_file": "seed.txt"})
    ));
    for tool in rows::ADMITTED_TOOLS {
        let hook_base = &hook_samples[tool.name];
        let stream_base = &stream_samples[tool.name];
        assert!(
            gate_allows(tool.name, hook_base.clone()),
            "gate {}",
            tool.name
        );
        assert!(
            decoder_accepts_args(tool, stream_base.clone()),
            "dec {}",
            tool.name
        );
        for key in hook_base.as_object().unwrap().keys() {
            let mut missing = hook_base.clone();
            missing.as_object_mut().unwrap().remove(key);
            assert!(
                !gate_allows(tool.name, missing),
                "gate -{key} {}",
                tool.name
            );
        }
        for key in stream_base.as_object().unwrap().keys() {
            let mut missing = stream_base.clone();
            missing.as_object_mut().unwrap().remove(key);
            assert!(
                !decoder_accepts_args(tool, missing),
                "dec -{key} {}",
                tool.name
            );
        }
        // A read is paged by `offset` and `limit`; for every other tool they are unrecorded.
        let pages = |key: &str| tool.name == gate::READ_TOOL && matches!(key, "offset" | "limit");
        for (extra_key, extra_val) in unrecorded_extras.iter().filter(|(key, _)| !pages(key)) {
            let mut with_extra = hook_base.clone();
            with_extra
                .as_object_mut()
                .unwrap()
                .insert((*extra_key).to_owned(), extra_val.clone());
            assert!(
                !gate_allows(tool.name, with_extra),
                "gate +{extra_key} {}",
                tool.name
            );
            let mut with_extra = stream_base.clone();
            with_extra
                .as_object_mut()
                .unwrap()
                .insert((*extra_key).to_owned(), extra_val.clone());
            assert!(
                !decoder_accepts_args(tool, with_extra),
                "dec +{extra_key} {}",
                tool.name
            );
        }
    }
}

fn history_call_row(call_id: &str, tool_name: &str, args_json: &str) -> String {
    format!(
        "{}\n",
        json!({
            "type": "assistant",
            "content": "ok",
            "model_id": SERVED,
            "model_fingerprint": "fp",
            "reasoning_effort": "high",
            "tool_calls": [{ "id": call_id, "name": tool_name, "arguments": args_json }]
        })
    )
}

#[test]
fn grok_e3_history_admitted_tool_calls_must_match_stream() {
    // All four admitted tools answer when model-raw history args match the stream and refuse
    // when any argument differs (binding every ToolArgs variant, including read_file's target_file).
    for (rec, call_id, tool_name, good_args, bad_args) in [
        (
            "seat-hook-gate.ndjson",
            "call-155998a1-519a-45d7-b0b7-db16fe87ec99-0",
            gate::SHELL_TOOL,
            r#"{"command":"ls -1","description":"List files in the workspace"}"#,
            r#"{"command":"date","description":"List files in the workspace"}"#,
        ),
        (
            "seat-hook-gate.ndjson",
            "call-4af450d2-fea6-43b2-b8f9-d74fca966f33-4",
            "write",
            r#"{"file_path":"/var/tmp/probe-grok/work/seat---always-approve/note.txt","content":"hi"}"#,
            r#"{"file_path":"/var/tmp/probe-grok/work/seat---always-approve/note.txt","content":"tampered"}"#,
        ),
        (
            "seat-read-edit.ndjson",
            "call-2f37e76f-1aa4-4713-9cf0-18257f0ae11f-1",
            "search_replace",
            r#"{"file_path":"/var/tmp/probe-grok/work/seat-read-edit/seed.txt","old_string":"seed","new_string":"sprout"}"#,
            r#"{"file_path":"/var/tmp/probe-grok/work/seat-read-edit/seed.txt","old_string":"seed","new_string":"tampered"}"#,
        ),
        (
            "seat-read-edit.ndjson",
            "call-0c4ccfae-ba96-41d8-9261-305fbf16a00f-0",
            gate::READ_TOOL,
            r#"{"target_file":"/var/tmp/probe-grok/work/seat-read-edit/seed.txt"}"#,
            r#"{"target_file":"/var/tmp/probe-grok/work/seat-read-edit/other.txt"}"#,
        ),
    ] {
        let mut finished = fold_record(rec).finish(0, b"", &[]).unwrap();
        let single_call =
            BTreeMap::from([(call_id.to_owned(), finished.calls.remove(call_id).unwrap())]);
        let good = history_call_row(call_id, tool_name, good_args);
        session::check_history(good.as_bytes(), SERVED, &single_call)
            .unwrap_or_else(|e| panic!("{rec} ({tool_name}): {e}"));
        let bad = history_call_row(call_id, tool_name, bad_args);
        assert!(
            matches!(
                session::check_history(bad.as_bytes(), SERVED, &single_call),
                Err(session::Error::ToolCallMismatch { id, tool })
                    if id == call_id && tool == tool_name
            ),
            "{rec} ({tool_name}) bad args must refuse"
        );
    }

    // Stream-translated {path} key is refused in history (history uses model-raw target_file).
    let read_done = fold_record("seat-read-edit.ndjson")
        .finish(0, b"", &[])
        .unwrap();
    let stream_key_hist = history_call_row(
        "call-0c4ccfae-ba96-41d8-9261-305fbf16a00f-0",
        gate::READ_TOOL,
        r#"{"path":"/var/tmp/probe-grok/work/seat-read-edit/seed.txt"}"#,
    );
    assert!(matches!(
        session::check_history(stream_key_hist.as_bytes(), SERVED, &read_done.calls),
        Err(session::Error::History(_))
    ));

    let seat_done = fold_record("seat-hook-gate.ndjson")
        .finish(0, b"", &[])
        .unwrap();

    // F5: a history use_tool call with no stream call refuses (no search_tool/use_tool exception).
    let use_tool_hist = format!(
        "{}\n",
        json!({
            "type": "assistant",
            "content": "",
            "model_id": SERVED,
            "model_fingerprint": "fp",
            "reasoning_effort": "high",
            "tool_calls": [{
                "id": "call-a8686d6a-0daa-4803-9d9a-654fe9c0f20a-1",
                "name": "use_tool",
                "arguments": r#"{"tool_name":"engine_sentinel__sentinel_ping","tool_input":{}}"#
            }]
        })
    );
    assert!(matches!(
        session::check_history(use_tool_hist.as_bytes(), SERVED, &seat_done.calls),
        Err(session::Error::History(_))
    ));

    assert_e3_history_mismatches_and_stream_mutation(&seat_done);
}

fn assert_e3_history_mismatches_and_stream_mutation(seat_done: &fold::Finished) {
    // Differing tool name for a stream call id refuses.
    let diff_tool = format!(
        "{}\n",
        json!({
            "type": "assistant",
            "content": "ok",
            "model_id": SERVED,
            "model_fingerprint": "fp",
            "reasoning_effort": "high",
            "tool_calls": [{
                "id": "call-155998a1-519a-45d7-b0b7-db16fe87ec99-0",
                "name": "write",
                "arguments": r#"{"file_path":"a.txt","content":"hi"}"#
            }]
        })
    );
    assert!(matches!(
        session::check_history(diff_tool.as_bytes(), SERVED, &seat_done.calls),
        Err(session::Error::ToolCallMismatch { id, tool })
            if id == "call-155998a1-519a-45d7-b0b7-db16fe87ec99-0" && tool == "write"
    ));

    // History call with no matching stream call id refuses.
    let missing_call = format!(
        "{}\n",
        json!({
            "type": "assistant",
            "content": "ok",
            "model_id": SERVED,
            "model_fingerprint": "fp",
            "reasoning_effort": "high",
            "tool_calls": [{
                "id": "call-never-in-stream",
                "name": "write",
                "arguments": r#"{"file_path":"a.txt","content":"hi"}"#
            }]
        })
    );
    assert!(matches!(
        session::check_history(missing_call.as_bytes(), SERVED, &seat_done.calls),
        Err(session::Error::ToolCallMismatch { id, tool })
            if id == "call-never-in-stream" && tool == "write"
    ));

    // Invalid non-assistant history item refuses as History.
    assert!(matches!(
        session::check_history(
            b"{\"type\":\"user\",\"unexpected\":1}\n".as_slice(),
            SERVED,
            &seat_done.calls
        ),
        Err(session::Error::History(_))
    ));

    // Malformed tool_calls envelope / arguments in history refuse as History.
    for bad_calls in [
        json!("not-an-array"),
        json!(["not-an-object"]),
        json!([{"id": "c1", "name": "write"}]),
        json!([{"id": "c1", "name": "write", "arguments": "{}"}]),
    ] {
        let row = format!(
            "{}\n",
            json!({
                "type": "assistant",
                "content": "ok",
                "model_id": SERVED,
                "model_fingerprint": "fp",
                "reasoning_effort": "high",
                "tool_calls": bad_calls
            })
        );
        assert!(matches!(
            session::check_history(row.as_bytes(), SERVED, &seat_done.calls),
            Err(session::Error::History(_))
        ));
    }

    // Stream whose completed row mutates arguments for the same call_id refuses.
    let seat_text = String::from_utf8(record("seat-hook-gate.ndjson")).unwrap();
    let mut seat_lines: Vec<String> = seat_text.lines().map(str::to_owned).collect();
    let mut write_done: Value = serde_json::from_str(&seat_lines[31]).unwrap();
    write_done["tool_call"]["function"]["arguments"] = json!(
        r#"{"file_path":"/var/tmp/probe-grok/work/seat---always-approve/note.txt","content":"mutated"}"#
    );
    seat_lines[31] = write_done.to_string();
    let mut f = fold::Fold::new(default_pin());
    for line in &seat_lines {
        f.read(line.as_bytes(), &mut |_| {});
    }
    assert!(matches!(
        f.finish(0, b"", &[]),
        Err(fold::Error::MalformedRow { line: 32, kind, .. }) if kind == "tool_call"
    ));
}
