//! Issue #1569: live workspace truth for the shipped recipe topology audit in
//! `docs/guides/recipe-authoring.md`.
//!
//! Compiles every shipped recipe under `recipes/` (via
//! [`workspace_recipes`](super::workspace_truth::workspace_recipes)) against
//! the live library and adapters, derives each recipe's portability class
//! (via [`portable_names`](crate::portable_recipes::portable_names)), ordered
//! authoring → review primary `(provider, model)` bindings (per strategy where
//! strategy-selected), `implement` → `review` topology, summary counts,
//! `adapters/codex.json`'s `work-site` `identity.applies_to` version pin, and
//! rework targets, and holds `docs/guides/recipe-authoring.md` to those live
//! facts.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use brokkr_core::policy::Machine;
use brokkr_runtime::agents::ResumeIdentity;
use brokkr_runtime::bundle::SELECT_STRATEGIES;
use brokkr_runtime::{Adapters, Bundle, Candidate, Invocation, SeatBody, SeatClass, StepBody};

use super::workspace_truth::workspace_recipes;
use crate::portable_recipes::portable_names;
use crate::workspace_root::{read, workspace};

const GUIDE: &str = "docs/guides/recipe-authoring.md";
const START_MARKER: &str = "<!-- shipped-recipe-audit:start -->";
const END_MARKER: &str = "<!-- shipped-recipe-audit:end -->";
const SUMMARY_PREFIX: &str = "Audit summary (";

/// Primary-provider pairing between a recipe's `implement` and `review` seats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TopologyKind {
    CrossVendor,
    SingleVendor,
    NoPair,
}

impl TopologyKind {
    fn as_str(self) -> &'static str {
        match self {
            TopologyKind::CrossVendor => "cross-vendor",
            TopologyKind::SingleVendor => "single-vendor",
            TopologyKind::NoPair => "no-pair",
        }
    }

    fn parse(label: &str) -> Option<Self> {
        match label {
            "cross-vendor" => Some(TopologyKind::CrossVendor),
            "single-vendor" => Some(TopologyKind::SingleVendor),
            "no-pair" => Some(TopologyKind::NoPair),
            _ => None,
        }
    }
}

/// Portability classification from decision 0087 ruling 5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecipeClass {
    Portable,
    BrokkrOnly,
}

impl RecipeClass {
    fn as_str(self) -> &'static str {
        match self {
            RecipeClass::Portable => "portable",
            RecipeClass::BrokkrOnly => "Brokkr-only",
        }
    }

    fn parse(label: &str) -> Option<Self> {
        match label {
            "portable" => Some(RecipeClass::Portable),
            "Brokkr-only" => Some(RecipeClass::BrokkrOnly),
            _ => None,
        }
    }
}

/// One primary `(provider, model)` binding derived from a compiled seat or
/// parsed from a documented audit cell.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct PrimaryBinding {
    provider: String,
    model: String,
}

/// Ordered authoring (`left`) and review (`right`) primary model bindings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct SideBindings {
    left: BTreeSet<PrimaryBinding>,
    right: BTreeSet<PrimaryBinding>,
}

/// Live facts derived from a compiled shipped recipe bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LiveRecipe {
    class: RecipeClass,
    topology: TopologyKind,
    overall: SideBindings,
    by_strategy: Option<BTreeMap<String, SideBindings>>,
}

impl LiveRecipe {
    /// True when the recipe's authoring (`left`) bindings vary across
    /// strategies, so a merged uniform cell would obscure which author runs on
    /// which strategy.
    fn requires_per_strategy(&self) -> bool {
        let Some(by_strategy) = &self.by_strategy else {
            return false;
        };
        let mut lefts = by_strategy.values().map(|sides| &sides.left);
        let Some(first) = lefts.next() else {
            return false;
        };
        lefts.any(|left| left != first)
    }
}

/// Parsed fields of one row in the guide's shipped-recipe audit table.
#[derive(Debug, Clone, PartialEq, Eq)]
struct AuditRow {
    class: RecipeClass,
    pair_cell: String,
    topology: TopologyKind,
}

/// Parsed representation of one row's `Implement → Review primary` cell.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ParsedPairCell {
    Uniform(SideBindings),
    ByStrategy(BTreeMap<String, SideBindings>),
}

/// Parsed audit block between `START_MARKER` and `END_MARKER`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedAudit {
    rows: BTreeMap<String, AuditRow>,
    summary_line: Option<String>,
}

/// Extract the canonical model name from an inline driver command, resolving a
/// concrete wire model id back to its adapter alias when present.
fn inline_model(provider: &str, command: &[String], adapters: &Adapters) -> Option<String> {
    let adapter = adapters.adapter(provider);
    let flag = adapter
        .and_then(|a| a.model_flag.as_deref())
        .unwrap_or("--model");
    let raw = command
        .windows(2)
        .find_map(|pair| (pair[0] == flag).then_some(pair[1].as_str()))?;
    let canonical = adapter
        .and_then(|a| {
            a.models
                .iter()
                .find_map(|(alias, concrete)| (concrete == raw).then_some(alias.as_str()))
        })
        .unwrap_or(raw);
    Some(canonical.to_string())
}

/// Extract a primary `(provider, model)` binding from a single invocation site,
/// ignoring deterministic `exec` drivers.
fn single_binding(
    candidates: &[Candidate],
    command: &[String],
    adapters: &Adapters,
) -> Option<PrimaryBinding> {
    if let Some(first) = candidates.first() {
        return (first.provider != "exec").then(|| PrimaryBinding {
            provider: first.provider.clone(),
            model: first.model.clone(),
        });
    }
    let provider = command
        .windows(2)
        .find_map(|pair| (pair[0] == "driver").then_some(pair[1].as_str()))?;
    if provider == "exec" {
        return None;
    }
    let model = inline_model(provider, command, adapters).unwrap_or_default();
    Some(PrimaryBinding {
        provider: provider.to_string(),
        model,
    })
}

/// Collect primary `(provider, model)` bindings from an executable `Invocation`.
fn invocation_bindings<C>(
    invocation: &Invocation<C>,
    adapters: &Adapters,
    out: &mut BTreeSet<PrimaryBinding>,
) {
    match invocation {
        Invocation::Single {
            candidates,
            command,
            ..
        } => {
            if let Some(binding) = single_binding(candidates, command, adapters) {
                out.insert(binding);
            }
        }
        Invocation::Panel { members, .. } => {
            for member in members {
                if let Some(binding) = single_binding(&member.candidates, &member.command, adapters)
                {
                    out.insert(binding);
                }
            }
        }
    }
}

/// Collect primary `(provider, model)` bindings from a `SeatBody`.
fn body_bindings(body: &SeatBody, adapters: &Adapters) -> BTreeSet<PrimaryBinding> {
    let mut out = BTreeSet::new();
    match body {
        SeatBody::Invocation(inv) => invocation_bindings(inv, adapters, &mut out),
        SeatBody::Sequence { steps } => {
            for step in steps {
                if let StepBody::Invocation(inv) = &step.body {
                    invocation_bindings(inv, adapters, &mut out);
                }
            }
        }
        SeatBody::Select { cases, default } => {
            for case_body in cases.values() {
                out.extend(body_bindings(case_body, adapters));
            }
            if let Some(default_body) = default {
                out.extend(body_bindings(default_body, adapters));
            }
        }
    }
    out
}

/// Resolve primary `(provider, model)` bindings for a specific strategy key on
/// a `SeatBody`.
fn strategy_bindings(
    body: &SeatBody,
    strategy: &str,
    adapters: &Adapters,
) -> BTreeSet<PrimaryBinding> {
    match body {
        SeatBody::Select { cases, default } => {
            if let Some(case_body) = cases.get(strategy) {
                body_bindings(case_body, adapters)
            } else if let Some(default_body) = default {
                body_bindings(default_body, adapters)
            } else {
                BTreeSet::new()
            }
        }
        SeatBody::Invocation(_) | SeatBody::Sequence { .. } => body_bindings(body, adapters),
    }
}

/// Project a set of primary bindings to its distinct provider names.
fn provider_names(bindings: &BTreeSet<PrimaryBinding>) -> BTreeSet<String> {
    bindings.iter().map(|b| b.provider.clone()).collect()
}

/// Classify a pair of primary binding sets by provider independence.
fn classify_pair(
    implement: &BTreeSet<PrimaryBinding>,
    review: &BTreeSet<PrimaryBinding>,
) -> TopologyKind {
    let imp_providers = provider_names(implement);
    let rev_providers = provider_names(review);
    if imp_providers.is_empty() || rev_providers.is_empty() {
        return TopologyKind::NoPair;
    }
    let has_distinct = imp_providers
        .iter()
        .any(|imp| rev_providers.iter().any(|rev| rev != imp));
    if has_distinct {
        TopologyKind::CrossVendor
    } else {
        TopologyKind::SingleVendor
    }
}

/// Derive a compiled bundle's `implement` → `review` topology from its live
/// seats. Whenever either seat is strategy-selected, all four compiler
/// [`SELECT_STRATEGIES`] are checked (covering `default`-handled strategies as
/// well as explicit `cases`), and the bundle is `CrossVendor` only when every
/// strategy achieves cross-vendor coverage.
fn bundle_topology(bundle: &Bundle, adapters: &Adapters) -> TopologyKind {
    let (Some(implement), Some(review)) =
        (bundle.seats.get("implement"), bundle.seats.get("review"))
    else {
        return TopologyKind::NoPair;
    };
    let is_selected = matches!(implement.body, SeatBody::Select { .. })
        || matches!(review.body, SeatBody::Select { .. });
    if !is_selected {
        return classify_pair(
            &body_bindings(&implement.body, adapters),
            &body_bindings(&review.body, adapters),
        );
    }
    let per_strategy: Vec<TopologyKind> = SELECT_STRATEGIES
        .iter()
        .map(|strategy| {
            classify_pair(
                &strategy_bindings(&implement.body, strategy, adapters),
                &strategy_bindings(&review.body, strategy, adapters),
            )
        })
        .collect();
    if per_strategy.iter().all(|k| *k == TopologyKind::CrossVendor) {
        TopologyKind::CrossVendor
    } else if per_strategy.contains(&TopologyKind::NoPair) {
        TopologyKind::NoPair
    } else {
        TopologyKind::SingleVendor
    }
}

/// Derive ordered authoring (`left`) and review (`right`) primary bindings for
/// a compiled bundle, plus per-strategy bindings when either `implement` or
/// `review` uses `SeatBody::Select`.
///
/// When a recipe has no `implement` seat (e.g. `research` / `research-dsh`),
/// `left` collects bindings from any non-`review` work seat so `NoPair` rows
/// are pinned to live work models rather than checked against an empty set.
fn bundle_side_bindings(
    bundle: &Bundle,
    adapters: &Adapters,
) -> (SideBindings, Option<BTreeMap<String, SideBindings>>) {
    let left = if let Some(implement) = bundle.seats.get("implement") {
        body_bindings(&implement.body, adapters)
    } else {
        let mut work = BTreeSet::new();
        for (name, seat) in &bundle.seats {
            if name != "review" && !seat.has_gate() {
                work.extend(body_bindings(&seat.body, adapters));
            }
        }
        work
    };
    let right = bundle
        .seats
        .get("review")
        .map(|seat| body_bindings(&seat.body, adapters))
        .unwrap_or_default();
    let overall = SideBindings { left, right };

    let by_strategy = match (bundle.seats.get("implement"), bundle.seats.get("review")) {
        (Some(imp), Some(rev))
            if matches!(imp.body, SeatBody::Select { .. })
                || matches!(rev.body, SeatBody::Select { .. }) =>
        {
            let map = SELECT_STRATEGIES
                .iter()
                .map(|strategy| {
                    (
                        (*strategy).to_string(),
                        SideBindings {
                            left: strategy_bindings(&imp.body, strategy, adapters),
                            right: strategy_bindings(&rev.body, strategy, adapters),
                        },
                    )
                })
                .collect();
            Some(map)
        }
        _ => None,
    };

    (overall, by_strategy)
}

/// Verify that no non-terminal rule from `verify:fail` or `review` (including
/// `review:residual` and `review:clean` spec-defect returns) routes rework to
/// a separate cold-handoff patcher phase.
fn cold_handoff_findings(recipe: &str, machine: &Machine) -> Vec<String> {
    let mut findings = Vec::new();
    for rule in &machine.rules {
        let allowed_targets: &[&str] = if rule.from == "verify" && rule.result == "fail" {
            &["implement"]
        } else if rule.from == "review" {
            &["implement", "specify", "ship"]
        } else {
            continue;
        };
        let Some(next) = rule.next.as_deref() else {
            continue;
        };
        if machine.terminal.iter().any(|t| t == next) || allowed_targets.contains(&next) {
            continue;
        }
        findings.push(format!(
            "recipes/{recipe}: rule `{}` routes ({}, {}) to `{next}` instead of `implement`",
            rule.id, rule.from, rule.result
        ));
    }
    findings
}

/// Extract non-empty backticked spans in order from `text`.
fn backticked_spans(text: &str) -> Vec<String> {
    text.split('`')
        .enumerate()
        .filter(|&(idx, span)| idx % 2 == 1 && !span.is_empty())
        .map(|(_, span)| span.to_string())
        .collect()
}

/// Parse `` `<provider>` (`<m1>`, `<m2>`, ...) `` bindings from one side of an
/// audit arrow. Preserves unknown provider names so bogus entries fail exact
/// comparison, and rejects bare known providers missing their parenthesized
/// primary model.
fn parse_side_bindings(
    side: &str,
    known_providers: &BTreeSet<String>,
) -> Result<BTreeSet<PrimaryBinding>, String> {
    let mut bindings = BTreeSet::new();
    let mut rest = side;
    while let Some(open_tick) = rest.find('`') {
        let after_open = &rest[open_tick + 1..];
        let Some(close_tick) = after_open.find('`') else {
            return Err(format!("unclosed backtick in `{side}`"));
        };
        let token = &after_open[..close_tick];
        rest = &after_open[close_tick + 1..];
        if let Some(after_paren) = rest.trim_start().strip_prefix('(') {
            let Some(close_paren) = after_paren.find(')') else {
                return Err(format!("unclosed parenthesis after `{token}` in `{side}`"));
            };
            let inside = &after_paren[..close_paren];
            let models = backticked_spans(inside);
            if models.is_empty() {
                return Err(format!(
                    "provider `{token}` has no backticked model inside `({inside})`"
                ));
            }
            for model in models {
                bindings.insert(PrimaryBinding {
                    provider: token.to_string(),
                    model,
                });
            }
            rest = &after_paren[close_paren + 1..];
        } else if known_providers.contains(token) {
            return Err(format!(
                "provider `{token}` in `{side}` must name its primary model in parentheses"
            ));
        }
    }
    Ok(bindings)
}

/// Split one `<left> (→ | ←) <right>` clause into ordered `(left, right)`
/// text, rejecting missing or repeated arrows.
fn split_arrow(clause: &str) -> Result<(&str, &str), String> {
    let mut parts = clause.split(['→', '←']);
    let left = parts.next().unwrap_or("");
    let Some(right) = parts.next() else {
        return Err(format!("missing `→` or `←` arrow in `{clause}`"));
    };
    if parts.next().is_some() {
        return Err(format!("multiple arrows in `{clause}`"));
    }
    Ok((left.trim(), right.trim()))
}

/// Parse one row's `Implement → Review primary` cell into either a uniform
/// `(left, right)` binding pair or a per-strategy map.
fn parse_pair_cell(
    pair_cell: &str,
    known_providers: &BTreeSet<String>,
) -> Result<ParsedPairCell, String> {
    let clauses: Vec<&str> = pair_cell.split(';').map(str::trim).collect();
    if clauses.len() == 1 && !clauses[0].contains(':') {
        let (left_str, right_str) = split_arrow(clauses[0])?;
        return Ok(ParsedPairCell::Uniform(SideBindings {
            left: parse_side_bindings(left_str, known_providers)?,
            right: parse_side_bindings(right_str, known_providers)?,
        }));
    }
    let mut by_strategy = BTreeMap::new();
    for clause in clauses {
        let Some((raw_strategy, body)) = clause.split_once(':') else {
            return Err(format!("strategy clause missing `:` in `{clause}`"));
        };
        let strategy = raw_strategy.trim().trim_matches('`');
        if !SELECT_STRATEGIES.contains(&strategy) {
            return Err(format!("unknown strategy `{strategy}` in `{clause}`"));
        }
        let (left_str, right_str) = split_arrow(body.trim())?;
        let sides = SideBindings {
            left: parse_side_bindings(left_str, known_providers)?,
            right: parse_side_bindings(right_str, known_providers)?,
        };
        if by_strategy.insert(strategy.to_string(), sides).is_some() {
            return Err(format!("duplicate strategy `{strategy}` in `{pair_cell}`"));
        }
    }
    Ok(ParsedPairCell::ByStrategy(by_strategy))
}

/// Format the expected summary header carrying exact live counts.
fn expected_summary_prefix(live: &BTreeMap<String, LiveRecipe>) -> String {
    let total = live.len();
    let cross = live
        .values()
        .filter(|r| r.topology == TopologyKind::CrossVendor)
        .count();
    let single = live
        .values()
        .filter(|r| r.topology == TopologyKind::SingleVendor)
        .count();
    let no_pair = live
        .values()
        .filter(|r| r.topology == TopologyKind::NoPair)
        .count();
    format!(
        "{SUMMARY_PREFIX}{total} recipes: {cross} cross-vendor, {single} single-vendor, {no_pair} no-pair):"
    )
}

/// Parse one pipe-delimited row of the shipped-recipe audit table.
fn parse_audit_row(line: &str) -> Result<(String, AuditRow), String> {
    let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
    if cells.len() != 5 {
        return Err(format!("{GUIDE}: malformed audit row `{line}`"));
    }
    let recipe = cells[0].trim_matches('`').to_string();
    let Some(class) = RecipeClass::parse(cells[1]) else {
        return Err(format!(
            "{GUIDE}: recipe `{recipe}` has unknown class `{}`",
            cells[1]
        ));
    };
    let raw_topology = cells[3].trim_matches('`');
    let Some(topology) = TopologyKind::parse(raw_topology) else {
        return Err(format!(
            "{GUIDE}: recipe `{recipe}` has unknown topology `{raw_topology}`"
        ));
    };
    Ok((
        recipe,
        AuditRow {
            class,
            pair_cell: cells[2].to_string(),
            topology,
        },
    ))
}

/// Parse the audit table rows and summary line between `START_MARKER` and
/// `END_MARKER`.
fn parse_audit_block(doc: &str) -> Result<ParsedAudit, Vec<String>> {
    let Some((_, after_start)) = doc.split_once(START_MARKER) else {
        return Err(vec![format!("{GUIDE}: missing `{START_MARKER}`")]);
    };
    let Some((inside, _)) = after_start.split_once(END_MARKER) else {
        return Err(vec![format!("{GUIDE}: missing `{END_MARKER}`")]);
    };
    let mut rows = BTreeMap::new();
    let mut errors = Vec::new();
    let data_lines = inside
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with('|'))
        .skip(2);
    for line in data_lines {
        match parse_audit_row(line) {
            Ok((recipe, row)) => {
                if rows.insert(recipe.clone(), row).is_some() {
                    errors.push(format!("{GUIDE}: duplicate audit row for `{recipe}`"));
                }
            }
            Err(error) => errors.push(error),
        }
    }
    let summary_line = inside
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with(SUMMARY_PREFIX))
        .map(str::to_string);
    if errors.is_empty() {
        Ok(ParsedAudit { rows, summary_line })
    } else {
        Err(errors)
    }
}

/// Compare one row's ordered primary `(provider, model)` bindings against the
/// live compiled recipe.
fn check_bindings_against_live(
    recipe: &str,
    pair_cell: &str,
    expected: &LiveRecipe,
    known_providers: &BTreeSet<String>,
    findings: &mut Vec<String>,
) {
    let parsed = match parse_pair_cell(pair_cell, known_providers) {
        Ok(parsed) => parsed,
        Err(error) => {
            findings.push(format!("{GUIDE}: recipe `{recipe}` {error}"));
            return;
        }
    };
    match parsed {
        ParsedPairCell::Uniform(actual) => {
            if expected.requires_per_strategy() {
                findings.push(format!(
                    "{GUIDE}: recipe `{recipe}` varies its authoring bindings across strategies and must document each strategy"
                ));
            } else if actual != expected.overall {
                findings.push(format!(
                    "{GUIDE}: recipe `{recipe}` bindings {actual:?} do not match live {:?}",
                    expected.overall
                ));
            }
        }
        ParsedPairCell::ByStrategy(actual) => {
            let Some(expected_by_strategy) = &expected.by_strategy else {
                findings.push(format!(
                    "{GUIDE}: recipe `{recipe}` documents strategy clauses, but live bundle is not strategy-selected"
                ));
                return;
            };
            if &actual != expected_by_strategy {
                findings.push(format!(
                    "{GUIDE}: recipe `{recipe}` per-strategy bindings {actual:?} do not match live {expected_by_strategy:?}"
                ));
            }
        }
    }
}

/// Compare one parsed table row against its live compiled recipe facts.
fn check_row_against_live(
    recipe: &str,
    actual: &AuditRow,
    expected: &LiveRecipe,
    known_providers: &BTreeSet<String>,
    findings: &mut Vec<String>,
) {
    if actual.class != expected.class {
        findings.push(format!(
            "{GUIDE}: recipe `{recipe}` class is `{}`, live classification is `{}`",
            actual.class.as_str(),
            expected.class.as_str()
        ));
    }
    if actual.topology != expected.topology {
        findings.push(format!(
            "{GUIDE}: recipe `{recipe}` topology is `{}`, live compiled bundle is `{}`",
            actual.topology.as_str(),
            expected.topology.as_str()
        ));
    }
    check_bindings_against_live(
        recipe,
        &actual.pair_cell,
        expected,
        known_providers,
        findings,
    );
}

/// Compare the documented audit block against live compiled recipe facts.
fn audit_table_findings(doc: &str, live: &BTreeMap<String, LiveRecipe>) -> Vec<String> {
    let parsed = match parse_audit_block(doc) {
        Ok(parsed) => parsed,
        Err(errors) => return errors,
    };
    let known_providers: BTreeSet<String> = live
        .values()
        .flat_map(|r| {
            r.overall
                .left
                .iter()
                .chain(r.overall.right.iter())
                .map(|b| b.provider.clone())
        })
        .collect();
    let mut findings = Vec::new();
    for (recipe, expected) in live {
        match parsed.rows.get(recipe) {
            None => findings.push(format!(
                "{GUIDE}: shipped recipe audit omits live recipe `{recipe}`"
            )),
            Some(actual) => {
                check_row_against_live(recipe, actual, expected, &known_providers, &mut findings);
            }
        }
    }
    for extra in parsed.rows.keys() {
        if !live.contains_key(extra) {
            findings.push(format!(
                "{GUIDE}: shipped recipe audit names `{extra}`, which is not under recipes/"
            ));
        }
    }
    let expected_summary = expected_summary_prefix(live);
    match parsed.summary_line.as_deref() {
        None => findings.push(format!(
            "{GUIDE}: missing audit summary line starting with `{expected_summary}`"
        )),
        Some(line) if !line.starts_with(&expected_summary) => findings.push(format!(
            "{GUIDE}: audit summary `{line}` does not start with `{expected_summary}`"
        )),
        Some(_) => {}
    }
    findings
}

/// Verify that the guide's warm-resume paragraph cites the exact live
/// `identity.applies_to` pin of `adapters/codex.json`'s `work-site` shape.
fn codex_resume_pin_findings(doc: &str, adapters: &Adapters) -> Vec<String> {
    let Some(codex) = adapters.adapter("codex") else {
        return vec!["adapters/codex.json missing from loaded adapters".to_string()];
    };
    let Some(shape) = codex.resume.shape("work-site") else {
        return vec!["adapters/codex.json missing `resume.work-site` shape".to_string()];
    };
    let ResumeIdentity::Measured { applies_to, .. } = &shape.identity else {
        return vec!["adapters/codex.json `resume.work-site` has unmeasured identity".to_string()];
    };
    let expected = format!("`identity.applies_to: \"{applies_to}\"`");
    if doc.contains(&expected) {
        Vec::new()
    } else {
        vec![format!(
            "{GUIDE}: warm-resume section does not cite live codex work-site pin {expected}"
        )]
    }
}

/// Compile every shipped recipe under `recipes/` and return its live facts,
/// loaded adapters, and any cold-handoff rework findings.
fn live_shipped_recipes(root: &Path) -> (BTreeMap<String, LiveRecipe>, Adapters, Vec<String>) {
    let adapters = Adapters::load(&root.join("adapters")).expect("shipped adapters load");
    let portable = portable_names();
    let mut live = BTreeMap::new();
    let mut rework_findings = Vec::new();
    for name in workspace_recipes(root) {
        let dir = root.join("recipes").join(&name);
        let bundle = Bundle::compile_with(&dir, &root.join("agents"), &root.join("adapters"))
            .unwrap_or_else(|error| panic!("recipes/{name} must compile: {error}"));
        let class = if portable.contains(name.as_str()) {
            RecipeClass::Portable
        } else {
            RecipeClass::BrokkrOnly
        };
        let (overall, by_strategy) = bundle_side_bindings(&bundle, &adapters);
        live.insert(
            name.clone(),
            LiveRecipe {
                class,
                topology: bundle_topology(&bundle, &adapters),
                overall,
                by_strategy,
            },
        );
        rework_findings.extend(cold_handoff_findings(&name, &bundle.machine));
    }
    (live, adapters, rework_findings)
}

/// Helper building a minimal single-provider inline `SeatBody` for topology
/// classification unit tests.
fn inline_provider_body(provider: &str, model: &str, class: SeatClass) -> SeatBody {
    let command = if provider == "exec" {
        vec![
            "brokkr".to_string(),
            "driver".to_string(),
            "exec".to_string(),
            "--".to_string(),
            "bash".to_string(),
            "check.sh".to_string(),
        ]
    } else {
        vec![
            "brokkr".to_string(),
            "driver".to_string(),
            provider.to_string(),
            "--".to_string(),
            "--model".to_string(),
            model.to_string(),
        ]
    };
    SeatBody::Invocation(Invocation::Single {
        role_path: PathBuf::new(),
        command,
        candidates: Vec::new(),
        written: Vec::new(),
        class,
    })
}

/// Helper building a `SideBindings` from `(provider, model)` slices.
fn side_fixture(left: &[(&str, &str)], right: &[(&str, &str)]) -> SideBindings {
    SideBindings {
        left: left
            .iter()
            .map(|(p, m)| PrimaryBinding {
                provider: (*p).to_string(),
                model: (*m).to_string(),
            })
            .collect(),
        right: right
            .iter()
            .map(|(p, m)| PrimaryBinding {
                provider: (*p).to_string(),
                model: (*m).to_string(),
            })
            .collect(),
    }
}

/// Helper building a uniform `LiveRecipe` fixture for audit-table unit tests.
fn live_fixture(
    class: RecipeClass,
    topology: TopologyKind,
    left: &[(&str, &str)],
    right: &[(&str, &str)],
) -> LiveRecipe {
    LiveRecipe {
        class,
        topology,
        overall: side_fixture(left, right),
        by_strategy: None,
    }
}

/// Helper wrapping rows and optional summary text in the audit markers and
/// standard table header.
fn audit_block(body: &str) -> String {
    format!(
        "{START_MARKER}\n\
         | Recipe | Class | Implement → Review primary | Topology | Rework and audit verdict |\n\
         |---|---|---|---|---|\n\
         {body}\n\
         {END_MARKER}"
    )
}

/// Helper building a valid synthetic phase machine with base happy-path rules
/// plus caller-supplied rework rules.
fn synthetic_machine(extra_phases: &[&str], extra_rules: Vec<serde_json::Value>) -> Machine {
    let mut phases: Vec<&str> = vec!["implement", "verify", "review", "ship", "done", "stop"];
    phases.extend_from_slice(extra_phases);
    let mut rules = vec![
        serde_json::json!({"id": "IMPL-OK", "from": "implement", "result": "complete", "next": "verify", "reason": "ok"}),
        serde_json::json!({"id": "IMPL-BROKEN", "from": "implement", "result": "broken", "next": "stop", "reason": "stop"}),
        serde_json::json!({"id": "VERIFY-PASS", "from": "verify", "result": "pass", "next": "review", "reason": "ok"}),
    ];
    rules.extend(extra_rules);
    rules.extend([
        serde_json::json!({"id": "REVIEW-CLEAN", "from": "review", "result": "clean", "next": "ship", "reason": "ok"}),
        serde_json::json!({"id": "REVIEW-RESIDUAL-OK", "from": "review", "result": "residual", "next": "ship", "reason": "low debt ships"}),
        serde_json::json!({"id": "REVIEW-SEC", "from": "review", "result": "security-hold", "next": "stop", "reason": "hard stop"}),
        serde_json::json!({"id": "SHIP-OK", "from": "ship", "result": "shipped", "next": "done", "reason": "done"}),
    ]);
    let table = serde_json::json!({
        "schema": "forge.phase-machine/v2",
        "phases": phases,
        "initial": "implement",
        "terminal": ["done", "stop"],
        "shippable_from": ["review"],
        "rules": rules,
    });
    Machine::from_table(&table).expect("valid synthetic table")
}

#[test]
fn shipped_recipe_topology_audit_matches_live_bundles_and_has_no_cold_patcher() {
    let root = workspace();
    let (live, adapters, rework_findings) = live_shipped_recipes(&root);
    assert!(
        !live.is_empty(),
        "expected at least one recipe under recipes/"
    );
    assert!(
        rework_findings.is_empty(),
        "unexpected cold-handoff rework edges:\n{}",
        rework_findings.join("\n")
    );
    let guide = read(GUIDE);
    let findings = audit_table_findings(&guide, &live);
    assert!(
        findings.is_empty(),
        "shipped recipe audit table drifted from live bundles:\n{}",
        findings.join("\n")
    );
    let resume_findings = codex_resume_pin_findings(&guide, &adapters);
    assert!(
        resume_findings.is_empty(),
        "codex warm-resume pin drifted:\n{}",
        resume_findings.join("\n")
    );
}

fn live_with_self(name: &str, recipe: LiveRecipe) -> BTreeMap<String, LiveRecipe> {
    BTreeMap::from([
        (
            "self".to_string(),
            live_fixture(
                RecipeClass::BrokkrOnly,
                TopologyKind::CrossVendor,
                &[("claude", "opus")],
                &[("codex", "sol")],
            ),
        ),
        (name.to_string(), recipe),
    ])
}

#[test]
fn audit_checker_rejects_parse_errors_and_drift() {
    let live = live_with_self(
        "fast",
        live_fixture(
            RecipeClass::Portable,
            TopologyKind::SingleVendor,
            &[("claude", "opus")],
            &[("claude", "fable")],
        ),
    );

    assert_eq!(
        audit_table_findings("no markers here", &live),
        vec![format!("{GUIDE}: missing `{START_MARKER}`")]
    );
    assert_eq!(
        audit_table_findings(&format!("{START_MARKER}\nno end"), &live),
        vec![format!("{GUIDE}: missing `{END_MARKER}`")]
    );

    let parse_errors = audit_block(
        "| `bad-cols` | portable | ok |\n\
         | `bad-class` | unknown-class | `claude` (`opus`) → `claude` (`fable`) | `single-vendor` | ok |\n\
         | `bad-topo` | portable | `claude` (`opus`) → `claude` (`fable`) | `bogus` | ok |\n\
         | `self` | Brokkr-only | `claude` (`opus`) → `codex` (`sol`) | `cross-vendor` | ok |\n\
         | `self` | Brokkr-only | `claude` (`opus`) → `codex` (`sol`) | `cross-vendor` | dup |",
    );
    assert_eq!(
        audit_table_findings(&parse_errors, &live),
        vec![
            format!("{GUIDE}: malformed audit row `| `bad-cols` | portable | ok |`"),
            format!("{GUIDE}: recipe `bad-class` has unknown class `unknown-class`"),
            format!("{GUIDE}: recipe `bad-topo` has unknown topology `bogus`"),
            format!("{GUIDE}: duplicate audit row for `self`"),
        ]
    );

    let drifted = audit_block(
        "| `self` | portable | `claude` (`opus`) → `claude` (`fable`) | `single-vendor` | ok |\n\
         | `ghost` | Brokkr-only | none → none | `no-pair` | stale |\n\
         Audit summary (9 recipes: 1 cross-vendor, 1 single-vendor, 0 no-pair): drifted.",
    );
    assert_eq!(
        audit_table_findings(&drifted, &live),
        vec![
            format!("{GUIDE}: shipped recipe audit omits live recipe `fast`"),
            format!(
                "{GUIDE}: recipe `self` class is `portable`, live classification is `Brokkr-only`"
            ),
            format!(
                "{GUIDE}: recipe `self` topology is `single-vendor`, live compiled bundle is `cross-vendor`"
            ),
            format!(
                "{GUIDE}: recipe `self` bindings {:?} do not match live {:?}",
                side_fixture(&[("claude", "opus")], &[("claude", "fable")]),
                side_fixture(&[("claude", "opus")], &[("codex", "sol")]),
            ),
            format!("{GUIDE}: shipped recipe audit names `ghost`, which is not under recipes/"),
            format!(
                "{GUIDE}: audit summary `Audit summary (9 recipes: 1 cross-vendor, 1 single-vendor, 0 no-pair): drifted.` does not start with `Audit summary (2 recipes: 1 cross-vendor, 1 single-vendor, 0 no-pair):`"
            ),
        ]
    );

    let missing_summary = audit_block(
        "| `fast` | portable | `claude` (`opus`) → `claude` (`fable`) | `single-vendor` | ok |\n\
         | `self` | Brokkr-only | `claude` (`opus`) → `codex` (`sol`) | `cross-vendor` | ok |",
    );
    assert_eq!(
        audit_table_findings(&missing_summary, &live),
        vec![format!(
            "{GUIDE}: missing audit summary line starting with `Audit summary (2 recipes: 1 cross-vendor, 1 single-vendor, 0 no-pair):`"
        )]
    );
}

#[test]
fn audit_checker_rejects_swapped_direction_wrong_model_and_nopair_drift() {
    let live = live_with_self(
        "research",
        live_fixture(
            RecipeClass::BrokkrOnly,
            TopologyKind::NoPair,
            &[("claude", "fable")],
            &[],
        ),
    );

    // Swapped implement -> review direction on `self` (same unordered provider
    // set, wrong sides) and wrong model + provider on `no-pair` `research`.
    let swapped_and_nopair_drift = audit_block(
        "| `self` | Brokkr-only | `codex` (`sol`) → `claude` (`opus`) | `cross-vendor` | swapped |\n\
         | `research` | Brokkr-only | `codex` (`sol`) research → exec `verify` | `no-pair` | wrong |\n\
         Audit summary (2 recipes: 1 cross-vendor, 0 single-vendor, 1 no-pair): ok.",
    );
    assert_eq!(
        audit_table_findings(&swapped_and_nopair_drift, &live),
        vec![
            format!(
                "{GUIDE}: recipe `research` bindings {:?} do not match live {:?}",
                side_fixture(&[("codex", "sol")], &[]),
                side_fixture(&[("claude", "fable")], &[]),
            ),
            format!(
                "{GUIDE}: recipe `self` bindings {:?} do not match live {:?}",
                side_fixture(&[("codex", "sol")], &[("claude", "opus")]),
                side_fixture(&[("claude", "opus")], &[("codex", "sol")]),
            ),
        ]
    );

    // Same providers in the right direction, wrong model name on `self`, and
    // bare provider without parenthesized model on `research`.
    let model_drift = audit_block(
        "| `self` | Brokkr-only | `claude` (`fable`) → `codex` (`sol`) | `cross-vendor` | wrong model |\n\
         | `research` | Brokkr-only | `claude` research → exec `verify` | `no-pair` | bare provider |\n\
         Audit summary (2 recipes: 1 cross-vendor, 0 single-vendor, 1 no-pair): ok.",
    );
    assert_eq!(
        audit_table_findings(&model_drift, &live),
        vec![
            format!(
                "{GUIDE}: recipe `research` provider `claude` in ``claude` research` must name its primary model in parentheses"
            ),
            format!(
                "{GUIDE}: recipe `self` bindings {:?} do not match live {:?}",
                side_fixture(&[("claude", "fable")], &[("codex", "sol")]),
                side_fixture(&[("claude", "opus")], &[("codex", "sol")]),
            ),
        ]
    );
}

#[test]
fn codex_resume_pin_checker_rejects_drifted_version() {
    let root = workspace();
    let adapters = Adapters::load(&root.join("adapters")).expect("shipped adapters load");
    let findings = codex_resume_pin_findings("`identity.applies_to: \"0.160.0\"`", &adapters);
    assert_eq!(
        findings,
        vec![format!(
            "{GUIDE}: warm-resume section does not cite live codex work-site pin `identity.applies_to: \"0.154.0\"`"
        )]
    );
}

#[test]
fn bundle_topology_checks_all_select_strategies_defaults_and_exec_filter() {
    let root = workspace();
    let adapters = Adapters::load(&root.join("adapters")).expect("shipped adapters load");
    let mut bundle = Bundle::compile_with(
        &root.join("recipes/fast"),
        &root.join("agents"),
        &root.join("adapters"),
    )
    .expect("recipes/fast compiles");

    // Single-claude implement paired with a select review whose explicit case
    // `chore` is cross-vendor (`codex`) while `default` is same-vendor
    // (`claude`): feature/design/engine hit `default` (claude -> claude), so
    // the bundle is SingleVendor, not CrossVendor.
    let mut single_case = BTreeMap::new();
    single_case.insert(
        "chore".to_string(),
        inline_provider_body("codex", "gpt-6.2-sol", SeatClass::Gate),
    );
    bundle.seats.get_mut("implement").unwrap().body =
        inline_provider_body("claude", "claude-opus-5-5", SeatClass::Work);
    bundle.seats.get_mut("review").unwrap().body = SeatBody::Select {
        cases: single_case.clone(),
        default: Some(Box::new(inline_provider_body(
            "claude",
            "claude-fable-5-2",
            SeatClass::Gate,
        ))),
    };
    assert_eq!(
        bundle_topology(&bundle, &adapters),
        TopologyKind::SingleVendor
    );

    // Changing `default` to `codex` gives every strategy in SELECT_STRATEGIES
    // cross-vendor coverage -> CrossVendor.
    bundle.seats.get_mut("review").unwrap().body = SeatBody::Select {
        cases: single_case,
        default: Some(Box::new(inline_provider_body(
            "codex",
            "gpt-6.2-sol",
            SeatClass::Gate,
        ))),
    };
    assert_eq!(
        bundle_topology(&bundle, &adapters),
        TopologyKind::CrossVendor
    );

    // Compilable NoPair select: `chore` runs an `exec` driver (ignored as
    // non-model) while `default` runs `codex` -> chore has no review model,
    // yielding NoPair (and proving `exec` is never mistaken for a cross-vendor
    // model provider).
    let mut exec_case = BTreeMap::new();
    exec_case.insert(
        "chore".to_string(),
        inline_provider_body("exec", "", SeatClass::Gate),
    );
    bundle.seats.get_mut("review").unwrap().body = SeatBody::Select {
        cases: exec_case,
        default: Some(Box::new(inline_provider_body(
            "codex",
            "gpt-6.2-sol",
            SeatClass::Gate,
        ))),
    };
    assert_eq!(bundle_topology(&bundle, &adapters), TopologyKind::NoPair);

    // Direct `exec` review seat over a `claude` implement seat -> NoPair.
    bundle.seats.get_mut("review").unwrap().body =
        inline_provider_body("exec", "", SeatClass::Gate);
    assert_eq!(bundle_topology(&bundle, &adapters), TopologyKind::NoPair);

    // Removing the review seat entirely -> NoPair.
    bundle.seats.remove("review");
    assert_eq!(bundle_topology(&bundle, &adapters), TopologyKind::NoPair);
}

#[test]
fn cold_handoff_checker_flags_verify_fail_and_review_patcher_edges() {
    let patched = synthetic_machine(
        &["patcher"],
        vec![
            serde_json::json!({"id": "VERIFY-FAIL-PATCH", "from": "verify", "result": "fail", "next": "patcher", "reason": "cold verify patcher"}),
            serde_json::json!({"id": "REVIEW-CLEAN-SPEC-PATCH", "from": "review", "result": "clean", "when": {"spec_defect": true}, "next": "patcher", "reason": "cold spec patcher"}),
            serde_json::json!({"id": "REVIEW-PATCH", "from": "review", "result": "residual", "when": {"max_residual_severity_above": "low"}, "next": "patcher", "reason": "cold review patcher"}),
            serde_json::json!({"id": "PATCH-OK", "from": "patcher", "result": "complete", "next": "verify", "reason": "done"}),
        ],
    );
    assert_eq!(
        cold_handoff_findings("synthetic", &patched),
        vec![
            "recipes/synthetic: rule `VERIFY-FAIL-PATCH` routes (verify, fail) to `patcher` instead of `implement`",
            "recipes/synthetic: rule `REVIEW-CLEAN-SPEC-PATCH` routes (review, clean) to `patcher` instead of `implement`",
            "recipes/synthetic: rule `REVIEW-PATCH` routes (review, residual) to `patcher` instead of `implement`",
        ]
    );

    // Allowed targets (implement, specify, ship, terminal, park) produce zero findings.
    let clean = synthetic_machine(
        &["specify"],
        vec![
            serde_json::json!({"id": "SPEC-OK", "from": "specify", "result": "complete", "next": "implement", "reason": "ok"}),
            serde_json::json!({"id": "VERIFY-FAIL", "from": "verify", "result": "fail", "next": "implement", "reason": "back to author"}),
            serde_json::json!({"id": "REVIEW-CLEAN-SPEC", "from": "review", "result": "clean", "when": {"spec_defect": true}, "next": "specify", "reason": "back to spec"}),
            serde_json::json!({"id": "REVIEW-REFORGE", "from": "review", "result": "residual", "when": {"max_residual_severity_above": "low"}, "next": "implement", "reason": "back to author"}),
            serde_json::json!({"id": "REVIEW-PARK", "from": "review", "result": "residual", "when": {"max_residual_severity_at_most": "none"}, "park": true, "reason": "park"}),
        ],
    );
    assert!(cold_handoff_findings("clean", &clean).is_empty());
}

#[test]
fn audit_checker_rejects_strategy_clause_drift() {
    let mut by_strategy = BTreeMap::new();
    for strategy in ["chore", "feature", "design"] {
        by_strategy.insert(
            strategy.to_string(),
            side_fixture(&[("claude", "opus")], &[("codex", "sol")]),
        );
    }
    by_strategy.insert(
        "engine".to_string(),
        side_fixture(
            &[("codex", "sol")],
            &[("codex", "sol"), ("claude", "fable")],
        ),
    );
    let mut live = BTreeMap::new();
    live.insert(
        "triage".to_string(),
        LiveRecipe {
            class: RecipeClass::BrokkrOnly,
            topology: TopologyKind::CrossVendor,
            overall: side_fixture(
                &[("claude", "opus"), ("codex", "sol")],
                &[("codex", "sol"), ("claude", "fable")],
            ),
            by_strategy: Some(by_strategy.clone()),
        },
    );
    live.insert(
        "self".to_string(),
        live_fixture(
            RecipeClass::BrokkrOnly,
            TopologyKind::CrossVendor,
            &[("claude", "opus")],
            &[("codex", "sol")],
        ),
    );

    // Uniform summary for a strategy-varying recipe + strategy clauses on a
    // non-select recipe both fail.
    let mismatched_shapes = audit_block(
        "| `triage` | Brokkr-only | `claude` (`opus`) + `codex` (`sol`) → `codex` (`sol`) + `claude` (`fable`) | `cross-vendor` | merged |\n\
         | `self` | Brokkr-only | `chore`: `claude` (`opus`) → `codex` (`sol`) | `cross-vendor` | extra |\n\
         Audit summary (2 recipes: 2 cross-vendor, 0 single-vendor, 0 no-pair): ok.",
    );
    assert_eq!(
        audit_table_findings(&mismatched_shapes, &live),
        vec![
            format!(
                "{GUIDE}: recipe `self` documents strategy clauses, but live bundle is not strategy-selected"
            ),
            format!(
                "{GUIDE}: recipe `triage` varies its authoring bindings across strategies and must document each strategy"
            ),
        ]
    );

    // Swapping `chore` and `engine` clauses on `triage` fails exact
    // per-strategy comparison even though the union across strategies matches.
    let swapped_strategies = audit_block(
        "| `triage` | Brokkr-only | `chore`: `codex` (`sol`) → `codex` (`sol`) + `claude` (`fable`); `feature`: `claude` (`opus`) → `codex` (`sol`); `design`: `claude` (`opus`) → `codex` (`sol`); `engine`: `claude` (`opus`) → `codex` (`sol`) | `cross-vendor` | swapped |\n\
         | `self` | Brokkr-only | `claude` (`opus`) → `codex` (`sol`) | `cross-vendor` | ok |\n\
         Audit summary (2 recipes: 2 cross-vendor, 0 single-vendor, 0 no-pair): ok.",
    );
    let mut swapped_map = BTreeMap::new();
    swapped_map.insert(
        "chore".to_string(),
        side_fixture(
            &[("codex", "sol")],
            &[("codex", "sol"), ("claude", "fable")],
        ),
    );
    for strategy in ["feature", "design", "engine"] {
        swapped_map.insert(
            strategy.to_string(),
            side_fixture(&[("claude", "opus")], &[("codex", "sol")]),
        );
    }
    assert_eq!(
        audit_table_findings(&swapped_strategies, &live),
        vec![format!(
            "{GUIDE}: recipe `triage` per-strategy bindings {swapped_map:?} do not match live {by_strategy:?}"
        )]
    );
}
