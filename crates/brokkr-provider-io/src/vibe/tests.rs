use super::*;
use std::cell::RefCell;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::os::unix::fs::symlink;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Barrier;

fn oidc_doc(access: &str, refresh: &str) -> Vec<u8> {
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

#[derive(Default)]
struct Masks(RefCell<Vec<(String, Vec<u8>)>>);

impl Masks {
    fn prepare(&self, source: &Path, home: &Path) -> Result<Arc<OidcSync>, stage::Error> {
        prepare(source, home, &|key, bytes| {
            self.0.borrow_mut().push((key.to_owned(), bytes))
        })
    }

    fn assert_masked(&self, token: &str) {
        assert!(self
            .0
            .borrow()
            .iter()
            .any(|(key, value)| key == "VIBE_OIDC_TOKEN" && value == token.as_bytes()));
    }
}

fn assert_refused_and_masked(source: &Path, staged: &Path, document: &str) {
    fs::write(source.join(OIDC_FILE), document).unwrap();
    let masks = Masks::default();
    assert!(matches!(
        masks.prepare(source, staged),
        Err(stage::Error::CredentialEmpty(OIDC_FILE))
    ));
    assert!(!staged.join(OIDC_FILE).exists());
    masks.assert_masked("private");
}

fn seat(source: &Path, staged: &Path) -> (Arc<OidcSync>, Masks) {
    let masks = Masks::default();
    let sync = masks.prepare(source, staged).unwrap();
    (sync, masks)
}

impl OidcSync {
    fn drain_masks(&self) -> Vec<SecretMask> {
        std::mem::take(&mut self.state.lock().unwrap().pending_masks)
    }

    fn latch(&self, error: StagedRefreshError) {
        self.state.lock().unwrap().violation.get_or_insert(error);
    }

    fn watch_step(
        &self,
        now: f64,
        send: &dyn Fn(&RefreshRequest) -> Option<OidcTokenResponse>,
    ) -> Option<()> {
        self.coordinate(|| now, |_| Some(send))
    }
}

const NOW: f64 = 10_000.0;

fn near_expiry_fixture() -> (tempfile::TempDir, PathBuf, PathBuf, Arc<OidcSync>) {
    let (dir, source, staged) = test_dirs();
    let near = oidc_envelope(
        "https://auth.example",
        "cid",
        "a0",
        "r0",
        Some(NOW + 100.0),
        None,
    );
    fs::write(source.join(OIDC_FILE), near).unwrap();
    let (sync, _) = seat(&source, &staged);
    (dir, source, staged, sync)
}

fn response(index: usize, ttl: f64) -> OidcTokenResponse {
    OidcTokenResponse {
        access_token: format!("a{index}"),
        refresh_token: Some(format!("r{index}")),
        id_token: Some(jwt_with_exp(NOW as u64 + 550)),
        expires_in: Some(ttl),
    }
}

fn assert_seat(staged: &Path, access: &str) {
    let path = staged.join(OIDC_FILE);
    let bytes = fs::read(&path).unwrap();
    let entry = read_entry(&bytes);
    assert_eq!(field_str(&entry, "access_token").as_deref(), Some(access));
    assert!(!entry.contains_key("refresh_token"));
    assert_eq!(field_str(&entry, "session_id").as_deref(), Some("sess-1"));
    assert_eq!(entry["tenant"].get(), r#"{"id":"ten-1"}"#);
    assert_eq!(
        fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

fn read_entry(bytes: &[u8]) -> RawObject {
    match OidcDocument::parse(bytes).expect("valid oidc doc") {
        OidcDocument::Envelope { entry, .. } | OidcDocument::Flat(entry) => entry,
    }
}

#[test]
fn preflight_refresh_updates_host_and_staged_once_for_concurrent_seats() {
    const LANES: usize = 12;
    let (dir, source, staged, _) = near_expiry_fixture();
    let mut expected = read_entry(&fs::read(source.join(OIDC_FILE)).unwrap());
    expected.remove("refresh_token");
    let projected = fs::read(staged.join(OIDC_FILE)).unwrap();
    let outer: serde_json::Value = serde_json::from_slice(&projected).unwrap();
    assert_eq!(outer["version"], 1);
    assert_eq!(
        outer["entries"][CLI_OIDC_KEY],
        serde_json::to_string(&expected).unwrap()
    );
    let calls = AtomicUsize::new(0);
    let ready = Barrier::new(LANES);
    let exchange = |req: &RefreshRequest| {
        let n = calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(req.refresh_token, format!("r{n}"));
        assert_eq!(req.issuer, "https://auth.example");
        assert_eq!(req.client_id, "cid");
        Some(response(n + 1, 3600.0))
    };
    thread::scope(|scope| {
        for lane in 0..LANES {
            let home = dir.path().join(format!("seat-{lane}"));
            fs::create_dir(&home).unwrap();
            let host = &source;
            let barrier = &ready;
            let refresh = &exchange;
            scope.spawn(move || {
                let (sync, masks) = seat(host, &home);
                barrier.wait();
                assert_seat(&home, "a0");
                sync.watch_step(NOW, refresh);
                for (key, value) in sync.drain_masks() {
                    masks.0.borrow_mut().push((key.to_owned(), value));
                }
                assert_seat(&home, "a1");
                for token in ["a0", "r0", "a1", "r1", &jwt_with_exp(10_550)] {
                    masks.assert_masked(token);
                }
                // Even after the ID token and cooldown expire, no redemption.
                for seconds in [60., 551., 1200., 3299.] {
                    assert_eq!(
                        sync.watch_step(NOW + seconds, &|_| panic!("early exchange")),
                        None
                    );
                }
            });
        }
    });
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let path = source.join(OIDC_FILE);
    let entry = read_entry(&fs::read(&path).unwrap());
    assert_eq!(field_str(&entry, "refresh_token").as_deref(), Some("r1"));
    assert_eq!(field_f64(&entry, "expires_at"), Some(NOW + 3600.0));
    assert_eq!(field_f64(&entry, "id_token_expires_at"), Some(10_550.0));
    assert_eq!(
        fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn short_lifetimes_share_a_window_across_new_and_running_lanes() {
    let (dir, source, staged, first) = near_expiry_fixture();
    let refresh = |req: &RefreshRequest| {
        assert_eq!(req.refresh_token, "r0");
        Some(response(1, 240.0))
    };
    assert_eq!(first.watch_step(NOW, &refresh), Some(()));
    let other = dir.path().join("late");
    fs::create_dir(&other).unwrap();
    let (late, _) = seat(&source, &other);
    let forbidden = |_: &RefreshRequest| panic!("duplicate or early redemption");
    for at in [0., 60., 191.] {
        assert_eq!(late.watch_step(NOW + at, &forbidden), None);
    }
    assert_eq!(
        first.watch_step(NOW + 192., &|req| {
            assert_eq!(req.refresh_token, "r1");
            Some(response(2, 20.0))
        }),
        Some(())
    );
    assert_eq!(late.watch_step(NOW + 193., &forbidden), Some(()));
    assert_eq!(late.watch_step(NOW + 216., &forbidden), None);
    for home in [&staged, &other] {
        assert_seat(home, "a2");
    }
    assert_eq!(
        late.watch_step(NOW + 252., &|req| {
            assert_eq!(req.refresh_token, "r2");
            Some(response(3, 3600.0))
        }),
        Some(())
    );
    assert_seat(&other, "a3");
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
        "expires_at": now + 60.0,
        "custom": "kept"
    })
    .to_string()
    .into_bytes();
    for raw in [
        r#"{"access_token":"a","refresh_token":null}"#,
        r#"{"access_token":"a","refresh_token":""}"#,
    ] {
        let (preview, refresh) = stage::inspect_oidc(raw.as_bytes());
        assert!(preview.error.is_none());
        assert!(refresh.is_empty());
        assert!(matches!(
            stage::read_oidc_secrets(raw.as_bytes()),
            StagedRead::Invalid { .. }
        ));
    }
    let (_dir, source, home) = test_dirs();
    fs::write(source.join(OIDC_FILE), &flat).unwrap();
    let (sync, _) = seat(&source, &home);
    let bytes = fs::read(home.join(OIDC_FILE)).unwrap();
    assert_eq!(sync.observe_staged(), Some(sha256(&bytes)));
    let mut expected: serde_json::Value = serde_json::from_slice(&flat).unwrap();
    expected.as_object_mut().unwrap().remove("refresh_token");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
        expected
    );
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

    for raw in [
        r#"{"id_token_expires_at":123}"#,
        r#"{"expires_at":-1}"#,
        r#"{"expires_at":"bad","id_token_expires_at":123}"#,
    ] {
        assert_eq!(effective_expiry(&read_entry(raw.as_bytes())), None);
    }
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
    let (_dir, source, staged, sync) = near_expiry_fixture();
    let host = source.join(OIDC_FILE);
    let original = fs::read(&host).unwrap();
    let setup = oidc_doc("setup-access", "setup-refresh");
    assert_eq!(
        sync.watch_step(NOW, &|_| {
            fs::write(&host, &setup).unwrap();
            Some(response(1, 3600.0))
        }),
        None
    );
    assert_eq!(fs::read(&host).unwrap(), setup);
    assert_seat(&staged, "a0");
    assert!(sync.drain_masks().iter().any(|(_, b)| b == b"r1"));
    let forbidden = |_: &RefreshRequest| panic!("no redemption");
    assert_eq!(sync.watch_step(NOW, &forbidden), Some(()));
    let path = staged.join(OIDC_FILE);
    let pulled = fs::read(&path).unwrap();
    let entry = read_entry(&pulled);
    assert_eq!(
        field_str(&entry, "access_token").as_deref(),
        Some("setup-access")
    );
    assert!(!entry.contains_key("refresh_token"));
    fs::write(&host, &original).unwrap();
    assert_eq!(sync.watch_step(NOW + 120., &forbidden), None);
    assert_eq!(fs::read(&path).unwrap(), pulled);
    let forged = br#"{"access_token":"forged"}"#;
    fs::write(&path, forged).unwrap();
    assert_eq!(sync.watch_step(NOW, &forbidden), None);
    assert_eq!(fs::read(&host).unwrap(), original);
    assert_eq!(fs::read(&path).unwrap(), forged);
    assert!(sync.drain_masks().iter().any(|(_, b)| b == b"forged"));
    fs::write(
        &path,
        OidcDocument::parse(&original)
            .unwrap()
            .for_seat(&stage::inspect_oidc(&original).1)
            .unwrap()
            .bytes,
    )
    .unwrap();
    assert_eq!(
        sync.state.lock().unwrap().check(&path),
        Err(StagedRefreshError::Reverted { path: path.clone() })
    );
    assert_eq!(sync.observe_staged(), None);
    fs::write(&path, pulled).unwrap();
    assert_eq!(
        sync.checkpoint().violation,
        Some(StagedRefreshError::InvalidContent { path })
    );
}

#[test]
fn failed_exchanges_and_host_writes_never_replay_or_stage_a_refresh_token() {
    for case in 0..4 {
        let (_dir, source, staged, sync) = near_expiry_fixture();
        let host = source.join(OIDC_FILE);
        let original = fs::read(&host).unwrap();
        let calls = AtomicUsize::new(0);
        let exchange = |_: &RefreshRequest| {
            calls.fetch_add(1, Ordering::SeqCst);
            let mut reply = response(1, 3600.);
            match case {
                0 => return None,
                1 => reply.access_token.clear(),
                2 => reply.access_token = "A".repeat(CREDENTIAL_LIMIT as usize),
                _ => fs::set_permissions(&source, fs::Permissions::from_mode(0o500)).unwrap(),
            }
            Some(reply)
        };
        assert_eq!(sync.watch_step(NOW, &exchange), None);
        fs::set_permissions(&source, fs::Permissions::from_mode(0o700)).unwrap();
        let (fresh, _) = seat(&source, &staged);
        assert_eq!(fresh.watch_step(NOW + 3600., &exchange), None);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(fs::read(host).unwrap(), original);
        assert_seat(&staged, "a0");
        if case > 0 {
            assert!(sync.drain_masks().iter().any(|(_, b)| b == b"r1"));
        }
    }
}

#[test]
fn preview_reports_missing_or_symlinked_credentials_without_creating_a_lock() {
    let (_dir, source, staged) = test_dirs();
    for dir in [source.join("absent"), source.clone()] {
        let preview = VibeOidc.preview(&dir).unwrap();
        assert!(matches!(preview.error, Some(stage::Error::Credential)));
        assert!(preview.secrets.is_empty());
        assert!(!dir.join(REFRESH_LOCK_FILE).try_exists().unwrap());
    }
    let target = staged.join(OIDC_FILE);
    fs::write(&target, oidc_doc("access", "private")).unwrap();
    symlink(target, source.join(OIDC_FILE)).unwrap();
    let preview = VibeOidc.preview(&source).unwrap();
    assert!(matches!(
        preview.error,
        Some(stage::Error::CredentialFile(OIDC_FILE))
    ));
    assert!(preview.secrets.is_empty());
    assert!(!source.join(REFRESH_LOCK_FILE).try_exists().unwrap());
}

#[test]
fn preview_reads_a_read_only_source_without_a_lock() {
    let (_dir, source, _staged) = test_dirs();
    fs::write(source.join(OIDC_FILE), oidc_doc("access", "private")).unwrap();
    fs::set_permissions(&source, fs::Permissions::from_mode(0o500)).unwrap();
    let result = VibeOidc.preview(&source);
    fs::set_permissions(&source, fs::Permissions::from_mode(0o700)).unwrap();
    let preview = result.unwrap();
    assert!(preview.error.is_none());
    assert!(preview
        .secrets
        .contains(&(SECRET_NAME, b"private".to_vec())));
    assert!(!source.join(REFRESH_LOCK_FILE).try_exists().unwrap());
}

#[test]
fn sync_and_pull_fail_closed_on_missing_invalid_or_unwritable_paths() {
    let (_dir, source, staged, sync) = near_expiry_fixture();
    let path = staged.join(OIDC_FILE);
    let host = source.join(OIDC_FILE);
    let original = fs::read(&host).unwrap();
    let no_refresh = |_: &RefreshRequest| panic!("unexpected redemption");
    let step = || assert_eq!(sync.watch_step(NOW, &no_refresh), None);
    let lock = lock_refresh(&staged).unwrap();
    step();
    drop(lock);
    let lock_path = source.join(REFRESH_LOCK_FILE);
    fs::remove_file(&lock_path).unwrap();
    symlink(&host, &lock_path).unwrap();
    assert!(
        matches!(VibeOidc.prepare(&source, &staged, &|_, _| {}), Err(stage::Error::Io(err)) if err.raw_os_error() == Some(libc::ELOOP))
    );
    step();
    fs::remove_file(lock_path).unwrap();
    let marker = source.join(REFRESH_RECORD);
    fs::write(&marker, b"corrupt").unwrap();
    step();
    fs::remove_file(&marker).unwrap();
    symlink(&host, &marker).unwrap();
    step();
    fs::remove_file(&marker).unwrap();
    assert_eq!(fs::read(&host).unwrap(), original);
    fs::remove_file(&host).unwrap();
    step();
    symlink(&path, &host).unwrap();
    step();
    fs::remove_file(&host).unwrap();
    for invalid in [
        b"{}".as_slice(),
        b"not-json",
        br#"{"access_token":"a","access_token":"b"}"#,
    ] {
        fs::write(&host, invalid).unwrap();
        step();
    }
    fs::write(&host, oidc_doc("other", "private")).unwrap();
    fs::set_permissions(&staged, fs::Permissions::from_mode(0o500)).unwrap();
    step();
    fs::set_permissions(&staged, fs::Permissions::from_mode(0o700)).unwrap();
    assert_seat(&staged, "a0");
    fs::remove_file(&path).unwrap();
    step();
    symlink(&host, &path).unwrap();
    step();
    fs::remove_file(&path).unwrap();
    fs::write(&path, b"{").unwrap();
    step();
    sync.latch(StagedRefreshError::InvalidContent {
        path: staged.join(OIDC_FILE),
    });
    assert_eq!(sync.observe_staged(), None);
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
    assert!(is_https_url("https://auth.example:8443/token?tenant=x"));
    assert!(is_https_url("https://[2001:db8::1]:443/token"));
    assert!(is_https_url("https://127.0.0.1/token"));
    assert!(is_https_url("https://AUTH-1.example./token"));
    assert!(!valid_host("[::1"));
    assert!(!valid_host("bad]host"));
    assert!(!valid_host(&"a".repeat(254)));
    assert!(!valid_host(&"a".repeat(64)));
    for invalid in [
        "https://-auth.example/token",
        "https://auth-.example/token",
        "https://auth..example/token",
        "https://999.1.1.1/token",
        "http://127.0.0.1:8080",
        "/token",
        "https://bad host/token",
        "https://:443/token",
        "https://auth.example/bad\npath",
        "https://auth.example:bad/token",
        "https://user@auth.example/token",
        "https://auth.example/bad path",
        "https://auth.example/token#fragment",
    ] {
        assert!(!is_https_url(invalid), "{invalid}");
    }
    assert!(discover(&RefreshRequest {
        issuer: "http://127.0.0.1:1".to_owned(),
        client_id: "cid".to_owned(),
        refresh_token: "rt".to_owned(),
    })
    .is_none());

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let token_ep = format!("{base}/oauth/token");
    let discovery = || {
        (
            200,
            serde_json::json!({"token_endpoint": token_ep}).to_string(),
        )
    };
    let handle = serve_http_replies(
        listener,
        vec![
            discovery(),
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
            discovery(),
            (400, r#"{"error":"invalid_grant"}"#.to_owned()),
            discovery(),
            (200, "not-json".to_owned()),
            discovery(),
            (200, r#"{"access_token":"   "}"#.to_owned()),
            discovery(),
            (201, r#"{"access_token":"unexpected"}"#.to_owned()),
            discovery(),
            (
                200,
                r#"{"access_token":"unexpected","refresh_token":null}"#.to_owned(),
            ),
        ],
    );

    let req = RefreshRequest {
        issuer: format!("{base}/"),
        client_id: "cid-net".to_owned(),
        refresh_token: "rt-net".to_owned(),
    };
    let resp = discover_checked(&req, |_| true)
        .and_then(|send| send(&req))
        .expect("mock refresh succeeds");
    assert_eq!(resp.access_token, "net-acc");
    assert_eq!(resp.refresh_token.as_deref(), Some("net-ref"));
    assert_eq!(resp.id_token.as_deref(), Some("net-id"));
    assert_eq!(resp.expires_in, Some(3600.0));

    // Disallowed token_endpoint scheme, discovery errors, and token endpoint errors all fail closed.
    assert!(discover_checked(&req, |u| u.starts_with("http://")).is_none());
    for _ in 0..7 {
        assert!(discover_checked(&req, |_| true)
            .and_then(|send| send(&req))
            .is_none());
    }

    let seen = handle.join().unwrap();
    assert!(seen[0].starts_with("GET /.well-known/openid-configuration HTTP/1.1"));
    assert!(seen[1].contains("grant_type=refresh_token"));
    assert!(seen[1].contains("client_id=cid-net"));
    assert!(seen[1].contains("refresh_token=rt-net"));
}

#[test]
fn atomic_replace_cleanup_and_reverted_lock_guards() {
    let (dir, source, staged, sync) = near_expiry_fixture();
    fs::create_dir(dir.path().join(OIDC_FILE)).unwrap();
    let err = atomic_replace_private(dir.path(), OIDC_FILE, b"bytes", |_| true).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::IsADirectory);
    assert!(fs::read_dir(dir.path()).unwrap().all(|e| !e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .contains("brokkr-sync")));
    assert_eq!(
        sync.watch_step(NOW, &|_| {
            sync.latch(StagedRefreshError::InvalidContent {
                path: staged.join(OIDC_FILE),
            });
            Some(response(1, 3600.))
        }),
        None
    );
    let host = read_entry(&fs::read(source.join(OIDC_FILE)).unwrap());
    assert_eq!(field_str(&host, "refresh_token").as_deref(), Some("r1"));
    assert_seat(&staged, "a0");
    assert_eq!(sync.observe_staged(), None);
}

#[test]
fn regressed_host_cannot_redeem_any_prior_rotation_after_restart() {
    let (_dir, source, staged, sync) = near_expiry_fixture();
    let host = source.join(OIDC_FILE);
    let mut previous = Vec::new();
    for index in 0..3 {
        previous.push(fs::read(&host).unwrap());
        assert_eq!(
            sync.watch_step(NOW + 100. * index as f64, &|req| {
                assert_eq!(req.refresh_token, format!("r{index}"));
                Some(response(index + 1, 100.))
            }),
            Some(())
        );
    }
    for old in previous {
        fs::write(&host, &old).unwrap();
        let (fresh, _) = seat(&source, &staged);
        assert_eq!(
            fresh.watch_step(NOW + 500., &|_| panic!("replayed spent token")),
            None
        );
        assert_eq!(fs::read(&host).unwrap(), old);
    }
}

#[test]
fn legacy_reservations_survive_history_upgrade_and_stay_bounded() {
    let (_dir, source, _, sync) = near_expiry_fixture();
    let path = source.join(REFRESH_RECORD);
    let old = sha256(b"old-token");
    fs::write(
        &path,
        serde_json::json!({"spent": old, "at": NOW - 1000.}).to_string(),
    )
    .unwrap();
    assert_eq!(sync.watch_step(NOW, &|_| Some(response(1, 100.))), Some(()));
    let mut record: Redemption = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(record.spent, [old, sha256(b"r0")]);
    assert_eq!(record.issued_at, Some(NOW));
    record.spent.resize(HISTORY_LIMIT, [255; 32]);
    record
        .reserve(
            &source,
            &RefreshRequest {
                issuer: "https://auth.example".to_owned(),
                client_id: "cid".to_owned(),
                refresh_token: "r1".to_owned(),
            },
        )
        .unwrap();
    let bounded: Redemption = serde_json::from_slice(&read_regular_oidc(&path).unwrap()).unwrap();
    assert_eq!(bounded.spent.len(), HISTORY_LIMIT);
    assert_eq!(bounded.spent.front(), Some(&sha256(b"r0")));
    assert_eq!(bounded.spent.back(), Some(&sha256(b"r1")));
}

#[test]
fn refresh_clock_is_sampled_under_the_host_lock() {
    let (_dir, source, _, sync) = near_expiry_fixture();
    let clock = || {
        assert!(try_lock_refresh(&source).is_none());
        NOW + 120.
    };
    fn exchange(_: &RefreshRequest) -> Option<OidcTokenResponse> {
        Some(response(1, 100.))
    }
    assert_eq!(sync.coordinate(clock, |_| Some(exchange)), Some(()));
    let host = read_entry(&fs::read(source.join(OIDC_FILE)).unwrap());
    assert_eq!(effective_expiry(&host), Some(NOW + 220.));
}

#[test]
fn retained_refresh_token_is_reusable_only_after_host_commit() {
    let (_dir, source, staged, sync) = near_expiry_fixture();
    let host = source.join(OIDC_FILE);
    let retained = |index| OidcTokenResponse {
        refresh_token: (index == 1).then(|| "r0".to_owned()),
        ..response(index, 100.)
    };
    assert_eq!(sync.watch_step(NOW, &|_| Some(retained(1))), Some(()));
    let bytes = fs::read(&host).unwrap();
    assert_eq!(
        field_str(&read_entry(&bytes), "refresh_token").as_deref(),
        Some("r0")
    );
    let (fresh, _) = seat(&source, &staged);
    assert_eq!(
        fresh.watch_step(NOW + 60., &|_| panic!("early exchange")),
        None
    );
    assert_eq!(
        fresh.watch_step(NOW + 100., &|req| {
            assert_eq!(req.refresh_token, "r0");
            Some(retained(2))
        }),
        Some(())
    );
    let bytes = fs::read(&host).unwrap();
    assert_eq!(
        fresh.watch_step(NOW + 200., &|req| {
            assert_eq!(req.refresh_token, "r0");
            fs::write(&host, oidc_doc("setup", "private")).unwrap();
            Some(retained(3))
        }),
        None
    );
    assert_eq!(fs::read(&host).unwrap(), oidc_doc("setup", "private"));
    fs::write(&host, bytes).unwrap();
    assert_eq!(
        fresh.watch_step(NOW + 300., &|_| panic!("ambiguous CAS")),
        None
    );
    assert_seat(&staged, "a2");
}

fn discovery_fixture(source: &Path) -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let host = oidc_envelope(&base, "cid", "a0", "r0", Some(NOW), None);
    fs::write(source.join(OIDC_FILE), host).unwrap();
    (listener, base)
}

fn redemption(source: &Path) -> Redemption {
    serde_json::from_slice(&fs::read(source.join(REFRESH_RECORD)).unwrap()).unwrap()
}

fn discover_local(
    req: &RefreshRequest,
) -> Option<impl FnOnce(&RefreshRequest) -> Option<OidcTokenResponse>> {
    discover_checked(req, |url| {
        url.starts_with("http://127.0.0.1:") || is_https_url(url)
    })
}

#[test]
fn invalid_discovery_hosts_never_reserve_a_refresh_token() {
    for endpoint in ["https://[]/token", "https://[invalid]/token"] {
        let (_dir, source, staged) = test_dirs();
        let (listener, _) = discovery_fixture(&source);
        let (sync, _) = seat(&source, &staged);
        let reply = serde_json::json!({"token_endpoint": endpoint}).to_string();
        let handle = serve_http_replies(listener, vec![(200, reply)]);
        fn unsent(_: &RefreshRequest) -> Option<OidcTokenResponse> {
            None
        }
        assert_eq!(
            sync.coordinate(|| NOW, |req| discover_local(req).map(|_| unsent)),
            None
        );
        assert_eq!(handle.join().unwrap().len(), 1);
        let record = redemption(&source);
        assert!(record.spent.is_empty(), "{endpoint}");
        assert!(!is_https_url(endpoint));
    }
}

#[test]
fn discovery_retry_after_cooldown_does_not_wait_for_the_final_fifth() {
    let (_dir, source, staged, sync) = near_expiry_fixture();
    // The fixture expires at NOW + 100, so start with exactly 300 seconds left.
    let start = NOW - 200.;
    let mut attempts = 0;
    for elapsed in [0., 0.25, 59.99] {
        let unavailable = |_: &RefreshRequest| {
            attempts += 1;
            None::<fn(&RefreshRequest) -> Option<OidcTokenResponse>>
        };
        assert_eq!(sync.coordinate(|| start + elapsed, unavailable), None);
        assert_eq!(attempts, 1);
    }
    let record = redemption(&source);
    assert_eq!(record.at, start);
    assert_eq!(record.issued_at, None);
    assert!(record.spent.is_empty());
    assert_eq!(
        sync.watch_step(start + 61., &|req| {
            assert_eq!(req.refresh_token, "r0");
            Some(response(1, 3600.))
        }),
        Some(())
    );
    assert_seat(&staged, "a1");
}

#[test]
fn poisoned_rotation_never_reaches_host_polls_or_siblings() {
    for alias in ["Bearer r0", "Bearer r1"] {
        let (dir, source, staged, sync) = near_expiry_fixture();
        let path = source.join(OIDC_FILE);
        let original = fs::read(&path).unwrap();
        let rotate = |_: &RefreshRequest| {
            Some(OidcTokenResponse {
                access_token: alias.to_owned(),
                ..response(1, 3600.)
            })
        };
        assert_eq!(sync.watch_step(NOW, &rotate), None);
        assert_seat(&staged, "a0");
        assert_eq!(fs::read(&path).unwrap(), original);
        let masks = sync.drain_masks();
        for token in [alias, "r0", "r1"] {
            assert!(masks.iter().any(|(_, bytes)| bytes == token.as_bytes()));
        }
        let refuse = |_: &RefreshRequest| panic!("replayed spent token");
        assert_eq!(sync.watch_step(NOW + 0.25, &refuse), None);
        assert_seat(&staged, "a0");
        let other = dir.path().join("sibling");
        fs::create_dir(&other).unwrap();
        let (sibling, _) = seat(&source, &other);
        assert_eq!(sibling.watch_step(NOW + 101., &refuse), None);
        assert_seat(&other, "a0");
    }
}

#[test]
fn undecodable_siblings_block_the_entire_seat_document() {
    let (_dir, source, staged) = test_dirs();
    let deep = format!(
        r#"{{"refresh_token":"private","data":{}0{}}}"#,
        "[".repeat(130),
        "]".repeat(130)
    );
    let envelope = |other: serde_json::Value| {
        serde_json::json!({"version": 1, "entries": {
            "another": other,
            CLI_OIDC_KEY: r#"{"access_token":"a","tenant":{"id":"private"}}"#,
        }})
        .to_string()
    };
    let path = source.join(OIDC_FILE);
    for other in [
        serde_json::json!(deep),
        serde_json::json!("{"),
        serde_json::json!(42),
    ] {
        assert_refused_and_masked(&source, &staged, &envelope(other));
    }
    fs::write(
        &path,
        envelope(serde_json::json!(r#"{"refresh_token":"unrelated"}"#)),
    )
    .unwrap();
    let _ = seat(&source, &staged);
    let entry = read_entry(&fs::read(staged.join(OIDC_FILE)).unwrap());
    assert_eq!(field_str(&entry, "access_token").as_deref(), Some("a"));
}

#[test]
fn discovery_failures_share_cooldown_without_spending_the_token() {
    let (_dir, source, staged) = test_dirs();
    let (listener, base) = discovery_fixture(&source);
    let (first, _) = seat(&source, &staged);
    let handle = serve_http_replies(
        listener,
        vec![
            (503, "{}".to_owned()),
            (
                200,
                r#"{"token_endpoint":"https://bad host/token"}"#.to_owned(),
            ),
            (
                200,
                serde_json::json!({"token_endpoint": format!("{base}/token")}).to_string(),
            ),
            (
                200,
                r#"{"access_token":"a1","refresh_token":"r1","expires_in":3600}"#.to_owned(),
            ),
        ],
    );
    let sibling = staged.with_file_name("sibling");
    fs::create_dir(&sibling).unwrap();
    let (next, _) = seat(&source, &sibling);
    for now in [NOW, NOW + PROACTIVE_COOLDOWN_SECS] {
        assert_eq!(first.coordinate(|| now, discover_local), None);
        let record = redemption(&source);
        assert_eq!(record.at, now);
        assert!(record.spent.is_empty());
        let mut attempted = false;
        assert_eq!(
            next.coordinate(
                || now + 59.,
                |req| {
                    attempted = true;
                    discover_local(req)
                }
            ),
            None
        );
        assert!(!attempted);
    }
    assert_eq!(next.coordinate(|| NOW + 120., discover_local), Some(()));
    assert_seat(&sibling, "a1");
    let requests = handle.join().unwrap();
    assert!(requests[3].starts_with("POST /token "));
    assert!(requests[3].contains("refresh_token=r0"));
}

#[test]
fn refresh_aliases_are_refused_before_staging_or_fanout() {
    let (_dir, source, staged) = test_dirs();
    let host = source.join(OIDC_FILE);
    let alias =
        r#"{"access_token":"a","refresh_token":"private","nested":[{"copy":"priv\u0061te"}]}"#;
    let envelope = serde_json::json!({"entries": {CLI_OIDC_KEY: alias}}).to_string();
    let sibling_alias = |other: serde_json::Value| {
        serde_json::json!({"entries": {
            CLI_OIDC_KEY: r#"{"access_token":"a","refresh_token":"r1","tenant":{"id":"private"}}"#,
            "other": other,
        }})
        .to_string()
    };
    let other = serde_json::json!({"refresh_token": "private"});
    for bytes in [
        alias,
        &envelope,
        &sibling_alias(other.to_string().into()),
        &serde_json::json!({"refresh_token": "private", "entries": {
            CLI_OIDC_KEY: r#"{"access_token":"Bearer private"}"#,
        }})
        .to_string(),
        &sibling_alias(serde_json::json!({"nested": [other]})),
        r#"{"access_token":"a","tenant":[{"refresh_token":"private"}]}"#,
        r#"{"access_token":"Bearer private","refresh_token":"private"}"#,
        r#"{"access_token":"a","refresh_token":"private","note":"{\"copy\":\"private\"}"}"#,
        r#"{"access_token":"a","refresh_token":"private","private":true}"#,
    ] {
        assert_refused_and_masked(&source, &staged, bytes);
    }

    fs::write(&host, oidc_doc("safe", "hidden")).unwrap();
    let (sync, _) = seat(&source, &staged);
    let path = staged.join(OIDC_FILE);
    let original = fs::read(&path).unwrap();
    fs::write(&host, oidc_doc("Bearer sibling-refresh", "sibling-refresh")).unwrap();
    assert_eq!(
        sync.watch_step(NOW, &|_| panic!("unexpected exchange")),
        None
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    assert!(sync
        .checkpoint()
        .secrets
        .contains(&(SECRET_NAME, b"sibling-refresh".to_vec())));
}

#[test]
fn projection_checks_serialized_bytes_and_decoded_escaped_aliases() {
    for entry in [
        r#"{"access_token":"Bearer pri\"vate","refresh_token":"pri\"vate"}"#,
        r#"{"access_token":"a","refresh_token":"pri\"vate","tenant":{"key-pri\"vate":1}}"#,
        r#"{"access_token":"a","refresh_token":"12345","expires_at":12345}"#,
    ] {
        let bytes = serde_json::json!({"entries": {CLI_OIDC_KEY: entry}}).to_string();
        let host = bytes.as_bytes();
        let (_, refresh) = stage::inspect_oidc(host);
        assert!(matches!(
            OidcDocument::parse(host).unwrap().for_seat(&refresh),
            Err(stage::Error::CredentialEmpty(OIDC_FILE))
        ));
    }
}

#[test]
fn equivalent_child_rewrite_still_receives_sibling_rotation() {
    let (_dir, source, staged) = test_dirs();
    let host = source.join(OIDC_FILE);
    let path = staged.join(OIDC_FILE);
    fs::write(&host, oidc_doc("access", "private")).unwrap();
    let (sync, _) = seat(&source, &staged);
    let rewrite = serde_json::json!({"entries": {CLI_OIDC_KEY: r#"{ "access_token" : "access" }"#}, "version":1});
    fs::write(&path, format!("{rewrite:#}\n")).unwrap();
    assert_eq!(sync.checkpoint().violation, None);
    fs::write(&host, oidc_doc("next", "private-next")).unwrap();
    assert_eq!(
        sync.watch_step(NOW, &|_| panic!("unexpected exchange")),
        Some(())
    );
    assert_eq!(
        fs::read(&path).unwrap(),
        br#"{"entries":{"cli-oidc:v1:tokens":"{\"access_token\":\"next\"}"},"version":1}"#
    );
    assert_eq!(sync.checkpoint().violation, None);
}

#[test]
fn watcher_refuses_restored_file_after_failed_read_or_forgery() {
    let (_dir, source, staged) = test_dirs();
    let path = staged.join(OIDC_FILE);
    let host = source.join(OIDC_FILE);
    for tamper in [
        None,
        Some("{"),
        Some(r#"{"access_token":"forged"}"#),
        Some("{}"),
    ] {
        fs::write(&host, oidc_doc("a0", "r0")).unwrap();
        let (sync, _) = seat(&source, &staged);
        let original = fs::read(&path).unwrap();
        let error = if let Some(content) = tamper {
            fs::write(&path, content).unwrap();
            StagedRefreshError::InvalidContent { path: path.clone() }
        } else {
            fs::remove_file(&path).unwrap();
            StagedRefreshError::Unreadable {
                path: path.clone(),
                kind: io::ErrorKind::NotFound,
            }
        };
        assert_eq!(sync.observe_staged(), None);
        fs::write(&path, &original).unwrap();
        fs::write(&host, oidc_doc("a1", "r1")).unwrap();
        assert_eq!(
            sync.watch_step(NOW, &|_| panic!("unexpected exchange")),
            None
        );
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(sync.checkpoint().violation, Some(error));
    }
}

#[test]
fn staged_cas_latches_forgery_during_exchange() {
    let (_dir, source, staged, _) = near_expiry_fixture();
    let (sync, _) = seat(&source, &staged);
    let path = staged.join(OIDC_FILE);
    let original = fs::read(&path).unwrap();
    let forged = br#"{"access_token":"forged"}"#;
    assert_eq!(
        sync.watch_step(NOW, &|_| {
            fs::write(&path, forged).unwrap();
            Some(response(1, 3600.))
        }),
        None
    );
    assert_eq!(fs::read(&path).unwrap(), forged);
    fs::write(&path, original).unwrap();
    let update = sync.checkpoint();
    assert_eq!(
        update.violation,
        Some(StagedRefreshError::InvalidContent { path })
    );
    assert!(update.secrets.contains(&(SECRET_NAME, b"forged".to_vec())));
}

#[test]
fn sigkill_releases_the_host_lock_for_the_next_turn() {
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};
    use std::time::Instant;

    const CHILD_SOURCE: &str = "BROKKR_TEST_VIBE_SIGKILL_SOURCE";
    if let Some(source) = std::env::var_os(CHILD_SOURCE) {
        // Pause inside the real prepare critical section. EOF also releases
        // the helper if the parent exits before sending SIGKILL.
        VibeOidc
            .prepare(Path::new(&source), Path::new("."), &|_, _| {
                fs::write("ready", []).unwrap();
                io::stdin().read_line(&mut String::new()).unwrap();
            })
            .unwrap();
        return;
    }

    let (_dir, source, home) = test_dirs();
    let host = source.join(OIDC_FILE);
    let original = oidc_envelope(
        "https://auth.example",
        "cid",
        "first",
        "private",
        None,
        None,
    );
    fs::write(&host, &original).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg(thread::current().name().unwrap())
        .env(CHILD_SOURCE, &source)
        .current_dir(&home)
        .stdout(Stdio::null())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !home.join("ready").exists() {
        assert_eq!(child.try_wait().unwrap(), None);
        assert!(Instant::now() < deadline, "prepare did not reach masking");
        thread::sleep(Duration::from_millis(10));
    }
    let lock = open_refresh_lock(&source).unwrap();
    let before_kill = lock.try_lock();
    child.kill().unwrap();
    assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGKILL));
    assert!(matches!(before_kill, Err(fs::TryLockError::WouldBlock)));
    lock.try_lock().unwrap();
    drop(lock);
    assert_eq!(fs::read(&host).unwrap(), original);

    let mut turn = VibeOidc.prepare(&source, &home, &|_, _| {}).unwrap();
    turn.coordinate();
    let verify = turn.verifier();
    turn.finalize();
    assert_eq!(verify().violation, None);
    assert_seat(&home, "first");
    assert_eq!(fs::read(host).unwrap(), original);
}

#[test]
fn overlapping_turn_can_finish_while_a_sibling_holds_the_host_lock() {
    let (_dir, source, home) = test_dirs();
    fs::write(source.join(OIDC_FILE), oidc_doc("first", "private")).unwrap();
    let mut turn = VibeOidc.prepare(&source, &home, &|_, _| {}).unwrap();
    let verify = turn.verifier();
    fs::write(source.join(OIDC_FILE), oidc_doc("next", "private-next")).unwrap();
    turn.coordinate();
    assert!(verify()
        .secrets
        .contains(&(SECRET_NAME, b"private-next".to_vec())));
    let lock = lock_refresh(&source).unwrap();
    thread::sleep(WATCH_POLL_INTERVAL * 2);
    let (release, timeout) = mpsc::channel();
    let sibling = thread::spawn(move || {
        let result = timeout.recv_timeout(Duration::from_secs(3));
        drop(lock);
        result
    });
    turn.finalize();
    let _ = release.send(());
    assert_eq!(sibling.join().unwrap(), Ok(()));
    assert_eq!(verify().violation, None);
}
