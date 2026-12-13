use super::*;
use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::dispatch::{
    build_run_manifest_v2, bundle_manifest_from_run, dispatch_from_run, ActorBinding,
    BudgetBinding, DispatchBounds, LooperBinding, ProducerBinding, RecipeBinding,
    RepositoryBinding, DISPATCH_SCHEMA_V2, PRODUCER_EFFECTS,
};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread::JoinHandle;
use time::format_description::well_known::Rfc3339;

#[path = "../../../tests/support/envelope.rs"]
mod envelope_builder;
use envelope_builder::EnvelopeBuilder;

fn fixture() -> (Value, DispatchEnvelopeV2, OffsetDateTime) {
    let bundle = json!({
        "engine":"0.2.0", "event_schema":1, "database_schema":1,
        "driver_protocol":1, "bundle_name":"fast",
        "files":{"bundle.json":"a".repeat(64)}
    });
    let recipe_sha = canonical::sha256_hex(&bundle);
    let dispatch = DispatchEnvelopeV2 {
        schema: DISPATCH_SCHEMA_V2.into(),
        envelope_id: "envelope-1".into(),
        forge_run_id: "forge-run-1".into(),
        issued_at: "2026-08-28T08:00:00Z".into(),
        expires_at: "2026-08-28T09:00:00Z".into(),
        canonical_digest: String::new(),
        looper: LooperBinding {
            organization_id: "org-1".into(),
            product_id: "product-1".into(),
            story_id: "story-1".into(),
            delivery_run_id: "delivery-1".into(),
            request_grant_id: "grant-1".into(),
            feature_path: "084-f".into(),
            immutable_inputs_sha256: "a".repeat(64),
        },
        actor: ActorBinding {
            principal_kind: "api_key".into(),
            principal_id: "key-1".into(),
            actor_kind: "service".into(),
            actor_id: "brokkr".into(),
            accountable_operator_id: "operator-1".into(),
            authority_source: "looper-grant".into(),
            operating_profile: "bounded".into(),
        },
        repository: RepositoryBinding {
            owner: "feedback-loop-ai".into(),
            name: "looper".into(),
            base_sha: "b".repeat(64),
            candidate_sha: None,
            workspace_class: "isolated".into(),
            target_environment: "dogfood".into(),
        },
        recipe: RecipeBinding {
            name: "fast".into(),
            compiled_sha256: recipe_sha,
        },
        budget: BudgetBinding {
            lane_tally_run_id: "lane-1".into(),
            reservation_id: Some("reservation-1".into()),
            cost_state: "known".into(),
            ceiling_microunits: Some(1000),
            currency: Some("USD".into()),
        },
        producer: ProducerBinding {
            registration_id: "registration-1".into(),
            token_reference: "key-1".into(),
            callback_audience: "https://dogfood.feedback-loop.ai".into(),
            accepting_service_id: "looper-api".into(),
            runtime_id: "runtime-1".into(),
            producer_release: "brokkr@test".into(),
            protocol_version: 1,
            starting_cursor: 0,
        },
        allowed_effects: PRODUCER_EFFECTS
            .iter()
            .map(|value| (*value).into())
            .collect(),
        forbidden_actions: vec![
            "grant_create".into(),
            "grant_widen".into(),
            "artifact_decide".into(),
            "workflow_advance".into(),
            "release_promote".into(),
        ],
        bounds: DispatchBounds {
            max_attempts: 3,
            max_parallel_effects: 2,
            max_event_bytes: 65_536,
            max_events_per_ten_seconds: 20,
            replay_retention_seconds: 604_800,
            safe_stop: "boundary".into(),
            cancellation: "fenced".into(),
        },
        evidence_requirements: vec!["ordered_hash_chain".into()],
        attestation_requirement: "self_reported".into(),
    }
    .sealed();
    let manifest = build_run_manifest_v2(&bundle, dispatch.clone()).unwrap();
    let now = OffsetDateTime::parse("2026-08-28T08:30:00Z", &Rfc3339).unwrap();
    (manifest, dispatch, now)
}

/// The audience `fixture()` seals, which a mock transport delivers to
/// unless a test names another origin.
const FIXTURE_AUDIENCE: &str = "https://dogfood.feedback-loop.ai";

#[derive(Default)]
struct MockTransport {
    state: Option<RegistrationState>,
    events: Vec<ProducerEvent>,
    commands: Vec<ProducerCommand>,
    receipts: Vec<CommandReceipt>,
    replay_all: bool,
    origin: Option<String>,
    registrations: usize,
    refuse_submit: Option<String>,
}

impl ProducerTransport for MockTransport {
    fn origin(&self) -> &str {
        self.origin.as_deref().unwrap_or(FIXTURE_AUDIENCE)
    }

    fn register(
        &mut self,
        dispatch: &DispatchEnvelopeV2,
        _: &Value,
    ) -> Result<RegistrationState, BridgeError> {
        self.registrations += 1;
        Ok(self
            .state
            .get_or_insert_with(|| RegistrationState {
                registration_id: dispatch.producer.registration_id.clone(),
                status: "active".into(),
                last_forge_sequence: 0,
                last_event_hash: ZERO_HASH.into(),
            })
            .clone())
    }

    fn submit(&mut self, event: &ProducerEvent) -> Result<bool, BridgeError> {
        if let Some(message) = &self.refuse_submit {
            return Err(BridgeError::Transport(message.clone()));
        }
        if self.replay_all {
            return Ok(true);
        }
        if self
            .events
            .iter()
            .any(|prior| prior.event_hash == event.event_hash)
        {
            return Ok(true);
        }
        self.events.push(event.clone());
        self.state = Some(RegistrationState {
            registration_id: event.registration_id.clone(),
            status: "active".into(),
            last_forge_sequence: event.forge_sequence,
            last_event_hash: event.event_hash.clone(),
        });
        Ok(false)
    }

    fn commands(&mut self, _: &str, after: u64) -> Result<Vec<ProducerCommand>, BridgeError> {
        Ok(self
            .commands
            .iter()
            .filter(|command| command.cursor > after)
            .cloned()
            .collect())
    }

    fn acknowledge_command(
        &mut self,
        _: &str,
        receipt: &CommandReceipt,
    ) -> Result<(), BridgeError> {
        self.receipts.push(receipt.clone());
        Ok(())
    }
}

/// Seal a first row straight into a journal's table, past the append
/// fence: the checkpoint an engine from before decision 0034's ruling 6
/// could write, carrying prose the bridge must still withhold on the way
/// out. The fence refuses this row today; the journals that already hold
/// one are the reason the bridge's redaction stays tested. No writer folds
/// a planted row, so `store` is told the run lags its head (decision 0089
/// ruling 4).
fn plant_unfenced(
    store: &mut Store,
    db: &std::path::Path,
    run_id: &str,
    payload: Value,
    now: OffsetDateTime,
) {
    let envelope = EnvelopeBuilder::new(EventType::EffectCheckpointed, payload)
        .run(run_id)
        .event_id("planted-1")
        .attempt(Some("attempt-1"))
        .at(now.format(&Rfc3339).unwrap())
        .sealed();
    brokkr_store::test_support::plant_envelope(&rusqlite::Connection::open(db).unwrap(), &envelope)
        .unwrap();
    brokkr_store::test_support::lags(store, &[run_id]);
}

#[test]
fn sync_replays_from_server_cursor_without_sqlite_or_transcript_exposure() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let mut store = Store::open(&db).unwrap();
    let (manifest, _, now) = fixture();
    store
        .create_run("forge-run-1", "084-f", "fast", &manifest)
        .unwrap();
    plant_unfenced(
        &mut store,
        &db,
        "forge-run-1",
        json!({
            "effect_id":"effect-1", "attempt_id":"attempt-1",
            "checkpoint": {
                "step":"item-completed", "tool":"command_execution",
                "command":"print-secret", "output":"private", "target":"/private/repo/file.rs",
                "session_id":"secret-session", "input_tokens":21,
            }
        }),
        now,
    );
    let mut bridge = Bridge::new(MockTransport::default());
    let first = bridge.sync_once(&mut store, "forge-run-1", now, 0).unwrap();
    assert_eq!(first.submitted, 1);
    let second = bridge.sync_once(&mut store, "forge-run-1", now, 0).unwrap();
    assert_eq!(second.submitted, 0);
    let transport = bridge.into_transport();
    let encoded = serde_json::to_string(&transport.events[0]).unwrap();
    assert!(!encoded.contains("print-secret"));
    assert!(!encoded.contains("private/repo"));
    assert!(!encoded.contains("secret-session"));
    assert!(encoded.contains("target_sha256"));
    assert_eq!(transport.events[0].cost.state, "reconciliation-pending");
    assert_eq!(transport.events[0].cost.lane_tally_run_id, "lane-1");
}

#[test]
fn server_cursor_hash_must_be_a_prefix_of_the_verified_journal() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    let (manifest, _, now) = fixture();
    store
        .create_run("forge-run-1", "084-f", "fast", &manifest)
        .unwrap();
    store
        .append_next(
            "forge-run-1",
            EventType::RunCompleted,
            json!({}),
            None,
            None,
        )
        .unwrap();
    let transport = MockTransport {
        state: Some(RegistrationState {
            registration_id: "registration-1".into(),
            status: "active".into(),
            last_forge_sequence: 1,
            last_event_hash: "f".repeat(64),
        }),
        ..Default::default()
    };
    let error = Bridge::new(transport)
        .sync_once(&mut store, "forge-run-1", now, 0)
        .unwrap_err();
    assert!(
        matches!(error, BridgeError::RegistrationMismatch),
        "unexpected error: {error:?}"
    );
}

#[test]
fn terminal_registration_is_a_clean_idempotent_sync_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    let (manifest, _, now) = fixture();
    store
        .create_run("forge-run-1", "084-f", "fast", &manifest)
        .unwrap();
    let completed = store
        .append_next(
            "forge-run-1",
            EventType::RunCompleted,
            json!({}),
            None,
            None,
        )
        .unwrap();
    let transport = MockTransport {
        state: Some(RegistrationState {
            registration_id: "registration-1".into(),
            status: "terminal".into(),
            last_forge_sequence: completed.seq,
            last_event_hash: completed.event_hash,
        }),
        ..Default::default()
    };
    let report = Bridge::new(transport)
        .sync_once(&mut store, "forge-run-1", now, 9)
        .unwrap();
    assert_eq!(report.submitted, 0);
    assert_eq!(report.last_command_cursor, 9);
    assert_eq!(report.last_forge_sequence, 1);
}

#[test]
fn one_shot_command_reports_sanitized_disposition_before_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    let (manifest, _, now) = fixture();
    store
        .create_run("forge-run-1", "084-f", "fast", &manifest)
        .unwrap();
    for (event_type, payload, attempt_id) in [
        (EventType::RunStarted, json!({"manifest":{}}), None),
        (EventType::PhaseEntered, json!({"phase":"implement"}), None),
        (
            EventType::EffectRequested,
            json!({"effect_id":"effect-1", "seat":"implementer"}),
            None,
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id":"effect-1", "attempt_id":"attempt-1"}),
            Some("attempt-1".into()),
        ),
        (
            EventType::EffectIndeterminate,
            json!({"effect_id":"effect-1", "attempt_id":"attempt-1"}),
            Some("attempt-1".into()),
        ),
        (
            EventType::RunParked,
            json!({"reason":"executor_lost"}),
            None,
        ),
    ] {
        store
            .append_next("forge-run-1", event_type, payload, None, attempt_id)
            .unwrap();
    }
    let (expected_forge_sequence, expected_event_hash) = store.head_hash("forge-run-1").unwrap();
    let transport = MockTransport {
        commands: vec![ProducerCommand {
            cursor: 1,
            id: "command-1".into(),
            command: "stop".into(),
            expected_forge_sequence,
            expected_event_hash,
            actor: "user:operator-1".into(),
            reason: "operator requested stop".into(),
        }],
        ..Default::default()
    };
    let mut bridge = Bridge::new(transport);
    let report = bridge.sync_once(&mut store, "forge-run-1", now, 0).unwrap();
    assert_eq!(report.commands, 1);
    assert_eq!(report.submitted, 8);
    let transport = bridge.into_transport();
    assert_eq!(transport.receipts.len(), 1);
    assert_eq!(transport.receipts[0].outcome, "accepted");
    let commanded = transport
        .events
        .iter()
        .find(|event| event.payload.get("command_kind").is_some())
        .unwrap();
    assert_eq!(commanded.payload["command_kind"], "stop");
    assert!(commanded.payload.get("command").is_none());
    assert!(!serde_json::to_string(commanded)
        .unwrap()
        .contains("operator requested stop"));
}

fn loopback_server(responses: Vec<(u16, String)>) -> (String, JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let mut requests = Vec::new();
        for (status, body) in responses {
            let (mut stream, _) = listener.accept().unwrap();
            let mut bytes = Vec::new();
            let mut chunk = [0_u8; 4096];
            let header_end = loop {
                let read = stream.read(&mut chunk).unwrap();
                assert!(read > 0, "request ended before headers");
                bytes.extend_from_slice(&chunk[..read]);
                if let Some(index) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
                    break index + 4;
                }
            };
            let headers = String::from_utf8_lossy(&bytes[..header_end]);
            let content_length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            while bytes.len() < header_end + content_length {
                let read = stream.read(&mut chunk).unwrap();
                assert!(read > 0, "request ended before body");
                bytes.extend_from_slice(&chunk[..read]);
            }
            requests.push(String::from_utf8_lossy(&bytes).into_owned());
            let reason = if status == 200 { "OK" } else { "Unauthorized" };
            write!(
                stream,
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        requests
    });
    (format!("http://{address}"), handle)
}

#[test]
fn http_transport_round_trips_every_protocol_operation() {
    let responses = vec![
        (
            200,
            json!({"data": {
                "registration_id": "registration-1",
                "status": "active",
                "last_forge_sequence": 0,
                "last_event_hash": ZERO_HASH,
            }})
            .to_string(),
        ),
        (200, json!({"data": {"replayed": true}}).to_string()),
        (200, json!({"data": []}).to_string()),
        (200, json!({"data": {}}).to_string()),
    ];
    let (base_url, server) = loopback_server(responses);
    let (manifest, mut dispatch, _) = fixture();
    dispatch.producer.callback_audience = base_url.clone();
    dispatch = dispatch.sealed();
    let mut transport = HttpTransport::new(format!("{base_url}/"), "top-secret");

    let registration = transport.register(&dispatch, &manifest).unwrap();
    assert_eq!(registration.registration_id, "registration-1");

    let event = normalize_event(&dispatch, &raw_event(EventType::RunCompleted, json!({}))).unwrap();
    assert!(transport.submit(&event).unwrap());
    assert!(transport.commands("registration-1", 3).unwrap().is_empty());
    transport
        .acknowledge_command(
            "registration-1",
            &CommandReceipt {
                command_id: "command-1".into(),
                outcome: "accepted".into(),
                reason: None,
                forge_sequence: 1,
                event_hash: "a".repeat(64),
            },
        )
        .unwrap();

    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 4);
    assert!(requests.iter().all(|request| {
        request
            .to_ascii_lowercase()
            .contains("authorization: bearer top-secret")
    }));
    assert!(requests[0].starts_with("POST /api/v1/delivery/forge-producers/registrations "));
    assert!(requests[1].contains("/registration-1/events"));
    assert!(requests[2].contains("commands?after=3"));
    assert!(requests[3].contains("command-1/receipt"));
}

#[test]
fn http_transport_refuses_origin_status_connection_and_shape_defects() {
    let (_, dispatch, _) = fixture();
    let mut wrong_origin = HttpTransport::new("http://127.0.0.1:1", "secret");
    assert!(matches!(
        wrong_origin.register(&dispatch, &json!({})),
        Err(BridgeError::AudienceMismatch)
    ));
    assert_eq!(
        BridgeError::AudienceMismatch.to_string(),
        "producer transport: transport origin does not match the sealed callback audience"
    );

    let (base_url, server) = loopback_server(vec![(401, json!({"error": "no"}).to_string())]);
    let error = HttpTransport::new(&base_url, "secret")
        .request("GET", "/status", None)
        .unwrap_err();
    assert!(matches!(error, BridgeError::Transport(message) if message == "HTTP 401"));
    server.join().unwrap();

    let (base_url, server) = loopback_server(vec![(200, "not-json".into())]);
    let error = HttpTransport::new(&base_url, "secret")
        .request("POST", "/shape", Some(json!({})))
        .unwrap_err();
    assert!(matches!(error, BridgeError::Transport(message) if message.contains("invalid JSON")));
    server.join().unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let unavailable = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let error = HttpTransport::new(unavailable, "secret")
        .request("GET", "/offline", None)
        .unwrap_err();
    assert!(
        matches!(error, BridgeError::Transport(message) if message.contains("connection failed"))
    );

    // A bearer no header can carry is refused before anything is sent,
    // with or without a body, and the refusal never echoes it.
    let unsendable = HttpTransport::new("http://127.0.0.1:1", "secret\nvalue");
    for body in [None, Some(json!({}))] {
        let error = unsendable.request("POST", "/unsent", body).unwrap_err();
        assert!(matches!(
            error,
            BridgeError::Transport(message)
                if message.starts_with("invalid request:") && !message.contains("secret")
        ));
    }

    assert!(matches!(
        data::<RegistrationState>(json!({"data": {}})),
        Err(BridgeError::Transport(message)) if message.contains("invalid response shape")
    ));
}

#[test]
fn every_http_operation_propagates_transport_refusal() {
    let (base_url, server) = loopback_server(vec![
        (503, "{}".into()),
        (503, "{}".into()),
        (503, "{}".into()),
        (503, "{}".into()),
    ]);
    let (manifest, mut dispatch, _) = fixture();
    dispatch.producer.callback_audience = base_url.clone();
    dispatch = dispatch.sealed();
    let mut transport = HttpTransport::new(base_url, "secret");
    assert!(transport.register(&dispatch, &manifest).is_err());
    let event = normalize_event(&dispatch, &raw_event(EventType::RunCompleted, json!({}))).unwrap();
    assert!(transport.submit(&event).is_err());
    assert!(transport.commands("registration-1", 0).is_err());
    assert!(transport
        .acknowledge_command(
            "registration-1",
            &CommandReceipt {
                command_id: "command-1".into(),
                outcome: "rejected".into(),
                reason: Some("test".into()),
                forge_sequence: 0,
                event_hash: ZERO_HASH.into(),
            },
        )
        .is_err());
    assert_eq!(server.join().unwrap().len(), 4);
}

fn raw_event(event_type: EventType, payload: Value) -> EventEnvelope {
    EnvelopeBuilder::new(event_type, payload)
        .run("forge-run-1")
        .event_id("event-1")
        .at("2026-08-28T08:10:00Z")
        .hash("a".repeat(64))
        .build()
}

#[test]
fn normalization_covers_the_closed_event_vocabulary_and_redaction_edges() {
    let (_, dispatch, _) = fixture();
    let cases = [
        (
            EventType::RunStarted,
            json!({"manifest": {"private": true}}),
        ),
        (EventType::PhaseEntered, json!({"phase": "work"})),
        (
            EventType::EffectRequested,
            json!({"effect_id": "e", "phase": "work", "seat": "worker"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "e", "attempt_id": "a", "driver": "fake"}),
        ),
        (
            EventType::EffectSucceeded,
            json!({"effect_id": "e", "attempt_id": "a", "result": {"secret": true}}),
        ),
        (
            EventType::EffectFailed,
            json!({"effect_id": "e", "attempt_id": "a", "error": "private"}),
        ),
        (
            EventType::EffectIndeterminate,
            json!({"effect_id": "e", "attempt_id": "a", "reason": "private"}),
        ),
        (
            EventType::TransitionDecided,
            json!({"from": "work", "result": "complete", "next": "done"}),
        ),
        (
            EventType::OperatorCommanded,
            json!({"command_id": "c", "command": "retry", "operator": "user"}),
        ),
        (
            EventType::OperatorAccepted,
            json!({"command_id": "c", "operator": "user"}),
        ),
        (
            EventType::OperatorRejected,
            json!({"command_id": "c", "operator": "user"}),
        ),
        (EventType::RunParked, json!({"reason": "private"})),
        (EventType::RunStopped, json!({"reason": "private"})),
        (EventType::RunStopped, json!({})),
        (EventType::RunCompleted, json!({})),
    ];
    for (event_type, payload) in cases {
        let normalized = normalize_event(&dispatch, &raw_event(event_type, payload)).unwrap();
        assert_eq!(normalized.forge_sequence, 1);
        assert_eq!(
            normalized.payload_digest,
            canonical::sha256_hex(&normalized.payload)
        );
    }

    let checkpoint = safe_checkpoint(&json!({
        "step": "x".repeat(100),
        "turn": 2,
        "target": "/private/path",
        "session_ref": "private-session",
        "cache_write_tokens": 7,
        "total_cost_usd": 1.25,
    }));
    assert_eq!(checkpoint["step"].as_str().unwrap().chars().count(), 80);
    assert_eq!(checkpoint["turn"], 2);
    assert_eq!(checkpoint["cache_write_tokens"], 7);
    assert_eq!(checkpoint["target_state"], "withheld-private-path");
    assert_eq!(checkpoint["session_reference_state"], "observed-redacted");
    assert_eq!(checkpoint["forge_observed_cost_usd"], 1.25);
    assert_eq!(
        safe_checkpoint(&json!({"total_cost_usd": -1.0})),
        json!({"state":"withheld", "reason":"no-policy-permitted-checkpoint-fields"})
    );
    assert_eq!(
        safe_checkpoint(&json!({"step":"transcript", "transcript": {
            "kind":"dsh-session", "locator":"sessions/brokkr/seat-private",
            "home":"/private/.dsh"
        }})),
        json!({"step":"transcript", "session_reference_state":"observed-redacted"})
    );

    let mut forbidden = dispatch.clone();
    forbidden.allowed_effects.clear();
    assert!(matches!(
        normalize_event(&forbidden, &raw_event(EventType::RunCompleted, json!({}))),
        Err(BridgeError::EffectNotAllowed)
    ));

    let mut free = dispatch;
    free.budget.cost_state = "not-applicable".into();
    let normalized =
        normalize_event(&free, &raw_event(EventType::RunCompleted, json!({}))).unwrap();
    assert_eq!(normalized.cost.state, "not-applicable");
    assert!(normalized.terminal_identity.is_some());

    assert_eq!(
        selected(
            &json!({"flag": true, "count": 2, "none": null}),
            &["flag", "count", "none"]
        ),
        json!({"flag": true, "count": 2, "none": null})
    );
}

#[test]
fn http_transport_executes_the_full_bridge_sync() {
    let responses = vec![
        (
            200,
            json!({"data": {
                "registration_id": "registration-1",
                "status": "active",
                "last_forge_sequence": 0,
                "last_event_hash": ZERO_HASH,
            }})
            .to_string(),
        ),
        (200, json!({"data": {"replayed": false}}).to_string()),
        (200, json!({"data": []}).to_string()),
    ];
    let (base_url, server) = loopback_server(responses);
    let (old_manifest, mut dispatch, now) = fixture();
    dispatch.producer.callback_audience = base_url.clone();
    dispatch = dispatch.sealed();
    let bundle = bundle_manifest_from_run(&old_manifest).unwrap();
    let manifest = build_run_manifest_v2(&bundle, dispatch).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    store
        .create_run("forge-run-1", "084-f", "fast", &manifest)
        .unwrap();
    store
        .append_next(
            "forge-run-1",
            EventType::RunCompleted,
            json!({}),
            None,
            None,
        )
        .unwrap();

    let report = Bridge::new(HttpTransport::new(base_url, "secret"))
        .sync_once(&mut store, "forge-run-1", now, 0)
        .unwrap();
    assert_eq!(report.submitted, 1);
    assert_eq!(report.last_forge_sequence, 1);
    assert_eq!(server.join().unwrap().len(), 3);
}

#[test]
fn limiter_and_event_size_boundaries_are_literal() {
    let mut bridge = Bridge::new(MockTransport::default());
    bridge
        .event_times
        .push_back(Instant::now() - Duration::from_secs(11));
    bridge.await_event_slot(1);
    assert_eq!(bridge.event_times.len(), 1);

    bridge.event_times.clear();
    bridge
        .event_times
        .push_back(Instant::now() - Duration::from_secs(10) + Duration::from_millis(2));
    bridge.await_event_slot(1);
    assert_eq!(bridge.event_times.len(), 1);

    let (_, mut dispatch, _) = fixture();
    dispatch.bounds.max_event_bytes = 1;
    assert!(matches!(
        normalize_event(&dispatch, &raw_event(EventType::RunCompleted, json!({}))),
        Err(BridgeError::EventTooLarge)
    ));
}

fn store_with_manifest(manifest: &Value, run_id: &str) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    store.create_run(run_id, "084-f", "fast", manifest).unwrap();
    (dir, store)
}

/// A run opened, in `work`, with an effect in flight: the four events
/// every terminal shape here starts from.
fn in_flight(store: &mut Store, run_id: &str) {
    for (event_type, payload, attempt_id) in [
        (EventType::RunStarted, json!({"manifest": {}}), None),
        (EventType::PhaseEntered, json!({"phase": "work"}), None),
        (
            EventType::EffectRequested,
            json!({"effect_id": "effect-1", "seat": "worker"}),
            None,
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "effect-1", "attempt_id": "attempt-1"}),
            Some("attempt-1".to_string()),
        ),
    ] {
        store
            .append_next(run_id, event_type, payload, None, attempt_id)
            .unwrap();
    }
}

fn park(store: &mut Store) {
    in_flight(store, "forge-run-1");
    for (event_type, payload, attempt_id) in [
        (
            EventType::EffectIndeterminate,
            json!({"effect_id": "effect-1", "reason": "lost"}),
            Some("attempt-1".to_string()),
        ),
        (EventType::RunParked, json!({"reason": "lost"}), None),
    ] {
        store
            .append_next("forge-run-1", event_type, payload, None, attempt_id)
            .unwrap();
    }
}

/// A run stopped at five with an attempt still open, the shape #440's
/// terminal cases start from.
fn stopped_at_five(store: &mut Store, run_id: &str) {
    in_flight(store, run_id);
    store
        .append_next(
            run_id,
            EventType::RunStopped,
            json!({"reason": "concluded"}),
            None,
            None,
        )
        .unwrap();
}

/// Sync one redelivered command through the bridge, at the current head,
/// and return every receipt it acknowledged and the report that says how
/// far the cursor moved.
fn sync_word(
    store: &mut Store,
    now: OffsetDateTime,
    id: &str,
    word: &str,
    reason: &str,
) -> (Vec<CommandReceipt>, SyncReport) {
    let (seq, hash) = store.head_hash("forge-run-1").unwrap();
    let mut bridge = Bridge::new(MockTransport {
        commands: vec![ProducerCommand {
            cursor: 1,
            id: id.into(),
            command: word.into(),
            expected_forge_sequence: seq,
            expected_event_hash: hash,
            actor: "looper".into(),
            reason: reason.into(),
        }],
        ..Default::default()
    });
    let report = bridge.sync_once(store, "forge-run-1", now, 0).unwrap();
    (bridge.into_transport().receipts, report)
}

/// A run stopped at five with `word` journaled after it under `id`; when
/// `disposed`, the older binary's rejection follows it. The bridge then
/// redelivers `id` once. Answers the store, the receipt, the journal's
/// length before the delivery, the word's seq and the sync's report.
fn redelivery(
    word: &str,
    id: &str,
    disposed: bool,
) -> (Store, CommandReceipt, usize, u64, SyncReport) {
    let (manifest, _, now) = fixture();
    let (dir, mut store) = store_with_manifest(&manifest, "forge-run-1");
    stopped_at_five(&mut store, "forge-run-1");
    let stopped = store.load("forge-run-1").unwrap().pop().unwrap();
    drop(store);
    let connection = rusqlite::Connection::open(dir.path().join("forge.db")).unwrap();
    let mut tail = vec![(
        EventType::OperatorCommanded,
        json!({"command_id": id, "command": word, "operator": "looper", "args": {}}),
    )];
    if disposed {
        tail.push((
            EventType::OperatorRejected,
            json!({"command_id": id, "operator": "looper", "reason": "command_not_allowed"}),
        ));
    }
    brokkr_store::test_support::plant_chained(&connection, "forge-run-1", &stopped, &tail).unwrap();
    drop(connection);
    let db = dir.path().join("forge.db");
    let mut store = Store::open(&db).unwrap();
    let before = store.load("forge-run-1").unwrap().len();
    let (receipts, report) = sync_word(&mut store, now, id, word, "redelivered");
    let receipt = receipts
        .into_iter()
        .next()
        .expect("the bridge acknowledged its one command");
    (store, receipt, before, stopped.seq + 1, report)
}

#[test]
fn sync_refuses_every_registration_and_authority_mismatch() {
    let (manifest, _, now) = fixture();

    let (_, mut unbound) = store_with_manifest(&json!({"bundle_name": "fast"}), "r");
    assert!(matches!(
        Bridge::new(MockTransport::default()).sync_once(&mut unbound, "r", now, 0),
        Err(BridgeError::UnboundRun)
    ));

    let (_, mut wrong_run) = store_with_manifest(&manifest, "different-run");
    assert!(matches!(
        Bridge::new(MockTransport::default()).sync_once(&mut wrong_run, "different-run", now, 0),
        Err(BridgeError::RegistrationMismatch)
    ));

    for state in [
        RegistrationState {
            registration_id: "wrong-registration".into(),
            status: "active".into(),
            last_forge_sequence: 0,
            last_event_hash: ZERO_HASH.into(),
        },
        RegistrationState {
            registration_id: "registration-1".into(),
            status: "active".into(),
            last_forge_sequence: 1,
            last_event_hash: ZERO_HASH.into(),
        },
        RegistrationState {
            registration_id: "registration-1".into(),
            status: "terminal".into(),
            last_forge_sequence: 0,
            last_event_hash: ZERO_HASH.into(),
        },
        RegistrationState {
            registration_id: "registration-1".into(),
            status: "revoked".into(),
            last_forge_sequence: 0,
            last_event_hash: ZERO_HASH.into(),
        },
    ] {
        let (_, mut store) = store_with_manifest(&manifest, "forge-run-1");
        if state.status == "terminal" {
            store
                .append_next(
                    "forge-run-1",
                    EventType::RunCompleted,
                    json!({}),
                    None,
                    None,
                )
                .unwrap();
        }
        let error = Bridge::new(MockTransport {
            state: Some(state),
            ..Default::default()
        })
        .sync_once(&mut store, "forge-run-1", now, 0)
        .unwrap_err();
        assert!(matches!(
            error,
            BridgeError::RegistrationMismatch | BridgeError::AuthorityInactive(_)
        ));
    }
}

#[test]
fn command_application_errors_propagate_and_command_events_can_replay() {
    let (manifest, _, now) = fixture();
    let (_, mut malformed) = store_with_manifest(&manifest, "forge-run-1");
    let invalid = malformed
        .append_next(
            "forge-run-1",
            EventType::PhaseEntered,
            json!({"phase":"work"}),
            None,
            None,
        )
        .unwrap();
    let transport = MockTransport {
        commands: vec![ProducerCommand {
            cursor: 1,
            id: "command-invalid".into(),
            command: "stop".into(),
            expected_forge_sequence: invalid.seq,
            expected_event_hash: invalid.event_hash,
            actor: "operator".into(),
            reason: "stop".into(),
        }],
        ..Default::default()
    };
    assert!(matches!(
        Bridge::new(transport).sync_once(&mut malformed, "forge-run-1", now, 0),
        Err(BridgeError::Runtime(_))
    ));

    let (_, mut parked) = store_with_manifest(&manifest, "forge-run-1");
    park(&mut parked);
    let (head_seq, head_hash) = parked.head_hash("forge-run-1").unwrap();
    let transport = MockTransport {
        commands: vec![ProducerCommand {
            cursor: 1,
            id: "command-replayed".into(),
            command: "stop".into(),
            expected_forge_sequence: head_seq,
            expected_event_hash: head_hash,
            actor: "operator".into(),
            reason: "stop".into(),
        }],
        replay_all: true,
        ..Default::default()
    };
    let report = Bridge::new(transport)
        .sync_once(&mut parked, "forge-run-1", now, 0)
        .unwrap();
    assert!(report.replayed >= 2);
}

#[test]
fn sync_replays_and_receipts_cover_rejected_and_cursor_refusals() {
    let (manifest, _, now) = fixture();
    let (_, mut store) = store_with_manifest(&manifest, "forge-run-1");
    let appended = store
        .append_next(
            "forge-run-1",
            EventType::RunCompleted,
            json!({}),
            None,
            None,
        )
        .unwrap();
    let replay =
        normalize_event(&dispatch_from_run(&manifest).unwrap().unwrap(), &appended).unwrap();
    let report = Bridge::new(MockTransport {
        events: vec![replay],
        ..Default::default()
    })
    .sync_once(&mut store, "forge-run-1", now, 0)
    .unwrap();
    assert_eq!(report.replayed, 1);

    let (_, mut store) = store_with_manifest(&manifest, "forge-run-1");
    park(&mut store);
    let error = Bridge::new(MockTransport {
        commands: ["first", "duplicate"]
            .into_iter()
            .map(|id| ProducerCommand {
                cursor: 1,
                id: id.into(),
                command: "stop".into(),
                expected_forge_sequence: 99,
                expected_event_hash: "f".repeat(64),
                actor: "user:operator".into(),
                reason: "duplicate cursor".into(),
            })
            .collect(),
        ..Default::default()
    })
    .sync_once(&mut store, "forge-run-1", now, 0)
    .unwrap_err();
    assert!(
        matches!(error, BridgeError::RegistrationMismatch),
        "unexpected error: {error:?}"
    );

    let (_, mut store) = store_with_manifest(&manifest, "forge-run-1");
    park(&mut store);
    let transport = MockTransport {
        commands: vec![ProducerCommand {
            cursor: 1,
            id: "stale-command".into(),
            command: "stop".into(),
            expected_forge_sequence: 99,
            expected_event_hash: "f".repeat(64),
            actor: "user:operator".into(),
            reason: "stale".into(),
        }],
        ..Default::default()
    };
    let mut bridge = Bridge::new(transport);
    bridge.sync_once(&mut store, "forge-run-1", now, 0).unwrap();
    let transport = bridge.into_transport();
    assert_eq!(transport.receipts[0].outcome, "rejected");
    assert!(transport.receipts[0].reason.is_some());
}

/// S1: a reserved word is ANSWERED, not failed. `repair` at cursor 1 used
/// to make `sync_once` return `Err(ReservedCommand)` before the receipt,
/// so the cursor never advanced and the `stop` at cursor 2 never ran. It
/// is now a rejected receipt at the head it found, nothing is journaled,
/// and the word behind it is applied.
#[test]
fn a_reserved_word_is_answered_and_the_command_behind_it_runs() {
    let (manifest, _, now) = fixture();
    let (_, mut store) = store_with_manifest(&manifest, "forge-run-1");
    park(&mut store);
    let (seq, hash) = store.head_hash("forge-run-1").unwrap();
    let commands = [("reserved", "repair"), ("stop-behind", "stop")]
        .into_iter()
        .enumerate()
        .map(|(at, (id, word))| ProducerCommand {
            cursor: at as u64 + 1,
            id: id.into(),
            command: word.into(),
            expected_forge_sequence: seq,
            expected_event_hash: hash.clone(),
            actor: "operator".into(),
            reason: "please".into(),
        })
        .collect();
    let mut bridge = Bridge::new(MockTransport {
        commands,
        ..Default::default()
    });
    let report = bridge
        .sync_once(&mut store, "forge-run-1", now, 0)
        .expect("a reserved word is answered, never a failed sync");
    assert_eq!(report.commands, 2, "both commands were read");
    assert_eq!(report.last_command_cursor, 2, "the cursor advanced");
    let transport = bridge.into_transport();
    assert_eq!(transport.receipts.len(), 2, "both commands were answered");
    assert_eq!(transport.receipts[0].outcome, "rejected");
    assert_eq!(
        transport.receipts[0].reason.as_deref(),
        Some("reserved_command"),
        "the receipt's reason names the reserved word"
    );
    assert_eq!(transport.receipts[1].outcome, "accepted");
    let events = store.load("forge-run-1").unwrap();
    assert!(
        !events.iter().any(|event| {
            event.payload.get("command").and_then(Value::as_str) == Some("repair")
        }),
        "the reserved word is not journaled"
    );
    assert_eq!(
        brokkr_core::fold::fold(&events).unwrap().run,
        brokkr_core::fold::Run::Running(brokkr_core::fold::Cursor::Stop),
        "the stop queued behind the reserved word was accepted and rides to its boundary"
    );
}

/// S1: a redelivery answers with the receipt its command id already
/// holds, before the word is judged. An older binary journaled the word
/// and rejected it; this delivery must return that rejection, not refuse
/// the redelivered word again.
#[test]
fn a_redelivered_reserved_word_returns_the_receipt_it_holds() {
    let (store, receipt, before, word_seq, report) = redelivery("repair", "old-repair", true);
    assert_eq!(receipt.outcome, "rejected");
    assert_eq!(
        receipt.reason.as_deref(),
        Some("command_not_allowed"),
        "the receipt the older binary journaled, not a fresh reserved-word refusal"
    );
    assert_eq!(
        store.load("forge-run-1").unwrap().len(),
        before,
        "a redelivery writes nothing"
    );
    assert_eq!(
        report.last_command_cursor, 1,
        "the cursor advances even when the receipt is the journal's"
    );
    assert_eq!(
        brokkr_core::fold::fold(&store.load("forge-run-1").unwrap()).unwrap_err(),
        brokkr_core::fold::FoldError::AfterTerminal { seq: word_seq },
        "the old word is an unrepaired late tail, never a bad repair record"
    );
}

/// R1: a reserved word an older binary journaled with NO disposition (the
/// crash window between its command and its rejection) is answered from
/// the journal with the reserved refusal, the cursor advances, and
/// nothing is written for it.
#[test]
fn a_redelivered_undisposed_reserved_word_is_answered_and_writes_nothing() {
    for word in ["repair", "settle", "classify", "supersede"] {
        let id = format!("old-{word}");
        let (store, receipt, before, _, report) = redelivery(word, &id, false);
        assert_eq!(receipt.outcome, "rejected", "{word}");
        assert_eq!(
            receipt.reason.as_deref(),
            Some(brokkr_core::fold::ReceiptReason::ReservedCommand.word()),
            "{word}: the receipt is the reserved refusal"
        );
        assert_eq!(
            store.load("forge-run-1").unwrap().len(),
            before,
            "{word} wrote nothing"
        );
        assert_eq!(
            report.last_command_cursor, 1,
            "{word}: the cursor advances so the words behind it run"
        );
    }
}

/// M1: a NON-reserved word an older binary journaled with no disposition
/// after the terminal event is a late word too. Its redelivery is
/// answered from the journal with the fold's own refusal, the cursor
/// advances, and nothing is written — the replay's incomplete-command
/// rejection is for a word that is still the pending command it was.
#[test]
fn a_redelivered_undisposed_late_word_is_answered_and_writes_nothing() {
    let (store, receipt, before, _, report) = redelivery("dance", "old-dance", false);
    assert_eq!(receipt.outcome, "rejected");
    assert_eq!(
        receipt.reason.as_deref(),
        Some(brokkr_core::fold::Refusal::AfterTerminal.word()),
        "the receipt is the late word's own refusal"
    );
    assert_eq!(
        store.load("forge-run-1").unwrap().len(),
        before,
        "the late word's redelivery wrote nothing"
    );
    assert_eq!(
        report.last_command_cursor, 1,
        "the cursor advances so the words behind it run"
    );
}

/// INFO c's terminal rule, at the door: a word the engine does not know
/// on a terminal run is answered and writes nothing, so the bridge never
/// leaves a late tail a remote caller chose.
#[test]
fn a_dance_word_on_a_terminal_run_is_answered_and_writes_nothing() {
    let (manifest, _, now) = fixture();
    let (_dir, mut store) = store_with_manifest(&manifest, "forge-run-1");
    stopped_at_five(&mut store, "forge-run-1");
    let before = store.load("forge-run-1").unwrap().len();
    let (receipts, report) = sync_word(&mut store, now, "dance", "dance", "please");
    assert_eq!(receipts[0].outcome, "rejected");
    assert_eq!(
        receipts[0].reason.as_deref(),
        Some(brokkr_core::fold::Refusal::CommandNotAllowed.word())
    );
    assert_eq!(report.last_command_cursor, 1, "the cursor advances");
    let events = store.load("forge-run-1").unwrap();
    assert_eq!(events.len(), before, "the word is answered, not journaled");
    assert_eq!(
        brokkr_core::fold::fold(&events).unwrap().run,
        brokkr_core::fold::Run::Stopped,
        "the terminal run still folds"
    );
}

#[test]
fn sync_refuses_a_transport_whose_origin_is_not_the_sealed_audience() {
    // The audience rule belongs to the bridge, not to one transport: a
    // transport that delivers anywhere else is refused before it is
    // asked to register, so no registration and no event leaves.
    let (manifest, _, now) = fixture();
    for origin in [
        "http://127.0.0.1:1",
        "https://dogfood.feedback-loop.ai.attacker.example",
        "https://dogfood.feedback-loop.ai/elsewhere",
        "",
    ] {
        let (_, mut store) = store_with_manifest(&manifest, "forge-run-1");
        let mut bridge = Bridge::new(MockTransport {
            origin: Some(origin.into()),
            ..Default::default()
        });
        let error = bridge
            .sync_once(&mut store, "forge-run-1", now, 0)
            .unwrap_err();
        assert!(
            matches!(error, BridgeError::AudienceMismatch),
            "{origin}: {error}"
        );
        let transport = bridge.into_transport();
        assert_eq!(transport.registrations, 0, "{origin}: registered anyway");
        assert!(transport.events.is_empty(), "{origin}: submitted anyway");
    }
}

#[test]
fn a_submission_refused_after_registration_is_the_syncs_refusal() {
    // The submission round runs after the registration it submits under:
    // a transport refusing an event ends the sync with the transport's own
    // words, and no command round runs (#288 slice T moved the round into
    // `submit_pending`; its refusal still reaches the caller).
    let (manifest, _, now) = fixture();
    let (_, mut store) = store_with_manifest(&manifest, "forge-run-1");
    store
        .append_next(
            "forge-run-1",
            EventType::RunStarted,
            json!({"manifest": {}}),
            None,
            None,
        )
        .unwrap();
    let mut bridge = Bridge::new(MockTransport {
        refuse_submit: Some("the producer refused the event".into()),
        ..Default::default()
    });
    let error = bridge
        .sync_once(&mut store, "forge-run-1", now, 0)
        .unwrap_err();
    assert!(
        matches!(&error, BridgeError::Transport(message) if message == "the producer refused the event"),
        "{error}"
    );
    let transport = bridge.into_transport();
    assert_eq!(transport.registrations, 1, "it registered first");
    assert!(transport.events.is_empty(), "nothing was submitted");
    assert!(transport.receipts.is_empty(), "no command round ran");
}

#[test]
fn sync_admits_the_sealed_audience_with_or_without_a_trailing_slash() {
    let (manifest, _, now) = fixture();
    for origin in [FIXTURE_AUDIENCE.to_string(), format!("{FIXTURE_AUDIENCE}/")] {
        let (_, mut store) = store_with_manifest(&manifest, "forge-run-1");
        let mut bridge = Bridge::new(MockTransport {
            origin: Some(origin.clone()),
            ..Default::default()
        });
        bridge
            .sync_once(&mut store, "forge-run-1", now, 0)
            .unwrap_or_else(|error| panic!("{origin}: {error}"));
        assert_eq!(bridge.into_transport().registrations, 1);
    }
}

#[test]
fn effort_and_reasoning_tokens_are_forwarded_and_fields_outside_the_vocabulary_stay_withheld() {
    // `effort` and `reasoning_output_tokens` are named by the typed
    // checkpoint the vocabulary is derived from (#346), so they leave.
    // `cache_write_5m_tokens` and `cache_write_1h_tokens` are withheld by
    // name: forwarding them is a change to the consumer's contract, ruled
    // on its side, and this pins it.
    let checkpoint = json!({
        "step": "seat-turn",
        "input_tokens": 12,
        "output_tokens": 40,
        "effort": "high",
        "reasoning_output_tokens": 34,
        "cache_write_tokens": 80,
        "cache_write_5m_tokens": 30,
        "cache_write_1h_tokens": 50,
    });
    let safe = safe_checkpoint(&checkpoint);
    assert_eq!(
        safe,
        json!({"step": "seat-turn", "input_tokens": 12, "output_tokens": 40,
               "effort": "high", "reasoning_output_tokens": 34, "cache_write_tokens": 80})
    );
    let usage = observed_usage(&json!({"checkpoint": checkpoint}));
    assert_eq!(
        usage,
        json!({"input_tokens": 12, "output_tokens": 40, "cache_write_tokens": 80})
    );
    // A checkpoint the typed record cannot read leaves nothing.
    assert_eq!(
        safe_checkpoint(&json!({"step": "seat-turn", "outcome": "maybe"})),
        json!({"state":"withheld", "reason":"no-policy-permitted-checkpoint-fields"})
    );
}
