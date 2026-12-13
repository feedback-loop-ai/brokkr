//! Exercise the engine's driver runner and journal with a stand-in for the
//! host-side namespace launcher. The hands suite checks the real namespace.
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use brokkr_core::egress::{EgressTarget, HttpMethod};
use brokkr_core::EventEnvelope;
use brokkr_protocol::{AttemptOutcome, Body, Cleanup, ResultStatus};

use super::*;
use crate::argv::Executable;
use crate::bundle::SeatClass;
use crate::engine::panel::MemberRun;
use crate::engine::site_spawn::{compose_segments, Composing};
use crate::engine::tests::{accepted, capabilities, wire};
use crate::engine::{BuiltBoundary, DriverRun};
use brokkr_protocol::native_controls::Origin;
use brokkr_protocol::native_controls::Segment;

const EFFECT: &str = "egress-effect";
const ATTEMPT: &str = "egress-attempt";
const DEADLINE: Duration = Duration::from_secs(3);

// The stand-in consumes the encoded handoff the engine typed for its wrapper.
// A denial uses only the local socket and never needs DNS or an upstream.
const SCRIPT: &str = r#"#!/usr/bin/env python3
import json
import os
import pathlib
import signal
import socket
import sys
import time

args = sys.argv[1:]
assert args[:2] == ["hands", "exec"]
driver = args[args.index("--") + 1:]
assert driver[1:4] == ["driver", "exec", "--"]
marker, ending, capabilities, accepted, result = driver[4:]
input()
print(capabilities, flush=True)
input()
print(accepted, flush=True)
handoff = json.loads(os.environ["BROKKR_HANDS_EGRESS"])
path = pathlib.Path(handoff["socket"])
with socket.socket(socket.AF_UNIX) as stream:
    stream.settimeout(2)
    stream.connect(str(path))
    stream.sendall(b"POST /test HTTP/1.1\r\nHost: unlisted.example.test:443\r\n\r\n")
    assert stream.makefile("rb").readline() == b"HTTP/1.1 403 Forbidden\r\n"
pathlib.Path(marker).write_text(str(path))
if ending == "timeout":
    time.sleep(20)
elif ending == "kill":
    os.kill(os.getpid(), signal.SIGKILL)
else:
    print(result, flush=True)
    sys.stdin.readline()
"#;

fn started() -> (tempfile::TempDir, Engine) {
    let (dir, mut engine) = worktree_seated(EFFECT);
    engine
        .append(
            EventType::EffectStarted,
            payloads::effect_started(EFFECT, ATTEMPT, "exec"),
            Some(ATTEMPT.into()),
        )
        .unwrap();
    (dir, engine)
}

fn launched(engine: &mut Engine, site: &str, marker: &Path, ending: &str) -> SiteSpawn {
    let spec = without_credentials();
    set_site_hands(&mut engine.bundle, site, spec.clone());
    let workdir = engine.workdir();
    let result = wire(Body::Result {
        refusal: None,
        effect_id: EFFECT.into(),
        attempt_id: ATTEMPT.into(),
        status: ResultStatus::Succeeded,
        result: Some(json!({"result": "pass"})),
        error: None,
    });
    let wrapper = marker.with_extension("wrapper");
    std::fs::write(&wrapper, SCRIPT).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o700)).unwrap();
    let command = vec![
        wrapper.to_str().unwrap().into(),
        "driver".into(),
        "exec".into(),
        "--".into(),
        marker.to_str().unwrap().into(),
        ending.into(),
        capabilities(),
        accepted(EFFECT, ATTEMPT, None),
        result,
    ];
    let sealed = seal(
        &spec,
        &workdir.with_file_name("home"),
        &workdir,
        &git_facts(&workdir),
        None,
    );
    let at = Composing {
        boundary: BuiltBoundary::Namespace,
        class: SeatClass::Work,
        hands: Some(&spec),
        candidate: None,
        workdir: &workdir,
        boxed: (&Executable(Some(wrapper)), &workdir, Some(&sealed)),
        roots: &[],
        result_path: "",
        unboxed: None,
        container: &Default::default(),
    };
    compose_segments(&at, vec![Segment::new(Origin::Authored, &command)])
}

fn evidence(engine: &Engine) -> Vec<EventEnvelope> {
    engine
        .store
        .load(&engine.run_id)
        .unwrap()
        .into_iter()
        .filter(|event| event.event_type == EventType::EffectCheckpointed)
        .filter(|event| event.payload.get("egress").is_some())
        .collect()
}

fn run(
    engine: &mut Engine,
    site: &str,
    spawn: &SiteSpawn,
    tag: Option<&str>,
) -> brokkr_protocol::AttemptReport {
    let result = engine.run_driver(EFFECT, ATTEMPT, site, spawn, json!({}), DEADLINE, tag, None);
    match result.unwrap() {
        DriverRun::Ran(report) => report,
        DriverRun::SpawnFailed(error) => panic!("the fixture driver did not spawn: {error}"),
    }
}

#[test]
fn driver_handoff_records_egress_and_stops_the_proxy_after_timeout_and_kill() {
    for (ending, deadline_killed) in [("timeout", true), ("kill", false)] {
        let (dir, mut engine) = started();
        let marker = dir.path().join("socket");
        let spawn = launched(&mut engine, "work", &marker, ending);
        let report = run(&mut engine, "work", &spawn, None);
        let rows = evidence(&engine);
        let [row] = rows.as_slice() else {
            panic!("{ending}: expected one engine-authored egress checkpoint, got {rows:?}");
        };
        let log: EgressEvidence = serde_json::from_value(row.payload["egress"].clone()).unwrap();
        assert_eq!(
            log,
            EgressEvidence {
                decisions: vec![EgressRecord {
                    decision: EgressDecision::Denied {
                        target: Some(EgressTarget {
                            host: "unlisted.example.test".into(),
                            port: 443
                        }),
                        reason: EgressDenyReason::HostNotAllowed,
                    },
                    denied_method: Some(HttpMethod::Post),
                    matched: None,
                }],
                dropped: EgressCounts::default(),
            }
        );
        assert_eq!(
            (report.cleanup, report.accepted, report.deadline_killed),
            (Cleanup::Settled, true, deadline_killed)
        );
        assert!(matches!(
            report.outcome,
            AttemptOutcome::Indeterminate { .. }
        ));
        let socket = PathBuf::from(std::fs::read_to_string(marker).unwrap());
        assert_eq!(
            UnixStream::connect(socket).unwrap_err().kind(),
            ErrorKind::NotFound
        );
    }
}

#[test]
fn a_member_retry_gives_its_lone_proxy_the_full_attempt_record_budget() {
    use crate::engine::carry::fixture_tests::{body, events, parked, retry};
    use crate::engine::dispatch::Dispatch;
    use crate::engine::{FencedCommandOutcome, MemberRetryOutcome};
    use brokkr_hands::egress::ProxyEndpoint;

    let (dir, mut engine) = parked(body(), false);
    assert!(matches!(
        retry(&mut engine, &["b"]),
        MemberRetryOutcome::Disposed(FencedCommandOutcome::Accepted { .. })
    ));
    engine.drive_once().unwrap();
    let events = events(&engine);
    let state = brokkr_core::fold::fold(&events).unwrap();
    let effect = events.last().unwrap().payload["effect_id"]
        .as_str()
        .unwrap();
    let plan = engine
        .carry_selection(&events, &state, effect)
        .unwrap()
        .unwrap();
    let mut body = engine.bundle.seats["work"].body.clone();
    plan.narrow(&mut body, None);
    let at = Dispatch {
        effect_id: effect,
        attempt_id: "retry",
        seat_name: "work",
        case: None,
        site_name: "work",
        body: body.selected(None).unwrap().0,
        gate: false,
        events: &events,
    };
    let spec = without_credentials();
    for site in ["work:a", "work:b"] {
        set_site_hands(&mut engine.bundle, site, spec.clone());
    }
    let repo = dir.path().join("work");
    let mut spawn = SiteSpawn::inherit(vec!["unused".into()]);
    spawn.egress_site_count = attempt_site_count(&engine.bundle, &at);
    spawn.egress_reach = Some(Box::new(seal(
        &spec,
        &dir.path().join("home"),
        &repo,
        &git_facts(&repo),
        None,
    )));
    let (proxy, _) = prepare(&engine.bundle, "work:b", &spawn).unwrap().unwrap();
    let ProxyEndpoint::UnixSocket(socket) = proxy.endpoint() else {
        panic!("the namespace proxy must listen on a Unix socket");
    };
    for _ in 0..1025 {
        let mut peer = UnixStream::connect(socket).unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        peer.write_all(b"GET / HTTP/1.1\r\nHost: unlisted.example.test\r\n\r\n")
            .unwrap();
        let mut status = [0; 12];
        peer.read_exact(&mut status).unwrap();
        assert_eq!(&status, b"HTTP/1.1 403");
    }
    let evidence = proxy.shutdown_evidence();
    assert_eq!(
        (evidence.decisions.len(), evidence.dropped.denied),
        (1024, 1)
    );
}

#[test]
fn driver_egress_checkpoints_keep_sequence_and_panel_tags() {
    let (dir, mut engine) = started();
    let step = launched(
        &mut engine,
        "work:check",
        &dir.path().join("step"),
        "finish",
    );
    let report = run(&mut engine, "work:check", &step, Some("check"));
    assert_eq!(
        report.outcome,
        AttemptOutcome::Succeeded {
            result: json!({"result":"pass"})
        }
    );
    for (site, prefix) in [("work:lint", ""), ("work:verify:lint", "verify:")] {
        let run = MemberRun {
            name: "lint".into(),
            driver_seat: site.into(),
            boundary: None,
            offer: None,
            context: None,
            spawn: launched(&mut engine, site, &dir.path().join("panel"), "finish"),
            input: json!({}),
        };
        let (reports, _) = engine
            .run_panel(EFFECT, ATTEMPT, &[run], DEADLINE, prefix)
            .unwrap();
        assert_eq!(
            reports[0].1.outcome,
            AttemptOutcome::Succeeded {
                result: json!({"result":"pass"})
            }
        );
    }
    let rows = evidence(&engine);
    let keys = rows
        .iter()
        .map(|row| (&row.payload["site"], &row.payload["checkpoint"]["member"]))
        .collect::<Vec<_>>();
    assert_eq!(
        keys,
        [
            (&json!("work:check"), &json!("check")),
            (&json!("work:lint"), &json!("lint")),
            (&json!("work:verify:lint"), &json!("verify:lint")),
        ]
    );
}
