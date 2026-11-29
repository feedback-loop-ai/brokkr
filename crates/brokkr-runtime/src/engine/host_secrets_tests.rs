//! Proofs for #1461 rulings A and B in the runtime engine and launch paths:
//! host store binding, whole-store workspace precedence, flag precedence,
//! default spelling, boxed reach sealing of a host store outside workdir and
//! run-local, and continuation refusal when the resolved store moves.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::broker::admission::Reach;
use brokkr_core::realms::Boundary;
use brokkr_protocol::hands::{sealed_store, HandsSpec};
use brokkr_protocol::secret;

use super::*;
use crate::bundle::secret_binding_tests::{write_adapters, POLICY};
use crate::launch::{
    operator_retry_members_with_host, resume_with_host, start_with_host, BundleSource, LaunchError,
    LaunchRequest, NewRun,
};

impl Engine {
    /// Test-only shorthand for `start_with_dispatch` without a pinned secrets
    /// store, shared by the engine tests that exercise dispatch without
    /// secrets (#1461).
    pub(in crate::engine) fn start_dispatched(
        store: Store,
        bundle: Bundle,
        feature: &str,
        repo: Option<PathBuf>,
        dispatch: DispatchEnvelopeV2,
    ) -> Result<Engine, EngineError> {
        Engine::start_with_dispatch(store, bundle, feature, repo, dispatch, None)
    }
}

const FAKE_VALUE: &str = "fake-1461-value";

fn write_store(path: &Path, name: &str, value: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    secret::store_set(path, name, value).unwrap();
}

/// Plant a minimal recipe library + single-seat bundle under `base` for
/// launch-level tests (shared across `host_secrets_tests` and `store_tests`).
fn write_launch_bundle(base: &Path, name: &str, work_seat: Value) -> (PathBuf, PathBuf) {
    let work_dir = base.join("work");
    std::fs::create_dir_all(&work_dir).unwrap();
    crate::places::places_tests::plant_library(base);
    let bundle_dir = base.join("bundle");
    std::fs::create_dir_all(bundle_dir.join("roles")).unwrap();
    std::fs::write(bundle_dir.join("policy.json"), POLICY).unwrap();
    std::fs::write(bundle_dir.join("roles/role.md"), "# role\n").unwrap();
    write_adapters(base);
    let config = json!({
        "name": name,
        "policy": "policy.json",
        "seats": {
            "work": work_seat,
            "review": {
                "role": "roles/role.md",
                "results": ["clean"],
                "driver": {"command": ["true"]},
            },
        }
    });
    std::fs::write(
        bundle_dir.join("bundle.json"),
        serde_json::to_string(&config).unwrap(),
    )
    .unwrap();
    (work_dir, bundle_dir)
}

pub(in crate::engine) fn write_launch_fixture(
    base: &Path,
    name: &str,
    secrets: &[&str],
    work_command: &[String],
) -> (PathBuf, PathBuf) {
    write_launch_bundle(
        base,
        name,
        json!({
            "role": "roles/role.md",
            "results": ["built"],
            "secrets": secrets,
            "driver": {"command": work_command},
        }),
    )
}

struct Harness {
    dir: tempfile::TempDir,
    bundle_dir: PathBuf,
    work_dir: PathBuf,
    host_dir: tempfile::TempDir,
}

impl Harness {
    fn new(secrets: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let host_dir = tempfile::tempdir().unwrap();
        let cmd: Vec<String> = ["{brokkr}", "driver", "granted", "--", "true"]
            .map(String::from)
            .to_vec();
        let (work_dir, bundle_dir) =
            write_launch_fixture(dir.path(), "host-secrets", secrets, &cmd);
        Self {
            dir,
            bundle_dir,
            work_dir,
            host_dir,
        }
    }

    fn host_store(&self) -> PathBuf {
        self.host_dir.path().join("brokkr/secrets.env")
    }

    fn workspace_store(&self) -> PathBuf {
        self.work_dir.join(".forge/secrets.env")
    }

    fn engine(
        &self,
        flag: Option<PathBuf>,
        host: Result<PathBuf, crate::admission::HostError>,
    ) -> Engine {
        start_with_host(
            self.launch_request(flag),
            NewRun {
                feature: "host-secrets proof".into(),
                ..Default::default()
            },
            &mut |_| {},
            host,
        )
        .unwrap()
    }

    fn launch_request(&self, flag: Option<PathBuf>) -> LaunchRequest {
        LaunchRequest {
            workspace: self.dir.path().to_path_buf(),
            bundle: BundleSource::Dir(self.bundle_dir.clone()),
            shelf: None,
            journal: self.dir.path().join("launch.db"),
            repo: Some(self.work_dir.clone()),
            secrets: flag,
            host_path: std::env::var_os("PATH").unwrap_or_default(),
        }
    }
}

fn work_input(engine: &Engine) -> Value {
    let state = fold(&engine.store.load(&engine.run_id).unwrap()).unwrap();
    engine.seat_input(&state, "work", "fx").unwrap()
}

/// No workspace store, and a host store holding NAME: a seat declaring NAME is
/// bound from the host store, and its input names the host store's canonical
/// place.
#[test]
fn host_store_binds_declared_name_and_names_canonical_place() {
    let h = Harness::new(&["API_KEY"]);
    let host = h.host_store();
    write_store(&host, "API_KEY", FAKE_VALUE);
    // Route host store through a symlink to prove canonicalization.
    let link_dir = h.host_dir.path().join("via-link");
    std::os::unix::fs::symlink(host.parent().unwrap(), &link_dir).unwrap();
    let linked_host = link_dir.join("secrets.env");

    let engine = h.engine(None, Ok(linked_host));
    let input = work_input(&engine);
    let canonical = host.canonicalize().unwrap();
    assert_eq!(input["secrets"], json!(["API_KEY"]));
    assert_eq!(input["secrets_file"], json!(canonical));

    let bound = secret::resolve_bindings(&canonical, &["API_KEY".into()]).unwrap();
    assert_eq!(bound.len(), 1);
    assert_eq!(bound[0].name(), "API_KEY");
}

/// A workspace store that exists wins whole: a NAME held only in the host
/// store is NOT bound (no per-name fallthrough).
#[test]
fn workspace_store_wins_whole_over_host_store() {
    let h = Harness::new(&["HOST_ONLY"]);
    let host = h.host_store();
    let workspace = h.workspace_store();
    write_store(&host, "HOST_ONLY", FAKE_VALUE);
    write_store(&workspace, "WORKSPACE_KEY", FAKE_VALUE);

    let engine = h.engine(None, Ok(host));
    let input = work_input(&engine);
    let canonical_ws = workspace.canonicalize().unwrap();
    assert_eq!(input["secrets_file"], json!(canonical_ws));

    let refused = secret::resolve_bindings(&canonical_ws, &["HOST_ONLY".into()]).unwrap_err();
    assert!(
        refused.contains("secret 'HOST_ONLY' is not in the store")
            && refused.contains(&canonical_ws.display().to_string()),
        "{refused}"
    );
}

/// `--secrets-file` wins over both existing workspace and host stores.
#[test]
fn secrets_file_flag_wins_over_workspace_and_host_stores() {
    let h = Harness::new(&["API_KEY"]);
    let host = h.host_store();
    let workspace = h.workspace_store();
    let explicit = h.dir.path().join("explicit.env");
    write_store(&host, "API_KEY", FAKE_VALUE);
    write_store(&workspace, "API_KEY", FAKE_VALUE);
    write_store(&explicit, "API_KEY", FAKE_VALUE);

    let engine = h.engine(Some(explicit.clone()), Ok(host));
    let input = work_input(&engine);
    assert_eq!(
        input["secrets_file"],
        json!(explicit.canonicalize().unwrap())
    );
}

/// Neither workspace nor host store exists: default spelling is today's
/// workspace path.
#[test]
fn neither_store_exists_keeps_todays_workspace_spelling() {
    let h = Harness::new(&["API_KEY"]);
    let engine = h.engine(None, Ok(h.host_store()));
    let input = work_input(&engine);
    let expected = h
        .work_dir
        .canonicalize()
        .unwrap()
        .join(".forge/secrets.env");
    assert_eq!(input["secrets_file"], json!(expected));
}

/// A host store wider than 0600 is refused, and the refusal names its path.
#[test]
fn host_store_wider_than_0600_is_refused_naming_its_path() {
    let h = Harness::new(&["API_KEY"]);
    let host = h.host_store();
    write_store(&host, "API_KEY", FAKE_VALUE);
    std::fs::set_permissions(&host, std::fs::Permissions::from_mode(0o644)).unwrap();

    let engine = h.engine(None, Ok(host.clone()));
    let chosen = PathBuf::from(work_input(&engine)["secrets_file"].as_str().unwrap());
    let canonical = host.canonicalize().unwrap();
    assert_eq!(chosen, canonical);
    let err = secret::resolve_bindings(&chosen, &["API_KEY".into()]).unwrap_err();
    assert!(
        err.contains("permissions 644 are broader than 0600")
            && err.contains(&canonical.display().to_string()),
        "{err}"
    );
}

/// U8h rulings 17 and 18 (#1461 M6): drive the production admission writer
/// (`engine/broker/admission.rs::writers`, called at unit level because this
/// sandbox cannot nest namespaces) and assert the boxed seat's sealed reach
/// names the host store's kept canonical place without creating any workspace
/// store.
#[test]
fn boxed_seat_reach_seals_host_store_outside_workdir_and_run_local() {
    let h = Harness::new(&[]);
    let host = h.host_store();
    write_store(&host, "API_KEY", FAKE_VALUE);

    let mut engine = start_with_host(
        h.launch_request(None),
        NewRun {
            feature: "boxed-host-seal".into(),
            ..Default::default()
        },
        &mut |_| {},
        Ok(host.clone()),
    )
    .unwrap();
    engine.boundary = Boundary::Namespace;
    let spec = HandsSpec::default();
    super::tests::set_site_hands(&mut engine.bundle, "work", spec.clone());
    let workdir = engine.workdir();
    let (body, _) = engine.bundle.seats["work"].body.selected(None).unwrap();
    let canonical = host.canonicalize().unwrap();

    let (writers, boxes) = engine.writers(h.host_dir.path(), &workdir, "work", body);
    assert_eq!(writers.len(), 1);
    assert_eq!(boxes.len(), 1);
    assert_eq!(writers[0].reach, boxes[0].1);
    let Reach::Boxed { sealed, .. } = &boxes[0].1 else {
        panic!("expected boxed reach for {spec:?}, got {:?}", boxes[0].1);
    };
    assert_eq!(sealed_store(sealed), Some(canonical.as_path()));
    assert!(
        !h.workspace_store().exists(),
        "sealing the host store never creates a workspace store"
    );
}

/// A continuation (`resume` or `operator_retry_members`) whose store order
/// would now pick a different place than the run started with refuses with
/// `LaunchError::SecretsStoreChanged` naming both places, and passing
/// `--secrets-file <started>` keeps the started store and succeeds.
#[test]
fn continuation_refuses_when_store_order_picks_a_different_place() {
    let h = Harness::new(&["API_KEY"]);
    let host = h.host_store();

    // Start run before the host store exists: starts with workspace default.
    let engine = start_with_host(
        h.launch_request(None),
        NewRun {
            feature: "keep-store".into(),
            ..Default::default()
        },
        &mut |_| {},
        Ok(host.clone()),
    )
    .unwrap();
    let run_id = engine.run_id.clone();
    let expected_started = h
        .work_dir
        .canonicalize()
        .unwrap()
        .join(".forge/secrets.env");
    drop(engine);

    // Now create the host store in between start and continuation.
    write_store(&host, "API_KEY", FAKE_VALUE);
    let expected_now = host.canonicalize().unwrap();

    // Resuming without --secrets-file would now pick the host store -> refuse.
    let err = match resume_with_host(h.launch_request(None), &run_id, Ok(host.clone())) {
        Err(err) => err,
        Ok(_) => panic!("resume must refuse when resolved store changed"),
    };
    assert!(
        matches!(
            &err,
            LaunchError::SecretsStoreChanged { run_id: r, started, now }
                if r == &run_id && *started == expected_started && *now == expected_now
        ),
        "unexpected error: {err:?}"
    );
    let msg = err.to_string();
    assert!(
        msg.contains(&expected_started.display().to_string())
            && msg.contains(&expected_now.display().to_string()),
        "{msg}"
    );

    // Passing --secrets-file <started> explicitly resumes cleanly.
    let resumed = resume_with_host(
        h.launch_request(Some(expected_started.clone())),
        &run_id,
        Ok(host.clone()),
    )
    .unwrap();
    assert_eq!(resumed.secrets_store_path(), expected_started);
    drop(resumed);

    // Starting WITH the host store, then creating a workspace store in between,
    // also refuses continuation naming both places.
    let h2 = Harness::new(&["API_KEY"]);
    let host2 = h2.host_store();
    write_store(&host2, "API_KEY", FAKE_VALUE);
    let e2 = start_with_host(
        h2.launch_request(None),
        NewRun {
            feature: "host-then-ws".into(),
            ..Default::default()
        },
        &mut |_| {},
        Ok(host2.clone()),
    )
    .unwrap();
    let run_id2 = e2.run_id.clone();
    drop(e2);

    let ws2 = h2.workspace_store();
    write_store(&ws2, "API_KEY", FAKE_VALUE);
    let err2 = match resume_with_host(h2.launch_request(None), &run_id2, Ok(host2.clone())) {
        Err(err) => err,
        Ok(_) => panic!("resume must refuse when workspace store appeared"),
    };
    assert!(
        matches!(
            &err2,
            LaunchError::SecretsStoreChanged { started, now, .. }
                if *started == host2.canonicalize().unwrap()
                    && *now == ws2.canonicalize().unwrap()
        ),
        "unexpected error: {err2:?}"
    );
}

/// #1461 H1: a store that is a symlink whose target leaf is missing refuses at
/// launch with a typed error naming both the link and its target.
#[test]
fn dangling_store_symlink_refuses_at_launch_naming_link_and_target() {
    let h = Harness::new(&["API_KEY"]);
    let missing_target = h.dir.path().join("missing-leaf.env");
    let link = h.dir.path().join("store-link.env");
    std::os::unix::fs::symlink(&missing_target, &link).unwrap();

    let err = match start_with_host(
        h.launch_request(Some(link.clone())),
        NewRun {
            feature: "dangling-link".into(),
            ..Default::default()
        },
        &mut |_| {},
        Ok(h.host_store()),
    ) {
        Err(err) => err,
        Ok(_) => panic!("launch must refuse a dangling store symlink"),
    };
    let expected_link = std::path::absolute(&link).unwrap();
    assert!(
        matches!(
            &err,
            LaunchError::SecretsStore(crate::places::SecretsStoreError::DanglingLink {
                link: l,
                target: t,
            }) if *l == expected_link && *t == missing_target
        ),
        "unexpected error: {err:?}"
    );
    let msg = err.to_string();
    assert!(
        msg.contains(&expected_link.display().to_string())
            && msg.contains(&missing_target.display().to_string()),
        "{msg}"
    );
}

/// #1461 H1: launch resolves the store ONCE, pins that canonical place on
/// `run/started`, and hands the engine that place rather than the spelling.
/// Retargeting the symlink between launch and the first seat input never moves
/// the run to the new target, and the pin and seat input place are byte-equal.
#[test]
fn retargeted_store_symlink_after_launch_does_not_move_seat_input_from_pin() {
    let h = Harness::new(&["API_KEY"]);
    let target_a = h.dir.path().join("a.env");
    let target_b = h.dir.path().join("b.env");
    write_store(&target_a, "API_KEY", FAKE_VALUE);
    write_store(&target_b, "API_KEY", "fake-1461-other");
    let link = h.dir.path().join("store-link.env");
    std::os::unix::fs::symlink(&target_a, &link).unwrap();

    let engine = start_with_host(
        h.launch_request(Some(link.clone())),
        NewRun {
            feature: "retarget-proof".into(),
            ..Default::default()
        },
        &mut |_| {},
        Ok(h.host_store()),
    )
    .unwrap();

    let events = engine.store.load(&engine.run_id).unwrap();
    let pin = events[0].payload["secrets_store"]
        .as_str()
        .expect("run/started must pin secrets_store")
        .to_string();
    let canonical_a = target_a.canonicalize().unwrap();
    assert_eq!(pin, canonical_a.to_str().unwrap());

    // Retarget the store symlink before the first seat input is built.
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&target_b, &link).unwrap();

    let input = work_input(&engine);
    let seat_place = input["secrets_file"]
        .as_str()
        .expect("seat input must name secrets_file");
    assert_eq!(
        seat_place.as_bytes(),
        pin.as_bytes(),
        "seat input place must be byte-equal to the run/started pin"
    );
    assert_ne!(
        Path::new(seat_place),
        target_b.canonicalize().unwrap().as_path(),
        "retargeted symlink must never move the run"
    );
}

/// #1461 S1 (ruling 17 restored, H1 kept): launching through the production
/// path with `<workdir>/.forge/secrets.env` linked to `vault/a.env`, then
/// retargeting that link mid-run to a file in the writable workdir, keeps
/// seat inputs and sealed reaches bound to `vault/a.env` while refusing the
/// next boxed spawn with `Unprepared::Strayed` (engine) and `Unhidden::Strayed`
/// (box `Store::led`). Driven at unit level (`Engine::prepared` +
/// `hands::run_boxed_in` pre-exec `Store::led`) because this sandbox cannot
/// nest bwrap namespaces.
#[test]
fn launched_retargeted_workspace_store_link_refuses_boxed_spawn_strayed() {
    let h = Harness::new(&["API_KEY"]);
    let vault_a = h.dir.path().join("vault/a.env");
    let leak = h.work_dir.join("leak.env");
    write_store(&vault_a, "API_KEY", FAKE_VALUE);
    write_store(&leak, "API_KEY", "fake-1461-leak");

    let ws_link = h.workspace_store();
    std::fs::create_dir_all(ws_link.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&vault_a, &ws_link).unwrap();

    let mut engine = start_with_host(
        h.launch_request(None),
        NewRun {
            feature: "s1-ruling-17".into(),
            ..Default::default()
        },
        &mut |_| {},
        Ok(h.host_store()),
    )
    .unwrap();
    engine.boundary = Boundary::Namespace;
    let spec = HandsSpec::default();
    super::tests::set_site_hands(&mut engine.bundle, "work", spec.clone());

    let canonical_a = vault_a.canonicalize().unwrap();
    let abs_link = std::path::absolute(&ws_link).unwrap();
    let events = engine.store.load(&engine.run_id).unwrap();
    let pin = events[0].payload["secrets_store"]
        .as_str()
        .expect("run/started pin");
    assert_eq!(pin.as_bytes(), canonical_a.to_str().unwrap().as_bytes());

    let workdir = engine.workdir();
    let (body, _) = engine.bundle.seats["work"].body.selected(None).unwrap();
    let (_, boxes) = engine.writers(h.host_dir.path(), &workdir, "work", body);
    let Reach::Boxed { sealed, .. } = boxes[0].1.clone() else {
        panic!("expected boxed reach");
    };
    assert_eq!(sealed_store(&sealed), Some(canonical_a.as_path()));
    let sealed_json = serde_json::to_value(&sealed).unwrap();
    assert_eq!(
        sealed_json["store"],
        json!({"place": canonical_a, "spelling": abs_link})
    );
    engine.sealed_for(h.host_dir.path(), &spec);

    let artifacts = boxed::artifact_root(&engine.run_local());
    assert_eq!(engine.prepared(&artifacts, Some(&spec)), None);

    // Mid-run, retarget the workspace store symlink into the writable workdir.
    std::fs::remove_file(&ws_link).unwrap();
    std::os::unix::fs::symlink(&leak, &ws_link).unwrap();

    // H1 still holds: seat input and kept path remain byte-equal to the pin.
    let seat_place = work_input(&engine)["secrets_file"]
        .as_str()
        .expect("seat secrets_file")
        .to_string();
    assert_eq!(seat_place.as_bytes(), pin.as_bytes());
    assert_eq!(engine.secrets_store_path(), canonical_a);

    // Ruling 17 engine check refuses with exact spelling and pin.
    assert_eq!(
        engine.prepared(&artifacts, Some(&spec)),
        Some(boxed::Unprepared::Strayed(
            abs_link.clone(),
            canonical_a.clone(),
        ))
    );

    // Ruling 17 box check (`Store::led` inside `run_boxed_in` before bwrap exec)
    // refuses with the exact spelling and pin.
    let session = h.dir.path().join("session");
    let boxed_err = brokkr_protocol::hands::run_boxed_in(
        Path::new("/nonexistent-bwrap"),
        &spec,
        &workdir,
        &artifacts,
        &sealed,
        &session,
        &[],
        None,
        &["true".to_string()],
    )
    .expect_err("box Store::led must refuse a strayed spelling before launching bwrap");
    let expected_box_msg = format!(
        "hands namespace: secrets store cannot be hidden from workspace hands: the configured store '{}' no longer leads to its sealed place '{}'",
        abs_link.display(),
        canonical_a.display()
    );
    assert!(
        boxed_err.contains(&expected_box_msg),
        "unexpected box refusal: {boxed_err}"
    );
}

/// #1461 H2: a legacy continuation (a `run/started` with no `secrets_store`
/// pin) refuses when the resolver now answers `Host` (naming the host store's
/// place, saying it started before #1461, and giving the remedy), while the
/// same legacy run continues when a workspace store is present (or default/flag).
#[test]
fn legacy_continuation_without_pin_refuses_on_host_and_continues_on_workspace() {
    use crate::launch::SecretsPinError;
    let h = Harness::new(&["API_KEY"]);
    let host = h.host_store();
    write_store(&host, "API_KEY", FAKE_VALUE);

    // Start via Engine::start directly so run/started carries no secrets_store
    // pin, matching a run started before #1461.
    let bundle = Bundle::compile_with(
        &h.bundle_dir,
        Path::new("/nonexistent-library"),
        &h.dir.path().join("adapters"),
    )
    .unwrap();
    let store = Store::open(&h.dir.path().join("launch.db")).unwrap();
    let engine = Engine::start(store, bundle, "legacy-run", Some(h.work_dir.clone())).unwrap();
    let run_id = engine.run_id.clone();
    assert_eq!(
        engine.started_secrets_store(),
        boxed::StartedSecretsStore::Absent
    );
    drop(engine);

    // No workspace store + host store present -> refuses with LegacyRunWouldBindHost.
    let err = match resume_with_host(h.launch_request(None), &run_id, Ok(host.clone())) {
        Err(err) => err,
        Ok(_) => panic!("legacy continuation without pin must refuse when resolving to Host"),
    };
    let canonical_host = host.canonicalize().unwrap();
    assert!(
        matches!(
            &err,
            LaunchError::SecretsPin(SecretsPinError::LegacyRunWouldBindHost {
                run_id: r,
                host: resolved_host,
                ..
            }) if r == &run_id && *resolved_host == canonical_host
        ),
        "unexpected error: {err:?}"
    );
    let msg = err.to_string();
    assert!(
        msg.contains(&canonical_host.display().to_string())
            && msg.contains("before #1461")
            && msg.contains("brokkr resume --run"),
        "{msg}"
    );

    // With a workspace store present -> continues cleanly using workspace.
    let ws = h.workspace_store();
    write_store(&ws, "API_KEY", FAKE_VALUE);
    let resumed = resume_with_host(h.launch_request(None), &run_id, Ok(host)).unwrap();
    assert_eq!(resumed.secrets_store_path(), ws.canonicalize().unwrap());
}

/// #1461 H3: a workspace store under a mode-000 parent refuses at launch with
/// `SecretsStoreError::Probe` (`PermissionDenied`) and never binds the host
/// store.
#[test]
fn unreadable_workspace_parent_refuses_at_launch_and_never_binds_host() {
    let h = Harness::new(&["API_KEY"]);
    let host = h.host_store();
    write_store(&host, "API_KEY", FAKE_VALUE);
    let ws = h.workspace_store();
    write_store(&ws, "API_KEY", FAKE_VALUE);
    let ws_parent = ws.parent().unwrap();
    std::fs::set_permissions(ws_parent, std::fs::Permissions::from_mode(0o000)).unwrap();
    crate::places::places_tests::assert_mode_000_refuses_process(ws_parent, &ws);

    let result = start_with_host(
        h.launch_request(None),
        NewRun {
            feature: "eacces-ws".into(),
            ..Default::default()
        },
        &mut |_| {},
        Ok(host),
    );
    std::fs::set_permissions(ws_parent, std::fs::Permissions::from_mode(0o700)).unwrap();

    let err = match result {
        Err(err) => err,
        Ok(_) => panic!("mode-000 workspace store parent must refuse rather than bind host"),
    };
    assert!(
        matches!(
            &err,
            LaunchError::SecretsStore(crate::places::SecretsStoreError::Probe { path, kind, .. })
                if *path == ws && *kind == std::io::ErrorKind::PermissionDenied
        ),
        "unexpected error: {err:?}"
    );
}

/// #1461 M1: a non-UTF-8 store path refuses at start with
/// `SecretsStoreError::NonUtf8` before anything is pinned in the journal.
#[test]
fn non_utf8_store_path_refuses_at_start_before_pinning() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let h = Harness::new(&["API_KEY"]);
    let bad_name = OsString::from_vec(b"store-\xff.env".to_vec());
    let non_utf8 = h.dir.path().join(&bad_name);
    let journal = h.dir.path().join("launch.db");

    let err = match start_with_host(
        h.launch_request(Some(non_utf8.clone())),
        NewRun {
            feature: "non-utf8-store".into(),
            ..Default::default()
        },
        &mut |_| {},
        Ok(h.host_store()),
    ) {
        Err(err) => err,
        Ok(_) => panic!("non-UTF-8 store path must refuse at start"),
    };
    let expected = h.dir.path().canonicalize().unwrap().join(&bad_name);
    assert!(
        matches!(
            &err,
            LaunchError::SecretsStore(crate::places::SecretsStoreError::NonUtf8 { path })
                if *path == expected
        ),
        "unexpected error: {err:?}"
    );
    assert!(err.to_string().contains("not valid UTF-8"), "{err}");
    assert!(
        !journal.exists(),
        "journal must not be opened or pinned when start refuses a non-UTF-8 store path"
    );
}

/// #1461 M2: a `run/started` `secrets_store` pin that is present but not a
/// JSON string (number, array, object) refuses with a typed invalid-record
/// error naming the run and the field, rather than being treated as legacy.
#[test]
fn malformed_secrets_store_pin_refuses_with_typed_invalid_record() {
    use crate::launch::{JsonKind, SecretsPinError};

    for (bad_value, expected_kind) in [
        (json!(null), JsonKind::Null),
        (json!(true), JsonKind::Bool),
        (json!(42), JsonKind::Number),
        (json!(["/a"]), JsonKind::Array),
        (json!({"path": "/a"}), JsonKind::Object),
    ] {
        let h = Harness::new(&["API_KEY"]);
        let ws = h.workspace_store();
        write_store(&ws, "API_KEY", FAKE_VALUE);
        let seeded = start_with_host(
            h.launch_request(None),
            NewRun {
                feature: "seed".into(),
                ..Default::default()
            },
            &mut |_| {},
            Ok(h.host_store()),
        )
        .unwrap();
        let mut started = seeded.store.load(&seeded.run_id).unwrap()[0]
            .payload
            .clone();
        let manifest = seeded.bundle.manifest.clone();
        let bundle_name = seeded.bundle.name.clone();
        drop(seeded);

        let mut store = Store::open(&h.dir.path().join("launch.db")).unwrap();
        let run_id = format!("malformed-{expected_kind}");
        started["secrets_store"] = bad_value;
        store
            .start_run(
                &run_id,
                "malformed-pin",
                &bundle_name,
                &manifest,
                started,
                None,
            )
            .unwrap();
        drop(store);

        let err = match resume_with_host(h.launch_request(None), &run_id, Ok(h.host_store())) {
            Err(err) => err,
            Ok(_) => panic!("malformed pin ({expected_kind}) must refuse"),
        };
        assert!(
            matches!(
                &err,
                LaunchError::SecretsPin(SecretsPinError::InvalidRecord {
                    run_id: r,
                    field: "secrets_store",
                    found,
                }) if r == &run_id && *found == expected_kind
            ),
            "unexpected error for {expected_kind}: {err:?}"
        );
        let msg = err.to_string();
        assert!(
            msg.contains(&run_id)
                && msg.contains("secrets_store")
                && msg.contains(&expected_kind.to_string()),
            "{msg}"
        );
    }
}

/// #1461 M3: launch refuses `HostError::Unplaced` when neither flag nor
/// workspace store exists, and succeeds when a workspace store is present.
#[test]
fn launch_refuses_unplaced_host_when_consulted_and_uses_workspace_when_present() {
    use crate::admission::HostError;
    use crate::places::{host_secrets, SecretsStoreError};

    let h = Harness::new(&["API_KEY"]);
    let err = match start_with_host(
        h.launch_request(None),
        NewRun {
            feature: "unplaced-host".into(),
            ..Default::default()
        },
        &mut |_| {},
        host_secrets(None, None),
    ) {
        Err(err) => err,
        Ok(_) => panic!("unplaced host with no flag and no workspace store must refuse"),
    };
    assert!(
        matches!(
            err,
            LaunchError::SecretsStore(SecretsStoreError::HostUnplaced(ref inner))
                if matches!(**inner, HostError::Unplaced)
        ),
        "unexpected error: {err:?}"
    );

    let ws = h.workspace_store();
    write_store(&ws, "API_KEY", FAKE_VALUE);
    let engine = start_with_host(
        h.launch_request(None),
        NewRun {
            feature: "unplaced-host-with-ws".into(),
            ..Default::default()
        },
        &mut |_| {},
        host_secrets(None, None),
    )
    .unwrap();
    assert_eq!(engine.secrets_store_path(), ws.canonicalize().unwrap());
}

/// #1461 L1: each `SecretsPinError` variant renders whole, unbroken operator
/// text without stray runs of spaces.
#[test]
fn secrets_pin_error_display_text_is_whole() {
    use crate::launch::SecretsPinError;

    let legacy = SecretsPinError::LegacyRunWouldBindHost {
        run_id: "run-42".into(),
        host: PathBuf::from("/cfg/brokkr/secrets.env"),
        workspace: PathBuf::from("/repo/.brokkr/state/secrets.env"),
    };
    assert_eq!(
        legacy.to_string(),
        "run 'run-42' started before #1461 with no secrets_store pin on run/started and would \
         now resolve to the host store '/cfg/brokkr/secrets.env'; continue it with `brokkr resume \
         --run run-42 --secrets-file '/repo/.brokkr/state/secrets.env'` to keep the workspace store \
         it started with (or pass --secrets-file '/cfg/brokkr/secrets.env' to bind the host store \
         explicitly)"
    );

    let changed = LaunchError::SecretsStoreChanged {
        run_id: "run-42".into(),
        started: PathBuf::from("/tmp/bob's repo/secrets.env"),
        now: PathBuf::from("/cfg/brokkr/secrets.env"),
    };
    assert_eq!(
        changed.to_string(),
        "run 'run-42' started with secrets store '/tmp/bob's repo/secrets.env', which differs from \
         the store '/cfg/brokkr/secrets.env' resolved now (decision 0012); continue it with `brokkr \
         resume --run run-42 --secrets-file '/tmp/bob'\\''s repo/secrets.env'` to keep the store the \
         run started with"
    );

    let invalid = SecretsPinError::InvalidRecord {
        run_id: "run-42".into(),
        field: "secrets_store",
        found: crate::launch::JsonKind::Array,
    };
    assert_eq!(
        invalid.to_string(),
        "run 'run-42' has malformed run/started record: field 'secrets_store' must be a string, \
         found array"
    );
}

/// #1461 L4: `launch::rerun` takes the host store place as a parameter rather
/// than reading the process environment, binding the passed host store and
/// refusing `HostError::Unplaced` when consulted.
#[test]
fn rerun_takes_host_store_parameter_without_reading_environment() {
    use crate::admission::HostError;
    use crate::launch::rerun;
    use crate::places::{host_secrets, SecretsStoreError};

    let h = Harness::new(&["API_KEY"]);
    let host = h.host_store();
    write_store(&host, "API_KEY", FAKE_VALUE);

    let first = h.engine(None, Ok(host.clone()));
    let first_id = first.run_id.clone();
    drop(first);

    let reran = rerun(h.launch_request(None), &first_id, None, Ok(host.clone())).unwrap();
    let canonical = host.canonicalize().unwrap();
    assert_eq!(reran.secrets_store_path(), canonical);
    assert_eq!(work_input(&reran)["secrets_file"], json!(canonical));
    drop(reran);

    let err = match rerun(
        h.launch_request(None),
        &first_id,
        None,
        host_secrets(None, None),
    ) {
        Err(err) => err,
        Ok(_) => panic!("rerun with unplaced host and no workspace store must refuse"),
    };
    assert!(
        matches!(
            err,
            LaunchError::SecretsStore(SecretsStoreError::HostUnplaced(ref inner))
                if matches!(**inner, HostError::Unplaced)
        ),
        "unexpected error: {err:?}"
    );
}

/// #1461 I1: following H2's `LegacyRunWouldBindHost` remedy verbatim resumes
/// the legacy run with the exact `--secrets-file` the remedy names, even when
/// no workspace store file exists on disk yet.
#[test]
fn legacy_continuation_remedy_resumes_run_with_named_store() {
    use crate::launch::SecretsPinError;

    let h = Harness::new(&["API_KEY"]);
    let host = h.host_store();
    write_store(&host, "API_KEY", FAKE_VALUE);

    // Start via Engine::start directly so run/started carries no pin (pre-#1461).
    let bundle = Bundle::compile_with(
        &h.bundle_dir,
        Path::new("/nonexistent-library"),
        &h.dir.path().join("adapters"),
    )
    .unwrap();
    let store = Store::open(&h.dir.path().join("launch.db")).unwrap();
    let engine = Engine::start(store, bundle, "legacy-remedy", Some(h.work_dir.clone())).unwrap();
    let run_id = engine.run_id.clone();
    drop(engine);

    let err = match resume_with_host(h.launch_request(None), &run_id, Ok(host.clone())) {
        Err(err) => err,
        Ok(_) => panic!("legacy continuation without pin must refuse on Host"),
    };
    let expected_workspace = h.workspace_store();
    assert!(
        matches!(
            &err,
            LaunchError::SecretsPin(SecretsPinError::LegacyRunWouldBindHost {
                run_id: r,
                workspace,
                ..
            }) if r == &run_id && *workspace == expected_workspace
        ),
        "unexpected error: {err:?}"
    );

    // Extract the exact `--secrets-file` argument from the backticked remedy.
    let msg = err.to_string();
    let (_, rest) = msg.split_once('`').expect("remedy opening backtick");
    let (cmd, _) = rest.split_once('`').expect("remedy closing backtick");
    let (_, quoted) = cmd
        .split_once("--secrets-file ")
        .expect("remedy --secrets-file flag");
    let remedy_path = PathBuf::from(
        quoted
            .strip_prefix('\'')
            .and_then(|s| s.strip_suffix('\''))
            .expect("remedy path must be single-quoted"),
    );
    assert_eq!(remedy_path, expected_workspace);
    assert!(
        !remedy_path.exists(),
        "workspace store does not exist on disk yet"
    );

    // Follow the remedy verbatim and confirm the legacy run resumes on that store.
    let resumed = resume_with_host(
        h.launch_request(Some(remedy_path)),
        &run_id,
        Ok(host.clone()),
    )
    .unwrap();
    let canonical_ws = h
        .work_dir
        .canonicalize()
        .unwrap()
        .join(".forge/secrets.env");
    assert_eq!(resumed.secrets_store_path(), canonical_ws);
    assert_eq!(work_input(&resumed)["secrets_file"], json!(canonical_ws));
    assert_ne!(
        resumed.secrets_store_path(),
        host.canonicalize().unwrap(),
        "remedy must bind the workspace store, never the host store"
    );
}

/// #1461 I1: `operator_retry_members_with_host` holds a parked panel run to the
/// store it started with — refusing `SecretsStoreChanged` if a host store
/// appears in between, and accepting the retry when resumed with the started
/// store.
#[test]
fn member_retry_refuses_when_store_moves_and_keeps_started_store() {
    let dir = tempfile::tempdir().unwrap();
    let host_dir = tempfile::tempdir().unwrap();
    let (work_dir, bundle_dir) = write_launch_bundle(
        dir.path(),
        "member-retry-store",
        json!({
            "results": ["pass", "fail"],
            "aggregate": "unanimous-pass",
            "panel": {
                "a": {"role": "roles/role.md", "driver": {"command": ["true"]}},
                "b": {"role": "roles/role.md", "driver": {"command": ["true"]}},
            }
        }),
    );
    let panel_policy = POLICY.replace(
        r#"{"id": "W-OK", "from": "work", "result": "built", "next": "review","#,
        r#"{"id": "W-FAIL", "from": "work", "result": "fail", "next": "work", "reason": "retry"},
        {"id": "W-OK", "from": "work", "result": "pass", "next": "review","#,
    );
    std::fs::write(bundle_dir.join("policy.json"), panel_policy).unwrap();
    let host = host_dir.path().join("brokkr/secrets.env");
    let make_req = |flag: Option<PathBuf>| LaunchRequest {
        workspace: dir.path().to_path_buf(),
        bundle: BundleSource::Dir(bundle_dir.clone()),
        shelf: None,
        journal: dir.path().join("launch.db"),
        repo: Some(work_dir.clone()),
        secrets: flag,
        host_path: std::env::var_os("PATH").unwrap_or_default(),
    };

    let mut engine = start_with_host(
        make_req(None),
        NewRun {
            feature: "member-retry-secrets".into(),
            ..Default::default()
        },
        &mut |_| {},
        Ok(host.clone()),
    )
    .unwrap();
    crate::engine::carry::fixture_tests::parked_at_source(&mut engine, |_| {});
    let run_id = engine.run_id.clone();
    let expected_started = engine.secrets_store_path();
    drop(engine);

    // Install a host store while the panel is parked.
    write_store(&host, "API_KEY", FAKE_VALUE);
    let canonical_host = host.canonicalize().unwrap();

    let err = operator_retry_members_with_host(
        make_req(None),
        &run_id,
        &["b".into()],
        "op",
        "retry-moved",
        Ok(host.clone()),
    )
    .expect_err("member retry must refuse when resolved store moved to host");
    assert!(
        matches!(
            &err,
            LaunchError::SecretsStoreChanged { run_id: r, started, now }
                if r == &run_id && *started == expected_started && *now == canonical_host
        ),
        "unexpected error: {err:?}"
    );

    let outcome = operator_retry_members_with_host(
        make_req(Some(expected_started)),
        &run_id,
        &["b".into()],
        "op",
        "retry-kept",
        Ok(host),
    )
    .unwrap();
    assert!(
        matches!(
            outcome,
            crate::MemberRetryOutcome::Disposed(crate::FencedCommandOutcome::Accepted { .. })
        ),
        "member retry with started store must be accepted, got {outcome:?}"
    );
}
