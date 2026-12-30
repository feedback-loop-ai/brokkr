//! Single-run exchange and the readers of the resulting journal.
use super::{
    ok_script, parse_stdout, provision, refused, serve_mock_pg, success, PortWs, ADMIN, READER,
};

#[test]
fn shared_store_round_trip_and_readouts() {
    let ws = PortWs::new(ok_script());
    let local = "fs:source";
    let drive = ws.cli(&[
        "run",
        "--store",
        local,
        "--feature",
        "read-back",
        "--bundle",
        ws.bundle().to_str().unwrap(),
    ]);
    success(&drive);
    let id = parse_stdout(&drive)["run_id"].as_str().unwrap().to_owned();
    let export = |target: &str, out: &str| {
        success(&ws.cli(&[
            "journal", "export", "--store", target, "--run", "latest", "--out", out, "--redact",
        ]));
    };
    export(local, "before");
    let (mock, _, _owner, server) = serve_mock_pg();
    let url = server.url("http");
    let import = |suffix: &str| {
        ws.cli(&[
            "journal",
            "import",
            "--store",
            &url,
            "--from",
            &format!("before/{id}{suffix}.ndjson"),
        ])
    };
    provision(&ws, ADMIN);
    refused(&import(".redacted"), "redacted derivative");
    let receipt = import("");
    success(&receipt);
    assert_eq!(parse_stdout(&receipt)["run_id"], id);
    refused(&import(""), "already carries run");
    provision(&ws, READER);
    export(&url, "after");
    for extension in [
        "ndjson",
        "manifest.json",
        "redacted.ndjson",
        "redacted.manifest.json",
    ] {
        let bytes = |dir| std::fs::read(ws.path().join(format!("{dir}/{id}.{extension}"))).unwrap();
        assert_eq!(bytes("before"), bytes("after"), "{extension}");
    }

    check_readers(&ws, &url, &mock.url(), local, &id);
    check_comparison(&ws, &url, &mock.url(), local, &id);
    assert!(!ws.path().join(".brokkr/state/forge.db").exists());
}

fn check_readers(ws: &PortWs, url: &str, pg: &str, local: &str, id: &str) {
    let read = |args: &[&str], target: &str| ws.cli(&[args, &["--store", target]].concat());
    let inspect = read(&["runs", "inspect", "--json", "--run", "latest"], url);
    success(&inspect);
    let view = parse_stdout(&inspect);
    assert_eq!(view["summary"]["run_id"], id);
    let seats = read(&["runs", "seats", "--json", "--run", "read-back"], url);
    assert_eq!(success(&seats), success(&inspect));
    let key = view["participants"][0]["key"].as_str().unwrap();
    let transcript = read(
        &[
            "runs",
            "transcript",
            "--run",
            "latest",
            "--seat",
            key,
            "--json",
        ],
        url,
    );
    refused(
        &transcript,
        &format!("transcript unavailable on {}", url.trim_end_matches('/')),
    );
    assert_eq!(parse_stdout(&transcript)["run_id"], id);

    for args in [
        &["stats", "costs", "--run", "latest"],
        &["stats", "ledger", "--run", "latest"],
        &["runs", "replay", "--run", "latest"],
    ] {
        let expected = success(&read(args, local));
        assert_eq!(success(&read(args, url)), expected);
        assert_eq!(success(&read(args, pg)), expected);
    }
    let watch = read(&["watch", "--once", "--run", "read-back"], url);
    assert!(success(&watch).contains(id));
    refused(&read(&["tui", "--run", "latest"], url), "needs a terminal");
    refused(&read(&["tui"], url), "needs a terminal");
}

#[test]
fn shared_store_selection_honors_explicit_flags_and_never_creates_a_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let invoke = |args: &[&str]| {
        super::brokkr(["runs", "replay", "--run", "latest"])
            .current_dir(dir.path())
            .env("BROKKR_STORE_URL", "fs:absent")
            .args(args)
            .output()
            .unwrap()
    };
    refused(&invoke(&[]), "store directory does not exist");
    refused(&invoke(&["--db", "explicit.db"]), "explicit.db");
    refused(&invoke(&["--store", "sqlite:named.db"]), "named.db");
    refused(&invoke(&["--realms", "missing.json"]), "missing.json");
    refused(
        &invoke(&["--store", "fs:absent", "--realms", "missing.json"]),
        "missing.json",
    );
    let conflict = invoke(&["--store", "fs:absent", "--db", "explicit.db"]);
    assert_eq!(conflict.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("--db"));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

fn check_comparison(ws: &PortWs, url: &str, pg: &str, local: &str, id: &str) {
    use brokkr_core::{canonical::ZERO_HASH, EventType};
    use brokkr_store_pg::test_support::{sample_manifest, sealed_env};
    let other = "just-started";
    let manifest = sample_manifest(other);
    let first = sealed_env(
        other,
        1,
        ZERO_HASH,
        EventType::RunStarted,
        serde_json::json!({"feature":other,"manifest":manifest,"initial_phase":"intake"}),
        "2026-01-01T00:00:00Z",
    );
    let write = |ext, text| std::fs::write(ws.path().join(format!("{other}.{ext}")), text).unwrap();
    write("manifest.json", manifest.to_string());
    write(
        "ndjson",
        brokkr_store::ports::export_canonical_ndjson(&[first]).unwrap(),
    );
    provision(ws, ADMIN);
    let sqlite = "sqlite:comparison.db";
    let adopt = |target, file: &str| {
        success(&ws.cli(&["journal", "import", "--store", target, "--from", file]));
    };
    adopt(sqlite, &format!("before/{id}.ndjson"));
    for target in [sqlite, url, local] {
        adopt(target, &format!("{other}.ndjson"));
    }
    provision(ws, READER);
    for target in [sqlite, local, url, pg] {
        let out = ws.cli(&["runs", "compare", id, other, "--store", target]);
        success(&out);
        let report = parse_stdout(&out);
        assert_eq!(
            report["comparison"]["status_pair"],
            serde_json::json!(["completed", "running"]),
            "{target}"
        );
        assert_eq!(report["runs"][id]["feature"], "read-back");
        assert_eq!(report["runs"][other]["events"], 1);
        assert_eq!(report["comparison"]["attempts_delta"], -2);
    }
}
