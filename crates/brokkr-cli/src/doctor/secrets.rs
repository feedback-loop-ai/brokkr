//! Doctor's secrets-store and per-route credential reporting (decisions 0012,
//! 0036 ruling 5, 0040 ruling 4, and #1461 rulings A–C).
//!
//! Doctor first names the one secrets store a run here would use and why
//! (`flag`, `workspace`, `host`, or `default`). Then, for each route declared
//! in the adapters tree, it reports whether that store and a declaring seat
//! bind the route's credential (both halves, per decision 0040 ruling 4) or
//! whether the ambient process environment supplies it (keeping the existing
//! ambient warning unchanged).
//!
//! Names only, on every side: `store_names` never reads a value, a seat's
//! `secrets` is a list of names, and the ambient probe answers only whether a
//! variable is set.

use std::path::Path;

use brokkr_runtime::places::{SecretsStore, SecretsStoreError};
use brokkr_runtime::Adapters;

use super::{Report, Seats};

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
                route,
                variable,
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
    route: &str,
    variable: &str,
    secrets_store: &SecretsStore,
    held: &[String],
    seats: Seats<'_>,
    ambient: fn(&str) -> bool,
) {
    let in_store = held.iter().any(|name| name == variable);
    let label = format!("credential {route}");
    match seats {
        Seats::Declared(declared) => {
            let is_declared = declared.contains(variable);
            if is_declared && in_store {
                report.ok(
                    &label,
                    format!(
                        "'{variable}' is bound by store {} ({}) and a declaring seat",
                        secrets_store.path.display(),
                        secrets_store.source
                    ),
                );
            } else if ambient(variable) {
                warn_ambient(report, route, variable, &secrets_store.path, seats);
            } else if is_declared {
                report.warn(
                    &label,
                    format!(
                        "'{variable}' is declared by a seat, but the store at {} ({}) does not \
                         hold it (decision 0040 ruling 4)",
                        secrets_store.path.display(),
                        secrets_store.source
                    ),
                );
            } else if in_store {
                report.ok(
                    &label,
                    format!(
                        "'{variable}' is held in store {} ({}), but no seat of the inspected \
                         bundle declares it (decision 0040 ruling 4)",
                        secrets_store.path.display(),
                        secrets_store.source
                    ),
                );
            } else {
                report.ok(
                    &label,
                    format!(
                        "'{variable}' is unbound (not in store {} ({}), not declared by any \
                         seat, and not set in the environment)",
                        secrets_store.path.display(),
                        secrets_store.source
                    ),
                );
            }
        }
        Seats::NoBundleGiven => report_without_bundle(
            report,
            (&label, route, variable),
            secrets_store,
            in_store,
            seats,
            "no bundle given to check seat declarations",
            ambient,
        ),
        Seats::BundleDidNotCompile => report_without_bundle(
            report,
            (&label, route, variable),
            secrets_store,
            in_store,
            seats,
            "bundle did not compile; seat declarations unchecked",
            ambient,
        ),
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
        warn_ambient(report, route, variable, &secrets_store.path, seats);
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
/// warning, kept verbatim.
fn warn_ambient(
    report: &mut Report,
    route: &str,
    variable: &str,
    secrets_store: &Path,
    seats: Seats<'_>,
) {
    let checked = match seats {
        Seats::Declared(declared) if declared.contains(variable) => format!(
            "the seat declaring it can be handed nothing the bindings \
             store at {} does not hold (decision 0040 ruling 4 — store \
             membership is necessary for a binding)",
            secrets_store.display()
        ),
        Seats::Declared(_) => "no seat of the inspected bundle binds it (decision \
                               0040 ruling 4 — a name in the store that no seat \
                               declares is bound to nothing)"
            .to_string(),
        Seats::NoBundleGiven => format!(
            "no bundle was given to inspect, so this checked membership \
             of the bindings store at {} and not whether any seat binds \
             it (decision 0040 ruling 4)",
            secrets_store.display()
        ),
        Seats::BundleDidNotCompile => format!(
            "the bundle given does not compile, so it declares no seats \
             to ask and this checked membership of the bindings store at \
             {} and not whether any seat binds it (decision 0040 ruling 4)",
            secrets_store.display()
        ),
    };
    report.warn(
        &format!("route {route}"),
        format!(
            "credential '{variable}' is satisfied from the process \
             environment — an ambient value is journaled nowhere and \
             moves no digest (decision 0036 ruling 5); {checked}"
        ),
    );
}

#[cfg(test)]
mod tests;
