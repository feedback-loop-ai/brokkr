//! `brokkr system probe harness` end to end: the verb resolves the shipped
//! adapter files and the secrets store, writes the report, and reports
//! the drift since the report it replaces. The CLI it launches is a fake
//! that speaks one Claude-shaped turn; no test reaches a provider.

use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{json, Value};

#[path = "../../../tests/support/executable.rs"]
mod executable;

/// One Claude-shaped turn, in the events claude's reader decodes: the
/// init event names the hands server when the hands argv is given, lists
/// the two network tools unless the OFF controls are, and every
/// deliberate mistake is refused; its result carries the reply, as a turn
/// must to be read. It reads its version from the file beside it, so a
/// rerun can change it.
const FAKE: &str = r#"#!/bin/sh
case " $* " in
  *" --version "*) cat "$(dirname "$0")/version"; exit 0 ;;
  *brokkr-probe-no-such-*) echo "rejected" >&2; exit 1 ;;
esac
[ -n "$FAKE_TOKEN" ] || { echo "not logged in" >&2; exit 1; }
sid=5d0c1e2a-7b3f-4c1d-9e8a-2f6b0c4d8e11
case " $* " in
  *" --strict-mcp-config "*) tools=''; servers='{"name":"brokkr","status":"connected"}' ;;
  *" --disallowedTools "*) tools='"Bash"'; servers='' ;;
  *) tools='"Bash","WebFetch","WebSearch"'; servers='' ;;
esac
printf '{"type":"system","subtype":"init","session_id":"%s","tools":[%s],"mcp_servers":[%s]}\n' "$sid" "$tools" "$servers"
printf '{"type":"result","subtype":"success","result":"PROBE-OK","total_cost_usd":0.5,"usage":{"input_tokens":1,"output_tokens":1}}\n'
"#;

/// The OFF controls the engine composes from the shipped claude adapter's
/// `native_capabilities`, as a row names them.
const SWITCHED: &str = "switched off by --disallowedTools WebFetch,WebSearch";

fn repo_adapters() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters")
}

/// A fake CLI at version `1.0.0 (Fake)` and a store binding `FAKE_TOKEN`.
struct Host {
    dir: tempfile::TempDir,
    cli: PathBuf,
    store: PathBuf,
}

fn host() -> Host {
    let dir = tempfile::tempdir().unwrap();
    let cli = executable::install(dir.path(), "fake-cli", FAKE);
    std::fs::write(dir.path().join("version"), "1.0.0 (Fake)\n").unwrap();
    let store = dir.path().join("secrets.env");
    brokkr_hands::secret::store_set(&store, "FAKE_TOKEN", "fake-token-4e1d").unwrap();
    Host { dir, cli, store }
}

impl Host {
    fn probe(&self, adapters: &Path, extra: &[&str]) -> Output {
        self.launch(Some(&self.cli), adapters, extra)
    }

    /// `brokkr system probe harness`, given `--cli` when `cli` names one.
    fn launch(&self, cli: Option<&Path>, adapters: &Path, extra: &[&str]) -> Output {
        let mut command = crate::built::brokkr(["system", "probe", "harness"]);
        if let Some(cli) = cli {
            command.arg("--cli").arg(cli);
        }
        command
            .arg("--secrets-file")
            .arg(&self.store)
            .arg("--adapters-dir")
            .arg(adapters)
            .args(extra)
            .output()
            .unwrap()
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
}

/// The report a probe printed, once it exited 0 with nothing on stderr.
fn printed_report(output: &Output) -> Value {
    assert_eq!(
        (output.status.code(), stderr(output)),
        (Some(0), String::new())
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Adapter rows, each written as field, declared, implied, agreement.
fn rows(rows: &[[&str; 4]]) -> Value {
    let keys = ["field", "declared", "implied", "agreement"];
    rows.iter()
        .map(|row| {
            let pairs = keys
                .iter()
                .zip(row)
                .map(|(key, cell)| (key.to_string(), json!(cell)));
            pairs.collect::<serde_json::Map<String, Value>>().into()
        })
        .collect::<Vec<Value>>()
        .into()
}

#[test]
fn the_verb_writes_the_shipped_adapter_s_report_and_its_drift_on_a_new_version() {
    let host = host();
    let out = host.path("claude.json");
    let args = [
        "--adapter",
        "claude",
        "--credential",
        "FAKE_TOKEN",
        "--out",
        out.to_str().unwrap(),
    ];
    let first = host.probe(&repo_adapters(), &args);
    let written = format!("probe report written to {}\n", out.display());
    assert_eq!(
        (first.status.code(), stderr(&first)),
        (Some(0), written.clone())
    );
    let report: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(
        report["facts"]["headless"]["value"]["argv"],
        json!([
            "{cli}",
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "{prompt}",
            "--permission-mode",
            "acceptEdits",
        ])
    );
    assert_eq!(
        report["adapter_fields"],
        rows(&[
            [
                "efforts",
                "low, medium, high, xhigh, max",
                "unmeasured",
                "not-compared"
            ],
            ["hands", "supported", "supported", "agrees"],
            [
                "resume.boxed-workspace.identity.version",
                "2.1.266",
                "1.0.0 (Fake)",
                "differs"
            ],
            [
                "resume.work-site.identity.version",
                "unknown: full 4-axis host qualification has not yet been captured for this shape",
                "1.0.0 (Fake)",
                "differs"
            ],
            [
                "native_capabilities.tools",
                "WebFetch, WebSearch",
                "WebFetch, WebSearch",
                "agrees"
            ],
            [
                "native_capabilities.known.web-fetch.off",
                "switched off",
                SWITCHED,
                "agrees"
            ],
            [
                "native_capabilities.known.web-search.off",
                "switched off",
                SWITCHED,
                "agrees"
            ],
        ])
    );
    assert_eq!(
        report["eligibility"],
        json!({
            "verdict": "boxed",
            "reason": "its own tools switch off and the hands MCP server connects",
        })
    );
    assert_eq!(report["drift"], json!([]));

    std::fs::write(host.path("version"), "2.0.0 (Fake)\n").unwrap();
    let rerun = host.probe(&repo_adapters(), &args);
    assert_eq!(
        (rerun.status.code(), stderr(&rerun)),
        (
            Some(0),
            format!(
                "drift: cli.version: measured \"1.0.0 (Fake)\" -> measured \"2.0.0 (Fake)\"\n\
                 {written}"
            )
        )
    );
    let report: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    assert_eq!(
        report["drift"],
        json!([{
            "fact": "cli.version",
            "before": "measured \"1.0.0 (Fake)\"",
            "after": "measured \"2.0.0 (Fake)\"",
        }])
    );
}

#[test]
fn without_out_the_report_is_printed_and_a_turn_with_no_credential_is_refused() {
    let host = host();
    let output = host.probe(&repo_adapters(), &["--adapter", "codex"]);
    let report = printed_report(&output);
    assert_eq!(
        (
            &report["adapter"],
            &report["facts"]["headless"]["value"],
            &report["eligibility"]["verdict"]
        ),
        (
            &json!("codex"),
            &json!({"argv": ["{cli}", "exec", "--json", "-C", "{workdir}", "{prompt}"], "exit": 1}),
            &json!("refused"),
        )
    );
}

/// An adapters directory holding the shipped claude adapter with the fake
/// as its binary and its resume identity unknown, and a custom adapter no
/// built-in driver runs. Neither was measured and only exec may be
/// inapplicable, so both MCP declarations are `unsupported` (U1d, U1e).
fn custom_adapters(host: &Host) -> PathBuf {
    let dir = host.path("adapters");
    std::fs::create_dir(&dir).unwrap();
    let read = |name: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(repo_adapters().join(name)).unwrap()).unwrap()
    };
    let mut claude = read("claude.json");
    claude["binary"] = json!(host.cli);
    claude["mcp"] = json!("unsupported");
    claude["resume"]["boxed-workspace"]["identity"] = json!({"unknown": "never measured"});
    let mut custom = read("exec.json");
    custom["provider"] = json!("custom");
    custom["driver"] = json!(["/usr/local/bin/custom-driver"]);
    custom["mcp"] = json!("unsupported");
    for (name, adapter) in [("claude.json", claude), ("custom.json", custom)] {
        std::fs::write(dir.join(name), adapter.to_string()).unwrap();
    }
    dir
}

/// The claude adapter's report from the adapters under `adapters`,
/// probed with `--cli` when `cli` names one.
fn claude_report_in(host: &Host, cli: Option<&Path>, adapters: &Path) -> Value {
    let output = host.launch(
        cli,
        adapters,
        &["--adapter", "claude", "--credential", "FAKE_TOKEN"],
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    serde_json::from_slice(&output.stdout).unwrap()
}

/// The report of the custom claude adapter, probed with `--cli` when
/// `cli` names one.
fn custom_claude_report(host: &Host, cli: Option<&Path>) -> Value {
    claude_report_in(host, cli, &custom_adapters(host))
}

/// An adapters directory under `dir` holding the shipped claude adapter
/// with `alter` applied.
fn altered_claude(host: &Host, dir: &str, alter: impl Fn(&mut Value)) -> PathBuf {
    let adapters = host.path(dir);
    std::fs::create_dir(&adapters).unwrap();
    let text = std::fs::read_to_string(repo_adapters().join("claude.json")).unwrap();
    let mut claude: Value = serde_json::from_str(&text).unwrap();
    alter(&mut claude);
    std::fs::write(adapters.join("claude.json"), claude.to_string()).unwrap();
    adapters
}

/// The report of the shipped claude adapter with `alter` applied to its
/// `native_capabilities`, written under `dir`.
fn altered_native_report(host: &Host, dir: &str, alter: impl Fn(&mut Value)) -> Value {
    let adapters = altered_claude(host, dir, |claude| {
        alter(&mut claude["native_capabilities"])
    });
    claude_report_in(host, Some(&host.cli), &adapters)
}

/// The chief's H1 (b) on a9bd05c0: the driver's tail is what the engine
/// hands the CLI (`harness_arguments`), with or without a `--` before it,
/// so the probe launches it either way and rules on the same launch.
#[test]
fn the_driver_s_tail_is_launched_with_or_without_its_terminator() {
    let host = host();
    let tail = [
        "--permission-mode",
        "acceptEdits",
        "--settings",
        "/opt/op-settings.json",
    ];
    let launched = |dir: &str, terminator: &[&str]| {
        let adapters = altered_claude(&host, dir, |claude| {
            let head = ["{brokkr}", "driver", "claude"];
            claude["driver"] = json!([&head[..], terminator, &tail[..]].concat());
        });
        let report = claude_report_in(&host, Some(&host.cli), &adapters);
        (
            report["facts"]["headless"]["value"]["argv"].clone(),
            report["eligibility"].clone(),
        )
    };
    let head = ["{cli}", "-p", "--output-format", "stream-json", "--verbose"];
    let argv = json!([&head[..], &["{prompt}"], &tail[..]].concat());
    let eligibility = json!({
        "verdict": "boxed-only",
        "reason": "its own tools switch off and the hands MCP server connects, but its turn \
                   under the declared OFF controls, the launch a seat granted nothing uses, is \
                   not shown to keep another MCP server out (#467): the engine composes no OFF \
                   control for a seat granted nothing: seat 'adapter-plan' (office \
                   'adapter-plan') in realm '<unmapped>': refusing to invoke the agent CLI: the \
                   arguments of seat 'adapter-plan' carry '--settings', which configures a \
                   capability server or admits a server's tools for provider 'claude'. A \
                   recipe's driver arguments are recipe data, and only the realm grants a \
                   capability (decision 0065 ruling 3); the workspace hands are the engine's \
                   own to compose and need no authored configuration (decision 0066 ruling 4), \
                   so it may hold boxed offices only",
    });
    assert_eq!(
        [launched("terminated", &["--"]), launched("bare", &[])],
        [(argv.clone(), eligibility.clone()), (argv, eligibility)]
    );
}

/// The chief's H1 (a) on a9bd05c0: a driver the engine reads as no
/// built-in one (`harness_of`) is refused by name, though its third word
/// names claude, and the OFF control the engine cannot lower for it,
/// claude's tool selection under `<custom>`, is read as the refusal it
/// is on the way, never a panic.
#[test]
fn a_driver_the_engine_reads_as_no_built_in_one_is_refused_by_name() {
    let host = host();
    let adapters = altered_claude(&host, "wrapped", |claude| {
        claude["driver"] = json!([
            "env",
            "X=1",
            "claude",
            "--",
            "--permission-mode",
            "acceptEdits"
        ]);
        // A wrapped driver is not the harness U0 measured.
        claude["mcp"] = json!("unsupported");
    });
    let output = host.launch(
        Some(&host.cli),
        &adapters,
        &["--adapter", "claude", "--credential", "FAKE_TOKEN"],
    );
    assert_eq!(
        (output.status.code(), stderr(&output)),
        (
            Some(1),
            "error: adapter 'claude' is not launched by a built-in driver, so the probe has no \
             launch grammar for its CLI\n"
                .to_string()
        )
    );
}

#[test]
fn the_adapter_s_native_declaration_is_read_typed_and_its_uncomposed_off_is_unmeasured() {
    let host = host();
    let report = altered_native_report(&host, "no-off", |native| {
        native["known"]["web-fetch"]["off"] = json!({"unmeasured": "never tried"});
        native["known"]["web-search"]["off"] = json!({"unsupported": "no switch"});
    });
    let native_rows = report["adapter_fields"].as_array().unwrap();
    assert_eq!(
        json!(native_rows[4..]),
        rows(&[
            [
                "native_capabilities.tools",
                "WebFetch, WebSearch",
                "WebFetch, WebSearch",
                "agrees"
            ],
            [
                "native_capabilities.known.web-fetch.off",
                "unmeasured",
                "unmeasured",
                "not-compared"
            ],
            [
                "native_capabilities.known.web-search.off",
                "unsupported",
                "unmeasured",
                "not-compared"
            ],
        ])
    );
    assert_eq!(
        report["facts"]["capabilities"]["value"][0]["off"],
        json!({
            "status": "unmeasured",
            "why": "the turn under the declared OFF controls was not read: the engine composes \
                    no OFF control for a seat granted nothing: seat 'adapter-plan' (office \
                    'adapter-plan') in realm '<unmapped>': provider 'claude' is known to carry \
                    native capability 'web-fetch', which this seat does not hold, and no valid \
                    control denies it: its OFF control is unmeasured (never tried). A known \
                    native power is launched only with a delivered denial, never on what \
                    absence implies; repair the adapter data (decision 0066 ruling 1)",
        })
    );
    let report = altered_native_report(&host, "unmeasured", |native| {
        *native = json!({"unmeasured": "never measured"});
    });
    assert_eq!(
        (
            &report["adapter_fields"][4],
            &report["facts"]["capabilities"]
        ),
        (
            &rows(&[[
                "native_capabilities.tools",
                "unmeasured",
                "WebFetch, WebSearch",
                "differs"
            ]])[0],
            &json!({
                "status": "unmeasured",
                "why": "the adapter declares its native capabilities unmeasured: never measured",
            }),
        )
    );
}

#[test]
fn a_resume_shape_of_unknown_identity_is_named_as_a_difference() {
    let host = host();
    let report = custom_claude_report(&host, Some(&host.cli));
    assert_eq!(
        json!([report["adapter_fields"][2]]),
        rows(&[[
            "resume.boxed-workspace.identity.version",
            "unknown: never measured",
            "1.0.0 (Fake)",
            "differs",
        ]])
    );
}

#[test]
fn without_cli_the_verb_launches_the_adapter_s_own_binary() {
    let host = host();
    assert_eq!(
        custom_claude_report(&host, None)["cli"],
        json!({
            "command": host.cli,
            "version": {
                "status": "measured",
                "value": "1.0.0 (Fake)",
                "evidence": "the first line `--version` printed",
            },
        })
    );
}

#[test]
fn what_the_verb_cannot_probe_is_refused_by_name() {
    let host = host();
    let adapters = custom_adapters(&host);
    let not_a_report = host.path("not-a-report.json");
    std::fs::write(&not_a_report, "{}").unwrap();
    let missing = host.path("no-such-cli");
    let cases: [(&Path, Vec<&str>, String); 5] = [
        (
            &host.cli,
            vec!["--adapter", "gemini"],
            format!("no adapter 'gemini' under {}", adapters.display()),
        ),
        (
            &host.cli,
            vec!["--adapter", "custom"],
            "adapter 'custom' is not launched by a built-in driver, so the probe has no \
             launch grammar for its CLI"
                .to_string(),
        ),
        (
            &host.cli,
            vec!["--adapter", "claude", "--credential", "NOPE"],
            format!(
                "secret 'NOPE' is not in the store at {} (brokkr system secrets set NOPE)",
                host.store.display()
            ),
        ),
        (
            &host.cli,
            vec![
                "--adapter",
                "claude",
                "--out",
                not_a_report.to_str().unwrap(),
            ],
            "not a brokkr.harness-probe/v1 report: missing field `probe` at line 1 column 2"
                .to_string(),
        ),
        (
            &missing,
            vec!["--adapter", "claude"],
            format!(
                "could not launch {0}: No such file or directory (os error 2): No such file \
                 or directory (os error 2)",
                missing.display()
            ),
        ),
    ];
    for (cli, args, refusal) in cases {
        let output = host.launch(Some(cli), &adapters, &args);
        assert_eq!(
            (output.status.code(), stderr(&output)),
            (Some(1), format!("error: {refusal}\n")),
            "{args:?}"
        );
    }
}

/// `brokkr system probe harness` with `HOME` set to `home`, given `extra`.
fn probe_with_home(host: &Host, cli: &Path, home: &Path, extra: &[&str]) -> Output {
    crate::built::brokkr(["system", "probe", "harness", "--cli"])
        .arg(cli)
        .arg("--secrets-file")
        .arg(&host.store)
        .arg("--adapters-dir")
        .arg(repo_adapters())
        .args(extra)
        .env("HOME", home)
        .output()
        .unwrap()
}

#[test]
fn a_credential_file_under_home_logs_the_turn_in_and_one_that_is_not_there_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let host = host();
    let by_file = FAKE.replace(r#"[ -n "$FAKE_TOKEN" ]"#, r#"[ -f "$HOME/.fake/login" ]"#);
    let cli = executable::install(host.dir.path(), "fake-by-file", &by_file);
    std::fs::write(host.path("version"), "1.0.0 (Fake)\n").unwrap();
    let home = host.path("operator");
    std::fs::create_dir_all(home.join(".fake")).unwrap();
    let args = ["--adapter", "claude", "--credential-file", ".fake/login"];

    let output = probe_with_home(&host, &cli, Path::new(""), &args);
    assert_eq!(
        (output.status.code(), stderr(&output)),
        (
            Some(1),
            "error: --credential-file names a file under HOME, and HOME is not set\n".to_string()
        )
    );
    let output = probe_with_home(&host, &cli, &home, &args);
    assert!(
        stderr(&output)
            .starts_with("error: credential file ~/.fake/login cannot be read: No such file"),
        "{}",
        stderr(&output)
    );

    let login = home.join(".fake/login");
    std::fs::write(&login, "operator\n").unwrap();
    std::fs::set_permissions(&login, std::fs::Permissions::from_mode(0o600)).unwrap();
    let output = probe_with_home(&host, &cli, &home, &args);
    let report = printed_report(&output);
    let evidence = report["facts"]["headless"]["evidence"].as_str().unwrap();
    assert!(
        evidence.starts_with(
            "one turn ran under a scratch HOME with only these credentials bound: [~/.fake/login]; "
        ),
        "{evidence}"
    );
    assert_eq!(report["facts"]["headless"]["value"]["exit"], 0);
    assert_eq!(std::fs::read_to_string(&login).unwrap(), "operator\n");
}
