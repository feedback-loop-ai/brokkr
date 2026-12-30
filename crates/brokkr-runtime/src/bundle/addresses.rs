use super::*;

/// Two structurally different sites of one selected body may not
/// flatten to one address (proposed decision 0056 ruling 1; design D2).
///
/// The check is scoped to the lookup scopes that actually key on the
/// flattened label: `select_candidates` inserts it into a `BTreeMap`,
/// `argv_for` selects by it, `site_boundary` and `mark_hands` consult
/// `bundle.hands` under it, and the per-site resume plan is keyed by it.
/// So step `a:b` with member `c` and step `a` with member `b:c` — both
/// spelled `a:b:c` — could select each other's candidate, hands identity
/// and boundary before any resume digest exists. An ambiguous bundle
/// fails at compile time, naming both sites.
///
/// Ordinary repeated member names under different steps are untouched:
/// `review`/`alpha` and `design`/`alpha` flatten to two distinct
/// strings, and nothing about chain progression or the historical
/// meaning of a display tag moves.
pub(super) fn refuse_aliasing_sites(seats: &BTreeMap<String, Seat>) -> Result<(), CompileError> {
    for (phase, seat) in seats {
        for (case, executable) in selectable(seat) {
            let sites =
                crate::engine::resume::structural_sites(executable, phase, case, seat.has_gate());
            if let Some((label, both)) = crate::engine::resume::flat_address_collision(&sites) {
                return Err(CompileError::Invalid(format!(
                    "seat '{phase}' addresses two different sites as '{label}': {both}. \
                     The selection, the argv lookup, the hands map and the boundary map all \
                     key on that one string, so one site would answer for the other; rename \
                     one of them"
                )));
            }
        }
    }
    Ok(())
}

/// Each selectable body of `seat`, with the case that selects it: the
/// select default under the case `default`, and an unselected body under
/// none. Selection never nests, so every entry here resolves — the
/// `filter_map` carries that fact rather than a branch nothing can take.
pub(super) fn selectable(seat: &Seat) -> Vec<(Option<&str>, ExecutableBody<'_>)> {
    let bodies: Vec<(Option<&str>, &SeatBody)> = match &seat.body {
        SeatBody::Select { cases, default, .. } => cases
            .iter()
            .map(|(case, body)| (Some(case.as_str()), body))
            .chain(default.as_deref().map(|body| (Some("default"), body)))
            .collect(),
        body => vec![(None, body)],
    };
    bodies
        .into_iter()
        .filter_map(|(case, body)| body.selected(None).map(|(body, _)| (case, body)))
        .collect()
}

/// Every flattened address of `seats` mapped to its unique structural
/// owner, refusing a label two different owners claim (design D10 F2;
/// proposal SR1). The within-body pass above cannot see a distinct phase,
/// a literal `verify:checks` beside the wrapped `verify`, the injected
/// validator, or a literal member-destination phase; engine `site_plans`,
/// `argv_for`, `mark_hands` and the boundary map all key on that one
/// string, so two owners sharing it would serve each other's assessment,
/// hands and boundary. The walk is structural: it registers factless and
/// deterministic owners, selected cases, defaults, panels and sequences,
/// so an empty map can never excuse an alias.
///
/// Called twice: on the authoring bodies before the wrapper changes an
/// address, and on the final bodies afterwards. The first call is the one
/// that catches a collision wrapping would disguise or create.
pub(super) fn owner_index(
    seats: &BTreeMap<String, Seat>,
) -> Result<BTreeMap<String, SiteKey>, CompileError> {
    let mut seen: BTreeMap<String, SiteKey> = BTreeMap::new();
    for (phase, seat) in seats {
        for (case, executable) in selectable(seat) {
            for owner in crate::engine::resume::owner_sites(executable, phase, case) {
                let label = owner.label();
                // A flattened label this census has already registered is
                // a collision, whether or not the two structural keys
                // happen to name equal owners. The enumeration cannot
                // legitimately revisit an equal owner, so there is no
                // same-owner tolerance to keep: phase keys are unique map
                // keys, case keys come from a closed strategy vocabulary
                // that excludes `default`, selection does not nest, and
                // each body emits its single once or its members/steps
                // with distinct enumerated indices in `SiteKey`. Equal
                // keys therefore cannot be emitted twice; a repeated
                // label names different keys and must be refused. (Fact
                // merges for one owner are a separate operation in
                // `site_facts`, not an address registration.)
                if let Some(first) = seen.get(&label) {
                    return Err(CompileError::Invalid(format!(
                        "seat '{phase}' addresses two different sites as '{label}': {} and \
                         {}. The selection, the argv lookup, the hands map and the boundary \
                         map all key on that one string, so one site would answer for the \
                         other; rename one of them",
                        first.describe(),
                        owner.describe()
                    )));
                }
                seen.insert(label, owner);
            }
        }
    }
    Ok(seen)
}

/// The final ownership check: every flattened address of the compiled
/// bundle names exactly one structural owner. The wrapper pass claims the
/// addresses it introduces against the authoring census before writing,
/// so this second walk is an independent backstop rather than the only
/// guard (design D10 F2).
pub(super) fn refuse_global_aliasing(seats: &BTreeMap<String, Seat>) -> Result<(), CompileError> {
    refuse_aliasing_sites(seats)?;
    owner_index(seats)?;
    Ok(())
}

/// A site identity rendered for a refusal, bounded and safe (decision
/// 0065 slice one, rebuild unit 5e-fix). A site label is built from
/// author-written phase, member, step, case and recipe names, and nothing
/// bounds their length or their characters. A label of at most 64 bytes of
/// ASCII letters, digits, `_`, `-`, `.` and `:` (the site separator) is
/// quoted whole. Any other is named by its leading run of those
/// characters, at most 32, and its length in bytes, so a 100,000-character
/// member name cannot become a 100,000-byte reason and a newline cannot
/// forge a line. Rebuild unit 5e-fix-b renders a root key and a
/// composition chain's layer names the same way.
pub(crate) fn bounded_site(label: &str) -> String {
    if plain_label(label) {
        return format!("'{label}'");
    }
    let lead: String = label
        .bytes()
        .take_while(safe_label_byte)
        .take(32)
        .map(char::from)
        .collect();
    format!("'{lead}…' ({} bytes, not echoed in full)", label.len())
}

/// A label [`bounded_site`] quotes whole: at most 64 bytes, all of them
/// [`safe_label_byte`].
pub(super) fn plain_label(label: &str) -> bool {
    label.len() <= 64 && label.bytes().all(|byte| safe_label_byte(&byte))
}

fn safe_label_byte(byte: &u8) -> bool {
    byte.is_ascii_alphanumeric() || b"_-.:".contains(byte)
}

/// The capability walk's label for a sequence step: its `name`, or else its
/// one-based position (which the parse refuses), so it is the step's name.
pub(super) fn step_label(index: usize, step: &Value) -> String {
    step.get("name")
        .and_then(Value::as_str)
        .map_or_else(|| format!("step-{}", index + 1), str::to_string)
}

/// The one accessor into the canonical site family (design D10 F1):
/// entrant creation is the only way a fact reaches the table, so a
/// site's whole value is the unit collection and relocation operate on.
pub(super) fn site_facts<'a>(
    sites: &'a mut BTreeMap<String, SiteFacts>,
    label: &str,
) -> &'a mut SiteFacts {
    sites.entry(label.to_string()).or_default()
}

/// Relocate the whole execution-site family of a dialect-wrapped `verify`
/// seat (design D10 F1/F2): each exact authoring label of the wrapped body
/// moves to its wrapper destination — `verify` to `verify:checks`,
/// `verify:<member>` to `verify:checks:<member>`. Only the wrapped body's
/// OWN owners move; a distinct literal phase `verify:bar` keeps its facts
/// instead of being dragged onto a wrapper coordinate by a prefix sweep.
/// Every source is drained before any destination is inserted, so a member
/// named `x` beside one named `checks:x` — whose destination is the other's
/// source label — cannot overwrite a still-needed source. A survey's
/// per-site facts move by the same table (U9a2).
pub(super) fn relocate_verify_facts<T>(
    sites: &mut BTreeMap<String, T>,
    moved: &[(String, String, SiteKey)],
) {
    let staged: Vec<(String, T)> = moved
        .iter()
        .filter_map(|(source, destination, _)| {
            sites
                .remove(source)
                .map(|facts| (destination.clone(), facts))
        })
        .collect();
    for (destination, facts) in staged {
        sites.insert(destination, facts);
    }
}

/// Claim one wrapper-introduced address against the authoring census
/// before any fact is written there (design D10 F2). `owner_index` already
/// guarantees the census holds no duplicate labels, so any occupant is a
/// distinct owner and the bundle is ambiguous. The refusal is worded
/// exactly like the final walk's, naming the seat and both owners.
pub(super) fn claim_address(
    census: &BTreeMap<String, SiteKey>,
    phase: &str,
    label: &str,
    second: &str,
) -> Result<(), CompileError> {
    match census.get(label) {
        Some(occupant) => Err(CompileError::Invalid(format!(
            "seat '{phase}' addresses two different sites as '{label}': {} and {second}. The \
             selection, the argv lookup, the hands map and the boundary map all key on that one \
             string, so one site would answer for the other; rename one of them",
            occupant.describe()
        ))),
        None => Ok(()),
    }
}
