use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use brokkr_core::seat::{OPENCODE_TRANSCRIPT_FILE, OPENCODE_TRANSCRIPT_KIND, PI_TRANSCRIPT_KIND};
use brokkr_hands::hands::{private_dir, Existing, Keyed, SEAT_SCRATCH};
use brokkr_protocol::adapter_data::{AdapterKind, KEPT_SESSION_HOME};
use brokkr_protocol::native_controls::{SealedAssessment, SealedServing, SERVING_INPUTS};
use brokkr_protocol::process::{in_its_own_engine, DriverProcess, SpawnEnv};
use brokkr_protocol::{AttemptOutcome, AttemptReport};

use super::*;

const SERVE: &str = "BROKKR_KEPT_RETRACTION_SERVE";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario {
    PiUnknown,
    OpencodePreTurn,
    OpencodePostTurn,
}

struct Harness {
    scenario: Scenario,
    driver: AdapterKind,
    kind: &'static str,
    id: &'static str,
    version: &'static str,
    pin: [&'static str; 4],
    binary_override: &'static str,
    diagnostic: &'static str,
}

#[test]
fn unknown_pi_session_is_retracted_and_no_longer_offered() {
    check(
        concat!(
            module_path!(),
            "::unknown_pi_session_is_retracted_and_no_longer_offered"
        ),
        Harness {
            scenario: Scenario::PiUnknown,
            driver: AdapterKind::Pi,
            kind: PI_TRANSCRIPT_KIND,
            id: "00000000-0000-4000-8000-000000000000",
            version: "1.10.0",
            pin: ["--model", "deepseek/deepseek-flash", "--thinking", "off"],
            binary_override: "BROKKR_PI_BIN",
            diagnostic: "pi did not find the offered session",
        },
    );
}

#[test]
fn unknown_opencode_session_declines_and_the_cold_root_replaces_it() {
    check(
        concat!(
            module_path!(),
            "::unknown_opencode_session_declines_and_the_cold_root_replaces_it"
        ),
        Harness {
            scenario: Scenario::OpencodePreTurn,
            driver: AdapterKind::Opencode,
            kind: OPENCODE_TRANSCRIPT_KIND,
            id: "ses_missing",
            version: "2.6.4",
            pin: ["-m", "deepseek/deepseek-flash", "--variant", "low"],
            binary_override: "BROKKR_OPENCODE_BIN",
            diagnostic: "opencode export does not contain the recorded pre-turn history",
        },
    );
}

#[test]
fn post_turn_opencode_history_decline_retracts_root_so_next_offer_is_cold() {
    check(
        concat!(
            module_path!(),
            "::post_turn_opencode_history_decline_retracts_root_so_next_offer_is_cold"
        ),
        Harness {
            scenario: Scenario::OpencodePostTurn,
            driver: AdapterKind::Opencode,
            kind: OPENCODE_TRANSCRIPT_KIND,
            id: "ses_missing",
            version: "2.6.4",
            pin: ["-m", "deepseek/deepseek-flash", "--variant", "low"],
            binary_override: "BROKKR_OPENCODE_BIN",
            diagnostic: "opencode export does not contain the recorded pre-turn history",
        },
    );
}

impl Harness {
    fn fixture_store(&self, owner: &Path, work: &Path) -> (std::path::PathBuf, Value) {
        let keyed = Keyed::of(owner, &work.join(".forge"));
        let anchor = keyed.anchor().unwrap();
        let site = Path::new(SEAT_SCRATCH)
            .join("00000000-0000-0000-0000-000000000001")
            .join("kept-work");
        let (prefix, locator) = if self.driver == AdapterKind::Pi {
            ("pi-session", format!("file_{}.jsonl", self.id))
        } else {
            ("brokkr-opencode-store", self.id.to_owned())
        };
        let store = site.join(format!("{prefix}-fixture"));
        private_dir(&anchor, &store, Existing::Keep).unwrap();
        let home = anchor.path().join(store);
        if self.driver == AdapterKind::Pi {
            let mut identity = json!({
                "id": self.id, "version": 3, "timestamp": "2026-01-01T00:00:00Z", "cwd": work,
            });
            let marker = json!({"header": identity, "boxed": false});
            fs::write(home.join(".brokkr-identity"), format!("{marker}\n")).unwrap();
            identity["type"] = json!("session");
            fs::write(home.join(&locator), format!("{identity}\n")).unwrap();
        } else {
            self.fixture_opencode(work, &home);
        }
        let row = json!({
            "step": "harness-started", "model": self.pin[1], "launch": "cold",
            "root_session": {"id": self.id, "kind": self.kind, "harness_version": self.version, "persistent": true},
            "transcript": {"locator": locator, "kind": self.kind, "home": home},
        });
        (anchor.path().join(site), row)
    }

    fn fixture_opencode(&self, work: &Path, home: &Path) {
        let recordings = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/evidence/adapters/opencode-cli-2-5");
        let read = |name| fs::read_to_string(recordings.join(name)).unwrap();
        let mut export: Value = serde_json::from_str(&read("session-export-resumed.json")).unwrap();
        let recorded = export["info"]["id"].as_str().unwrap();
        let rows = read("resume-cold.ndjson").replace(recorded, self.id);
        let warm_rows = read("resume-warm.ndjson").replace(recorded, self.id);
        export["info"]["id"] = json!(self.id);
        export["info"]["location"]["directory"] = json!(work);
        export["info"]["model"] = export["messages"][1]["model"].clone();
        export["messages"].as_array_mut().unwrap().truncate(3);
        fs::write(work.join("cold.ndjson"), rows).unwrap();
        fs::write(work.join("warm.ndjson"), warm_rows).unwrap();
        fs::write(work.join("cold.json"), export.to_string()).unwrap();
        fs::write(home.join(OPENCODE_TRANSCRIPT_FILE), export.to_string()).unwrap();
        // OpenCode 2.x can create this ID again without its previous messages.
        let mut empty = export.clone();
        empty["messages"] = json!([]);
        fs::write(work.join("lost.json"), empty.to_string()).unwrap();
        let initial_db = if self.scenario == Scenario::OpencodePostTurn {
            export
        } else {
            empty
        };
        let database = home.join("sessions.db");
        fs::write(&database, initial_db.to_string()).unwrap();
        fs::set_permissions(database, fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn unknown_binary(&self, work: &Path) -> std::path::PathBuf {
        let binary = work.join("harness");
        if self.driver == AdapterKind::Opencode {
            let run_body = if self.scenario == Scenario::OpencodePostTurn {
                r#"    printf '%s\n' "${11}" >> run-calls
    cat >/dev/null
    sed "s/ses_missing/${11}/g" lost.json > "$OPENCODE_DB"
    sed "s/ses_missing/${11}/g" warm.ndjson
    printf '{"result":"complete"}' > result.json"#
            } else {
                r#"    cat >/dev/null
    sed "s/ses_missing/${11}/g" cold.json > "$OPENCODE_DB"
    sed "s/ses_missing/${11}/g" cold.ndjson
    printf '{"result":"complete"}' > result.json"#
            };
            fs::write(
                &binary,
                format!(
                    r#"#!/bin/sh
set -eu
case "$1" in
--version) printf 'opencode v2.6.4\n' ;;
session) cat "$OPENCODE_DB" ;;
run)
{run_body}
    ;;
esac
"#
                ),
            )
            .unwrap();
            fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
            return binary;
        }
        let stderr = format!("No session found matching '{}'", self.id);
        fs::write(
            &binary,
            format!(
                "#!/bin/sh\nfor arg do [ \"$arg\" != --version ] || {{ printf '%s\\n' '{}'; exit 0; }}; done\nprintf '%s\\n' \"{stderr}\" >&2\nexit 1\n",
                self.version
            ),
        )
        .unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        binary
    }
}

fn check(test: &str, harness: Harness) {
    if std::env::var_os(SERVE).is_some() {
        let args = harness.pin.map(str::to_owned).to_vec();
        let code = brokkr_drivers::adapters::serve(harness.driver, args, || Ok(()));
        std::process::exit(if code.is_ok() { 0 } else { 70 });
    }
    let test = test.split_once("::").unwrap().1;
    if !in_its_own_engine(test) {
        return;
    }
    let mut journal = Journal::new();
    let owner = journal._dir.path().canonicalize().unwrap();
    let work = owner.join("work");
    fs::create_dir(&work).unwrap();

    let ((boundary, hands), shape) = harness.driver.kept_rejoin_standing().unwrap();
    let name = harness.driver.command_name();
    let example = format!("{name}.json");
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/examples/adapters")
        .join(&example);
    let adapters = owner.join("adapters");
    fs::create_dir(&adapters).unwrap();
    fs::copy(&file, adapters.join(example)).unwrap();
    let kinds = DeclaredKinds::of(Some(&Adapters::load(&adapters).unwrap()))
        .seat(Some(name), &["brokkr", "driver", name].map(str::to_owned));
    let context = SiteContext::new("a".repeat(64), "b".repeat(64), SeatClass::Work)
        .of_harness(kinds, Some(Standing { boundary, hands }));
    let (home, cold) = harness.fixture_store(&owner, &work);
    journal
        .attempt("initial")
        .wrote(&context, cold.clone(), None);
    let offer = journal.offer(&context, false).unwrap();
    assert_eq!(offer.provider_id, harness.id);

    let adapter: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    let inputs = attempt_input(
        &harness,
        &work,
        &home,
        (boundary, hands, shape),
        &adapter,
        &offer,
    );
    journal.attempt("rejoin");
    let report = rejoin(&harness, test, &owner, &work, inputs, offer.provider_id);
    assert!(report.stderr.contains(harness.diagnostic), "{report:?}");
    for row in report
        .checkpoints
        .iter()
        .filter(|row| row.get("root_session").is_some())
    {
        journal.wrote(&context, row.clone(), None);
    }
    match harness.scenario {
        Scenario::OpencodePreTurn => {
            assert_opencode_replacement(&report, &journal, &context, harness.id);
        }
        Scenario::OpencodePostTurn => {
            assert_opencode_post_turn_decline(&work, &report, &journal, &context, &cold);
        }
        Scenario::PiUnknown => assert_pi_retraction(&report, &journal, &context, &cold),
    }
}

fn assert_opencode_replacement(
    report: &AttemptReport,
    journal: &Journal,
    context: &SiteContext,
    missing: &str,
) {
    assert!(
        matches!(report.outcome, AttemptOutcome::Succeeded { .. }),
        "{report:?}"
    );
    let cold = report
        .checkpoints
        .iter()
        .find(|row| row["step"] == "harness-started")
        .unwrap();
    assert_eq!(cold["launch"], "cold");
    assert_eq!(cold["resume_refusal"], "instance-changed");
    assert!(report
        .checkpoints
        .iter()
        .all(|row| row["step"] != "root-retracted"));
    let root = journal.offer(context, false).unwrap();
    assert_ne!(root.provider_id, missing);
    assert_eq!(cold["root_session"]["id"], root.provider_id);
}

fn assert_opencode_post_turn_decline(
    work: &Path,
    report: &AttemptReport,
    journal: &Journal,
    context: &SiteContext,
    cold: &Value,
) {
    assert!(
        matches!(report.outcome, AttemptOutcome::Indeterminate { .. }),
        "{report:?}"
    );
    assert_eq!(report.refusal, None);
    let steps: Vec<&str> = report
        .checkpoints
        .iter()
        .filter_map(|row| row["step"].as_str())
        .collect();
    let declined = report
        .checkpoints
        .iter()
        .find(|row| row["step"] == "harness-started")
        .unwrap();
    let retracted = report
        .checkpoints
        .iter()
        .find(|row| row["step"] == "root-retracted")
        .unwrap();
    assert_eq!(
        &steps[steps.len() - 2..],
        ["root-retracted", "harness-started"]
    );
    assert_eq!(
        (&declined["launch"], &declined["resume_refusal"]),
        (&json!("cold"), &json!("instance-changed"))
    );
    let mut expected = cold["root_session"].clone();
    expected["persistent"] = json!(false);
    assert_eq!(retracted["root_session"], expected);
    let id = cold["root_session"]["id"].as_str().unwrap();
    assert_eq!(
        fs::read_to_string(work.join("run-calls")).unwrap(),
        format!("{id}\n")
    );
    assert_eq!(journal.offer(context, false), None);
}

fn assert_pi_retraction(
    report: &AttemptReport,
    journal: &Journal,
    context: &SiteContext,
    cold: &Value,
) {
    assert!(
        matches!(report.outcome, AttemptOutcome::Indeterminate { .. }),
        "{report:?}"
    );
    assert_eq!(journal.offer(context, false), None);
    let mut expected = cold["root_session"].clone();
    expected["persistent"] = json!(false);
    assert_eq!(report.checkpoints.len(), 1);
    assert_eq!(report.checkpoints[0]["step"], "root-retracted");
    assert_eq!(report.checkpoints[0]["root_session"], expected);
}

fn attempt_input(
    harness: &Harness,
    work: &Path,
    home: &Path,
    (boundary, hands, shape): (&str, &str, &str),
    adapter: &Value,
    offer: &resume::ResumeTarget,
) -> Value {
    let mut serving = SealedServing::default();
    serving.isolation.cold = SealedAssessment::Measured;
    serving.isolation.replacement = SealedAssessment::Measured;
    serving
        .isolation
        .resume
        .insert(shape.into(), SealedAssessment::Measured);
    let charter = work.join("charter.md");
    fs::write(&charter, "Reply READY").unwrap();
    json!({
        "feature": "session retry", "phase": "work", "workdir": work, "role_path": charter,
        "result_path": work.join("result.json"), "allowed_results": ["complete"],
        "scratch_dir": work.join("scratch"), "boundary": boundary, "hands": hands,
        (KEPT_SESSION_HOME): home, (SERVING_INPUTS): serving.value(),
        "resume_context": {
            "assessment": adapter["resume"],
            "declared_transcript_kind": harness.kind,
            "declared_root_session_kind": harness.kind,
            "originating_harness_version": harness.version,
            "owned_target": {
                "provider_id": offer.provider_id,
                "persistence_locator": offer.persistence_locator,
                "persistence_home": offer.persistence_home,
            }
        }
    })
}

fn rejoin(
    harness: &Harness,
    test: &str,
    owner: &Path,
    work: &Path,
    input: Value,
    id: String,
) -> AttemptReport {
    let exe = std::env::current_exe().unwrap();
    let argv = [
        "sh", "-c",
        r#""$@" | while IFS= read -r line; do [ "$line" = 'running 1 test' ] || printf '%s\n' "$line"; done"#,
        "driver", exe.to_str().unwrap(), "--exact", test, "--nocapture", "--quiet",
    ].map(str::to_owned);
    let binary = harness.unknown_binary(work);
    let env = SpawnEnv::InheritWith(
        [
            (SERVE.into(), "1".into()),
            ("HOME".into(), owner.to_str().unwrap().into()),
            (
                harness.binary_override.into(),
                binary.to_str().unwrap().into(),
            ),
        ]
        .into(),
    );
    let driver = DriverProcess::spawn(&argv, work, Some(Duration::from_secs(8)), &env).unwrap();
    driver.run_attempt_resuming("test", "effect", "rejoin", "work", input, Some(id), |_| {})
}
