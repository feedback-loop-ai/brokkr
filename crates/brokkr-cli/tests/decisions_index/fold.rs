//! Decision 0186. The register owns status, order and relationships.
//! The companion data assigns stable ordinals to historical text and
//! resolves each forward relationship down to its affected rulings.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write};
use std::fs;

use serde::{Deserialize, Serialize};

use super::{workspace, Decision, Ledger, Pointer, Status, DECISIONS};

const LIMIT: usize = 5;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    decision: u16,
    topic: String,
    rulings: Vec<usize>,
    #[serde(default)]
    backfill: Vec<usize>,
    #[serde(default)]
    other: Vec<usize>,
    #[serde(default)]
    proposed: Vec<usize>,
    #[serde(default)]
    amend: Vec<Change<String>>,
    #[serde(default)]
    replace: Vec<Change<Option<String>>>,
    #[serde(default)]
    snapshot: bool,
}

// Earlier decision, earlier ordinal, local ordinal and either a change
// description (amend) or the remaining scope (replace, null retires it).
#[derive(Debug, Deserialize, Serialize)]
struct Change<T>(u16, usize, usize, T);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Address(u16, usize);

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}.{}", self.0, self.1)
    }
}

#[derive(Debug)]
struct Ruling {
    line: usize,
    status: Status,
    label: String,
    changes: Vec<(Address, Effect)>,
    // Proposals constrain retirement order but never change the displayed scope.
    proposals: Vec<Address>,
    retired_by: Option<u16>,
}

type Register = BTreeMap<Address, Ruling>;

fn item_text(line: &str) -> &str {
    let line = line.trim_start();
    ["- ", "+ ", "* "]
        .into_iter()
        .find_map(|bullet| line.strip_prefix(bullet))
        .unwrap_or(line)
        .trim_start()
}

/// Inventory syntax only. No verb, title or keyword in prose decides
/// whether an amendment applies. Legacy lists also occur in context and
/// examples, so each such exclusion is explicit.
fn marker(line: &str) -> bool {
    let line = item_text(line);
    if line.starts_with("##") || dated(line) {
        return true;
    }
    let item = line.strip_prefix("**").unwrap_or(line);
    numbered_item(item).is_some()
        || item
            .strip_prefix('R')
            .and_then(|s| s.split_once(" — "))
            .is_some_and(|(n, _)| super::digits(n).is_some())
}

fn dated(item: &str) -> bool {
    item.starts_with("**20")
}

fn numbered_item(item: &str) -> Option<&str> {
    let (number, tail) = item.split_once(". ")?;
    (!number.starts_with('0') && number.split('.').all(|part| super::digits(part).is_some()))
        .then_some(tail)
}

fn ordered(items: &[usize]) -> bool {
    items.windows(2).all(|pair| pair[0] < pair[1])
}

fn check_lines(
    entry: &Entry,
    lines: &[&str],
    statuses: &BTreeMap<usize, Status>,
) -> Result<(), FoldError> {
    let n = entry.decision;
    assert!(!entry.topic.trim().is_empty(), "{n:04} needs a topic");
    assert!(!entry.rulings.is_empty(), "{n:04} needs rulings");
    // Previously missed starts get fresh ordinals at the end. Every
    // backwards jump in source order must be explicitly accounted for.
    let jumps: Vec<_> = entry
        .rulings
        .windows(2)
        .zip(2..)
        .filter_map(|(pair, ordinal)| (pair[0] > pair[1]).then_some(ordinal))
        .collect();
    assert_eq!(jumps, entry.backfill, "{n:04} ruling order");
    assert!(
        ordered(&entry.proposed)
            && entry
                .proposed
                .iter()
                .all(|i| (1..=entry.rulings.len()).contains(i)),
        "{n:04} proposed ordinals"
    );
    let mut unclaimed: BTreeSet<_> = statuses
        .keys()
        .copied()
        .filter(|&at| {
            let line = lines[at - 1];
            // Inline corrections normally belong to their enclosing ruling.
            // A separately mapped change can address one in its own right.
            let inline = line.trim_start();
            marker(line)
                || ((inline.starts_with("*Amended, ") || inline.starts_with("*Erratum ("))
                    && entry.rulings.contains(&at))
        })
        .collect();
    for &at in entry.other.iter().chain(&entry.rulings) {
        if !unclaimed.remove(&at) {
            return Err(FoldError::InvalidStart(n, at));
        }
    }
    if !unclaimed.is_empty() {
        return Err(FoldError::MissingRulings(n, unclaimed));
    }
    Ok(())
}

/// A short source cue, never used to resolve a change.
fn cue(line: &str) -> String {
    let text = item_text(line)
        .trim_start_matches('#')
        .trim()
        .trim_start_matches("**");
    let text = numbered_item(text).unwrap_or(text);
    let plain = text.replace(['*', '`', '[', ']', '<', '>'], "");
    let short = plain
        .split_once(". ")
        .filter(|(head, _)| head.len() >= 12)
        .map_or(plain.as_str(), |(head, _)| head);
    let mut chars = short.trim_end_matches('.').chars();
    let mut label: String = chars.by_ref().take(105).collect();
    if chars.next().is_some() {
        if let Some(space) = label.rfind(' ') {
            label.truncate(space);
        }
        label.push('…');
    }
    label
}

fn label(lines: &[&str], at: usize) -> String {
    let start = lines[at - 1];
    if matches!(start, "## Ruling" | "## Decision") {
        return cue(lines[0]);
    }
    let mut text = start.to_string();
    for line in lines[at..].iter().take(3) {
        if start.starts_with('#')
            || line.is_empty()
            || marker(line)
            || text.ends_with('.')
            || text.ends_with(".**")
        {
            break;
        }
        text.push(' ');
        text.push_str(line.trim());
    }
    cue(&text)
}

fn addendum_status(line: &str) -> Option<Status> {
    let (key, value) = item_text(line).split_once(':')?;
    if !matches!(key.trim().trim_matches('*'), "Addendum status" | "Status") {
        return None;
    }
    let word = value
        .trim_start_matches(['*', ' '])
        .split_whitespace()
        .next()
        .unwrap_or_default();
    Status::parse(&super::bare(word))
}

fn heading_level(line: &str) -> Option<usize> {
    let (marks, _) = line.split_once(' ')?;
    (marks.starts_with("##") && marks.bytes().all(|b| b == b'#')).then_some(marks.len())
}

/// Only the metadata immediately following a heading or dated addendum
/// can set its status. A ruling, paragraph or fence ends the opening.
fn opening_status(lines: &[&str], at: usize) -> Option<(usize, Status)> {
    let mut metadata = (at + 1..)
        .zip(&lines[at..])
        .filter(|(_, line)| !line.trim().is_empty());
    let (mut end, mut line) = metadata.next()?;
    if item_text(line)
        .split_once(':')
        .is_some_and(|(key, _)| key.trim().trim_matches('*') == "Date")
    {
        (end, line) = metadata.next()?;
    }
    Some((end, addendum_status(line)?))
}

struct DatedSection {
    indent: usize,
    bullet: bool,
    metadata_end: usize,
    status: Status,
}

impl DatedSection {
    // A standalone date owns its unindented paragraphs and rulings.
    // A dated list item owns only its indented body. Opening metadata
    // can itself be unindented, as in the older addenda.
    fn ends_before(&self, at: usize, indent: usize, next_date: bool) -> bool {
        at > self.metadata_end
            && (indent < self.indent || (indent == self.indent && (self.bullet || next_date)))
    }
}

/// Track enclosing sections in source order, even when a missed ruling
/// was assigned a later ordinal. Fenced examples open no sections.
fn section_statuses(text: &str, lines: &[&str], status: Status) -> BTreeMap<usize, Status> {
    let mut statuses = BTreeMap::new();
    let mut sections = vec![(0, status)];
    let mut dates = Vec::<DatedSection>::new();
    for at in crate::doc_truth::prose_lines(text) {
        let line = lines[at - 1];
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if let Some(depth) = heading_level(trimmed) {
            dates.clear();
            while sections.last().unwrap().0 >= depth {
                sections.pop();
            }
            let local =
                opening_status(lines, at).map_or(sections.last().unwrap().1, |(_, local)| local);
            sections.push((depth, local));
        } else if !trimmed.is_empty() {
            let item = item_text(line);
            let next_date = dated(item);
            while dates
                .last()
                .is_some_and(|d| d.ends_before(at, indent, next_date))
            {
                dates.pop();
            }
            if next_date {
                if let Some((metadata_end, status)) = opening_status(lines, at) {
                    dates.push(DatedSection {
                        indent,
                        bullet: item != trimmed,
                        metadata_end,
                        status,
                    });
                }
            }
        }
        let local = dates
            .last()
            .map_or(sections.last().unwrap().1, |d| d.status);
        statuses.insert(
            at,
            if status == Status::Withdrawn {
                status
            } else {
                local
            },
        );
    }
    statuses
}

fn decision_status(decision: &Decision) -> Status {
    Status::parse(&decision.status).expect("known decision status")
}

fn insert_rules(
    register: &mut Register,
    entry: &Entry,
    decision: &Decision,
) -> Result<(), FoldError> {
    let lines: Vec<_> = decision.text.lines().collect();
    // A wholly superseded decision was accepted. Replay it in that
    // state until its successor retires it, preserving draft addenda.
    let status = match decision_status(decision) {
        Status::Superseded => Status::Accepted,
        other @ (Status::Accepted | Status::Proposed | Status::Withdrawn) => other,
    };
    let statuses = section_statuses(&decision.text, &lines, status);
    check_lines(entry, &lines, &statuses)?;
    // A snapshot has one activation point (0186.4). Even an accepted
    // section of a draft is only a proposed source of authority.
    let draft_snapshot = entry.snapshot && status == Status::Proposed;
    for (i, &line) in (1..).zip(&entry.rulings) {
        let status = statuses[&line];
        let status =
            if status == Status::Accepted && (draft_snapshot || entry.proposed.contains(&i)) {
                Status::Proposed
            } else {
                status
            };
        let label = label(&lines, line);
        let rule = Ruling {
            line,
            status,
            label,
            changes: Vec::new(),
            proposals: Vec::new(),
            retired_by: None,
        };
        assert!(register.insert(Address(entry.decision, i), rule).is_none());
    }
    Ok(())
}

fn targets<T>(
    decision: &Decision,
    key: Pointer,
    changes: &[Change<T>],
) -> Result<BTreeSet<u16>, FoldError> {
    let declared: BTreeSet<_> = decision
        .pointers
        .get(&key)
        .into_iter()
        .flatten()
        .copied()
        .collect();
    // Addenda may change earlier rulings in the same file. They have
    // no decision-level pointer and add no decision to the depth.
    let mapped: BTreeSet<_> = changes
        .iter()
        .map(|change| change.0)
        .filter(|&n| n != decision.number)
        .collect();
    if declared != mapped {
        return Err(FoldError::Pointers {
            decision: decision.number,
            key,
            declared,
            mapped,
        });
    }
    Ok(mapped)
}

fn parents(decision: &Decision, entry: &Entry) -> Result<BTreeSet<u16>, FoldError> {
    let mut parents = targets(decision, Pointer::Amends, &entry.amend)?;
    parents.extend(targets(
        decision,
        Pointer::SupersedesInPart,
        &entry.replace,
    )?);
    let mut seen = BTreeSet::new();
    for (old, new) in entry.links() {
        if !seen.insert((old, new)) {
            return Err(FoldError::RepeatedChange(old, new));
        }
    }
    parents.extend(
        decision
            .pointers
            .get(&Pointer::Supersedes)
            .into_iter()
            .flatten(),
    );
    Ok(parents)
}

/// Depth counts decisions (0186.4). Keep the ruling ends of each
/// longest path so a snapshot must cover those particular rulings.
struct Depth {
    size: usize,
    ends: BTreeSet<Address>,
}

impl Entry {
    fn links(&self) -> impl Iterator<Item = (Address, Address)> + '_ {
        let edges = self
            .amend
            .iter()
            .map(|c| (c.0, c.1, c.2))
            .chain(self.replace.iter().map(|c| (c.0, c.1, c.2)));
        edges
            .map(|(parent, before, after)| (Address(parent, before), Address(self.decision, after)))
    }

    fn all_addresses(&self) -> impl Iterator<Item = Address> + '_ {
        (1..=self.rulings.len()).map(|r| Address(self.decision, r))
    }

    fn depth(
        &self,
        parents: &BTreeSet<u16>,
        depths: &BTreeMap<u16, Depth>,
    ) -> Result<Depth, FoldError> {
        if self.snapshot && (parents.is_empty() || self.amend.iter().any(|c| c.0 != self.decision))
        {
            return Err(FoldError::InvalidSnapshot(self.decision));
        }
        let longest = parents.iter().map(|p| depths[p].size).max().unwrap_or(0);
        if self.snapshot || longest == 0 {
            return Ok(Depth {
                size: 1,
                ends: self.all_addresses().collect(),
            });
        }
        if longest >= LIMIT {
            return Err(FoldError::TooDeep(self.decision));
        }
        let mut ends = BTreeSet::new();
        for &parent in parents.iter().filter(|p| depths[p].size == longest) {
            ends.extend(self.continuations(parent, &depths[&parent].ends));
        }
        Ok(Depth {
            size: longest + 1,
            ends,
        })
    }

    // Follow every explicit continuation (0061.1 -> 0086.1, not the
    // independent vocabulary change 0061.2 -> 0086.4). Some legacy
    // decision paths bridge clauses, e.g. 0062 -> 0086 via 0062.6.
    // Where no ordinal continues directly, retain all ends on that edge.
    fn continuations(&self, parent: u16, ends: &BTreeSet<Address>) -> BTreeSet<Address> {
        let mut direct = BTreeSet::new();
        let mut linked = BTreeSet::new();
        for (old, new) in self.links().filter(|(old, _)| old.0 == parent) {
            linked.insert(new);
            if ends.contains(&old) {
                direct.insert(new);
            }
        }
        if linked.is_empty() {
            self.all_addresses().collect() // Whole supersession
        } else if direct.is_empty() {
            linked
        } else {
            direct
        }
    }
}

#[derive(Debug)]
enum Effect {
    Amend(String),
    Narrow(String),
}

impl Ruling {
    fn retire(&mut self, new: Address, old: Address) -> Result<(), FoldError> {
        if self.retired_by.is_some() {
            return Err(FoldError::RetiredTarget(new, old));
        }
        // A later change may already have run while this retirement
        // waited for a parent. Name the change that would be invalid.
        let links = self
            .changes
            .iter()
            .map(|(via, _)| via)
            .chain(&self.proposals);
        if let Some(via) = links.filter(|via| via.0 > new.0).min_by_key(|via| via.0) {
            return Err(FoldError::RetiredTarget(*via, old));
        }
        self.status = Status::Superseded;
        self.retired_by = Some(new.0);
        Ok(())
    }
}

fn apply(
    register: &mut Register,
    old: Address,
    new: Address,
    change: Option<Effect>,
    ends: &mut BTreeSet<Address>,
) -> Result<(), FoldError> {
    let source = register
        .get(&new)
        .ok_or(FoldError::MissingRuling(new.0, new))?;
    let status = source.status;
    let source_line = source.line;
    let rule = register
        .get_mut(&old)
        .ok_or(FoldError::MissingRuling(new.0, old))?;
    if old.0 == new.0 && rule.line >= source_line {
        return Err(FoldError::OutOfOrder(new, old));
    }
    if rule.status == Status::Withdrawn {
        return Err(FoldError::WithdrawnTarget(new, old));
    }
    if status == Status::Withdrawn {
        return Ok(());
    }
    // A link may wait on another parent until after a later retirement.
    // Keep earlier history without reviving the target. A second enacted
    // retirement is still a conflict, checked by retire in either order.
    if rule.status == Status::Superseded && rule.retired_by.is_none_or(|n| n <= new.0) {
        return Err(FoldError::RetiredTarget(new, old));
    }
    if status == Status::Proposed {
        rule.proposals.push(new);
    }
    if status != Status::Accepted {
        return Ok(());
    }
    // The ends belong to this decision. An enacted local change
    // continues the same path without increasing its decision count.
    if ends.contains(&old) {
        ends.insert(new);
    }
    match change {
        Some(effect) => {
            // Ready order may differ from decision order. Keep source
            // order within one decision, including backfilled ordinals.
            let at = rule.changes.partition_point(|(via, _)| via.0 <= new.0);
            rule.changes.insert(at, (new, effect));
        }
        None => rule.retire(new, old)?,
    }
    Ok(())
}

fn addresses(n: u16) -> std::ops::RangeInclusive<Address> {
    Address(n, 1)..=Address(n, usize::MAX)
}

fn apply_changes(
    register: &mut Register,
    ledger: &Ledger,
    decision: &Decision,
    entry: &Entry,
    ends: &mut BTreeSet<Address>,
) -> Result<(), FoldError> {
    let mut changes = Vec::new();
    for Change(parent, before, after, scope) in &entry.amend {
        assert!(!scope.trim().is_empty());
        changes.push((
            Address(*parent, *before),
            *after,
            Some(Effect::Amend(scope.clone())),
        ));
    }
    for Change(parent, before, after, remainder) in &entry.replace {
        assert!(remainder.as_ref().is_none_or(|s| !s.trim().is_empty()));
        changes.push((
            Address(*parent, *before),
            *after,
            remainder.clone().map(Effect::Narrow),
        ));
    }
    // A later addendum can retire the source of an earlier change.
    // Replay in source order so the earlier effect survives.
    changes.sort_by_key(|(_, after, _)| {
        register
            .get(&Address(decision.number, *after))
            .map(|rule| rule.line)
    });
    for (old, after, effect) in changes {
        let new = Address(decision.number, after);
        apply(register, old, new, effect, ends)?;
    }
    ends.retain(|id| matches!(register[id].status, Status::Accepted | Status::Proposed));
    if matches!(
        decision_status(decision),
        Status::Proposed | Status::Withdrawn
    ) {
        return Ok(());
    }
    for parent in decision
        .pointers
        .get(&Pointer::Supersedes)
        .into_iter()
        .flatten()
    {
        if decision_status(ledger.decision(*parent).unwrap()) != Status::Superseded {
            return Err(FoldError::UnmarkedSupersession(decision.number, *parent));
        }
        // Whole supersession has no tuple. Cite the successor's first ruling.
        for (&old, rule) in register.range_mut(addresses(*parent)) {
            // The successor covers what was still in force at its number.
            if rule.status != Status::Withdrawn
                && rule.retired_by.is_none_or(|n| n >= decision.number)
            {
                rule.retire(Address(decision.number, 1), old)?;
            }
        }
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
enum FoldError {
    #[error("{decision:04} {key:?} declared {declared:?}, mapped {mapped:?}")]
    Pointers {
        decision: u16,
        key: Pointer,
        declared: BTreeSet<u16>,
        mapped: BTreeSet<u16>,
    },
    #[error("repeated change from {0} to {1}")]
    RepeatedChange(Address, Address),
    #[error("{0:04} has no ruling {1}")]
    MissingRuling(u16, Address),
    #[error("{0} targets retired ruling {1}")]
    RetiredTarget(Address, Address),
    #[error("{0:04} snapshot must restate named rulings")]
    InvalidSnapshot(u16),
    #[error("{0:04} needs a snapshot first")]
    TooDeep(u16),
    #[error("{0} needs a restatement")]
    Unrestated(Address),
    #[error("{0:04} builds on draft snapshot {1:04}")]
    DraftParent(u16, u16),
    #[error("{0:04}:{1} invalid start")]
    InvalidStart(u16, usize),
    #[error("{0:04} missing rulings at {1:?}")]
    MissingRulings(u16, BTreeSet<usize>),
    #[error("{0:04} has missing parent {1:04}")]
    MissingParent(u16, u16),
    #[error("cycle in the register")]
    Cycle,
    #[error("{0:04} builds on withdrawn decision {1:04}")]
    WithdrawnParent(u16, u16),
    #[error("{0} must follow {1} in the same decision")]
    OutOfOrder(Address, Address),
    #[error("{0} targets withdrawn ruling {1}")]
    WithdrawnTarget(Address, Address),
    #[error("{0:04} supersedes {1:04} without superseded status on the parent")]
    UnmarkedSupersession(u16, u16),
    #[error("inactive snapshot replacement {0}")]
    InactiveReplacement(Address),
}

fn check_parents(ledger: &Ledger, n: u16, parents: &BTreeSet<u16>) -> Result<(), FoldError> {
    for &parent in parents {
        let source = ledger
            .decision(parent)
            .ok_or(FoldError::MissingParent(n, parent))?;
        if decision_status(source) == Status::Withdrawn {
            return Err(FoldError::WithdrawnParent(n, parent));
        }
    }
    Ok(())
}

fn restate(
    register: &Register,
    entry: &Entry,
    decision: &Decision,
    due: &mut BTreeSet<Address>,
) -> Result<(), FoldError> {
    let eligible = |rule: &Ruling| {
        rule.status == Status::Accepted
            || (decision_status(decision) == Status::Proposed && rule.status == Status::Proposed)
    };
    for change in entry.replace.iter().filter(|c| c.0 != entry.decision) {
        let source = Address(entry.decision, change.2);
        let rule = register
            .get(&source)
            .ok_or(FoldError::MissingRuling(entry.decision, source))?;
        if !eligible(rule) {
            return Err(FoldError::InactiveReplacement(source));
        }
        due.remove(&Address(change.0, change.1));
    }
    if let Some(whole) = decision.pointers.get(&Pointer::Supersedes) {
        if !register
            .range(addresses(entry.decision))
            .any(|(_, rule)| eligible(rule))
        {
            return Err(FoldError::InvalidSnapshot(entry.decision));
        }
        due.retain(|id| !whole.contains(&id.0));
    }
    Ok(())
}

fn fold(ledger: &Ledger, entries: &[Entry]) -> Register {
    try_fold(ledger, entries).unwrap()
}

fn try_fold(ledger: &Ledger, entries: &[Entry]) -> Result<Register, FoldError> {
    assert_eq!(
        entries.len(),
        ledger.decisions.len(),
        "one entry per decision"
    );
    let mut register = Register::new();
    let mut depths = BTreeMap::new();
    let mut due = BTreeSet::new();
    let mut drafts = BTreeSet::new();
    // 0041 amends 0043. Take the smallest ready number, never a
    // change whose parent has yet to be processed.
    let mut pending = BTreeMap::new();
    for (decision, entry) in ledger.decisions.iter().zip(entries) {
        let n = entry.decision;
        assert_eq!(decision.number, n, "entry order");
        insert_rules(&mut register, entry, decision)?;
        let parents = parents(decision, entry)?;
        check_parents(ledger, n, &parents)?;
        pending.insert(n, (decision, entry, parents));
    }
    while !pending.is_empty() {
        let n = *pending
            .iter()
            .find(|(_, (_, _, parents))| parents.iter().all(|p| depths.contains_key(p)))
            .ok_or(FoldError::Cycle)?
            .0;
        let (decision, entry, parents) = pending.remove(&n).unwrap();
        let status = decision_status(decision);
        if status == Status::Withdrawn {
            // Validate addresses, without building on a draft or adding depth.
            apply_changes(&mut register, ledger, decision, entry, &mut BTreeSet::new())?;
            continue;
        }
        if let Some(&parent) = parents.intersection(&drafts).next() {
            return Err(FoldError::DraftParent(n, parent));
        }
        let mut depth = entry.depth(&parents, &depths)?;
        let draft = status == Status::Proposed;
        if entry.snapshot && !draft {
            // Acceptance enacts the replacements before local addenda.
            restate(&register, entry, decision, &mut due)?;
        }
        apply_changes(&mut register, ledger, decision, entry, &mut depth.ends)?;
        if entry.snapshot && draft {
            // A draft must still be visible after its local addenda.
            restate(&register, entry, decision, &mut due)?;
            drafts.insert(n);
        }
        if depth.size == LIMIT {
            due.extend(&depth.ends);
        }
        depths.insert(n, depth);
    }
    if let Some(first) = due.pop_first() {
        return Err(FoldError::Unrestated(first));
    }
    Ok(register)
}

/// Only gates with a real binding belong here. Review covers the rest.
/// Both directions of the ledger are rendered from this one relation.
const GATES: &[(&str, &str, &[usize])] = &[
    (
        "Layering and purity",
        "crates/brokkr-cli/tests/layering/main.rs",
        &[1, 7],
    ),
    ("Cargo deny", "deny.toml", &[1, 6]),
    ("Exhaustive matches and unused code", "Cargo.toml", &[2, 6]),
    (
        "Contract lifecycle",
        "crates/brokkr-cli/tests/contract_lifecycle.rs",
        &[3, 6],
    ),
    ("Clippy ceilings", "clippy.toml", &[4]),
    (
        "Suppression review",
        "crates/brokkr-cli/tests/suppressions.rs",
        &[4],
    ),
    (
        "Public API and core Value baseline",
        "quality/ratchet.sh",
        &[3, 6],
    ),
    ("File size and complexity", "quality/ratchet.sh", &[4]),
    ("jscpd clones", "quality/ratchet.sh", &[4, 5]),
    (
        "Recipe and pinned script parity",
        "crates/brokkr-runtime/tests/recipe_library.rs",
        &[5],
    ),
    (
        "Agent roster",
        "crates/brokkr-runtime/tests/roster.rs",
        &[6],
    ),
    ("Supported hosts", "crates/brokkr-cli/tests/hosts.rs", &[6]),
    ("cargo-shear", ".github/workflows/pr-gates.yml", &[6]),
    (
        "View derivations",
        "crates/brokkr-cli/tests/view_derivations.rs",
        &[7],
    ),
    ("Test environment guard", "tests/support/env_guard.rs", &[9]),
    ("Exact coverage", "scripts/coverage-exact.sh", &[9]),
    ("Mutation checks", "scripts/mutants.sh", &[9]),
];

fn gates(out: &mut String, register: &Register) {
    let house = fs::read_to_string(workspace().join("docs/house-rules.md")).unwrap();
    assert!(house.contains("](decisions/in-force.md)"));
    let mut names = BTreeMap::new();
    for line in house
        .lines()
        .take_while(|line| !line.starts_with("Judges rate"))
        .filter_map(|s| s.strip_prefix("- **"))
    {
        let (name, rest) = line.split_once(" (ruling ").expect("numbered house rule");
        let (number, _) = rest.split_once(").**").unwrap();
        let number = number.parse::<usize>().unwrap();
        assert_eq!(register[&Address(71, number)].status, Status::Accepted);
        assert!(names.insert(number, name).is_none());
    }
    assert_eq!(
        names.keys().copied().collect::<Vec<_>>(),
        (1..=10).collect::<Vec<_>>()
    );
    let mut by_rule: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    out.push_str("\n## Gates by rule\n\n[House rules](../house-rules.md) · Review covers every part outside the checks below.\n\n");
    for &(gate, path, rules) in GATES {
        assert!(
            workspace().join(path).is_file() && !rules.is_empty(),
            "{gate}"
        );
        for rule in rules {
            assert!(names.contains_key(rule));
            by_rule.entry(*rule).or_default().push(gate);
        }
    }
    for (&number, name) in &names {
        let checks = match by_rule.get(&number) {
            Some(checks) => checks.join(", "),
            None => {
                assert!(matches!(number, 8 | 10), "missing gate for {name}");
                "Review only".into()
            }
        };
        writeln!(out, "- [0071.{number}][0071] **{name}** — {checks}").unwrap();
    }
    out.push_str("\n## Rules by gate\n\n");
    for &(gate, path, rules) in GATES {
        let names = rules
            .iter()
            .map(|n| names[n])
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(out, "- [{gate}](../../{path}) — {names}").unwrap();
    }
}

/// The workspace members are the repository's architectural modules.
/// Cargo owns their names and descriptions.
fn modules(out: &mut String, register: &Register) {
    let mut descriptions = crate::layering::workspace_descriptions();
    out.push_str("\n## Modules\n\n");
    for (name, n, r) in [
        ("bridge", 29, 2),
        ("cli", 113, 1),
        ("core", 3, 2),
        ("drivers", 133, 1),
        ("hands", 43, 1),
        ("protocol", 132, 1),
        ("provider-io", 133, 1),
        ("runtime", 3, 1),
        ("seatbelt-probe", 46, 1),
        ("store", 128, 1),
        ("store-http", 156, 1),
        ("store-pg", 128, 5),
        ("view", 13, 1),
    ] {
        let name = format!("brokkr-{name}");
        let description = descriptions.remove(name.as_str()).expect("workspace crate");
        assert!(!description.trim().is_empty());
        let source = Address(n, r);
        assert_eq!(register[&source].status, Status::Accepted);
        writeln!(
            out,
            "- [{name}](../../crates/{name}/) · [{source}][{n:04}] — {description}"
        )
        .unwrap();
    }
    assert!(
        descriptions.is_empty(),
        "missing cards for {descriptions:?}"
    );
}

impl Ruling {
    fn prefix(&self) -> Option<&'static str> {
        match self.status {
            Status::Accepted => Some(""),
            Status::Proposed => Some("Proposal · "),
            Status::Superseded | Status::Withdrawn => None,
        }
    }

    // The last replacement states the entire surviving scope. If its
    // source was retired, show the original cue and attribute the cut
    // explicitly to history until a new replacement restates the scope.
    fn write_scope(&self, out: &mut String, register: &Register) {
        let last = self
            .changes
            .iter()
            .rev()
            .find_map(|(via, effect)| match effect {
                Effect::Narrow(scope) => Some((via, scope)),
                Effect::Amend(_) => None,
            });
        let label = last
            .filter(|(via, _)| register[via].status == Status::Accepted)
            .map_or(&self.label, |(_, scope)| scope);
        out.push_str(label);
        for (via, effect) in &self.changes {
            let retired = register[via].status == Status::Superseded;
            let scope = match effect {
                Effect::Amend(scope) => scope.as_str(),
                Effect::Narrow(scope) if retired => {
                    if last == Some((via, scope)) {
                        write!(
                            out,
                            " → [{via}][{:04}] (superseded) remaining scope: {scope}",
                            via.0
                        )
                        .unwrap();
                    }
                    continue;
                }
                Effect::Narrow(_) => "partial replacement",
            };
            let prefix = if retired { "(superseded) " } else { "" };
            write!(out, " → [{via}][{:04}] {prefix}{scope}", via.0).unwrap();
        }
    }
}

fn topic(out: &mut String, name: &str, decisions: &[&Decision], register: &Register) {
    writeln!(out, "\n## {name}").unwrap();
    for decision in decisions {
        let n = decision.number;
        let build = decision.built.as_ref().unwrap().build.word();
        let title = cue(decision.text.lines().next().unwrap());
        writeln!(out, "\n### {title} ({}, {build})\n", decision.status).unwrap();
        for (id, rule) in register.range(addresses(n)) {
            let Some(prefix) = rule.prefix() else {
                continue;
            };
            write!(out, "- {prefix}[{id}][{n:04}] L{} · ", rule.line).unwrap();
            rule.write_scope(out, register);
            out.push('\n');
        }
    }
}

fn topics<'a>(
    ledger: &'a Ledger,
    entries: &'a [Entry],
    register: &Register,
) -> BTreeMap<&'a str, Vec<&'a Decision>> {
    let mut topics: BTreeMap<&str, Vec<&Decision>> = BTreeMap::new();
    for (entry, decision) in entries.iter().zip(&ledger.decisions) {
        if register
            .range(addresses(decision.number))
            .any(|(_, rule)| rule.prefix().is_some())
        {
            topics.entry(&entry.topic).or_default().push(decision);
        }
    }
    topics
}

fn render(ledger: &Ledger, entries: &[Entry]) -> String {
    assert_eq!(ledger.findings(), vec![]);
    let register = fold(ledger, entries);
    let topics = topics(ledger, entries, &register);
    let mut out = String::from("# Rulings by topic\n\n\
        Generated by [the register test](../../crates/brokkr-cli/tests/decisions_index/fold.rs). [Update instructions](0196-the-ruling-index.md).\n\n\
        Read the linked decision at the indicated line and check the code. Only accepted rulings are in force. Proposals show implementation context. Arrows identify changes to surviving rules. For a narrow read, use the line ranges below with `sed -n`.\n\n\
        [Gates by rule](#gates-by-rule) · [Rules by gate](#rules-by-gate) · [Modules](#modules)\n\n");
    let mut body = String::new();
    gates(&mut body, &register);
    modules(&mut body, &register);
    let mut end = out.lines().count() + topics.len() + body.lines().count();
    for (name, decisions) in topics {
        let start = end + 2;
        let offset = body.len();
        topic(&mut body, name, &decisions, &register);
        end += body[offset..].lines().count();
        let anchor = name.to_ascii_lowercase().replace(',', "").replace(' ', "-");
        writeln!(out, "- [{name}](#{anchor}) · `{start},{end}p`").unwrap();
    }
    out.push_str(&body);
    out.push('\n');
    for decision in &ledger.decisions {
        writeln!(out, "[{:04}]: {}", decision.number, decision.file).unwrap();
    }
    out
}

fn read_entries() -> Vec<Entry> {
    let file = workspace().join(DECISIONS).join("rulings.json");
    serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
}

#[test]
fn index_is_current() {
    let expected = render(&Ledger::read(), &read_entries());
    let file = workspace().join(DECISIONS).join("in-force.md");
    if std::env::var("BROKKR_WRITE_RULINGS").as_deref() == Ok("1") {
        fs::write(&file, &expected).unwrap();
    }
    let actual = fs::read_to_string(file).unwrap();
    assert!(
        actual == expected,
        "stale ruling index, regenerate as described in decision 0196"
    );
}

/// A chain of partial replacements. Rule one is retired, rule two
/// survives with narrower scope, and rule three is never touched.
fn chain(length: u16) -> (Ledger, Vec<Entry>) {
    let mut files = Vec::new();
    let mut entries = Vec::new();
    for n in 1..=length {
        let mut header = format!("# {n:04}\nStatus: accepted\nBuilt: built\n");
        let mut replace = Vec::new();
        if n > 1 {
            writeln!(header, "Supersedes in part: {:04}", n - 1).unwrap();
            replace.push(Change(n - 1, 1, 1, None));
            replace.push(Change(n - 1, 2, 1, Some("local only".into())));
        }
        let start = header.lines().count() + 1;
        files.push((
            format!("{n:04}-test.md"),
            format!("{header}1. Version\n2. All readers\n3. Evidence\n"),
        ));
        entries.push(Entry {
            decision: n,
            topic: "Reading".into(),
            rulings: vec![start, start + 1, start + 2],
            backfill: vec![],
            other: vec![],
            proposed: vec![],
            amend: vec![],
            replace,
            snapshot: false,
        });
    }
    (Ledger::parse(files, ""), entries)
}

fn scope(register: &Register, id: Address) -> String {
    let mut out = String::new();
    register[&id].write_scope(&mut out, register);
    out
}

#[test]
fn only_acceptance_replaces_the_named_rulings() {
    let (mut ledger, mut entries) = chain(2);
    entries[1].snapshot = true;
    ledger.decisions[1].status = Status::Proposed.word().into();
    let draft = fold(&ledger, &entries);
    assert_eq!(draft[&Address(1, 1)].status, Status::Accepted);
    assert_eq!(draft[&Address(1, 2)].label, "All readers");
    assert_eq!(draft[&Address(2, 1)].status, Status::Proposed);

    ledger.decisions[1].status = Status::Accepted.word().into();
    let enacted = fold(&ledger, &entries);
    assert_eq!(enacted[&Address(1, 1)].status, Status::Superseded);
    assert_eq!(
        scope(&enacted, Address(1, 2)),
        "local only → [0002.1][0002] partial replacement"
    );
    assert_eq!(enacted[&Address(1, 3)].label, "Evidence");
    assert_eq!(enacted[&Address(2, 1)].status, Status::Accepted);
}

#[test]
fn an_accepted_addendum_cannot_activate_a_draft_snapshot() {
    let (mut ledger, mut entries) = chain(2);
    let decision = &mut ledger.decisions[1];
    let snapshot = &mut entries[1];
    decision.status = Status::Proposed.word().into();
    snapshot.snapshot = true;
    snapshot.rulings.push(decision.text.lines().count() + 1);
    decision.text.push_str("## Addendum\nStatus: accepted\n");
    for change in &mut snapshot.replace {
        change.2 = 4;
    }
    let draft = fold(&ledger, &entries);
    assert_eq!(draft[&Address(1, 1)].status, Status::Accepted);
    assert_eq!(scope(&draft, Address(1, 2)), "All readers");

    ledger.decisions[1].status = Status::Accepted.word().into();
    let enacted = fold(&ledger, &entries);
    assert_eq!(enacted[&Address(1, 1)].retired_by, Some(2));
    assert_eq!(
        scope(&enacted, Address(1, 2)),
        "local only → [0002.4][0002] partial replacement"
    );
}

#[test]
fn omitting_a_ruling_is_refused() {
    let (ledger, mut entries) = chain(1);
    entries[0].rulings.pop();
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::MissingRulings(1, BTreeSet::from([6]))
    );
}

/// Pin the reviewed bodies and individual changes independently of the
/// index. Split in source order, then bind in ordinal order so backfills
/// cannot displace an address. Header line movement changes neither.
fn historical_digest(ledger: &Ledger, entries: &[Entry]) -> String {
    let mut bindings = Vec::new();
    for entry in entries.iter().take_while(|e| e.decision <= 187) {
        let decision = ledger.decision(entry.decision).unwrap();
        let lines: Vec<_> = decision.text.split_inclusive('\n').collect();
        let mut starts = entry.rulings.clone();
        starts.sort_unstable();
        let mut markers = starts.clone();
        markers.extend(&entry.other);
        markers.sort_unstable();
        starts.push(lines.len() + 1);
        let bodies: Vec<_> = entry
            .rulings
            .iter()
            .map(|&at| {
                let position = markers.binary_search(&at).unwrap();
                let next = starts[starts.binary_search(&at).unwrap() + 1];
                (position, &lines[at - 1..next - 1])
            })
            .collect();
        let binding = (
            entry.decision,
            bodies,
            &entry.amend,
            &entry.replace,
            &entry.proposed,
            entry.snapshot,
        );
        serde_json::to_writer(&mut bindings, &binding).unwrap();
    }
    brokkr_core::canonical::sha256_bytes(&bindings)
}

#[test]
fn historical_addresses_keep_their_source_starts() {
    assert_eq!(
        historical_digest(&Ledger::read(), &read_entries()),
        "bdf29f027529003a1d33ece855a30792bfa316fe313bf2998e95603b9191ade1"
    );
}

#[test]
fn the_fleet_replacement_is_bound_even_with_another_link_to_0088() {
    let ledger = Ledger::read();
    let mut entries = read_entries();
    let original = historical_digest(&ledger, &entries);
    let fleet = entries.iter_mut().find(|e| e.decision == 89).unwrap();
    fleet.replace.retain(|c| (c.0, c.1, c.2) != (88, 5, 5));
    assert_eq!(
        targets(
            ledger.decision(89).unwrap(),
            Pointer::SupersedesInPart,
            &fleet.replace
        ),
        Ok(BTreeSet::from([88]))
    );
    assert_ne!(historical_digest(&ledger, &entries), original);
}

#[test]
fn a_body_edit_below_the_start_changes_the_binding() {
    let (mut ledger, entries) = chain(1);
    let original = historical_digest(&ledger, &entries);
    ledger.decisions[0]
        .text
        .push_str("   Except for paged reads.\n");
    assert_ne!(historical_digest(&ledger, &entries), original);
}

#[test]
fn a_decision_pointer_alone_is_insufficient() {
    let (ledger, mut entries) = chain(2);
    entries[1].replace.clear();
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::Pointers {
            decision: 2,
            key: Pointer::SupersedesInPart,
            declared: BTreeSet::from([1]),
            mapped: BTreeSet::new()
        }
    );
}

#[test]
fn one_change_cannot_both_amend_and_replace() {
    let (mut ledger, mut entries) = chain(2);
    ledger.decisions[1]
        .pointers
        .insert(Pointer::Amends, vec![1]);
    entries[1].amend.push(Change(1, 2, 1, "extend".into()));
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::RepeatedChange(Address(1, 2), Address(2, 1))
    );
}

#[test]
fn a_cycle_has_no_fold() {
    let (mut ledger, mut entries) = chain(2);
    ledger.decisions[0]
        .pointers
        .insert(Pointer::Amends, vec![2]);
    entries[0]
        .amend
        .push(Change(2, 3, 3, "extra evidence".into()));
    assert_eq!(try_fold(&ledger, &entries).unwrap_err(), FoldError::Cycle);
}

#[test]
fn a_sixth_level_requires_consolidation() {
    let (ledger, entries) = chain(6);
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::TooDeep(6)
    );
}

fn supersede_wholly(ledger: &mut Ledger, entries: &mut [Entry], parent: u16) {
    let i = usize::from(parent);
    let earlier = &mut ledger.decisions[i - 1];
    earlier.status = Status::Superseded.word().into();
    earlier
        .pointers
        .insert(Pointer::SupersededBy, vec![parent + 1]);
    let successor = &mut ledger.decisions[i];
    successor.pointers.remove(&Pointer::SupersedesInPart);
    successor.pointers.insert(Pointer::Supersedes, vec![parent]);
    entries[i].replace.clear();
}

#[test]
fn whole_supersession_preserves_past_effects() {
    let (mut ledger, mut entries) = chain(3);
    supersede_wholly(&mut ledger, &mut entries, 2);
    ledger.decisions[1]
        .pointers
        .insert(Pointer::Amends, vec![1]);
    entries[1]
        .amend
        .push(Change(1, 3, 2, "record versions".into()));
    entries[1].proposed.push(3);
    entries[1].replace.push(Change(1, 3, 3, None));
    let register = fold(&ledger, &entries);
    assert_eq!(register[&Address(1, 1)].status, Status::Superseded);
    assert_eq!(
        scope(&register, Address(1, 2)),
        "All readers → [0002.1][0002] (superseded) remaining scope: local only"
    );
    assert_eq!(register[&Address(1, 3)].status, Status::Accepted);
    assert_eq!(
        scope(&register, Address(1, 3)),
        "Evidence → [0002.2][0002] (superseded) record versions"
    );
    assert!(register
        .range(addresses(2))
        .all(|(_, r)| r.status == Status::Superseded));
}

#[test]
fn whole_supersession_keeps_an_earlier_local_retirement() {
    let (mut ledger, mut entries) = chain(2);
    supersede_wholly(&mut ledger, &mut entries, 1);
    entries[0].replace.push(Change(1, 1, 3, None));
    let register = fold(&ledger, &entries);
    for (ordinal, retired_by) in [(1, 1), (2, 2), (3, 2)] {
        let rule = &register[&Address(1, ordinal)];
        assert_eq!(rule.status, Status::Superseded);
        assert_eq!(rule.retired_by, Some(retired_by));
    }
}

#[test]
fn a_retired_replacement_keeps_the_source_cue() {
    let (mut ledger, mut entries) = chain(3);
    let register = fold(&ledger, &entries);
    assert_eq!(
        scope(&register, Address(1, 2)),
        "All readers → [0002.1][0002] (superseded) remaining scope: local only"
    );

    ledger.decisions[2]
        .pointers
        .insert(Pointer::SupersedesInPart, vec![1, 2]);
    entries[2]
        .replace
        .push(Change(1, 2, 1, Some("local v3".into())));
    let restated = fold(&ledger, &entries);
    assert_eq!(
        scope(&restated, Address(1, 2)),
        "local v3 → [0003.1][0003] partial replacement"
    );
}

#[test]
fn cannot_amend_a_retired_ruling() {
    let (mut ledger, mut entries) = chain(3);
    ledger.decisions[2]
        .pointers
        .insert(Pointer::Amends, vec![1]);
    entries[2]
        .amend
        .push(Change(1, 1, 3, "more versions".into()));
    for status in [Status::Accepted, Status::Proposed] {
        ledger.decisions[2].status = status.word().into();
        assert_eq!(
            try_fold(&ledger, &entries).unwrap_err(),
            FoldError::RetiredTarget(Address(3, 3), Address(1, 1))
        );
    }
}

#[test]
fn a_missing_local_ordinal_names_its_source() {
    let (ledger, mut entries) = chain(2);
    entries[1].replace[0].2 = 4;
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::MissingRuling(2, Address(2, 4))
    );
}

#[test]
fn the_fifth_level_needs_a_restatement() {
    let (ledger, entries) = chain(5);
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::Unrestated(Address(5, 1))
    );
}

#[test]
fn a_snapshot_must_cover_each_chain_at_the_limit() {
    let (ledger, mut entries) = chain(6);
    entries[5].snapshot = true;
    entries[5].replace = vec![Change(5, 3, 1, None)];
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::Unrestated(Address(5, 1))
    );

    // Two independent paths lead to different rulings in decision 5.
    for entry in &mut entries[1..5] {
        entry.replace[1].2 = 2;
    }
    entries[5].replace[0].1 = 1;
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::Unrestated(Address(5, 2))
    );
}

#[test]
fn local_successors_share_depth_and_retired_ends_drop_out() {
    let (ledger, mut entries) = chain(6);
    entries[5].snapshot = true;
    entries[4]
        .amend
        .push(Change(5, 1, 3, "new evidence".into()));
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::Unrestated(Address(5, 3))
    );
    // A partial local replacement one level earlier also continues
    // through both branches into the last decision.
    entries[4].amend.clear();
    entries[3]
        .replace
        .push(Change(4, 1, 2, Some("remainder".into())));
    entries[4].replace[1].2 = 3;
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::Unrestated(Address(5, 3))
    );
    entries[4].replace[1].2 = 1;
    entries[4].replace.push(Change(5, 1, 2, None));
    entries[4].replace.push(Change(5, 2, 3, None));
    entries[5].replace = vec![Change(5, 3, 1, None)];
    let register = fold(&ledger, &entries);
    assert_eq!(register[&Address(5, 3)].retired_by, Some(6));
}

fn withdraw_addendum(decision: &mut Decision, entry: &mut Entry) {
    entry.rulings.push(decision.text.lines().count() + 1);
    decision.text.push_str("## Addendum\nStatus: withdrawn\n");
}

#[test]
fn an_invisible_end_cannot_block_a_restatement() {
    let (mut ledger, mut entries) = chain(6);
    entries[5].snapshot = true;
    entries[4].replace.push(Change(4, 1, 4, None));
    withdraw_addendum(&mut ledger.decisions[4], &mut entries[4]);
    let register = fold(&ledger, &entries);
    assert_eq!(register[&Address(5, 4)].status, Status::Withdrawn);
}

#[test]
fn a_draft_snapshot_must_show_its_replacement() {
    let (mut ledger, mut entries) = chain(6);
    entries[5].snapshot = true;
    ledger.decisions[5].status = Status::Proposed.word().into();
    withdraw_addendum(&mut ledger.decisions[5], &mut entries[5]);
    entries[5].replace[0].2 = 4;
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::InactiveReplacement(Address(6, 4))
    );
}

#[test]
fn snapshot_activation_precedes_its_local_addenda() {
    let (ledger, mut entries) = chain(6);
    let snapshot = &mut entries[5];
    snapshot.snapshot = true;
    snapshot.amend.push(Change(6, 1, 2, "add evidence".into()));
    snapshot.replace.push(Change(6, 1, 3, None));
    snapshot.proposed.push(3);
    let draft = fold(&ledger, &entries);
    assert_eq!(draft[&Address(6, 1)].status, Status::Accepted);
    assert_eq!(
        scope(&draft, Address(6, 1)),
        "Version → [0006.2][0006] add evidence"
    );
    entries[5].proposed.clear();
    let accepted = fold(&ledger, &entries);
    for n in [5, 6] {
        assert_eq!(accepted[&Address(n, 1)].status, Status::Superseded);
    }
}

#[test]
fn a_whole_snapshot_resets_depth_and_can_be_superseded() {
    let (mut ledger, mut entries) = chain(7);
    supersede_wholly(&mut ledger, &mut entries, 5);
    entries[5].snapshot = true;
    supersede_wholly(&mut ledger, &mut entries, 6);
    let register = fold(&ledger, &entries);
    assert_eq!(register[&Address(5, 1)].status, Status::Superseded);
    assert_eq!(register[&Address(6, 1)].status, Status::Superseded);
    assert_eq!(register[&Address(7, 1)].status, Status::Accepted);
    ledger.decisions[4].status = Status::Accepted.word().into();
    let error = try_fold(&ledger, &entries).unwrap_err();
    assert_eq!(error, FoldError::UnmarkedSupersession(6, 5));
    assert_eq!(
        error.to_string(),
        "0006 supersedes 0005 without superseded status on the parent"
    );
}

#[test]
fn an_inactive_whole_successor_leaves_the_parent_in_force() {
    let (mut ledger, mut entries) = chain(6);
    supersede_wholly(&mut ledger, &mut entries, 5);
    entries[5].snapshot = true;
    ledger.decisions[5].status = Status::Proposed.word().into();
    let register = fold(&ledger, &entries);
    assert_eq!(register[&Address(5, 1)].status, Status::Accepted);
    assert_eq!(register[&Address(6, 1)].status, Status::Proposed);
    let original = ledger.decisions[5].text.clone();
    ledger.decisions[5].text = original.replace("1. Version", "## Version\nStatus: withdrawn");
    entries[5].rulings = vec![5, 7, 8];
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::InvalidSnapshot(6)
    );
    ledger.decisions[5].text = original;
    entries[5].rulings = vec![5, 6, 7];
    ledger.decisions[5].status = Status::Withdrawn.word().into();
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::Unrestated(Address(5, 1))
    );
}

#[test]
fn withdrawn_at_the_limit_needs_no_snapshot_or_heading() {
    let (mut ledger, mut entries) = chain(5);
    ledger.decisions[4].status = Status::Withdrawn.word().into();
    entries[4].topic = "Withdrawn".into();
    let register = fold(&ledger, &entries);
    let visible = topics(&ledger, &entries, &register);
    assert_eq!(visible.keys().copied().collect::<Vec<_>>(), ["Reading"]);
    assert_eq!(visible["Reading"].len(), 4);
    assert_eq!(register[&Address(4, 1)].status, Status::Accepted);
}

#[test]
fn withdrawn_changes_validate_addresses_without_using_retired_or_draft_authority() {
    let (mut ledger, mut entries) = chain(3);
    ledger.decisions[2].status = Status::Withdrawn.word().into();
    ledger.decisions[2]
        .pointers
        .insert(Pointer::Amends, vec![1]);
    entries[2].amend.push(Change(1, 1, 1, "unused".into()));
    let register = fold(&ledger, &entries);
    assert_eq!(register[&Address(1, 1)].status, Status::Superseded);
    entries[1].snapshot = true;
    ledger.decisions[1].status = Status::Proposed.word().into();
    assert_eq!(
        fold(&ledger, &entries)[&Address(2, 1)].status,
        Status::Proposed
    );
    entries[2].amend[0].1 = 4;
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::MissingRuling(3, Address(1, 4))
    );
    ledger.decisions[2].status = Status::Accepted.word().into();
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::DraftParent(3, 2)
    );
}

fn independent_decisions() -> (Ledger, Vec<Entry>) {
    let (mut ledger, mut entries) = chain(4);
    for (decision, entry) in ledger.decisions.iter_mut().zip(&mut entries).skip(1) {
        decision.pointers.clear();
        entry.replace.clear();
    }
    (ledger, entries)
}

#[test]
fn an_earlier_amendment_can_wait_past_whole_supersession() {
    let (mut ledger, mut entries) = independent_decisions();
    // 2 waits for 4. In the meantime 3 supersedes 1.
    ledger.decisions[0].status = Status::Superseded.word().into();
    ledger.decisions[0]
        .pointers
        .insert(Pointer::SupersededBy, vec![3]);
    ledger.decisions[1]
        .pointers
        .insert(Pointer::Amends, vec![1, 4]);
    entries[1].amend = vec![
        Change(1, 1, 1, "historical".into()),
        Change(4, 2, 2, "still live".into()),
    ];
    ledger.decisions[2]
        .pointers
        .insert(Pointer::Supersedes, vec![1]);
    let register = fold(&ledger, &entries);
    assert_eq!(register[&Address(1, 1)].status, Status::Superseded);
    assert_eq!(
        scope(&register, Address(4, 2)),
        "All readers → [0002.2][0002] still live"
    );
}

fn delayed_replacements() -> (Ledger, Vec<Entry>) {
    let (mut ledger, mut entries) = independent_decisions();
    for (i, label) in [(1, "old"), (2, "current")] {
        ledger.decisions[i]
            .pointers
            .insert(Pointer::SupersedesInPart, vec![1]);
        entries[i].replace.push(Change(1, 2, 1, Some(label.into())));
    }
    ledger.decisions[1]
        .pointers
        .insert(Pointer::Amends, vec![4]);
    entries[1].amend.push(Change(4, 1, 2, "wait".into()));
    (ledger, entries)
}

#[test]
fn a_delayed_retirement_cannot_displace_a_newer_change() {
    let (ledger, mut entries) = delayed_replacements();
    entries[1].replace[0].3 = None;
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::RetiredTarget(Address(3, 1), Address(1, 2))
    );
}

#[test]
fn a_delayed_retirement_checks_proposals_without_enacting_them() {
    let (mut ledger, mut entries) = delayed_replacements();
    entries[2].proposed.push(1);
    assert_eq!(
        scope(&fold(&ledger, &entries), Address(1, 2)),
        "old → [0002.1][0002] partial replacement"
    );
    entries[1].replace[0].3 = None;
    let conflict = FoldError::RetiredTarget(Address(3, 1), Address(1, 2));
    assert_eq!(try_fold(&ledger, &entries).unwrap_err(), conflict);
    supersede_wholly(&mut ledger, &mut entries, 1);
    assert_eq!(try_fold(&ledger, &entries).unwrap_err(), conflict);
}

#[test]
fn earlier_changes_can_wait_past_partial_retirement() {
    let (mut ledger, mut entries) = delayed_replacements();
    ledger.decisions[1]
        .pointers
        .insert(Pointer::Amends, vec![1, 4]);
    entries[1]
        .amend
        .push(Change(1, 3, 3, "more evidence".into()));
    entries[2].replace = vec![Change(1, 2, 1, None), Change(1, 3, 1, None)];
    let register = fold(&ledger, &entries);
    for ordinal in [2, 3] {
        let rule = &register[&Address(1, ordinal)];
        assert_eq!(rule.status, Status::Superseded);
        assert_eq!(rule.retired_by, Some(3));
    }
    assert!(matches!(
        register[&Address(1, 2)].changes.as_slice(),
        [(Address(2, 1), Effect::Narrow(_))]
    ));
    assert!(matches!(
        register[&Address(1, 3)].changes.as_slice(),
        [(Address(2, 3), Effect::Amend(_))]
    ));
}

#[test]
fn a_delayed_retirement_cannot_repeat_a_newer_retirement() {
    let (mut ledger, mut entries) = delayed_replacements();
    for entry in &mut entries[1..=2] {
        entry.replace[0].3 = None;
    }
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::RetiredTarget(Address(2, 1), Address(1, 2))
    );
    // The same conflict must be detected by the whole-decision path.
    supersede_wholly(&mut ledger, &mut entries, 1);
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::RetiredTarget(Address(2, 1), Address(1, 2))
    );
}

#[test]
fn a_delayed_replacement_cannot_overwrite_newer_scope() {
    let (ledger, entries) = delayed_replacements();
    assert_eq!(
        scope(&fold(&ledger, &entries), Address(1, 2)),
        "current → [0002.1][0002] partial replacement → [0003.1][0003] partial replacement"
    );
}

#[test]
fn bullet_metadata_and_status_prose_are_distinct() {
    let lines = [
        "## Addendum",
        "- **Date:** 2026-12-27",
        "- **Status:** proposed",
        "1. Pending",
        "## Next",
        "Status: the decision stands",
        "1. Adopted",
    ];
    let statuses = section_statuses(&lines.join("\n"), &lines, Status::Accepted);
    assert_eq!(statuses[&4], Status::Proposed);
    assert_eq!(statuses[&7], Status::Accepted);
}

#[test]
fn nested_amendments_inherit_only_their_own_addendum() {
    for marker in [
        "Addendum status: proposed.",
        "**Status:** proposed",
        "**Status**: proposed; pending",
    ] {
        let lines = [
            "## Addendum",
            "Date: 2026-12-27",
            marker,
            "### Amendment",
            "1. Pending",
            "### Another",
            "Status: accepted",
            "1. Adopted",
            "## Next",
            "1. Independent",
        ];
        let statuses = section_statuses(&lines.join("\n"), &lines, Status::Accepted);
        let status = |at| statuses[&at];
        assert_eq!(status(1), Status::Proposed);
        assert_eq!(status(5), Status::Proposed);
        assert_eq!(status(8), Status::Accepted);
        assert_eq!(status(10), Status::Accepted);
    }
}

#[test]
fn dated_bullets_end_before_siblings_and_can_override_a_proposal() {
    for base in [Status::Accepted, Status::Proposed] {
        let lines = [
            "## Addendum",
            "**Date:** 2026-12-27",
            "",
            "**Status:** proposed",
            "- **2026-12-28**",
            "Status: accepted",
            "  1. Adopted",
            "2. Still pending",
            "## Next",
            "Date: 2026-12-28",
            "",
            "Status: accepted",
            "**2026-12-29**",
            "Status: proposed",
            "  1. Draft",
            "2. Still pending",
            "**2026-12-30**",
            "- **2026-12-31**",
            "Status: proposed",
            "  1. Pending",
            "Outside the list.",
            "  2. Adopted",
        ];
        let statuses = section_statuses(&lines.join("\n"), &lines, base);
        for at in [1, 8, 13, 15, 16, 20] {
            assert_eq!(statuses[&at], Status::Proposed, "line {at}");
        }
        for at in [5, 7, 9, 17, 21, 22] {
            assert_eq!(statuses[&at], Status::Accepted, "line {at}");
        }
    }
}

#[test]
fn fenced_markers_are_neither_required_nor_addressable() {
    let (mut ledger, mut entries) = chain(1);
    ledger.decisions[0]
        .text
        .push_str("~~~md\n## Sample\n1. Example\n~~~\n");
    assert_eq!(fold(&ledger, &entries).len(), 3);
    entries[0].rulings.push(9);
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::InvalidStart(1, 9)
    );
}

#[test]
fn cues_count_characters_after_stripping_punctuation() {
    let full = "é".repeat(105);
    assert_eq!(cue(&format!("{full}.")), full);
    assert_eq!(cue(&format!("{full}x")), format!("{full}…"));
    assert_eq!(cue("1. Keep this..."), "Keep this");
}

#[test]
fn dotted_ordinals_need_a_claim() {
    let (mut ledger, entries) = chain(1);
    ledger.decisions[0].text.push_str("1.5. More evidence\n");
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::MissingRulings(1, BTreeSet::from([7]))
    );
}

#[test]
fn fenced_examples_and_later_statuses_cannot_change_a_ruling() {
    let lines = [
        "## Addendum",
        "Addendum status: proposed",
        "````md",
        "```",
        "## Sample heading",
        "Status: accepted",
        "````",
        "1. Pending",
        "## Rulings",
        "~~~",
        "Status: proposed",
        "~~~",
        "1. Adopted",
        "Status: proposed",
        "- **2026-12-08**",
        "Status: proposed",
        "  1. Another draft",
    ];
    let statuses = section_statuses(&lines.join("\n"), &lines, Status::Accepted);
    assert_eq!(statuses[&8], Status::Proposed);
    assert_eq!(statuses[&13], Status::Accepted);
    assert_eq!(statuses[&17], Status::Proposed);
    assert!(!statuses.contains_key(&5));
}

#[test]
fn a_missing_parent_names_the_dangling_edge() {
    let (mut ledger, mut entries) = chain(2);
    ledger.decisions.remove(0);
    entries.remove(0);
    let error = try_fold(&ledger, &entries).unwrap_err();
    assert_eq!(error, FoldError::MissingParent(2, 1));
    assert_eq!(error.to_string(), "0002 has missing parent 0001");
}

#[test]
fn withdrawal_cannot_restart_a_chain() {
    let (mut ledger, entries) = chain(6);
    ledger.decisions[4].status = Status::Withdrawn.word().into();
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::WithdrawnParent(6, 5)
    );
}

#[test]
fn a_withdrawn_addendum_cannot_be_replaced() {
    let (mut ledger, mut entries) = chain(2);
    withdraw_addendum(&mut ledger.decisions[0], &mut entries[0]);
    entries[1].replace[0].1 = 4;
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::WithdrawnTarget(Address(2, 1), Address(1, 4))
    );
    supersede_wholly(&mut ledger, &mut entries, 1);
    assert_eq!(
        fold(&ledger, &entries)[&Address(1, 4)].status,
        Status::Withdrawn
    );
}

#[test]
fn a_snapshot_needs_accepted_replacements() {
    let (ledger, mut entries) = chain(7);
    entries[5].snapshot = true;
    entries[5].proposed.push(1);
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::InactiveReplacement(Address(6, 1))
    );
    entries[0].snapshot = true;
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::InvalidSnapshot(1)
    );
}

#[test]
fn a_local_change_must_follow_its_target_in_the_source() {
    let (ledger, mut entries) = chain(1);
    let entry = &mut entries[0];
    entry.rulings.swap(0, 1);
    entry.backfill.push(2);
    entry.amend.push(Change(1, 1, 2, "more evidence".into()));
    assert_eq!(
        try_fold(&ledger, &entries).unwrap_err(),
        FoldError::OutOfOrder(Address(1, 2), Address(1, 1))
    );
    entries[0].amend.clear();
    entries[0].replace = vec![Change(1, 1, 3, None), Change(1, 2, 1, None)];
    let register = fold(&ledger, &entries);
    assert_eq!(register[&Address(1, 2)].status, Status::Superseded);
}

#[test]
fn historical_retirements_and_amendments_reach_their_rulings() {
    let register = fold(&Ledger::read(), &read_entries());
    assert_eq!(
        register[&Address(12, 24)].label,
        "R8 — Transcript read masking"
    );
    for id in [Address(29, 11), Address(29, 18), Address(39, 4)] {
        assert_eq!(register[&id].status, Status::Superseded, "{id}");
    }
    assert!(matches!(
        register[&Address(109, 11)].changes.as_slice(),
        [(Address(154, 1), Effect::Amend(_))]
    ));
    for ordinal in [5, 6] {
        assert_eq!(register[&Address(48, ordinal)].status, Status::Proposed);
    }
}

#[test]
fn legacy_addenda_stay_proposed_when_the_parent_is_accepted() {
    let mut ledger = Ledger::read();
    let cases = [(56, 11), (172, 6), (173, 6), (178, 8)];
    for decision in &mut ledger.decisions {
        if cases.iter().any(|&(n, _)| decision.number == n) {
            decision.status = Status::Accepted.word().into();
        }
    }
    let register = fold(&ledger, &read_entries());
    for (n, first) in cases {
        assert_eq!(register[&Address(n, first - 1)].status, Status::Accepted);
        for (id, rule) in register.range(Address(n, first)..=Address(n, usize::MAX)) {
            assert_eq!(rule.status, Status::Proposed, "{id}");
        }
    }
}

#[test]
fn historical_amendments_point_to_the_changing_clauses() {
    let register = fold(&Ledger::read(), &read_entries());
    for (n, r, via, ordinals) in [
        (6, 1, 6, &[6][..]),
        (12, 2, 12, &[16]),
        (12, 16, 12, &[17]),
        (22, 3, 92, &[3]),
        (26, 3, 64, &[4, 6]),
        (29, 24, 29, &[25]),
        (32, 1, 75, &[2, 17]),
        (33, 4, 38, &[2, 3]),
        (35, 3, 35, &[8, 14]),
        (35, 5, 35, &[12]),
        (40, 4, 40, &[6]),
        (41, 2, 41, &[12]),
        (41, 7, 41, &[12]),
        (43, 1, 43, &[15]),
        (45, 1, 45, &[7, 10]),
        (45, 2, 45, &[8, 9]),
        (45, 7, 45, &[10]),
        (46, 2, 46, &[7]),
        (46, 2, 142, &[1, 2]),
        (46, 3, 46, &[15]),
        (46, 6, 46, &[15]),
        (47, 3, 64, &[6]),
        (47, 5, 64, &[6]),
        (53, 5, 53, &[9]),
        (55, 4, 73, &[2, 3]),
        (56, 3, 75, &[17]),
        (58, 2, 45, &[8]),
        (58, 2, 58, &[8]),
        (61, 7, 86, &[1]),
        (68, 3, 68, &[8]),
        (68, 5, 68, &[8]),
        (68, 3, 110, &[7]),
        (68, 7, 106, &[4]),
        (71, 4, 135, &[1, 2, 3, 4]),
        (83, 4, 83, &[9, 12, 13]),
        (89, 9, 89, &[17, 18, 19, 20]),
        (103, 2, 103, &[8]),
        (103, 4, 106, &[2, 4]),
        (103, 5, 106, &[2]),
        (103, 6, 106, &[2]),
        (103, 7, 106, &[2]),
        (104, 7, 104, &[10]),
        (113, 1, 119, &[1]),
        (117, 1, 118, &[9, 4]),
        (117, 3, 118, &[7]),
        (156, 5, 89, &[16]),
        (159, 1, 161, &[1, 3]),
    ] {
        let id = Address(n, r);
        let sources: Vec<_> = register[&id]
            .changes
            .iter()
            .filter(|(source, _)| source.0 == via)
            .map(|(source, _)| source.1)
            .collect();
        assert_eq!(sources, ordinals, "{id}");
    }
    assert_eq!(register[&Address(42, 9)].status, Status::Superseded);
    assert!(matches!(register[&Address(22,3)].changes.as_slice(),
        [(Address(92,3), Effect::Amend(text))] if text == "Use nonempty seat notes for a rule-driven park, falling back to the rule’s reason"));
}

#[test]
fn codex_resume_has_four_new_addresses_after_the_existing_addenda() {
    let register = fold(&Ledger::read(), &read_entries());
    for (ordinal, cue) in [
        (25, "Which shapes declare it"),
        (
            26,
            "2026-12-08 — proposed addendum: multi-standing Codex resume",
        ),
        (27, "One standing table"),
        (28, "Engine-origin hands provenance"),
        (29, "Fail-closed pre-resume rollout baseline delta"),
    ] {
        let rule = &register[&Address(56, ordinal)];
        assert!(rule.label.starts_with(cue), "0056.{ordinal}");
        assert_eq!(rule.status, Status::Proposed);
    }
}

#[test]
fn accepting_the_drafts_changes_only_the_named_storage_and_admission_rules() {
    let mut ledger = Ledger::read();
    for decision in &mut ledger.decisions {
        if matches!(decision.number, 183 | 197) {
            decision.status = Status::Accepted.word().into();
        }
    }
    let register = fold(&ledger, &read_entries());
    for (old, new) in [
        (Address(148, 5), Address(183, 2)),
        (Address(55, 3), Address(197, 1)),
        (Address(61, 7), Address(197, 1)),
        (Address(62, 6), Address(197, 1)),
    ] {
        assert!(
            matches!(
                register[&old].changes.last(),
                Some((via, Effect::Narrow(_))) if *via == new
            ),
            "{old}"
        );
    }
    for id in [Address(61, 1), Address(86, 1)] {
        assert_eq!(register[&id].status, Status::Superseded, "{id}");
    }
    for id in [Address(148, 3), Address(86, 2)] {
        assert_eq!(register[&id].status, Status::Accepted, "{id}");
        assert!(register[&id].changes.is_empty(), "{id}");
    }
}

#[test]
fn every_house_gate_binds_in_both_directions() {
    let mut out = String::new();
    gates(&mut out, &fold(&Ledger::read(), &read_entries()));
    let mut rows = out.lines().filter(|line| line.starts_with("- ["));
    let mut reverse = BTreeMap::<_, Vec<_>>::new();
    for (number, (name, checks)) in (1..).zip([
        ("Pure core", "Layering and purity, Cargo deny"),
        ("Enums and data, not traits", "Exhaustive matches and unused code"),
        ("Typed at the edge", "Contract lifecycle, Public API and core Value baseline"),
        ("Small functions", "Clippy ceilings, Suppression review, File size and complexity, jscpd clones"),
        ("Once", "jscpd clones, Recipe and pinned script parity"),
        ("Nothing unused", "Cargo deny, Exhaustive matches and unused code, Contract lifecycle, Public API and core Value baseline, Agent roster, Supported hosts, cargo-shear"),
        ("One derivation", "Layering and purity, View derivations"),
        ("Typed errors", "Review only"),
        ("Tests that bind", "Test environment guard, Exact coverage, Mutation checks"),
        ("The house's patterns", "Review only"),
    ]) {
        assert_eq!(rows.next().unwrap(), format!("- [0071.{number}][0071] **{name}** — {checks}"));
        if checks != "Review only" {
            for check in checks.split(", ") {
                reverse.entry(check).or_default().push(name);
            }
        }
    }
    for &(gate, path, _) in GATES {
        let names = reverse.remove(gate).unwrap().join(", ");
        assert_eq!(
            rows.next().unwrap(),
            format!("- [{gate}](../../{path}) — {names}")
        );
    }
    // Keep the concrete parity, #351 and mutation checks addressable.
    for link in [
        "[Recipe and pinned script parity](../../crates/brokkr-runtime/tests/recipe_library.rs)",
        "[View derivations](../../crates/brokkr-cli/tests/view_derivations.rs)",
        "[Mutation checks](../../scripts/mutants.sh)",
    ] {
        assert!(out.contains(link), "{link}");
    }
    assert_eq!(reverse, BTreeMap::new());
    assert_eq!(rows.next(), None);
}
