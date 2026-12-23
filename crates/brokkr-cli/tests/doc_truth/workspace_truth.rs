//! Issue #365: live workspace truth checks replacing static presence
//! inventories. Every check derives its expected facts from Cargo metadata,
//! `contracts/`, `recipes/`, or `brokkr_core::policy` directly and fails when
//! a living guide drifts from the live workspace.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use brokkr_core::policy::{
    Machine, Outcome, BOOLEAN_INPUTS, COUNTER_INPUTS, DRIFT_PHASES, RULING_SEVERITIES,
    SEVERITY_INPUTS, SEVERITY_ORDER, STRATEGIES, VISIT_PREFIX,
};
use serde_json::json;
use thiserror::Error;

use crate::workspace_root::{read, workspace};

/// Extract every backticked code span from a single Markdown line or cell.
fn backtick_spans(text: &str) -> Vec<String> {
    let mut spans = Vec::new();
    let mut rest = text;
    while let Some((_, after_open)) = rest.split_once('`') {
        let Some((inside, after_close)) = after_open.split_once('`') else {
            break;
        };
        spans.push(inside.to_string());
        rest = after_close;
    }
    spans
}

/// Find the Markdown table row in `doc` whose first column equals `` `{key}` ``
/// and return its description cell.
fn layout_row_cell<'a>(doc: &'a str, key: &str) -> Option<&'a str> {
    let prefix = format!("| `{key}` |");
    doc.lines().find_map(|line| {
        let rest = line.strip_prefix(&prefix)?;
        let cell = rest.trim().strip_suffix('|')?;
        Some(cell.trim())
    })
}

/// Compare the backticked `brokkr-*` crates in `repository-layout.md`'s
/// `crates/` row against Cargo's typed workspace members.
fn crate_list_findings(layout_md: &str, expected: &BTreeSet<String>) -> Vec<String> {
    let Some(cell) = layout_row_cell(layout_md, "crates/") else {
        return vec!["docs/guides/repository-layout.md: missing `crates/` table row".to_string()];
    };
    let documented: BTreeSet<String> = backtick_spans(cell)
        .into_iter()
        .filter(|span| span.starts_with("brokkr-"))
        .collect();
    let mut findings = Vec::new();
    for missing in expected.difference(&documented) {
        findings.push(format!(
            "docs/guides/repository-layout.md: `crates/` row omits workspace crate `{missing}`"
        ));
    }
    for extra in documented.difference(expected) {
        findings.push(format!(
            "docs/guides/repository-layout.md: `crates/` row names `{extra}`, not in Cargo.toml"
        ));
    }
    findings
}

/// Parse `<family>.v<N>` into `(family, N)`.
fn parse_contract_version_span(span: &str) -> Option<(String, u32)> {
    let (family, ver) = span.rsplit_once(".v")?;
    let valid_family = !family.is_empty()
        && family
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    let num = ver.parse::<u32>().ok()?;
    valid_family.then(|| (family.to_string(), num))
}

/// Highest version number per contract family (both single-version and
/// multi-version) derived from the workspace's single shared `contracts/`
/// tree reader.
fn contract_family_ceilings(files: &BTreeSet<String>) -> BTreeMap<String, u32> {
    let mut maxima = BTreeMap::new();
    for path in files {
        let Some(stem) = path
            .strip_prefix("contracts/")
            .and_then(|name| name.strip_suffix(".schema.json"))
        else {
            continue;
        };
        if let Some((family, num)) = parse_contract_version_span(stem) {
            maxima
                .entry(family)
                .and_modify(|cur: &mut u32| *cur = (*cur).max(num))
                .or_insert(num);
        }
    }
    maxima
}

/// Check that `repository-layout.md`'s `contracts/` row names the exact live
/// highest version of every contract family (single-version and multi-version)
/// both ways and links to `versioning.md`.
fn contracts_row_findings(layout_md: &str, expected: &BTreeMap<String, u32>) -> Vec<String> {
    let Some(cell) = layout_row_cell(layout_md, "contracts/") else {
        return vec![
            "docs/guides/repository-layout.md: missing `contracts/` table row".to_string(),
        ];
    };
    let mut documented: BTreeMap<String, u32> = BTreeMap::new();
    for span in backtick_spans(cell) {
        if let Some((family, num)) = parse_contract_version_span(&span) {
            documented
                .entry(family)
                .and_modify(|cur| *cur = (*cur).max(num))
                .or_insert(num);
        }
    }
    let mut findings = Vec::new();
    for (family, max) in expected {
        match documented.get(family) {
            Some(doc_max) if doc_max == max => {}
            Some(doc_max) => findings.push(format!(
                "docs/guides/repository-layout.md: `contracts/` row names `{family}.v{doc_max}`, live tree has `{family}.v{max}`"
            )),
            None => findings.push(format!(
                "docs/guides/repository-layout.md: `contracts/` row omits contract family `{family}.v{max}`"
            )),
        }
    }
    for family in documented.keys() {
        if !expected.contains_key(family) {
            findings.push(format!(
                "docs/guides/repository-layout.md: `contracts/` row names unknown contract family `{family}`"
            ));
        }
    }
    if !cell.contains("versioning.md") {
        findings.push(
            "docs/guides/repository-layout.md: `contracts/` row does not link to versioning.md"
                .to_string(),
        );
    }
    findings
}

/// Every shipped recipe directory under `recipes/` containing `bundle.json`.
pub(super) fn workspace_recipes(root: &Path) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for entry in std::fs::read_dir(root.join("recipes")).expect("recipes/ exists") {
        let dir = entry.unwrap().path();
        if dir.join("bundle.json").is_file() {
            names.insert(dir.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    names
}

/// Compare the backticked recipe names in `repository-layout.md`'s `recipes/`
/// row against the live `recipes/*/bundle.json` set both ways.
fn recipes_row_findings(layout_md: &str, expected: &BTreeSet<String>) -> Vec<String> {
    let Some(cell) = layout_row_cell(layout_md, "recipes/") else {
        return vec!["docs/guides/repository-layout.md: missing `recipes/` table row".to_string()];
    };
    let documented: BTreeSet<String> = backtick_spans(cell)
        .into_iter()
        .filter(|span| !span.contains(' '))
        .collect();
    let mut findings = Vec::new();
    for missing in expected.difference(&documented) {
        findings.push(format!(
            "docs/guides/repository-layout.md: `recipes/` row omits recipe `{missing}`"
        ));
    }
    for extra in documented.difference(expected) {
        findings.push(format!(
            "docs/guides/repository-layout.md: `recipes/` row names `{extra}`, not in recipes/"
        ));
    }
    findings
}

/// One parsed row of `docs/guides/recipe-authoring.md`'s condition vocabulary
/// table (`| Form | Reads | Known names |`).
struct ConditionRow {
    form: String,
    reads: String,
    known_names: Vec<String>,
}

/// Expected column header labels of `docs/guides/recipe-authoring.md`'s
/// condition vocabulary table.
const EXPECTED_CONDITION_HEADER: [&str; 3] = ["Form", "Reads", "Known names"];

/// Header cells and delimiter column width of the first GFM table in
/// `## The condition vocabulary`.
struct TableHeader<'a> {
    cells: Vec<&'a str>,
    separator_columns: usize,
}

/// Parsed contents of `docs/guides/recipe-authoring.md`'s
/// `## The condition vocabulary` section in document order, preserving the
/// table header, table count, every contiguous body row, and any malformed
/// body row that does not split into three cells.
struct ConditionTable<'a> {
    header: Option<TableHeader<'a>>,
    extra_tables: usize,
    rows: Vec<ConditionRow>,
    malformed: Vec<&'a str>,
    section: &'a str,
}

/// Split one GFM table line into trimmed cells, stripping at most one optional
/// outer pipe on each side so rows without outer pipes parse identically.
fn split_table_cells(line: &str) -> Vec<&str> {
    let trimmed = line.trim();
    let inner = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    inner.split('|').map(str::trim).collect()
}

/// Does `cells` form a valid GFM table delimiter row (`:?-+:?` per cell)?
fn is_separator_cells(cells: &[&str]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|cell| {
            let core = cell.strip_prefix(':').unwrap_or(cell);
            let core = core.strip_suffix(':').unwrap_or(core);
            !core.is_empty() && core.bytes().all(|b| b == b'-')
        })
}

/// Parse the `## The condition vocabulary` section of `recipe-authoring.md`
/// by reading every contiguous GFM table block (whether or not rows carry
/// outer pipes) into header metadata, body rows in document order (`Form`,
/// `Reads`, and backticked known names), malformed rows, and the full section.
fn parse_condition_vocabulary(guide: &str) -> Option<ConditionTable<'_>> {
    let (_, after) = guide.split_once("## The condition vocabulary\n")?;
    let section = after.split("\n## ").next().unwrap_or(after);
    let lines: Vec<&str> = section.lines().collect();
    let mut header = None;
    let mut extra_tables = 0;
    let mut rows = Vec::new();
    let mut malformed = Vec::new();
    let mut index = 0;
    while index + 1 < lines.len() {
        let candidate_header = lines[index].trim();
        let candidate_sep = lines[index + 1].trim();
        let sep_cells = split_table_cells(candidate_sep);
        if candidate_header.is_empty()
            || !candidate_sep.contains('|')
            || !is_separator_cells(&sep_cells)
        {
            index += 1;
            continue;
        }
        if header.is_none() {
            header = Some(TableHeader {
                cells: split_table_cells(candidate_header),
                separator_columns: sep_cells.len(),
            });
        } else {
            extra_tables += 1;
        }
        index += 2;
        while index < lines.len() && !lines[index].trim().is_empty() {
            let trimmed = lines[index].trim();
            let cells = split_table_cells(trimmed);
            if cells.len() != 3 {
                malformed.push(trimmed);
            } else {
                rows.push(ConditionRow {
                    form: cells[0].trim_matches('`').to_string(),
                    reads: cells[1].to_string(),
                    known_names: backtick_spans(cells[2]),
                });
            }
            index += 1;
        }
    }
    Some(ConditionTable {
        header,
        extra_tables,
        rows,
        malformed,
        section,
    })
}

/// Build a minimal two-phase policy table holding one `when` predicate for
/// probing `Machine::from_table` and `Machine::evaluate`.
fn probe_table(result: &str, when: serde_json::Value) -> serde_json::Value {
    json!({
        "schema": "forge.phase-machine/v2",
        "phases": ["work", "done"],
        "initial": "work",
        "terminal": ["done"],
        "rules": [
            {
                "id": "PROBE",
                "from": "work",
                "result": result,
                "when": when,
                "next": "done",
                "reason": "probe"
            }
        ]
    })
}

/// Probe `Machine::from_table` with a `blocked_by_in` rule holding `blocker`.
fn policy_accepts_blocker(blocker: &str) -> bool {
    Machine::from_table(&probe_table(
        "blocked",
        json!({ "blocked_by_in": [blocker] }),
    ))
    .is_ok()
}

/// Typed error when probing `brokkr_core::policy` for a severity condition's
/// boundary behaviour (decision 0071 ruling 8).
#[derive(Debug, PartialEq, Eq, Error)]
enum SeverityProbeError {
    #[error(
        "brokkr_core::policy: {axis}_{suffix} evaluated to unexpected (below, equal, above) = {triple:?}"
    )]
    UnexpectedBoundary {
        axis: &'static str,
        suffix: &'static str,
        triple: (bool, bool, bool),
    },
}

/// Map a live `(below, equal, above)` boundary probe triple to the English
/// `Reads` comparison wording for `<axis>_{suffix}`.
fn classify_severity_reads(
    axis: &'static str,
    suffix: &'static str,
    triple: (bool, bool, bool),
) -> Result<&'static str, SeverityProbeError> {
    match triple {
        (false, false, true) => Ok("severity strictly above the threshold"),
        (false, true, true) => Ok("severity at or above the threshold"),
        (true, true, false) => Ok("severity at or below the threshold"),
        (true, false, false) => Ok("severity strictly below the threshold"),
        other => Err(SeverityProbeError::UnexpectedBoundary {
            axis,
            suffix,
            triple: other,
        }),
    }
}

/// Probe `Machine::evaluate` for `{axis}_{suffix}: threshold` against `actual`,
/// binding `conditions.rs`'s `SeverityBound::holds` live.
fn policy_severity_holds(axis: &str, suffix: &str, threshold: &str, actual: &str) -> bool {
    let table = probe_table("complete", json!({ format!("{axis}_{suffix}"): threshold }));
    let machine = Machine::from_table(&table).expect("severity probe table parses");
    let inputs = serde_json::Map::from_iter([(
        axis.to_string(),
        serde_json::Value::String(actual.to_string()),
    )]);
    match machine.evaluate("work", "complete", &inputs) {
        Outcome::Ruling { .. } => true,
        Outcome::Unmatched => false,
        other => panic!("severity probe returned unexpected outcome: {other:?}"),
    }
}

/// Derive the expected `Reads` comparison wording for `<axis>_{suffix}` from
/// live `Machine::evaluate` boundary probes `(below, equal, above)`.
fn live_severity_reads(suffix: &'static str) -> Result<&'static str, SeverityProbeError> {
    let axis = SEVERITY_INPUTS[0];
    let [below, equal, above] = [SEVERITY_ORDER[1], SEVERITY_ORDER[2], SEVERITY_ORDER[3]];
    let triple = (
        policy_severity_holds(axis, suffix, equal, below),
        policy_severity_holds(axis, suffix, equal, equal),
        policy_severity_holds(axis, suffix, equal, above),
    );
    classify_severity_reads(axis, suffix, triple)
}

/// Bind every row's `Reads` cell to be non-empty and pin `<axis>_above` and
/// `<axis>_at_most` comparison wording to live `Machine::evaluate` semantics.
fn check_reads_semantics(rows: &[ConditionRow], findings: &mut Vec<String>) {
    let mut expected_severity = BTreeMap::new();
    for (form, suffix) in [("<axis>_above", "above"), ("<axis>_at_most", "at_most")] {
        match live_severity_reads(suffix) {
            Ok(expected) => {
                expected_severity.insert(form, expected);
            }
            Err(err) => findings.push(err.to_string()),
        }
    }
    for row in rows {
        if row.reads.is_empty() {
            findings.push(format!(
                "docs/guides/recipe-authoring.md: condition `{}` has an empty Reads cell",
                row.form
            ));
        }
        if let Some(&expected) = expected_severity.get(row.form.as_str()) {
            if row.reads != expected {
                findings.push(format!(
                    "docs/guides/recipe-authoring.md: condition `{}` Reads says '{}', live core evaluates as '{expected}'",
                    row.form, row.reads
                ));
            }
        }
    }
}

/// Format an ordered list of backticked vocabulary words separated by ` · `.
fn ordered_axis(words: &[&str]) -> String {
    words
        .iter()
        .map(|word| format!("`{word}`"))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Validate the condition vocabulary table's header labels, delimiter column
/// count, table cardinality, and row cell widths. Returns `false` when no
/// table was found in the section.
fn check_table_structure(parsed: &ConditionTable<'_>, findings: &mut Vec<String>) -> bool {
    let Some(header) = &parsed.header else {
        findings.push(
            "docs/guides/recipe-authoring.md: missing condition vocabulary table".to_string(),
        );
        return false;
    };
    if header.cells.as_slice() != EXPECTED_CONDITION_HEADER {
        findings.push(format!(
            "docs/guides/recipe-authoring.md: condition vocabulary table header is {:?}, expected {EXPECTED_CONDITION_HEADER:?}",
            header.cells
        ));
    }
    if header.separator_columns != EXPECTED_CONDITION_HEADER.len() {
        findings.push(format!(
            "docs/guides/recipe-authoring.md: condition vocabulary table separator has {} columns, expected {}",
            header.separator_columns,
            EXPECTED_CONDITION_HEADER.len()
        ));
    }
    if parsed.extra_tables > 0 {
        let total = parsed.extra_tables + 1;
        findings.push(format!(
            "docs/guides/recipe-authoring.md: condition vocabulary section contains {total} tables, expected 1"
        ));
    }
    for line in &parsed.malformed {
        findings.push(format!(
            "docs/guides/recipe-authoring.md: malformed condition vocabulary table row: `{line}`"
        ));
    }
    true
}

/// Compare `recipe-authoring.md`'s condition vocabulary and ordered severity
/// axes against `brokkr_core::policy`'s live constants and table loader.
/// Completeness of `blocked_by_in` against `BLOCKERS` is additionally bound
/// both ways in `brokkr_core::policy::tests::blocked_by_in_guide_lists_every_blocker_and_no_other`.
fn condition_vocabulary_findings(guide: &str) -> Vec<String> {
    let Some(parsed) = parse_condition_vocabulary(guide) else {
        return vec![
            "docs/guides/recipe-authoring.md: missing `## The condition vocabulary` section"
                .to_string(),
        ];
    };
    let mut findings = Vec::new();
    if !check_table_structure(&parsed, &mut findings) {
        return findings;
    }
    let expected_rows: [(&str, &[&str]); 6] = [
        ("bare name", &BOOLEAN_INPUTS),
        ("strategy_in", &STRATEGIES),
        ("drift_in", &DRIFT_PHASES),
        ("<counter>_gte", &COUNTER_INPUTS),
        ("<axis>_above", &SEVERITY_INPUTS),
        ("<axis>_at_most", &SEVERITY_INPUTS),
    ];
    let visit_key = format!("{VISIT_PREFIX}<phase>_gte");
    let known_forms: BTreeSet<&str> = expected_rows
        .iter()
        .map(|(form, _)| *form)
        .chain(["blocked_by_in", visit_key.as_str()])
        .collect();
    let mut seen_forms = BTreeSet::new();
    for row in &parsed.rows {
        if !seen_forms.insert(row.form.as_str()) {
            findings.push(format!(
                "docs/guides/recipe-authoring.md: duplicate condition vocabulary row `{}`",
                row.form
            ));
        } else if !known_forms.contains(row.form.as_str()) {
            findings.push(format!(
                "docs/guides/recipe-authoring.md: condition vocabulary names unknown form `{}`",
                row.form
            ));
        }
    }
    for (form, expected) in expected_rows {
        let expected_vec: Vec<String> = expected.iter().map(|s| (*s).to_string()).collect();
        let mut seen = false;
        for row in parsed.rows.iter().filter(|row| row.form == form) {
            seen = true;
            if row.known_names != expected_vec {
                findings.push(format!(
                    "docs/guides/recipe-authoring.md: condition `{form}` lists {:?}, live core has {expected_vec:?}",
                    row.known_names
                ));
            }
        }
        if !seen {
            findings.push(format!(
                "docs/guides/recipe-authoring.md: condition vocabulary omits `{form}`"
            ));
        }
    }
    check_reads_semantics(&parsed.rows, &mut findings);
    check_blockers_and_axes(&parsed.rows, &visit_key, parsed.section, &mut findings);
    findings
}

fn check_blockers_and_axes(
    rows: &[ConditionRow],
    visit_key: &str,
    section: &str,
    findings: &mut Vec<String>,
) {
    let blocker_rows: Vec<&ConditionRow> = rows
        .iter()
        .filter(|row| row.form == "blocked_by_in" && !row.known_names.is_empty())
        .collect();
    if blocker_rows.is_empty() {
        findings.push(
            "docs/guides/recipe-authoring.md: condition vocabulary omits `blocked_by_in`"
                .to_string(),
        );
    } else {
        for blocker in blocker_rows.iter().flat_map(|row| &row.known_names) {
            if !policy_accepts_blocker(blocker) {
                findings.push(format!(
                    "docs/guides/recipe-authoring.md: `blocked_by_in` names `{blocker}`, which Machine::from_table refuses"
                ));
            }
        }
        if policy_accepts_blocker("__unknown_blocker__") {
            findings.push("Machine::from_table admitted an unknown blocker".to_string());
        }
    }
    if !rows.iter().any(|row| row.form == visit_key) {
        findings.push(format!(
            "docs/guides/recipe-authoring.md: condition vocabulary omits `{visit_key}`"
        ));
    }
    let normalized = section.split_whitespace().collect::<Vec<_>>().join(" ");
    let expected_severity = format!("lowest to highest, is {}.", ordered_axis(&SEVERITY_ORDER));
    if !normalized.contains(&expected_severity) {
        findings.push(format!(
            "docs/guides/recipe-authoring.md: severity axis does not match ordered `{expected_severity}`"
        ));
    }
    let expected_ruling = format!("which is {}.", ordered_axis(&RULING_SEVERITIES));
    if !normalized.contains(&expected_ruling) {
        findings.push(format!(
            "docs/guides/recipe-authoring.md: ruling severity list does not match ordered `{expected_ruling}`"
        ));
    }
}

/// English number word for small live counts in prose.
pub(crate) fn english_count(n: usize) -> String {
    match n {
        1 => "one",
        2 => "two",
        3 => "three",
        4 => "four",
        5 => "five",
        6 => "six",
        7 => "seven",
        8 => "eight",
        9 => "nine",
        10 => "ten",
        11 => "eleven",
        12 => "twelve",
        13 => "thirteen",
        14 => "fourteen",
        15 => "fifteen",
        16 => "sixteen",
        17 => "seventeen",
        18 => "eighteen",
        19 => "nineteen",
        20 => "twenty",
        other => return other.to_string(),
    }
    .to_string()
}

/// Count Brokkr-only recipes live from `recipes/*/bundle.json` using
/// `portable_recipes::portable_names` as the single home of portable recipes.
fn brokkr_only_recipe_count(root: &Path) -> usize {
    let recipes = workspace_recipes(root);
    let portable = crate::portable_recipes::portable_names();
    let portable_seen = portable
        .iter()
        .filter(|name| recipes.contains(**name))
        .count();
    assert_eq!(portable_seen, portable.len(), "portable recipes missing");
    recipes.len() - portable_seen
}

#[test]
fn repository_layout_lists_every_workspace_crate() {
    let expected = crate::layering::workspace_member_names();
    let findings = crate_list_findings(&read("docs/guides/repository-layout.md"), &expected);
    assert_eq!(findings, Vec::<String>::new());
}

#[test]
fn repository_layout_contracts_row_matches_every_family_in_tree() {
    let expected = contract_family_ceilings(&crate::contracts_tree::files(&workspace()));
    let findings = contracts_row_findings(&read("docs/guides/repository-layout.md"), &expected);
    assert_eq!(findings, Vec::<String>::new());
}

#[test]
fn repository_layout_recipes_row_lists_every_shipped_recipe() {
    let expected = workspace_recipes(&workspace());
    let findings = recipes_row_findings(&read("docs/guides/repository-layout.md"), &expected);
    assert_eq!(findings, Vec::<String>::new());
}

#[test]
fn recipe_authoring_condition_vocabulary_matches_brokkr_core() {
    let findings = condition_vocabulary_findings(&read("docs/guides/recipe-authoring.md"));
    assert_eq!(findings, Vec::<String>::new());
}

#[test]
fn quickstart_brokkr_only_recipe_count_matches_recipes_dir() {
    let brokkr_only = brokkr_only_recipe_count(&workspace());
    let word = english_count(brokkr_only);
    let quickstart = read("docs/guides/quickstart.md");
    let normalized = quickstart.split_whitespace().collect::<Vec<_>>().join(" ");
    let expected = format!("The other {word} recipes in Brokkr's `recipes/` are **Brokkr-only**");
    assert!(
        normalized.contains(&expected),
        "docs/guides/quickstart.md drifted from live Brokkr-only recipe count ({brokkr_only}); expected `{expected}`"
    );
}

#[test]
fn workspace_truth_controls_fail_on_drift() {
    let expected_crates = BTreeSet::from(["brokkr-core".to_string(), "brokkr-cli".to_string()]);
    let missing_crate = "| `crates/` | `brokkr-core` · `brokkr-ghost` |\n";
    assert_eq!(
        crate_list_findings(missing_crate, &expected_crates),
        vec![
            "docs/guides/repository-layout.md: `crates/` row omits workspace crate `brokkr-cli`",
            "docs/guides/repository-layout.md: `crates/` row names `brokkr-ghost`, not in Cargo.toml",
        ]
    );

    let expected_contracts =
        BTreeMap::from([("realms".to_string(), 9), ("work-order".to_string(), 1)]);
    let stale_contracts = "| `contracts/` | `realms.v4` · `ghost.v1` |\n";
    assert_eq!(
        contracts_row_findings(stale_contracts, &expected_contracts),
        vec![
            "docs/guides/repository-layout.md: `contracts/` row names `realms.v4`, live tree has `realms.v9`",
            "docs/guides/repository-layout.md: `contracts/` row omits contract family `work-order.v1`",
            "docs/guides/repository-layout.md: `contracts/` row names unknown contract family `ghost`",
            "docs/guides/repository-layout.md: `contracts/` row does not link to versioning.md",
        ]
    );

    let expected_recipes = BTreeSet::from(["fast".to_string(), "triage".to_string()]);
    let stale_recipes = "| `recipes/` | The library (`fast`, `ghost`). `brokkr init` |\n";
    assert_eq!(
        recipes_row_findings(stale_recipes, &expected_recipes),
        vec![
            "docs/guides/repository-layout.md: `recipes/` row omits recipe `triage`",
            "docs/guides/repository-layout.md: `recipes/` row names `ghost`, not in recipes/",
        ]
    );

    let guide = read("docs/guides/recipe-authoring.md");
    let stripped = guide
        .lines()
        .filter(|line| !line.starts_with("| `drift_in` |"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        condition_vocabulary_findings(&stripped),
        vec!["docs/guides/recipe-authoring.md: condition vocabulary omits `drift_in`"]
    );

    let swapped = guide
        .replacen(
            "`none` · `info` · `low` ·\n`medium` · `high` · `critical`",
            "`none` · `info` · `critical` ·\n`medium` · `high` · `low`",
            1,
        )
        .replacen(
            "`normal` · `flagged` · `hard`",
            "`hard` · `flagged` · `normal`",
            1,
        );
    assert_ne!(swapped, guide, "control must mutate the severity axes");
    assert_eq!(
        condition_vocabulary_findings(&swapped),
        vec![
            "docs/guides/recipe-authoring.md: severity axis does not match ordered `lowest to highest, is `none` · `info` · `low` · `medium` · `high` · `critical`.`",
            "docs/guides/recipe-authoring.md: ruling severity list does not match ordered `which is `normal` · `flagged` · `hard`.`",
        ]
    );
}

#[test]
fn condition_vocabulary_reads_cell_fails_on_drift() {
    let guide = read("docs/guides/recipe-authoring.md");
    let cases = [
        (
            "severity strictly above the threshold",
            "severity at or above the threshold",
            "docs/guides/recipe-authoring.md: condition `<axis>_above` Reads says 'severity at or above the threshold', live core evaluates as 'severity strictly above the threshold'",
        ),
        (
            "severity at or below the threshold",
            "severity strictly below the threshold",
            "docs/guides/recipe-authoring.md: condition `<axis>_at_most` Reads says 'severity strictly below the threshold', live core evaluates as 'severity at or below the threshold'",
        ),
        (
            "| numeric threshold |",
            "| |",
            "docs/guides/recipe-authoring.md: condition `<counter>_gte` has an empty Reads cell",
        ),
    ];
    for (from, to, expected) in cases {
        let mutated = guide.replacen(from, to, 1);
        assert_ne!(mutated, guide, "control must mutate `{from}`");
        assert_eq!(condition_vocabulary_findings(&mutated), vec![expected]);
    }
}

#[test]
fn condition_vocabulary_rejects_duplicate_unknown_and_malformed_rows() {
    let guide = read("docs/guides/recipe-authoring.md");
    let original_above =
        "| `<axis>_above` | severity strictly above the threshold | `max_residual_severity` |";
    let wrong_above =
        "| `<axis>_above` | severity at or above the threshold | `max_residual_severity` |";
    let extra_row =
        "| `<axis>_below` | severity strictly below the threshold | `max_residual_severity` |";
    let malformed_row = "| `<axis>_above` | severity at | or above | `max_residual_severity` |";
    let cases: [(&str, Vec<String>); 4] = [
        (
            wrong_above,
            vec![
                "docs/guides/recipe-authoring.md: duplicate condition vocabulary row `<axis>_above`"
                    .to_string(),
                "docs/guides/recipe-authoring.md: condition `<axis>_above` Reads says 'severity at or above the threshold', live core evaluates as 'severity strictly above the threshold'"
                    .to_string(),
            ],
        ),
        (
            original_above,
            vec![
                "docs/guides/recipe-authoring.md: duplicate condition vocabulary row `<axis>_above`"
                    .to_string(),
            ],
        ),
        (
            extra_row,
            vec![
                "docs/guides/recipe-authoring.md: condition vocabulary names unknown form `<axis>_below`"
                    .to_string(),
            ],
        ),
        (
            malformed_row,
            vec![format!(
                "docs/guides/recipe-authoring.md: malformed condition vocabulary table row: `{malformed_row}`"
            )],
        ),
    ];
    for (prepended, expected) in cases {
        let mutated = guide.replacen(original_above, &format!("{prepended}\n{original_above}"), 1);
        assert_ne!(mutated, guide, "control must prepend `{prepended}`");
        assert_eq!(condition_vocabulary_findings(&mutated), expected);
    }
}

#[test]
fn condition_vocabulary_rejects_pipeless_rows_and_header_drift() {
    let guide = read("docs/guides/recipe-authoring.md");
    let pipeless_above =
        "`<axis>_above` | severity at or above the threshold | `max_residual_severity`";
    let anchor_above =
        "| `<axis>_above` | severity strictly above the threshold | `max_residual_severity` |";
    let anchor_at_most =
        "| `<axis>_at_most` | severity at or below the threshold | `max_residual_severity` |";
    let header_and_sep = "| Form | Reads | Known names |\n|---|---|---|";
    let dup_msg =
        "docs/guides/recipe-authoring.md: duplicate condition vocabulary row `<axis>_above`";
    let reads_msg = "docs/guides/recipe-authoring.md: condition `<axis>_above` Reads says 'severity at or above the threshold', live core evaluates as 'severity strictly above the threshold'";
    let cases = [
        (
            anchor_above,
            format!("{pipeless_above}\n{anchor_above}"),
            vec![dup_msg, reads_msg],
        ),
        (
            anchor_at_most,
            format!("{anchor_at_most}\n{pipeless_above}"),
            vec![dup_msg, reads_msg],
        ),
        (
            "| Form | Reads | Known names |",
            "| Form | Known names | Reads |".to_string(),
            vec![
                "docs/guides/recipe-authoring.md: condition vocabulary table header is [\"Form\", \"Known names\", \"Reads\"], expected [\"Form\", \"Reads\", \"Known names\"]",
            ],
        ),
        (
            header_and_sep,
            "| Form | Reads | Known names |\n|---|---|".to_string(),
            vec![
                "docs/guides/recipe-authoring.md: condition vocabulary table separator has 2 columns, expected 3",
            ],
        ),
        (
            anchor_at_most,
            format!("{anchor_at_most}\n\nForm | Reads | Known names\n---|---|---\n{pipeless_above}"),
            vec![
                "docs/guides/recipe-authoring.md: condition vocabulary section contains 2 tables, expected 1",
                dup_msg,
                reads_msg,
            ],
        ),
        (
            header_and_sep,
            "| Form | Reads | Known names |".to_string(),
            vec!["docs/guides/recipe-authoring.md: missing condition vocabulary table"],
        ),
    ];
    for (needle, replacement, expected) in cases {
        let mutated = guide.replacen(needle, &replacement, 1);
        assert_ne!(mutated, guide, "control must mutate `{needle}`");
        assert_eq!(condition_vocabulary_findings(&mutated), expected);
    }
}

#[test]
fn severity_reads_classifier_binds_every_boundary_arm_and_error() {
    let axis = SEVERITY_INPUTS[0];
    let expected_arms = [
        (
            (false, false, true),
            "severity strictly above the threshold",
        ),
        ((false, true, true), "severity at or above the threshold"),
        ((true, true, false), "severity at or below the threshold"),
        (
            (true, false, false),
            "severity strictly below the threshold",
        ),
    ];
    for (triple, expected) in expected_arms {
        assert_eq!(classify_severity_reads(axis, "above", triple), Ok(expected));
    }
    let bad = (false, false, false);
    let err = classify_severity_reads(axis, "above", bad)
        .expect_err("non-monotonic severity boundary must refuse");
    assert_eq!(
        err,
        SeverityProbeError::UnexpectedBoundary {
            axis,
            suffix: "above",
            triple: bad,
        }
    );
    assert_eq!(
        err.to_string(),
        format!(
            "brokkr_core::policy: {axis}_above evaluated to unexpected (below, equal, above) = {bad:?}"
        )
    );
}

fn is_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn has_ident_boundaries(haystack: &str, start: usize, end: usize) -> bool {
    let left_ok = haystack[..start]
        .chars()
        .next_back()
        .is_none_or(|c| !is_ident_char(c));
    let right_ok = haystack[end..]
        .chars()
        .next()
        .is_none_or(|c| !is_ident_char(c));
    left_ok && right_ok
}

fn contains_whole_ident(haystack: &str, ident: &str) -> bool {
    if ident.is_empty() {
        return false;
    }
    let mut offset = 0;
    while let Some(rel) = haystack[offset..].find(ident) {
        let start = offset + rel;
        let end = start + ident.len();
        if has_ident_boundaries(haystack, start, end) {
            return true;
        }
        let step = haystack[start..].chars().next().map_or(1, char::len_utf8);
        offset = start + step;
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StreamKind {
    Stderr,
    Stdout,
}

fn find_whole_tokens<T: Copy>(text: &str, patterns: &[(&str, T)]) -> Vec<(usize, usize, T)> {
    let mut found = Vec::new();
    let mut pos = 0;
    while pos < text.len() {
        let matched = patterns.iter().find_map(|&(pat, tag)| {
            let end = pos + pat.len();
            (text[pos..].starts_with(pat) && has_ident_boundaries(text, pos, end))
                .then_some((end, tag))
        });
        if let Some((end, tag)) = matched {
            found.push((pos, end, tag));
            pos = end;
        } else {
            pos += text[pos..].chars().next().map_or(1, char::len_utf8);
        }
    }
    found
}

fn find_stream_mentions(norm: &str) -> Vec<(usize, usize, StreamKind)> {
    const STREAM_TOKENS: &[(&str, StreamKind)] = &[
        ("standard output", StreamKind::Stdout),
        ("standard out", StreamKind::Stdout),
        ("stdout", StreamKind::Stdout),
        ("fd 1", StreamKind::Stdout),
        ("fd1", StreamKind::Stdout),
        ("standard error", StreamKind::Stderr),
        ("standard err", StreamKind::Stderr),
        ("stderr", StreamKind::Stderr),
        ("fd 2", StreamKind::Stderr),
        ("fd2", StreamKind::Stderr),
    ];
    find_whole_tokens(norm, STREAM_TOKENS)
}

fn is_empty_stdout_phrase(norm: &str, start: usize, end: usize) -> bool {
    const EMPTY_AFTER: &[&str] = &[
        "empty",
        "stays empty",
        "remains empty",
        "is empty",
        "left empty",
        "unused",
    ];
    const EMPTY_BEFORE: &[&str] = &[
        "nothing on",
        "nothing to",
        "nothing is written to",
        "nothing is printed to",
        "nothing is printed on",
        "does not write to",
        "does not print to",
        "without writing to",
        "without printing to",
        "not on",
        "not to",
    ];
    let after = norm[end..].trim_start();
    if let Some(rest) = EMPTY_AFTER.iter().find_map(|phrase| {
        let tail = after.strip_prefix(phrase)?;
        tail.chars()
            .next()
            .is_none_or(|c| !is_ident_char(c))
            .then_some(tail.trim_start())
    }) {
        return !rest.starts_with("except");
    }
    let before = norm[..start].trim_end();
    let negated_before = EMPTY_BEFORE.iter().any(|phrase| {
        before
            .strip_suffix(phrase)
            .is_some_and(|head| head.chars().next_back().is_none_or(|c| !is_ident_char(c)))
    });
    negated_before && !after.starts_with("except")
}

fn attributing_streams(norm: &str) -> Vec<(usize, usize, StreamKind)> {
    find_stream_mentions(norm)
        .into_iter()
        .filter(|&(start, end, kind)| {
            kind == StreamKind::Stderr || !is_empty_stdout_phrase(norm, start, end)
        })
        .collect()
}

fn split_contrasting_subclauses(clause: &str) -> Vec<&str> {
    const BREAKS: &[(&str, ())] = &[("while", ()), ("whereas", ()), ("but", ())];
    let mut parts = Vec::new();
    let mut seg_start = 0;
    for (start, end, ()) in find_whole_tokens(clause, BREAKS) {
        parts.push(&clause[seg_start..start]);
        seg_start = end;
    }
    parts.push(&clause[seg_start..]);
    parts
}

fn id_line_attributed_to_stderr(clauses: &[String]) -> bool {
    let id_clauses: Vec<&str> = clauses
        .iter()
        .map(String::as_str)
        .filter(|clause| clause.contains("queued entry <id>"))
        .collect();
    !id_clauses.is_empty()
        && id_clauses.into_iter().all(|clause| {
            split_contrasting_subclauses(clause)
                .into_iter()
                .filter(|sub| sub.contains("queued entry <id>"))
                .all(|sub| {
                    let streams = attributing_streams(sub);
                    streams.iter().any(|&(_, _, k)| k == StreamKind::Stderr)
                        && streams.iter().all(|&(_, _, k)| k != StreamKind::Stdout)
                })
        })
}

fn queue_add_stderr_doc_findings(guide: &str) -> Vec<String> {
    let mut lines = guide.lines().peekable();
    let mut bullet = Vec::new();
    while let Some(line) = lines.next() {
        if line
            .trim_start()
            .starts_with("- `queue add --store fs:<dir>`")
        {
            bullet.push(line.trim());
            while let Some(&next) = lines.peek() {
                let trimmed = next.trim();
                if trimmed.is_empty() || trimmed.starts_with("- ") {
                    break;
                }
                bullet.push(trimmed);
                lines.next();
            }
            break;
        }
    }
    if bullet.is_empty() {
        return vec![
            "docs/guides/journal-and-verification.md: missing `queue add --store fs:<dir>` bullet"
                .into(),
        ];
    }
    let text = bullet.join(" ");
    let clauses: Vec<String> = text
        .split(['.', ';'])
        .map(|clause| clause.replace('`', "").to_ascii_lowercase())
        .collect();
    let mut findings = Vec::new();
    if text.contains("printing on `stderr` only") {
        findings.push(
            "docs/guides/journal-and-verification.md: `queue add --store fs:<dir>` bullet still claims stderr prints only the unjournaled-reason notice"
                .into(),
        );
    }
    let attributes_output_to_stdout = clauses.iter().any(|clause| {
        let mentions_output = clause.contains("queued entry <id>")
            || clause.contains("notice")
            || clause.contains("not journaled");
        mentions_output
            && attributing_streams(clause)
                .into_iter()
                .any(|(_, _, kind)| kind == StreamKind::Stdout)
    });
    if attributes_output_to_stdout {
        findings.push(
            "docs/guides/journal-and-verification.md: `queue add --store fs:<dir>` bullet attributes output to stdout instead of stderr"
                .into(),
        );
    }
    for required in ["not journaled on that store backend", "`queued entry <id>`"] {
        if !text.contains(required) {
            findings.push(format!(
                "docs/guides/journal-and-verification.md: `queue add --store fs:<dir>` bullet omits `{required}`"
            ));
        }
    }
    if text.contains("`queued entry <id>`") && !id_line_attributed_to_stderr(&clauses) {
        findings.push(
            "docs/guides/journal-and-verification.md: `queue add --store fs:<dir>` bullet does not attribute `queued entry <id>` to `stderr`"
                .into(),
        );
    }
    findings
}

fn expect_message_names_var(window: &str, env_var: &str) -> bool {
    let Some((_, after_expect)) = window.split_once("live_pg_config().expect(") else {
        return false;
    };
    let Some(lit) = after_expect.trim_start().strip_prefix('"') else {
        return false;
    };
    let mut escaped = false;
    for (idx, ch) in lit.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '"' => return contains_whole_ident(&lit[..idx], env_var),
            _ => {}
        }
    }
    false
}

fn pg_live_ignored_test_guards(src: &str) -> (Vec<String>, Vec<String>, Vec<String>) {
    let lines: Vec<&str> = src.lines().collect();
    let (mut early_return, mut fail_without_url, mut unknown) =
        (Vec::new(), Vec::new(), Vec::new());
    let (mut saw_test, mut saw_ignore) = (false, false);
    for (idx, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed == "#[test]" {
            saw_test = true;
            continue;
        }
        if trimmed.starts_with("#[ignore") {
            saw_ignore = true;
            continue;
        }
        if trimmed.starts_with("#[") || trimmed.starts_with("///") || trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("fn ") {
            if saw_test && saw_ignore {
                let name = rest.split('(').next().unwrap_or("").trim().to_string();
                let window = lines[idx..lines.len().min(idx + 8)]
                    .iter()
                    .map(|l| l.trim())
                    .collect::<Vec<_>>()
                    .join(" ");
                if window.contains("= live_pg_config() else { return; }") {
                    early_return.push(name);
                } else if expect_message_names_var(&window, "BROKKR_TEST_PG_URL") {
                    fail_without_url.push(name);
                } else {
                    unknown.push(name);
                }
            }
        }
        saw_test = false;
        saw_ignore = false;
    }
    (early_return, fail_without_url, unknown)
}

fn pg_live_module_doc_findings(src: &str) -> Vec<String> {
    let doc = src
        .lines()
        .take_while(|line| line.starts_with("//!"))
        .map(|line| line.trim_start_matches("//!").trim())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut findings = Vec::new();
    let clauses: Vec<&str> = doc.split(';').collect();
    let Some(&clean_clause) = clauses.iter().find(|c| c.contains("return cleanly")) else {
        return vec![
            "crates/brokkr-store-pg/tests/pg_live.rs: module doc missing `return cleanly` clause"
                .into(),
        ];
    };
    let Some(&fail_clause) = clauses
        .iter()
        .find(|c| c.contains("fails naming `BROKKR_TEST_PG_URL`"))
    else {
        return vec![
            "crates/brokkr-store-pg/tests/pg_live.rs: module doc missing `fails naming BROKKR_TEST_PG_URL` clause"
                .into(),
        ];
    };
    let (early_return, fail_without_url, unknown) = pg_live_ignored_test_guards(src);
    if early_return.is_empty() && fail_without_url.is_empty() && unknown.is_empty() {
        return vec![
            "crates/brokkr-store-pg/tests/pg_live.rs: found no #[ignore] tests to match against module doc"
                .into(),
        ];
    }
    for name in unknown {
        findings.push(format!(
            "crates/brokkr-store-pg/tests/pg_live.rs: unrecognized live_pg_config guard in ignored test `{name}`"
        ));
    }
    for name in early_return {
        let token = format!("`{name}`");
        if !clean_clause.contains(&token) {
            findings.push(format!(
                "crates/brokkr-store-pg/tests/pg_live.rs: module doc omits early-returning ignored test {token} from its clean-return clause"
            ));
        }
    }
    for name in fail_without_url {
        let token = format!("`{name}`");
        if !fail_clause.contains(&token) {
            findings.push(format!(
                "crates/brokkr-store-pg/tests/pg_live.rs: module doc omits failing ignored test {token} from its failure clause"
            ));
        }
    }
    findings
}

#[test]
fn journal_guide_queue_add_stderr_matches_cli() {
    let findings = queue_add_stderr_doc_findings(&read("docs/guides/journal-and-verification.md"));
    assert_eq!(findings, Vec::<String>::new());
}

#[test]
fn pg_live_module_doc_matches_ignored_test_guards() {
    let findings = pg_live_module_doc_findings(&read("crates/brokkr-store-pg/tests/pg_live.rs"));
    assert_eq!(findings, Vec::<String>::new());
}

#[test]
fn journal_guide_queue_add_stderr_rejects_stdout_and_unattributed_id() {
    let guide = read("docs/guides/journal-and-verification.md");
    let stdout_finding = "docs/guides/journal-and-verification.md: `queue add --store fs:<dir>` bullet attributes output to stdout instead of stderr";
    let id_finding = "docs/guides/journal-and-verification.md: `queue add --store fs:<dir>` bullet does not attribute `queued entry <id>` to `stderr`";
    let cases: &[(&str, &[&str])] = &[
        (
            "and `queued entry <id>` on `stdout`.",
            &[stdout_finding, id_finding],
        ),
        (
            "and `queued entry <id>` on standard out.",
            &[stdout_finding, id_finding],
        ),
        (
            "and `queued entry <id>` on standard output.",
            &[stdout_finding, id_finding],
        ),
        (
            "and `queued entry <id>` on fd 1.",
            &[stdout_finding, id_finding],
        ),
        (
            ", while `queued entry <id>` is printed to `fd 1`.",
            &[stdout_finding, id_finding],
        ),
        (". It also prints `queued entry <id>`.", &[id_finding]),
        (
            ", while `queued entry <id>` is printed separately.",
            &[id_finding],
        ),
        (
            "alongside\n  `queued entry <id>`. The notice is written to `stdout`.",
            &[stdout_finding],
        ),
        (
            "alongside\n  `queued entry <id>`. Leave `stdout` empty except for `queued entry <id>`.",
            &[stdout_finding, id_finding],
        ),
    ];
    for (replacement, expected) in cases {
        let mutated = guide.replacen("alongside\n  `queued entry <id>`.", replacement, 1);
        assert_ne!(mutated, guide, "control must mutate queue add bullet");
        let expected_vec: Vec<String> = expected.iter().map(|s| (*s).to_string()).collect();
        assert_eq!(
            queue_add_stderr_doc_findings(&mutated),
            expected_vec,
            "unexpected findings for replacement: {replacement}"
        );
    }
    let notice_on_stdout = guide.replacen(
        "printing a `stderr` notice",
        "printing a `stdout` notice",
        1,
    );
    assert_ne!(notice_on_stdout, guide);
    assert_eq!(
        queue_add_stderr_doc_findings(&notice_on_stdout),
        vec![stdout_finding.to_string(), id_finding.to_string()]
    );
}

#[test]
fn journal_guide_queue_add_stderr_allows_truthful_empty_stdout_note() {
    let guide = read("docs/guides/journal-and-verification.md");
    for replacement in [
        "alongside\n  `queued entry <id>`. Leave `stdout` empty.",
        "alongside\n  `queued entry <id>`. This leaves standard output empty.",
        "alongside\n  `queued entry <id>`, leaving `stdout` empty.",
    ] {
        let mutated = guide.replacen("alongside\n  `queued entry <id>`.", replacement, 1);
        assert_ne!(mutated, guide, "control must mutate queue add bullet");
        assert_eq!(
            queue_add_stderr_doc_findings(&mutated),
            Vec::<String>::new(),
            "truthful empty-stdout note must pass: {replacement}"
        );
    }
}

#[test]
fn pg_live_module_doc_rejects_expect_naming_another_variable() {
    let src = read("crates/brokkr-store-pg/tests/pg_live.rs");
    let original = "live_pg_config().expect(\"set BROKKR_TEST_PG_URL to run this ignored live PostgreSQL test\")";
    let expected = "crates/brokkr-store-pg/tests/pg_live.rs: unrecognized live_pg_config guard in ignored test `live_pg_queue_merge_releases_merged_wait_and_survives_reread`";
    for replacement in [
        "live_pg_config().expect(\"set TEST_DATABASE_URL to run this ignored live PostgreSQL test\")",
        "live_pg_config().expect(\"set TEST_DATABASE_URL\") /* BROKKR_TEST_PG_URL */",
        "live_pg_config().expect(\"set BROKKR_TEST_PG_URL_FILE to run this ignored live PostgreSQL test\")",
        "live_pg_config().expect(\"set BROKKR_TEST_PG_URL_LEGACY to run this ignored live PostgreSQL test\")",
        "live_pg_config().expect(\"set ALT_BROKKR_TEST_PG_URL to run this ignored live PostgreSQL test\")",
    ] {
        let mutated = src.replacen(original, replacement, 1);
        assert_ne!(mutated, src, "control must mutate expect panic message");
        assert_eq!(
            pg_live_module_doc_findings(&mutated),
            vec![expected],
            "unexpected findings for replacement: {replacement}"
        );
    }
}
