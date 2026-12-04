//! Decision 0037's standing check: a diagram on a living surface is
//! mermaid text beside its prose, and a diagram of a structure the
//! machine owns says exactly what the data says.
//!
//! Five diagrams in `ARCHITECTURE.md` depict machine-owned structures
//! today, and each is parsed here and held against its data: the crate
//! graph against the workspace manifests, the `fast` recipe's phase
//! graph against `recipes/fast/policy.json`, the effect lifecycle
//! against core's `EventType` and the envelope contracts, the driver
//! sequence against the `forge-driver` contracts, and the policy inputs
//! against core's engine-owned inputs. A diagram of a structure that
//! gains a check later is added to this file.
//!
//! Decision 0134 admits one picture that is not mermaid: the front page's
//! drawing, `brokkr stats graph`'s print rendered on a character grid. It
//! is rendered here from the print kept beside it and held to it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use brokkr_core::policy::{ENGINE_OWNED_INPUTS, VISIT_PREFIX};
use brokkr_core::EventType;
use serde::de::value::StrDeserializer;
use serde::de::{DeserializeOwned, IntoDeserializer};
use serde::Deserialize;
use serde_json::Value;

use crate::layering::shipped_workspace_edges;
use crate::workspace_root::{read, workspace};

/// The mermaid blocks of a Markdown page, in order, fence lines removed.
fn mermaid_blocks(markdown: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current: Option<String> = None;
    for line in markdown.lines() {
        match (&mut current, line.trim_end()) {
            (None, "```mermaid") => current = Some(String::new()),
            (Some(block), "```") => blocks.push(std::mem::take(block)),
            (Some(block), text) => {
                block.push_str(text);
                block.push('\n');
            }
            (None, _) => {}
        }
        if line.trim_end() == "```" {
            current = None;
        }
    }
    blocks
}

/// The identifier a mermaid node reference starts with: `cli["…"]`,
/// `store[("…")]`, `operator([…])` and bare `core` all name their id
/// before the first shape character.
fn node_id(reference: &str) -> String {
    reference
        .trim()
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect()
}

/// The `(from, to)` pairs a flowchart draws. Labelled forms
/// (`-- "x" -->`, `-. "x" .->`) and fan-outs (`a --> b & c`) are read;
/// everything without an arrow is a node definition or scaffolding.
fn flowchart_edges(block: &str) -> Vec<(String, String)> {
    let mut edges = Vec::new();
    for line in block.lines() {
        let line = line.trim();
        let Some((arrow_at, arrow)) = ["-->", ".->", "==>"]
            .iter()
            .filter_map(|arrow| line.rfind(arrow).map(|at| (at, *arrow)))
            .max_by_key(|(at, _)| *at)
        else {
            continue;
        };
        let right = &line[arrow_at + arrow.len()..];
        let left_end = [" --", " -.", " =="]
            .iter()
            .filter_map(|opener| line.find(opener))
            .min()
            .expect("an arrow line has an opener");
        let left = &line[..left_end];
        for from in left.split('&') {
            for to in right.split('&') {
                edges.push((node_id(from), node_id(to)));
            }
        }
    }
    edges
}

/// The `(from, to)` pairs a state diagram draws, the pseudo-state
/// `[*]` left out, transition labels ignored.
fn state_edges(block: &str) -> BTreeSet<(String, String)> {
    block
        .lines()
        .filter_map(|line| line.trim().split_once(" --> "))
        .map(|(from, to)| {
            let to = to.split(':').next().unwrap_or(to).trim();
            (from.trim().to_string(), to.to_string())
        })
        .filter(|(from, to)| from != "[*]" && to != "[*]")
        .collect()
}

fn workspace_crates() -> BTreeSet<String> {
    std::fs::read_dir(workspace().join("crates"))
        .expect("crates/")
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().join("Cargo.toml").is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

/// Ruling 3, the crate graph: every drawn edge between two crates is
/// a declared dependency, every declared dependency between two
/// workspace crates is drawn (#364), and every workspace crate is drawn.
/// The declared edges are Cargo's own reading of every manifest table,
/// dev edges aside, which a diagram of the shipped binary does not draw.
#[test]
fn the_crate_diagram_draws_real_dependencies_and_every_crate() {
    let architecture = read("ARCHITECTURE.md");
    let blocks = mermaid_blocks(&architecture);
    let shape = blocks
        .iter()
        .find(|block| block.contains("brokkr-cli"))
        .expect("ARCHITECTURE.md draws the crate graph");

    let crates = workspace_crates();
    let crate_of = |id: &str| {
        let name = format!("brokkr-{id}");
        crates.contains(&name).then_some(name)
    };

    let drawn: BTreeSet<String> = shape
        .lines()
        .map(|line| node_id(line.trim()))
        .chain(
            flowchart_edges(shape)
                .into_iter()
                .flat_map(|(from, to)| [from, to]),
        )
        .filter_map(|id| crate_of(&id))
        .collect();
    assert_eq!(drawn, crates, "the crate diagram must draw every crate");

    let declared = shipped_workspace_edges();
    let edges: BTreeSet<(String, String)> = flowchart_edges(shape)
        .into_iter()
        .filter_map(|(from, to)| Some((crate_of(&from)?, crate_of(&to)?)))
        .collect();
    for (from, to) in &edges {
        assert!(
            declared.contains(&(from.clone(), to.clone())),
            "the crate diagram draws {from} → {to}, which Cargo.toml does not declare"
        );
    }
    assert!(
        edges.len() >= 6,
        "the crate diagram draws too few edges to be a graph: {}",
        edges.len()
    );
    for (from, to) in &declared {
        assert!(
            edges.contains(&(from.clone(), to.clone())),
            "Cargo.toml declares {from} → {to}, which the crate diagram does not draw"
        );
    }
}

/// The first mermaid block of `ARCHITECTURE.md` that `is_it` picks out.
fn architecture_block(what: &str, is_it: impl Fn(&str) -> bool) -> String {
    mermaid_blocks(&read("ARCHITECTURE.md"))
        .into_iter()
        .find(|block| is_it(block))
        .unwrap_or_else(|| panic!("ARCHITECTURE.md draws {what}"))
}

/// The lines of a mermaid block that draw something: Mermaid renders no
/// `%%` comment, so a transition or message commented out is undrawn.
fn drawn_lines(block: &str) -> impl Iterator<Item = &str> {
    block
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("%%"))
}

/// Whether `text` is one mermaid participant or state identifier.
fn is_identifier(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The contract files of one family, every version, each read into the
/// projection `T` its check needs: `contracts/<stem>.v<n>.schema.json`.
fn contract_versions<T: DeserializeOwned>(stem: &str) -> Vec<T> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(workspace().join("contracts"))
        .expect("contracts/")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix(stem))
                .and_then(|rest| rest.strip_prefix(".v"))
                .and_then(|rest| rest.strip_suffix(".schema.json"))
                .is_some_and(|version| version.parse::<u32>().is_ok())
        })
        .collect();
    found.sort();
    assert!(!found.is_empty(), "contracts/ holds no {stem} version");
    found
        .iter()
        .map(|path| {
            serde_json::from_str(&std::fs::read_to_string(path).unwrap())
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        })
        .collect()
}

/// The envelope contract's `properties.type.enum`, the wire names of its
/// event types.
#[derive(Deserialize)]
struct EnvelopeContract {
    properties: EnvelopeProperties,
}

#[derive(Deserialize)]
struct EnvelopeProperties {
    #[serde(rename = "type")]
    event_type: EventTypeNames,
}

#[derive(Deserialize)]
struct EventTypeNames {
    #[serde(rename = "enum")]
    wire: Vec<String>,
}

/// One effect-lifecycle line: a transition `from --> to` with an optional
/// `: label`, or the diagram's own scaffolding. Anything else is a line
/// this check cannot read, and it is refused rather than skipped.
fn lifecycle_label(line: &str) -> Option<&str> {
    if line == "stateDiagram-v2" || line.starts_with("direction ") {
        return None;
    }
    let (from, rest) = line.split_once(" --> ").unwrap_or_else(|| {
        panic!("the effect lifecycle has a line this check cannot read: {line}")
    });
    let (to, label) = rest.split_once(':').unwrap_or((rest, ""));
    let is_state = |state: &str| state == "[*]" || is_identifier(state);
    assert!(
        is_state(from.trim()) && is_state(to.trim()),
        "the effect lifecycle has a transition this check cannot read: {line}"
    );
    Some(label)
}

/// Whether the effect lifecycle draws an event, by its wire name, on a
/// transition. No wildcard arm: a new `EventType` fails to compile here
/// until it is placed, and an `effect/` event placed off the drawing
/// fails the test below.
fn drawn_on_the_effect_lifecycle(event: EventType) -> bool {
    match event {
        EventType::EffectRequested
        | EventType::EffectStarted
        | EventType::EffectCheckpointed
        | EventType::EffectSucceeded
        | EventType::EffectFailed
        | EventType::EffectIndeterminate
        | EventType::RunParked => true,
        // The run's own facts: its start, phases, rulings, the operator's
        // commands and its endings other than a park.
        EventType::RunStarted
        | EventType::PhaseEntered
        | EventType::TransitionDecided
        | EventType::OperatorCommanded
        | EventType::OperatorAccepted
        | EventType::OperatorRejected
        | EventType::RunCompleted
        | EventType::RunStopped => false,
    }
}

/// Ruling 3, the effect lifecycle (#364): the event names its transitions
/// carry are exactly the event types the lifecycle draws, read from every
/// envelope contract version and parsed into core's `EventType`, and every
/// `effect/` event is among them.
#[test]
fn the_effect_lifecycle_draws_every_effect_event() {
    let lifecycle = architecture_block("the effect lifecycle", |block| {
        block.starts_with("stateDiagram") && block.contains("effect/requested")
    });
    let drawn: BTreeSet<String> = drawn_lines(&lifecycle)
        .filter_map(lifecycle_label)
        .flat_map(str::split_whitespace)
        .filter(|word| word.contains('/'))
        .map(str::to_string)
        .collect();

    let mut expected = BTreeSet::new();
    for contract in contract_versions::<EnvelopeContract>("event-envelope") {
        for wire in &contract.properties.event_type.wire {
            let name: StrDeserializer<'_, serde::de::value::Error> =
                wire.as_str().into_deserializer();
            let event = EventType::deserialize(name)
                .unwrap_or_else(|error| panic!("core does not know {wire}: {error}"));
            let on_it = drawn_on_the_effect_lifecycle(event);
            assert!(
                on_it || !wire.starts_with("effect/"),
                "{wire} is an effect event, and the effect lifecycle must draw it"
            );
            if on_it {
                expected.insert(wire.clone());
            }
        }
    }
    assert_eq!(
        drawn, expected,
        "the effect lifecycle in ARCHITECTURE.md drifted from EventType"
    );
}

/// The driver contract's message family (`oneOf`) and the definitions
/// its members point at; a shared definition such as `base` names no type.
#[derive(Deserialize)]
struct DriverContract {
    #[serde(rename = "oneOf")]
    family: Vec<FamilyMember>,
    definitions: BTreeMap<String, Definition>,
}

#[derive(Deserialize)]
struct FamilyMember {
    #[serde(rename = "$ref")]
    reference: String,
}

#[derive(Deserialize)]
struct Definition {
    #[serde(default)]
    properties: DefinitionProperties,
}

#[derive(Deserialize, Default)]
struct DefinitionProperties {
    #[serde(rename = "type")]
    message_type: Option<MessageType>,
}

#[derive(Deserialize)]
struct MessageType {
    #[serde(rename = "const")]
    name: String,
}

/// The message types every `forge-driver` contract version defines.
fn protocol_messages() -> BTreeSet<String> {
    let mut messages = BTreeSet::new();
    for contract in contract_versions::<DriverContract>("driver-protocol") {
        for member in &contract.family {
            let reference = &member.reference;
            let message = reference
                .strip_prefix("#/definitions/")
                .and_then(|name| contract.definitions.get(name))
                .and_then(|definition| definition.properties.message_type.as_ref())
                .unwrap_or_else(|| panic!("{reference} names no message type"));
            messages.insert(message.name.clone());
        }
    }
    messages
}

/// The first word of a message the driver sequence draws between the
/// engine and the driver, `None` for any other recognised line. A message
/// line is `from ->> to: text` or `from -->> to: text`; scaffolding is
/// `sequenceDiagram`, `participant`, `opt`, `loop`, `end` or `Note over`.
/// Anything else, another arrow form included, is refused rather than
/// skipped.
fn driver_message(line: &str) -> Option<String> {
    let scaffolding = ["participant ", "opt ", "loop ", "Note over "];
    if line == "sequenceDiagram"
        || line == "end"
        || scaffolding.iter().any(|keyword| line.starts_with(keyword))
    {
        return None;
    }
    let unreadable = || panic!("the driver sequence has a line this check cannot read: {line}");
    let (arrow, text) = line.split_once(':').unwrap_or_else(unreadable);
    let (from, to) = arrow
        .split_once("-->>")
        .or_else(|| arrow.split_once("->>"))
        .unwrap_or_else(unreadable);
    let ends = [from.trim(), to.trim()];
    assert!(
        ends.iter().all(|end| is_identifier(end)),
        "the driver sequence has a line this check cannot read: {line}"
    );
    let first = text.split_whitespace().next().unwrap_or_default();
    (ends == ["E", "D"] || ends == ["D", "E"]).then(|| first.to_string())
}

/// Ruling 3, the driver sequence (#364): the messages drawn between the
/// engine and the driver are exactly the protocol's message family.
#[test]
fn the_driver_sequence_draws_every_protocol_message() {
    let sequence = architecture_block("the driver sequence", |block| {
        block.starts_with("sequenceDiagram")
    });
    let drawn: BTreeSet<String> = drawn_lines(&sequence).filter_map(driver_message).collect();
    assert_eq!(
        drawn,
        protocol_messages(),
        "the driver sequence in ARCHITECTURE.md drifted from driver-protocol"
    );
}

/// Ruling 3, the policy inputs (#364): the inputs the diagram says the
/// engine owns are exactly core's engine-owned inputs and the visit family.
#[test]
fn the_policy_diagram_names_every_engine_owned_input() {
    let policy = architecture_block("the policy inputs", |block| {
        block.contains("engine-owned inputs")
    });
    let label = policy
        .lines()
        .find_map(|line| line.trim().strip_prefix("engine[\"")?.split_once("\"]"))
        .map(|(label, _)| label)
        .expect("the policy diagram draws the engine's inputs");
    let drawn: BTreeSet<String> = label
        .split("<br/>")
        .skip(1)
        .flat_map(|row| row.split(" · "))
        .map(|input| input.trim().to_string())
        .collect();
    let expected: BTreeSet<String> = ENGINE_OWNED_INPUTS
        .iter()
        .map(|input| input.to_string())
        .chain(std::iter::once(format!("{VISIT_PREFIX}‹phase›")))
        .collect();
    assert_eq!(
        drawn, expected,
        "the policy diagram in ARCHITECTURE.md drifted from ENGINE_OWNED_INPUTS"
    );
}

/// Ruling 3, the phase graph: the state diagram's edges are exactly the
/// `(from → next | park)` pairs of the `fast` recipe's table, and its
/// states are exactly the table's phases plus the park.
#[test]
fn the_phase_diagram_is_the_fast_table() {
    let architecture = read("ARCHITECTURE.md");
    let blocks = mermaid_blocks(&architecture);
    let graph = blocks
        .iter()
        .find(|block| block.starts_with("stateDiagram") && block.contains("[*] --> implement"))
        .expect("ARCHITECTURE.md draws the fast table");
    let drawn = state_edges(graph);

    let policy: Value = serde_json::from_str(&read("recipes/fast/policy.json")).unwrap();
    let expected: BTreeSet<(String, String)> = policy["rules"]
        .as_array()
        .expect("rules")
        .iter()
        .map(|rule| {
            let from = rule["from"].as_str().expect("from").to_string();
            let to = match (rule.get("next"), rule.get("park")) {
                (Some(next), _) => next.as_str().expect("next").to_string(),
                (None, Some(Value::Bool(true))) => "parked".to_string(),
                _ => panic!("rule {} neither advances nor parks", rule["id"]),
            };
            (from, to)
        })
        .collect();
    assert_eq!(
        drawn, expected,
        "the phase diagram in ARCHITECTURE.md drifted from recipes/fast/policy.json"
    );

    let phases: BTreeSet<String> = policy["phases"]
        .as_array()
        .expect("phases")
        .iter()
        .map(|phase| phase.as_str().expect("phase").to_string())
        .chain(std::iter::once("parked".to_string()))
        .collect();
    let states: BTreeSet<String> = drawn
        .iter()
        .flat_map(|(from, to)| [from.clone(), to.clone()])
        .collect();
    assert_eq!(
        states, phases,
        "the phase diagram's states are the table's phases"
    );
}

/// Ruling 2's determinable edge: the architecture page stays a page of
/// pictures with prose around them, and the front page carries one: a
/// mermaid block, or the drawing decision 0134 ruling 1 admits. Its
/// word cap went with its verb list (#364): the verbs live in the
/// generated CLI reference, and the page is the as-built map.
#[test]
fn the_architecture_page_is_pictures_first() {
    let architecture = read("ARCHITECTURE.md");
    assert!(
        mermaid_blocks(&architecture).len() >= 6,
        "ARCHITECTURE.md lost its diagrams"
    );
    let front = read("README.md");
    assert!(
        !mermaid_blocks(&front).is_empty() || front.contains(&format!("<img src=\"{DRAWING}\"")),
        "the front page lost its picture"
    );
}

/// The front page's drawing and the print it is rendered from (decision
/// 0134 ruling 1).
const DRAWING: &str = "assets/delivery-graph.svg";
const PRINT: &str = "assets/delivery-graph.txt";

/// The rendering's measures in tenths of a pixel, so it is whole-number
/// arithmetic and one byte sequence on every host: a cell's width, a
/// row's height, the baseline's drop within a row, and the window's side,
/// top and bottom padding and title bar.
const CELL: usize = 90;
const ROW: usize = 190;
const BASELINE: usize = 123;
const SIDE: usize = 260;
const TOP: usize = 220;
const BOTTOM: usize = 200;
const BAR: usize = 380;

/// The window's inks: the print, the legend under it, and the prompt.
const INK: &str = "#e9e7f5";
const DIM: &str = "#8f8ca8";
const PROMPT: &str = "#45e08c";

/// `tenths` of a pixel as an SVG length.
fn px(tenths: usize) -> String {
    format!("{}.{}", tenths / 10, tenths % 10)
}

/// Whether a terminal draws `c` in one cell, which is the only width
/// this renderer places: a combining mark, a wide character or an emoji
/// in the print is refused, never drawn out of line.
fn one_cell(c: char) -> bool {
    !matches!(
        u32::from(c),
        0x0300..=0x036F
            | 0x1100..=0x115F
            | 0x200B..=0x200F
            | 0x2E80..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE00..=0xFE6F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x1F000..=0x3FFFF
    )
}

/// One row of the print as SVG text: every character that is not a space
/// at the centre of its own cell, so no font's advance moves the next.
fn row_svg(line: &str, row: usize, fill: &str) -> String {
    let placed: Vec<(usize, char)> = line
        .chars()
        .enumerate()
        .filter(|(_, c)| *c != ' ')
        .collect();
    let xs: Vec<String> = placed
        .iter()
        .map(|(column, _)| px(SIDE + (2 * column + 1) * CELL / 2))
        .collect();
    let text: String = placed
        .iter()
        .map(|(_, c)| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            c => c.to_string(),
        })
        .collect();
    let y = px(BAR + TOP + row * ROW + BASELINE);
    format!(
        "<text x=\"{}\" y=\"{y}\" fill=\"{fill}\">{text}</text>\n",
        xs.join(" ")
    )
}

/// `print` as a terminal window in SVG. The print is three blocks with a
/// blank line between them: the command, the drawing and its legend.
fn terminal_svg(print: &str) -> String {
    let lines: Vec<&str> = print.lines().collect();
    assert!(
        lines.iter().flat_map(|line| line.chars()).all(one_cell),
        "{PRINT} holds a character this renderer cannot place in one cell"
    );
    assert!(
        lines[0].starts_with("$ ") && lines.iter().filter(|line| line.is_empty()).count() == 2,
        "{PRINT} is a command, a drawing and a legend, a blank line between them"
    );
    let columns = lines.iter().map(|line| line.chars().count()).max();
    let width = (columns.unwrap_or(0) * CELL + 2 * SIDE) / 10;
    let height = (BAR + TOP + lines.len() * ROW + BOTTOM) / 10;
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" role="img" aria-labelledby="t">
<title id="t">brokkr stats graph: the delivery graph of the workflow that ships Brokkr, with 30 days of real traffic</title>
<rect x="0.5" y="0.5" width="{}" height="{}" rx="12" fill="#13121c" stroke="#34324a"/>
<path d="M0.5 {bar}H{}.5" stroke="#2a2840"/>
<circle cx="22" cy="19" r="6" fill="#ff5f57"/><circle cx="42" cy="19" r="6" fill="#febc2e"/><circle cx="62" cy="19" r="6" fill="#28c840"/>
<text x="{}" y="24" text-anchor="middle" font-family="-apple-system, BlinkMacSystemFont, 'Segoe UI', Helvetica, Arial, sans-serif" font-size="13" fill="{DIM}">brokkr stats graph</text>
<g font-family="ui-monospace, SFMono-Regular, 'SF Mono', Menlo, Consolas, 'DejaVu Sans Mono', 'Liberation Mono', monospace" font-size="15" text-anchor="middle">
"##,
        width - 1,
        height - 1,
        width - 1,
        px(width * 5),
        bar = BAR / 10,
    );
    let mut block = 0;
    for (row, line) in lines.iter().enumerate() {
        match (line.is_empty(), block) {
            (true, _) => block += 1,
            (false, 0) => {
                svg.push_str(&row_svg("$", row, PROMPT));
                svg.push_str(&row_svg(&line.replacen('$', " ", 1), row, INK));
            }
            (false, 1) => svg.push_str(&row_svg(line, row, INK)),
            (false, _) => svg.push_str(&row_svg(line, row, DIM)),
        }
    }
    svg.push_str("</g>\n</svg>\n");
    svg
}

type EdgeKey = (String, String, String);

struct RailState {
    name: String,
    center: usize,
    terminal: bool,
}

struct DrawnGraph {
    range_days: u64,
    nodes: BTreeMap<String, (u64, String)>,
    edges: BTreeMap<EdgeKey, u64>,
    park_rules: BTreeMap<String, u64>,
}

struct FrontTables {
    nodes: BTreeMap<String, (u64, String)>,
    edges: BTreeMap<EdgeKey, u64>,
    rules: BTreeMap<String, u64>,
    total_tokens_hundredths_m: u64,
    ends: String,
    ledger: String,
    mismatches: Vec<String>,
}

fn edge_key(from: &str, to: &str, kind: &str) -> EdgeKey {
    (from.to_string(), to.to_string(), kind.to_string())
}

fn parse_node_badge(segment: &str) -> (u64, String) {
    let body = segment.trim().trim_start_matches(['∙', '⏺', '·']).trim();
    let (entered, median) = body
        .split_once(" · ")
        .unwrap_or_else(|| panic!("malformed node badge: {segment}"));
    (
        entered.trim().parse().expect("node entered count"),
        median.trim().to_string(),
    )
}

fn parse_rail_names(line: &str) -> Vec<RailState> {
    let chars: Vec<char> = line.chars().collect();
    let mut rail = Vec::new();
    let mut i = 0;
    let mut saw_terminal = false;
    while i < chars.len() {
        if chars[i] == '⊗' {
            saw_terminal = true;
            i += 1;
        } else if chars[i].is_ascii_alphabetic() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '-') {
                i += 1;
            }
            rail.push(RailState {
                name: chars[start..i].iter().collect(),
                center: usize::midpoint(start, i),
                terminal: std::mem::take(&mut saw_terminal),
            });
        } else {
            i += 1;
        }
    }
    rail
}

fn nearest_rail(rail: &[RailState], col: usize) -> &str {
    rail.iter()
        .min_by_key(|state| state.center.abs_diff(col))
        .expect("non-empty rail")
        .name
        .as_str()
}

fn parse_top_row(line: &str, rail: &[RailState], edges: &mut BTreeMap<EdgeKey, u64>) {
    let chars: Vec<char> = line.chars().collect();
    let mut forward_counts = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && !chars[i].is_whitespace() {
            i += 1;
        }
        let token: String = chars[start..i].iter().collect();
        if let Some(rest) = token.strip_prefix('↻') {
            let state = nearest_rail(rail, usize::midpoint(start, i));
            edges.insert(
                edge_key(state, state, "self"),
                rest.parse().expect("self n"),
            );
        } else {
            forward_counts.push(token.parse::<u64>().expect("rail edge count"));
        }
    }
    assert_eq!(
        forward_counts.len() + 1,
        rail.len(),
        "rail edge count mismatch"
    );
    for (pair, count) in rail.windows(2).zip(forward_counts) {
        let kind = if pair[1].terminal {
            "terminal"
        } else {
            "forward"
        };
        edges.insert(edge_key(&pair[0].name, &pair[1].name, kind), count);
    }
}

fn parse_back_arc(line: &str, rail: &[RailState], edges: &mut BTreeMap<EdgeKey, u64>) {
    let to_col = line.chars().position(|c| c == '├').expect("back-arc head");
    let from_col = line
        .chars()
        .enumerate()
        .skip(to_col + 1)
        .find_map(|(col, c)| matches!(c, '╯' | '┤').then_some(col))
        .expect("back-arc tail");
    let digits: String = line
        .split_once('×')
        .expect("back-arc count")
        .1
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    let count: u64 = digits.parse().expect("back-arc number");
    edges.insert(
        edge_key(
            nearest_rail(rail, from_col),
            nearest_rail(rail, to_col),
            "back",
        ),
        count,
    );
}

fn parse_drop_downs(line: &str, rail: &[RailState], edges: &mut BTreeMap<EdgeKey, u64>) {
    for (char_col, (byte_idx, ch)) in line.char_indices().enumerate() {
        if ch != '╰' {
            continue;
        }
        let rest = line[byte_idx..]
            .strip_prefix("╰─ ")
            .expect("drop-down prefix");
        let (count_str, after) = rest.split_once(" ─ᐳ ⊗ ").expect("drop-down target");
        let count: u64 = count_str.trim().parse().expect("drop-down count");
        let target = after.split_whitespace().next().expect("drop-down state");
        edges.insert(
            edge_key(nearest_rail(rail, char_col), target, "terminal"),
            count,
        );
    }
}

fn parse_below_rail(
    lines: &[&str],
    rail: &[RailState],
    nodes: &mut BTreeMap<String, (u64, String)>,
    edges: &mut BTreeMap<EdgeKey, u64>,
    park_rules: &mut BTreeMap<String, u64>,
) {
    for (idx, line) in lines.iter().enumerate() {
        if line.contains("├ᐸ") && line.contains('×') {
            parse_back_arc(line, rail, edges);
        } else if line.contains("╰─ ") {
            parse_drop_downs(line, rail, edges);
        } else if let Some((from, rhs)) = line.split_once(" ⊙ ") {
            let (left, rule) = rhs.split_once(" · ").expect("park rule line");
            let mut parts = left.split_whitespace();
            let target = parts.next().expect("park target");
            let count: u64 = parts.next().expect("park count").parse().expect("park n");
            edges.insert(edge_key(from.trim(), target, "self"), count);
            park_rules.insert(rule.trim().to_string(), count);
        } else if let Some((from, rhs)) = line.split_once("──ᐳ") {
            let mut parts = rhs.split_whitespace();
            let target = parts.next().expect("skip target");
            let count: u64 = parts.next().expect("skip count").parse().expect("skip n");
            edges.insert(edge_key(from.trim(), target, "forward"), count);
        } else if line.trim_start().starts_with('⏺') {
            let next = lines[idx + 1]
                .trim()
                .strip_prefix('⊗')
                .expect("terminal name");
            nodes.insert(next.trim().to_string(), parse_node_badge(line));
        }
    }
}

fn parse_drawn_graph(print: &str) -> DrawnGraph {
    let blocks: Vec<Vec<&str>> = print
        .split(
            "

",
        )
        .map(|b| b.lines().collect())
        .collect();
    let range_days = blocks[0][0]
        .split_once("--range ")
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .and_then(|tok| tok.strip_suffix('d'))
        .expect("command --range days")
        .parse()
        .expect("range days");
    let drawing = &blocks[1];
    let rail = parse_rail_names(drawing[2]);
    let mut nodes = BTreeMap::new();
    let rail_badges: Vec<&str> = drawing[1].split("──ᐳ").collect();
    assert_eq!(rail_badges.len(), rail.len(), "rail badge count mismatch");
    for (state, badge) in rail.iter().zip(rail_badges) {
        nodes.insert(state.name.clone(), parse_node_badge(badge));
    }
    let mut edges = BTreeMap::new();
    let mut park_rules = BTreeMap::new();
    parse_top_row(drawing[0], &rail, &mut edges);
    parse_below_rail(
        &drawing[3..],
        &rail,
        &mut nodes,
        &mut edges,
        &mut park_rules,
    );
    DrawnGraph {
        range_days,
        nodes,
        edges,
        park_rules,
    }
}

fn parse_million_hundredths(token: &str) -> Option<u64> {
    let (whole, frac) = token.strip_suffix('M')?.split_once('.')?;
    if frac.len() != 2 {
        return None;
    }
    Some(whole.parse::<u64>().ok()? * 100 + frac.parse::<u64>().ok()?)
}

fn parse_state_row(line: &str, tables: &mut FrontTables) {
    let cells: Vec<&str> = line
        .split("  ")
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .collect();
    let entered: u64 = cells[1].parse().expect("state entered");
    tables
        .nodes
        .insert(cells[0].to_string(), (entered, cells[2].to_string()));
    if cells[5] == "—" {
        return;
    }
    let toks: Vec<&str> = cells[5].split_whitespace().collect();
    let sigma = parse_million_hundredths(toks[1]).expect("sigma tokens");
    let input = parse_million_hundredths(toks[4]).expect("input tokens");
    let output = parse_million_hundredths(toks[6]).expect("output tokens");
    if sigma != input + output {
        tables.mismatches.push(format!(
            "state {} token sum: Σ {} != ↑ {} + ↓ {}",
            cells[0], toks[1], toks[4], toks[6]
        ));
    }
    tables.total_tokens_hundredths_m += sigma;
}

fn parse_front_tables(front: &str) -> FrontTables {
    let start = front
        .find("```text\nSTATE ")
        .expect("front page lost STATE table")
        + "```text\n".len();
    let block = front[start..]
        .split_once("\n```")
        .expect("front page table fence closed")
        .0;
    let mut tables = FrontTables {
        nodes: BTreeMap::new(),
        edges: BTreeMap::new(),
        rules: BTreeMap::new(),
        total_tokens_hundredths_m: 0,
        ends: String::new(),
        ledger: String::new(),
        mismatches: Vec::new(),
    };
    let mut in_rules = false;
    for line in block.lines() {
        if line.starts_with("STATE ") || line.trim().is_empty() {
            continue;
        }
        if line.starts_with("RULE ") {
            in_rules = true;
            continue;
        }
        if line.starts_with("ends ") {
            tables.ends = line.to_string();
        } else if line.starts_with("ledger ") {
            tables.ledger = line.to_string();
        } else if in_rules {
            let parts: Vec<&str> = line.split_whitespace().collect();
            let count: u64 = parts[1].parse().expect("rule count");
            tables.rules.insert(parts[0].to_string(), count);
            *tables
                .edges
                .entry(edge_key(parts[2], parts[3], parts[4]))
                .or_insert(0) += count;
        } else {
            parse_state_row(line, &mut tables);
        }
    }
    tables
}

fn check_ends(tables: &FrontTables, mismatches: &mut Vec<String>) -> u64 {
    let parts: Vec<&str> = tables
        .ends
        .strip_prefix("ends")
        .expect("ends line")
        .trim()
        .split(" · ")
        .collect();
    let done: u64 = parts[0]
        .strip_suffix(" done")
        .expect("ends done")
        .parse()
        .expect("done n");
    let stop: u64 = parts[1]
        .strip_suffix(" stop by a rule")
        .expect("ends stop")
        .parse()
        .expect("stop n");
    let user_stop: u64 = parts[2]
        .strip_suffix(" stopped by you")
        .expect("ends user")
        .parse()
        .expect("user n");
    let open: u64 = parts[3]
        .strip_suffix(" open")
        .expect("ends open")
        .parse()
        .expect("open n");
    let implement = tables.nodes["implement"].0;
    if done != tables.nodes["done"].0
        || stop != tables.nodes["stop"].0
        || done + stop + user_stop + open != implement
    {
        mismatches.push(format!(
            "ends line disagrees with state totals: {}",
            tables.ends
        ));
    }
    open
}

fn check_ledger(tables: &FrontTables, open: u64, mismatches: &mut Vec<String>) {
    let parts: Vec<&str> = tables
        .ledger
        .strip_prefix("ledger")
        .expect("ledger line")
        .trim()
        .split(" · ")
        .collect();
    let ship_toks: Vec<&str> = parts[0].split_whitespace().collect();
    let shipped: u64 = ship_toks[0].parse().expect("ledger shipped");
    let denom: u64 = ship_toks[2].parse().expect("ledger denom");
    let pct: u64 = ship_toks[4]
        .trim_matches(|c| matches!(c, '(' | ')' | '%'))
        .parse()
        .expect("ledger pct");
    let (excl_head, excl_tail) = parts[1]
        .split_once(':')
        .map_or((parts[1], None), |(h, t)| (h, Some(t)));
    let excluded: u64 = excl_head
        .split_whitespace()
        .next()
        .expect("ledger excluded")
        .parse()
        .expect("excluded n");
    let breakdown_sum: u64 = excl_tail.map_or(0, |tail| {
        tail.split(',')
            .map(|item| {
                item.split_whitespace()
                    .next()
                    .expect("excluded item")
                    .parse::<u64>()
                    .expect("item n")
            })
            .sum()
    });
    let unclassified: u64 = parts[2]
        .split_whitespace()
        .next()
        .expect("ledger unclassified")
        .parse()
        .expect("unclassified n");
    let expected_pct = (shipped * 100 + denom / 2) / denom;
    let closed = tables.nodes["implement"].0.saturating_sub(open);
    if shipped != tables.nodes["done"].0
        || pct != expected_pct
        || excluded != breakdown_sum
        || denom + excluded + unclassified != closed
    {
        mismatches.push(format!(
            "ledger line disagrees with ends and state totals: {}",
            tables.ledger
        ));
    }
}

fn check_prose_and_alt(
    front: &str,
    drawn: &DrawnGraph,
    total_tokens_hundredths_m: u64,
    mismatches: &mut Vec<String>,
) {
    let implement = drawn.nodes["implement"].0;
    let verify = drawn.nodes["verify"].0;
    let review = drawn.nodes["review"].0;
    let ship = drawn.nodes["ship"].0;
    let done = drawn.nodes["done"].0;
    let verify_back = drawn.edges[&edge_key("verify", "implement", "back")];
    let review_back = drawn.edges[&edge_key("review", "implement", "back")];
    let review_stop = drawn.edges[&edge_key("review", "stop", "terminal")];
    let impl_stop = drawn.edges[&edge_key("implement", "stop", "terminal")];
    let tenths_b = (total_tokens_hundredths_m + 5_000) / 10_000;
    let billions = format!("{}.{}", tenths_b / 10, tenths_b % 10);

    let expected_alt = format!(
        "Terminal print of brokkr stats graph over {} days. \
         {implement} runs entered implement, {verify} verify, {review} review, \
         {ship} ship and {done} done. Verify sent work back to implement \
         {verify_back} times and review {review_back} times. Review stopped \
         {review_stop} runs and implement {impl_stop}.",
        drawn.range_days
    );
    let actual_alt = front
        .lines()
        .find(|line| line.contains(DRAWING))
        .and_then(|line| line.split_once("alt=\""))
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(alt, _)| alt)
        .unwrap_or_default();
    if actual_alt != expected_alt {
        mismatches.push(format!("img alt disagrees with print: {actual_alt}"));
    }

    for required in [
        format!(": {implement} runs from "),
        format!(
            "The tests sent work back {verify_back} times and the reviewers \
             {review_back} times. The reviewers refused {review_stop} runs \
             outright, and {done} shipped."
        ),
        format!("All {billions} billion tokens are accounted for."),
        format!("brokkr stats graph --range {}d", drawn.range_days),
    ] {
        if !front.contains(&required) {
            mismatches.push(format!(
                "front page prose disagrees with print: missing '{required}'"
            ));
        }
    }
}

fn front_page_count_mismatches(front: &str, print: &str) -> Vec<String> {
    let drawn = parse_drawn_graph(print);
    let tables = parse_front_tables(front);
    let mut mismatches = tables.mismatches.clone();
    if tables.nodes != drawn.nodes {
        mismatches.push(format!(
            "STATE table nodes disagree with print: table={:?} print={:?}",
            tables.nodes, drawn.nodes
        ));
    }
    if tables.edges != drawn.edges {
        mismatches.push(format!(
            "RULE table edges disagree with print: table={:?} print={:?}",
            tables.edges, drawn.edges
        ));
    }
    for (rule, count) in &drawn.park_rules {
        if tables.rules.get(rule) != Some(count) {
            mismatches.push(format!("park rule {rule} disagrees with print: {count}"));
        }
    }
    let open = check_ends(&tables, &mut mismatches);
    check_ledger(&tables, open, &mut mismatches);
    check_prose_and_alt(
        front,
        &drawn,
        tables.total_tokens_hundredths_m,
        &mut mismatches,
    );
    mismatches
}

/// Decision 0134 ruling 1: the committed drawing is the print rendered,
/// byte for byte, and the counts the front page states are the print's.
/// Regenerate: BROKKR_REGENERATE_DRAWING=1 cargo test -p brokkr-cli --test it diagrams::
#[test]
fn the_front_page_drawing_is_its_print_rendered() {
    let print = read(PRINT);
    let rendered = terminal_svg(&print);
    if std::env::var_os("BROKKR_REGENERATE_DRAWING").is_some() {
        std::fs::write(workspace().join(DRAWING), &rendered).unwrap();
    }
    assert_eq!(
        read(DRAWING),
        rendered,
        "{DRAWING} is no longer {PRINT} rendered; render it again \
         (BROKKR_REGENERATE_DRAWING=1), never edit it"
    );

    let front = read("README.md");
    let mismatches = front_page_count_mismatches(&front, &print);
    assert!(
        mismatches.is_empty(),
        "front page counts disagree with {PRINT}:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn front_page_count_check_refuses_single_count_drift() {
    let print = read(PRINT);
    let front = read("README.md");
    for (label, from, to) in [
        (
            "colliding VERIFY-FAIL swap",
            "VERIFY-FAIL                         18",
            "VERIFY-FAIL                         38",
        ),
        (
            "colliding IMPL-BLOCKED swap",
            "IMPL-BLOCKED                         4",
            "IMPL-BLOCKED                        57",
        ),
        (
            "multi-rule REVIEW-CLEAN drift",
            "REVIEW-CLEAN                         2",
            "REVIEW-CLEAN                         3",
        ),
        (
            "state ENTERED drift",
            "implement      108",
            "implement      109",
        ),
        (
            "state MEDIAN drift",
            "implement      108     23m",
            "implement      108     24m",
        ),
        ("state token sum drift", "Σ 1579.27M", "Σ 1579.28M"),
        ("prose runs drift", ": 108 runs from ", ": 109 runs from "),
        ("prose shipped drift", "and 12 shipped.", "and 13 shipped."),
        (
            "prose tokens drift",
            "All 2.8 billion tokens",
            "All 2.9 billion tokens",
        ),
        (
            "img alt drift",
            "105 verify, 92 review",
            "106 verify, 92 review",
        ),
        ("ends open drift", "20 open", "21 open"),
        ("ledger breakdown drift", "12 withdrawn", "13 withdrawn"),
        ("ledger pct drift", "shipped (17%)", "shipped (18%)"),
        ("ledger denom drift", "12 of 69 shipped", "12 of 70 shipped"),
    ] {
        let mutated = front.replacen(from, to, 1);
        assert_ne!(mutated, front, "mutation '{label}' did not match README.md");
        let mismatches = front_page_count_mismatches(&mutated, &print);
        assert!(
            !mismatches.is_empty(),
            "mutation '{label}' passed front_page_count_mismatches unexpectedly"
        );
    }
}

fn markdown_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
    {
        let path = entry.expect("entry").path();
        if path.is_dir() {
            markdown_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "md") {
            found.push(path);
        }
    }
}

/// Rulings 1 and 4: no repository-hosted image outside `assets/` is
/// embedded on a living surface — a picture's source is mermaid text,
/// and nothing rendered is committed.
#[test]
fn living_surfaces_embed_no_rendered_pictures() {
    let root = workspace();
    let mut pages = vec![
        root.join("README.md"),
        root.join("ARCHITECTURE.md"),
        root.join("CONTRIBUTING.md"),
    ];
    markdown_files(&root.join("docs"), &mut pages);

    let mut offenses = Vec::new();
    for page in pages {
        let contents = std::fs::read_to_string(&page).unwrap();
        for (index, line) in contents.lines().enumerate() {
            let targets =
                line.match_indices("![")
                    .filter_map(|(at, _)| line[at..].split_once("](").map(|(_, rest)| rest))
                    .chain(line.match_indices("<img ").filter_map(|(at, _)| {
                        line[at..].split_once("src=\"").map(|(_, rest)| rest)
                    }))
                    .map(|rest| {
                        rest.split([')', '"', ' '])
                            .next()
                            .unwrap_or_default()
                            .to_string()
                    });
            for target in targets {
                let external = target.starts_with("http://") || target.starts_with("https://");
                let brand = target.trim_start_matches("../").starts_with("assets/");
                if !external && !brand {
                    offenses.push(format!(
                        "{}:{}: {target}",
                        page.strip_prefix(&root).unwrap().display(),
                        index + 1
                    ));
                }
            }
        }
    }
    assert!(
        offenses.is_empty(),
        "rendered pictures embedded on living surfaces (decision 0037):\n{}",
        offenses.join("\n")
    );
}
