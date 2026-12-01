//! Doctor's secrets-store and per-route credential reporting (decisions 0012,
//! 0036 ruling 5, 0040 ruling 4 and its proposed 2026-11-30 addendum, and
//! #1461 rulings A–C and R7).
//!
//! Doctor first names the one secrets store a run here would use and why
//! (`flag`, `workspace`, `host`, or `default`). Then, for each route declared
//! in the adapters tree, it reports whether the credential is delivered from
//! the store to a dsh hands candidate, bound by a declaring seat, or ambient,
//! and names any dsh candidate left undelivered because dsh's own tools are
//! live. The ambient variable is warned wherever any candidate of the route is
//! not delivered it. Where the realms map cannot be read, no boundary is
//! known: every route credential is declared, not proven delivered. Names
//! only, never a value.

use std::path::Path;

use brokkr_protocol::adapters::{NotDeliveredReason, RouteCredentialDelivery};
use brokkr_runtime::bundle::RouteCredentialSite;
use brokkr_runtime::places::{SecretsStore, SecretsStoreError};
use brokkr_runtime::Adapters;

use super::{BundleCredentials, Report, Seats};

/// Report the resolved secrets store and every route's credential status.
pub(super) fn report(
    report: &mut Report,
    adapters_root: &Path,
    secrets_store: &Result<SecretsStore, SecretsStoreError>,
    seats: Seats<'_>,
    ambient: fn(&str) -> bool,
) {
    let secrets_store = match secrets_store {
        Ok(store) => store,
        Err(error) => {
            report.missing("secrets store", error.to_string());
            return;
        }
    };
    let held = match brokkr_protocol::secret::store_names(&secrets_store.path) {
        Ok(names) => {
            report.ok(
                "secrets store",
                format!(
                    "{} ({})",
                    secrets_store.path.display(),
                    secrets_store.source
                ),
            );
            names
        }
        Err(error) => {
            report.warn(
                "secrets store",
                format!(
                    "{} ({}): {error}",
                    secrets_store.path.display(),
                    secrets_store.source
                ),
            );
            Vec::new()
        }
    };
    let Ok(adapters) = Adapters::load(adapters_root) else {
        return;
    };
    for adapter in adapters.providers() {
        for (route, variable) in &adapter.credentials {
            report_route(
                report,
                (route, variable),
                secrets_store,
                &held,
                seats,
                ambient,
            );
        }
    }
}

/// Report one route's credential status against `secrets_store`, `seats` and
/// `ambient`.
fn report_route(
    report: &mut Report,
    (route, variable): (&str, &str),
    secrets_store: &SecretsStore,
    held: &[String],
    seats: Seats<'_>,
    ambient: fn(&str) -> bool,
) {
    let in_store = held.iter().any(|name| name == variable);
    let label = format!("credential {route}");
    match seats {
        Seats::Declared(bundle) => {
            report_with_bundle(
                report,
                (&label, route, variable),
                secrets_store,
                in_store,
                bundle,
                ambient,
            );
        }
        Seats::NoBundleGiven | Seats::BundleDidNotCompile => report_without_bundle(
            report,
            (&label, route, variable),
            secrets_store,
            in_store,
            seats,
            unchecked_note(seats),
            ambient,
        ),
        Seats::MapUnread(unread) => report_map_unread(
            report,
            (&label, route, variable),
            secrets_store,
            in_store,
            unread,
            ambient,
        ),
    }
}

/// Why a report with no bundle to ask checked no seat's declarations.
fn unchecked_note(seats: Seats<'_>) -> &'static str {
    if matches!(seats, Seats::NoBundleGiven) {
        "no bundle given to check seat declarations"
    } else {
        "bundle did not compile; seat declarations unchecked"
    }
}

/// Report one route where the realms map cannot be read: no boundary is
/// known, so whatever the store holds, the credential is declared and not
/// proven delivered, and its ambient variable is warned (#1461).
fn report_map_unread(
    report: &mut Report,
    (label, route, variable): (&str, &str, &str),
    secrets_store: &SecretsStore,
    in_store: bool,
    unread: &str,
    ambient: fn(&str) -> bool,
) {
    let holds = if in_store { "holds" } else { "does not hold" };
    report.warn(
        label,
        format!(
            "'{variable}' is declared, not proven delivered, because the realms map cannot be \
             read: {unread}; store {} ({}) {holds} it (decision 0040 ruling 4)",
            secrets_store.path.display(),
            secrets_store.source
        ),
    );
    if ambient(variable) {
        warn_ambient(
            report,
            route,
            variable,
            &secrets_store.path,
            Seats::MapUnread(unread),
            RouteAmbient::default(),
        );
    }
}

/// Format a site candidate for doctor output (names only).
fn format_site(site: &RouteCredentialSite) -> String {
    match &site.candidate {
        Some(candidate) => format!("{} ({candidate})", site.site),
        None => site.site.clone(),
    }
}

/// Partition dsh site candidates for `(route, variable)` using the shared
/// [`RouteCredentialDelivery`] answer into delivered and undelivered (with
/// each undelivered candidate's reason).
fn partition_dsh_sites(
    routes: &[RouteCredentialSite],
    route: &str,
    variable: &str,
) -> (Vec<String>, Vec<(String, NotDeliveredReason)>) {
    let mut delivered = Vec::new();
    let mut undelivered = Vec::new();
    for site in routes {
        if site.route == route && site.variable == variable {
            match site.delivery {
                RouteCredentialDelivery::Delivered => delivered.push(format_site(site)),
                RouteCredentialDelivery::DeclaredNotDelivered(reason) => {
                    undelivered.push((format_site(site), reason));
                }
                RouteCredentialDelivery::NotDsh => {}
            }
        }
    }
    (delivered, undelivered)
}

/// Emit one warning per distinct undelivered reason for `(route, variable)`,
/// naming the affected candidates and the reason (boundary, live dsh tools, or
/// unproven seal).
fn warn_undelivered(
    report: &mut Report,
    route: &str,
    variable: &str,
    undelivered: &[(String, NotDeliveredReason)],
) {
    for (reason, sites) in by_reason(undelivered) {
        let sites = sites.join(", ");
        let why = reason_phrase(reason);
        let detail = match reason {
            NotDeliveredReason::NoHands => format!(
                "'{variable}' is undelivered for {sites} because {why} (only dsh hands seats \
                 receive route credentials from the store)"
            ),
            NotDeliveredReason::UnboxedBoundary(_) => format!(
                "'{variable}' is undelivered for {sites} because {why} (only dsh launches with \
                 sealed boxed hands receive route credentials from the store)"
            ),
            NotDeliveredReason::UnsealedLaunch => {
                format!("'{variable}' is declared, not proven delivered for {sites} because {why}")
            }
        };
        report.warn(&format!("route {route} undelivered"), detail);
    }
}

/// Shared human phrase for each [`NotDeliveredReason`] (decision 0071 ruling 5).
fn reason_phrase(reason: NotDeliveredReason) -> String {
    match reason {
        NotDeliveredReason::NoHands => "dsh's own tools are live".to_string(),
        NotDeliveredReason::UnboxedBoundary(boundary) => {
            format!("boundary '{}' builds no Brokkr box", boundary.word())
        }
        NotDeliveredReason::UnsealedLaunch => {
            "this host cannot prove the launch carries Brokkr's sealed boxed hands".to_string()
        }
    }
}

/// The undelivered candidates grouped by their reason, in first-seen order.
fn by_reason(undelivered: &[(String, NotDeliveredReason)]) -> Vec<(NotDeliveredReason, Vec<&str>)> {
    let mut grouped: Vec<(NotDeliveredReason, Vec<&str>)> = Vec::new();
    for (site, reason) in undelivered {
        if let Some((_, sites)) = grouped.iter_mut().find(|(r, _)| r == reason) {
            sites.push(site);
        } else {
            grouped.push((*reason, vec![site]));
        }
    }
    grouped
}

/// What an inspected bundle's candidates make of one route's ambient
/// variable, for `warn_ambient`'s wording. A report with no bundle to ask
/// holds the default and says nothing of them.
#[derive(Clone, Copy, Default)]
struct RouteAmbient<'a> {
    /// The store holds the variable.
    in_store: bool,
    /// A candidate is delivered it where the store holds it.
    delivered: bool,
    /// Each candidate not delivered it, with why.
    undelivered: &'a [(String, NotDeliveredReason)],
}

/// Report one route against a compiled bundle (R7): delivered to dsh hands
/// candidate(s), bound by a declaring seat, ambient, missing from store, or
/// unbound, plus each dsh candidate left undelivered and why. The ambient
/// variable is warned wherever any candidate of the route is not delivered
/// it, whatever else binds it (#1461).
fn report_with_bundle(
    report: &mut Report,
    (label, route, variable): (&str, &str, &str),
    secrets_store: &SecretsStore,
    in_store: bool,
    bundle: BundleCredentials<'_>,
    ambient: fn(&str) -> bool,
) {
    let (delivered, undelivered) = partition_dsh_sites(bundle.routes, route, variable);
    let is_declared = bundle.declared.contains(variable);
    let store_desc = format!(
        "{} ({})",
        secrets_store.path.display(),
        secrets_store.source
    );
    let satisfied = in_store && (!delivered.is_empty() || is_declared);
    if satisfied {
        let how = if delivered.is_empty() {
            format!("bound by store {store_desc} and a declaring seat")
        } else {
            format!(
                "delivered from store {store_desc} to dsh hands candidate(s) {}",
                delivered.join(", ")
            )
        };
        report.ok(label, format!("'{variable}' is {how}"));
    }
    if ambient(variable) && (!satisfied || !undelivered.is_empty()) {
        let facts = RouteAmbient {
            in_store,
            delivered: !delivered.is_empty(),
            undelivered: &undelivered,
        };
        let seats = Seats::Declared(bundle);
        warn_ambient(report, route, variable, &secrets_store.path, seats, facts);
    } else if !satisfied {
        let holding = (delivered.as_slice(), is_declared, in_store);
        report_unsatisfied(report, (label, variable), &store_desc, holding);
    }
    warn_undelivered(report, route, variable, &undelivered);
}

/// The line of a route the store satisfies nothing of and no ambient value
/// answers.
fn report_unsatisfied(
    report: &mut Report,
    (label, variable): (&str, &str),
    store_desc: &str,
    (delivered, is_declared, in_store): (&[String], bool, bool),
) {
    if !delivered.is_empty() {
        report.warn(
            label,
            format!(
                "'{variable}' is needed by dsh hands candidate(s) {}, but the store at \
                 {store_desc} does not hold it (decision 0040 ruling 4)",
                delivered.join(", ")
            ),
        );
    } else if is_declared {
        report.warn(
            label,
            format!(
                "'{variable}' is declared by a seat, but the store at {store_desc} does not \
                 hold it (decision 0040 ruling 4)"
            ),
        );
    } else if in_store {
        report.ok(
            label,
            format!(
                "'{variable}' is held in store {store_desc}, but no seat of the inspected \
                 bundle declares it (decision 0040 ruling 4)"
            ),
        );
    } else {
        report.ok(
            label,
            format!(
                "'{variable}' is unbound (not in store {store_desc}, not declared by any \
                 seat, and not set in the environment)"
            ),
        );
    }
}

/// Report one route when seat declarations are unavailable (either no bundle
/// was given or the bundle did not compile).
fn report_without_bundle(
    report: &mut Report,
    (label, route, variable): (&str, &str, &str),
    secrets_store: &SecretsStore,
    in_store: bool,
    seats: Seats<'_>,
    note: &str,
    ambient: fn(&str) -> bool,
) {
    if in_store {
        report.ok(
            label,
            format!(
                "'{variable}' is held in store {} ({}) ({note}; decision 0040 ruling 4)",
                secrets_store.path.display(),
                secrets_store.source
            ),
        );
    } else if ambient(variable) {
        warn_ambient(
            report,
            route,
            variable,
            &secrets_store.path,
            seats,
            RouteAmbient::default(),
        );
    } else {
        report.ok(
            label,
            format!(
                "'{variable}' is unbound (not in store {} ({}) and not set in the \
                 environment; {note})",
                secrets_store.path.display(),
                secrets_store.source
            ),
        );
    }
}

/// Decision 0036 ruling 5 / decision 0040 ruling 4: the ambient credential
/// warning.
fn warn_ambient(
    report: &mut Report,
    route: &str,
    variable: &str,
    secrets_store: &Path,
    seats: Seats<'_>,
    route_ambient: RouteAmbient<'_>,
) {
    let checked = ambient_checked(route, variable, secrets_store, seats, route_ambient);
    report.warn(
        &format!("route {route}"),
        format!(
            "credential '{variable}' is satisfied from the process \
             environment — an ambient value is journaled nowhere and \
             moves no digest (decision 0036 ruling 5); {checked}"
        ),
    );
}

fn ambient_checked(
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
        Seats::MapUnread(unread) => format!(
            "the realms map cannot be read ({unread}), so no boundary is known and no delivery \
             was proven (decision 0040 ruling 4)"
        ),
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
    let unserved = (seat_declared && !facts.in_store).then(|| {
        format!(
            "the seat declaring it can be handed nothing the bindings \
             store at {store} does not hold (decision 0040 ruling 4 — store \
             membership is necessary for a binding)"
        )
    });
    let missing = (facts.delivered && !facts.in_store).then(|| {
        format!(
            "route '{route}' wants '{variable}' for dsh hands delivery, but the bindings \
             store at {store} does not hold it (decision 0040 ruling 4)"
        )
    });
    let withheld = undelivered_note(route, variable, facts.undelivered);
    let checked: Vec<String> = [unserved, missing, withheld]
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
fn undelivered_note(
    route: &str,
    variable: &str,
    undelivered: &[(String, NotDeliveredReason)],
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

#[cfg(test)]
mod tests;
