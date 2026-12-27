use super::*;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::os::unix::fs::symlink;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Barrier;

pub(crate) fn oidc_doc(access: &str, refresh: &str) -> Vec<u8> {
    let inner = serde_json::json!({
        "access_token": access,
        "refresh_token": refresh,
    })
    .to_string();
    serde_json::json!({
        "version": 1,
        "entries": { "cli-oidc:v1:tokens": inner }
    })
    .to_string()
    .into_bytes()
}

fn oidc_envelope(
    issuer: &str,
    client_id: &str,
    access: &str,
    refresh: &str,
    expires_at: Option<f64>,
    id_token_expires_at: Option<f64>,
) -> Vec<u8> {
    let mut inner = serde_json::Map::new();
    inner.insert("version".into(), serde_json::json!(1));
    inner.insert("issuer".into(), serde_json::json!(issuer));
    inner.insert("client_id".into(), serde_json::json!(client_id));
    inner.insert("access_token".into(), serde_json::json!(access));
    inner.insert("refresh_token".into(), serde_json::json!(refresh));
    inner.insert("id_token".into(), serde_json::json!("old-id"));
    if let Some(ts) = expires_at {
        inner.insert("expires_at".into(), serde_json::json!(ts));
    }
    if let Some(ts) = id_token_expires_at {
        inner.insert("id_token_expires_at".into(), serde_json::json!(ts));
    }
    inner.insert("tenant".into(), serde_json::json!({"id": "ten-1"}));
    inner.insert("session_id".into(), serde_json::json!("sess-1"));
    serde_json::json!({
        "version": 1,
        "entries": {
            "cli-oidc:v1:tokens": serde_json::Value::Object(inner).to_string()
        }
    })
    .to_string()
    .into_bytes()
}

fn jwt_with_exp(exp: u64) -> String {
    let header = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256"}"#);
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(format!(r#"{{"exp":{exp}}}"#).as_bytes());
    format!("{header}.{payload}.sig")
}

fn test_dirs() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("operator");
    let staged = dir.path().join("staged");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&staged).unwrap();
    (dir, source, staged)
}

fn seeded_sync(initial: &[u8]) -> (tempfile::TempDir, PathBuf, PathBuf, Arc<OidcSync>) {
    let (dir, source, staged) = test_dirs();
    fs::write(source.join(OIDC_FILE), initial).unwrap();
    fs::write(staged.join(OIDC_FILE), initial).unwrap();
    let sync = Arc::new(OidcSync::new(
        source.clone(),
        staged.clone(),
        sha256(initial),
    ));
    (dir, source, staged, sync)
}

fn near_expiry_fixture(
    now: f64,
) -> (
    tempfile::TempDir,
    PathBuf,
    PathBuf,
    Vec<u8>,
    [u8; 32],
    Arc<OidcSync>,
) {
    let near = oidc_envelope(
        "https://auth.example",
        "c",
        "a0",
        "r0",
        Some(now + 100.0),
        None,
    );
    let digest = sha256(&near);
    let (dir, source, staged, sync) = seeded_sync(&near);
    (dir, source, staged, near, digest, sync)
}

fn read_entry(bytes: &[u8]) -> RawObject {
    match OidcDocument::parse(bytes).expect("valid oidc doc") {
        OidcDocument::Envelope { entry, .. } | OidcDocument::Flat(entry) => entry,
    }
}

#[test]
fn sync_writes_back_rotated_oidc_and_preserves_0600_mode() {
    let (_dir, source, staged) = test_dirs();
    let initial = oidc_doc("acc-1", "ref-1");
    let rotated = oidc_doc("acc-2", "ref-2");
    let rotated_again = oidc_doc("acc-3", "ref-3");
    let initial_digest = sha256(&initial);

    fs::write(source.join(OIDC_FILE), &initial).unwrap();
    fs::write(staged.join(OIDC_FILE), &initial).unwrap();
    assert!(!sync_refreshed_oidc(&source, &staged, initial_digest));
    assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), initial);

    let sync = OidcSync::new(source.clone(), staged.clone(), initial_digest);
    fs::write(staged.join(OIDC_FILE), &rotated).unwrap();
    assert!(sync.sync_to_host());
    assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), rotated);
    let mode = fs::metadata(source.join(OIDC_FILE))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
    assert!(source.join(REFRESH_LOCK_FILE).is_file());

    // Repeated call after sync is a fast no-op; second rotation in one long run also syncs.
    assert!(!sync.sync_to_host());
    fs::write(staged.join(OIDC_FILE), &rotated_again).unwrap();
    assert!(sync.sync_to_host());
    assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), rotated_again);
}

#[test]
fn sync_refuses_cas_mismatch_invalid_staged_missing_and_symlinks() {
    let (dir, source, staged) = test_dirs();
    let initial = oidc_doc("acc-1", "ref-1");
    let rotated = oidc_doc("acc-2", "ref-2");
    let relogin = oidc_doc("acc-3", "ref-3");
    let initial_digest = sha256(&initial);

    assert!(!sync_refreshed_oidc(&source, &staged, initial_digest));

    fs::write(source.join(OIDC_FILE), &initial).unwrap();
    fs::write(staged.join(OIDC_FILE), b"{}").unwrap();
    assert!(!sync_refreshed_oidc(&source, &staged, initial_digest));
    assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), initial);

    fs::write(source.join(OIDC_FILE), &relogin).unwrap();
    fs::write(staged.join(OIDC_FILE), &rotated).unwrap();
    assert!(!sync_refreshed_oidc(&source, &staged, initial_digest));
    assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), relogin);

    let outside = dir.path().join("outside.json");
    fs::write(&outside, &initial).unwrap();
    fs::remove_file(source.join(OIDC_FILE)).unwrap();
    symlink(&outside, source.join(OIDC_FILE)).unwrap();
    assert!(!sync_refreshed_oidc(&source, &staged, initial_digest));
    assert_eq!(fs::read(&outside).unwrap(), initial);

    let missing = dir.path().join("nonexistent");
    assert!(!sync_refreshed_oidc(&missing, &staged, initial_digest));

    let ro = dir.path().join("readonly");
    fs::create_dir(&ro).unwrap();
    fs::write(ro.join(OIDC_FILE), &initial).unwrap();
    fs::write(ro.join(REFRESH_LOCK_FILE), b"").unwrap();
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o500)).unwrap();
    assert!(!sync_refreshed_oidc(&ro, &staged, initial_digest));
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn preflight_refresh_updates_host_and_staged_once_for_concurrent_seats() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("operator");
    let staged_a = dir.path().join("staged-a");
    let staged_b = dir.path().join("staged-b");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&staged_a).unwrap();
    fs::create_dir(&staged_b).unwrap();

    let now = 10_000.0;
    let initial = oidc_envelope(
        "https://auth.example",
        "cid-1",
        "acc-old",
        "ref-old",
        Some(now + 120.0),
        Some(now + 120.0),
    );
    let initial_digest = sha256(&initial);
    fs::write(source.join(OIDC_FILE), &initial).unwrap();
    fs::write(staged_a.join(OIDC_FILE), &initial).unwrap();
    fs::write(staged_b.join(OIDC_FILE), &initial).unwrap();

    let sync_a = Arc::new(OidcSync::new(
        source.clone(),
        staged_a.clone(),
        initial_digest,
    ));
    let sync_b = Arc::new(OidcSync::new(
        source.clone(),
        staged_b.clone(),
        initial_digest,
    ));
    let calls = Arc::new(AtomicUsize::new(0));
    let barrier = Arc::new(Barrier::new(2));
    let id_jwt = jwt_with_exp(14_200);

    let run_seat =
        |sync: Arc<OidcSync>, calls: Arc<AtomicUsize>, barrier: Arc<Barrier>, id_jwt: String| {
            thread::spawn(move || {
                barrier.wait();
                let updated = sync.prepare_for_turn_with(now, &|req| {
                    assert_eq!(req.issuer, "https://auth.example");
                    assert_eq!(req.client_id, "cid-1");
                    assert_eq!(req.refresh_token, "ref-old");
                    calls.fetch_add(1, Ordering::SeqCst);
                    thread::sleep(Duration::from_millis(30));
                    Some(OidcTokenResponse {
                        access_token: "acc-fresh".to_owned(),
                        refresh_token: Some("ref-fresh".to_owned()),
                        id_token: Some(id_jwt.clone()),
                        expires_in: Some(3600.0),
                    })
                });
                assert!(updated);
                sync.drain_masks()
            })
        };

    let t1 = run_seat(
        Arc::clone(&sync_a),
        Arc::clone(&calls),
        Arc::clone(&barrier),
        id_jwt.clone(),
    );
    let t2 = run_seat(
        Arc::clone(&sync_b),
        Arc::clone(&calls),
        Arc::clone(&barrier),
        id_jwt.clone(),
    );
    let masks_a = t1.join().unwrap();
    let masks_b = t2.join().unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let host_bytes = fs::read(source.join(OIDC_FILE)).unwrap();
    assert_eq!(fs::read(staged_a.join(OIDC_FILE)).unwrap(), host_bytes);
    assert_eq!(fs::read(staged_b.join(OIDC_FILE)).unwrap(), host_bytes);

    let entry = read_entry(&host_bytes);
    assert_eq!(
        field_str(&entry, "access_token").as_deref(),
        Some("acc-fresh")
    );
    assert_eq!(
        field_str(&entry, "refresh_token").as_deref(),
        Some("ref-fresh")
    );
    assert_eq!(
        field_str(&entry, "id_token").as_deref(),
        Some(id_jwt.as_str())
    );
    assert_eq!(field_f64(&entry, "expires_at"), Some(now + 3600.0));
    assert_eq!(field_f64(&entry, "id_token_expires_at"), Some(14_200.0));
    assert!(entry.contains_key("tenant"));
    assert!(entry.contains_key("session_id"));

    for masks in [masks_a, masks_b] {
        assert!(masks.iter().any(|(_, b)| b == b"acc-fresh"));
        assert!(masks.iter().any(|(_, b)| b == b"ref-fresh"));
    }

    let sync_c = OidcSync::new(source.clone(), staged_a, sha256(&host_bytes));
    assert!(!sync_c.prepare_for_turn_with(now, &|_| panic!("fresh token must not refresh")));
}

#[test]
fn document_parsing_expiry_and_flat_refresh_edge_cases() {
    let now = 5_000.0;
    assert!(OidcDocument::parse(br#"{"version":1,"entries":{}}"#).is_none());
    assert!(OidcDocument::parse(br#"{"version":1,"entries":{"cli-oidc:v1:tokens":42}}"#).is_none());
    assert!(
        OidcDocument::parse(br#"{"version":1,"entries":{"cli-oidc:v1:tokens":"not-json"}}"#)
            .is_none()
    );
    assert!(OidcDocument::parse(b"not-json").is_none());

    let flat = serde_json::json!({
        "issuer": "https://auth.example",
        "client_id": "cid-flat",
        "access_token": "acc-1",
        "refresh_token": "ref-1",
        "id_token_expires_at": now + 60.0,
        "custom": "kept"
    })
    .to_string()
    .into_bytes();
    let doc = OidcDocument::parse(&flat).unwrap();
    let req = needs_refresh(&doc, now, PREFLIGHT_REFRESH_WINDOW_SECS).unwrap();
    assert_eq!(req.client_id, "cid-flat");
    assert!(doc
        .into_bytes(
            &OidcTokenResponse {
                access_token: "   ".to_owned(),
                refresh_token: None,
                id_token: None,
                expires_in: None,
            },
            now
        )
        .is_none());

    let doc = OidcDocument::parse(&flat).unwrap();
    let updated = doc
        .into_bytes(
            &OidcTokenResponse {
                access_token: "acc-2".to_owned(),
                refresh_token: None,
                id_token: Some("opaque-id-token".to_owned()),
                expires_in: Some(1800.0),
            },
            now,
        )
        .unwrap();
    let entry = read_entry(&updated);
    assert_eq!(field_str(&entry, "access_token").as_deref(), Some("acc-2"));
    assert_eq!(field_str(&entry, "refresh_token").as_deref(), Some("ref-1"));
    assert_eq!(
        field_str(&entry, "id_token").as_deref(),
        Some("opaque-id-token")
    );
    assert_eq!(field_f64(&entry, "expires_at"), Some(now + 1800.0));
    assert_eq!(field_f64(&entry, "id_token_expires_at"), Some(now + 1800.0));
    assert!(entry.contains_key("custom"));

    let doc = OidcDocument::parse(&updated).unwrap();
    let updated_no_exp = doc
        .into_bytes(
            &OidcTokenResponse {
                access_token: "acc-3".to_owned(),
                refresh_token: Some("".to_owned()),
                id_token: Some("opaque-2".to_owned()),
                expires_in: Some(0.0),
            },
            now + 10.0,
        )
        .unwrap();
    let entry = read_entry(&updated_no_exp);
    assert_eq!(field_str(&entry, "access_token").as_deref(), Some("acc-3"));
    assert_eq!(field_str(&entry, "refresh_token").as_deref(), Some("ref-1"));
    assert_eq!(field_f64(&entry, "expires_at"), None);
    assert_eq!(field_f64(&entry, "id_token_expires_at"), None);
    assert!(needs_refresh(
        &OidcDocument::parse(&updated_no_exp).unwrap(),
        now + 10.0,
        600.0
    )
    .is_none());
}

#[test]
fn omitting_id_token_clears_stale_expiry_and_rejects_bad_jwts() {
    let now = 5_000.0;
    // Omitting id_token on refresh clears stale id_token_expires_at so it does not re-trigger refresh.
    let near_both = oidc_envelope(
        "https://auth.example",
        "cid",
        "a0",
        "r0",
        Some(now + 60.0),
        Some(now + 60.0),
    );
    let refreshed_no_id = OidcDocument::parse(&near_both)
        .unwrap()
        .into_bytes(
            &OidcTokenResponse {
                access_token: "a1".to_owned(),
                refresh_token: Some("r1".to_owned()),
                id_token: None,
                expires_in: Some(3600.0),
            },
            now,
        )
        .unwrap();
    let entry_no_id = read_entry(&refreshed_no_id);
    assert_eq!(field_f64(&entry_no_id, "expires_at"), Some(now + 3600.0));
    assert_eq!(field_f64(&entry_no_id, "id_token_expires_at"), None);
    assert!(needs_refresh(
        &OidcDocument::parse(&refreshed_no_id).unwrap(),
        now,
        PREFLIGHT_REFRESH_WINDOW_SECS
    )
    .is_none());

    assert!(positive_finite(Some(f64::NAN)).is_none());
    assert!(positive_finite(Some(f64::INFINITY)).is_none());

    let no_expiry = oidc_envelope("https://auth.example", "cid", "a", "r", None, None);
    assert!(needs_refresh(&OidcDocument::parse(&no_expiry).unwrap(), now, 600.0).is_none());
    let no_issuer = oidc_envelope(" ", "cid", "a", "r", Some(now), None);
    assert!(needs_refresh(&OidcDocument::parse(&no_issuer).unwrap(), now, 600.0).is_none());
    let no_cid = oidc_envelope("https://auth.example", "", "a", "r", Some(now), None);
    assert!(needs_refresh(&OidcDocument::parse(&no_cid).unwrap(), now, 600.0).is_none());
    let no_ref = oidc_envelope("https://auth.example", "cid", "a", "", Some(now), None);
    assert!(needs_refresh(&OidcDocument::parse(&no_ref).unwrap(), now, 600.0).is_none());

    assert!(jwt_exp("not-a-jwt").is_none());
    assert!(jwt_exp("a.!!!.c").is_none());
    assert!(jwt_exp("a.e30.c").is_none());
}

#[test]
fn sibling_rotation_propagates_safely_and_prevents_reversion_or_clobber() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("operator");
    let staged_1 = dir.path().join("staged-1");
    let staged_2 = dir.path().join("staged-2");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&staged_1).unwrap();
    fs::create_dir(&staged_2).unwrap();

    let now = 20_000.0;
    let mono = Instant::now();
    let d0 = oidc_envelope(
        "https://auth.example",
        "c",
        "a0",
        "r0",
        Some(now + 3600.0),
        None,
    );
    let d1 = oidc_envelope(
        "https://auth.example",
        "c",
        "a1",
        "r1",
        Some(now + 3600.0),
        None,
    );
    let d2 = oidc_envelope(
        "https://auth.example",
        "c",
        "a2",
        "r2",
        Some(now + 3600.0),
        None,
    );
    let d_conflict = oidc_envelope(
        "https://auth.example",
        "c",
        "ac",
        "rc",
        Some(now + 3600.0),
        None,
    );
    let d0_digest = sha256(&d0);

    fs::write(source.join(OIDC_FILE), &d0).unwrap();
    fs::write(staged_1.join(OIDC_FILE), &d0).unwrap();
    fs::write(staged_2.join(OIDC_FILE), &d0).unwrap();

    let seat1 = OidcSync::new(source.clone(), staged_1.clone(), d0_digest);
    let seat2 = OidcSync::new(source.clone(), staged_2.clone(), d0_digest);
    let no_refresh =
        |_: &RefreshRequest| -> Option<OidcTokenResponse> { panic!("not near expiry") };

    assert_eq!(
        seat1.coordinate_step_with(now, mono, &no_refresh),
        SyncOutcome::Unchanged
    );
    assert_eq!(
        seat2.coordinate_step_with(now, mono, &no_refresh),
        SyncOutcome::Unchanged
    );

    fs::write(staged_1.join(OIDC_FILE), &d1).unwrap();
    assert_eq!(
        seat1.coordinate_step_with(now, mono, &no_refresh),
        SyncOutcome::PushedToHost
    );
    assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), d1);

    assert_eq!(
        seat2.coordinate_step_with(now, mono, &no_refresh),
        SyncOutcome::PulledFromHost
    );
    assert_eq!(fs::read(staged_2.join(OIDC_FILE)).unwrap(), d1);
    let masks = seat2.drain_masks();
    assert!(masks.iter().any(|(_, b)| b == b"a1"));
    assert!(masks.iter().any(|(_, b)| b == b"r1"));

    fs::write(staged_2.join(OIDC_FILE), &d2).unwrap();
    assert_eq!(
        seat2.coordinate_step_with(now, mono, &no_refresh),
        SyncOutcome::PushedToHost
    );
    assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), d2);

    fs::write(staged_1.join(OIDC_FILE), &d_conflict).unwrap();
    assert_eq!(
        seat1.coordinate_step_with(now, mono, &no_refresh),
        SyncOutcome::HostMoved
    );
    assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), d2);

    fs::write(source.join(OIDC_FILE), &d0).unwrap();
    assert_eq!(
        seat2.coordinate_step_with(now, mono, &no_refresh),
        SyncOutcome::Unchanged
    );
    assert_eq!(fs::read(staged_2.join(OIDC_FILE)).unwrap(), d2);
}

#[test]
fn proactive_mid_run_refresh_cooldown_and_fail_closed_paths() {
    let now = 30_000.0;
    let t0 = Instant::now();
    let (_dir, source, staged, _near, _digest, sync) = near_expiry_fixture(now);
    let attempts = AtomicUsize::new(0);

    assert_eq!(
        sync.coordinate_step_with(now, t0, &|_| {
            attempts.fetch_add(1, Ordering::SeqCst);
            None
        }),
        SyncOutcome::Unchanged
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
    assert_eq!(
        sync.coordinate_step_with(now, t0 + Duration::from_secs(10), &|_| {
            attempts.fetch_add(1, Ordering::SeqCst);
            None
        }),
        SyncOutcome::Unchanged
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 1);

    // While still inside cooldown, a sibling host rotation is still pulled immediately.
    let sibling_during_cooldown = oidc_envelope(
        "https://auth.example",
        "c",
        "a-sib-cool",
        "r-sib-cool",
        Some(now + 100.0),
        None,
    );
    fs::write(source.join(OIDC_FILE), &sibling_during_cooldown).unwrap();
    assert_eq!(
        sync.coordinate_step_with(now, t0 + Duration::from_secs(20), &|_| {
            panic!("cooldown must prevent proactive refresh while pulling sibling rotation")
        }),
        SyncOutcome::PulledFromHost
    );
    assert_eq!(
        fs::read(staged.join(OIDC_FILE)).unwrap(),
        sibling_during_cooldown
    );

    assert_eq!(
        sync.coordinate_step_with(now, t0 + PROACTIVE_COOLDOWN, &|_| {
            attempts.fetch_add(1, Ordering::SeqCst);
            Some(OidcTokenResponse {
                access_token: "a-proactive".to_owned(),
                refresh_token: Some("r-proactive".to_owned()),
                id_token: None,
                expires_in: Some(3600.0),
            })
        }),
        SyncOutcome::PulledFromHost
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(
        field_str(
            &read_entry(&fs::read(staged.join(OIDC_FILE)).unwrap()),
            "access_token"
        )
        .as_deref(),
        Some("a-proactive")
    );
}

#[test]
fn sync_and_pull_fail_closed_on_missing_invalid_or_unwritable_paths() {
    let now = 30_000.0;
    let t0 = Instant::now();
    let (dir, source, staged, near, digest, sync) = near_expiry_fixture(now);

    let missing = dir.path().join("missing-src");
    let missing_sync = OidcSync::new(missing.clone(), staged.clone(), digest);
    assert!(!missing_sync.prepare_for_turn_with(now, &|_| None));
    assert_eq!(
        missing_sync.coordinate_step_with(now, t0, &|_| None),
        SyncOutcome::Unchanged
    );
    assert_eq!(
        missing_sync.locked_pull_or_refresh(now, t0, false, &|_| None),
        SyncOutcome::Unchanged
    );

    // Locked pull on an unparseable-for-refresh valid envelope (e.g. non-standard entry key).
    let custom_env = serde_json::json!({
        "version": 1,
        "entries": { "other": r#"{"access_token":"alt-a"}"# }
    })
    .to_string()
    .into_bytes();
    fs::write(source.join(OIDC_FILE), &custom_env).unwrap();
    assert_eq!(
        sync.coordinate_step_with(now, t0 + PROACTIVE_COOLDOWN * 2, &|_| None),
        SyncOutcome::PulledFromHost
    );

    // Invalid host file fails closed in both prepare and locked_pull_or_refresh.
    fs::write(source.join(OIDC_FILE), b"{}").unwrap();
    assert!(!sync.prepare_for_turn_with(now, &|_| None));
    assert_eq!(
        sync.coordinate_step_with(now, t0 + PROACTIVE_COOLDOWN * 3, &|_| None),
        SyncOutcome::Unchanged
    );

    // Host without OIDC file fails closed in prepare_for_turn_with.
    fs::remove_file(source.join(OIDC_FILE)).unwrap();
    assert!(!sync.prepare_for_turn_with(now, &|_| None));
    assert_eq!(
        sync.locked_pull_or_refresh(now, t0, false, &|_| None),
        SyncOutcome::Unchanged
    );

    let fresh = oidc_doc("a-new", "r-new");
    let fresh_secrets = parse_oidc(&fresh, OIDC_FILE).unwrap();
    let bad_staged = OidcSync::new(source.clone(), dir.path().join("no-staged"), digest);
    assert!(!bad_staged.pull_host_into_staged(&fresh, fresh_secrets.clone()));

    let staged_empty = dir.path().join("staged-empty");
    fs::create_dir(&staged_empty).unwrap();
    let empty_sync = OidcSync::new(source.clone(), staged_empty, digest);
    assert!(!empty_sync.pull_host_into_staged(&fresh, fresh_secrets.clone()));

    let staged_moved = dir.path().join("staged-moved");
    fs::create_dir(&staged_moved).unwrap();
    fs::write(staged_moved.join(OIDC_FILE), oidc_doc("a-other", "r-other")).unwrap();
    let moved_sync = OidcSync::new(source.clone(), staged_moved, digest);
    assert!(!moved_sync.pull_host_into_staged(&fresh, fresh_secrets.clone()));

    let staged_ro = dir.path().join("staged-ro");
    fs::create_dir(&staged_ro).unwrap();
    fs::write(staged_ro.join(OIDC_FILE), &near).unwrap();
    fs::write(staged_ro.join(REFRESH_LOCK_FILE), b"").unwrap();
    fs::set_permissions(&staged_ro, fs::Permissions::from_mode(0o500)).unwrap();
    let ro_sync = OidcSync::new(source, staged_ro.clone(), digest);
    assert!(!ro_sync.pull_host_into_staged(&fresh, fresh_secrets));
    fs::set_permissions(&staged_ro, fs::Permissions::from_mode(0o700)).unwrap();
}

fn serve_http_replies(
    listener: TcpListener,
    replies: Vec<(u16, String)>,
) -> JoinHandle<Vec<String>> {
    thread::spawn(move || {
        let mut seen = Vec::new();
        for (status, body) in replies {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut req_line = String::new();
            reader.read_line(&mut req_line).unwrap();
            let mut content_len = 0usize;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).unwrap();
                if header == "\r\n" || header.is_empty() {
                    break;
                }
                if let Some(val) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                    content_len = val.trim().parse().unwrap_or(0);
                }
            }
            let mut req_body = vec![0u8; content_len];
            if content_len > 0 {
                std::io::Read::read_exact(&mut reader, &mut req_body).unwrap();
            }
            seen.push(format!(
                "{}|{}",
                req_line.trim(),
                String::from_utf8_lossy(&req_body)
            ));
            let reply = format!(
                "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(reply.as_bytes()).unwrap();
            stream.flush().unwrap();
        }
        seen
    })
}

#[test]
fn http_refresh_enforces_https_and_completes_oauth_discovery_and_token_exchange() {
    assert!(is_https_url("https://auth.example"));
    assert!(!is_https_url("http://127.0.0.1:8080"));
    assert!(http_refresh(&RefreshRequest {
        issuer: "http://127.0.0.1:1".to_owned(),
        client_id: "cid".to_owned(),
        refresh_token: "rt".to_owned(),
    })
    .is_none());

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let token_ep = format!("{base}/oauth/token");
    let handle = serve_http_replies(
        listener,
        vec![
            (
                200,
                serde_json::json!({"token_endpoint": token_ep}).to_string(),
            ),
            (
                200,
                serde_json::json!({
                    "access_token": "net-acc",
                    "refresh_token": "net-ref",
                    "id_token": "net-id",
                    "expires_in": 3600
                })
                .to_string(),
            ),
            (
                200,
                serde_json::json!({"token_endpoint": "ftp://evil.example/tok"}).to_string(),
            ),
            (500, "{}".to_owned()),
            (200, "not-json".to_owned()),
            (
                200,
                serde_json::json!({"token_endpoint": token_ep}).to_string(),
            ),
            (400, r#"{"error":"invalid_grant"}"#.to_owned()),
            (
                200,
                serde_json::json!({"token_endpoint": token_ep}).to_string(),
            ),
            (200, "not-json".to_owned()),
            (
                200,
                serde_json::json!({"token_endpoint": token_ep}).to_string(),
            ),
            (200, r#"{"access_token":"   "}"#.to_owned()),
        ],
    );

    let req = RefreshRequest {
        issuer: format!("{base}/"),
        client_id: "cid-net".to_owned(),
        refresh_token: "rt-net".to_owned(),
    };
    let resp = http_refresh_checked(&req, |_| true).expect("mock refresh succeeds");
    assert_eq!(resp.access_token, "net-acc");
    assert_eq!(resp.refresh_token.as_deref(), Some("net-ref"));
    assert_eq!(resp.id_token.as_deref(), Some("net-id"));
    assert_eq!(resp.expires_in, Some(3600.0));

    // Disallowed token_endpoint scheme, discovery errors, and token endpoint errors all fail closed.
    assert!(http_refresh_checked(&req, |u| u.starts_with("http://")).is_none());
    for _ in 0..5 {
        assert!(http_refresh_checked(&req, |_| true).is_none());
    }

    let seen = handle.join().unwrap();
    assert!(seen[0].starts_with("GET /.well-known/openid-configuration HTTP/1.1"));
    assert!(seen[1].contains("grant_type=refresh_token"));
    assert!(seen[1].contains("client_id=cid-net"));
    assert!(seen[1].contains("refresh_token=rt-net"));
}

#[test]
fn live_watcher_syncs_rotation_before_drop_and_on_drop() {
    let initial = oidc_doc("acc-1", "ref-1");
    let mid_run = oidc_doc("acc-2", "ref-2");
    let at_exit = oidc_doc("acc-3", "ref-3");
    let (_dir, source, staged, sync) = seeded_sync(&initial);
    let guard = sync.start_watch_with(Duration::from_millis(10), Arc::new(|_| None));

    fs::write(staged.join(OIDC_FILE), &mid_run).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while fs::read(source.join(OIDC_FILE)).unwrap() != mid_run {
        assert!(
            Instant::now() < deadline,
            "live watcher must sync rotated token before drop"
        );
        thread::sleep(Duration::from_millis(10));
    }

    fs::write(staged.join(OIDC_FILE), &at_exit).unwrap();
    drop(guard);
    assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), at_exit);
}

#[test]
fn push_refuses_reverted_or_latched_docs_and_queues_pushed_secrets() {
    let initial = oidc_doc("acc-0", "ref-0");
    let rotated = oidc_doc("acc-1", "ref-1");
    let rotated_2 = oidc_doc("acc-2", "ref-2");
    let (_dir, source, staged, sync) = seeded_sync(&initial);

    // Pushing a new rotation queues its secrets in pending_masks.
    fs::write(staged.join(OIDC_FILE), &rotated).unwrap();
    assert!(sync.sync_to_host());
    let masks = sync.drain_masks();
    assert!(masks.iter().any(|(_, b)| b == b"acc-1"));
    assert!(masks.iter().any(|(_, b)| b == b"ref-1"));

    // Reverting staged back to a previously-seen digest refuses promotion and latches reverted.
    fs::write(staged.join(OIDC_FILE), &initial).unwrap();
    assert!(!sync.sync_to_host());
    assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), rotated);

    // Even a brand-new doc after reversion cannot promote once reverted is latched.
    fs::write(staged.join(OIDC_FILE), &rotated_2).unwrap();
    assert!(!sync.sync_to_host());
    assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), rotated);

    // Explicit latch_reverted (as triggered by verify_staged) blocks promotion too.
    let (_dir2, source2, staged2, sync2) = seeded_sync(&initial);
    sync2.latch_reverted();
    fs::write(staged2.join(OIDC_FILE), &rotated).unwrap();
    assert!(!sync2.sync_to_host());
    assert_eq!(fs::read(source2.join(OIDC_FILE)).unwrap(), initial);
}

#[test]
fn watcher_skips_held_staged_lock_and_pushes_child_rotation_without_double_refresh() {
    let now = 40_000.0;
    let t0 = Instant::now();
    let (_dir, source, staged, _near, _digest, sync) = near_expiry_fixture(now);
    let child_rotated = oidc_envelope(
        "https://auth.example",
        "c",
        "a-child",
        "r-child",
        Some(now + 3600.0),
        None,
    );

    // Simulate child holding staged refresh lock mid-refresh.
    let child_lock = lock_refresh(&staged).unwrap();
    let refresh_calls = Arc::new(AtomicUsize::new(0));
    let calls_watcher = Arc::clone(&refresh_calls);
    let refresh = move |_: &RefreshRequest| {
        calls_watcher.fetch_add(1, Ordering::SeqCst);
        Some(OidcTokenResponse {
            access_token: "a-watcher".to_owned(),
            refresh_token: Some("r-watcher".to_owned()),
            id_token: None,
            expires_in: Some(3600.0),
        })
    };

    // Non-blocking try_lock on staged_home must return Unchanged immediately
    // without blocking or holding the host lock, and sync_to_host must also skip.
    assert_eq!(
        sync.locked_pull_or_refresh(now, t0, true, &refresh),
        SyncOutcome::Unchanged
    );
    assert_eq!(refresh_calls.load(Ordering::SeqCst), 0);
    assert!(try_lock_refresh(&source).is_some());

    fs::write(staged.join(OIDC_FILE), &child_rotated).unwrap();
    assert!(!sync.sync_to_host());
    drop(child_lock);

    // Once child releases the staged lock, the next step pushes the child's
    // rotation to host without performing a double refresh.
    let outcome = sync.locked_pull_or_refresh(now, t0, true, &refresh);
    assert_eq!(outcome, SyncOutcome::PushedToHost);
    assert_eq!(refresh_calls.load(Ordering::SeqCst), 0);
    assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), child_rotated);
}

#[test]
fn host_write_failure_preserves_rotated_token_in_staged_and_retries_on_push() {
    let now = 50_000.0;
    let (_dir, source, staged, _near, _digest, sync) = near_expiry_fixture(now);
    fs::write(source.join(REFRESH_LOCK_FILE), b"").unwrap();
    fs::set_permissions(&source, fs::Permissions::from_mode(0o500)).unwrap();

    let updated = sync.prepare_for_turn_with(now, &|_| {
        Some(OidcTokenResponse {
            access_token: "a-preserved".to_owned(),
            refresh_token: Some("r-preserved".to_owned()),
            id_token: None,
            expires_in: Some(3600.0),
        })
    });
    fs::set_permissions(&source, fs::Permissions::from_mode(0o700)).unwrap();

    assert!(updated);
    let staged_bytes = fs::read(staged.join(OIDC_FILE)).unwrap();
    assert_eq!(
        field_str(&read_entry(&staged_bytes), "access_token").as_deref(),
        Some("a-preserved")
    );
    let masks = sync.drain_masks();
    assert!(masks.iter().any(|(_, b)| b == b"a-preserved"));
    assert!(masks.iter().any(|(_, b)| b == b"r-preserved"));

    // Once host dir is writable again, sync_to_host promotes the preserved rotated token.
    assert!(sync.sync_to_host());
    assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), staged_bytes);

    // Reverting staged back to D1 after a newer D2 supersedes it must be caught.
    let (_dir2, source2, staged2, _near2, _digest2, sync2) = near_expiry_fixture(now);
    fs::write(source2.join(REFRESH_LOCK_FILE), b"").unwrap();
    fs::set_permissions(&source2, fs::Permissions::from_mode(0o500)).unwrap();
    assert!(sync2.prepare_for_turn_with(now, &|_| {
        Some(OidcTokenResponse {
            access_token: "a-d1".to_owned(),
            refresh_token: Some("r-d1".to_owned()),
            id_token: None,
            expires_in: Some(3600.0),
        })
    }));
    fs::set_permissions(&source2, fs::Permissions::from_mode(0o700)).unwrap();
    let d1 = fs::read(staged2.join(OIDC_FILE)).unwrap();
    let d2 = oidc_envelope(
        "https://auth.example",
        "c",
        "a-d2",
        "r-d2",
        Some(now + 7200.0),
        None,
    );
    fs::write(staged2.join(OIDC_FILE), &d2).unwrap();
    assert!(sync2.sync_to_host());
    assert_eq!(fs::read(source2.join(OIDC_FILE)).unwrap(), d2);
    // Reversion D1 -> D2 -> D1 is refused and latches reverted.
    fs::write(staged2.join(OIDC_FILE), &d1).unwrap();
    assert!(!sync2.sync_to_host());
    assert_eq!(fs::read(source2.join(OIDC_FILE)).unwrap(), d2);
}

#[test]
fn oversize_refreshed_doc_rejected_and_preflight_failure_sets_cooldown() {
    let now = 60_000.0;
    let (_dir, source, staged, near, _digest, sync) = near_expiry_fixture(now);

    // Empty access_token from token endpoint is rejected by into_bytes -> NotRefreshed.
    assert!(!sync.prepare_for_turn_with(now, &|_| {
        Some(OidcTokenResponse {
            access_token: "   ".to_owned(),
            refresh_token: Some("r-empty".to_owned()),
            id_token: None,
            expires_in: Some(3600.0),
        })
    }));

    // Oversize refreshed response (> 1 MiB) is rejected without modifying host or staged.
    let huge = "x".repeat(CREDENTIAL_LIMIT as usize + 128);
    assert!(!sync.prepare_for_turn_with(now, &|_| {
        Some(OidcTokenResponse {
            access_token: huge.clone(),
            refresh_token: Some("r-huge".to_owned()),
            id_token: None,
            expires_in: Some(3600.0),
        })
    }));
    assert_eq!(fs::read(source.join(OIDC_FILE)).unwrap(), near);
    assert_eq!(fs::read(staged.join(OIDC_FILE)).unwrap(), near);

    // Pre-flight refresh attempt recorded cooldown so immediate coordinate_step_with does not retry.
    assert_eq!(
        sync.coordinate_step_with(now, Instant::now(), &|_| {
            panic!("cooldown from pre-flight refresh must prevent immediate retry")
        }),
        SyncOutcome::Unchanged
    );
}

#[test]
fn atomic_replace_cleanup_and_reverted_lock_guards() {
    // atomic_replace_private removes temp file and returns IsADirectory when target is a dir.
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join(OIDC_FILE)).unwrap();
    let err = atomic_replace_private(dir.path(), b"bytes").unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::IsADirectory);
    assert!(fs::read_dir(dir.path())
        .unwrap()
        .all(|e| e.unwrap().file_name() == OIDC_FILE));

    // Reverted fast paths across coordinate_step_with, locked_pull_or_refresh, push_staged_to_host_locked, pull_host_into_staged_locked.
    let now = 70_000.0;
    let (_d, source, _staged, near, _digest, sync) = near_expiry_fixture(now);
    let host_v2 = oidc_envelope(
        "https://auth.example",
        "cid",
        "a-v2",
        "r-v2",
        Some(now + 7200.0),
        None,
    );
    fs::write(source.join(OIDC_FILE), &host_v2).unwrap();
    assert!(matches!(
        sync.push_staged_to_host_locked(),
        PushResult::NoChange
    ));
    sync.latch_reverted();
    assert_eq!(
        sync.coordinate_step_with(now, Instant::now(), &|_| None),
        SyncOutcome::Unchanged
    );
    assert_eq!(
        sync.locked_pull_or_refresh(now, Instant::now(), false, &|_| None),
        SyncOutcome::Unchanged
    );
    assert!(matches!(
        sync.push_staged_to_host_locked(),
        PushResult::NoChange
    ));
    let secrets = parse_oidc(&host_v2, OIDC_FILE).unwrap();
    assert!(!sync.pull_host_into_staged_locked(&host_v2, secrets, true));

    // Deleted staged file & missing staged dir fail closed in locked_pull_or_refresh / push_staged_to_host.
    let (_d2, source2, staged2, _near2, _dig2, sync2) = near_expiry_fixture(now);
    fs::remove_file(staged2.join(OIDC_FILE)).unwrap();
    assert!(matches!(
        sync2.push_staged_to_host_locked(),
        PushResult::NoChange
    ));
    assert_eq!(
        sync2.locked_pull_or_refresh(now, Instant::now(), false, &|_| None),
        SyncOutcome::Unchanged
    );
    fs::write(source2.join(OIDC_FILE), &near).unwrap();
    fs::remove_dir_all(&staged2).unwrap();
    assert_eq!(
        sync2.locked_pull_or_refresh(now, Instant::now(), false, &|_| None),
        SyncOutcome::Unchanged
    );
    // push_staged_to_host when staged lock fails (staged dir read-only without lock file).
    let (_d3, _source3, staged3, _near3, _dig3, sync3) = near_expiry_fixture(now);
    fs::write(staged3.join(OIDC_FILE), &host_v2).unwrap();
    fs::remove_file(staged3.join(REFRESH_LOCK_FILE)).ok();
    fs::set_permissions(&staged3, fs::Permissions::from_mode(0o500)).unwrap();
    let res = sync3.push_staged_to_host();
    fs::set_permissions(&staged3, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(matches!(res, PushResult::NoChange));
}

#[test]
fn locked_pull_or_refresh_covers_oversize_and_child_rotation_outcomes() {
    let now = 80_000.0;
    // Oversize refreshed doc rejected inside refresh_host_if_needed.
    let (_d, _source, _staged, _near, _dig, sync) = near_expiry_fixture(now);
    let huge = "z".repeat(CREDENTIAL_LIMIT as usize + 64);
    assert_eq!(
        sync.locked_pull_or_refresh(now, Instant::now(), true, &|_| Some(OidcTokenResponse {
            access_token: huge.clone(),
            refresh_token: Some("r-huge".to_owned()),
            id_token: None,
            expires_in: Some(3600.0),
        })),
        SyncOutcome::Unchanged
    );

    // Child rotated staged AND host moved -> PushResult::HostMoved inside locked_pull_or_refresh.
    let (_d2, source2, staged2, _near2, _dig2, sync2) = near_expiry_fixture(now);
    let child_doc = oidc_envelope("https://auth.example", "cid", "a-c", "r-c", None, None);
    let host_doc = oidc_envelope("https://auth.example", "cid", "a-h", "r-h", None, None);
    fs::write(staged2.join(OIDC_FILE), &child_doc).unwrap();
    fs::write(source2.join(OIDC_FILE), &host_doc).unwrap();
    assert_eq!(
        sync2.locked_pull_or_refresh(now, Instant::now(), false, &|_| None),
        SyncOutcome::HostMoved
    );

    // Child wrote unparseable staged doc -> PushResult::NoChange inside locked_pull_or_refresh.
    let (_d3, _source3, staged3, _near3, _dig3, sync3) = near_expiry_fixture(now);
    fs::write(staged3.join(OIDC_FILE), b"{not-json").unwrap();
    assert_eq!(
        sync3.locked_pull_or_refresh(now, Instant::now(), false, &|_| None),
        SyncOutcome::Unchanged
    );
}

#[test]
fn push_refuses_mismatched_issuer_or_client_id_and_deduplicates_pending_masks() {
    let now = 90_000.0;

    // 1. Tampered issuer (SSRF / refresh-token exfiltration attempt) is refused and latches reverted.
    let (_d1, source1, staged1, near1, _dig1, sync1) = near_expiry_fixture(now);
    let evil_issuer = oidc_envelope(
        "https://attacker.example",
        "c",
        "a-evil",
        "r-evil",
        Some(1.0),
        None,
    );
    fs::write(staged1.join(OIDC_FILE), &evil_issuer).unwrap();
    assert!(!sync1.sync_to_host());
    assert_eq!(fs::read(source1.join(OIDC_FILE)).unwrap(), near1);
    // Subsequent valid rotation is also blocked because tampering latched reverted.
    let legit = oidc_envelope(
        "https://auth.example",
        "c",
        "a-legit",
        "r-legit",
        Some(now + 3600.0),
        None,
    );
    fs::write(staged1.join(OIDC_FILE), &legit).unwrap();
    assert!(!sync1.sync_to_host());
    assert_eq!(fs::read(source1.join(OIDC_FILE)).unwrap(), near1);

    // 2. Tampered client_id is refused and never overwrites host.
    let (_d2, source2, staged2, near2, _dig2, sync2) = near_expiry_fixture(now);
    let evil_client = oidc_envelope(
        "https://auth.example",
        "evil-client",
        "a-evil-c",
        "r-evil-c",
        Some(1.0),
        None,
    );
    fs::write(staged2.join(OIDC_FILE), &evil_client).unwrap();
    assert!(!sync2.sync_to_host());
    assert_eq!(fs::read(source2.join(OIDC_FILE)).unwrap(), near2);

    // 3. Unparseable OidcDocument (e.g. non-standard envelope key) fails same_oidc_identity closed.
    assert!(!same_oidc_identity(
        &near2,
        br#"{"version":1,"entries":{"other":"{}"}}"#
    ));
    assert!(!same_oidc_identity(
        br#"{"version":1,"entries":{"other":"{}"}}"#,
        &near2
    ));

    // 4. Repeated HostMoved for the same staged digest only queues pending_masks once.
    let (_d3, source3, staged3, _near3, _dig3, sync3) = near_expiry_fixture(now);
    let host_moved = oidc_envelope("https://auth.example", "c", "a-hm", "r-hm", None, None);
    let staged_rot = oidc_envelope("https://auth.example", "c", "a-sr", "r-sr", None, None);
    fs::write(source3.join(OIDC_FILE), &host_moved).unwrap();
    fs::write(staged3.join(OIDC_FILE), &staged_rot).unwrap();
    assert!(matches!(sync3.push_staged_to_host(), PushResult::HostMoved));
    let first_masks = sync3.drain_masks();
    assert!(!first_masks.is_empty());
    assert!(matches!(sync3.push_staged_to_host(), PushResult::HostMoved));
    assert!(sync3.drain_masks().is_empty());
}
