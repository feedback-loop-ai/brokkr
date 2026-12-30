// Test harness for the verifier and the ordinary CI test shards (#1642).
// Cargo's target diagnostics and libtest's two accounts of each failure
// must agree before the first isolated run starts.

use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

#[derive(Debug, thiserror::Error)]
pub(super) enum Refusal {
    #[error("quarantine: {0}")]
    Io(#[from] std::io::Error),
    #[error("quarantine: {0}")]
    Data(#[from] serde_json::Error),
    #[error("quarantine: invalid or duplicate row for {0}")]
    Row(String),
    #[error("quarantine: incomplete or inconsistent test results")]
    Incomplete,
    #[error("quarantine: unlisted failure {0} in {1}")]
    Unlisted(String, String),
    #[error("quarantine: #{0} {1} failed in isolation")]
    Failed(u32, String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    package: String,
    target: String,
    test: String,
    issue: u32,
    context: String,
    reruns: u8,
}

impl Row {
    fn selector(&self) -> Vec<&str> {
        if self.target == "lib" {
            vec!["--lib"]
        } else {
            vec!["--test", &self.target]
        }
    }

    fn target(&self) -> String {
        format!("-p {} {}", self.package, self.selector().join(" "))
    }
}

#[derive(Deserialize)]
struct Artifact {
    manifest_path: PathBuf,
    target: Target,
    profile: Profile,
    executable: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Target {
    kind: Vec<String>,
    name: String,
}

#[derive(Deserialize)]
struct Profile {
    test: bool,
}

#[derive(Deserialize)]
#[serde(tag = "reason")]
enum Message {
    #[serde(rename = "compiler-artifact")]
    Artifact(Artifact),
    #[serde(other)]
    Other,
}

impl Artifact {
    fn matches(&self, row: &Row) -> bool {
        let Some(directory) = self.manifest_path.parent() else {
            return false;
        };
        self.profile.test
            && directory.ends_with(&row.package)
            && if row.target == "lib" {
                self.target.kind == ["lib"]
            } else {
                self.target.kind == ["test"] && self.target.name == row.target
            }
    }
}

/// Keep Cargo's workspace feature resolution. Only run the harness that
/// Cargo built for the failed package and target, in its package directory.
fn build(ci: bool) -> Command {
    let mut cargo = Command::new("cargo");
    cargo.args([
        "test",
        "--workspace",
        "--locked",
        "--no-run",
        "--message-format=json",
    ]);
    if ci {
        cargo.arg("--all-features");
    }
    cargo
}

fn artifacts(output: Output) -> Result<Vec<Artifact>, Refusal> {
    if !output.status.success() {
        eprint!("{}", String::from_utf8_lossy(&output.stderr));
        return Err(Refusal::Incomplete);
    }
    let mut binaries = Vec::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Message::Artifact(artifact) = serde_json::from_str(line)? {
            binaries.push(artifact);
        }
    }
    Ok(binaries)
}

fn command(row: &Row, binaries: &[Artifact]) -> Result<Command, Refusal> {
    let mut matches = binaries.iter().filter(|binary| binary.matches(row));
    let binary = matches.next().ok_or(Refusal::Incomplete)?;
    let executable = binary.executable.as_ref().ok_or(Refusal::Incomplete)?;
    if matches.next().is_some() {
        return Err(Refusal::Incomplete);
    }
    let mut test = Command::new(executable);
    let directory = binary.manifest_path.parent().ok_or(Refusal::Incomplete)?;
    test.current_dir(directory)
        .env("CARGO_MANIFEST_DIR", directory)
        .env("CARGO_MANIFEST_PATH", &binary.manifest_path)
        .env("CARGO_PKG_NAME", &row.package)
        .env("CARGO_CRATE_NAME", binary.target.name.replace('-', "_"))
        .env_remove("CARGO_BIN_NAME")
        .env_remove("CARGO_PKG_DESCRIPTION")
        .args([&row.test, "--exact", "--test-threads=1"]);
    Ok(test)
}

fn identifier(word: &str) -> bool {
    !word.is_empty()
        && !word.starts_with('-')
        && word
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn rows(data: &str) -> Result<BTreeMap<(String, String), Row>, Refusal> {
    let mut list = BTreeMap::new();
    for row in serde_json::from_str::<Vec<Row>>(data)? {
        let key = (row.target(), row.test.clone());
        if !identifier(&row.package)
            || !identifier(&row.target)
            || !row.test.split("::").all(identifier)
            || row.context.trim().is_empty()
            || row.context.contains(['\n', '\r'])
            || row.issue == 0
            || !(1..=5).contains(&row.reruns)
            || list.insert(key.clone(), row).is_some()
        {
            return Err(Refusal::Row(key.1));
        }
    }
    if list.is_empty() {
        return Err(Refusal::Incomplete);
    }
    Ok(list)
}

const SUMMARY: &str = "test result: ";
const TARGET: &str = "error: test failed, to rerun pass ";

fn count<'a>(line: &'a str, suffix: &str) -> Option<(usize, &'a str)> {
    let (number, rest) = line.split_once(suffix)?;
    Some((number.parse().ok()?, rest))
}

fn summary(line: &str) -> Option<(usize, usize)> {
    let (status, counts) = line.strip_prefix(SUMMARY)?.split_once(". ")?;
    let (passed, rest) = count(counts, " passed; ")?;
    let (failed, rest) = count(rest, " failed; ")?;
    let (_, rest) = count(rest, " ignored; ")?;
    let (measured, rest) = count(rest, " measured; ")?;
    let (_, duration) = count(rest, " filtered out; finished in ")?;
    let seconds = duration.strip_suffix('s')?.parse::<f64>().ok()?;
    if measured != 0 || !seconds.is_finite() || seconds.is_sign_negative() {
        return None;
    }
    match (status, failed) {
        ("ok", 0) | ("FAILED", 1..) => Some((passed, failed)),
        _ => None,
    }
}

fn result_name<'a>(line: &'a str, suffix: &str) -> Option<&'a str> {
    let name = line.strip_prefix("test ")?.strip_suffix(suffix)?;
    Some(name.strip_suffix(" - should panic").unwrap_or(name))
}

/// A failure must occur both on a test's result line and in the last
/// failures block. Panic text alone cannot supply either account.
fn names<'a>(lines: &[&'a str], failed: usize) -> Option<BTreeSet<&'a str>> {
    let results: Vec<_> = lines
        .iter()
        .take_while(|line| **line != "failures:")
        .filter_map(|line| result_name(line, " ... FAILED"))
        .collect();
    if results.len() != failed {
        return None;
    }
    let names: BTreeSet<_> = results.into_iter().collect();
    if names.len() != failed {
        return None;
    }
    if failed > 0 {
        let block = &lines[lines.iter().rposition(|line| *line == "failures:")? + 1..];
        let listed = block
            .iter()
            .filter(|line| !line.is_empty())
            .map(|line| line.strip_prefix("    "))
            .collect::<Option<Vec<_>>>()?;
        if listed.len() != failed || listed.into_iter().collect::<BTreeSet<_>>() != names {
            return None;
        }
    }
    Some(names)
}

fn banner(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("Running ") && line.ends_with(')') || line.starts_with("Doc-tests ")
}

fn running(line: &str) -> bool {
    line.strip_prefix("running ")
        .and_then(|running| count(running, " test"))
        .is_some_and(|(_, suffix)| matches!(suffix, "" | "s"))
}

/// Inherited stdout can contain a child harness before the first failures
/// block. Once captured output begins, the first target hint ends the suite.
fn suite_end(lines: &[&str]) -> Option<usize> {
    let mut children = 0;
    for (boundary, line) in lines.iter().enumerate() {
        if line.starts_with(TARGET) || (banner(line) && !running(lines.get(boundary + 1)?)) {
            return None;
        }
        if *line == "failures:" {
            if children != 0 {
                return None;
            }
            let hint = lines[boundary..]
                .iter()
                .position(|line| line.starts_with(TARGET))?;
            return Some(boundary + hint + 1);
        }
        if boundary > 0 && running(line) {
            children += 1;
        }
        if line.starts_with(SUMMARY) {
            if summary(line)?.1 != 0 {
                return None;
            }
            if children == 0 {
                return Some(boundary + 1);
            }
            children -= 1;
        }
    }
    None
}

fn record_suite<'a>(
    suite: &[&'a str],
    targets: &mut Vec<&'a str>,
    failures: &mut Vec<(String, String)>,
) -> Option<()> {
    let (last, rest) = suite.split_last()?;
    if !rest.first()?.starts_with("running ") {
        return None;
    }
    if summary(last).is_some_and(|(_, failed)| failed == 0) {
        names(rest, 0)?;
        return Some(());
    }
    let target = last.strip_prefix(TARGET)?;
    let key = target.strip_prefix('`')?.strip_suffix('`')?;
    let (result, accounts) = rest.split_last()?;
    let (_, failed) = summary(result)?;
    if failed == 0 {
        return None;
    }
    targets.push(target);
    for name in names(accounts, failed)? {
        failures.push((key.to_owned(), name.to_owned()));
    }
    Some(())
}

fn failures(log: &str) -> Option<Vec<(String, String)>> {
    let lines: Vec<_> = log.lines().filter(|line| !line.is_empty()).collect();
    let end = lines
        .iter()
        .rposition(|line| line.starts_with("error: ") && line.ends_with(" failed:"))?;
    let (body, report) = lines.split_at(end);
    let start = body.iter().position(|line| banner(line))?;
    if body[..start].iter().any(|line| line.starts_with("error: ")) {
        return None;
    }
    let mut targets = Vec::new();
    let mut failures = Vec::new();
    let mut remaining = &body[start..];
    while let Some((header, lines)) = remaining.split_first() {
        if !banner(header) {
            return None;
        }
        let (suite, rest) = lines.split_at(suite_end(lines)?);
        record_suite(suite, &mut targets, &mut failures)?;
        remaining = rest;
    }
    let noun = if targets.len() == 1 {
        "target"
    } else {
        "targets"
    };
    let expected = format!("error: {} {noun} failed:", targets.len());
    (report[0] == expected
        && report[1..]
            .iter()
            .copied()
            .eq(targets.iter().map(|target| format!("    {target}"))))
    .then_some(failures)
}

fn passed(log: &str, name: &str) -> bool {
    let mut summaries = log.lines().filter(|line| line.starts_with(SUMMARY));
    summaries.next().and_then(summary) == Some((1, 0))
        && summaries.next().is_none()
        && log
            .lines()
            .filter_map(|line| result_name(line, " ... ok"))
            .eq([name])
        && !log
            .lines()
            .any(|line| line.starts_with("error: ") || line.ends_with(" ... FAILED"))
}

fn failed_alone(log: &str, name: &str) -> bool {
    let Some((body, last)) = log.trim_end().rsplit_once('\n') else {
        return false;
    };
    summary(last) == Some((0, 1))
        && names(&body.lines().collect::<Vec<_>>(), 1) == Some(BTreeSet::from([name]))
}

fn retry(
    row: &Row,
    command: &mut Command,
    run: &mut impl FnMut(&mut Command) -> std::io::Result<Output>,
) -> Result<String, Refusal> {
    for attempt in 1..=row.reruns {
        let output = run(command)?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if output.status.success() && passed(&stdout, &row.test) && !stderr.contains("error: ") {
            return Ok(format!(
                "flake #{} {} passed alone on rerun {attempt}/{} ({})",
                row.issue, row.test, row.reruns, row.context
            ));
        }
        eprint!("{stdout}{stderr}");
        if output.status.code() != Some(101) || !failed_alone(&stdout, &row.test) {
            return Err(Refusal::Incomplete);
        }
    }
    Err(Refusal::Failed(row.issue, row.test.clone()))
}

fn judge(
    data: &str,
    logs: &[String],
    ci: bool,
    mut run: impl FnMut(&mut Command) -> std::io::Result<Output>,
) -> Result<Vec<String>, Refusal> {
    let rows = rows(data)?;
    let mut selected = BTreeMap::new();
    for log in logs {
        for key in failures(log).ok_or(Refusal::Incomplete)? {
            let row = rows
                .get(&key)
                .ok_or_else(|| Refusal::Unlisted(key.1.clone(), key.0.clone()))?;
            if selected.insert(key, row).is_some() {
                return Err(Refusal::Incomplete);
            }
        }
    }
    if selected.is_empty() {
        return Err(Refusal::Incomplete);
    }
    let binaries = artifacts(run(&mut build(ci))?)?;
    let commands = selected
        .values()
        .map(|row| command(row, &binaries))
        .collect::<Result<Vec<_>, _>>()?;
    selected
        .into_values()
        .zip(commands)
        .map(|(row, mut command)| retry(row, &mut command, &mut run))
        .collect()
}

pub(super) fn run(
    root: &Path,
    mut args: impl Iterator<Item = String>,
    execute: impl FnMut(&mut Command) -> std::io::Result<Output>,
) -> Result<Vec<String>, Refusal> {
    let ci = match args.next().as_deref() {
        Some("ci") => true,
        Some("verify") => false,
        _ => return Err(Refusal::Incomplete),
    };
    let data = std::fs::read_to_string(root.join("quality/quarantine.json"))?;
    let logs = args
        .map(std::fs::read_to_string)
        .collect::<Result<Vec<_>, _>>()?;
    judge(&data, &logs, ci, execute)
}

#[cfg(test)]
#[path = "quarantine/tests.rs"]
mod tests;
