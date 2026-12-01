#![cfg(unix)]

//! #1461: one dsh hands site with a declared route credential, followed from
//! compile to driver under every boundary. `brokkr doctor` answers for it,
//! the ENGINE seals and dispatches it, and the REAL `{brokkr} driver dsh`
//! reads the spawn input the engine handed it and spawns a fake dsh, which
//! writes whether it holds the credential, never the value. The driver
//! delivers exactly where doctor says "delivered". Under `namespace` with no
//! bubblewrap on the search path, doctor says nothing is delivered and
//! `brokkr run` refuses the bundle. No attempt succeeds: under `namespace`
//! the fake composes nothing, so the launch ends at the composition gate,
//! whose probe is the spawn that holds the credential.

use std::path::{Path, PathBuf};

use brokkr_core::{canonical::sha256_bytes, realms::Boundary};
use brokkr_runtime::{realms::World, Bundle, Engine};
use brokkr_store::Store;
use serde_json::{json, Value};

use crate::route_overlay_driver::{make_executable, patch, policy, write};

/// The store's made-up value: what the fake dsh compares the variable with.
const FAKE: &str = "fake-route-credential-e2e-1461br2";

fn script(path: &Path, body: String) {
    write(path, format!("#!/bin/sh\n{body}").as_bytes());
    make_executable(path);
}

/// The `dashscope` route's provider entry, as its overlay file declares it.
const OVERLAY: &[u8] = b"- id: llm-pi-ai
  config:
    providers:
      dashscope:
        apiKeyEnv: DASHSCOPE_API_KEY
        api: openai-completions
        baseURL: https://dashscope.invalid/v1
        models:
          - id: qwen4-max
";

/// The shipped dsh adapter, its `dashscope` route given an overlay, and a
/// `harness` hands fragment with the MCP shapes that admit it, so the one
/// office compiles under every word.
fn adapter() -> Value {
    let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters/dsh.json");
    let mut adapter: Value =
        serde_json::from_str(&std::fs::read_to_string(shipped).unwrap()).unwrap();
    adapter["routes"]["dashscope"] = json!({
        "egress": "local",
        "overlay": {"file": "overlays/dashscope.yml", "sha256": sha256_bytes(OVERLAY)},
    });
    adapter["hands"]["harness"] = json!({"work": []});
    let shapes = adapter["mcp"]["shapes"].as_array_mut().unwrap();
    let measured = shapes[2].clone();
    for host in ["linux", "macos"] {
        for invocation in ["cold", "replacement"] {
            let mut shape = measured.clone();
            shape["invocation"] = json!(invocation);
            shape["hands"] = json!("harness");
            shape["measured_on"]["host"] = json!(host);
            shapes.push(shape);
        }
    }
    adapter
}

/// A repository at `root` holding the adapter, the hands office on a
/// `dashscope` route and the recipe that seats it.
fn tree(root: &Path) -> PathBuf {
    let json_at = |path: &str, value: Value| write(&root.join(path), value.to_string().as_bytes());
    json_at("adapters/dsh.json", adapter());
    write(&root.join("adapters/overlays/dashscope.yml"), OVERLAY);
    write(&root.join("agents/roles/coder.md"), b"# coder\n");
    json_at(
        "agents/coder.json",
        json!({
            "description": "the route's hands office",
            "charter": "roles/coder.md",
            "models": ["qwen4-max"],
            "efforts": {"qwen4-max": "high"},
            "hands": {"kind": "workspace"},
        }),
    );
    write(&root.join("recipe/role.md"), b"# review\n");
    json_at("recipe/policy.json", policy());
    let limits = json!({"max_attempts": 1, "timeout_seconds": 60});
    json_at(
        "recipe/bundle.json",
        json!({
            "name": "route-credential",
            "policy": "policy.json",
            "seats": {
                "work": {"results": ["complete"], "agent": "coder", "class": "work", "limits": limits},
                "review": {"results": ["clean"], "role": "role.md", "limits": limits,
                    "driver": {"command": ["{brokkr}", "driver", "exec", "--", "true"]}},
            },
        }),
    );
    brokkr_protocol::secret::store_set(&root.join("secrets.env"), "DASHSCOPE_API_KEY", FAKE)
        .unwrap();
    let init = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(root)
        .status()
        .unwrap();
    assert!(init.success(), "git init -q at {}", root.display());
    // A recipe library's mark, so `brokkr run` stands here (decision 0083).
    write(&root.join("recipes/mark/bundle.json"), b"{}");
    root.join("recipe")
}

/// The fake dsh, which notes of each spawn past its version probe whether it
/// holds the store's value, and the engine's `{brokkr}`: the built binary
/// behind a wrapper that points it at that dsh under a home of its own, with
/// no ambient credential.
fn fakes(root: &Path) -> PathBuf {
    let dsh = root.join("fake/dsh");
    let seen = root.join("fake/seen");
    script(
        &dsh,
        format!(
            "case \"$1\" in --version|-V|-v) printf '0.2.1-rc.2\\n'; exit 0 ;; esac\n\
             if [ \"${{DASHSCOPE_API_KEY-}}\" = '{FAKE}' ]; then echo delivered; \
             else echo withheld; fi >> '{}'\nexit 0\n",
            seen.display()
        ),
    );
    let engine = root.join("fake/brokkr");
    script(
        &engine,
        format!(
            "unset DASHSCOPE_API_KEY DSH_HOME\nexport HOME='{}' BROKKR_DSH_BIN='{}'\n\
             exec '{}' \"$@\"\n",
            root.join("fake/home").display(),
            dsh.display(),
            crate::built::bare_path(),
        ),
    );
    std::fs::create_dir_all(root.join("fake/home")).unwrap();
    engine
}

/// The realms map naming `root` as the one realm, under `boundary`.
fn map(root: &Path, boundary: Boundary) -> PathBuf {
    let path = root.join("realms.json");
    let realm = json!({"name": "app", "path": ".", "default_branch": "main",
        "boundary": boundary.word()});
    let map = json!({"schema": "forge.realms/v6", "journal": "forge.db", "realms": [realm]});
    write(&path, map.to_string().as_bytes());
    path
}

/// A search path named `name` holding git and, with `bwrap`, a bubblewrap
/// that answers its version.
fn search_path(root: &Path, name: &str, bwrap: bool) -> PathBuf {
    let path = root.join("fake").join(name);
    std::fs::create_dir_all(&path).unwrap();
    crate::brokkr_folder::plant_git(&path);
    if bwrap {
        script(
            &path.join("bwrap"),
            "echo 'bubblewrap 0.11.0'\n".to_string(),
        );
    }
    path
}

/// `command`, aimed at the recipe's world at `root`, its store and a journal
/// of its own, finding tools on `search` alone, with no ambient credential.
fn aimed<'a>(
    command: &'a mut std::process::Command,
    (root, map, search): (&Path, &Path, &Path),
    journal: &str,
) -> &'a mut std::process::Command {
    command
        .arg("--realms")
        .arg(map)
        .args(["--secrets-file", "secrets.env", "--db", journal])
        .env("PATH", search)
        .env("HOME", root.join("fake/home"))
        .env_remove("DASHSCOPE_API_KEY")
        .current_dir(root)
}

/// Whether `brokkr doctor`, asked of the recipe in this world with `search`
/// to find tools on, says the route's credential is delivered from the store.
fn doctor_says_delivered(alone: &crate::isolated::Alone, world: (&Path, &Path, &Path)) -> bool {
    let mut doctor = alone.brokkr(["doctor", "--bundle", "recipe"]);
    let out = aimed(&mut doctor, world, "doctor.db").output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains("credential dashscope:"), "{said}");
    assert!(!said.contains(FAKE), "{said}");
    said.contains("'DASHSCOPE_API_KEY' is delivered from store")
}

/// Under `namespace` with no bubblewrap on the search path, `brokkr run`
/// refuses the bundle before any driver starts, and doctor says nothing of
/// the site is delivered.
fn an_unlaunchable_site_is_delivered_nothing(
    alone: &crate::isolated::Alone,
    root: &Path,
    map: &Path,
) {
    let bare = search_path(root, "bare", false);
    assert!(!doctor_says_delivered(alone, (root, map, &bare)));
    let mut run = crate::built::brokkr(["run", "--bundle", "recipe", "--feature", "route"]);
    let out = aimed(&mut run, (root, map, &bare), "launch.db")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{said}");
    assert!(
        said.contains("the `namespace` boundary needs `bwrap` on PATH"),
        "{said}"
    );
    assert!(!root.join("fake/seen").exists(), "no driver started");
}

/// What the fake dsh saw once the engine had driven the site under
/// `boundary`: nothing where the engine starts no run.
fn driven(root: &Path, map: &Path, engine: &Path, boundary: Boundary) -> String {
    let mut bundle = Bundle::compile_with_realm(
        &root.join("recipe"),
        &root.join("agents"),
        &root.join("adapters"),
        Some("app"),
        None,
        boundary,
    )
    .expect("the recipe compiles under every word");
    patch(&mut bundle, engine.to_str().unwrap());
    let store = Store::open(&root.join("forge.db")).unwrap();
    let world = World::load(map).unwrap();
    let started = Engine::start_in_world(
        store,
        bundle,
        "route",
        Some(root.to_path_buf()),
        Some(world),
        None,
    );
    match started {
        Ok(mut run) => {
            run.secrets_file = Some(root.join("secrets.env"));
            let ended = run.drive();
            eprintln!("{boundary:?}: the drive ended {ended:?}");
        }
        Err(refused) => eprintln!("{boundary:?}: no run starts: {refused}"),
    }
    std::fs::read_to_string(root.join("fake/seen")).unwrap_or_default()
}

#[test]
fn the_driver_delivers_exactly_where_doctor_says_delivered_under_every_boundary() {
    if !brokkr_protocol::process::in_its_own_engine(
        "route_credential_delivery::the_driver_delivers_exactly_where_doctor_says_delivered_under_every_boundary",
    ) {
        return;
    }
    let Some(alone) = crate::isolated::alone() else {
        return;
    };
    let mut answers = Vec::new();
    for boundary in [
        Boundary::Namespace,
        Boundary::Seatbelt,
        Boundary::Container,
        Boundary::Harness,
        Boundary::Open,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        tree(&root);
        let engine = fakes(&root);
        let map = map(&root, boundary);

        if boundary == Boundary::Namespace {
            an_unlaunchable_site_is_delivered_nothing(&alone, &root, &map);
        }
        let tools = search_path(&root, "tools", true);
        let said = doctor_says_delivered(&alone, (&root, &map, &tools));
        let seen = driven(&root, &map, &engine, boundary);

        let delivered = seen.lines().any(|line| line == "delivered");
        assert_eq!(delivered, said, "{boundary:?}: the driver saw {seen:?}");
        answers.push((boundary, said, !seen.is_empty()));
    }
    // Each word's answer, and whether its engine reached dsh at all: the two
    // boundaries no engine here builds start no run.
    assert_eq!(
        answers,
        [
            (Boundary::Namespace, true, true),
            (Boundary::Seatbelt, false, false),
            (Boundary::Container, false, false),
            (Boundary::Harness, false, true),
            (Boundary::Open, false, true),
        ]
    );
}
