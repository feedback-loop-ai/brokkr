//! Decision 0082 ruling 3: journal reader windows, deadline computation,
//! extension and retirement decision headers, doctor warning checks, and
//! retirement bounds.
//!
//! Every journal `reader` or `retired` row's deadline is computed from its
//! `Last written` line plus [`WINDOW`] minor lines (or [`LANDING_LINE`] where
//! that is later). A `Reader until` cell shorter or longer than that deadline
//! refuses unless an accepted, unsuperseded decision carries an exact
//! `Extends the reader of: contracts/<file> to <0.N>` header line. An input
//! row retires only under an accepted, unsuperseded decision carrying an exact
//! `Retires the reader of: contracts/<file> in <0.N>, warned from <0.M>` line
//! with `0.M` earlier than `0.N`, and from `0.M` onward `brokkr doctor` must
//! emit the retirement warning naming the label to move to.

use thiserror::Error;

use crate::decisions_index::{header, Decision, Ledger, Pointer, Status, DECISIONS};

use super::{
    engine_line, instance_satisfies_row, minor, rows, workspace, workspace_minor, Class,
    LastWritten, Reader, ReaderUntil, Row, State, GUIDE,
};

/// Decision 0082 Ruled item 1: older journal readers are kept for 3 engine
/// minor lines after the last line that wrote them.
const WINDOW: u64 = 3;

/// The engine minor line (`0.17`) in which ruling 3's window check lands.
/// Rows already past `Last written + WINDOW` carry `0.17` as their deadline so
/// the first release after landing (`0.18`) retires them (or extends them).
const LANDING_LINE: u64 = 17;

/// Closed list of `Last written` cells for journal `reader` or `retired` rows
/// whose loader does not dispatch by engine line (decision 0082 ruling 3).
/// Entries stay when their row retires.
const JOURNAL_LAST_WRITTEN: [(&str, &str); 5] = [
    // The last v1 writer at fc42a5552b has Cargo.toml 0.20.0 (decision 0186).
    ("contracts/effect-boundary.v1.schema.json", "0.20"),
    // Superseded by `brokkr.dialect/v2` in `7e129dadf8` (`Cargo.toml` 0.8.0).
    ("contracts/dialect.v1.schema.json", "0.8"),
    // Superseded by `brokkr.dialect/v3` in `5bc8cf305a` (`Cargo.toml` 0.10.0).
    ("contracts/dialect.v2.schema.json", "0.10"),
    // Superseded by `provider-wait/v2` in `db77b7347e` (`Cargo.toml` 0.16.1, shipped in 0.17.0).
    ("contracts/provider-wait.v1.schema.json", "0.16"),
    // Gate-read v1 was written by Slice 1 (#1656, Cargo.toml 0.18.0).
    ("contracts/gate-read.v1.schema.json", "0.18"),
];

const EXTENDS_PREFIX: &str = "Extends the reader of:";
const RETIRES_PREFIX: &str = "Retires the reader of:";

struct ExtendsLine {
    line: usize,
    file: String,
    until: String,
}

enum ParsedExtends {
    Valid(ExtendsLine),
    Malformed { line: usize, text: String },
}

struct RetiresLine {
    line: usize,
    file: String,
    in_line: String,
    warned_from: String,
}

enum ParsedRetires {
    Valid(RetiresLine),
    Malformed { line: usize, text: String },
}

/// Typed refusal for decision 0082 ruling 3's authority checks (decision 0071
/// ruling 8).
#[derive(Debug, PartialEq, Eq, Error)]
enum WindowRefusal {
    #[error("decision {number:04} is not in the ledger")]
    DecisionAbsent { number: u16 },
    #[error("decision {number:04} reads '{status}', not accepted")]
    DecisionNotAccepted { number: u16, status: &'static str },
    #[error("decision {number:04} has unreadable status '{status}'")]
    DecisionStatusUnreadable { number: u16, status: String },
    #[error("decision {number:04} is superseded")]
    DecisionSuperseded { number: u16 },
    #[error("decision {number:04} carries no `Extends the reader of: {file} to {until}` line")]
    MissingExtensionHeader {
        number: u16,
        file: String,
        until: String,
    },
    #[error(
        "decision {number:04} carries no `Retires the reader of: {file} in {in_line}, warned from <0.M>` line"
    )]
    MissingRetirementHeader {
        number: u16,
        file: String,
        in_line: String,
    },
    #[error("decision {number:04} warns from {warned_from}, which is not earlier than {in_line}")]
    WarningNotEarlier {
        number: u16,
        warned_from: String,
        in_line: String,
    },
    #[error(
        "decision {number:04} carries duplicate `Retires the reader of: {file} in {in_line}` lines"
    )]
    DuplicateRetirementHeader {
        number: u16,
        file: String,
        in_line: String,
    },
}

/// Typed error when driving `brokkr doctor` for an input family scheduled to
/// retire.
#[derive(Debug, PartialEq, Eq, Error)]
enum DoctorDriveError {
    #[error("{0}")]
    SchemaMismatch(String),
    #[error("no doctor retirement-warning driver for input family '{0}'")]
    UnsupportedFamily(String),
}

fn extends_lines(decision: &Decision) -> Vec<ParsedExtends> {
    header(&decision.text)
        .zip(1..)
        .filter_map(|(line, at)| {
            if !line.starts_with(EXTENDS_PREFIX) {
                return None;
            }
            let parsed = line
                .strip_prefix("Extends the reader of: ")
                .and_then(|rest| rest.split_once(" to "))
                .filter(|(file, until)| file.starts_with("contracts/") && engine_line(until))
                .map(|(file, until)| {
                    ParsedExtends::Valid(ExtendsLine {
                        line: at,
                        file: file.to_string(),
                        until: until.to_string(),
                    })
                })
                .unwrap_or_else(|| ParsedExtends::Malformed {
                    line: at,
                    text: line.to_string(),
                });
            Some(parsed)
        })
        .collect()
}

fn retires_lines(decision: &Decision) -> Vec<ParsedRetires> {
    header(&decision.text)
        .zip(1..)
        .filter_map(|(line, at)| {
            if !line.starts_with(RETIRES_PREFIX) {
                return None;
            }
            let parsed = line
                .strip_prefix("Retires the reader of: ")
                .and_then(|rest| rest.split_once(" in "))
                .and_then(|(file, after_in)| {
                    let (in_line, warned_from) = after_in.split_once(", warned from ")?;
                    let valid = file.starts_with("contracts/")
                        && engine_line(in_line)
                        && engine_line(warned_from);
                    valid.then(|| {
                        ParsedRetires::Valid(RetiresLine {
                            line: at,
                            file: file.to_string(),
                            in_line: in_line.to_string(),
                            warned_from: warned_from.to_string(),
                        })
                    })
                })
                .unwrap_or_else(|| ParsedRetires::Malformed {
                    line: at,
                    text: line.to_string(),
                });
            Some(parsed)
        })
        .collect()
}

fn active_accepted(ledger: &Ledger, number: u16) -> Result<&Decision, WindowRefusal> {
    let Some(decision) = ledger.decision(number) else {
        return Err(WindowRefusal::DecisionAbsent { number });
    };
    match Status::parse(&decision.status) {
        Some(Status::Accepted) => {}
        Some(other) => {
            return Err(WindowRefusal::DecisionNotAccepted {
                number,
                status: other.word(),
            });
        }
        None => {
            return Err(WindowRefusal::DecisionStatusUnreadable {
                number,
                status: decision.status.clone(),
            });
        }
    }
    if decision.pointers.contains_key(&Pointer::SupersededBy)
        || decision.pointers.contains_key(&Pointer::SupersededInPartBy)
    {
        return Err(WindowRefusal::DecisionSuperseded { number });
    }
    Ok(decision)
}

fn verify_extension(
    ledger: &Ledger,
    number: u16,
    file: &str,
    until: &str,
) -> Result<(), WindowRefusal> {
    let decision = active_accepted(ledger, number)?;
    let matched = extends_lines(decision).iter().any(|parsed| {
        matches!(
            parsed,
            ParsedExtends::Valid(entry) if entry.file == file && entry.until == until
        )
    });
    if !matched {
        return Err(WindowRefusal::MissingExtensionHeader {
            number,
            file: file.to_string(),
            until: until.to_string(),
        });
    }
    Ok(())
}

fn verify_retirement(
    ledger: &Ledger,
    number: u16,
    file: &str,
    in_line: &str,
) -> Result<u64, WindowRefusal> {
    let decision = active_accepted(ledger, number)?;
    let matches: Vec<RetiresLine> = retires_lines(decision)
        .into_iter()
        .filter_map(|parsed| match parsed {
            ParsedRetires::Valid(entry) if entry.file == file && entry.in_line == in_line => {
                Some(entry)
            }
            _ => None,
        })
        .collect();
    for entry in &matches {
        if minor(&entry.warned_from) >= minor(in_line) {
            return Err(WindowRefusal::WarningNotEarlier {
                number,
                warned_from: entry.warned_from.clone(),
                in_line: in_line.to_string(),
            });
        }
    }
    match matches.as_slice() {
        [] => Err(WindowRefusal::MissingRetirementHeader {
            number,
            file: file.to_string(),
            in_line: in_line.to_string(),
        }),
        [entry] => Ok(minor(&entry.warned_from)),
        [_, _, ..] => Err(WindowRefusal::DuplicateRetirementHeader {
            number,
            file: file.to_string(),
            in_line: in_line.to_string(),
        }),
    }
}

fn journal_deadline(last_written: &LastWritten) -> Option<u64> {
    match last_written {
        LastWritten::Line(line) => Some((minor(line) + WINDOW).max(LANDING_LINE)),
        LastWritten::Never => Some(LANDING_LINE),
        LastWritten::Empty => None,
    }
}

/// Exact `brokkr doctor` warning line required from `0.M` onward for an input
/// label scheduled to retire in `in_line`, naming the current `target` label
/// to move to (decision 0082 ruling 3).
fn expected_retirement_warning(retiring: &str, target: &str, in_line: &str) -> String {
    format!("warn     contract {retiring}: retires in {in_line}; move to {target}")
}

/// Drive the built `brokkr doctor` binary (in its own PID namespace through
/// `isolated::alone`) against a schema-validated minimal input under `row`'s
/// label, returning its stdout (`Ok(None)` only when this host cannot build a
/// PID namespace and `BROKKR_REQUIRE_PIDNS` is unset).
fn drive_doctor_for_input(row: &Row) -> Result<Option<String>, DoctorDriveError> {
    let Some(alone) = crate::isolated::alone() else {
        return Ok(None);
    };
    let dir = tempfile::tempdir().expect("tempdir");
    match row.family() {
        "forge.realms" => {
            let instance = serde_json::json!({
                "schema": row.version,
                "realms": [{"name": "app", "path": ".", "default_branch": "main"}],
                "journal": "forge.db"
            });
            if let Some(finding) = instance_satisfies_row(row, &instance) {
                return Err(DoctorDriveError::SchemaMismatch(finding));
            }
            let map = dir.path().join("realms.json");
            std::fs::write(&map, instance.to_string()).unwrap();
            let (_, stdout, _) = crate::init_stacks::doctored(
                &alone,
                &["doctor", "--realms", map.to_str().unwrap()],
                dir.path(),
            );
            Ok(Some(stdout))
        }
        "forge.host" => {
            let mut instance = serde_json::json!({
                "schema": row.version,
                "providers": {},
                "floors": [{"place": "temp", "floor_bytes": 1}],
                "boxed_builds": {"ceiling": 1}
            });
            if row.version == "forge.host/v4" {
                instance["runs"] = serde_json::json!({"ceiling": 1});
            }
            if let Some(finding) = instance_satisfies_row(row, &instance) {
                return Err(DoctorDriveError::SchemaMismatch(finding));
            }
            let home = dir.path().join("home");
            let cfg_dir = home.join(".config/brokkr");
            std::fs::create_dir_all(&cfg_dir).unwrap();
            std::fs::write(cfg_dir.join("host.json"), instance.to_string()).unwrap();
            let (_, stdout, _) =
                crate::init_stacks::doctored_with(&alone, &["doctor"], dir.path(), |cmd| {
                    cmd.env("HOME", &home);
                });
            Ok(Some(stdout))
        }
        "forge.phase-machine" => {
            let bundle = dir.path().join("bundle");
            std::fs::create_dir_all(&bundle).unwrap();
            let policy_bytes =
                std::fs::read(workspace().join("policy/phase-machine.json")).unwrap();
            std::fs::write(bundle.join("policy.json"), policy_bytes).unwrap();
            let (_, stdout, _) = crate::init_stacks::doctored(
                &alone,
                &["doctor", "--bundle", bundle.to_str().unwrap()],
                dir.path(),
            );
            Ok(Some(stdout))
        }
        other => Err(DoctorDriveError::UnsupportedFamily(other.to_string())),
    }
}

fn check_journal_row(
    row: &Row,
    ledger: &Ledger,
    workspace: u64,
    closed_last_written: &[(&str, &str)],
    findings: &mut Vec<String>,
) {
    let Some(state) = State::parse(&row.state) else {
        return;
    };
    match state {
        State::Current => {
            if LastWritten::parse(&row.last_written) != Some(LastWritten::Empty)
                || ReaderUntil::parse(&row.reader_until) != Some(ReaderUntil::Empty)
            {
                findings.push(format!(
                    "{GUIDE}:{}: {}: a current journal row leaves Last written and Reader until empty",
                    row.line, row.file
                ));
            }
        }
        State::Record => {}
        State::Reader | State::Retired(_) => {
            check_journal_window(
                row,
                &state,
                ledger,
                workspace,
                closed_last_written,
                findings,
            );
        }
    }
}

fn check_journal_window(
    row: &Row,
    state: &State,
    ledger: &Ledger,
    workspace: u64,
    closed_last_written: &[(&str, &str)],
    findings: &mut Vec<String>,
) {
    let last_written = LastWritten::parse(&row.last_written);
    let Some(deadline) = last_written.as_ref().and_then(journal_deadline) else {
        findings.push(format!(
            "{GUIDE}:{}: {}: a journal reader or retired row must state Last written (0.N or never)",
            row.line, row.file
        ));
        return;
    };
    if !matches!(Reader::parse(&row.reader), Some(Reader::Dispatch(_))) {
        let listed = closed_last_written
            .iter()
            .any(|&(file, cell)| file == row.file && cell == row.last_written);
        if !listed {
            findings.push(format!(
                "{GUIDE}:{}: {}: Last written '{}' is outside the closed journal list",
                row.line, row.file, row.last_written
            ));
        }
    }
    let Some(until_minor) = check_journal_until(row, deadline, ledger, findings) else {
        return;
    };
    check_journal_retirement_bounds(row, state, until_minor, workspace, findings);
}

fn check_journal_until(
    row: &Row,
    deadline: u64,
    ledger: &Ledger,
    findings: &mut Vec<String>,
) -> Option<u64> {
    match ReaderUntil::parse(&row.reader_until) {
        Some(ReaderUntil::Line(until)) => {
            let until_minor = minor(&until);
            if until_minor != deadline {
                findings.push(format!(
                    "{GUIDE}:{}: {}: Reader until {until} disagrees with computed deadline 0.{deadline}",
                    row.line, row.file
                ));
            }
            Some(until_minor)
        }
        Some(ReaderUntil::Extended(until, number)) => {
            let until_minor = minor(&until);
            if until_minor <= deadline {
                findings.push(format!(
                    "{GUIDE}:{}: {}: extended Reader until {until} is not past computed deadline 0.{deadline}",
                    row.line, row.file
                ));
            }
            if let Err(why) = verify_extension(ledger, number, &row.file, &until) {
                findings.push(format!("{GUIDE}:{}: {}: {why}", row.line, row.file));
            }
            Some(until_minor)
        }
        _ => {
            findings.push(format!(
                "{GUIDE}:{}: {}: Reader until '{}' is unreadable for a journal row (deadline 0.{deadline})",
                row.line, row.file, row.reader_until
            ));
            None
        }
    }
}

fn check_journal_retirement_bounds(
    row: &Row,
    state: &State,
    until_minor: u64,
    workspace: u64,
    findings: &mut Vec<String>,
) {
    match state {
        State::Reader if workspace > until_minor => {
            findings.push(format!(
                "{GUIDE}:{}: {}: workspace 0.{workspace} passed Reader until 0.{until_minor}; retire the reader or extend under an accepted decision",
                row.line, row.file
            ));
        }
        State::Retired(ret) => {
            let ret_minor = minor(ret);
            if ret_minor <= until_minor {
                findings.push(format!(
                    "{GUIDE}:{}: {}: retired in {ret}, inside its reader window ending 0.{until_minor}",
                    row.line, row.file
                ));
            }
            if ret_minor > workspace {
                findings.push(format!(
                    "{GUIDE}:{}: {}: retired in {ret}, which is later than workspace 0.{workspace}",
                    row.line, row.file
                ));
            }
        }
        _ => {}
    }
}

fn check_input_doctor_warning(
    row: &Row,
    all_rows: &[Row],
    in_line: &str,
    drive_doctor: &dyn Fn(&Row) -> Result<Option<String>, DoctorDriveError>,
    findings: &mut Vec<String>,
) {
    let Some(target) = all_rows.iter().find_map(|candidate| {
        (candidate.family() == row.family()
            && State::parse(&candidate.state) == Some(State::Current))
        .then_some(candidate.version.as_str())
    }) else {
        findings.push(format!(
            "{GUIDE}:{}: {}: no current row in family '{}' to name as retirement target",
            row.line,
            row.file,
            row.family()
        ));
        return;
    };
    let expected = expected_retirement_warning(&row.version, target, in_line);
    match drive_doctor(row) {
        Ok(Some(stdout)) => {
            if !stdout.lines().any(|line| line == expected) {
                findings.push(format!(
                    "{GUIDE}:{}: {}: brokkr doctor did not emit `{expected}` for retiring label '{}'",
                    row.line, row.file, row.version
                ));
            }
        }
        Ok(None) => {}
        Err(why) => findings.push(format!("{GUIDE}:{}: {}: {why}", row.line, row.file)),
    }
}

fn check_input_row(
    row: &Row,
    all_rows: &[Row],
    ledger: &Ledger,
    workspace: u64,
    drive_doctor: &dyn Fn(&Row) -> Result<Option<String>, DoctorDriveError>,
    findings: &mut Vec<String>,
) {
    if LastWritten::parse(&row.last_written) != Some(LastWritten::Empty) {
        findings.push(format!(
            "{GUIDE}:{}: {}: an input row leaves Last written empty",
            row.line, row.file
        ));
    }
    let Some(state) = State::parse(&row.state) else {
        return;
    };
    match (state, ReaderUntil::parse(&row.reader_until)) {
        (State::Current | State::Reader, Some(ReaderUntil::Decision)) => {}
        (State::Reader, Some(ReaderUntil::Extended(in_line, number))) => {
            let warn_minor = match verify_retirement(ledger, number, &row.file, &in_line) {
                Ok(warn) => Some(warn),
                Err(why) => {
                    findings.push(format!("{GUIDE}:{}: {}: {why}", row.line, row.file));
                    None
                }
            };
            if workspace >= minor(&in_line) {
                findings.push(format!(
                    "{GUIDE}:{}: {}: workspace 0.{workspace} reached retirement release {in_line} while still reader",
                    row.line, row.file
                ));
            } else if warn_minor.is_some_and(|warn| workspace >= warn) {
                check_input_doctor_warning(row, all_rows, &in_line, drive_doctor, findings);
            }
        }
        (State::Retired(ret), Some(ReaderUntil::Extended(in_line, number))) => {
            if ret != in_line {
                findings.push(format!(
                    "{GUIDE}:{}: {}: retired ({ret}) disagrees with Reader until {in_line}",
                    row.line, row.file
                ));
            }
            if let Err(why) = verify_retirement(ledger, number, &row.file, &in_line) {
                findings.push(format!("{GUIDE}:{}: {}: {why}", row.line, row.file));
            }
            if minor(&ret) > workspace {
                findings.push(format!(
                    "{GUIDE}:{}: {}: retired in {ret}, which is later than workspace 0.{workspace}",
                    row.line, row.file
                ));
            }
        }
        _ => findings.push(format!(
            "{GUIDE}:{}: {}: input row state '{}' and Reader until '{}' do not match ruling 3",
            row.line, row.file, row.state, row.reader_until
        )),
    }
}

fn unused_extends_for(decision: &Decision, rows: &[Row], findings: &mut Vec<String>) {
    for parsed in extends_lines(decision) {
        match parsed {
            ParsedExtends::Malformed { line, text } => findings.push(format!(
                "{DECISIONS}/{}:{line}: {:04} carries unreadable Extends header '{text}'",
                decision.file, decision.number
            )),
            ParsedExtends::Valid(entry) => {
                let used = rows.iter().any(|row| {
                    row.file == entry.file
                        && Class::parse(&row.class) == Some(Class::Journal)
                        && ReaderUntil::parse(&row.reader_until)
                            == Some(ReaderUntil::Extended(entry.until.clone(), decision.number))
                });
                if !used {
                    findings.push(format!(
                        "{DECISIONS}/{}:{}: {:04} extends the reader of {} to {}, which no journal row names",
                        decision.file, entry.line, decision.number, entry.file, entry.until
                    ));
                }
            }
        }
    }
}

fn unused_retires_for(decision: &Decision, rows: &[Row], findings: &mut Vec<String>) {
    for parsed in retires_lines(decision) {
        match parsed {
            ParsedRetires::Malformed { line, text } => findings.push(format!(
                "{DECISIONS}/{}:{line}: {:04} carries unreadable Retires header '{text}'",
                decision.file, decision.number
            )),
            ParsedRetires::Valid(entry) => {
                let used = rows.iter().any(|row| {
                    row.file == entry.file
                        && Class::parse(&row.class) == Some(Class::Input)
                        && ReaderUntil::parse(&row.reader_until)
                            == Some(ReaderUntil::Extended(
                                entry.in_line.clone(),
                                decision.number,
                            ))
                });
                if !used {
                    findings.push(format!(
                        "{DECISIONS}/{}:{}: {:04} retires the reader of {} in {}, which no input row names",
                        decision.file, entry.line, decision.number, entry.file, entry.in_line
                    ));
                }
            }
        }
    }
}

/// Every `Extends the reader of:` and `Retires the reader of:` header line in
/// `ledger` must be well-formed and referenced by a lifecycle row (decision
/// 0071 ruling 6).
fn unused_reader_headers(ledger: &Ledger, rows: &[Row]) -> Vec<String> {
    let mut findings = Vec::new();
    for decision in &ledger.decisions {
        unused_extends_for(decision, rows, &mut findings);
        unused_retires_for(decision, rows, &mut findings);
    }
    findings
}

fn check_windows_with(
    rows: &[Row],
    ledger: &Ledger,
    workspace: u64,
    closed_last_written: &[(&str, &str)],
    drive_doctor: &dyn Fn(&Row) -> Result<Option<String>, DoctorDriveError>,
) -> Vec<String> {
    let mut findings = Vec::new();
    for row in rows {
        match Class::parse(&row.class) {
            Some(Class::Journal) => {
                check_journal_row(row, ledger, workspace, closed_last_written, &mut findings);
            }
            Some(Class::Input) => {
                check_input_row(row, rows, ledger, workspace, drive_doctor, &mut findings);
            }
            None => {}
        }
    }
    for &(file, _) in closed_last_written {
        let present = rows.iter().any(|row| {
            row.file == file
                && Class::parse(&row.class) == Some(Class::Journal)
                && matches!(
                    State::parse(&row.state),
                    Some(State::Reader | State::Retired(_))
                )
        });
        if !present {
            findings.push(format!(
                "{GUIDE}: {file}: listed in JOURNAL_LAST_WRITTEN with no journal reader or retired row"
            ));
        }
    }
    findings.extend(unused_reader_headers(ledger, rows));
    findings
}

#[test]
fn every_reader_window_and_retirement_obeys_ruling_three() {
    let ledger = Ledger::read();
    let rows = rows();
    let findings = check_windows_with(
        &rows,
        &ledger,
        workspace_minor(),
        &JOURNAL_LAST_WRITTEN,
        &drive_doctor_for_input,
    );
    assert_eq!(
        findings,
        Vec::<String>::new(),
        "a lifecycle row broke decision 0082 ruling 3"
    );
}

#[cfg(test)]
mod controls {
    use super::*;

    fn row(
        version: &str,
        file: &str,
        class: &str,
        reader: &str,
        state: &str,
        last_written: &str,
        reader_until: &str,
    ) -> Row {
        Row {
            line: 10,
            version: version.to_string(),
            file: file.to_string(),
            class: class.to_string(),
            minted: "0003".to_string(),
            writer: "none".to_string(),
            reader: reader.to_string(),
            state: state.to_string(),
            last_written: last_written.to_string(),
            reader_until: reader_until.to_string(),
        }
    }

    fn ledger(files: &[(&str, &str)]) -> Ledger {
        let owned = files
            .iter()
            .map(|&(name, body)| (name.to_string(), body.to_string()))
            .collect();
        Ledger::parse(owned, "")
    }

    fn silent_doctor(_: &Row) -> Result<Option<String>, DoctorDriveError> {
        Ok(Some(String::new()))
    }

    fn check_windows(
        rows: &[Row],
        ledger: &Ledger,
        workspace: u64,
        closed_last_written: &[(&str, &str)],
    ) -> Vec<String> {
        check_windows_with(rows, ledger, workspace, closed_last_written, &silent_doctor)
    }

    #[test]
    fn journal_row_past_window_or_wrong_deadline_refuses() {
        let seat = row(
            "seat-record/v4",
            "contracts/seat-record.v4.schema.json",
            "journal",
            "dispatch brokkr_store::SeatRecordVersion",
            "reader",
            "0.9",
            "0.17",
        );
        let empty = ledger(&[]);
        assert_eq!(
            check_windows(std::slice::from_ref(&seat), &empty, 17, &[]),
            Vec::<String>::new()
        );
        assert_eq!(
            check_windows(&[seat], &empty, 18, &[]),
            vec![format!(
                "{GUIDE}:10: contracts/seat-record.v4.schema.json: workspace 0.18 passed Reader until 0.17; retire the reader or extend under an accepted decision"
            )]
        );

        let stretched = row(
            "seat-record/v4",
            "contracts/seat-record.v4.schema.json",
            "journal",
            "dispatch brokkr_store::SeatRecordVersion",
            "reader",
            "0.9",
            "0.99",
        );
        assert_eq!(
            check_windows(&[stretched], &empty, 17, &[]),
            vec![format!(
                "{GUIDE}:10: contracts/seat-record.v4.schema.json: Reader until 0.99 disagrees with computed deadline 0.17"
            )]
        );
    }

    #[test]
    fn journal_extension_requires_active_accepted_decision_with_header() {
        let ext = row(
            "seat-record/v4",
            "contracts/seat-record.v4.schema.json",
            "journal",
            "dispatch brokkr_store::SeatRecordVersion",
            "reader",
            "0.9",
            "0.19 (decision 0900)",
        );
        let no_line = ledger(&[(
            "0900-ext.md",
            "# 0900\nStatus: accepted\nBuilt: built\n\n## Context\n",
        )]);
        assert_eq!(
            check_windows(std::slice::from_ref(&ext), &no_line, 18, &[]),
            vec![format!(
                "{GUIDE}:10: contracts/seat-record.v4.schema.json: decision 0900 carries no `Extends the reader of: contracts/seat-record.v4.schema.json to 0.19` line"
            )]
        );

        let with_line = ledger(&[(
            "0900-ext.md",
            "# 0900\nStatus: accepted\nBuilt: built\nExtends the reader of: contracts/seat-record.v4.schema.json to 0.19\n\n## Context\n",
        )]);
        assert_eq!(
            check_windows(&[ext], &with_line, 18, &[]),
            Vec::<String>::new()
        );
        assert_eq!(
            check_windows(&[], &with_line, 18, &[]),
            vec![format!(
                "{DECISIONS}/0900-ext.md:4: 0900 extends the reader of contracts/seat-record.v4.schema.json to 0.19, which no journal row names"
            )]
        );
    }

    #[test]
    fn journal_extension_refuses_absent_unreadable_superseded_and_non_extending() {
        let ext = row(
            "seat-record/v4",
            "contracts/seat-record.v4.schema.json",
            "journal",
            "dispatch brokkr_store::SeatRecordVersion",
            "reader",
            "0.9",
            "0.19 (decision 0900)",
        );
        assert_eq!(
            check_windows(std::slice::from_ref(&ext), &ledger(&[]), 18, &[]),
            vec![format!(
                "{GUIDE}:10: contracts/seat-record.v4.schema.json: decision 0900 is not in the ledger"
            )]
        );

        let unreadable = ledger(&[(
            "0900-ext.md",
            "# 0900\nStatus: maybe\nBuilt: built\nExtends the reader of: contracts/seat-record.v4.schema.json to 0.19\n\n## Context\n",
        )]);
        assert_eq!(
            check_windows(std::slice::from_ref(&ext), &unreadable, 18, &[]),
            vec![format!(
                "{GUIDE}:10: contracts/seat-record.v4.schema.json: decision 0900 has unreadable status 'maybe'"
            )]
        );

        let superseded = ledger(&[(
            "0900-ext.md",
            "# 0900\nStatus: accepted\nSuperseded in part by: 0999\nBuilt: built\nExtends the reader of: contracts/seat-record.v4.schema.json to 0.19\n\n## Context\n",
        )]);
        assert_eq!(
            check_windows(&[ext], &superseded, 18, &[]),
            vec![format!(
                "{GUIDE}:10: contracts/seat-record.v4.schema.json: decision 0900 is superseded"
            )]
        );

        let not_past = row(
            "seat-record/v4",
            "contracts/seat-record.v4.schema.json",
            "journal",
            "dispatch brokkr_store::SeatRecordVersion",
            "reader",
            "0.9",
            "0.17 (decision 0900)",
        );
        let at_deadline = ledger(&[(
            "0900-ext.md",
            "# 0900\nStatus: accepted\nBuilt: built\nExtends the reader of: contracts/seat-record.v4.schema.json to 0.17\n\n## Context\n",
        )]);
        assert_eq!(
            check_windows(&[not_past], &at_deadline, 17, &[]),
            vec![format!(
                "{GUIDE}:10: contracts/seat-record.v4.schema.json: extended Reader until 0.17 is not past computed deadline 0.17"
            )]
        );
    }

    #[test]
    fn journal_retirement_refuses_early_future_empty_and_orphan_closed_entries() {
        let empty = ledger(&[]);
        let early = row(
            "provider-wait/v1",
            "contracts/provider-wait.v1.schema.json",
            "journal",
            "load brokkr_core::provider_waits",
            "retired (0.18)",
            "0.16",
            "0.19",
        );
        let closed = [("contracts/provider-wait.v1.schema.json", "0.16")];
        assert_eq!(
            check_windows(&[early], &empty, 18, &closed),
            vec![format!(
                "{GUIDE}:10: contracts/provider-wait.v1.schema.json: retired in 0.18, inside its reader window ending 0.19"
            )]
        );

        let future = row(
            "seat-record/v4",
            "contracts/seat-record.v4.schema.json",
            "journal",
            "dispatch brokkr_store::SeatRecordVersion",
            "retired (0.18)",
            "0.9",
            "0.17",
        );
        assert_eq!(
            check_windows(&[future], &empty, 17, &[]),
            vec![format!(
                "{GUIDE}:10: contracts/seat-record.v4.schema.json: retired in 0.18, which is later than workspace 0.17"
            )]
        );

        let missing_cells = row(
            "seat-record/v4",
            "contracts/seat-record.v4.schema.json",
            "journal",
            "dispatch brokkr_store::SeatRecordVersion",
            "retired (0.18)",
            "",
            "",
        );
        assert_eq!(
            check_windows(&[missing_cells], &empty, 18, &[]),
            vec![format!(
                "{GUIDE}:10: contracts/seat-record.v4.schema.json: a journal reader or retired row must state Last written (0.N or never)"
            )]
        );

        let drifted_closed = row(
            "brokkr.dialect/v1",
            "contracts/dialect.v1.schema.json",
            "journal",
            "set brokkr_runtime::dialect::SCHEMAS",
            "reader",
            "0.15",
            "0.18",
        );
        assert_eq!(
            check_windows(
                &[drifted_closed],
                &empty,
                17,
                &[("contracts/dialect.v1.schema.json", "0.8")]
            ),
            vec![format!(
                "{GUIDE}:10: contracts/dialect.v1.schema.json: Last written '0.15' is outside the closed journal list"
            )]
        );

        assert_eq!(
            check_windows(&[], &empty, 17, &[("contracts/dialect.v1.schema.json", "0.8")]),
            vec![format!(
                "{GUIDE}: contracts/dialect.v1.schema.json: listed in JOURNAL_LAST_WRITTEN with no journal reader or retired row"
            )]
        );
    }

    #[test]
    fn input_retirement_requires_accepted_decision_matching_release_and_warning() {
        let retired = row(
            "forge.realms/v1",
            "contracts/realms.v1.schema.json",
            "input",
            "set brokkr_core::realms::SCHEMAS",
            "retired (0.19)",
            "",
            "0.19 (decision 0901)",
        );
        let proposed = ledger(&[(
            "0901-retire.md",
            "# 0901\nStatus: proposed\nBuilt: unbuilt (#1)\nRetires the reader of: contracts/realms.v1.schema.json in 0.19, warned from 0.18\n\n## Context\n",
        )]);
        assert_eq!(
            check_windows(std::slice::from_ref(&retired), &proposed, 19, &[]),
            vec![format!(
                "{GUIDE}:10: contracts/realms.v1.schema.json: decision 0901 reads 'proposed', not accepted"
            )]
        );

        let same_warn = ledger(&[(
            "0901-retire.md",
            "# 0901\nStatus: accepted\nBuilt: built\nRetires the reader of: contracts/realms.v1.schema.json in 0.19, warned from 0.19\n\n## Context\n",
        )]);
        assert_eq!(
            check_windows(std::slice::from_ref(&retired), &same_warn, 19, &[]),
            vec![format!(
                "{GUIDE}:10: contracts/realms.v1.schema.json: decision 0901 warns from 0.19, which is not earlier than 0.19"
            )]
        );

        let wrong_release = ledger(&[(
            "0901-retire.md",
            "# 0901\nStatus: accepted\nBuilt: built\nRetires the reader of: contracts/realms.v1.schema.json in 0.20, warned from 0.18\n\n## Context\n",
        )]);
        assert_eq!(
            check_windows(std::slice::from_ref(&retired), &wrong_release, 19, &[]),
            vec![
                format!(
                    "{GUIDE}:10: contracts/realms.v1.schema.json: decision 0901 carries no `Retires the reader of: contracts/realms.v1.schema.json in 0.19, warned from <0.M>` line"
                ),
                format!(
                    "{DECISIONS}/0901-retire.md:4: 0901 retires the reader of contracts/realms.v1.schema.json in 0.20, which no input row names"
                ),
            ]
        );

        let valid = ledger(&[(
            "0901-retire.md",
            "# 0901\nStatus: accepted\nBuilt: built\nRetires the reader of: contracts/realms.v1.schema.json in 0.19, warned from 0.18\n\n## Context\n",
        )]);
        assert_eq!(
            check_windows(&[retired], &valid, 19, &[]),
            Vec::<String>::new()
        );
    }

    #[test]
    fn input_retirement_refuses_duplicate_and_second_invalid_retires_headers() {
        let retired = row(
            "forge.realms/v1",
            "contracts/realms.v1.schema.json",
            "input",
            "set brokkr_core::realms::SCHEMAS",
            "retired (0.19)",
            "",
            "0.19 (decision 0901)",
        );
        let cases = [
            (
                "0.19",
                WindowRefusal::WarningNotEarlier {
                    number: 901,
                    warned_from: "0.19".to_string(),
                    in_line: "0.19".to_string(),
                },
                "decision 0901 warns from 0.19, which is not earlier than 0.19",
            ),
            (
                "0.17",
                WindowRefusal::DuplicateRetirementHeader {
                    number: 901,
                    file: "contracts/realms.v1.schema.json".to_string(),
                    in_line: "0.19".to_string(),
                },
                "decision 0901 carries duplicate `Retires the reader of: contracts/realms.v1.schema.json in 0.19` lines",
            ),
        ];
        for (second_warn, expected_err, expected_msg) in cases {
            let doc = format!(
                concat!(
                    "# 0901\nStatus: accepted\nBuilt: built\n",
                    "Retires the reader of: contracts/realms.v1.schema.json in 0.19, warned from 0.18\n",
                    "Retires the reader of: contracts/realms.v1.schema.json in 0.19, warned from {}\n\n",
                    "## Context\n",
                ),
                second_warn
            );
            let dup_ledger = ledger(&[("0901-retire.md", &doc)]);
            assert_eq!(
                verify_retirement(&dup_ledger, 901, "contracts/realms.v1.schema.json", "0.19"),
                Err(expected_err)
            );
            assert_eq!(
                check_windows(std::slice::from_ref(&retired), &dup_ledger, 19, &[]),
                vec![format!(
                    "{GUIDE}:10: contracts/realms.v1.schema.json: {expected_msg}"
                )]
            );
        }
    }

    #[test]
    fn input_retirement_refuses_mismatched_cells_overdue_and_unused_headers() {
        let valid = ledger(&[(
            "0901-retire.md",
            "# 0901\nStatus: accepted\nBuilt: built\nRetires the reader of: contracts/realms.v1.schema.json in 0.19, warned from 0.18\n\n## Context\n",
        )]);
        let mismatched_ret = row(
            "forge.realms/v1",
            "contracts/realms.v1.schema.json",
            "input",
            "set brokkr_core::realms::SCHEMAS",
            "retired (0.18)",
            "",
            "0.19 (decision 0901)",
        );
        assert_eq!(
            check_windows(&[mismatched_ret], &valid, 19, &[]),
            vec![format!(
                "{GUIDE}:10: contracts/realms.v1.schema.json: retired (0.18) disagrees with Reader until 0.19"
            )]
        );

        let bad_pair = row(
            "forge.realms/v1",
            "contracts/realms.v1.schema.json",
            "input",
            "set brokkr_core::realms::SCHEMAS",
            "retired (0.19)",
            "",
            "decision",
        );
        assert_eq!(
            check_windows(&[bad_pair], &ledger(&[]), 19, &[]),
            vec![format!(
                "{GUIDE}:10: contracts/realms.v1.schema.json: input row state 'retired (0.19)' and Reader until 'decision' do not match ruling 3"
            )]
        );

        let overdue = row(
            "forge.realms/v1",
            "contracts/realms.v1.schema.json",
            "input",
            "set brokkr_core::realms::SCHEMAS",
            "reader",
            "",
            "0.19 (decision 0901)",
        );
        assert_eq!(
            check_windows(&[overdue], &valid, 19, &[]),
            vec![format!(
                "{GUIDE}:10: contracts/realms.v1.schema.json: workspace 0.19 reached retirement release 0.19 while still reader"
            )]
        );

        assert_eq!(
            check_windows(&[], &valid, 19, &[]),
            vec![format!(
                "{DECISIONS}/0901-retire.md:4: 0901 retires the reader of contracts/realms.v1.schema.json in 0.19, which no input row names"
            )]
        );
    }

    #[test]
    fn input_retirement_requires_exact_doctor_warning_from_warn_minor() {
        let retiring = row(
            "forge.realms/v1",
            "contracts/realms.v1.schema.json",
            "input",
            "set brokkr_core::realms::SCHEMAS",
            "reader",
            "",
            "0.19 (decision 0901)",
        );
        let current = row(
            "forge.realms/v9",
            "contracts/realms.v9.schema.json",
            "input",
            "set brokkr_core::realms::SCHEMAS",
            "current",
            "",
            "decision",
        );
        let table = [retiring, current];
        let valid = ledger(&[(
            "0901-retire.md",
            "# 0901\nStatus: accepted\nBuilt: built\nRetires the reader of: contracts/realms.v1.schema.json in 0.19, warned from 0.18\n\n## Context\n",
        )]);

        assert_eq!(check_windows(&table, &valid, 17, &[]), Vec::<String>::new());

        let expected_line =
            expected_retirement_warning("forge.realms/v1", "forge.realms/v9", "0.19");
        assert_eq!(
            check_windows(&table, &valid, 18, &[]),
            vec![format!(
                "{GUIDE}:10: contracts/realms.v1.schema.json: brokkr doctor did not emit `{expected_line}` for retiring label 'forge.realms/v1'"
            )]
        );

        let ok_instead = |_: &Row| {
            Ok(Some(
                "ok       contract forge.realms/v1: retires in 0.19; move to forge.realms/v9\n"
                    .to_string(),
            ))
        };
        assert_eq!(
            check_windows_with(&table, &valid, 18, &[], &ok_instead),
            vec![format!(
                "{GUIDE}:10: contracts/realms.v1.schema.json: brokkr doctor did not emit `{expected_line}` for retiring label 'forge.realms/v1'"
            )]
        );

        let warned = |_: &Row| {
            Ok(Some(format!(
                "ok       contracts: engine 0.18.0\n{expected_line}\n"
            )))
        };
        assert_eq!(
            check_windows_with(&table, &valid, 18, &[], &warned),
            Vec::<String>::new()
        );

        if crate::isolated::alone().is_some() {
            assert_eq!(
                check_windows_with(&table, &valid, 18, &[], &drive_doctor_for_input),
                vec![format!(
                    "{GUIDE}:10: contracts/realms.v1.schema.json: brokkr doctor did not emit `{expected_line}` for retiring label 'forge.realms/v1'"
                )]
            );
        }
    }

    #[test]
    fn malformed_extends_and_retires_headers_are_refused_not_dropped() {
        let bad = ledger(&[
            (
                "0902-bad-ext.md",
                "# 0902\nStatus: accepted\nBuilt: built\nExtends the reader of: contracts/seat-record.v4.schema.json to 0.19.\n\n## Context\n",
            ),
            (
                "0903-bad-ret.md",
                "# 0903\nStatus: accepted\nBuilt: built\nRetires the reader of: contracts/realms.v1.schema.json in 0.19.\n\n## Context\n",
            ),
        ]);
        assert_eq!(
            check_windows(&[], &bad, 17, &[]),
            vec![
                format!(
                    "{DECISIONS}/0902-bad-ext.md:4: 0902 carries unreadable Extends header 'Extends the reader of: contracts/seat-record.v4.schema.json to 0.19.'"
                ),
                format!(
                    "{DECISIONS}/0903-bad-ret.md:4: 0903 carries unreadable Retires header 'Retires the reader of: contracts/realms.v1.schema.json in 0.19.'"
                ),
            ]
        );
    }
}
