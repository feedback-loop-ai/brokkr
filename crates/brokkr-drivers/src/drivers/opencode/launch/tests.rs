use serde_json::{json, Value};

use super::*;
use crate::adapter_data::AdapterKind;
use crate::drivers::SeatArgv;

const MODEL: &str = "alibaba-token-plan/qwen4-max";
const EFFORT: &str = "high";

fn plan(root: &Path, args: &[&str], session: Option<&str>) -> Result<Plan, LaunchError> {
    let extra: Vec<_> = args.iter().map(|arg| arg.to_string()).collect();
    let seat = SeatArgv::parse_for(AdapterKind::Opencode, &extra);
    let input = json!({"scratch_dir": root.join("scratch")});
    Plan::build(
        &LaunchContext {
            bin: "opencode",
            seat: &seat,
            prompt: "Reply READY",
            workdir: root.to_str().unwrap(),
            input: &input,
            session,
            bindings: &[],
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
            "*": "allow", "bash": {"*": "deny"}, "external_directory": "deny", "doom_loop": "deny",
            "read": {"*": "allow", "*.env": "deny", "*.env.*": "deny"}
        },
        "tools": {"webfetch": false},
        "snapshot": false
    })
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
    assert_eq!(
        launch.argv,
        [
            "opencode",
            "run",
            "--pure",
            "--format",
            "json",
            "--title",
            "Brokkr",
            "-m",
            MODEL,
            "--variant",
            EFFORT
        ]
    );
    let mut expected = golden_config();
    expected["instructions"] = json!([instructions]);
    expected["permission"]["bash"] =
        json!({"*": "deny", "cargo *": "allow", "gh pr view *": "allow"});
    assert_eq!(config(&launch), expected);
    let home = Path::new(&launch.env["HOME"]);
    assert_eq!(home.parent(), Some(root.join("scratch").as_path()));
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
    assert_eq!(config(&launch), golden_config());
    let expected = [
        "HOME",
        "OPENCODE_CONFIG_CONTENT",
        "OPENCODE_DISABLE_AUTOUPDATE",
        "OPENCODE_DISABLE_CLAUDE_CODE",
        "OPENCODE_DISABLE_EXTERNAL_SKILLS",
        "OPENCODE_DISABLE_MODELS_FETCH",
        "OPENCODE_DISABLE_PROJECT_CONFIG",
        "OPENCODE_MODELS_PATH",
        "OPENCODE_PURE",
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
    let env = child_environment(BTreeMap::new(), "ALIBABA_TOKEN_PLAN_API_KEY", |name| {
        hostile.get(name).map(OsString::from)
    });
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
    for (model, effort) in [("deepseek/deepseek-flash", "medium"), (MODEL, "max")] {
        assert!(matches!(
            plan(dir.path(), &["-m", model, "--variant", effort], None),
            Err(LaunchError::Effort { model: m, effort: e }) if m == model && e == effort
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
    assert!(matches!(
        plan(root, &pin, Some("session")),
        Err(LaunchError::Resume)
    ));
    assert!(matches!(
        plan(root, &pin[..2], None),
        Err(LaunchError::MissingPin)
    ));
    assert!(matches!(
        plan(root, &["-m", "opencode/big-pickle", "--variant", EFFORT], None),
        Err(LaunchError::Model(model)) if model == "opencode/big-pickle"
    ));
    assert!(matches!(
        plan(root, &[pin.as_slice(), &["--auto"]].concat(), None),
        Err(LaunchError::Options(words)) if words == "--auto"
    ));
    for glob in [
        "*",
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
fn product_catalog_equals_the_controller_pin() {
    assert_eq!(
        CATALOG,
        include_bytes!(
            "../../../../../../docs/evidence/adapters/opencode-cli-1-19/catalog-pin.json"
        )
    );
}
