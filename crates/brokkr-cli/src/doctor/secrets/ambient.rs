//! The ambient credential warning (decision 0036 ruling 5, 0040 ruling 4):
//! a route's variable set in the process environment, and what doctor checked
//! before saying so. The parent decides where to warn; this words it. Names
//! only, never a value.

use std::path::Path;

use super::{by_reason, reason_phrase, Stored, Withheld};
use crate::doctor::{Report, Seats};

/// What an inspected bundle's candidates make of one route's ambient
/// variable, for [`warn_ambient`]'s wording. A report with no bundle to ask
/// holds the default and says nothing of them.
#[derive(Clone, Copy, Default)]
pub(super) struct RouteAmbient<'a> {
    /// What the store holds of the variable.
    pub(super) stored: Stored<'a>,
    /// A candidate is delivered it where the store holds it.
    pub(super) delivered: bool,
    /// Each candidate not delivered it, with why.
    pub(super) undelivered: &'a [(String, Withheld<'a>)],
}

/// Decision 0036 ruling 5 / decision 0040 ruling 4: the ambient credential
/// warning.
pub(super) fn warn_ambient(
    report: &mut Report,
    route: &str,
    variable: &str,
    secrets_store: &Path,
    seats: Seats<'_>,
    route_ambient: RouteAmbient<'_>,
) {
    let checked = ambient_checked(route, variable, secrets_store, seats, route_ambient);
    ambient_line(report, (route, variable), &checked);
}

/// The ambient warning's words, ending with what was `checked`.
pub(super) fn ambient_line(report: &mut Report, (route, variable): (&str, &str), checked: &str) {
    report.warn(
        &format!("route {route}"),
        format!(
            "credential '{variable}' is satisfied from the process \
             environment — an ambient value is journaled nowhere and \
             moves no digest (decision 0036 ruling 5); {checked}"
        ),
    );
}

/// What doctor checked of an ambient variable, in words, by what it could ask
/// of `seats`.
pub(super) fn ambient_checked(
    route: &str,
    variable: &str,
    secrets_store: &Path,
    seats: Seats<'_>,
    route_ambient: RouteAmbient<'_>,
) -> String {
    match seats {
        Seats::Declared(bundle) => declared_ambient_note(
            route,
            variable,
            secrets_store,
            bundle.declared.contains(variable),
            route_ambient,
        ),
        Seats::NoBundleGiven | Seats::BundleDidNotCompile => membership_only(seats, secrets_store),
        Seats::MapUnread(unread) => unread_ambient_note("the realms map cannot be read", unread),
        Seats::LookupUnread(unread) => unread_ambient_note("worktree realm lookup failed", unread),
    }
}

/// What a report with no bundle to ask did check: the store's membership.
fn membership_only(seats: Seats<'_>, secrets_store: &Path) -> String {
    let why = if matches!(seats, Seats::NoBundleGiven) {
        "no bundle was given to inspect, so this"
    } else {
        "the bundle given does not compile, so it declares no seats to ask and this"
    };
    format!(
        "{why} checked membership of the bindings store at {} and not whether any seat binds \
         it (decision 0040 ruling 4)",
        secrets_store.display()
    )
}

/// What an inspected bundle found of an ambient variable: each seat or
/// candidate that is not handed it from the store, or that nothing binds it.
fn declared_ambient_note(
    route: &str,
    variable: &str,
    secrets_store: &Path,
    seat_declared: bool,
    facts: RouteAmbient<'_>,
) -> String {
    let store = secrets_store.display();
    let lacking = facts.stored == Stored::Nothing;
    let unserved = (seat_declared && lacking).then(|| {
        format!(
            "the seat declaring it can be handed nothing the bindings \
             store at {store} does not hold (decision 0040 ruling 4 — store \
             membership is necessary for a binding)"
        )
    });
    let missing = (facts.delivered && lacking).then(|| {
        format!(
            "route '{route}' wants '{variable}' for dsh hands delivery, but the bindings \
             store at {store} does not hold it (decision 0040 ruling 4)"
        )
    });
    let refused = facts.stored.refusal().map(|cause| {
        format!(
            "the driver's binder refuses the value the bindings store at {store} holds \
             ({cause}), so nothing is handed it (decision 0040 ruling 4)"
        )
    });
    let withheld = undelivered_note(route, variable, facts.undelivered);
    let checked: Vec<String> = [unserved, missing, refused, withheld]
        .into_iter()
        .flatten()
        .collect();
    if checked.is_empty() {
        return "no seat of the inspected bundle binds it (decision 0040 ruling 4 — a name in \
                the store that no seat declares is bound to nothing)"
            .to_string();
    }
    checked.join("; ")
}

/// The candidates of a route not delivered its variable, with why, if any.
pub(super) fn undelivered_note(
    route: &str,
    variable: &str,
    undelivered: &[(String, Withheld<'_>)],
) -> Option<String> {
    let candidates: Vec<String> = by_reason(undelivered)
        .into_iter()
        .map(|(reason, sites)| {
            let why = reason_phrase(reason);
            format!("because {why}, for {}", sites.join(", "))
        })
        .collect();
    (!candidates.is_empty()).then(|| {
        format!(
            "route '{route}' declares '{variable}', but it is not delivered {} \
             (decision 0040 ruling 4)",
            candidates.join(" and ")
        )
    })
}

fn unread_ambient_note(label: &str, unread: &str) -> String {
    format!(
        "{label} ({unread}), so no boundary is known and no delivery \
         was proven (decision 0040 ruling 4)"
    )
}
