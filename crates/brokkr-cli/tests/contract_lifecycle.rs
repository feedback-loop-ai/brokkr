//! Decision 0082 ruling 4: one lifecycle table in `docs/guides/versioning.md`
//! covers every file under `contracts/` and the one file-less label ruling 5
//! records. The table is written by hand; this module reads it and checks it
//! against the tree and against the loaders the code uses. Ruling 1's minting
//! rule lives in `decisions_index.rs`, beside the ledger it reads.
//!
//! A row whose reader is private to its crate is not driven here: its row is
//! named in [`PRIVATE`] and the owning crate's tests read the same table and
//! drive the loader. No `pub` item is added for that check (decision 0071
//! ruling 6).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use brokkr_core::{
    ending::Ending,
    work_order::{Trackers, WorkOrder, WorkOrderState},
};
use serde_json::{json, Value};

#[path = "contract_lifecycle/windows.rs"]
pub(crate) mod windows;

/// The guide that holds the table, from the workspace root.
pub(crate) const GUIDE: &str = "docs/guides/versioning.md";

/// The decision number whose ruling 5 records the one file-less label.
pub(crate) const FILELESS: &str = "none (decision 0082 ruling 5)";

/// A reader private to its crate, with the row its file names. The owning
/// crate's tests drive it; this module only admits the name.
pub(crate) const PRIVATE: [(&str, &str); 14] = [
    (
        "contracts/effect-refused-after-start.v1.schema.json",
        "load brokkr_runtime::engine::refusal_after_start::read",
    ),
    (
        "contracts/work-order.v1.schema.json",
        "load brokkr_core::work_order::Header::read",
    ),
    (
        "contracts/operator-ending.v1.schema.json",
        "load brokkr_core::ending::operator_ending",
    ),
    (
        "contracts/effect-provenance.v1.schema.json",
        "load brokkr_core::seat::row::Seats::note",
    ),
    (
        "contracts/phase-entered-head.v1.schema.json",
        "load brokkr_core::payload::PhaseEntered::read",
    ),
    (
        "contracts/host.v1.schema.json",
        "load brokkr_runtime::admission::host::read",
    ),
    (
        "contracts/host.v2.schema.json",
        "load brokkr_runtime::admission::host::read",
    ),
    (
        "contracts/host.v3.schema.json",
        "load brokkr_runtime::admission::host::read",
    ),
    (
        "contracts/host.v4.schema.json",
        "load brokkr_runtime::admission::host::read",
    ),
    (
        "contracts/host.v5.schema.json",
        "load brokkr_runtime::admission::host::read",
    ),
    (
        "contracts/host.v6.schema.json",
        "load brokkr_runtime::admission::host::read",
    ),
    (
        "contracts/tool-dialect.v1.schema.json",
        "schema brokkr_runtime::capabilities::dialect::TOOL_DIALECT_SCHEMA",
    ),
    (
        "contracts/panel-carry.v1.schema.json",
        "load brokkr_runtime::engine::carry::facts::terminal_record",
    ),
    (
        "contracts/operator-settle.v1.schema.json",
        "load brokkr_runtime::engine::broker::settlement::release::record",
    ),
];

/// The two reader-less current rows ruling 5 admits: additive payload
/// extensions the fold never reads. Any other current or reader row that
/// names no loader is refused by name.
const NO_LOADER: [&str; 2] = [
    "contracts/effect-cleanup.v1.schema.json",
    "contracts/phase-entered-case.v1.schema.json",
];

/// Ruling 4: a current or reader row that names no loader, other than the
/// two the fold never reads, refuses by name.
fn readerless_finding(row: &Row) -> Option<String> {
    if Reader::parse(&row.reader) != Some(Reader::None)
        || !matches!(
            State::parse(&row.state),
            Some(State::Current | State::Reader)
        )
        || NO_LOADER.contains(&row.file.as_str())
    {
        return None;
    }
    Some(format!(
        "{GUIDE}:{}: {}: a current or reader row names no loader, and it is not one of the two the fold never reads",
        row.line, row.file
    ))
}

pub(super) fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

/// The table's nine columns, in order.
const COLUMNS: [&str; 9] = [
    "Version",
    "File",
    "Class",
    "Minted under",
    "Writer",
    "Reader",
    "State",
    "Last written",
    "Reader until",
];

/// One table row, read.
#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub(crate) line: usize,
    pub(crate) version: String,
    pub(crate) file: String,
    pub(crate) class: String,
    pub(crate) minted: String,
    pub(crate) writer: String,
    pub(crate) reader: String,
    pub(crate) state: String,
    pub(crate) last_written: String,
    pub(crate) reader_until: String,
}

impl Row {
    /// The family or lineage the row belongs to: the `Version` cell's stem.
    pub(crate) fn family(&self) -> &str {
        self.version
            .rsplit_once('/')
            .map_or(self.version.as_str(), |(family, _)| family)
    }

    fn number(&self) -> u16 {
        self.version
            .rsplit_once("/v")
            .and_then(|(_, number)| number.parse().ok())
            .expect("a closed version cell carries a number")
    }
}

/// Every row of the table, in the order the guide writes them.
pub(crate) fn rows() -> Vec<Row> {
    let text = std::fs::read_to_string(workspace().join(GUIDE)).expect("the versioning guide");
    let lines: Vec<&str> = text.lines().collect();
    let header = lines
        .iter()
        .position(|line| *line == format!("| {} |", COLUMNS.join(" | ")))
        .unwrap_or_else(|| panic!("{GUIDE} carries the lifecycle table"));
    // The header, the `---` rule, then one row per line until the table ends.
    lines[header + 2..]
        .iter()
        .zip(header + 3..)
        .take_while(|(line, _)| line.starts_with('|'))
        .map(|(line, at)| parse_row(line, at))
        .collect()
}

fn parse_row(line: &str, at: usize) -> Row {
    let cells: Vec<String> = line
        .trim()
        .trim_matches('|')
        .split('|')
        .map(unquote)
        .collect();
    assert_eq!(cells.len(), COLUMNS.len(), "{GUIDE}:{at}: nine cells");
    Row {
        line: at,
        version: cells[0].clone(),
        file: cells[1].clone(),
        class: cells[2].clone(),
        minted: cells[3].clone(),
        writer: cells[4].clone(),
        reader: cells[5].clone(),
        state: cells[6].clone(),
        last_written: cells[7].clone(),
        reader_until: cells[8].clone(),
    }
}

/// A cell's surrounding backticks, if it has them.
fn unquote(cell: &str) -> String {
    let cell = cell.trim();
    cell.strip_prefix('`')
        .and_then(|rest| rest.strip_suffix('`'))
        .unwrap_or(cell)
        .to_string()
}

fn cell<'a>(row: &'a Row, column: &str) -> &'a str {
    match column {
        "Version" => &row.version,
        "File" => &row.file,
        "Class" => &row.class,
        "Minted under" => &row.minted,
        "Writer" => &row.writer,
        "Reader" => &row.reader,
        "State" => &row.state,
        "Last written" => &row.last_written,
        "Reader until" => &row.reader_until,
        _ => panic!("no such column"),
    }
}

/// A `family/vN` or a contract label.
pub(crate) fn version_form(value: &str) -> bool {
    let Some((family, number)) = value.rsplit_once("/v") else {
        return false;
    };
    !family.is_empty()
        && family
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        && !number.is_empty()
        && number.bytes().all(|b| b.is_ascii_digit())
}

pub(crate) fn file_form(value: &str) -> bool {
    value == FILELESS
        || (value.starts_with("contracts/")
            && value.ends_with(".schema.json")
            && !value["contracts/".len()..].contains('/'))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    Journal,
    Input,
}

impl Class {
    pub(super) fn parse(value: &str) -> Option<Class> {
        match value {
            "journal" => Some(Class::Journal),
            "input" => Some(Class::Input),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Writer {
    Engine(String),
    Drivers,
    Operator,
    Looper,
    Shipped(String),
    None,
}

impl Writer {
    pub(crate) fn parse(value: &str) -> Option<Writer> {
        if let Some(path) = value.strip_prefix("engine ") {
            return Some(Writer::Engine(path.to_string()));
        }
        if let Some(path) = value.strip_prefix("shipped ") {
            return Some(Writer::Shipped(path.to_string()));
        }
        match value {
            "drivers" => Some(Writer::Drivers),
            "operator" => Some(Writer::Operator),
            "Looper" => Some(Writer::Looper),
            "none" => Some(Writer::None),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Reader {
    None,
    Set(String),
    Dispatch(String),
    Label(String),
    Load(String),
    Schema(String),
}

impl Reader {
    pub(crate) fn parse(value: &str) -> Option<Reader> {
        if value == "none" {
            return Some(Reader::None);
        }
        let (kind, item) = value.split_once(' ')?;
        let item = item.to_string();
        match kind {
            "set" => Some(Reader::Set(item)),
            "dispatch" => Some(Reader::Dispatch(item)),
            "label" => Some(Reader::Label(item)),
            "load" => Some(Reader::Load(item)),
            "schema" => Some(Reader::Schema(item)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Current,
    Reader,
    Record,
    Retired(String),
}

impl State {
    pub(crate) fn parse(value: &str) -> Option<State> {
        if let Some(line) = value.strip_prefix("retired (") {
            let line = line.strip_suffix(')')?;
            return engine_line(line).then(|| State::Retired(line.to_string()));
        }
        match value {
            "current" => Some(State::Current),
            "reader" => Some(State::Reader),
            "record" => Some(State::Record),
            _ => None,
        }
    }
}

/// `0.N`, the engine line form the guide and ruling 3 use.
pub(crate) fn engine_line(value: &str) -> bool {
    value
        .strip_prefix("0.")
        .is_some_and(|minor| !minor.is_empty() && minor.bytes().all(|b| b.is_ascii_digit()))
}

/// The engine line's minor number, from a `0.N` cell.
pub(super) fn minor(line: &str) -> u64 {
    line.strip_prefix("0.")
        .and_then(|minor| minor.parse().ok())
        .expect("a closed engine line")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LastWritten {
    Empty,
    Never,
    Line(String),
}

impl LastWritten {
    pub(crate) fn parse(value: &str) -> Option<LastWritten> {
        match value {
            "" => Some(LastWritten::Empty),
            "never" => Some(LastWritten::Never),
            _ if engine_line(value) => Some(LastWritten::Line(value.to_string())),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReaderUntil {
    Empty,
    Decision,
    Line(String),
    Extended(String, u16),
}

impl ReaderUntil {
    pub(crate) fn parse(value: &str) -> Option<ReaderUntil> {
        match value {
            "" => Some(ReaderUntil::Empty),
            "decision" => Some(ReaderUntil::Decision),
            _ if engine_line(value) => Some(ReaderUntil::Line(value.to_string())),
            _ => {
                let (line, decision) = value.split_once(" (decision ")?;
                let decision = decision.strip_suffix(')')?;
                let decision = decision_number(decision)?;
                engine_line(line).then(|| ReaderUntil::Extended(line.to_string(), decision))
            }
        }
    }
}

/// A four-digit decision number.
pub(crate) fn decision_number(value: &str) -> Option<u16> {
    (value.len() == 4 && value.bytes().all(|b| b.is_ascii_digit()))
        .then(|| value.parse().ok())
        .flatten()
}

/// What a `Minted under` cell names, syntactically. The minting rule reads
/// the ruling it names; this is the one home of the cell's grammar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Minted {
    /// One decision, optionally with the date of the addendum that minted
    /// the file.
    Decision {
        number: u16,
        addendum: Option<String>,
    },
    /// A file ruling 2's closed list records as standing without an accepted
    /// ruling, with the exact cell the list writes.
    Listed(String),
    /// A listed file whose ruling was withdrawn: the listed cell with the
    /// marker replaced, matched whole.
    Withdrawn(String),
}

pub(crate) fn minted_form(value: &str) -> Option<Minted> {
    if value.ends_with(", enacted, pending acceptance") {
        return Some(Minted::Listed(value.to_string()));
    }
    if value.ends_with(", withdrawn") {
        return Some(Minted::Withdrawn(value.to_string()));
    }
    if let Some((number, rest)) = value.split_once(" (") {
        let number = decision_number(number)?;
        let date = rest.strip_suffix(" addendum)")?;
        return date_form(date).then(|| Minted::Decision {
            number,
            addendum: Some(date.to_string()),
        });
    }
    decision_number(value).map(|number| Minted::Decision {
        number,
        addendum: None,
    })
}

/// `YYYY-MM-DD`, and nothing else.
pub(crate) fn date_form(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(at, b)| matches!(at, 4 | 7) || b.is_ascii_digit())
}

/// Every contract file under `contracts/` (excluding only top-level `README.md`),
/// from the workspace's single shared reader.
fn tree_files() -> BTreeSet<String> {
    crate::contracts_tree::files(&workspace())
}

/// The set of `File` cells, both ways against the tree.
#[test]
fn the_table_names_every_contract_file_and_no_other() {
    let rows = rows();
    let mut files: Vec<String> = rows
        .iter()
        .filter(|row| row.file != FILELESS)
        .map(|row| row.file.clone())
        .collect();
    files.sort();
    files.dedup();
    let mut tree: Vec<String> = tree_files().into_iter().collect();
    tree.sort();
    assert_eq!(files, tree, "the lifecycle table and contracts/ disagree");
    let fileless: Vec<&Row> = rows.iter().filter(|row| row.file == FILELESS).collect();
    assert_eq!(fileless.len(), 1, "exactly one file-less row");
    assert_eq!(
        fileless[0].version, "forge.phase-machine/v1",
        "the file-less row is ruling 5's label"
    );
}

/// Removal control (#361, decision 0071 ruling 9): a new file under `contracts/`
/// with any suffix other than `.schema.json` or inside a subdirectory is still
/// reported by the shared tree reader (only top-level `README.md` is excluded).
#[test]
fn non_schema_or_nested_contract_files_cannot_escape_tree_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("README.md"), "# contracts\n").unwrap();
    std::fs::write(dir.path().join("a.v1.schema.json"), "{}").unwrap();
    std::fs::write(dir.path().join("unexpected.json"), "{}").unwrap();
    std::fs::create_dir(dir.path().join("nested")).unwrap();
    std::fs::write(dir.path().join("nested/b.v1.schema.json"), "{}").unwrap();
    assert_eq!(
        crate::contracts_tree::files_in(dir.path()),
        BTreeSet::from([
            "contracts/a.v1.schema.json".to_string(),
            "contracts/nested/b.v1.schema.json".to_string(),
            "contracts/unexpected.json".to_string(),
        ])
    );
}

/// Every row's `File` cell is the one its `Version` cell names, and that
/// file's own `$id` names the same stem and version. The two sets above are
/// checked independently, so only this holds the two cells of one row
/// together: swapping two rows' files leaves both sets equal.
#[test]
fn every_file_cell_names_its_version_and_its_own_schema() {
    let mut findings = Vec::new();
    for row in rows() {
        if row.file == FILELESS {
            continue;
        }
        let named = expected_file(&row);
        if named != row.file {
            findings.push(format!(
                "{GUIDE}:{}: {}: the Version cell '{}' names {named}, not the row's file",
                row.line, row.file, row.version
            ));
            continue;
        }
        let schema = schema_of(&row);
        let identity = format!("contracts/{}.v{}.json", stem(row.family()), row.number());
        let id = schema
            .get("$id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if !id.ends_with(&identity) {
            findings.push(format!(
                "{GUIDE}:{}: {}: the schema's $id '{id}' does not end {identity}",
                row.line, row.file
            ));
        }
    }
    assert_eq!(
        findings,
        Vec::<String>::new(),
        "a row's file and version disagree"
    );
}

/// One row per file, and one for the file-less label: a second row would
/// let the table state two lifecycles for one version.
#[test]
fn a_second_row_for_one_file_refuses_naming_it() {
    let mut seen = BTreeSet::new();
    let mut findings = Vec::new();
    for row in rows() {
        if !seen.insert(row.file.clone()) {
            findings.push(format!(
                "{GUIDE}:{}: {}: a second lifecycle row for this file",
                row.line, row.file
            ));
        }
    }
    assert_eq!(
        findings,
        Vec::<String>::new(),
        "a lifecycle row is duplicated"
    );
}

#[test]
fn every_cell_is_read_from_its_closed_form() {
    let mut findings = Vec::new();
    for row in rows() {
        for (column, form) in [
            ("Version", version_form(&row.version)),
            ("File", file_form(&row.file)),
            ("Class", Class::parse(&row.class).is_some()),
            ("Minted under", minted_form(&row.minted).is_some()),
            ("Writer", Writer::parse(&row.writer).is_some()),
            ("Reader", Reader::parse(&row.reader).is_some()),
            ("State", State::parse(&row.state).is_some()),
            (
                "Last written",
                LastWritten::parse(&row.last_written).is_some(),
            ),
            (
                "Reader until",
                ReaderUntil::parse(&row.reader_until).is_some(),
            ),
        ] {
            if !form {
                findings.push(format!(
                    "{GUIDE}:{}: {}: the {column} cell '{}' is not a closed form",
                    row.line,
                    row.file,
                    cell(&row, column)
                ));
            }
        }
    }
    assert_eq!(findings, Vec::<String>::new(), "a lifecycle cell is open");
}

/// Ruling 4: every cell is read from its closed form, and a value one edit
/// from a legal form refuses rather than reading as the nearest legal value.
#[test]
fn every_closed_form_refuses_a_value_one_edit_from_a_legal_one() {
    assert_eq!(Class::parse("Journal"), None);
    assert_eq!(
        Writer::parse("Engine crates/brokkr-runtime/src/engine.rs"),
        None
    );
    assert_eq!(
        Reader::parse("loader brokkr_core::envelope::verify_chain"),
        None
    );
    assert_eq!(State::parse("Current"), None);
    assert_eq!(LastWritten::parse("0.8.1"), None);
    assert_eq!(ReaderUntil::parse("0.12 (decision 12)"), None);
    assert!(!version_form("run-manifest/14"));
    assert!(!file_form("contracts/nested/run-manifest.v14.schema.json"));
    assert_eq!(minted_form("093"), None);
}

#[test]
fn exactly_one_row_per_family_is_current() {
    let rows = rows();
    let mut current: BTreeMap<&str, usize> = BTreeMap::new();
    for row in &rows {
        if State::parse(&row.state) == Some(State::Current) {
            *current.entry(row.family()).or_default() += 1;
        }
    }
    let mut findings = Vec::new();
    for row in &rows {
        let count = current.get(row.family()).copied().unwrap_or(0);
        if count != 1 {
            findings.push(format!(
                "{GUIDE}:{}: {}: its family {} has {count} current rows",
                row.line, row.file, row.version
            ));
        }
    }
    findings.sort();
    findings.dedup();
    assert_eq!(
        findings,
        Vec::<String>::new(),
        "a family has no current row or more than one"
    );
}

/// The Looper's one file, outside the local lineage (ruling 4's constant).
pub(crate) const LOOPER: &str = "contracts/run-manifest.v2.schema.json";

/// The current bundle the record rows are resumed against: the shipped
/// `fast` recipe, compiled against the workspace's library and adapters.
fn resume_bundle() -> brokkr_runtime::Bundle {
    let workspace = workspace();
    brokkr_runtime::Bundle::compile_with(
        &workspace.join("recipes/fast"),
        &workspace.join("agents"),
        &workspace.join("adapters"),
    )
    .expect("the fast bundle compiles")
}

/// A record version's manifest, valid against its own schema, carrying the
/// six required fields every local lineage version has, plus capabilities
/// from v11 on.
fn record_instance(row: &Row) -> serde_json::Value {
    let mut instance = serde_json::json!({
        "engine": "0.12.0",
        "event_schema": 1,
        "database_schema": 1,
        "driver_protocol": 1,
        "bundle_name": "record",
        "files": {"README.md": "0000000000000000000000000000000000000000000000000000000000000000"},
    });
    if row.number() >= 11 {
        instance["capabilities"] = serde_json::json!({
            "realm": brokkr_runtime::capabilities::UNMAPPED,
            "grants": {},
            "definitions": {},
            "dialects": {},
            "sites": {},
        });
    }
    instance
}

/// Drive `Engine::resume` with an instance of the row's record version: a
/// record has no reader, and the resume comparison is what refuses it.
fn record_refused_on_resume(row: &Row, bundle: &brokkr_runtime::Bundle) -> Vec<String> {
    let instance = record_instance(row);
    if let Some(finding) = instance_satisfies_row(row, &instance) {
        return vec![finding];
    }
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let store = brokkr_store::Store::open(&db).unwrap();
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        brokkr_store::test_support::plant_run(&conn, "record", &instance.to_string()).unwrap();
    }
    let refused = match brokkr_runtime::Engine::resume(store, bundle.clone(), "record", None) {
        Err(brokkr_runtime::EngineError::ManifestMismatch { .. }) => return Vec::new(),
        Err(other) => format!("another refusal: {other}"),
        Ok(_) => "no refusal".to_string(),
    };
    vec![format!(
        "{GUIDE}:{}: {}: resume did not refuse the {} record by its manifest comparison: {refused}",
        row.line, row.file, row.version
    )]
}

#[test]
fn a_record_row_is_only_an_older_local_run_manifest() {
    let rows = rows();
    let bundle = resume_bundle();
    let current = rows
        .iter()
        .find(|row| {
            row.family() == "run-manifest" && State::parse(&row.state) == Some(State::Current)
        })
        .expect("the local lineage has a current row")
        .number();
    let mut findings = Vec::new();
    for row in &rows {
        if State::parse(&row.state) != Some(State::Record) {
            continue;
        }
        let local = row
            .file
            .strip_prefix("contracts/run-manifest.v")
            .and_then(|rest| rest.strip_suffix(".schema.json"))
            .and_then(|number| number.parse::<u16>().ok());
        let admitted =
            local.is_some_and(|number| row.file != LOOPER && number < current && number != 2);
        let refused = if !admitted {
            Some(format!(
                "{GUIDE}:{}: {}: a record row is only an older file of the local run-manifest lineage",
                row.line, row.file
            ))
        } else if Class::parse(&row.class) != Some(Class::Journal) {
            Some(format!(
                "{GUIDE}:{}: {}: a record row is a journal row",
                row.line, row.file
            ))
        } else if row.writer != "none" || row.reader != "none" {
            Some(format!(
                "{GUIDE}:{}: {}: a record row has no writer and no reader",
                row.line, row.file
            ))
        } else if !matches!(
            LastWritten::parse(&row.last_written),
            Some(LastWritten::Empty)
        ) || !matches!(
            ReaderUntil::parse(&row.reader_until),
            Some(ReaderUntil::Empty)
        ) {
            Some(format!(
                "{GUIDE}:{}: {}: a record row states no line and no reader window",
                row.line, row.file
            ))
        } else {
            None
        };
        findings.extend(refused);
        findings.extend(record_refused_on_resume(row, &bundle));
    }
    assert_eq!(findings, Vec::<String>::new(), "a record row is refused");
}

/// The public array a `set` row names, as data.
fn set_labels(item: &str) -> Vec<&'static str> {
    match item {
        "brokkr_core::realms::SCHEMAS" => brokkr_core::realms::SCHEMAS.to_vec(),
        "brokkr_runtime::dialect::SCHEMAS" => brokkr_runtime::dialect::SCHEMAS.to_vec(),
        other => panic!("{other} is not a public array this check knows"),
    }
}

/// The contract a `dispatch` row names, as data.
fn dispatched_contract(item: &str, number: u16) -> Option<&'static str> {
    assert_eq!(item, "brokkr_store::SeatRecordVersion");
    Some(seat_variant(number)?.contract())
}

/// The variant a row's version number names, as data.
fn seat_variant(number: u16) -> Option<brokkr_store::SeatRecordVersion> {
    Some(match number {
        1 => brokkr_store::SeatRecordVersion::V1,
        2 => brokkr_store::SeatRecordVersion::V2,
        3 => brokkr_store::SeatRecordVersion::V3,
        4 => brokkr_store::SeatRecordVersion::V4,
        5 => brokkr_store::SeatRecordVersion::V5,
        6 => brokkr_store::SeatRecordVersion::V6,
        7 => brokkr_store::SeatRecordVersion::V7,
        8 => brokkr_store::SeatRecordVersion::V8,
        9 => brokkr_store::SeatRecordVersion::V9,
        10 => brokkr_store::SeatRecordVersion::V10,
        _ => return None,
    })
}

/// The label a `label` row names, as data.
fn label_value(item: &str) -> &'static str {
    match item {
        "brokkr_protocol::PROTO" => brokkr_protocol::PROTO,
        "brokkr_protocol::DRIVER_REFUSAL_SCHEMA" => brokkr_protocol::DRIVER_REFUSAL_SCHEMA,
        "brokkr_protocol::DRIVER_REPLAY_SCHEMA" => brokkr_protocol::DRIVER_REPLAY_SCHEMA,
        "brokkr_core::dispatch::DISPATCH_SCHEMA_V2" => brokkr_core::dispatch::DISPATCH_SCHEMA_V2,
        "brokkr_core::dispatch::RUN_MANIFEST_SCHEMA_V2" => {
            brokkr_core::dispatch::RUN_MANIFEST_SCHEMA_V2
        }
        "brokkr_core::policy::TABLE_SCHEMA_V2" => brokkr_core::policy::TABLE_SCHEMA_V2,
        other => panic!("{other} is not a public label this check knows"),
    }
}

fn envelope(
    event_type: brokkr_core::EventType,
    payload: serde_json::Value,
    seq: u64,
) -> brokkr_core::EventEnvelope {
    brokkr_core::EventEnvelope {
        run_id: "run".into(),
        seq,
        event_id: format!("event-{seq}"),
        event_schema_version: brokkr_core::envelope::EVENT_SCHEMA_VERSION,
        event_type,
        payload,
        causation_id: None,
        correlation_id: "run".into(),
        attempt_id: None,
        recorded_at: "2026-01-01T00:00:00Z".into(),
        previous_hash: brokkr_core::canonical::ZERO_HASH.into(),
        event_hash: String::new(),
    }
    .sealed()
}

/// The families whose file stem is not their `Version` cell's family, as
/// ruling 4's table records them. Every other family's stem is its own name.
const STEMS: [(&str, &str); 9] = [
    ("brokkr.evidence-archive", "evidence-archive"),
    ("forge.realms", "realms"),
    ("brokkr.dialect", "dialect"),
    ("forge.phase-machine", "phase-machine"),
    ("forge-driver", "driver-protocol"),
    ("forge-dispatch", "dispatch-envelope"),
    ("forge-run-manifest", "run-manifest"),
    ("brokkr.tool-dialect", "tool-dialect"),
    ("forge.host", "host"),
];

/// The file stem a `Version` cell's family names.
fn stem(family: &str) -> &str {
    STEMS
        .iter()
        .find(|(named, _)| *named == family)
        .map_or(family, |(_, stem)| *stem)
}

/// The file a row's `Version` cell names, through the stem table.
fn expected_file(row: &Row) -> String {
    format!(
        "contracts/{}.v{}.schema.json",
        stem(row.family()),
        row.number()
    )
}

/// The schema a row's file carries, read from the tree.
fn schema_of(row: &Row) -> serde_json::Value {
    let bytes = std::fs::read(workspace().join(&row.file))
        .unwrap_or_else(|why| panic!("{}: {why}", row.file));
    serde_json::from_slice(&bytes).unwrap_or_else(|why| panic!("{}: {why}", row.file))
}

/// The row's own schema, named by its `Version` cell, admits `instance`.
/// The label and the schema file are bound together: moving a cell moves
/// the schema its instance is held to, and a label naming no file refuses.
pub(super) fn instance_satisfies_row(row: &Row, instance: &serde_json::Value) -> Option<String> {
    if row.file == FILELESS {
        // Ruling 5 records the one label that has no schema file.
        return None;
    }
    let named = expected_file(row);
    if named != row.file {
        return Some(format!(
            "{GUIDE}:{}: {}: the Version cell '{}' names {named}, not the row's file",
            row.line, row.file, row.version
        ));
    }
    let schema = schema_of(row);
    let validator = jsonschema::draft7::new(&schema)
        .unwrap_or_else(|why| panic!("{} is a draft-07 schema: {why}", row.file));
    if validator.is_valid(instance) {
        None
    } else {
        Some(format!(
            "{GUIDE}:{}: {}: the driven instance does not satisfy its own schema",
            row.line, row.file
        ))
    }
}

/// Outcome of probing a public loader with a schema-valid instance of a row.
enum LoadProbe {
    SchemaMismatch(String),
    Admitted,
    Refused,
}

fn probe_provider_waits(row: &Row) -> LoadProbe {
    let mut wait = serde_json::json!({
        "provider": "claude", "route": "first", "words": "rate_limit",
        "retry_after_seconds": 30, "seconds": 30,
        "until": "2026-11-01T00:00:30Z", "rounds": 2
    });
    // v2's row drives the held entry only v2 writes (decision 0106 ruling 2).
    let held = row.version == "provider-wait/v2";
    if held {
        wait["held"] = serde_json::json!(true);
        wait["max_seconds"] = serde_json::json!(10);
    }
    let payload = serde_json::json!({
        "waits": [wait],
        "probes": [{
            "provider": "claude", "route": "first",
            "answered_at": "2026-11-01T00:00:31Z"
        }]
    });
    if let Some(finding) = instance_satisfies_row(row, &payload) {
        return LoadProbe::SchemaMismatch(finding);
    }
    let event = envelope(brokkr_core::EventType::EffectFailed, payload, 1);
    match brokkr_core::provider_waits(&event) {
        Ok(Some(waits))
            if waits.len() == 1 && waits[0].rounds == 2 && waits[0].held.is_some() == held =>
        {
            LoadProbe::Admitted
        }
        _ => LoadProbe::Refused,
    }
}

fn probe_park_cause(row: &Row) -> LoadProbe {
    let cause = serde_json::json!({
        "kind": "infrastructure",
        "retryable": false,
        "detail": "the attempt ended indeterminate"
    });
    if let Some(finding) = instance_satisfies_row(row, &cause) {
        return LoadProbe::SchemaMismatch(finding);
    }
    let event = envelope(
        brokkr_core::EventType::RunParked,
        serde_json::json!({"reason": "parked", "cause": cause}),
        1,
    );
    match brokkr_core::ParkCause::read(&event) {
        Ok(Some(brokkr_core::ParkCause::Infrastructure {
            retryable: false,
            detail,
        })) if detail == "the attempt ended indeterminate" => LoadProbe::Admitted,
        _ => LoadProbe::Refused,
    }
}

fn probe_usage(row: &Row) -> LoadProbe {
    let measures = serde_json::json!({
        "peak_memory_bytes": 4096, "mean_memory_bytes": 2048,
        "peak_load_millicores": 1500, "mean_load_millicores": 700,
        "cpu_ms": 1400, "wall_ms": 2000
    });
    let usage = serde_json::json!({"usage": {"members": {"a": measures, "b": measures}}});
    if let Some(finding) = instance_satisfies_row(row, &usage) {
        return LoadProbe::SchemaMismatch(finding);
    }
    let mut ending = usage;
    ending["effect_id"] = "e".into();
    ending["attempt_id"] = "a".into();
    ending["error"] = "x".into();
    let run = vec![
        envelope(
            brokkr_core::EventType::RunStarted,
            serde_json::json!({"feature": "f", "manifest": {"bundle_name": "self"}}),
            1,
        ),
        envelope(
            brokkr_core::EventType::PhaseEntered,
            serde_json::json!({"phase": "implement"}),
            2,
        ),
        envelope(brokkr_core::EventType::EffectFailed, ending, 3),
    ];
    let rows = brokkr_view::recipe_usage(&[run], None);
    if rows.len() == 1 && (rows[0].measured, rows[0].unmeasured) == (2, 0) {
        LoadProbe::Admitted
    } else {
        LoadProbe::Refused
    }
}

fn probe_archive(row: &Row) -> LoadProbe {
    let instance = serde_json::json!({
        "format": "brokkr.evidence-archive.v1",
        "root": "/evidence/root",
        "engine": "0.13.1",
        "archived_at": "2026-11-08T00:00:00Z",
        "artifacts": [{"sha256": "a".repeat(64), "bytes": 3}],
        "total_bytes": 3
    });
    if let Some(finding) = instance_satisfies_row(row, &instance) {
        return LoadProbe::SchemaMismatch(finding);
    }
    let bytes = serde_json::to_vec(&instance).unwrap();
    if brokkr_runtime::engine::evidence::read_archive(&bytes).is_ok() {
        LoadProbe::Admitted
    } else {
        LoadProbe::Refused
    }
}

fn probe_repair(row: &Row) -> LoadProbe {
    let args = serde_json::json!({
        "first_seq": 4,
        "last_seq": 4,
        "terminal_seq": 3,
        "event_types": ["effect/succeeded"],
        "reason": "the tail is evidence"
    });
    if let Some(finding) = instance_satisfies_row(row, &args) {
        return LoadProbe::SchemaMismatch(finding);
    }
    let events = [
        envelope(
            brokkr_core::EventType::RunStarted,
            serde_json::json!({"feature": "f", "manifest": {}}),
            1,
        ),
        envelope(
            brokkr_core::EventType::PhaseEntered,
            serde_json::json!({"phase": "work"}),
            2,
        ),
        envelope(
            brokkr_core::EventType::RunStopped,
            serde_json::json!({"reason": "concluded"}),
            3,
        ),
        envelope(
            brokkr_core::EventType::EffectSucceeded,
            serde_json::json!({"effect_id": "e", "result": {}}),
            4,
        ),
        envelope(
            brokkr_core::EventType::OperatorCommanded,
            serde_json::json!({
                "command": brokkr_core::fold::REPAIR,
                "operator": "operator",
                "args": args
            }),
            5,
        ),
    ];
    match brokkr_core::fold::fold(&events) {
        Ok(state) if state.late_tail.as_ref().map(|tail| tail.last_seq) == Some(4) => {
            LoadProbe::Admitted
        }
        _ => LoadProbe::Refused,
    }
}

fn probe_manifest_v14(row: &Row) -> LoadProbe {
    let manifest = serde_json::json!({
        "engine": "0.12.0",
        "event_schema": 1,
        "database_schema": 1,
        "driver_protocol": 1,
        "bundle_name": "self",
        "files": {},
        "capabilities": {
            "realm": brokkr_runtime::capabilities::UNMAPPED,
            "grants": {},
            "definitions": {},
            "dialects": {},
            "sites": {}
        },
        "queue_entry": {"entry": 1, "claim": 2}
    });
    if let Some(finding) = instance_satisfies_row(row, &manifest) {
        return LoadProbe::SchemaMismatch(finding);
    }
    match brokkr_core::dispatch::bundle_manifest_from_run(&manifest) {
        Ok(loaded) if loaded.get("queue_entry").is_none() => LoadProbe::Admitted,
        _ => LoadProbe::Refused,
    }
}

fn probe_closings(row: &Row) -> LoadProbe {
    let args = serde_json::json!({
        "findings": [1],
        "by": {"realm": null, "run_id": "run", "seq": 1},
        "reason": "the finding is closed"
    });
    if let Some(finding) = instance_satisfies_row(row, &args) {
        return LoadProbe::SchemaMismatch(finding);
    }
    let event = envelope(
        brokkr_core::EventType::OperatorCommanded,
        serde_json::json!({
            "command": brokkr_core::residual::SUPERSEDE,
            "operator": "operator",
            "args": args
        }),
        1,
    );
    if brokkr_core::residual::closings(&[event]).len() == 1 {
        LoadProbe::Admitted
    } else {
        LoadProbe::Refused
    }
}

fn probe_public_load(row: &Row, item: &str) -> LoadProbe {
    match item {
        "brokkr_core::policy::Machine::from_table" => {
            let bytes = std::fs::read(workspace().join("policy/phase-machine.json")).unwrap();
            let table: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            if let Some(finding) = instance_satisfies_row(row, &table) {
                return LoadProbe::SchemaMismatch(finding);
            }
            if brokkr_core::policy::Machine::from_table(&table).is_ok() {
                LoadProbe::Admitted
            } else {
                LoadProbe::Refused
            }
        }
        "brokkr_core::envelope::verify_chain" => {
            let event = envelope(
                brokkr_core::EventType::RunStarted,
                serde_json::json!({"feature": "f", "manifest": {}}),
                1,
            );
            let instance = serde_json::to_value(&event).expect("the envelope is JSON");
            if let Some(finding) = instance_satisfies_row(row, &instance) {
                return LoadProbe::SchemaMismatch(finding);
            }
            if brokkr_core::envelope::verify_chain(&[event]).is_ok() {
                LoadProbe::Admitted
            } else {
                LoadProbe::Refused
            }
        }
        "brokkr_core::dispatch::bundle_manifest_from_run" => probe_manifest_v14(row),
        "brokkr_core::residual::closings" => probe_closings(row),
        "brokkr_core::fold::fold" => probe_repair(row),
        "brokkr_core::seat::boundary_entries" => {
            let payload = serde_json::json!({
                "boundary": [{"member": "m", "boundary": "namespace", "gate": false}]
            });
            if let Some(finding) = instance_satisfies_row(row, &payload) {
                return LoadProbe::SchemaMismatch(finding);
            }
            if brokkr_core::seat::boundary_entries(&payload).len() == 1 {
                LoadProbe::Admitted
            } else {
                LoadProbe::Refused
            }
        }
        "brokkr_core::provider_waits" => probe_provider_waits(row),
        "brokkr_core::ParkCause::read" => probe_park_cause(row),
        "brokkr_view::recipe_usage" => probe_usage(row),
        "brokkr_runtime::engine::evidence::read_archive" => probe_archive(row),
        "brokkr_core::replay::ReplayBasis::read" => probe_replay_basis(row),
        "brokkr_core::gate_read::GateReadRecord::read" => probe_gate_read_record(row),
        other => panic!("{other} is not a public loader this check knows"),
    }
}

/// Drive the public loader a `load` row names with an instance of the row's
/// version. Active rows must load; retired rows must be refused (decision
/// 0082 ruling 3).
fn drive_load(row: &Row, item: &str) -> Vec<String> {
    let retired = matches!(State::parse(&row.state), Some(State::Retired(_)));
    match (retired, probe_public_load(row, item)) {
        (_, LoadProbe::SchemaMismatch(finding)) => vec![finding],
        (false, LoadProbe::Admitted) | (true, LoadProbe::Refused) => Vec::new(),
        (false, LoadProbe::Refused) => vec![format!(
            "{GUIDE}:{}: {}: the loader refused active version '{}'",
            row.line, row.file, row.version
        )],
        (true, LoadProbe::Admitted) => vec![format!(
            "{GUIDE}:{}: {}: the loader still admits retired version '{}'",
            row.line, row.file, row.version
        )],
    }
}

/// The workspace's engine line minor, from `Cargo.toml`, as data.
pub(super) fn workspace_minor() -> u64 {
    let text = std::fs::read_to_string(workspace().join("Cargo.toml")).unwrap();
    text.lines()
        .find_map(|line| {
            let rest = line.strip_prefix("version = \"0.")?;
            let minor = rest.split('.').next()?;
            minor.parse().ok()
        })
        .expect("Cargo.toml carries the workspace version")
}

/// A dispatch row's `Last written` line is the line its variant dispatches
/// for, and the next line it does not; v2's `never` is selected by no line.
fn bind_dispatch(row: &Row, number: u16, findings: &mut Vec<String>) {
    let Some(variant) = seat_variant(number) else {
        findings.push(format!(
            "{GUIDE}:{}: {}: no seat-record variant names this row",
            row.line, row.file
        ));
        return;
    };
    let workspace = workspace_minor();
    match LastWritten::parse(&row.last_written) {
        Some(LastWritten::Line(line)) => {
            let written = format!("{line}.0");
            if brokkr_store::SeatRecordVersion::of_engine(&written) != variant {
                findings.push(format!(
                    "{GUIDE}:{}: {}: of_engine dispatches {written} to another version",
                    row.line, row.file
                ));
            }
            let next = minor(&line) + 1;
            if next <= workspace
                && brokkr_store::SeatRecordVersion::of_engine(&format!("0.{next}.0")) == variant
            {
                findings.push(format!(
                    "{GUIDE}:{}: {}: of_engine still dispatches 0.{next} to this version, so its Last written is not its last line",
                    row.line, row.file
                ));
            }
        }
        Some(LastWritten::Never) => {
            for line in 0..=workspace {
                let engine = format!("0.{line}.0");
                if brokkr_store::SeatRecordVersion::of_engine(&engine) == variant {
                    findings.push(format!(
                        "{GUIDE}:{}: {}: of_engine dispatches {engine} to a version its row says was never written",
                        row.line, row.file
                    ));
                }
            }
        }
        _ => findings.push(format!(
            "{GUIDE}:{}: {}: a dispatch row states an engine line or never",
            row.line, row.file
        )),
    }
}

/// The `set` rows of one family equal its public array, both ways.
fn bind_set(rows: &[Row]) -> Vec<String> {
    let mut findings = Vec::new();
    let families: BTreeSet<&str> = rows
        .iter()
        .filter(|row| matches!(Reader::parse(&row.reader), Some(Reader::Set(_))))
        .map(Row::family)
        .collect();
    for family in families {
        let members: Vec<&Row> = rows
            .iter()
            .filter(|row| row.family() == family)
            .filter(|row| {
                matches!(
                    State::parse(&row.state),
                    Some(State::Current | State::Reader)
                )
            })
            .collect();
        let items: BTreeSet<String> = members
            .iter()
            .filter_map(|row| match Reader::parse(&row.reader) {
                Some(Reader::Set(item)) => Some(item),
                _ => None,
            })
            .collect();
        if items.len() != 1 {
            findings.push(format!(
                "{GUIDE}: {family}: its rows name {} set sources",
                items.len()
            ));
            continue;
        }
        let labels = set_labels(&items.into_iter().next().expect("one item"));
        let listed: BTreeSet<&str> = members.iter().map(|row| row.version.as_str()).collect();
        let array: BTreeSet<&str> = labels.iter().copied().collect();
        for missing in listed.difference(&array) {
            let row = members
                .iter()
                .find(|row| row.version == *missing)
                .expect("a listed row");
            findings.push(format!(
                "{GUIDE}:{}: {}: the reader array does not admit '{}'",
                row.line, row.file, missing
            ));
        }
        for extra in array.difference(&listed) {
            findings.push(format!(
                "{GUIDE}: {family}: the reader array admits '{extra}', which has no current or reader row"
            ));
        }
    }
    findings
}

fn check_reader_row(row: &Row, private: &BTreeMap<&str, &str>, findings: &mut Vec<String>) {
    let Some(reader) = Reader::parse(&row.reader) else {
        return;
    };
    let retired = matches!(State::parse(&row.state), Some(State::Retired(_)));
    match reader {
        Reader::None => {
            if let Some(finding) = readerless_finding(row) {
                findings.push(finding);
            }
        }
        Reader::Set(_) => {}
        Reader::Dispatch(item) => {
            let contract = dispatched_contract(&item, row.number());
            if contract != Some(row.file.as_str()) {
                findings.push(format!(
                    "{GUIDE}:{}: {}: the dispatch source names {contract:?}",
                    row.line, row.file
                ));
            }
            if matches!(
                State::parse(&row.state),
                Some(State::Reader | State::Retired(_))
            ) {
                bind_dispatch(row, row.number(), findings);
            }
        }
        Reader::Label(item) => {
            let actual = label_value(&item);
            if retired && actual == row.version {
                findings.push(format!(
                    "{GUIDE}:{}: {}: the label still admits retired version '{}'",
                    row.line, row.file, row.version
                ));
            } else if !retired && actual != row.version {
                findings.push(format!(
                    "{GUIDE}:{}: {}: the label reads '{actual}'",
                    row.line, row.file
                ));
            }
        }
        Reader::Load(item) => {
            if let Some(expected) = private.get(row.file.as_str()) {
                if *expected != format!("load {item}") {
                    findings.push(format!(
                        "{GUIDE}:{}: {}: the private reader is not the one this check names",
                        row.line, row.file
                    ));
                }
            } else {
                findings.extend(drive_load(row, &item));
            }
        }
        Reader::Schema(item) => {
            if private.get(row.file.as_str()) != Some(&format!("schema {item}").as_str()) {
                findings.push(format!(
                    "{GUIDE}:{}: {}: a schema source must be private and checked in its crate",
                    row.line, row.file
                ));
            }
        }
    }
}

#[test]
fn every_reader_cell_drives_the_source_its_kind_names() {
    let rows = rows();
    let private: BTreeMap<&str, &str> = PRIVATE.into_iter().collect();
    let mut findings = bind_set(&rows);
    for row in &rows {
        check_reader_row(row, &private, &mut findings);
    }
    assert_eq!(findings, Vec::<String>::new(), "a reader does not bind");
}

/// Removal control for decision 0082 ruling 3: a `retired` load or label row
/// fails when the live loader or constant still admits its version.
#[test]
fn retired_load_and_label_rows_refuse_when_reader_still_admits() {
    let private: BTreeMap<&str, &str> = PRIVATE.into_iter().collect();
    let all = rows();
    for (file, expected_fragment) in [
        (
            "contracts/provider-wait.v1.schema.json",
            "the loader still admits retired version 'provider-wait/v1'",
        ),
        (
            FILELESS,
            "the loader still admits retired version 'forge.phase-machine/v1'",
        ),
        (
            "contracts/driver-protocol.v1.schema.json",
            "the label still admits retired version 'forge-driver/v1'",
        ),
    ] {
        let mut planted = all
            .iter()
            .find(|r| r.file == file)
            .expect("row exists")
            .clone();
        planted.state = "retired (0.20)".to_string();
        let mut findings = Vec::new();
        check_reader_row(&planted, &private, &mut findings);
        assert_eq!(
            findings,
            vec![format!(
                "{GUIDE}:{}: {}: {expected_fragment}",
                planted.line, planted.file
            )]
        );
    }
}

/// Ruling 4: the reader-less rows are exactly the two additive payload
/// extensions the fold never reads. [`NO_LOADER`] is closed both ways: a
/// third current or reader row that names no loader refuses through
/// [`readerless_finding`], and a listed file with no such row refuses here.
#[test]
fn the_reader_less_rows_are_the_fold_unread_extensions() {
    let rows = rows();
    let mut seen = BTreeSet::new();
    let mut findings = Vec::new();
    for row in &rows {
        if let Some(finding) = readerless_finding(row) {
            findings.push(finding);
        }
        if Reader::parse(&row.reader) == Some(Reader::None)
            && matches!(
                State::parse(&row.state),
                Some(State::Current | State::Reader)
            )
            && NO_LOADER.contains(&row.file.as_str())
        {
            seen.insert(row.file.clone());
        }
    }
    for file in NO_LOADER {
        if !seen.contains(file) {
            findings.push(format!(
                "{GUIDE}: {file}: the reader-less list names no current row"
            ));
        }
    }
    assert_eq!(findings, Vec::<String>::new(), "the reader-less rows moved");
}

#[test]
fn every_writer_path_exists() {
    let mut findings = Vec::new();
    for row in rows() {
        let path = match Writer::parse(&row.writer) {
            Some(Writer::Engine(path) | Writer::Shipped(path)) => path,
            _ => continue,
        };
        if !workspace().join(&path).exists() {
            findings.push(format!(
                "{GUIDE}:{}: {}: the writer path '{path}' does not exist",
                row.line, row.file
            ));
        }
    }
    assert_eq!(findings, Vec::<String>::new(), "a writer path is missing");
}

#[test]
fn the_file_less_row_is_ruling_five_and_loads_the_frozen_table() {
    let row = rows()
        .into_iter()
        .find(|row| row.file == FILELESS)
        .expect("the file-less row");
    assert_eq!(row.version, brokkr_core::policy::TABLE_SCHEMA_V1);
    assert_eq!(Class::parse(&row.class), Some(Class::Input));
    assert_eq!(Writer::parse(&row.writer), Some(Writer::None));
    assert_eq!(
        Reader::parse(&row.reader),
        Some(Reader::Load(
            "brokkr_core::policy::Machine::from_table".into()
        ))
    );
    assert_eq!(State::parse(&row.state), Some(State::Reader));
    assert_eq!(
        LastWritten::parse(&row.last_written),
        Some(LastWritten::Empty)
    );
    assert_eq!(
        ReaderUntil::parse(&row.reader_until),
        Some(ReaderUntil::Decision)
    );
    assert_eq!(
        drive_load(&row, "brokkr_core::policy::Machine::from_table"),
        Vec::<String>::new()
    );
}

/// Decision 0082 ruling 5 + #361: while `policy/phase-machine.json` is the
/// sole frozen `forge.phase-machine/v1` instance (bound above), every shipped
/// recipe policy table under `recipes/*/policy.json` (including
/// `recipes/preflight`) declares `forge.phase-machine/v2` and loads cleanly.
#[test]
fn every_shipped_recipe_policy_declares_v2_and_loads() {
    let root = workspace();
    let mut checked = BTreeSet::new();
    for entry in std::fs::read_dir(root.join("recipes")).unwrap() {
        let dir = entry.unwrap().path();
        if !dir.join("bundle.json").is_file() {
            continue;
        }
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        let policy_path = dir.join("policy.json");
        if policy_path.is_file() {
            let raw = std::fs::read_to_string(&policy_path).unwrap();
            let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(
                value["schema"].as_str(),
                Some(brokkr_core::policy::TABLE_SCHEMA_V2),
                "recipes/{name}/policy.json must declare forge.phase-machine/v2"
            );
        }
        let resolved = brokkr_runtime::bundle::compose::resolve(&dir)
            .unwrap_or_else(|err| panic!("recipes/{name} failed to compose: {err}"));
        assert_eq!(
            resolved.table["schema"].as_str(),
            Some(brokkr_core::policy::TABLE_SCHEMA_V2),
            "composed policy for recipes/{name} must declare forge.phase-machine/v2"
        );
        brokkr_core::policy::Machine::from_table(&resolved.table)
            .unwrap_or_else(|err| panic!("composed recipes/{name} policy failed to load: {err}"));
        checked.insert(name);
    }
    assert!(
        checked.contains("preflight") && checked.contains("fast") && checked.contains("triage"),
        "expected shipped recipe policy tables to be checked, got {checked:?}"
    );
}

#[test]
fn the_private_rows_are_exactly_the_ones_their_crates_check() {
    let rows = rows();
    let mut seen = BTreeSet::new();
    for row in &rows {
        if let Some((file, reader)) = PRIVATE.into_iter().find(|(file, _)| *file == row.file) {
            assert_eq!(
                row.reader, reader,
                "{GUIDE}:{}: {}: the private reader moved",
                row.line, row.file
            );
            seen.insert(file);
        }
    }
    assert_eq!(
        seen.len(),
        PRIVATE.len(),
        "a private reader has no row in the table"
    );
}

fn work_order_schema(root: &Path) -> Value {
    let schema = std::fs::read_to_string(root.join("contracts/work-order.v1.schema.json")).unwrap();
    serde_json::from_str(&schema).unwrap()
}

fn work_order_validator(schema: &Value) -> jsonschema::Validator {
    jsonschema::draft7::options()
        .should_validate_formats(true)
        .build(schema)
        .unwrap()
}

fn work_order_trackers(root: &Path) -> Trackers {
    let definitions: Vec<String> = std::fs::read_dir(root.join("crates/brokkr-cli/trackers"))
        .unwrap()
        .map(|file| std::fs::read_to_string(file.unwrap().path()).unwrap())
        .collect();
    Trackers::from_definitions(definitions.iter().map(String::as_str)).unwrap()
}

fn work_order_header(document: &str) -> Value {
    let json = document
        .lines()
        .skip_while(|line| *line != "```json")
        .skip(1)
        .take_while(|line| *line != "```")
        .collect::<Vec<_>>()
        .join("\n");
    serde_json::from_str(&json).unwrap_or_else(|error| panic!("{error} in {document}"))
}

const WORK_ORDER_DRAFT: &str = include_str!("../../../fixtures/work-order/draft.md");

fn check_work_order_header(
    validator: &jsonschema::Validator,
    trackers: &Trackers,
    header: &Value,
    expected: (bool, bool),
) {
    let (_, body) = WORK_ORDER_DRAFT.split_once("\n```\n").unwrap();
    let document = format!("```json\n{header}\n```\n{body}");
    let schema_accepts = validator.is_valid(header);
    let reader_accepts = WorkOrder::parse(&document, trackers).is_ok();
    assert_eq!((schema_accepts, reader_accepts), expected, "{header}");
}

#[test]
fn work_order_fixtures_agree_with_the_header_schema() {
    let root = workspace();
    let validator = work_order_validator(&work_order_schema(&root));
    let trackers = work_order_trackers(&root);

    // These headers are valid. The document reader also checks its
    // framing, ruling positions, and its realm's tracker vocabulary.
    let mut context_refusals = BTreeSet::from([
        "bad-acceptance.md",
        "before-header.md",
        "empty-acceptance.md",
        "empty-intent.md",
        "lone-carriage-return.md",
        "missing-acceptance.md",
        "missing-intent.md",
        "missing-ruling.md",
        "other-section.md",
        "repeated-acceptance.md",
        "repeated-intent.md",
        "unclosed-header.md",
        "unknown-tracker.md",
    ]);
    let mut admitted = BTreeSet::new();
    for file in std::fs::read_dir(root.join("fixtures/work-order")).unwrap() {
        let file = file.unwrap();
        let name = file.file_name().into_string().unwrap();
        let document = std::fs::read_to_string(file.path()).unwrap();
        let header = work_order_header(&document);
        let contextual = context_refusals.remove(name.as_str());
        let accepted = WorkOrder::parse(&document, &trackers).is_ok();
        assert_eq!(
            validator.is_valid(&header),
            accepted || contextual,
            "{name}"
        );
        if accepted {
            admitted.insert(name);
        }
    }
    assert_eq!(context_refusals, BTreeSet::new());
    assert_eq!(
        admitted,
        BTreeSet::from([
            "complete.md".into(),
            "draft.md".into(),
            "noncanonical.md".into()
        ])
    );
}

#[test]
fn work_order_links_agree_with_the_header_schema() {
    let root = workspace();
    let validator = work_order_validator(&work_order_schema(&root));
    let trackers = work_order_trackers(&root);
    let mut header = work_order_header(WORK_ORDER_DRAFT);
    for (link, syntax, tracked) in [
        ("https://github.com/a<b>", false, false),
        ("https://github.com/x\"quoted", false, false),
        ("https://github.com/ü", false, false),
        ("https://github.com/%zz", false, false),
        ("https://github.com/%1", false, false),
        ("https://github.com/a{b}|^`", false, false),
        ("https://github.com/a#b#c", false, false),
        ("https://github.com/a[0]", false, false),
        ("https://github.com/space here", false, false),
        ("https://github.com/#trailing\n", false, false),
        ("https://github.com:65536/x", false, false),
        ("https://github.com:99999/x", false, false),
        ("https://github.com:+1/x", false, false),
        ("https://github.com", true, true),
        ("https://github.com:0/x", true, true),
        ("https://github.com:65535/x", true, true),
        ("https://github.com:0008443/x", true, true),
        ("https://github.com:/x", true, true),
        ("hTTps://github.com/a%3Cb?x=!$&'()*+,;=:#y%23z", true, true),
        ("https://%67ithub.com/x", true, true),
        ("https://name:secret@github.com/x", false, false),
        ("https://github.com/a@b", true, true),
        ("https://a@b@github.com/x", false, false),
        ("https://na%zzme@github.com/x", false, false),
        ("https://:443/x", false, false),
        ("https://name@:443/x", false, false),
        ("https://%FF/x", true, false),
        ("https://[::1]:443/x", true, false),
        ("https://[::1/x", false, false),
        ("https://[1234]/x", false, false),
        ("https://[::1]extra/x", false, false),
        ("https://[v1.x]/x", false, false),
        ("javascript:alert(1)", false, false),
        ("data:text/plain,hello", false, false),
        ("file:///etc/hosts", false, false),
        ("http://github.com/x", false, false),
    ] {
        header["references"] = json!([{"tracker": "github", "item": "T-1", "link": link}]);
        check_work_order_header(&validator, &trackers, &header, (syntax, tracked));
        header["references"] = json!([]);
        header["rulings"] =
            json!([{"words": "Use one order.", "date": "2024-02-29", "cite": link}]);
        check_work_order_header(&validator, &trackers, &header, (syntax, syntax));
        header["rulings"] = json!([]);
    }
}

#[test]
fn work_order_titles_agree_with_the_header_schema() {
    let root = workspace();
    let validator = work_order_validator(&work_order_schema(&root));
    let trackers = work_order_trackers(&root);
    let mut header = work_order_header(WORK_ORDER_DRAFT);
    for title in [
        "",
        " \t",
        "\u{85}",
        "\u{a0}",
        "\u{1680}",
        "\u{2000}",
        "\u{200a}",
        "\u{2028}",
        "\u{2029}",
        "\u{202f}",
        "\u{205f}",
        "\u{3000}",
        "Two\r lines",
        "Two\nlines",
    ] {
        header["title"] = json!(title);
        check_work_order_header(&validator, &trackers, &header, (false, false));
    }
    for title in ["\u{feff}", "\u{200b}", " \u{85}Order\u{a0} "] {
        header["title"] = json!(title);
        check_work_order_header(&validator, &trackers, &header, (true, true));
    }
}

#[test]
fn work_order_vocabularies_agree_with_the_header_schema() {
    use WorkOrderState::*;

    let root = workspace();
    let schema = work_order_schema(&root);
    let validator = work_order_validator(&schema);
    let trackers = work_order_trackers(&root);
    let mut header = work_order_header(WORK_ORDER_DRAFT);
    let states = [
        Proposed,
        Ruled,
        Queued,
        InProgress,
        Shipped,
        Merged,
        Withdrawn,
        Superseded,
        DeliveredElsewhere,
    ];
    for state in states {
        header["state"] = json!(state);
        check_work_order_header(&validator, &trackers, &header, (true, true));
    }
    let state_enum = &schema["properties"]["state"]["enum"];
    assert_eq!(state_enum.as_array().unwrap().len(), states.len());

    let endings = Ending::ALL
        .into_iter()
        .filter(|ending| *ending != Ending::Unclassified)
        .map(Ending::word);
    let conditions = ["completed", "ended", "merged"].into_iter().chain(endings);
    for condition in conditions.clone() {
        header["edges"] = json!([{"awaits": "WO-1", "condition": condition}]);
        check_work_order_header(&validator, &trackers, &header, (true, true));
    }
    let condition_enum = &schema["properties"]["edges"]["items"]["properties"]["condition"]["enum"];
    assert_eq!(condition_enum.as_array().unwrap().len(), conditions.count());
}

fn probe_replay_basis(row: &Row) -> LoadProbe {
    let payload = serde_json::json!({
        "replay": {
            "basis": "deduplicated_replay",
            "declaration": "deduplicates",
            "idempotency_key": "run-1:3",
            "delivering_attempt_id": "att-1",
            "received": { "status": "indeterminate", "reason": "deadline killed" }
        }
    });
    if let Some(finding) = instance_satisfies_row(row, &payload) {
        return LoadProbe::SchemaMismatch(finding);
    }
    match brokkr_core::replay::ReplayBasis::read(&payload) {
        Ok(Some(_)) => LoadProbe::Admitted,
        _ => LoadProbe::Refused,
    }
}

fn probe_gate_read_record(row: &Row) -> LoadProbe {
    let payload = serde_json::json!({
        "gate_read": {
            "mode": "delta",
            "since_head": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "current_head": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "changed_files": ["src/lib.rs"],
            "changed_files_total": 1,
            "standing_findings": [{
                "site": "1111111111111111111111111111111111111111111111111111111111111111",
                "id": "f1"
            }]
        }
    });
    if let Some(finding) = instance_satisfies_row(row, &payload) {
        return LoadProbe::SchemaMismatch(finding);
    }
    match brokkr_core::gate_read::GateReadRecord::read(&payload) {
        Ok(Some(_)) => LoadProbe::Admitted,
        _ => LoadProbe::Refused,
    }
}
