//! Decision 0148, 0156 and 0183. Each column runs the same rows against a
//! fresh journal. Read the backing store independently of the writer, even
//! for a served journal. See docs/store-backend-matrix.md.

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use brokkr_core::envelope::{ChainError, EventEnvelope, EventType};
use brokkr_core::Held;
use brokkr_hands::secret::{store_set, STORE_TOKEN_NAME};
use brokkr_runtime::EngineError;
use brokkr_store::ports::{
    parse_clock, ClaimLease, ClaimOutcome, CooldownLockCheck, CooldownPorts, CooldownStore,
    CoordinationStore, DynJournal, EventLog, Journal, LockProofLost, NewEvent, OwnedSqlitePorts,
    ProbeHolds, ProjectionStore, ProviderLifts, RunStarter, SqliteProjectionStore,
};
use brokkr_store::{
    CooldownAppend, CooldownRound, EffectLifts, EntryState, Generation, NewEntry, NewLiftGrant,
    ProbeHold, QueueRefusal, RoundAppend, Store, StoreError,
};
use brokkr_store_http::{Endpoint, HttpStoreError, Ports, Scope, Server, ServerConfig, Token};
use brokkr_store_pg::test_support::{
    claim_admitting, fixtures::rate_limited_wait_payload, sample_manifest, MockPgServer,
};
use brokkr_store_pg::{PgClient, PgConfig};
use serde_json::json;

use crate::store_target::http::RemoteJournal;
use crate::store_target::journal::{open_port_journal_store, PortTarget};
use crate::store_target::FsStorePaths;
use crate::tests::env_guard::EnvGuard;
use crate::Exit;

#[path = "../../../../../../tests/support/live_pg.rs"]
mod live_pg;
#[path = "../../../../../../tests/support/live_pg_schema.rs"]
mod live_pg_schema;

const NOW: &str = "2026-12-10T00:00:00Z";
const RUN: &str = "run-matrix";
const TOKEN: &str = "matrix-token-0123456789";

type Writer<'a> = Journal<&'a dyn EventLog, &'a dyn ProjectionStore, &'a dyn CoordinationStore>;

enum Backing {
    Sqlite(PathBuf),
    Fs(PathBuf),
    Postgres(PgConfig),
}

enum Open {
    Sqlite(Box<OwnedSqlitePorts>),
    Ports(DynJournal),
}

impl Backing {
    fn open(&self) -> Open {
        match self {
            Self::Sqlite(path) => {
                Open::Sqlite(Box::new(OwnedSqlitePorts::new(Store::open(path).unwrap())))
            }
            Self::Fs(root) => Open::port(&PortTarget::Fs(root.clone())),
            Self::Postgres(config) => Open::port(&PortTarget::Postgres(config.clone())),
        }
    }
}

impl Open {
    fn port(target: &PortTarget) -> Self {
        Self::Ports(open_port_journal_store(target).unwrap())
    }

    fn ports(&self) -> Ports<'_> {
        match self {
            Self::Sqlite(sqlite) => Ports {
                event_log: sqlite.as_ref(),
                projections: sqlite.as_ref(),
                coordination: sqlite.as_ref(),
            },
            Self::Ports(journal) => Ports {
                event_log: journal.event_log().as_ref(),
                projections: journal.projections().as_ref(),
                coordination: journal.coordination().as_ref(),
            },
        }
    }

    fn journal(&self) -> Writer<'_> {
        let p = self.ports();
        Journal::new(p.event_log, p.projections, p.coordination).unwrap()
    }
}

#[derive(Clone, Copy)]
enum Access {
    Direct,
    Http,
}

struct Matrix<'a> {
    backing: &'a Backing,
    target: Option<PortTarget>,
    writer: Writer<'a>,
    reader: Writer<'a>,
    workspace: &'a Path,
}

fn contract(backing: Backing, access: Access) {
    let dir = tempfile::tempdir().unwrap();
    let mut env = EnvGuard::lock();
    let workspace = dir.path();
    env.set("HOME", workspace);
    env.set("USER", "op");
    let reader = backing.open();
    let exercise = |writer: &Open, target| {
        let matrix = Matrix {
            backing: &backing,
            target,
            writer: writer.journal(),
            reader: reader.journal(),
            workspace,
        };
        matrix.origin_host();
        matrix.claims();
        matrix.lost_writer();
        matrix.stale_head();
        matrix.rollback();
        matrix.pending_cooldown();
        matrix.fenced_rollback();
        matrix.probe_hold();
        matrix.round();
        matrix.lifts();
        matrix.operator_lift();
        matrix.operators();
        matrix.projection_failure();
    };
    match access {
        Access::Direct => {
            let target = match &backing {
                Backing::Sqlite(_) => None,
                Backing::Fs(root) => Some(PortTarget::Fs(root.clone())),
                Backing::Postgres(cfg) => Some(PortTarget::Postgres(cfg.clone())),
            };
            exercise(&backing.open(), target);
        }
        Access::Http => {
            let secrets = workspace.join("secrets.env");
            store_set(&secrets, STORE_TOKEN_NAME, TOKEN).unwrap();
            let config = ServerConfig::new(vec![(Scope::Admin, Token::new(TOKEN.into()).unwrap())]);
            let server = Server::with_ports(backing.open(), Open::ports, config).unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let remote =
                RemoteJournal::open(workspace, Endpoint::parse(&url).unwrap(), Some(&secrets))
                    .unwrap();
            let stop = AtomicBool::new(false);
            thread::scope(|scope| {
                scope.spawn(|| server.serve(&listener, &stop));
                let target = PortTarget::Http(remote);
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    exercise(&Open::port(&target), Some(target));
                }));
                stop.store(true, Ordering::SeqCst);
                if let Err(panic) = result {
                    std::panic::resume_unwind(panic);
                }
            });
        }
    }
}

fn local(access: Access, sqlite: bool) {
    let dir = tempfile::tempdir().unwrap();
    let backing = if sqlite {
        Backing::Sqlite(dir.path().join("forge.db"))
    } else {
        Backing::Fs(dir.path().to_owned())
    };
    contract(backing, access);
}

fn postgres(access: Access) {
    let pg = MockPgServer::start();
    contract(Backing::Postgres(pg.config()), access);
    let base = {
        let _env = EnvGuard::lock();
        live_pg::live_pg_config()
    };
    if let Some(base) = base {
        let (_schema, config) = live_pg_schema::ScratchSchemaGuard::create(&base, "matrix");
        contract(Backing::Postgres(config), access);
        println!("created live schema on port {}", base.port);
    }
}

#[test]
fn sqlite() {
    local(Access::Direct, true);
}
#[test]
fn fs() {
    local(Access::Direct, false);
}
#[test]
fn pg() {
    postgres(Access::Direct);
}
#[test]
fn http_sqlite() {
    local(Access::Http, true);
}
#[test]
fn http_fs() {
    local(Access::Http, false);
}
#[test]
fn http_pg() {
    postgres(Access::Http);
}

// The live run uses a private schema per column, including on unwind.
fn start() -> NewEvent<'static> {
    NewEvent {
        event_type: EventType::RunStarted,
        payload: json!({"feature": "matrix", "manifest": sample_manifest("matrix")}),
        causation_id: None,
        attempt_id: None,
        ts: NOW,
    }
}

fn phase(name: &str) -> NewEvent<'_> {
    NewEvent {
        event_type: EventType::PhaseEntered,
        payload: json!({"phase": name}),
        causation_id: None,
        attempt_id: None,
        ts: NOW,
    }
}

fn after(first: &EventEnvelope, event: NewEvent<'_>) -> EventEnvelope {
    event.seal(
        &first.run_id,
        first.seq + 1,
        format!("ev-{}-{}", first.run_id, first.seq + 1),
        &first.event_hash,
    )
}

impl Matrix<'_> {
    fn events(&self, run: &str, expected: &[EventEnvelope]) {
        let stored = self.reader.load_verified(run).unwrap();
        assert_eq!(
            brokkr_store::ports::export_canonical_ndjson(&stored).unwrap(),
            brokkr_store::ports::export_canonical_ndjson(expected).unwrap(),
            "{run}"
        );
        let tip = expected.last().unwrap();
        assert_eq!(
            self.reader.head(run).unwrap(),
            (tip.seq, tip.event_hash.clone())
        );
    }

    fn origin_host(&self) {
        let manifest = sample_manifest("matrix");
        let keeps = !matches!(self.backing, Backing::Fs(_));
        for (run, origin) in [("run-unknown", None), ("run-foreign", Some("foreign-host"))] {
            let first = start().seal(
                run,
                1,
                format!("ev-{run}"),
                brokkr_core::canonical::ZERO_HASH,
            );
            let starter = RunStarter {
                lease: None,
                origin,
            };
            self.writer
                .event_log()
                .create_run_from(run, &manifest, std::slice::from_ref(&first), starter)
                .unwrap();
            let expected = origin.filter(|_| keeps).map(str::to_owned);
            assert_eq!(
                self.reader.event_log().run_origin_host(run).unwrap(),
                expected
            );
            assert_eq!(
                self.writer.event_log().run_origin_host(run).unwrap(),
                expected
            );
            assert!(!self.writer.started_here(run).unwrap());
            self.events(run, &[first]);
        }
        let first = self
            .writer
            .start_run("run-here", &manifest, start())
            .unwrap();
        assert_eq!(self.writer.started_here("run-here").unwrap(), keeps);
        assert_eq!(self.reader.started_here("run-here").unwrap(), keeps);
        self.events("run-here", &[first]);
    }

    fn claims(&self) {
        let c = self.writer.coordination();
        let db = self.reader.coordination();
        let generation = c.dispatch_hold(7).unwrap();
        assert_eq!(generation, Generation(1));
        let entry = c
            .enqueue(
                &NewEntry {
                    payload: "{}",
                    priority: 0,
                    waits: &[],
                },
                NOW,
            )
            .unwrap();
        let ClaimOutcome::Claimed(claim) = claim_admitting(*c, "worker", NOW).unwrap() else {
            panic!("first claim must launch");
        };
        assert_eq!(
            (claim.id, claim.generation, claim.worker.as_str()),
            (entry, generation, "worker")
        );
        let row = db.queue_entry(entry).unwrap();
        assert_eq!(row.state, EntryState::Launching);
        let retry = claim_admitting(*c, "worker", NOW);
        assert!(
            matches!(retry, Err(StoreError::Queue(QueueRefusal::InFlight(id))) if id == entry),
            "{retry:?}"
        );
        let duplicate = claim_admitting(*c, "other", NOW);
        match self.backing {
            Backing::Postgres(_) => assert_eq!(duplicate.unwrap(), ClaimOutcome::Empty),
            Backing::Sqlite(_) | Backing::Fs(_) => assert!(
                matches!(duplicate,
                Err(StoreError::Queue(QueueRefusal::InFlight(id))) if id == entry),
                "{duplicate:?}"
            ),
        }
        assert_eq!(db.list_queue().unwrap(), [row]);
        assert!(db.claim_lease_stands(entry, "worker", generation).unwrap());
        let lease = ClaimLease {
            entry,
            worker: "worker",
            generation,
        };
        let manifest = sample_manifest("matrix");
        let first = self
            .writer
            .start_run_fenced("run-claim", &manifest, start(), lease)
            .unwrap();
        assert_eq!(
            self.reader
                .event_log()
                .run_claim_lease("run-claim")
                .unwrap()
                .as_deref(),
            Some("1:worker")
        );
        assert!(
            matches!(self.writer.start_run_fenced("run-claim", &manifest, start(), lease),
            Err(StoreError::RunExists(run)) if run == "run-claim")
        );
        c.queue_link_port(entry, "worker", generation, "run-claim", "started")
            .unwrap();
        assert_eq!(
            db.queue_entry(entry).unwrap().state,
            EntryState::Claimed {
                run: "run-claim".into(),
                merged: false
            }
        );
        assert!(!db.claim_lease_stands(entry, "worker", generation).unwrap());
        assert!(matches!(
            self.writer
                .start_run_fenced("run-lost", &manifest, start(), lease),
            Err(StoreError::Queue(QueueRefusal::Superseded(Generation(1))))
        ));
        assert!(
            matches!(self.reader.head("run-lost"), Err(StoreError::RunNotFound(run)) if run == "run-lost")
        );
        self.events("run-claim", &[first]);
    }

    fn lost_writer(&self) {
        let run = "run-writer";
        let first = self
            .writer
            .start_run(run, &sample_manifest("matrix"), start())
            .unwrap();
        let result = self.writer.coordination().append_clear_fenced_checked(
            run,
            &[("openai", "responses")],
            parse_clock(NOW).unwrap(),
            &mut |_, _| panic!("no pending writer"),
            CooldownLockCheck::Lost,
            &mut || self.writer.append_event(run, phase("fenced")),
        );
        if matches!(self.backing, Backing::Postgres(_)) {
            // PostgreSQL uses route locks and never takes the cooldown append lock.
            let written = result.unwrap();
            assert_eq!(written.payload, json!({"phase": "fenced"}));
            self.events(run, &[first, written]);
        } else {
            let StoreError::Io(io) = result.unwrap_err() else {
                panic!("expected lost lock proof")
            };
            let source = io.get_ref().unwrap();
            if matches!(self.target, Some(PortTarget::Http(_))) {
                assert!(matches!(
                    source.downcast_ref::<HttpStoreError>(),
                    Some(HttpStoreError::LockLost("append-envelopes"))
                ));
            } else {
                assert!(source.is::<LockProofLost>());
            }
            self.events(run, &[first]);
        }
    }

    fn stale_head(&self) {
        let first = self
            .writer
            .start_run("run-head", &sample_manifest("matrix"), start())
            .unwrap();
        let second = self
            .reader
            .append_event("run-head", phase("winner"))
            .unwrap();
        let result = self
            .writer
            .append_if_head("run-head", (1, &first.event_hash), phase("stale"));
        assert!(
            matches!(
                result,
                Err(StoreError::HeadMoved {
                    expected_seq: 1,
                    found_seq: 2
                })
            ),
            "{result:?}"
        );
        self.events("run-head", &[first, second]);
    }

    fn rollback(&self) {
        let first = self
            .writer
            .start_run("run-rollback", &sample_manifest("matrix"), start())
            .unwrap();
        let second = after(&first, phase("valid"));
        let mut third = after(&second, phase("broken"));
        third.event_hash.clear();
        let result = self.writer.append_envelopes_if_head(
            "run-rollback",
            (1, &first.event_hash),
            &[second, third],
        );
        assert!(
            matches!(
                result,
                Err(StoreError::Chain(ChainError::BadHash { seq: 3 }))
            ),
            "{result:?}"
        );
        self.events("run-rollback", &[first]);
    }
}

impl Matrix<'_> {
    fn pending_cooldown(&self) {
        let c = self.writer.coordination();
        let db = self.reader.coordination();
        let first = self
            .writer
            .start_run(RUN, &sample_manifest("matrix"), start())
            .unwrap();
        let wait = after(
            &first,
            NewEvent {
                event_type: EventType::EffectFailed,
                payload: rate_limited_wait_payload(),
                causation_id: None,
                attempt_id: Some("att-1"),
                ts: NOW,
            },
        );
        // The writer died between publishing the wait and syncing the queue.
        c.mark_cooldown_pending_writer(RUN, 2, "abandoned").unwrap();
        self.writer
            .event_log()
            .append_envelopes(RUN, (1, &first.event_hash), std::slice::from_ref(&wait))
            .unwrap();
        let pending = db.pending_cooldown_runs().unwrap();
        let before = db.cooldown_rounds(RUN, 2, "").unwrap();
        let inserted = self.writer.sync_pending_cooldowns().unwrap();
        if matches!(self.backing, Backing::Postgres(_)) {
            assert_eq!(pending, []);
            assert_eq!(before.len(), 1);
            assert_eq!(inserted, 0);
        } else {
            assert_eq!(pending, [(RUN.to_owned(), 2)]);
            assert_eq!(before, []);
            assert_eq!(inserted, 1);
        }
        assert_eq!(db.pending_cooldown_runs().unwrap(), []);
        assert_eq!(self.writer.sync_pending_cooldowns().unwrap(), 0);
        let rows = db.cooldown_rounds(RUN, 2, "").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(db.active_cooldowns(NOW).unwrap(), rows);
        assert_eq!(
            (
                rows[0].provider.as_str(),
                rows[0].route.as_str(),
                rows[0].rounds
            ),
            ("openai", "responses", 1)
        );
        assert_eq!(
            rows[0].until_at,
            parse_clock("2027-01-16T00:00:00Z").unwrap()
        );
        self.events(RUN, &[first, wait]);
    }

    fn probe_hold(&self) {
        let c = CooldownPorts::new(*self.writer.coordination());
        let db = self.reader.coordination();
        let before = self.reader.load_verified(RUN).unwrap();
        let now = parse_clock("2027-01-17T00:00:00Z").unwrap();
        let hold = ProbeHold {
            run_id: RUN,
            effect_id: "fx-1",
            attempt_id: "att-p1",
            site: "",
            rounds: 1,
            provider: "openai",
            route: "responses",
            deadline: now,
        };
        let result = c.hold_probe(&hold, None, now);
        let attempts = ["att-p1".to_string()];
        if matches!(self.target, Some(PortTarget::Http(_)))
            || matches!(self.backing, Backing::Postgres(_))
        {
            assert!(
                matches!(result, Err(StoreError::Queue(QueueRefusal::ProbeHoldUnstorable(ref unwritten)))
                if unwritten.run_id == RUN && unwritten.provider == "openai" && unwritten.route == "responses"),
                "{result:?}"
            );
        } else {
            let held = result.unwrap();
            assert!(matches!(db.check_probe_holds(RUN, &attempts),
                Err(StoreError::Queue(QueueRefusal::ProbeHoldUnsettled(ref row))) if row.run_id == RUN && row.attempt_id == "att-p1"));
            c.end_probe(Some(held), false, now).unwrap();
        }
        db.check_probe_holds(RUN, &attempts).unwrap();
        self.events(RUN, &before);
    }

    fn round(&self) {
        let c = CooldownPorts::new(*self.writer.coordination());
        let db = self.reader.coordination();
        let before = self.reader.load_verified(RUN).unwrap();
        let row = CooldownRound {
            run_id: RUN,
            event_seq: 2,
            site: "",
            provider: "openai",
            route: "responses",
            until_at: parse_clock("2027-01-16T00:00:10Z").unwrap(),
            reason: "429",
            retry_after_seconds: Some(10),
            rounds: 2,
            seconds: 10,
            ends: None,
        };
        let held = Held { max_seconds: 60 };
        let prior = db.cooldown_rounds(RUN, 2, "").unwrap();
        let result = c.append_round(row.clone(), Some(held)).unwrap();
        let rows = db.cooldown_rounds(RUN, 2, "").unwrap();
        let kinds = db.cooldown_held_rounds(RUN, 2, "").unwrap();
        if matches!(self.backing, Backing::Postgres(_)) {
            assert_eq!(result, RoundAppend::NoTable);
            assert_eq!(rows, prior);
            assert!(kinds.is_empty());
        } else {
            assert_eq!(result, RoundAppend::Written);
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[..1], prior);
            assert_eq!((rows[1].rounds, rows[1].until_at), (2, row.until_at));
            assert_eq!(kinds, [(2, held)].into());
        }
        self.events(RUN, &before);
    }

    fn lifts(&self) {
        let c = CooldownPorts::new(*self.writer.coordination());
        let db = self.reader.coordination();
        let before = self.reader.load_verified(RUN).unwrap();
        let grant = NewLiftGrant {
            command_id: "cmd-1",
            run_id: RUN,
            effect_id: "fx-1",
            site: "",
            rounds: 1,
            probe: "probe-1",
            provider: "openai",
            route: "responses",
            until_at: parse_clock("2027-01-16T00:00:00Z").unwrap(),
            operator: "op",
            reason: "quota restored",
        };
        let result = c.grant_lifts(std::slice::from_ref(&grant), parse_clock(NOW).unwrap());
        let stored = db.effect_lifts(RUN, "fx-1").unwrap();
        let handled = db.is_lift_handled(RUN, "cmd-1").unwrap();
        if matches!(self.backing, Backing::Postgres(_)) {
            assert!(
                matches!(result, Err(StoreError::Queue(QueueRefusal::LiftUnstorable))),
                "{result:?}"
            );
            assert_eq!(stored, EffectLifts::default());
            assert_eq!(db.lift_high_water().unwrap(), None);
            assert!(!handled);
        } else {
            let ids = result.unwrap();
            assert_eq!(stored.unconsumed.len(), 1);
            assert_eq!(ids, [stored.unconsumed[0].id]);
            assert_eq!(stored.unconsumed[0].probe, grant.probe);
            assert_eq!(stored.unconsumed[0].command_id, grant.command_id);
            assert_eq!(stored.unconsumed[0].run_id, RUN);
            assert_eq!(stored.unconsumed[0].effect_id, grant.effect_id);
            assert_eq!(stored.unconsumed[0].rounds, grant.rounds);
            assert_eq!(stored.unconsumed[0].until_at, grant.until_at);
            assert_eq!(db.lift_high_water().unwrap(), Some(ids[0].0));
            assert_eq!(stored.answered, []);
            assert!(handled);
        }
        self.events(RUN, &before);
    }

    fn held_wait(&self, run: &str) -> Vec<EventEnvelope> {
        let first = self
            .writer
            .start_run(run, &sample_manifest("matrix"), start())
            .unwrap();
        let entered = after(&first, phase("work"));
        let requested = after(
            &entered,
            NewEvent {
                event_type: EventType::EffectRequested,
                payload: json!({"effect_id": "fx-1", "phase": "work", "seat": "work"}),
                causation_id: Some(&entered.event_id),
                attempt_id: None,
                ts: NOW,
            },
        );
        let started = after(
            &requested,
            NewEvent {
                event_type: EventType::EffectStarted,
                payload: json!({"effect_id": "fx-1", "attempt_id": "att-1"}),
                causation_id: Some(&requested.event_id),
                attempt_id: Some("att-1"),
                ts: NOW,
            },
        );
        let failed = after(
            &started,
            NewEvent {
                event_type: EventType::EffectFailed,
                payload: json!({
                    "effect_id": "fx-1", "attempt_id": "att-1", "error": "429",
                    "waits": [{
                        "provider": "openai", "route": "responses", "words": "429",
                        "retry_after_seconds": 600, "seconds": 600, "until": "2099-01-01T00:00:00Z",
                        "rounds": 1, "held": true, "max_seconds": 60
                    }]
                }),
                causation_id: Some(&started.event_id),
                attempt_id: Some("att-1"),
                ts: NOW,
            },
        );
        let events = vec![first, entered, requested, started, failed];
        self.writer
            .append_envelopes_if_head(run, (1, &events[0].event_hash), &events[1..])
            .unwrap();
        self.writer.sync_pending_cooldowns().unwrap();
        let rounds = self
            .reader
            .coordination()
            .cooldown_rounds(run, 5, "")
            .unwrap();
        assert_eq!(rounds.len(), 1);
        assert_eq!(rounds[0].rounds, 1);
        events
    }

    fn operator_db(&self) -> PathBuf {
        match self.backing {
            Backing::Sqlite(db) if self.target.is_none() => db.clone(),
            _ => self.workspace.join("forge.db"),
        }
    }

    fn operator(
        &self,
        run: &str,
        command: &str,
        reason: &str,
    ) -> anyhow::Result<std::process::ExitCode> {
        let db = self.operator_db();
        let mut args = super::classifying(&db, None, None, None, None);
        args.command = command.into();
        args.run = run.into();
        args.reason = reason.into();
        super::super::dispatch_operator(self.workspace, args, self.target.as_ref())
    }

    fn operator_lift(&self) {
        let run = "run-lift";
        let mut expected = self.held_wait(run);
        let db = self.reader.coordination();
        let high_water = db.lift_high_water().unwrap();
        let reason = "quota restored";
        let result = self.operator(run, "retry", reason);
        let stored = db.effect_lifts(run, "fx-1").unwrap();
        if matches!(self.backing, Backing::Postgres(_)) {
            let error = result.unwrap_err();
            assert!(
                matches!(
                    error.downcast_ref::<EngineError>(),
                    Some(EngineError::Store(StoreError::Queue(
                        QueueRefusal::LiftUnstorable
                    )))
                ),
                "{error:?}"
            );
            assert_eq!(stored, EffectLifts::default());
            assert_eq!(high_water, None);
            assert_eq!(db.lift_high_water().unwrap(), None);
        } else {
            assert_eq!(
                result.unwrap(),
                std::process::ExitCode::from(Exit::Completed)
            );
            let events = self.reader.load_verified(run).unwrap();
            let [command, accepted] = &events[expected.len()..] else {
                panic!("expected a lift and its acceptance");
            };
            let [grant] = stored.unconsumed.as_slice() else {
                panic!("expected one lift grant");
            };
            assert_eq!(stored.answered, []);
            assert_eq!(db.lift_high_water().unwrap(), Some(grant.id.0));
            assert!(grant.id.0 > high_water.unwrap());
            assert!(db.is_lift_handled(run, &grant.command_id).unwrap());
            assert_eq!(grant.run_id, run);
            assert_eq!(grant.effect_id, "fx-1");
            assert_eq!(grant.site, "");
            assert_eq!(grant.rounds, 1);
            assert_eq!(grant.provider, "openai");
            assert_eq!(grant.route, "responses");
            assert_eq!(grant.until_at, parse_clock("2099-01-01T00:00:00Z").unwrap());
            assert_eq!(grant.operator, "op");
            assert_eq!(grant.reason, reason);
            assert!(!grant.probe.is_empty());
            assert_eq!(command.event_type, EventType::OperatorCommanded);
            assert_eq!(command.causation_id.as_ref(), Some(&expected[4].event_id));
            let args = if self.target.is_none() {
                json!({})
            } else {
                json!({"waiting_seq": 5, "rounds": {"": 1}, "planned_sites": [""]})
            };
            assert_eq!(
                command.payload,
                json!({"command": "lift", "command_id": grant.command_id, "operator": "op", "args": args})
            );
            assert_eq!(accepted.event_type, EventType::OperatorAccepted);
            assert_eq!(accepted.causation_id.as_ref(), Some(&command.event_id));
            assert_eq!(
                accepted.payload,
                json!({"command_id": grant.command_id, "operator": "op", "reason": reason})
            );
            expected.extend_from_slice(&events[5..]);
        }
        self.events(run, &expected);
    }

    fn operators(&self) {
        let db = self.operator_db();
        crate::tests::poisoned_store(&db, "quarantine");
        let mut store = Store::open(&db).unwrap();
        store
            .append_next(
                "quarantine",
                EventType::RunStopped,
                json!({"reason":"stopped"}),
                None,
                None,
            )
            .unwrap();
        let original = store.load("quarantine").unwrap();
        let tip = original.last().unwrap();
        // Give the selected journal and the fallback the same run name.
        // On a port, the CLI must refuse before looking at either chain.
        if self.target.is_some() {
            self.writer
                .start_run("quarantine", &sample_manifest("matrix"), start())
                .unwrap();
        }
        let before = self.reader.load_verified("quarantine").unwrap();
        for command in ["acknowledge", "settle"] {
            let result = self.operator("quarantine", command, "the operator named the ending");
            if let Some(target) = &self.target {
                let error = result.unwrap_err();
                use super::super::ports::OperatorRefusal;
                let refusal = OperatorRefusal::RequiresMonolithicSqlite {
                    verb: command.into(),
                    backend: target.display_flag(),
                };
                assert_eq!(error.downcast_ref::<OperatorRefusal>(), Some(&refusal));
                if command == "acknowledge" && matches!(target, PortTarget::Fs(_)) {
                    assert_eq!(error.to_string(), format!(
                        "operator 'acknowledge' is not supported on store backend {} (requires the monolithic SQLite journal; decision 0148)",
                        target.display_flag()));
                }
                assert_eq!(store.acknowledgement("quarantine").unwrap(), None);
            } else if command == "acknowledge" {
                assert_eq!(
                    result.unwrap(),
                    std::process::ExitCode::from(Exit::Completed)
                );
                let ack = store.acknowledgement("quarantine").unwrap().unwrap();
                assert_eq!(ack.seq, tip.seq);
                assert_eq!(ack.event_hash, tip.event_hash);
                assert_eq!(ack.reason, "the operator named the ending");
            } else {
                // The CLI prints skipped repair annotations even for settle.
                // Its refusal comes after the runtime has committed the record.
                let error = result.unwrap_err();
                assert!(
                    matches!(
                        error.downcast_ref::<brokkr_core::FoldError>(),
                        Some(brokkr_core::FoldError::BadRepair { seq: 8, .. })
                    ),
                    "{error:?}"
                );
                assert_eq!(store.acknowledgement("quarantine").unwrap(), None);
                let mut written = store.load("quarantine").unwrap();
                let event = written.pop().unwrap();
                assert_eq!(event.event_type, EventType::OperatorCommanded);
                assert_eq!(event.seq, tip.seq + 1);
                assert_eq!(event.previous_hash, tip.event_hash);
                assert_eq!(event.causation_id.as_deref(), Some(tip.event_id.as_str()));
                assert_eq!(event.payload["command"], "settle");
                assert_eq!(event.payload["args"]["run"], "quarantine");
                assert_eq!(event.payload["args"]["attempts"], json!([]));
                assert_eq!(
                    event.payload["args"]["reason"],
                    "the operator named the ending"
                );
                assert_eq!(
                    serde_json::to_vec(&written).unwrap(),
                    serde_json::to_vec(&original).unwrap()
                );
                written.push(event);
                self.events("quarantine", &written);
                continue;
            }
            assert_eq!(
                serde_json::to_vec(&store.load("quarantine").unwrap()).unwrap(),
                serde_json::to_vec(&original).unwrap()
            );
            self.events("quarantine", &before);
        }
    }

    fn fenced_rollback(&self) {
        let run = "run-fenced";
        let manifest = sample_manifest("matrix");
        let first = self.writer.start_run(run, &manifest, start()).unwrap();
        let routes = &[("openai", "responses")];
        let now = parse_clock(NOW).unwrap();
        let blocked = self.writer.append_clear_fenced(run, routes, now, &mut || {
            self.writer.append_event(run, phase("blocked"))
        });
        assert!(
            matches!(blocked, Err(StoreError::Queue(QueueRefusal::StartHeld(ref hold)))
            if hold.run_id == run && hold.provider == "openai" && hold.route == "responses"),
            "{blocked:?}"
        );
        self.events(run, std::slice::from_ref(&first));

        let clear = &[("openai", "other")];
        let other = after(&first, phase("other"));
        match self.backing {
            Backing::Sqlite(path) if self.target.is_none() => {
                self.sqlite_rollback(path, &first);
            }
            Backing::Sqlite(_) => {}
            Backing::Fs(_) | Backing::Postgres(_) => {
                self.stage_conflict(&manifest, &other);
            }
        }
        let response = self.writer.append_clear_fenced(run, clear, now, &mut || {
            self.writer.append_event(run, phase("fenced"))
        });
        let mut expected = vec![first];
        let error = response.unwrap_err();
        match (self.backing, &self.target) {
            // The SQLite ports share one connection. The append tries to
            // begin a transaction inside the coordination transaction.
            (Backing::Sqlite(_), None) => assert!(
                matches!(error, StoreError::Sqlite(rusqlite::Error::SqliteFailure(code, _))
                    if code.extended_code == rusqlite::ffi::SQLITE_ERROR),
                "{error:?}"
            ),
            (Backing::Sqlite(_), Some(PortTarget::Http(_))) => {
                assert_remote(&error, "append-envelopes");
            }
            (Backing::Postgres(_), Some(PortTarget::Postgres(_))) => {
                assert!(
                    matches!(error, StoreError::FencedAppendRolledBack { ref run_id, ref source }
                    if run_id == run && matches!(source.as_ref(), StoreError::DivergentEventLog { run_id } if run_id == run)),
                    "{error:?}"
                );
                self.assert_conflict(&other);
            }
            (Backing::Fs(_), Some(PortTarget::Fs(_) | PortTarget::Http(_)))
            | (Backing::Postgres(_), Some(PortTarget::Http(_))) => {
                self.assert_lag(run, &other, error);
                let committed = self.reader.load_verified(run).unwrap().pop().unwrap();
                assert_eq!(committed.seq, 2);
                assert_eq!(committed.event_type, EventType::PhaseEntered);
                assert_eq!(committed.payload, json!({"phase": "fenced"}));
                expected.push(committed);
            }
            (Backing::Sqlite(_), Some(PortTarget::Fs(_) | PortTarget::Postgres(_)))
            | (Backing::Fs(_), None | Some(PortTarget::Postgres(_)))
            | (Backing::Postgres(_), None | Some(PortTarget::Fs(_))) => {
                panic!("inconsistent matrix target")
            }
        }
        self.events(run, &expected);
    }

    fn sqlite_rollback(&self, path: &Path, first: &EventEnvelope) {
        let mut store = Store::open(path).unwrap();
        let db = rusqlite::Connection::open(path).unwrap();
        // FAIL preserves the insert until the surrounding transaction rolls back.
        db.execute_batch(
            "CREATE TRIGGER refuse_head BEFORE UPDATE OF head_seq ON run_summary
             BEGIN SELECT RAISE(FAIL, 'head refused'); END;",
        )
        .unwrap();
        let result = store.append_clear(
            CooldownAppend {
                run_id: &first.run_id,
                fenced: Some((1, &first.event_hash)),
                event_type: EventType::PhaseEntered,
                payload: json!({"phase": "fenced"}),
                causation_id: None,
                attempt_id: None,
            },
            &[("openai", "other")],
            parse_clock(NOW).unwrap(),
        );
        assert_trigger(&result.unwrap_err());
        db.execute_batch("DROP TRIGGER refuse_head").unwrap();
        self.events(&first.run_id, std::slice::from_ref(first));
    }

    fn stage_conflict(&self, manifest: &serde_json::Value, other: &EventEnvelope) {
        self.reader
            .projections()
            .apply_envelopes(&other.run_id, Some(manifest), std::slice::from_ref(other))
            .unwrap();
    }

    fn projection_failure(&self) {
        let run = "run-lag";
        let manifest = sample_manifest("matrix");
        let first = self.writer.start_run(run, &manifest, start()).unwrap();
        let other = after(&first, phase("other"));
        let actual = after(&first, phase("actual"));
        self.refuse_projection(&manifest, &other);
        let result = self.writer.append_envelopes_if_head(
            run,
            (1, &first.event_hash),
            std::slice::from_ref(&actual),
        );
        self.assert_lag(run, &other, result.unwrap_err());
        self.events(run, &[first, actual]);
    }

    fn refuse_projection(&self, manifest: &serde_json::Value, other: &EventEnvelope) {
        match self.backing {
            Backing::Sqlite(path) => {
                let db = rusqlite::Connection::open(path).unwrap();
                db.execute_batch(
                    "CREATE TRIGGER refuse_projection BEFORE UPDATE OF folded_seq ON run_summary
                    BEGIN SELECT RAISE(ABORT, 'projection refused'); END;",
                )
                .unwrap();
            }
            Backing::Fs(_) | Backing::Postgres(_) => {
                self.stage_conflict(manifest, other);
            }
        }
    }

    fn assert_lag(&self, run: &str, other: &EventEnvelope, error: StoreError) {
        let StoreError::ProjectionLag {
            run_id,
            committed_head: Some(head),
            source,
        } = error
        else {
            panic!("expected a committed projection lag: {error:?}");
        };
        assert_eq!(run_id, run);
        assert_eq!(*head, self.reader.head(run).unwrap());
        match self.backing {
            Backing::Sqlite(path) => {
                let db = rusqlite::Connection::open(path).unwrap();
                let row: (i64, i64) = db
                    .query_row(
                        "SELECT head_seq, folded_seq FROM run_summary WHERE run_id = ?1",
                        [run],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .unwrap();
                assert_eq!(row, (2, 1));
                db.execute_batch("DROP TRIGGER refuse_projection").unwrap();
                if matches!(self.target, Some(PortTarget::Http(_))) {
                    assert_remote(&source, "apply-envelopes");
                } else {
                    assert_trigger(&source);
                }
            }
            Backing::Fs(_) | Backing::Postgres(_) => {
                assert!(
                    matches!(source.as_ref(), StoreError::DivergentEventLog { run_id } if run_id == run),
                    "{source:?}"
                );
                self.assert_conflict(other);
            }
        }
    }

    fn assert_conflict(&self, other: &EventEnvelope) {
        let head = match self.backing {
            Backing::Fs(root) => {
                let index = FsStorePaths::of(root).index;
                let (_, header) = SqliteProjectionStore::list_run_headers_read_only(index)
                    .unwrap()
                    .into_iter()
                    .find(|(id, _)| id == &other.run_id)
                    .unwrap();
                (header.head_seq, header.head_hash)
            }
            Backing::Postgres(config) => {
                let mut client = PgClient::connect(config).unwrap();
                let result = client
                    .query(
                        "SELECT run_id, feature, bundle_name, created_at, head_seq, head_hash FROM brokkr_projected_runs",
                        &[],
                    )
                    .unwrap();
                let row = result
                    .rows
                    .iter()
                    .find(|row| row.get_str(0).unwrap() == other.run_id)
                    .unwrap();
                (
                    u64::try_from(row.get_i64(4).unwrap()).unwrap(),
                    row.get_str(5).unwrap().to_owned(),
                )
            }
            Backing::Sqlite(_) => panic!("SQLite uses a trigger instead of a conflicting head"),
        };
        assert_eq!(head, (2, other.event_hash.clone()), "{}", other.run_id);
    }
}

fn assert_remote(error: &StoreError, operation: &str) {
    assert!(
        matches!(error, StoreError::Io(io) if matches!(
            io.get_ref().and_then(|e| e.downcast_ref::<HttpStoreError>()),
            Some(HttpStoreError::Remote { op, .. }) if *op == operation)),
        "{error:?}"
    );
}

fn assert_trigger(error: &StoreError) {
    assert!(
        matches!(error, StoreError::Sqlite(rusqlite::Error::SqliteFailure(code, _))
            if code.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER),
        "{error:?}"
    );
}
