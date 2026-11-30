//! Unit proofs for doctor's secrets-store line and per-route credential
//! reporting (#1461 item 4).

use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::*;
use crate::folder::DoctorDefaults;
use brokkr_runtime::places::{SecretsStore, SecretsStoreSource};

fn write_adapters(dir: &Path) -> std::path::PathBuf {
    let adapters = dir.join("adapters");
    crate::doctor::tests::two_credentialled_routes(&adapters);
    adapters
}

fn render_report(
    adapters: &Path,
    store: &SecretsStore,
    seats: Seats<'_>,
    ambient: fn(&str) -> bool,
) -> String {
    let mut out = Report {
        healthy: true,
        lines: Vec::new(),
    };
    let ok = Ok(store.clone());
    report(&mut out, adapters, &ok, seats, ambient);
    out.render()
}

/// Doctor reports the chosen secrets store and why for each of the four
/// answers: `default`, `host`, `workspace`, and `flag`.
#[test]
fn doctor_reports_chosen_secrets_store_for_all_four_sources() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join(".brokkr/state")).unwrap();
    let adapters = write_adapters(&root);
    let host = root.join("xdg/brokkr/secrets.env");
    let workspace = root.join(".brokkr/state/secrets.env");
    let flag = root.join("explicit.env");

    let assert_source = |flag_arg: Option<std::path::PathBuf>,
                         expected_source: SecretsStoreSource,
                         expected_path: &Path,
                         label: &str| {
        let defaults = DoctorDefaults::of_in(root.clone(), flag_arg, Ok(host.clone()));
        let store = defaults.secrets.as_ref().unwrap();
        assert_eq!(store.source, expected_source);
        let rendered = render_report(&adapters, store, Seats::NoBundleGiven, |_| false);
        assert!(
            rendered.contains(&format!(
                "ok       secrets store: {} ({label})",
                expected_path.display()
            )),
            "{rendered}"
        );
    };

    // 1. Default: neither store exists.
    assert_source(None, SecretsStoreSource::Default, &workspace, "default");

    // 2. Host: host store exists, workspace does not.
    std::fs::create_dir_all(host.parent().unwrap()).unwrap();
    brokkr_protocol::secret::store_set(&host, "NEARBY_API_KEY", "fake-1461-value").unwrap();
    assert_source(None, SecretsStoreSource::Host, &host, "host");

    // 3. Workspace: workspace store exists too -> wins whole over host.
    brokkr_protocol::secret::store_set(&workspace, "PARTNER_API_KEY", "fake-1461-value").unwrap();
    assert_source(None, SecretsStoreSource::Workspace, &workspace, "workspace");

    // 4. Flag: --secrets-file wins over both.
    brokkr_protocol::secret::store_set(&flag, "NEARBY_API_KEY", "fake-1461-value").unwrap();
    assert_source(Some(flag.clone()), SecretsStoreSource::Flag, &flag, "flag");
}

/// Per route, doctor says whether the store and a declaring seat bind the
/// route's credential (both halves, per 0040 ruling 4) or whether the ambient
/// environment supplies it, keeping the ambient warning intact.
#[test]
fn doctor_reports_per_route_binding_and_ambient_status() {
    let (_dir, adapters, store) = host_store_fixture(true);
    let host = &store.path;

    // Both halves present for `nearby`, neither for `partner` (which is ambient).
    let declared = BTreeSet::from(["NEARBY_API_KEY".to_string()]);
    let rendered = render_report(&adapters, &store, Seats::Declared(&declared), |name| {
        name == "PARTNER_API_KEY"
    });
    assert!(
        rendered.contains(&format!(
            "ok       credential nearby: 'NEARBY_API_KEY' is bound by store {} (host) and a \
             declaring seat",
            host.display()
        )),
        "{rendered}"
    );
    assert!(
        rendered.contains(
            "warn     route partner: credential 'PARTNER_API_KEY' is satisfied from the process \
             environment"
        ),
        "{rendered}"
    );

    // Held in store, NOT declared by any seat, NOT ambient -> notes missing seat half.
    let empty = BTreeSet::new();
    let rendered = render_report(&adapters, &store, Seats::Declared(&empty), |_| false);
    assert!(
        rendered.contains("ok       credential nearby: 'NEARBY_API_KEY' is held in store")
            && rendered.contains("no seat of the inspected bundle declares it"),
        "{rendered}"
    );

    // Declared by seat, NOT held in store, NOT ambient -> warns missing store half.
    let declared_missing = BTreeSet::from(["PARTNER_API_KEY".to_string()]);
    let rendered = render_report(
        &adapters,
        &store,
        Seats::Declared(&declared_missing),
        |_| false,
    );
    assert!(
        rendered.contains("warn     credential partner: 'PARTNER_API_KEY' is declared by a seat")
            && rendered.contains("does not hold it"),
        "{rendered}"
    );
}

/// A host store with permissions wider than 0600 is reported as a warning on
/// the `secrets store` line naming its path (doctor reports and never refuses).
#[test]
fn doctor_warns_when_host_store_mode_is_wider_than_0600() {
    let (_dir, adapters, store) = host_store_fixture(true);
    let host = &store.path;
    std::fs::set_permissions(host, std::fs::Permissions::from_mode(0o644)).unwrap();
    let rendered = render_report(&adapters, &store, Seats::NoBundleGiven, |_| false);
    assert!(
        rendered.contains(&format!(
            "warn     secrets store: {} (host):",
            host.display()
        )) && rendered.contains("permissions 644 are broader than 0600"),
        "{rendered}"
    );
}

fn host_store_fixture(with_nearby: bool) -> (tempfile::TempDir, std::path::PathBuf, SecretsStore) {
    let dir = tempfile::tempdir().unwrap();
    let adapters = write_adapters(dir.path());
    let host = dir.path().join("brokkr/secrets.env");
    if with_nearby {
        std::fs::create_dir_all(host.parent().unwrap()).unwrap();
        brokkr_protocol::secret::store_set(&host, "NEARBY_API_KEY", "fake-1461-value").unwrap();
    }
    let store = SecretsStore {
        path: host,
        source: SecretsStoreSource::Host,
    };
    (dir, adapters, store)
}

/// #1461 M5: bound state — store entry and declaring seat both present; never
/// prints the secret value.
#[test]
fn doctor_reports_bound_route_state() {
    let (_dir, adapters, store) = host_store_fixture(true);
    let declared = BTreeSet::from(["NEARBY_API_KEY".to_string()]);
    let rendered = render_report(&adapters, &store, Seats::Declared(&declared), |_| false);
    assert!(
        rendered.contains(&format!(
            "ok       credential nearby: 'NEARBY_API_KEY' is bound by store {} (host) and a \
             declaring seat",
            store.path.display()
        )),
        "{rendered}"
    );
    assert!(!rendered.contains("fake-1461-value"), "{rendered}");
}

/// #1461 M5: ambient state — no binding, ambient environment supplies the
/// variable; warns without printing a value.
#[test]
fn doctor_reports_ambient_route_state() {
    let (_dir, adapters, store) = host_store_fixture(false);
    let empty = BTreeSet::new();
    let rendered = render_report(&adapters, &store, Seats::Declared(&empty), |name| {
        name == "PARTNER_API_KEY"
    });
    assert!(
        rendered.contains(
            "warn     route partner: credential 'PARTNER_API_KEY' is satisfied from the process \
             environment"
        ),
        "{rendered}"
    );
    assert!(!rendered.contains("fake-1461-value"), "{rendered}");
}

/// #1461 M5: unbound state — no store entry, no declaring seat, and no ambient
/// value prints an explicit unbound line naming the route and credential name,
/// and never prints a value.
#[test]
fn doctor_reports_unbound_route_state() {
    let (_dir, adapters, store) = host_store_fixture(true);
    let empty = BTreeSet::new();
    let declared_render = render_report(&adapters, &store, Seats::Declared(&empty), |_| false);
    assert!(
        declared_render.contains(&format!(
            "ok       credential partner: 'PARTNER_API_KEY' is unbound (not in store {} (host), \
             not declared by any seat, and not set in the environment)",
            store.path.display()
        )),
        "{declared_render}"
    );
    assert!(
        !declared_render.contains("fake-1461-value"),
        "{declared_render}"
    );

    let no_bundle_render = render_report(&adapters, &store, Seats::NoBundleGiven, |_| false);
    assert!(
        no_bundle_render.contains(&format!(
            "ok       credential partner: 'PARTNER_API_KEY' is unbound (not in store {} (host) \
             and not set in the environment; no bundle given to check seat declarations)",
            store.path.display()
        )),
        "{no_bundle_render}"
    );
    assert!(
        !no_bundle_render.contains("fake-1461-value"),
        "{no_bundle_render}"
    );

    let broken_bundle_render =
        render_report(&adapters, &store, Seats::BundleDidNotCompile, |_| false);
    assert!(
        broken_bundle_render.contains("ok       credential partner: 'PARTNER_API_KEY' is unbound")
            && broken_bundle_render.contains("bundle did not compile; seat declarations unchecked"),
        "{broken_bundle_render}"
    );
}

/// #1461r4 C3: when the secrets store cannot be resolved (for example, host
/// configuration unplaced or a dangling workspace store symlink), doctor
/// reports `MISSING` on `secrets store`, marks the report unhealthy, and stops
/// before reporting any route line.
#[test]
fn doctor_reports_missing_when_secrets_store_cannot_be_resolved() {
    use brokkr_runtime::admission::HostError;
    use brokkr_runtime::places::SecretsStoreError;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join(".brokkr/state")).unwrap();
    let adapters = write_adapters(&root);

    // 1. Host unplaced, no workspace store.
    let unplaced = DoctorDefaults::of_in(root.clone(), None, Err(HostError::Unplaced));
    let unplaced_err = unplaced.secrets.as_ref().unwrap_err();
    assert!(matches!(unplaced_err, SecretsStoreError::HostUnplaced(_)));
    let mut out = Report {
        healthy: true,
        lines: Vec::new(),
    };
    report(
        &mut out,
        &adapters,
        &unplaced.secrets,
        Seats::NoBundleGiven,
        |_| false,
    );
    assert!(
        !out.healthy,
        "unresolvable secrets store must mark doctor unhealthy"
    );
    assert_eq!(
        out.render(),
        format!("MISSING  secrets store: {unplaced_err}")
    );

    // 2. Dangling workspace store symlink.
    let dangling = root.join(".brokkr/state/secrets.env");
    std::os::unix::fs::symlink(root.join("gone.env"), &dangling).unwrap();
    let broken = DoctorDefaults::of_in(root.clone(), None, Ok(root.join("xdg/brokkr/secrets.env")));
    let broken_err = broken.secrets.as_ref().unwrap_err();
    assert!(matches!(broken_err, SecretsStoreError::DanglingLink { .. }));
    let mut out = Report {
        healthy: true,
        lines: Vec::new(),
    };
    report(
        &mut out,
        &adapters,
        &broken.secrets,
        Seats::NoBundleGiven,
        |_| false,
    );
    assert!(!out.healthy);
    assert_eq!(
        out.render(),
        format!("MISSING  secrets store: {broken_err}")
    );
}
