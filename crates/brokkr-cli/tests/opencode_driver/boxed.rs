use super::*;

const FLASH: &str = "deepseek/deepseek-flash";
const HELIUM: &str = "google-ai-plan/gemini-helium";

fn with_cold_visit(test: &str, model: &str, check: impl FnOnce(PathBuf, Value)) {
    if !brokkr_protocol::process::in_its_own_engine(test) {
        return;
    }
    let (_temp, root) = resume_root();
    let capture = |name| {
        adapter_recording(&Path::new("../../docs/evidence/adapters/opencode-cli-2-6").join(name))
    };
    std::fs::write(root.join("charter.md"), "Use workspace hands.").unwrap();
    let mut export: Value = serde_json::from_str(&capture("boxed-rejoin-export.json")).unwrap();
    export["info"]["location"]["directory"] = json!(root);
    let id = export["info"]["id"].as_str().unwrap().to_owned();
    for name in [
        "boxed-cold.ndjson",
        "boxed-rejoin.ndjson",
        "boxed-rejoin-bad-mcp.stderr",
    ] {
        std::fs::write(root.join(name), capture(name).replace(&id, "SESSION_ID")).unwrap();
    }
    if model == HELIUM {
        ultra_operator_db(&root);
        let pin = json!({"providerID":"google-ai-plan", "id":"gemini-helium", "variant":"xhigh"});
        export["info"]["model"] = pin.clone();
        for row in export["messages"].as_array_mut().unwrap() {
            if row["type"] == "assistant" {
                row["model"] = pin.clone();
            }
        }
    }
    for (name, count) in [("warm", 8), ("cold", 4)] {
        export["messages"].as_array_mut().unwrap().truncate(count);
        std::fs::write(
            root.join(name),
            export.to_string().replace(&id, "SESSION_ID"),
        )
        .unwrap();
    }
    // A turn marker stands in for OpenCode's session writes. The real
    // SQLite credential service owns the Ultra database throughout.
    write_mode(
        &root.join("fake-opencode"),
        br#"#!/bin/sh
set -eu
[ "$OPENCODE_DISABLE_DEFAULT_PLUGINS" = 1 ]
case "$1" in
--version) echo 'opencode v2.6.4' ;;
session)
    if [ -f corrupt-on-export ]; then
        : > "$OPENCODE_DB"
        echo "Session not found: $5" >&2
        exit 1
    fi
    sed "s/SESSION_ID/$5/g" "$(cat "$OPENCODE_DB.turn")"
    ;;
run)
    cat >/dev/null
    printf '%s' "$OPENCODE_CONFIG_CONTENT" > config
    if [ -f "$OPENCODE_DB.turn" ]; then
        if [ -f bad-mcp ]; then cat boxed-rejoin-bad-mcp.stderr >&2; fi
        stream=boxed-rejoin.ndjson
        echo warm > "$OPENCODE_DB.turn"
    else
        case "$9" in google-ai-plan/*) [ -s "$OPENCODE_DB" ] ;; *) echo session > "$OPENCODE_DB" ;; esac
        stream=boxed-cold.ndjson
        echo cold > "$OPENCODE_DB.turn"
    fi
    echo '{"result":"complete"}' > result.json
    sed "s/SESSION_ID/${11}/g" "$stream"
    ;;
esac
"#,
        0o755,
    );
    let cold = success(&root, model, None);
    check(root, cold);
}

fn visit(root: &Path, model: &str, offer: Option<&Value>) -> AttemptReport {
    let effort = if model == HELIUM { "xhigh" } else { "high" };
    let argv = crate::built_argv!(["driver", "opencode", "--", "-m", model, "--variant", effort]);
    let scratch = tempfile::tempdir().unwrap();
    resume_attempt_with_argv(root, root, offer, Duration::from_secs(10), &argv, |input| {
        let boxed = boxed_start(root);
        for key in ["boundary", "hands", "artifact_root", SERVING_INPUTS] {
            input[key] = boxed[key].clone();
        }
        input["scratch_dir"] = json!(scratch.path());
        let sealed = &mut input[SERVING_INPUTS]["isolation"];
        sealed["replacement"] = json!("measured");
        sealed["resume"] = json!({"work-site-boxed":"measured"});
        let adapter: Value = serde_json::from_str(include_str!(
            "../../../../docs/examples/adapters/opencode.json"
        ))
        .unwrap();
        input["resume_context"]["assessment"] = adapter["resume"].clone();
    })
}

fn success(root: &Path, model: &str, offer: Option<&Value>) -> Value {
    let report = visit(root, model, offer);
    assert!(
        matches!(report.outcome, AttemptOutcome::Succeeded { .. }),
        "{report:?}"
    );
    let cfg: Value = serde_json::from_slice(&std::fs::read(root.join("config")).unwrap()).unwrap();
    assert_eq!(cfg["permission"]["*"], "deny");
    assert_eq!(cfg["permission"]["brokkr_workspace"], "allow");
    assert_eq!(cfg["mcp"]["brokkr"]["enabled"], true);
    launch(&report).clone()
}

#[test]
fn boxed_rejoin_checks_the_recorded_hands_and_appended_export() {
    let test = "opencode_driver::boxed::boxed_rejoin_checks_the_recorded_hands_and_appended_export";
    with_cold_visit(test, FLASH, |root, cold| {
        assert_eq!(cold["launch"], "cold");
        assert_eq!(cold["root_session"]["harness_version"], "2.6.4");
        let original = std::fs::read(root.join("warm")).unwrap();
        for (field, wrong, diagnostic) in [
            ("/messages/0/text", "changed", "opencode export does not contain the recorded pre-turn history"),
            (
                "/info/location/directory",
                "/elsewhere",
                "opencode export names a different session directory",
            ),
            (
                "/info/model/id",
                "different",
                "opencode export disagrees with the pin 'deepseek/deepseek-flash (high)' and names 'deepseek/different (high)'",
            ),
            (
                "/messages/6/model/variant",
                "low",
                "opencode export disagrees with the pin 'deepseek/deepseek-flash (high)' and names 'deepseek/deepseek-flash (low)'",
            ),
        ] {
            let mut export: Value = serde_json::from_slice(&original).unwrap();
            *export.pointer_mut(field).unwrap() = json!(wrong);
            std::fs::write(root.join("warm"), export.to_string()).unwrap();
            assert_refused(&root, &cold, diagnostic);
            std::fs::write(store_home(&cold).join("sessions.db.turn"), "cold").unwrap();
        }
        std::fs::write(root.join("warm"), original).unwrap();
        let warm = success(&root, FLASH, Some(&cold));
        assert_eq!(warm["launch"], "resumed");
        assert_eq!(warm["transcript"], cold["transcript"]);
        assert_eq!(warm["root_session"], cold["root_session"]);
        let saved: Value = serde_json::from_slice(
            &std::fs::read(store_home(&warm).join("session-export.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(saved["messages"].as_array().unwrap().len(), 8);
    });
}

#[test]
fn boxed_rejoin_refuses_mcp_failure_and_completed_native_tools() {
    let test =
        "opencode_driver::boxed::boxed_rejoin_refuses_mcp_failure_and_completed_native_tools";
    with_cold_visit(test, FLASH, |root, cold| {
        let failure = root.join("bad-mcp");
        std::fs::write(&failure, "").unwrap();
        assert_refused(
            &root,
            &cold,
            "opencode's workspace hands server did not start: brokkr",
        );
        std::fs::remove_file(failure).unwrap();
        let stream = root.join("boxed-rejoin.ndjson");
        let native = std::fs::read_to_string(&stream)
            .unwrap()
            .replace("brokkr_workspace", "shell");
        std::fs::write(stream, native).unwrap();
        assert_refused(
            &root,
            &cold,
            "opencode completed a tool other than the workspace hands tool",
        );
    });
}

fn assert_refused(root: &Path, cold: &Value, diagnostic: &str) {
    let report = visit(root, FLASH, Some(cold));
    let expected = format!("{diagnostic}; the command was spawned, so no result is sent");
    assert_eq!(
        report.stderr.lines().last(),
        Some(expected.as_str()),
        "{report:?}"
    );
    assert!(matches!(
        report.outcome,
        AttemptOutcome::Indeterminate { .. }
    ));
}

#[test]
fn boxed_ultra_refreshes_in_place_then_stages_a_fresh_cold_replacement() {
    let test = "opencode_driver::boxed::boxed_ultra_refreshes_in_place_then_stages_a_fresh_cold_replacement";
    with_cold_visit(test, HELIUM, |root, cold| {
        let db = store_home(&cold).join("sessions.db");
        let session = rusqlite::Connection::open(&db).unwrap();
        session
            .execute("INSERT INTO session_v2 VALUES ('kept')", [])
            .unwrap();
        drop(session);
        let operator =
            rusqlite::Connection::open(root.join("operator-xdg/opencode/opencode.db")).unwrap();
        let refreshed = ultra_credential_json(ULTRA_REFRESHED_ACCESS_SECRET, 1_797_102_567_420);
        operator
            .execute(
                "UPDATE credential SET value = ?1 WHERE id = 'g1'",
                [&refreshed],
            )
            .unwrap();
        let warm = success(&root, HELIUM, Some(&cold));
        assert_eq!(warm["launch"], "resumed");
        assert_eq!(warm["transcript"], cold["transcript"]);
        let kept = rusqlite::Connection::open(&db).unwrap();
        let row: (String, String) = kept
            .query_row(
                "SELECT id, (SELECT value FROM credential) FROM session_v2",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(row, ("kept".to_owned(), refreshed));
        // The preflight export now lacks the last turn, forcing a cold decline.
        std::fs::write(store_home(&warm).join("sessions.db.turn"), "cold").unwrap();
        let replacement = success(&root, HELIUM, Some(&warm));
        assert_eq!(replacement["resume_refusal"], "instance-changed");
        assert_eq!(replacement["launch"], "cold");
        assert_ne!(
            replacement["root_session"]["id"],
            warm["root_session"]["id"]
        );
        assert_ne!(store_home(&replacement), store_home(&warm));
        let replacement_db = store_home(&replacement).join("sessions.db");
        assert_staged_single_ultra_row(&replacement_db);

        std::fs::write(root.join("corrupt-on-export"), "").unwrap();
        let report = visit(&root, HELIUM, Some(&replacement));
        assert!(
            matches!(&report.outcome, AttemptOutcome::Failed { error, .. }
            if error == &format!("staged credential file '{}' is unreadable or missing its credential entry", replacement_db.display())),
            "{report:?}"
        );
    });
}

#[test]
fn boxed_ultra_refuses_a_truncated_or_exposed_store_before_launch() {
    use std::os::unix::fs::PermissionsExt;
    let test =
        "opencode_driver::boxed::boxed_ultra_refuses_a_truncated_or_exposed_store_before_launch";
    with_cold_visit(test, HELIUM, |root, cold| {
        let db = store_home(&cold).join("sessions.db");
        for mode in [0o644, 0o600] {
            std::fs::set_permissions(&db, std::fs::Permissions::from_mode(mode)).unwrap();
            if mode == 0o600 {
                std::fs::write(&db, []).unwrap();
            }
            let before = std::fs::read(&db).unwrap();
            let report = visit(&root, HELIUM, Some(&cold));
            assert_eq!(std::fs::read(&db).unwrap(), before);
            assert!(
                matches!(&report.outcome, AttemptOutcome::Failed { error, .. }
                if error == "could not write opencode's private google-ai-plan database: invalid kept credential history"),
                "{report:?}"
            );
            assert!(report
                .checkpoints
                .iter()
                .all(|row| row.get("launch").is_none()));
        }
    });
}
