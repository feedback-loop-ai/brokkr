use serde_json::{json, Value};

use super::*;
use crate::adapter_data::AdapterKind;
use crate::drivers::SeatArgv;
use crate::native_controls::{
    SealedAssessment, SealedBoundary, SealedServers, SealedServing, SERVING_INPUTS,
};

const MODEL: &str = "alibaba-token-plan/qwen4-max";
const EFFORT: &str = "high";

fn plan(root: &Path, args: &[&str], session: Option<&str>) -> Result<Plan, LaunchError> {
    let input = json!({
        "scratch_dir": root.join("scratch"),
        "result_path": root.join("results/result.json"),
    });
    plan_in(root, root.to_str().unwrap(), args, &input, session)
}

pub(crate) fn plan_in(
    root: &Path,
    workdir: &str,
    args: &[&str],
    input: &Value,
    session: Option<&str>,
) -> Result<Plan, LaunchError> {
    let extra: Vec<_> = args.iter().map(|arg| arg.to_string()).collect();
    let seat = SeatArgv::parse_for(AdapterKind::Opencode, &extra);
    Plan::build(
        &LaunchContext {
            services: crate::DriverServices::default(),
            bin: "opencode",
            seat: &seat,
            prompt: "Reply READY",
            workdir,
            input,
            session,
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
            idempotency_key: None,
        },
        &root.join("managed"),
    )
}

fn build_plan(
    root: &Path,
    workdir: &Path,
    input: &Value,
    seat: &SeatArgv,
    secrets: crate::drivers::secret_mask::AttemptSecrets,
) -> Result<Plan, LaunchError> {
    Plan::build(
        &LaunchContext {
            services: crate::drivers::opencode::auth::tests::services(),
            bin: "opencode",
            seat,
            prompt: "Reply READY",
            workdir: workdir.to_str().unwrap(),
            input,
            session: None,
            secrets,
            idempotency_key: None,
        },
        &root.join("managed"),
    )
}

fn config(plan: &Plan) -> Value {
    serde_json::from_str(plan.env["OPENCODE_CONFIG_CONTENT"].to_str().unwrap()).unwrap()
}

fn golden_config() -> Value {
    json!({
        "enabled_providers": ["alibaba-token-plan"],
        "provider": {"alibaba-token-plan": {"options": {"baseURL": "https://token-plan.maas.qwencloudapi.com/compatible-mode/v1"}}},
        "permission": {
            "*": "deny", "shell": shell_rules(), "external_directory": "deny", "doom_loop": "deny",
            "read": {"*": "allow", "*.env": "deny", "*.env.*": "deny"},
            "edit": "allow", "write": "allow", "glob": "allow", "grep": "allow", "skill": "allow",
            "execute": "deny", "webfetch": "deny", "websearch": "deny", "question": "deny"
        },
        "snapshot": false
    })
}

fn shell_rules() -> Value {
    json!({"*":"deny","*;*":"deny","*&*":"deny","*|*":"deny","*$(*":"deny","*`*":"deny","*>*":"deny","*<*":"deny","*\n*":"deny"})
}

fn assert_argv(launch: &Plan) {
    // Record items 1, 9, 25, 40 and 46, and operator ruling 2.
    assert_eq!(
        launch.argv,
        [
            "opencode",
            "run",
            "--standalone",
            "--print-logs",
            "--format",
            "json",
            "--title",
            "Brokkr",
            "-m",
            "alibaba-token-plan/qwen4-max#high",
            "-s",
            &launch.session,
        ]
    );
    assert!(brokkr_core::seat::is_opencode_session_id(&launch.session));
}

#[test]
fn launch_with_grants_and_instructions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let instructions = root.join("AGENTS.md");
    fs::write(&instructions, "House word: MARLIN").unwrap();
    let launch = plan(
        &root,
        &[
            "-m",
            MODEL,
            "--variant",
            EFFORT,
            GRANTS_FLAG,
            "cargo *,gh pr view *",
        ],
        None,
    )
    .unwrap();
    assert_argv(&launch);
    assert_environment(&launch);
    // Decision 0187: AGENTS.md is delivered via the engine seat prompt, not
    // opencode's per-driver instructions path, even when AGENTS.md exists in workdir.
    let mut expected = golden_config();
    expected["permission"]["shell"]["cargo *"] = json!("allow");
    expected["permission"]["shell"]["gh pr view *"] = json!("allow");
    assert_eq!(config(&launch), expected);
    let home = Path::new(&launch.env["HOME"]);
    for seat_path in [
        root.join("scratch"),
        root.join("results"),
        root.to_path_buf(),
    ] {
        assert!(!home.starts_with(seat_path));
    }
    assert_eq!(home.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    let xdg = Path::new(&launch.env["XDG_CONFIG_HOME"]);
    assert_eq!(xdg, home.join("config"));
    assert_eq!(
        fs::metadata(xdg.join("opencode"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o555
    );
    assert_eq!(
        fs::read(Path::new(&launch.env["OPENCODE_MODELS_PATH"])).unwrap(),
        CATALOG
    );
}

#[test]
fn launch_without_grants_or_instructions() {
    let dir = tempfile::tempdir().unwrap();
    let launch = plan(dir.path(), &["-m", MODEL, "--variant", EFFORT], None).unwrap();
    assert_argv(&launch);
    assert_environment(&launch);
    assert_eq!(config(&launch), golden_config());
}

fn assert_environment(launch: &Plan) {
    // Record host environment and items 13, 18, 21, 22, 24, 26, 43 and 52.
    // The private socket directory follows the pty-socket-dir-env turn.
    let home = Path::new(&launch.env["HOME"]);
    let config_dir = home.join("config/opencode");
    assert_eq!(
        config_dir.metadata().unwrap().permissions().mode() & 0o777,
        0o555
    );
    let service = config_dir.join("service.json");
    assert_eq!(fs::read(&service).unwrap(), br#"{"disabled":true}"#);
    assert_eq!(
        service.metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
    for (name, value) in [
        ("TMPDIR", "tmp"),
        ("OPENCODE_PTY_SOCKET_DIR", "tmp"),
        ("XDG_CONFIG_HOME", "config"),
        ("XDG_DATA_HOME", "data"),
        ("XDG_CACHE_HOME", "cache"),
        ("XDG_STATE_HOME", "state"),
        ("OPENCODE_MODELS_PATH", "catalog.json"),
        ("OPENCODE_DB", "store/sessions.db"),
    ] {
        assert_eq!(Path::new(&launch.env[name]), home.join(value));
    }
    for switch in [
        "OPENCODE_DISABLE_AUTOUPDATE",
        "OPENCODE_DISABLE_CLAUDE_CODE",
        "OPENCODE_DISABLE_DEFAULT_PLUGINS",
        "OPENCODE_DISABLE_FREE_MODELS",
        "OPENCODE_DISABLE_MODELS_FETCH",
        "OPENCODE_DISABLE_PROJECT_CONFIG",
    ] {
        assert_eq!(launch.env[switch], "1");
    }
    let expected = [
        "HOME",
        "OPENCODE_CONFIG_CONTENT",
        "OPENCODE_DB",
        "OPENCODE_DISABLE_AUTOUPDATE",
        "OPENCODE_DISABLE_CLAUDE_CODE",
        "OPENCODE_DISABLE_DEFAULT_PLUGINS",
        "OPENCODE_DISABLE_FREE_MODELS",
        "OPENCODE_DISABLE_MODELS_FETCH",
        "OPENCODE_DISABLE_PROJECT_CONFIG",
        "OPENCODE_MODELS_PATH",
        "OPENCODE_PTY_SOCKET_DIR",
        "TMPDIR",
        "XDG_CACHE_HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
    ];
    let fixed = |name| !["PATH", "LANG", "LC_ALL", "ALIBABA_TOKEN_PLAN_API_KEY"].contains(&name);
    assert_eq!(
        launch
            .env
            .keys()
            .map(String::as_str)
            .filter(|name| fixed(name))
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn launch_uses_only_the_named_provider_key_and_host_basics() {
    let hostile = BTreeMap::from([
        ("PATH", "/usr/bin:/bin"),
        ("ALIBABA_TOKEN_PLAN_API_KEY", "example-key"),
        ("OPENCODE_CONFIG", "project.json"),
        ("OPENCODE_PERMISSION", "{}"),
        ("OPENCODE_DB", "other.db"),
        ("HOME", "/operator"),
        ("DEEPSEEK_API_KEY", "other-key"),
    ]);
    let env = child_environment(
        BTreeMap::new(),
        Some("ALIBABA_TOKEN_PLAN_API_KEY"),
        |name| hostile.get(name).map(OsString::from),
    );
    assert_eq!(
        env,
        BTreeMap::from([
            ("ALIBABA_TOKEN_PLAN_API_KEY".into(), "example-key".into()),
            ("PATH".into(), "/usr/bin:/bin".into()),
        ])
    );
}

#[test]
fn launch_refuses_unpinned_efforts() {
    let dir = tempfile::tempdir().unwrap();
    for (model, effort) in [
        ("deepseek/deepseek-flash", "medium"),
        ("deepseek/deepseek-flash", "none"),
        (MODEL, "max"),
    ] {
        assert!(matches!(
            plan(dir.path(), &["-m", model, "--variant", effort], None),
            Err(LaunchError::Effort { model: m }) if m == model
        ));
    }
}

#[test]
fn managed_config_is_refused_before_staging() {
    let dir = tempfile::tempdir().unwrap();
    let args = ["-m", MODEL, "--variant", EFFORT];
    let managed = dir.path().join("managed");
    fs::create_dir(&managed).unwrap();
    for name in ["opencode.json", "opencode.jsonc"] {
        let path = managed.join(name);
        fs::write(&path, "{}").unwrap();
        assert!(
            matches!(plan(dir.path(), &args, None), Err(LaunchError::Managed(file)) if file == path)
        );
        assert!(!dir.path().join("scratch").exists());
        fs::remove_file(path).unwrap();
    }
    assert_eq!(plan(dir.path(), &args, None).unwrap().argv[1], "run");
}

#[test]
fn pin_and_grants_only_admit_the_seat_controls() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let pin = ["-m", MODEL, "--variant", EFFORT];
    let declined = plan(root, &pin, Some("session")).unwrap();
    assert_eq!(
        declined.decline.as_ref().map(Decline::token),
        Some("unsupported-resume")
    );
    assert_eq!(declined.offered, None);
    assert!(matches!(
        plan(root, &pin[..2], None),
        Err(LaunchError::MissingPin)
    ));
    assert!(matches!(
        plan(
            root,
            &["-m", "opencode/big-pickle", "--variant", EFFORT],
            None
        ),
        Err(LaunchError::Model)
    ));
    assert!(matches!(
        plan(root, &[pin.as_slice(), &["--auto"]].concat(), None),
        Err(LaunchError::Options(words)) if words == "--auto"
    ));
    assert!(matches!(
        plan(root, &[pin.as_slice(), &["--auto", "cargo *"]].concat(), None),
        Err(LaunchError::Options(words)) if words == "--auto"
    ));
    for glob in [
        "*",
        "cargo  test *",
        "cargo *; touch *",
        "cargo * && touch *",
        "cargo $(touch) *",
    ] {
        assert!(matches!(
            plan(root, &[pin.as_slice(), &[GRANTS_FLAG, glob]].concat(), None),
            Err(LaunchError::Grant(words)) if words == glob
        ));
    }
}

#[test]
fn option_diagnostics_name_only_flags_and_never_echo_values() {
    let joined = |extra: &[&str]| {
        options_diagnostic(
            &extra
                .iter()
                .map(|part| part.to_string())
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(joined(&["--auto", "cargo *"]), "--auto");
    assert_eq!(joined(&["--unknown=secret", "foo=bar"]), "--unknown");
    assert_eq!(
        joined(&["-m", "secret", "--variant", "other"]),
        "-m --variant"
    );
    assert_eq!(joined(&["-mSENTINEL"]), "-m");
    assert_eq!(joined(&["-ssecret", "-", "--"]), "-s");
    assert_eq!(joined(&["--=secret"]), "unadmitted seat arguments");
    assert_eq!(joined(&["foo=bar"]), "unadmitted seat arguments");

    let dir = tempfile::tempdir().unwrap();
    let error = match plan(
        dir.path(),
        &["-m", MODEL, "--variant", EFFORT, "-mSENTINEL"],
        None,
    ) {
        Err(error) => error,
        Ok(_) => panic!("the joined short option must refuse"),
    };
    assert!(
        matches!(error, LaunchError::Options(ref words) if words == "-m"),
        "{error:?}"
    );
    assert!(!error.to_string().contains("SENTINEL"), "{error}");
}

#[test]
fn duplicate_variant_refusal_never_echoes_its_raw_value() {
    let dir = tempfile::tempdir().unwrap();
    let sentinel = "duplicate-variant-sentinel-secret-1234";
    let error = match plan(
        dir.path(),
        &["-m", MODEL, "--variant", EFFORT, "--variant", sentinel],
        None,
    ) {
        Err(error) => error,
        Ok(_) => panic!("the duplicate variant must refuse"),
    };
    assert!(
        matches!(error, LaunchError::Options(ref words) if words == "--variant"),
        "{error:?}"
    );
    assert!(!error.to_string().contains(sentinel), "{error}");
}

#[test]
fn product_catalog_equals_the_controller_pin() {
    let declared: Value = serde_json::from_slice(CATALOG).unwrap();
    let pin: Value = serde_json::from_slice(
        &fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/evidence/adapters/opencode-cli-2-5/catalog-pin-with-google.json"
        ))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(declared, pin);
}

#[test]
fn opencode_defaults_to_the_current_workdir_and_stages_without_scratch() {
    let dir = tempfile::tempdir().unwrap();
    let launch = plan_in(
        dir.path(),
        "",
        &["-m", MODEL, "--variant", EFFORT],
        &json!({}),
        None,
    )
    .unwrap();
    assert_eq!(launch.directory, std::env::current_dir().unwrap());
    assert_eq!(
        Path::new(&launch.env["HOME"]).parent(),
        Some(mcp::host_config_root("", &json!({})).unwrap().as_path())
    );
}

#[test]
fn opencode_refuses_an_uncheckable_managed_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let args = ["-m", MODEL, "--variant", EFFORT];
    let managed = root.join("managed");
    fs::write(&managed, "").unwrap();
    assert!(matches!(
        plan(root, &args, None),
        Err(LaunchError::ConfigCheck(file, error))
            if file == managed.join("opencode.json") && error.kind() == std::io::ErrorKind::NotADirectory
    ));
}

#[test]
fn opencode_composition_keeps_the_verified_argv() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let authored = ["-m", MODEL, "--variant", EFFORT];
    let fragment = [GRANTS_FLAG, "cargo *"];
    let args = [authored.as_slice(), fragment.as_slice()].concat();
    let raw = args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
    let mut input = json!({
        "native_controls": {
            "inventory": "known", "provider": "opencode", "harness": "opencode",
            "on": [], "off": ["web-fetch", "web-search"], "guards": [], "argv": []
        },
        "launch_arguments": {"authored": authored, "managed": fragment},
        "scratch_dir": root.join("scratch")
    });
    let composed = adapters::composed_launch("opencode", &raw, &input).unwrap();
    assert_eq!(composed.extra, raw);
    assert_eq!(composed.managed, Vec::<String>::new());
    let launch = plan_in(root, root.to_str().unwrap(), &args, &input, None).unwrap();
    assert_eq!(
        config(&launch)["permission"]["shell"]["cargo *"],
        json!("allow")
    );

    input["native_controls"]["argv"] = json!(["--auto"]);
    assert!(matches!(
        plan_in(root, root.to_str().unwrap(), &args, &input, None),
        Err(LaunchError::Options(words))
            if words == format!("-m --variant {GRANTS_FLAG} --auto")
    ));
}

pub(crate) fn boxed_input(root: &Path) -> Value {
    let sealed = SealedServing {
        dialect: crate::native_controls::SealedDialect {
            stands: Some(SealedBoundary::Namespace),
            ..Default::default()
        },
        spec: Some(crate::hands::HandsSpec::default()),
        isolation: crate::native_controls::SealedIsolation {
            cold: SealedAssessment::Measured,
            servers: SealedServers::Hands,
            ..Default::default()
        },
        ..Default::default()
    };
    json!({
        "hands": "boxed", "boundary": "namespace",
        "artifact_root": root.join("artifacts"), SERVING_INPUTS: sealed.value()
    })
}

#[test]
fn opencode_boxed_launch_carries_only_the_workspace_tool() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let workdir = root.to_str().unwrap();
    let args = ["-m", MODEL, "--variant", EFFORT];
    let input = boxed_input(root);
    let mut boxed_args = args.to_vec();
    boxed_args.extend([GRANTS_FLAG, "cargo *"]);
    let boxed = plan_in(root, workdir, &boxed_args, &input, None).unwrap();
    assert_argv(&boxed);
    assert_environment(&boxed);
    let command = crate::hands::serve_args_encoded_with(
        root,
        &root.join("artifacts"),
        &crate::hands::Sealed::default(),
        &crate::hands::HandsSpec::default(),
        Default::default(),
    );
    let executable = std::env::current_exe().unwrap();
    let command = ArgvBuilder::new(executable.to_str().unwrap())
        .args(command)
        .build();
    let mut expected = golden_config();
    expected["mcp"] = json!({"brokkr": {"type": "local", "command": command, "enabled": true}});
    expected["permission"] = json!({
        "*": "deny", "brokkr_workspace": "allow", "execute": "deny", "external_directory": "deny", "doom_loop": "deny"
    });
    let config_bytes = boxed.env["OPENCODE_CONFIG_CONTENT"].to_str().unwrap();
    let wire: BoxedWire = serde_json::from_str(config_bytes).unwrap();
    assert_eq!(
        wire.permission.0,
        [
            ("*".to_owned(), "deny".to_owned()),
            ("brokkr_workspace".to_owned(), "allow".to_owned()),
            ("execute".to_owned(), "deny".to_owned()),
            ("external_directory".to_owned(), "deny".to_owned()),
            ("doom_loop".to_owned(), "deny".to_owned()),
        ]
    );
    let servers: Vec<&str> = wire.mcp.0.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(servers, ["brokkr"]);
    assert_eq!(config(&boxed), expected);
}

#[derive(Deserialize)]
struct BoxedWire {
    permission: OrderedMap<String>,
    mcp: OrderedMap<serde::de::IgnoredAny>,
}

struct OrderedMap<V>(Vec<(String, V)>);

impl<'de, V: Deserialize<'de>> Deserialize<'de> for OrderedMap<V> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Wire<V>(std::marker::PhantomData<V>);
        impl<'de, V: Deserialize<'de>> serde::de::Visitor<'de> for Wire<V> {
            type Value = OrderedMap<V>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut entries = Vec::new();
                while let Some(pair) = map.next_entry::<String, V>()? {
                    entries.push(pair);
                }
                Ok(OrderedMap(entries))
            }
        }
        deserializer.deserialize_map(Wire(std::marker::PhantomData))
    }
}

#[test]
fn opencode_boxed_launch_refuses_to_fall_back_to_native_tools() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let args = ["-m", MODEL, "--variant", EFFORT];
    let mut unmeasured = boxed_input(root);
    unmeasured[SERVING_INPUTS]["isolation"]["cold"] = json!("unmeasured");
    for input in [json!({"hands":"boxed"}), unmeasured] {
        assert!(matches!(
            plan_in(root, root.to_str().unwrap(), &args, &input, None),
            Err(LaunchError::Isolation(mcp::McpRefusal::NotSealed {
                provider: "opencode"
            }))
        ));
    }
}

#[test]
fn boxed_opencode_validates_the_kept_home_on_both_launches() {
    let dir = tempfile::tempdir().unwrap();
    let mut input = boxed_input(dir.path());
    input[SERVING_INPUTS]["isolation"]["replacement"] = json!("measured");
    input[KEPT_SESSION_HOME] = json!(dir.path().join("invalid-kept-home"));
    input["resume_context"] = json!({
        "declared_transcript_kind": "opencode-session",
        "declared_root_session_kind": "opencode-session"
    });

    let launch = |offer| {
        plan_in(
            dir.path(),
            dir.path().to_str().unwrap(),
            &["-m", MODEL, "--variant", EFFORT],
            &input,
            offer,
        )
    };
    for offer in [None, Some("ses_kept")] {
        assert!(matches!(launch(offer), Err(LaunchError::Target)));
    }
}

pub(crate) fn durable_attempt(root: &Path) -> PathBuf {
    let keyed = brokkr_hands::hands::Keyed::of(root, &root.join("workspace/.forge"));
    keyed.anchor().unwrap();
    keyed
        .path()
        .join(brokkr_hands::hands::SEAT_SCRATCH)
        .join(uuid::Uuid::from_u128(1).to_string())
        .join("kept-test-seat")
}

#[test]
fn opencode_durable_store_refuses_links_in_the_keyed_scratch_path() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let other = root.join("elsewhere");
    fs::create_dir(&other).unwrap();
    let attempt = durable_attempt(&root);
    let scratch = attempt.parent().unwrap().parent().unwrap();
    let input = json!({
        KEPT_SESSION_HOME: attempt,
        "resume_context": {"declared_transcript_kind": "opencode-session"}
    });

    let linked_root = root.join("linked-root");
    std::os::unix::fs::symlink(&root, &linked_root).unwrap();
    let mut linked_input = input.clone();
    linked_input[KEPT_SESSION_HOME] = json!(linked_root.join(attempt.strip_prefix(&root).unwrap()));
    assert!(matches!(
        plan_in(
            &root,
            root.to_str().unwrap(),
            &["-m", MODEL, "--variant", EFFORT],
            &linked_input,
            None,
        ),
        Err(LaunchError::Protected(brokkr_hands::protected::Unprotected::Linked(path)))
            if path == linked_root
    ));

    for link in [scratch, attempt.as_path()] {
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        fs::set_permissions(link.parent().unwrap(), fs::Permissions::from_mode(0o700)).unwrap();
        std::os::unix::fs::symlink(&other, link).unwrap();
        let result = plan_in(
            &root,
            root.to_str().unwrap(),
            &["-m", MODEL, "--variant", EFFORT],
            &input,
            None,
        );
        let Err(error @ LaunchError::KeptSite(_)) = result else {
            panic!("opencode must refuse the kept home at {}", link.display());
        };
        crate::drivers::tests::helpers::assert_linked_kept_site(AdapterKind::Opencode, &error);
        assert_eq!(fs::read_dir(&other).unwrap().count(), 0);
        fs::remove_file(link).unwrap();
    }
}

#[test]
fn opencode_refuses_an_exposed_keyed_anchor_before_creating_a_store() {
    use crate::drivers::tests::helpers::{assert_exposed_kept_anchor, expose_kept_anchor};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let home = durable_attempt(&root);
    let anchor = home.ancestors().nth(3).unwrap();
    fs::remove_dir(anchor).unwrap();
    let launch = |path: &Path| {
        let input = json!({
            KEPT_SESSION_HOME: path,
            "resume_context": {"declared_transcript_kind": "opencode-session"}
        });
        plan_in(
            &root,
            root.to_str().unwrap(),
            &["-m", MODEL, "--variant", EFFORT],
            &input,
            None,
        )
    };

    let alias = home.with_file_name(Path::new(".").join(home.file_name().unwrap()));
    assert!(matches!(launch(&alias), Err(LaunchError::Target)));
    assert_eq!(
        anchor.symlink_metadata().unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );

    DurableHome::open(&home).unwrap();
    let expected = expose_kept_anchor(anchor);
    let Err(error @ LaunchError::Protected(_)) = launch(&home) else {
        panic!("opencode must refuse the exposed anchor")
    };
    assert_exposed_kept_anchor(AdapterKind::Opencode, &error, &expected);
    assert_eq!(fs::read_dir(anchor).unwrap().count(), 0);
}

#[test]
fn opencode_store_without_durable_scratch_drops_with_the_launch() {
    let dir = tempfile::tempdir().unwrap();
    let args = ["-m", MODEL, "--variant", EFFORT];
    let workdir = dir.path().to_str().unwrap();
    let mut input = json!({KEPT_SESSION_HOME: 1});
    let launch = plan_in(dir.path(), workdir, &args, &input, None).unwrap();
    input["resume_context"] = json!({"declared_transcript_kind": "opencode-session"});
    assert!(matches!(
        plan_in(dir.path(), workdir, &args, &input, None),
        Err(LaunchError::Target)
    ));
    let home = launch.store.home.clone();
    assert!(home.is_dir());
    assert_eq!(home.parent(), Some(Path::new(&launch.env["HOME"])));
    drop(launch);
    assert_eq!(
        home.symlink_metadata().unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
}

/// The scratch directory of `test`, given only once it plays alone. A sibling
/// test's fork holds a copy of a dropped store's lease until its exec, so a
/// rejoin beside the suite can find the store still locked (#1088).
pub(crate) fn own_tempdir(test: &str) -> Option<tempfile::TempDir> {
    crate::process::in_its_own_engine(test).then(|| tempfile::tempdir().unwrap())
}

#[test]
fn opencode_rejoin_requires_a_well_formed_owned_target_inside_the_keyed_tree() {
    let Some(dir) = own_tempdir("drivers::opencode::launch::tests::opencode_rejoin_requires_a_well_formed_owned_target_inside_the_keyed_tree") else {
        return;
    };
    let root = dir.path().canonicalize().unwrap();
    let home = DurableHome::open(&durable_attempt(&root)).unwrap();
    let store = Store::cold(Some(&home), &root, store::Kind::Native).unwrap();
    let path = store.home.clone();
    fs::write(store.database(), "data").unwrap();
    drop(store);
    let id = "ses_d9fec988dffegkFyftU7NRmQvj";
    let args = ["-m", MODEL, "--variant", EFFORT].map(str::to_owned);
    let seat = SeatArgv::parse_for(AdapterKind::Opencode, &args);
    let rejoin = |id, input: &Value| {
        let ctx = LaunchContext {
            services: crate::DriverServices::default(),
            bin: "opencode",
            seat: &seat,
            prompt: "",
            workdir: root.to_str().unwrap(),
            input,
            session: Some(id),
            secrets: crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
            idempotency_key: None,
        };
        Store::rejoin(&ctx, id, &home, store::Kind::Native)
    };
    let input = |target: Value| json!({"resume_context": {"owned_target": target}});
    let owned = json!({"provider_id": id, "persistence_locator": id, "persistence_home": path});
    assert_eq!(rejoin(id, &input(owned.clone())).unwrap().home, path);
    assert!(matches!(rejoin(id, &json!({})), Err(LaunchError::Target)));
    assert!(matches!(
        rejoin(id, &input(Value::Null)),
        Err(LaunchError::Target)
    ));
    assert!(matches!(
        rejoin("--fork", &input(owned.clone())),
        Err(LaunchError::Target)
    ));
    for (field, invalid) in [
        ("provider_id", json!("ses_other")),
        ("persistence_locator", json!("ses_other")),
        ("persistence_home", json!(path.with_file_name("other"))),
        (
            "persistence_home",
            json!(root.join(path.file_name().unwrap())),
        ),
    ] {
        let mut target = owned.clone();
        target[field] = invalid;
        assert!(
            matches!(rejoin(id, &input(target.clone())), Err(LaunchError::Target)),
            "{target}"
        );
    }
}

#[test]
fn opencode_resume_requires_measured_isolation_even_with_matching_standing() {
    let ((boundary, hands), _) = REJOIN.standing;
    let input = json!({
        "boundary": boundary,
        "hands": hands,
        "resume_context": {"declared_root_session_kind": "opencode-session"},
    });
    assert!(matches!(
        REJOIN.assess(&input, true, false, Some(())),
        Ok(Err(Decline::Restrictions))
    ));
    assert!(matches!(
        REJOIN.assess(&input, true, true, Some(())),
        Ok(Err(Decline::Gate("unsupported-resume")))
    ));
}

#[test]
fn shell_permission_block_orders_operator_denials_after_grants() {
    let dir = tempfile::tempdir().unwrap();
    let plan = plan(
        dir.path(),
        &[
            "-m",
            MODEL,
            "--variant",
            EFFORT,
            GRANTS_FLAG,
            "ls *,git status *",
        ],
        None,
    )
    .unwrap();
    let content = plan.env["OPENCODE_CONFIG_CONTENT"].to_str().unwrap();
    // Translation uses last-match-wins (item 30). Take rule order from the
    // wire, since serde_json's object map would sort it before the check.
    let (shell, _) = content
        .split_once(r#""shell":{"#)
        .unwrap()
        .1
        .split_once('}')
        .unwrap();
    let rules: Vec<_> = shell
        .split(',')
        .map(|rule| {
            let (pattern, effect) = rule.split_once(':').unwrap();
            (serde_json::from_str::<String>(pattern).unwrap(), effect)
        })
        .collect();
    assert_eq!(
        rules,
        [
            ("*".to_owned(), "\"deny\""),
            ("ls *".to_owned(), "\"allow\""),
            ("git status *".to_owned(), "\"allow\""),
            ("*;*".to_owned(), "\"deny\""),
            ("*&*".to_owned(), "\"deny\""),
            ("*|*".to_owned(), "\"deny\""),
            ("*$(*".to_owned(), "\"deny\""),
            ("*`*".to_owned(), "\"deny\""),
            ("*>*".to_owned(), "\"deny\""),
            ("*<*".to_owned(), "\"deny\""),
            ("*\n*".to_owned(), "\"deny\""),
        ]
    );
}

#[test]
fn ultra_models_and_efforts_match_the_measured_google_ai_plan_catalog() {
    for (model, ok_efforts, bad_efforts) in [
        (
            "google-ai-plan/gemini-4-neon",
            &["low", "medium", "high", "xhigh"][..],
            &["max", "bogus"][..],
        ),
        (
            "google-ai-plan/gemini-4-carbon",
            &["low", "medium", "high"][..],
            &["xhigh", "max"][..],
        ),
        (
            "google-ai-plan/gemini-4-hydrogen",
            &["low", "medium", "high", "xhigh"][..],
            &["max"][..],
        ),
        (
            "google-ai-plan/gemini-helium",
            &["low", "medium", "high", "xhigh"][..],
            &["max"][..],
        ),
    ] {
        for &effort in ok_efforts {
            let pin = Pin::new(model, effort).unwrap();
            assert!(pin.is_ultra(), "{model}#{effort}");
            assert_eq!(pin.key(), None);
            assert_eq!(pin.provider, OPENCODE_ULTRA_ROUTE);
        }
        for &effort in bad_efforts {
            let err = Pin::new(model, effort).unwrap_err();
            assert!(
                matches!(err, LaunchError::Effort { model: ref m } if m == model),
                "{model}#{effort}: {err:?}"
            );
        }
    }
}

#[test]
fn pin_refuses_catalog_errors_from_an_injected_pin() {
    let model = "deepseek/deepseek-flash";
    assert!(matches!(
        Pin::new_in(model, "high", b"not-json"),
        Err(LaunchError::Config(_))
    ));
    for catalog in [
        &br#"{}"#[..],
        &br#"{"deepseek":{"env":["DEEPSEEK_API_KEY"]}}"#[..],
        &br#"{"deepseek":{"api":"https://example.test","env":[]}}"#[..],
    ] {
        assert!(
            matches!(Pin::new_in(model, "high", catalog), Err(LaunchError::Model)),
            "{}",
            std::str::from_utf8(catalog).unwrap()
        );
    }
}

#[test]
fn shared_ultra_stage_io_error_does_not_name_another_harness() {
    let error = LaunchError::StageRoot(crate::adapters::mcp::StageRootError::Io(
        std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied"),
    ));
    assert_eq!(
        error.to_string(),
        "could not stage the private engine directory and launch configuration: permission denied"
    );
}

#[test]
fn ultra_stage_root_refusals_surface_before_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().join("work");
    fs::create_dir(&workdir).unwrap();
    let scratch_file = dir.path().join("not-a-directory");
    fs::write(&scratch_file, b"x").unwrap();
    let mut input = boxed_input(&workdir);
    input["scratch_dir"] = json!(scratch_file);
    let args = ["-m", "google-ai-plan/gemini-helium", "--variant", "high"].map(str::to_owned);
    let seat = SeatArgv::parse_for(AdapterKind::Opencode, &args);
    let err = build_plan(
        dir.path(),
        &workdir,
        &input,
        &seat,
        crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
    )
    .err()
    .expect("scratch file must refuse");
    assert!(
        matches!(
            err,
            LaunchError::StageRoot(crate::adapters::mcp::StageRootError::ScratchRoot { .. })
        ),
        "{err:?}"
    );
}

#[test]
fn ultra_launch_refuses_unboxed_seats_before_reading_credentials() {
    let dir = tempfile::tempdir().unwrap();
    for model in [
        "google-ai-plan/gemini-4-neon",
        "google-ai-plan/gemini-4-carbon",
        "google-ai-plan/gemini-4-hydrogen",
        "google-ai-plan/gemini-helium",
    ] {
        let err = match plan(dir.path(), &["-m", model, "--variant", "high"], None) {
            Ok(_) => panic!("expected UltraUnboxed for {model}"),
            Err(err) => err,
        };
        assert!(matches!(err, LaunchError::UltraUnboxed), "{model}: {err}");
        assert_eq!(err.to_string(), OPENCODE_ULTRA_BOXING);
    }
}

struct UltraSetup {
    dir: tempfile::TempDir,
    _scratch: tempfile::TempDir,
    workdir: PathBuf,
    input: Value,
    op_db: PathBuf,
}

fn ultra_setup(guard: &mut crate::env_guard::EnvGuard) -> UltraSetup {
    let dir = tempfile::tempdir().unwrap();
    let xdg_data = dir.path().join("operator-xdg-data");
    let op_db = xdg_data.join("opencode/opencode.db");
    crate::drivers::opencode::auth::tests::create_operator_db(&op_db);
    guard.set("XDG_DATA_HOME", xdg_data.to_str().unwrap());
    let workdir = dir.path().join("work");
    fs::create_dir(&workdir).unwrap();
    let mut input = boxed_input(&workdir);
    let scratch = tempfile::tempdir().unwrap();
    input["scratch_dir"] = json!(scratch.path());
    UltraSetup {
        dir,
        _scratch: scratch,
        workdir,
        input,
        op_db,
    }
}

#[test]
fn ultra_boxed_launch_stages_private_db_and_cleans_up_on_drop() {
    let mut guard = crate::env_guard::EnvGuard::lock();
    let setup = ultra_setup(&mut guard);

    let neon_args = vec![
        "-m".to_owned(),
        "google-ai-plan/gemini-4-neon".to_owned(),
        "--variant".to_owned(),
        "medium".to_owned(),
    ];
    let neon_seat = SeatArgv::parse_for(AdapterKind::Opencode, &neon_args);
    let neon_secrets = crate::drivers::secret_mask::AttemptSecrets::new(Vec::new());
    let neon_plan = build_plan(
        setup.dir.path(),
        &setup.workdir,
        &setup.input,
        &neon_seat,
        neon_secrets.clone(),
    )
    .unwrap();
    let neon_cfg = config(&neon_plan);
    assert_eq!(neon_cfg["enabled_providers"], json!(["google-ai-plan"]));
    assert_eq!(neon_cfg.get("provider"), None);
    assert!(!neon_plan.env.contains_key("DEEPSEEK_API_KEY"));
    assert!(!neon_plan.env.contains_key("ALIBABA_TOKEN_PLAN_API_KEY"));
    let staged_db = PathBuf::from(&neon_plan.env["OPENCODE_DB"]);
    assert_ne!(staged_db, setup.op_db);
    assert_eq!(
        fs::metadata(&staged_db).unwrap().permissions().mode() & 0o777,
        0o600
    );
    // Staged credential secrets were registered into AttemptSecrets.
    assert!(crate::secret::mask_projected(
        crate::drivers::opencode::auth::tests::REFRESH_SECRET,
        &neon_secrets.current()
    )
    .contains("[secret:GOOGLE_AI_PLAN_CREDENTIAL]"));
    drop(neon_plan);
    assert!(!staged_db.exists());
}

fn helium_seat() -> SeatArgv {
    let args = ["-m", "google-ai-plan/gemini-helium", "--variant", "xhigh"].map(str::to_owned);
    SeatArgv::parse_for(AdapterKind::Opencode, &args)
}

#[test]
fn ultra_helium_launch_emits_the_measured_model_declaration() {
    let mut guard = crate::env_guard::EnvGuard::lock();
    let setup = ultra_setup(&mut guard);
    let helium_seat = helium_seat();
    let helium_plan = build_plan(
        setup.dir.path(),
        &setup.workdir,
        &setup.input,
        &helium_seat,
        crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
    )
    .unwrap();
    let helium_cfg = config(&helium_plan);
    assert_eq!(helium_cfg["enabled_providers"], json!(["google-ai-plan"]));
    assert_eq!(
        helium_cfg["provider"],
        json!({
            "google-ai-plan": {
                "models": {
                    "gemini-helium": {
                        "id": "gemini-helium",
                        "name": "Gemini Helium",
                        "limit": { "context": 1_000_000, "output": 65_536 },
                        "variants": {
                            "low": { "thinkingLevel": "low" },
                            "medium": { "thinkingLevel": "medium" },
                            "high": { "thinkingLevel": "high" },
                            "xhigh": { "thinkingLevel": "xhigh" }
                        }
                    }
                }
            }
        })
    );
    drop(helium_plan);
}

#[test]
fn ultra_boxed_launch_refuses_a_missing_operator_db_before_launch() {
    let mut guard = crate::env_guard::EnvGuard::lock();
    let setup = ultra_setup(&mut guard);
    let empty_xdg = setup.dir.path().join("empty-xdg");
    fs::create_dir(&empty_xdg).unwrap();
    guard.set("XDG_DATA_HOME", empty_xdg.to_str().unwrap());
    let helium_seat = helium_seat();
    let missing_err = match build_plan(
        setup.dir.path(),
        &setup.workdir,
        &setup.input,
        &helium_seat,
        crate::drivers::secret_mask::AttemptSecrets::new(Vec::new()),
    ) {
        Ok(_) => panic!("expected UltraCredential SignIn"),
        Err(err) => err,
    };
    assert!(matches!(
        missing_err,
        LaunchError::UltraCredential(crate::drivers::opencode::auth::StageError::SignIn)
    ));
}

#[test]
fn pin_refusals_never_echo_raw_model_or_effort_values() {
    let dir = tempfile::tempdir().unwrap();
    let secret = crate::drivers::opencode::auth::tests::ACCESS_SECRET;
    let effort = match plan(
        dir.path(),
        &["-m", "google-ai-plan/gemini-helium", "--variant", secret],
        None,
    ) {
        Err(error) => error,
        Ok(_) => panic!("the secret effort must refuse"),
    };
    assert!(matches!(effort, LaunchError::Effort { .. }), "{effort:?}");
    assert_eq!(
        effort.to_string(),
        "opencode model 'google-ai-plan/gemini-helium' does not offer the requested effort"
    );
    assert!(!effort.to_string().contains(secret));

    let unknown = match plan(dir.path(), &["-m", secret, "--variant", "high"], None) {
        Err(error) => error,
        Ok(_) => panic!("the secret model must refuse"),
    };
    assert!(matches!(unknown, LaunchError::Model));
    assert_eq!(
        unknown.to_string(),
        "opencode model is outside the pinned catalog"
    );
    assert!(!unknown.to_string().contains(secret));
}
