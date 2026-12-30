//! Decision 0050's experiment, as a pinned sweep over every shipped table.
//!
//! Four checks the decision rules into the loader and the compiler, run
//! here against the tables as they stand — every bundle and every recipe,
//! composed ones included — through the real composer and the core's
//! `Machine::audit_with`, which sweeps with the real `Machine::evaluate`
//! and which `brokkr library compile` reports (#429):
//!
//! 1. **order** — no rule is dead: every rule rules some swept valuation,
//!    so none sits behind earlier rules that match wherever it does (the
//!    swap in the decision's context);
//! 2. **liveness** — every phase reachable from `initial`, every phase
//!    ends at a terminal or a parking rule (decision 0004's unported
//!    lints);
//! 3. **presence** — a seat-declared input a `hard` rule reads is read by
//!    every rule in its group that advances (decision 0004's deferred
//!    lint, the fail-open of the 0022 run's seq 335);
//! 4. **totality** — every valuation of present, well-typed inputs a
//!    group reads is ruled, so `Unmatched` is left to what a table cannot
//!    foresee.
//!
//! The operator accepted the decision on the #429 audit
//! (`docs/evidence/decision-0050-audit.md`). Its first enactment slice
//! refuses order, liveness and v2 presence at load; its second moves
//! `recipes/verify` and `recipes/preflight` to v2, names the `residual`
//! verdict at severity `none` in every table that left it unruled
//! (`REVIEW-RESIDUAL-NONE`), and refuses an unruled valuation at compile.
//! So every table here loads and is total, and the one finding left is
//! the frozen heritage table's presence, which v1 reads as decision 0004
//! recorded. The sweep's size per table stays pinned: a table change that
//! moves it is a reviewed change.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use brokkr_core::policy::audit::{AuditError, Finding, Refusal, Setting, SWEEP_BUDGET};
use brokkr_core::policy::{
    Machine, Outcome, PolicyError, BOOLEAN_INPUTS, DRIFT_PHASES, SEVERITY_ORDER, STRATEGIES,
};
use brokkr_runtime::bundle::compose::resolve;
use brokkr_runtime::bundle::is_engine_owned;
use brokkr_runtime::{Bundle, CompileError, SeatBody, SequenceStep};
use serde_json::{json, Map, Value};

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(
        &std::fs::read_to_string(path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display())),
    )
    .unwrap_or_else(|error| panic!("{} parses: {error}", path.display()))
}

struct Table {
    label: String,
    json: Value,
    machine: Machine,
}

fn table(label: &str, json: Value) -> Table {
    let machine = Machine::from_table(&json)
        .unwrap_or_else(|error| panic!("{label} loads under the strict loader: {error}"));
    Table {
        label: label.to_string(),
        json,
        machine,
    }
}

/// Every table a run can be pinned to: the frozen heritage table and
/// every recipe, Brokkr's own included — composed through the real
/// `resolve`, so a derived recipe is read as the flat table the engine
/// sees.
fn shipped_tables() -> Vec<Table> {
    let root = workspace();
    let mut tables = vec![table(
        "policy/phase-machine.json",
        read_json(&root.join("policy/phase-machine.json")),
    )];
    let mut recipes: Vec<PathBuf> = std::fs::read_dir(root.join("recipes"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.join("bundle.json").is_file())
        .collect();
    recipes.sort();
    for dir in recipes {
        let resolved =
            resolve(&dir).unwrap_or_else(|error| panic!("{} resolves: {error}", dir.display()));
        tables.push(table(
            &format!("recipes/{}", dir.file_name().unwrap().to_string_lossy()),
            resolved.table,
        ));
    }
    tables
}

fn rules(t: &Table) -> &Vec<Value> {
    t.json["rules"].as_array().expect("rules")
}

fn next_of(rule: &Value) -> Option<&str> {
    rule.get("next").and_then(Value::as_str)
}

fn edges(t: &Table) -> BTreeMap<String, BTreeSet<String>> {
    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for rule in rules(t) {
        if let Some(next) = next_of(rule) {
            edges
                .entry(rule["from"].as_str().unwrap().to_string())
                .or_default()
                .insert(next.to_string());
        }
    }
    edges
}

/// Whether `start` reaches a non-stop terminal along edges that never
/// enter `avoid` — the constitution's cut-vertex question, asked per
/// group: a rule that advances lets the run go on; a rule that returns
/// sends it back through the phase whose hard rule rules again.
fn advances(t: &Table, start: &str, avoid: &str) -> bool {
    let edges = edges(t);
    let goal: BTreeSet<&str> = t
        .machine
        .terminal
        .iter()
        .map(String::as_str)
        .filter(|phase| *phase != "stop")
        .collect();
    let mut seen: BTreeSet<String> = BTreeSet::from([start.to_string()]);
    let mut frontier = vec![start.to_string()];
    while let Some(node) = frontier.pop() {
        if goal.contains(node.as_str()) {
            return true;
        }
        for next in edges.get(&node).into_iter().flatten() {
            if next != avoid && seen.insert(next.clone()) {
                frontier.push(next.clone());
            }
        }
    }
    false
}

/// An unruled valuation, as `(phase, result, valuation)`.
type Unruled = (String, String, Vec<(String, Setting)>);

#[derive(Debug, Default)]
struct Findings {
    /// `<later> is dead behind <earlier, ...>`, or `<rule> is dead`.
    order: Vec<String>,
    unreachable: Vec<String>,
    dead_end: Vec<String>,
    /// `<rule> lets the run go on without reading <inputs>`.
    presence: Vec<String>,
    /// Every valuation the sweep walked.
    valuations: usize,
    /// The valuations no rule rules.
    unruled: Vec<Unruled>,
}

/// The core's audit of one table, sorted by check.
fn sweep(t: &Table) -> Findings {
    let audit = t
        .machine
        .audit_with(SWEEP_BUDGET, is_engine_owned)
        .unwrap_or_else(|error| panic!("{}: {error}", t.label));
    let mut findings = Findings {
        valuations: audit.valuations,
        ..Findings::default()
    };
    for finding in audit.findings {
        match finding {
            Finding::Shadowed { rule, behind } => findings
                .order
                .push(format!("{rule} is dead behind {behind}")),
            Finding::Covered { rule, by } => findings
                .order
                .push(format!("{rule} is dead behind {}", by.join(", "))),
            Finding::Unsatisfiable { rule } => findings.order.push(format!("{rule} is dead")),
            Finding::Unreachable { phase } => findings.unreachable.push(phase),
            Finding::DeadEnd { phase } => findings.dead_end.push(phase),
            Finding::Unread { rule, inputs } => findings.presence.push(format!(
                "{rule} lets the run go on without reading {inputs:?}"
            )),
            Finding::Unruled {
                phase,
                result,
                valuation,
            } => findings.unruled.push((phase, result, valuation)),
        }
    }
    findings
}

#[test]
fn every_shipped_table_is_ordered_and_live() {
    for t in shipped_tables() {
        let findings = sweep(&t);
        assert!(
            findings.order.is_empty(),
            "{}: {:?}",
            t.label,
            findings.order
        );
        assert!(
            findings.unreachable.is_empty(),
            "{}: {:?}",
            t.label,
            findings.unreachable
        );
        assert!(
            findings.dead_end.is_empty(),
            "{}: {:?}",
            t.label,
            findings.dead_end
        );
    }
}

/// Decision 0004 recorded the shape: "when a deny rule is conditional and
/// the permissive fallback is unconditional, an absent input still
/// reaches the fallback — exactly as in production." The frozen heritage
/// table keeps it, read under v1 as its corpus records; every other table
/// is v2, where presence is refused at load (decision 0050, ruling 1).
#[test]
fn presence_is_reported_for_the_heritage_table_alone() {
    for t in shipped_tables() {
        let findings = sweep(&t);
        if t.label != "policy/phase-machine.json" {
            assert_eq!(findings.presence, Vec::<String>::new(), "{}", t.label);
            assert_eq!(t.json["schema"], "forge.phase-machine/v2", "{}", t.label);
            continue;
        }
        assert_eq!(
            findings.presence,
            [
                "REVIEW-CLEAN-UNVERIFIED lets the run go on without reading [\"has_security_residual\", \"max_residual_severity\"]",
                "REVIEW-RESIDUAL-OK lets the run go on without reading [\"has_security_residual\", \"max_residual_severity\"]",
            ]
        );
        assert_eq!(t.json["schema"], "forge.phase-machine/v1");
    }
}

/// The sweep's size and its holes, per table: none, since the second
/// enactment slice (#429) named the one shape every hole had — a
/// `residual` verdict whose severity is `none` — and the compiler refuses
/// a hole. The heritage table has no hole because its fallback is
/// unconditional, which is the presence finding above.
#[test]
fn the_unruled_valuations_are_pinned_per_table() {
    let expected: BTreeMap<&str, (usize, usize)> = BTreeMap::from([
        ("policy/phase-machine.json", (57, 0)),
        ("recipes/self", (48, 0)),
        ("recipes/verify", (16, 0)),
        ("recipes/brokkr-fast", (47, 0)),
        ("recipes/commission", (281, 0)),
        ("recipes/fast", (47, 0)),
        ("recipes/landing", (49, 0)),
        ("recipes/night-shift", (1073, 0)),
        ("recipes/node", (47, 0)),
        ("recipes/panel-review", (48, 0)),
        ("recipes/preflight", (16, 0)),
        ("recipes/release", (47, 0)),
        ("recipes/research", (5, 0)),
        ("recipes/research-dsh", (5, 0)),
        ("recipes/review-first", (47, 0)),
        ("recipes/standby", (47, 0)),
        ("recipes/gpt-flash", (1073, 0)),
        ("recipes/triage", (1073, 0)),
        ("recipes/wager-harness", (47, 0)),
        ("recipes/wager-harness-dsh", (47, 0)),
        ("recipes/wager-harness-muse", (47, 0)),
    ]);
    let tables = shipped_tables();
    let labels: BTreeSet<&str> = tables.iter().map(|t| t.label.as_str()).collect();
    assert_eq!(labels, expected.keys().copied().collect::<BTreeSet<&str>>());
    for t in &tables {
        let findings = sweep(t);
        assert_eq!(
            (findings.valuations, findings.unruled.len()),
            expected[t.label.as_str()],
            "{}: (valuations, unruled)",
            t.label
        );
        // Decision 0071 ruling 5: hold the local axis mirror (`group_axes`) to
        // core's `axes()` by summing its group sizes across every group of
        // every shipped table against the pinned `audit.valuations`.
        let groups: BTreeSet<(&str, &str)> = rules(t)
            .iter()
            .map(|r| (r["from"].as_str().unwrap(), r["result"].as_str().unwrap()))
            .collect();
        let mirrored_valuations: usize = groups
            .into_iter()
            .map(|(phase, result)| {
                group_axes(t, phase, result)
                    .values()
                    .fold(1usize, |product, values| product * values.len())
            })
            .sum();
        assert_eq!(
            mirrored_valuations, findings.valuations,
            "{}: mirrored group_axes size must match core audit.valuations",
            t.label
        );
        assert_eq!(t.machine.refuse_unruled(), Ok(()), "{}", t.label);
    }
}

/// Ruling 4's named ending: where the journal recorded no ruling for a
/// `residual` verdict at severity `none`, it now records
/// `REVIEW-RESIDUAL-NONE` — a park in every delivery table, in
/// `recipes/verify` and in `recipes/preflight`, each with its own
/// reason. `recipes/fast` carries it once, and composition
/// carries it to every recipe that extends fast.
#[test]
fn a_residual_rated_none_is_ruled_by_its_named_rule() {
    let none = json!({
        "max_residual_severity": "none",
        "has_security_residual": false,
        "visits_implement": 1,
        "fixes_applied": false
    });
    let mut ruled: BTreeMap<String, Outcome> = BTreeMap::new();
    for t in shipped_tables() {
        if t.label == "policy/phase-machine.json" || !t.machine.phases.iter().any(|p| p == "review")
        {
            continue;
        }
        let outcome = t
            .machine
            .evaluate("review", "residual", none.as_object().unwrap());
        ruled.insert(t.label, outcome);
    }
    let park = |reason: &str| Outcome::Park {
        rule_id: "REVIEW-RESIDUAL-NONE".into(),
        reason: reason.into(),
    };
    let fast = park(
        "A residual verdict that rates its worst residual none names no debt to track \
         and no defect to return; the run parks for the operator with the notes \
         (decision 0050, ruling 4).",
    );
    let verify = park(
        "A residual verdict rated none is no verification verdict at all: it names no \
         tracked debt and no defect. The run parks for the operator with the notes \
         (decision 0050, ruling 4).",
    );
    let preflight = park(
        "A residual verdict that rates its worst residual none names no finding the pull \
         request could carry. The preflight parks for its contributor with the notes, as a \
         residual that omits its severity does (decision 0050, ruling 4).",
    );
    assert_eq!(ruled.remove("recipes/preflight"), Some(preflight));
    assert_eq!(ruled.remove("recipes/verify"), Some(verify));
    let delivery: BTreeSet<&str> = ruled.keys().map(String::as_str).collect();
    assert_eq!(delivery.len(), 16, "{delivery:?}");
    for (label, outcome) in ruled {
        assert_eq!(outcome, fast, "{label}");
    }
}

/// Decision 0092's two blockers, each ruled by its named rule in every
/// table that rules a blocked implementer: an environment block parks
/// with `IMPL-BLOCKED-ENVIRONMENT`, while a work block, and a blocked
/// seat that names no blocker, stop hard at `IMPL-BLOCKED` as before.
/// `recipes/fast` carries both once, and composition carries them to
/// every recipe that extends fast; the frozen heritage table keeps its
/// own stop.
#[test]
fn a_blocked_implementer_is_ruled_by_what_blocked_it() {
    let parked = Outcome::Park {
        rule_id: "IMPL-BLOCKED-ENVIRONMENT".into(),
        reason: "The implementer's environment blocked it (a signing key, a tool, a \
                 capability its box refused); the run parks with the seat's notes, so the \
                 operator fixes the environment and retries this seat with the earlier \
                 phases' results intact (decision 0092)."
            .into(),
    };
    let stopped = Outcome::Ruling {
        rule_id: "IMPL-BLOCKED".into(),
        next_phase: "stop".into(),
        severity: "hard".into(),
        reason: "Implementer blocked; report the blocker, never silently continue.".into(),
        requires_artifacts: Vec::new(),
    };
    let mut blocking = BTreeSet::new();
    for t in shipped_tables() {
        let rules = &t.machine.rules;
        let blocked = rules
            .iter()
            .any(|r| r.from == "implement" && r.result == "blocked");
        if t.label == "policy/phase-machine.json" || !blocked {
            continue;
        }
        for (inputs, expected) in [
            (json!({"blocked_by": "environment"}), &parked),
            (json!({"blocked_by": "work"}), &stopped),
            (json!({}), &stopped),
        ] {
            let outcome = t
                .machine
                .evaluate("implement", "blocked", inputs.as_object().unwrap());
            assert_eq!(&outcome, expected, "{} at {inputs}", t.label);
        }
        blocking.insert(t.label);
    }
    assert_eq!(blocking.len(), 16, "{blocking:?}");
}

/// The compiler's refusal, on a shipped table: `recipes/self` without its
/// named park has the hole every delivery table had, loads, and is refused
/// at its first unruled valuation (decision 0050, ruling 4).
#[test]
fn recipes_self_without_its_named_park_is_refused() {
    let mut json = self_table();
    json["rules"]
        .as_array_mut()
        .unwrap()
        .retain(|rule| rule["id"] != "REVIEW-RESIDUAL-NONE");
    let refusal = Machine::from_table(&json)
        .expect("the hole is no load finding")
        .refuse_unruled()
        .unwrap_err();
    assert_eq!(
        refusal,
        PolicyError::Refused(Refusal::Totality(Finding::Unruled {
            phase: "review".into(),
            result: "residual".into(),
            valuation: vec![
                ("max_residual_severity".into(), Setting::Word("none")),
                ("visits_implement".into(), Setting::Count(0)),
            ],
        }))
    );
    assert_eq!(
        refusal.to_string(),
        "malformed phase machine table: no rule rules (review, residual) at \
         max_residual_severity=none, visits_implement=0; name it with a rule that \
         parks it and says why (decision 0050, ruling 4)"
    );
}

fn axis_for_condition(
    label: &str,
    key: &str,
    expected: &Value,
    counts: &mut BTreeMap<String, BTreeSet<u64>>,
) -> Option<(String, Vec<Value>)> {
    if let Some(name) = key.strip_suffix("_gte") {
        let at = expected.as_f64().expect("counter threshold") as u64;
        counts
            .entry(name.to_string())
            .or_insert_with(|| BTreeSet::from([0]))
            .extend([at.saturating_sub(1), at, at.saturating_add(1)]);
        return None;
    }
    let (name, values): (String, Vec<Value>) = match key {
        "strategy_in" => (
            "strategy".into(),
            STRATEGIES.iter().map(|&w| json!(w)).collect(),
        ),
        "drift_in" => (
            "drift_in".into(),
            DRIFT_PHASES.iter().map(|&w| json!(w)).collect(),
        ),
        "blocked_by_in" => (
            "blocked_by".into(),
            vec![json!("environment"), json!("work")],
        ),
        _ if key.ends_with("_above") || key.ends_with("_at_most") => {
            let name = key
                .strip_suffix("_above")
                .or_else(|| key.strip_suffix("_at_most"))
                .unwrap();
            (
                name.into(),
                SEVERITY_ORDER.iter().map(|&w| json!(w)).collect(),
            )
        }
        _ if BOOLEAN_INPUTS.contains(&key) => (key.into(), vec![json!(false), json!(true)]),
        _ => panic!("unknown condition key {key} in {label}"),
    };
    Some((name, values))
}

/// Present-value per-axis domains of a `(phase, result)` group, mirroring the
/// core audit's `axes()` (bound to core in
/// `the_unruled_valuations_are_pinned_per_table`).
fn group_axes(t: &Table, phase: &str, result: &str) -> BTreeMap<String, Vec<Value>> {
    let mut counts = BTreeMap::new();
    let mut axes = BTreeMap::new();
    for rule in rules(t) {
        if rule["from"] != phase || rule["result"] != result {
            continue;
        }
        for (key, expected) in rule
            .get("when")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if let Some((name, values)) = axis_for_condition(&t.label, key, expected, &mut counts) {
                axes.insert(name, values);
            }
        }
    }
    for (name, values) in counts {
        axes.insert(name, values.into_iter().map(|n| json!(n)).collect());
    }
    axes
}

/// Every swept valuation of a `(phase, result)` group: starts from
/// [`group_axes`], gives every seat-declarable axis (`!is_engine_owned`) an
/// absent (`None`) setting alongside its present values so omission is swept
/// too, then applies `overrides` for axes the stated property fixes or ranges
/// over.
fn group_valuations(
    t: &Table,
    phase: &str,
    result: &str,
    overrides: &[(&str, Vec<Option<Value>>)],
) -> Vec<Map<String, Value>> {
    let mut axes: BTreeMap<String, Vec<Option<Value>>> = group_axes(t, phase, result)
        .into_iter()
        .map(|(name, values)| {
            let mut domain = Vec::with_capacity(values.len() + 1);
            if !is_engine_owned(&name) {
                domain.push(None);
            }
            domain.extend(values.into_iter().map(Some));
            (name, domain)
        })
        .collect();
    for (name, values) in overrides {
        axes.insert((*name).to_string(), values.clone());
    }
    let mut rows = vec![Map::new()];
    for (name, values) in axes {
        let mut next = Vec::with_capacity(rows.len() * values.len());
        for row in &rows {
            for value in &values {
                let mut entry = row.clone();
                if let Some(value) = value {
                    entry.insert(name.clone(), value.clone());
                }
                next.push(entry);
            }
        }
        rows = next;
    }
    rows
}

fn assert_clean_advances(t: &Table, valuation: &Map<String, Value>) {
    match t.machine.evaluate("review", "clean", valuation) {
        Outcome::Ruling { next_phase, .. } => assert!(
            advances(t, &next_phase, ""),
            "{}: clean at {valuation:?} must reach a non-stop terminal (got {next_phase})",
            t.label
        ),
        other => panic!("{}: clean at {valuation:?} rules {other:?}", t.label),
    }
}

/// Ruling 5's clean property swept over the whole `(review, clean)` group
/// (decision 0050, 2026-09-29 addendum): every valuation without
/// `spec_defect: true` (both minimal plain inputs and the full group sweep,
/// including absent seat-declarable axes) must rule to a phase that reaches a
/// non-stop terminal; only `spec_defect: true` may park, and only under
/// `REVIEW-CLEAN-SPEC-DEFECT-EXHAUSTED`. Also pins the exact
/// `visits_specify = 3` vs `2` boundary alongside the self-derived sweep.
/// Returns `(parked_at_third_visit, parked_in_sweep)`.
fn assert_clean_property(t: &Table) -> (bool, bool) {
    let plain_rows = [
        json!({}),
        json!({"fixes_applied": false}),
        json!({"fixes_applied": true}),
    ];
    for plain in &plain_rows {
        assert_clean_advances(t, plain.as_object().unwrap());
    }
    let spec_defect_at = |visits: u64| {
        json!({
            "strategy": "design",
            "spec_defect": true,
            "visits_specify": visits,
            "fixes_applied": false
        })
    };
    assert_clean_advances(t, spec_defect_at(2).as_object().unwrap());
    let third = spec_defect_at(3);
    let parked_at_third_visit =
        match t
            .machine
            .evaluate("review", "clean", third.as_object().unwrap())
        {
            Outcome::Park { rule_id, .. } => {
                assert_eq!(
                    rule_id, "REVIEW-CLEAN-SPEC-DEFECT-EXHAUSTED",
                    "{}: unexpected third-visit clean park",
                    t.label
                );
                true
            }
            _ => {
                assert_clean_advances(t, third.as_object().unwrap());
                false
            }
        };
    let mut parked_in_sweep = false;
    let overrides = [(
        "fixes_applied",
        vec![None, Some(json!(false)), Some(json!(true))],
    )];
    for valuation in group_valuations(t, "review", "clean", &overrides) {
        let is_spec_defect = valuation.get("spec_defect").and_then(Value::as_bool) == Some(true);
        match t.machine.evaluate("review", "clean", &valuation) {
            Outcome::Park { rule_id, .. } if is_spec_defect => {
                assert_eq!(
                    rule_id, "REVIEW-CLEAN-SPEC-DEFECT-EXHAUSTED",
                    "{}: unexpected clean park at {valuation:?}",
                    t.label
                );
                parked_in_sweep = true;
            }
            _ => assert_clean_advances(t, &valuation),
        }
    }
    (parked_at_third_visit, parked_in_sweep)
}

fn check_residual_outcome(t: &Table, valuation: &Map<String, Value>) {
    let severity = valuation["max_residual_severity"].as_str().unwrap();
    let is_spec_defect = valuation.get("spec_defect").and_then(Value::as_bool) == Some(true);
    let is_v2 = t.json["schema"] == "forge.phase-machine/v2";
    match t.machine.evaluate("review", "residual", valuation) {
        Outcome::Ruling { next_phase, .. } => {
            assert_ne!(
                next_phase, "stop",
                "{}: non-security {severity} first-visit residual at {valuation:?} must not stop",
                t.label
            );
            assert!(
                !(severity == "none" && is_v2 && !is_spec_defect),
                "{}: v2 none residual without spec_defect must park under REVIEW-RESIDUAL-NONE at {valuation:?} (got {next_phase})",
                t.label
            );
        }
        Outcome::Park { rule_id, .. } if severity == "none" => assert!(
            rule_id == "REVIEW-RESIDUAL-NONE"
                || (is_spec_defect && rule_id == "REVIEW-SPEC-DEFECT-EXHAUSTED"),
            "{}: unexpected none-residual park {rule_id} at {valuation:?}",
            t.label
        ),
        Outcome::Park { rule_id, .. } if is_spec_defect => assert_eq!(
            rule_id, "REVIEW-SPEC-DEFECT-EXHAUSTED",
            "{}: unexpected spec-defect residual park at {valuation:?}",
            t.label
        ),
        other => panic!(
            "{}: non-security {severity} first-visit residual at {valuation:?} rules {other:?}",
            t.label
        ),
    }
}

/// Ruling 5's residual property swept over the whole `(review, residual)`
/// group: a non-security residual at or below `low` on a first visit does not
/// stop across both minimal plain valuations (no `strategy`/`spec_defect`/
/// `visits_specify`) and every swept combination of the group's other axes
/// (including absent values for seat-declarable axes such as `spec_defect` and
/// `fixes_applied`). Also pins the exact `visits_specify = 3` vs `2` boundary
/// on `REVIEW-SPEC-DEFECT-EXHAUSTED`. Returns whether the table parked at the
/// third-visit spec-defect residual boundary.
fn assert_residual_property(t: &Table) -> bool {
    for severity in ["none", "info", "low"] {
        for fixes in [None, Some(false), Some(true)] {
            let mut plain = json!({
                "max_residual_severity": severity,
                "has_security_residual": false,
                "visits_implement": 1
            })
            .as_object()
            .unwrap()
            .clone();
            if let Some(fixes) = fixes {
                plain.insert("fixes_applied".into(), json!(fixes));
            }
            check_residual_outcome(t, &plain);
        }
    }
    let spec_defect_at = |visits: u64| {
        json!({
            "max_residual_severity": "low",
            "has_security_residual": false,
            "visits_implement": 1,
            "strategy": "design",
            "spec_defect": true,
            "visits_specify": visits,
            "fixes_applied": false
        })
    };
    match t
        .machine
        .evaluate("review", "residual", spec_defect_at(2).as_object().unwrap())
    {
        Outcome::Ruling { next_phase, .. } => assert_ne!(
            next_phase, "stop",
            "{}: second-visit spec-defect residual must not stop",
            t.label
        ),
        other => panic!(
            "{}: second-visit spec-defect residual rules {other:?}",
            t.label
        ),
    }
    let third = spec_defect_at(3);
    let parked_at_third_visit =
        match t
            .machine
            .evaluate("review", "residual", third.as_object().unwrap())
        {
            Outcome::Park { rule_id, .. } => {
                assert_eq!(
                    rule_id, "REVIEW-SPEC-DEFECT-EXHAUSTED",
                    "{}: unexpected third-visit residual park",
                    t.label
                );
                true
            }
            Outcome::Ruling { next_phase, .. } => {
                assert_ne!(
                    next_phase, "stop",
                    "{}: third-visit residual must not stop",
                    t.label
                );
                false
            }
            other => panic!("{}: third-visit residual rules {other:?}", t.label),
        };
    let overrides = [
        (
            "max_residual_severity",
            vec![Some(json!("none")), Some(json!("info")), Some(json!("low"))],
        ),
        ("has_security_residual", vec![Some(json!(false))]),
        ("visits_implement", vec![Some(json!(1))]),
        (
            "fixes_applied",
            vec![None, Some(json!(false)), Some(json!(true))],
        ),
    ];
    for valuation in group_valuations(t, "review", "residual", &overrides) {
        check_residual_outcome(t, &valuation);
    }
    parked_at_third_visit
}

/// Decision 0022's arc as a property: the table that ruled a diligent
/// reviewer's note a death was total, deterministic and wrong.
#[test]
fn the_stated_properties_hold_on_every_shipped_table() {
    let mut clean_parked_at_third = Vec::new();
    let mut clean_parked_in_sweep = Vec::new();
    let mut residual_parked_at_third = Vec::new();
    for t in shipped_tables() {
        // Ruling 5: `security-hold` rules a hard stop from every phase
        // that admits it, in every table: at every swept valuation of its
        // group some rule rules it, every rule that can is a hard stop,
        // and `stop` is a terminal phase.
        let findings = sweep(&t);
        let held: Vec<&Unruled> = findings
            .unruled
            .iter()
            .filter(|(_, result, _)| result == "security-hold")
            .collect();
        assert_eq!(held, Vec::<&Unruled>::new(), "{}", t.label);
        let stop_is_terminal = t.machine.terminal.iter().any(|phase| phase == "stop");
        for rule in t
            .machine
            .rules
            .iter()
            .filter(|r| r.result == "security-hold")
        {
            assert!(stop_is_terminal, "{}: stop must be terminal", t.label);
            assert_eq!(
                (rule.next.as_deref(), rule.severity.as_str()),
                (Some("stop"), "hard"),
                "{}: {}",
                t.label,
                rule.id
            );
        }
        if !t.machine.phases.iter().any(|phase| phase == "review") {
            continue;
        }
        let (at_third, in_sweep) = assert_clean_property(&t);
        if at_third {
            clean_parked_at_third.push(t.label.clone());
        }
        if in_sweep {
            clean_parked_in_sweep.push(t.label.clone());
        }
        if assert_residual_property(&t) {
            residual_parked_at_third.push(t.label.clone());
        }
    }
    let triage_family = [
        "recipes/commission",
        "recipes/gpt-flash",
        "recipes/night-shift",
        "recipes/triage",
    ];
    assert_eq!(clean_parked_at_third, triage_family);
    assert_eq!(clean_parked_in_sweep, triage_family);
    assert_eq!(residual_parked_at_third, triage_family);
}

fn self_table() -> Value {
    resolve(&workspace().join("recipes/self"))
        .expect("recipes/self resolves")
        .table
}

fn position(table: &Value, id: &str) -> usize {
    table["rules"]
        .as_array()
        .unwrap()
        .iter()
        .position(|rule| rule["id"] == id)
        .unwrap_or_else(|| panic!("{id} is in the table"))
}

/// The decision's context, reproduced: exchange the two exhaustion arms,
/// which parked a high residual at the bound where the constitution says
/// it stops, and the loader refuses the table (#429).
#[test]
fn the_exchanged_self_table_is_refused_behind_its_weaker_arm() {
    let mut json = self_table();
    let above = position(&json, "REVIEW-REFORGE-EXHAUSTED-ABOVE-MEDIUM");
    let medium = position(&json, "REVIEW-REFORGE-EXHAUSTED-MEDIUM");
    json["rules"].as_array_mut().unwrap().swap(above, medium);
    assert_eq!(
        Machine::from_table(&json).unwrap_err(),
        PolicyError::Refused(Refusal::Order(Finding::Shadowed {
            rule: "REVIEW-REFORGE-EXHAUSTED-ABOVE-MEDIUM".into(),
            behind: "REVIEW-REFORGE-EXHAUSTED-MEDIUM".into(),
        }))
    );
}

/// Seq 335 of `implement-decision-0022-reforgin-54a88e9b`, reproduced:
/// permissive arms that read no severity shipped an absent one, security
/// flag and all. Presence refuses the v2 table by name (#429).
#[test]
fn the_0022_era_permissive_arms_are_refused() {
    let mut json = self_table();
    // The 0022-era table had no named park: behind an unconditional
    // `REVIEW-RESIDUAL-OK` it would be dead.
    json["rules"]
        .as_array_mut()
        .unwrap()
        .retain(|rule| rule["id"] != "REVIEW-RESIDUAL-NONE");
    for rule in json["rules"].as_array_mut().unwrap() {
        if rule["id"] == "REVIEW-REFORGE-EXHAUSTED-DEBT" || rule["id"] == "REVIEW-RESIDUAL-OK" {
            let when = rule["when"].as_object_mut().unwrap();
            when.retain(|key, _| !key.starts_with("max_residual_severity"));
        }
    }
    assert_eq!(
        Machine::from_table(&json).unwrap_err(),
        PolicyError::Refused(Refusal::Presence(Finding::Unread {
            rule: "REVIEW-REFORGE-EXHAUSTED-DEBT".into(),
            inputs: vec!["max_residual_severity".into()],
        }))
    );
}

fn work_refusal(path: &[&str], compiled: bool) -> brokkr_runtime::bundle::entry::EntryRefusal {
    brokkr_runtime::bundle::entry::EntryRefusal::Work {
        site: brokkr_runtime::bundle::WorkSite {
            path: path.iter().map(|name| (*name).into()).collect(),
            compiled,
        },
    }
}

fn terminal_refusals() -> Vec<(&'static str, brokkr_runtime::bundle::entry::EntryRefusal)> {
    use brokkr_runtime::bundle::entry::EntryRefusal;
    vec![
        ("done", EntryRefusal::Terminal),
        ("stop", EntryRefusal::Terminal),
    ]
}

fn delivery_refusals(
    implement: &[&str],
) -> Vec<(&'static str, brokkr_runtime::bundle::entry::EntryRefusal)> {
    use brokkr_runtime::bundle::entry::EntryRefusal;
    let mut refused = terminal_refusals();
    refused.extend([
        ("implement", work_refusal(implement, true)),
        (
            "ship",
            EntryRefusal::AvoidsProtected {
                protected: "review".into(),
                terminal: "done".into(),
            },
        ),
    ]);
    refused
}

fn triage_refusals(
    recipe: &str,
) -> Vec<(&'static str, brokkr_runtime::bundle::entry::EntryRefusal)> {
    use brokkr_runtime::bundle::entry::EntryRefusal;
    let implement: &[&str] = if recipe == "night-shift" {
        &[]
    } else {
        &["chore"]
    };
    let mut refused = delivery_refusals(implement);
    let work = if recipe == "commission" {
        "specify"
    } else {
        "implement"
    };
    refused.extend([
        (
            "triage",
            EntryRefusal::ForwardWork {
                work: work.into(),
                rule: "TRIAGE-CHORE".into(),
            },
        ),
        ("specify", work_refusal(&["author"], true)),
        ("clarify", work_refusal(&["check"], true)),
        ("design", work_refusal(&["positions", "robustness"], true)),
        ("tasks", work_refusal(&["author"], true)),
        ("analyze", work_refusal(&["check"], true)),
    ]);
    let (verify, review) = if recipe == "gpt-flash" {
        (
            EntryRefusal::ForwardWork {
                work: "review".into(),
                rule: "VERIFY-PASS".into(),
            },
            work_refusal(&["chore", "positions", "correctness"], true),
        )
    } else {
        let (seat, rule) = if recipe == "night-shift" {
            ("review", "VERIFY-PASS")
        } else {
            ("implement", "VERIFY-FAIL")
        };
        (
            EntryRefusal::NeedsStrategy {
                seat: seat.into(),
                reached_by: Some(rule.into()),
            },
            EntryRefusal::NeedsStrategy {
                seat: "review".into(),
                reached_by: None,
            },
        )
    };
    refused.extend([("verify", verify), ("review", review)]);
    refused
}

#[test]
fn admitted_gate_entries_are_derived_from_each_shipped_recipe() {
    let root = workspace();
    let mut panel = delivery_refusals(&[]);
    panel.push(("intake", work_refusal(&[], true)));
    let research = |recipe, work_phase| {
        let mut refused = terminal_refusals();
        refused.push((work_phase, work_refusal(&[], true)));
        (vec![recipe], vec!["verify"], refused)
    };
    let shapes = [
        (
            vec![
                "fast",
                "brokkr-fast",
                "node",
                "release",
                "standby",
                "review-first",
                "wager-harness",
                "wager-harness-dsh",
                "wager-harness-muse",
            ],
            vec!["verify", "review"],
            delivery_refusals(&[]),
        ),
        (
            vec!["panel-review", "self"],
            vec!["verify", "review"],
            panel,
        ),
        (
            vec!["preflight", "verify"],
            vec!["verify", "review"],
            terminal_refusals(),
        ),
        (
            vec!["landing"],
            vec!["classify", "verify", "review"],
            delivery_refusals(&[]),
        ),
        research("research", "research"),
        research("research-dsh", "researcher"),
        (vec!["commission"], vec![], triage_refusals("commission")),
        (vec!["triage"], vec![], triage_refusals("triage")),
        (vec!["night-shift"], vec![], triage_refusals("night-shift")),
        (vec!["gpt-flash"], vec![], triage_refusals("gpt-flash")),
    ];
    let pinned: std::collections::BTreeSet<_> = shapes
        .iter()
        .flat_map(|(recipes, _, _)| recipes.iter().copied())
        .collect();
    let directories: std::collections::BTreeSet<_> = std::fs::read_dir(root.join("recipes"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.join("bundle.json").is_file())
        .map(|path| path.file_name().unwrap().to_str().unwrap().to_string())
        .collect();
    assert_eq!(
        pinned
            .iter()
            .map(|name| (*name).to_string())
            .collect::<std::collections::BTreeSet<_>>(),
        directories
    );
    for (recipes, expected, refused) in shapes {
        for recipe in recipes {
            let bundle = brokkr_runtime::Bundle::compile_with(
                &root.join("recipes").join(recipe),
                &root.join("agents"),
                &root.join("adapters"),
            )
            .unwrap();
            let entries = brokkr_runtime::bundle::entry::admitted(&bundle);
            assert_eq!(entries, expected, "{recipe}");
            let covered: std::collections::BTreeSet<_> = expected
                .iter()
                .copied()
                .chain(refused.iter().map(|(phase, _)| *phase))
                .collect();
            assert_eq!(
                covered,
                bundle.machine.phases.iter().map(String::as_str).collect(),
                "{recipe}"
            );
            for phase in &bundle.machine.phases {
                let result = brokkr_runtime::bundle::entry::admit(&bundle, phase);
                match refused.iter().find(|(name, _)| name == phase) {
                    None => assert_eq!(result, Ok(()), "{recipe}:{phase}"),
                    Some((_, refusal)) => {
                        let error = result.unwrap_err();
                        assert_eq!(*error.refusal, *refusal, "{recipe}:{phase}");
                        assert_eq!(error.admitted, expected, "{recipe}:{phase}");
                        assert_eq!(error.phase, *phase);
                    }
                }
            }
        }
    }
}

/// Ruling 5's sequence leg (decision 0050, ruling 7): a `security-hold`
/// any step of a shipped sequence can report is a hard stop, both in the
/// composed table and in the compiled endings, so a panel's word ends the
/// sequence where the chief's prose no longer has to.
#[test]
fn security_hold_rules_a_hard_stop_from_every_step_of_every_shipped_sequence() {
    fn hard_words(machine: &Machine, phase: &str) -> BTreeSet<String> {
        // The production predicate lives in bundle/sequence.rs; this check
        // spells the destination independently so a severity-only copy
        // cannot agree with itself.
        let is_hard_stop = |rule: &brokkr_core::policy::Rule| {
            rule.severity == "hard"
                && rule.next.as_deref().is_some_and(|next| {
                    next == "stop" && machine.terminal.iter().any(|terminal| terminal == next)
                })
        };
        let mut words: BTreeMap<&str, bool> = BTreeMap::new();
        for rule in machine.rules.iter().filter(|rule| rule.from == phase) {
            words
                .entry(rule.result.as_str())
                .and_modify(|hard| *hard &= is_hard_stop(rule))
                .or_insert_with(|| is_hard_stop(rule));
        }
        words
            .into_iter()
            .filter(|(_, hard)| *hard)
            .map(|(word, _)| word.to_string())
            .collect()
    }

    fn collect<'a>(
        phase: &'a str,
        body: &'a SeatBody,
        out: &mut Vec<(&'a str, &'a [SequenceStep])>,
    ) {
        match body {
            SeatBody::Invocation(_) => {}
            SeatBody::Sequence { steps } => out.push((phase, steps)),
            SeatBody::Select { cases, default } => {
                for case in cases.values() {
                    collect(phase, case, out);
                }
                if let Some(default) = default.as_deref() {
                    collect(phase, default, out);
                }
            }
        }
    }

    let root = workspace();
    let recipes = std::fs::read_dir(root.join("recipes"))
        .expect("recipes/ is readable")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.join("bundle.json").is_file())
        .collect::<Vec<_>>();
    let mut found = 0;
    for dir in recipes {
        let recipe = format!("recipes/{}", dir.file_name().unwrap().to_string_lossy());
        let bundle = Bundle::compile_with(&dir, &root.join("agents"), &root.join("adapters"))
            .unwrap_or_else(|error| panic!("{recipe} compiles: {error}"));
        let mut sequences = Vec::new();
        for (phase, seat) in &bundle.seats {
            collect(phase, &seat.body, &mut sequences);
        }
        for (phase, steps) in sequences {
            let hard = hard_words(&bundle.machine, phase);
            for (index, step) in steps.iter().enumerate() {
                if !step.results.iter().any(|word| word == "security-hold") {
                    continue;
                }
                found += 1;
                assert!(
                    hard.contains("security-hold"),
                    "{recipe} {phase}:{} can report security-hold but its table arms are not all hard",
                    step.name
                );
                if index + 1 < steps.len() {
                    assert!(
                        step.ends_on.iter().any(|word| word == "security-hold"),
                        "{recipe} {phase}:{} can report security-hold but does not compile it as an ending",
                        step.name
                    );
                }
            }
        }
    }
    assert!(
        found > 0,
        "no shipped sequence reports security-hold; the property would be vacuous"
    );
}

fn copy_verify_recipe(dst: &Path) -> PathBuf {
    let src = workspace().join("recipes/verify");
    std::fs::create_dir_all(dst).unwrap();
    for file in ["bundle.json", "policy.json"] {
        std::fs::copy(src.join(file), dst.join(file)).unwrap();
    }
    dst.canonicalize().unwrap()
}

/// Ruling 2 through `Bundle::compile_with`: a derived overlay over shipped
/// `recipes/verify` that prepends a weaker guard ahead of
/// `REVIEW-RESIDUAL-ABOVE-MEDIUM` is refused as a composed policy error
/// naming both rules and the composition chain.
#[test]
fn compile_refuses_shadowing_overlay_with_composed_chain() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    copy_verify_recipe(&root.join("verify"));
    let derived = root.join("derived");
    std::fs::create_dir_all(&derived).unwrap();
    std::fs::write(
        derived.join("bundle.json"),
        serde_json::to_vec(&json!({
            "name": "derived",
            "extends": "verify",
            "policy": "policy.json"
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(
        derived.join("policy.json"),
        serde_json::to_vec(&json!({
            "rules": [{
                "id": "REVIEW-RESIDUAL-ABOVE-LOW",
                "from": "review",
                "result": "residual",
                "when": {"max_residual_severity_above": "low"},
                "next": "stop",
                "severity": "hard",
                "reason": "stop any residual above low"
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let ws = workspace();
    let Err(CompileError::ComposedPolicy(refusal, chain)) =
        Bundle::compile_with(&derived, &ws.join("agents"), &ws.join("adapters"))
    else {
        panic!("expected composed policy refusal");
    };
    assert_eq!(
        *refusal,
        PolicyError::Refused(Refusal::Order(Finding::Shadowed {
            rule: "REVIEW-RESIDUAL-ABOVE-MEDIUM".into(),
            behind: "REVIEW-RESIDUAL-ABOVE-LOW".into(),
        }))
    );
    assert_eq!(chain, "composed: derived -> verify");
}

/// Ruling 4 through `Bundle::compile_with`: a table whose finite-domain sweep
/// exceeds `SWEEP_BUDGET` is refused as `Refusal::Unswept(AuditError::Budget)`
/// (the core's `audit` tests prove the budget check runs before evaluating
/// any valuation). Rules are ordered from strictest to broadest so none is dead.
#[test]
fn compile_refuses_table_exceeding_sweep_budget() {
    let dir = tempfile::tempdir().unwrap();
    let leaf = copy_verify_recipe(&dir.path().join("verify"));
    let mut policy = read_json(&leaf.join("policy.json"));
    // Three counters at thresholds {2, 5, 8, 11} (13 samples each) ×
    // strategy (5) × 3 engine flags (2^3) = 87,880 > SWEEP_BUDGET (65,536).
    let extra = [
        json!({"id": "R11", "from": "review", "result": "clean",
               "when": {"visits_verify_gte": 11, "visits_review_gte": 11, "consecutive_failures_gte": 11},
               "next": "done", "reason": "r"}),
        json!({"id": "R8", "from": "review", "result": "clean",
               "when": {"visits_verify_gte": 8, "visits_review_gte": 8, "consecutive_failures_gte": 8},
               "next": "done", "reason": "r"}),
        json!({"id": "R5", "from": "review", "result": "clean",
               "when": {"visits_verify_gte": 5, "visits_review_gte": 5, "consecutive_failures_gte": 5},
               "next": "done", "reason": "r"}),
        json!({"id": "R2", "from": "review", "result": "clean",
               "when": {
                   "visits_verify_gte": 2, "visits_review_gte": 2, "consecutive_failures_gte": 2,
                   "strategy_in": ["chore"], "drift_detected": true, "dirty_worktrees": true,
                   "fixes_docs_only": true
               }, "next": "done", "reason": "r"}),
    ];
    let rules = policy["rules"].as_array_mut().unwrap();
    let clean_pos = rules
        .iter()
        .position(|rule| rule["id"] == "REVIEW-CLEAN")
        .unwrap();
    rules.splice(clean_pos..clean_pos, extra);
    std::fs::write(
        leaf.join("policy.json"),
        serde_json::to_vec(&policy).unwrap(),
    )
    .unwrap();
    let ws = workspace();
    let Err(CompileError::Policy(refusal)) =
        Bundle::compile_with(&leaf, &ws.join("agents"), &ws.join("adapters"))
    else {
        panic!("expected policy budget refusal");
    };
    assert_eq!(
        refusal,
        PolicyError::Refused(Refusal::Unswept(AuditError::Budget {
            phase: "review".into(),
            result: "clean".into(),
            valuations: 87_880,
            budget: SWEEP_BUDGET,
        }))
    );
}
