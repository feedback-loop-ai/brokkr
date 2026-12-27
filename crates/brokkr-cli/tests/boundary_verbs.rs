//! Decision 0046 through the binary: the three verbs that start a run
//! refuse a boundary this machine cannot build before any journal row is
//! written (ruling 2); `rerun` compiles in the discovered realm as `run`
//! does (ruling 1); `compile` prints the boundary under each hands site
//! (ruling 1); `doctor` reads the realm's word (ruling 2); and a run whose
//! exec gate stands under `harness` runs unboxed end to end, its record
//! carrying the plain word and its export verifying (rulings 3 and 4).

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

use crate::workspace_root::workspace as workspace_root;

const POLICY: &str = r#"{
  "schema": "forge.phase-machine/v1",
  "phases": ["verify", "review", "done", "stop"],
  "initial": "verify",
  "terminal": ["done", "stop"],
  "rules": [
    {"id": "VERIFY-PASS", "from": "verify", "result": "pass", "next": "review",
     "reason": "the gate passed"},
    {"id": "VERIFY-FAIL", "from": "verify", "result": "fail", "next": "stop",
     "severity": "hard", "reason": "the gate failed"},
    {"id": "REVIEW-CLEAN", "from": "review", "result": "clean", "next": "done",
     "reason": "the review passed"}
  ]
}"#;

/// The gate script: reads the result path off the prompt by line, as the
/// shipped verify seat does, writes the result its second argument names,
/// and reports what its environment holds.
const GATE: &str = r#"#!/bin/sh
prompt_file="$1"
verdict="$2"
result_path=""
while IFS= read -r line; do
    trimmed="${line#"${line%%[![:space:]]*}"}"
    trimmed="${trimmed%"${trimmed##*[![:space:]]}"}"
    trimmed="${trimmed#'\\?\'}"
    case "$trimmed" in /*.json|?:*.json) result_path="$trimmed" ;; esac
done < "$prompt_file"
[ -n "$result_path" ] || exit 2
# Git Bash may expose HOME in MSYS path syntax. Its own converter reports
# the native path that the Rust assertion can canonicalize on Windows.
if command -v cygpath >/dev/null 2>&1; then
    reported_home="$(cygpath -am "$HOME")" || exit 2
else
    reported_home="$(printf '%s' "$HOME" | sed 's|\\|/|g')"
fi
printf '{"result":"%s","notes":"home=%s token=%s marker=%s"}\n' "$verdict" "$reported_home" "${GH_TOKEN:-unset}" "${BROKKR_HANDS_BOX:-unset}" > "$result_path"
"#;

// GATE reports its token in result notes, which failure assertions dump.
// Every fixture launch supplies this value instead of an operator token;
// unboxed hands must still strip it, proving the environment boundary.
const FIXTURE_GH_TOKEN: &str = "boundary-fixture-token";

fn gate_seat(verdicts: &[&str]) -> Value {
    json!({
        "role": "roles/gate.md",
        "results": verdicts,
        "class": "gate",
        "driver": {"command": [
            "{brokkr}", "driver", "exec", "--", "sh", "./scripts/gate.sh", "{prompt_file}", verdicts[0]
        ]},
        "hands": "workspace",
    })
}

struct Workspace {
    dir: tempfile::TempDir,
    /// The HOME every `brokkr` here is given, apart from the workspace a
    /// run operates (decision 0065 slice two, U8a2a).
    home: tempfile::TempDir,
}

impl Workspace {
    /// A workspace holding a bundle whose one seat is an exec gate with
    /// hands running the bundle's own `./scripts/gate.sh`, and a v4 map
    /// naming the workspace itself as a realm under `boundary`. The
    /// workspace is a repository with a clean head, since review is
    /// decided on the head its check accepted (fix round 0109a1r3, H1).
    fn new(boundary: &str) -> Workspace {
        let ws = Workspace {
            dir: crate::brokkr_folder::clean_repository(),
            home: tempfile::tempdir().unwrap(),
        };
        let bundle = ws.bundle_dir();
        std::fs::create_dir_all(bundle.join("scripts")).unwrap();
        std::fs::create_dir_all(bundle.join("roles")).unwrap();
        std::fs::write(bundle.join("policy.json"), POLICY).unwrap();
        std::fs::write(bundle.join("roles/gate.md"), "# gate\n").unwrap();
        std::fs::write(bundle.join("scripts/gate.sh"), GATE).unwrap();
        std::fs::write(
            bundle.join("bundle.json"),
            json!({
                "name": "gated",
                "policy": "policy.json",
                "seats": {
                    "verify": gate_seat(&["pass", "fail"]),
                    "review": gate_seat(&["clean"]),
                }
            })
            .to_string(),
        )
        .unwrap();
        // A gate seat opens the workspace adapters (decision 0021): the
        // shipped exec adapter is copied verbatim rather than invented.
        std::fs::create_dir_all(ws.path().join("adapters")).unwrap();
        std::fs::copy(
            workspace_root().join("adapters/exec.json"),
            ws.path().join("adapters/exec.json"),
        )
        .unwrap();
        ws.map(boundary);
        ws
    }

    fn map(&self, boundary: &str) {
        std::fs::write(
            self.path().join("realms.json"),
            json!({
                "schema": "forge.realms/v4",
                "realms": [{"name": "app", "path": ".", "default_branch": "main", "boundary": boundary}],
                "journal": "forge.db",
            })
            .to_string(),
        )
        .unwrap();
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn bundle_dir(&self) -> PathBuf {
        self.path().join("bundle")
    }

    fn db(&self) -> PathBuf {
        self.path().join("forge.db")
    }

    /// An empty workspace and the HOME beside it.
    fn fresh() -> Workspace {
        let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        Workspace { dir, home }
    }

    fn brokkr(&self, args: &[&str]) -> (Option<i32>, String, String) {
        crate::engine::library(self.path());
        self.unmarked(args)
    }

    /// `brokkr <args>` in the workspace as it stands, with no library mark.
    fn unmarked(&self, args: &[&str]) -> (Option<i32>, String, String) {
        let out = crate::built::brokkr(args)
            .env("GH_TOKEN", FIXTURE_GH_TOKEN)
            .env("HOME", self.home.path())
            .current_dir(self.path())
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn run(&self) -> (Option<i32>, String, String) {
        let bundle = self.bundle_dir();
        let db = self.db();
        self.brokkr(&[
            "run",
            "--bundle",
            bundle.to_str().unwrap(),
            "--feature",
            "boundary proof",
            "--db",
            db.to_str().unwrap(),
        ])
    }

    fn events(&self, run_id: &str) -> Vec<Value> {
        Workspace::events_in(&self.db(), run_id)
    }

    /// The events `db` journaled for `run_id`, by type and payload.
    fn events_in(db: &Path, run_id: &str) -> Vec<Value> {
        let store = brokkr_store::Store::open(db).unwrap();
        store
            .load(run_id)
            .unwrap()
            .into_iter()
            .map(|event| {
                json!({
                    "type": event.event_type,
                    "payload": event.payload,
                })
            })
            .collect()
    }
}

fn run_id(stderr: &str) -> String {
    stderr
        .lines()
        .find_map(|line| {
            line.strip_prefix("run started: ")
                .or_else(|| line.split_once(" as ").map(|(_, rest)| rest))
        })
        .map(|rest| rest.split_whitespace().next().unwrap().to_string())
        .unwrap_or_else(|| panic!("no run id in stderr: {stderr}"))
}

/// Exercise the real compile/run entry points with the reported directory
/// and an independently writable matching sibling. The fix must stop at
/// compilation, before a journal or child interpreter exists. This runs
/// on every OS, but on Unix it does NOT reproduce Rust's Windows command
/// line encoding or Git Bash/MSYS startup globbing; that route is source
/// traced in decision 0048. This proves refusal of this measured spelling,
/// not execution integrity through an unpinned interpreter (0049 ruling
/// 3). No boxed step is driven by this test.
#[test]
fn a_metacharacter_gate_and_its_mutable_matching_sibling_refuse_before_run() {
    for boundary in ["harness", "open"] {
        let ws = Workspace::new(boundary);
        let bundle = ws.bundle_dir();
        let selected = bundle.join("scripts[1]");
        let sibling = bundle.join("scripts1");
        std::fs::rename(bundle.join("scripts"), &selected).unwrap();
        let config_path = bundle.join("bundle.json");
        let mut config: Value =
            serde_json::from_slice(&std::fs::read(&config_path).unwrap()).unwrap();
        for seat in ["verify", "review"] {
            config["seats"][seat]["driver"]["command"][5] = json!("./scripts[1]/gate.sh");
        }
        std::fs::write(&config_path, config.to_string()).unwrap();
        std::fs::create_dir(&sibling).unwrap();
        for contents in ["#!/bin/sh\nexit 1\n", GATE] {
            std::fs::write(sibling.join("gate.sh"), contents).unwrap();
            assert_eq!(
                std::fs::read_to_string(selected.join("gate.sh")).unwrap(),
                GATE
            );
            let (code, _, stderr) = ws.brokkr(&["library", "compile", "--bundle", "bundle"]);
            assert_ne!(code, Some(0), "{stderr}");
            for expected in [
                "component \"scripts[1]\"",
                "character '['",
                "decision 0048",
                "decision 0046 ruling 4",
            ] {
                assert!(stderr.contains(expected), "{stderr}");
            }
            let (code, _, stderr) = ws.run();
            assert_ne!(code, Some(0), "{stderr}");
            assert!(stderr.contains("decision 0048"), "{stderr}");
            assert!(
                !ws.db().exists(),
                "compile refusal must precede the journal"
            );
            assert!(!ws.path().join(".forge/results").exists());
        }
    }
}

/// A Windows drive path is just a filename on Linux, which lets this
/// fixture's prompt parser prove both native and verbatim spellings
/// without pretending to exercise a Windows process loader.
#[cfg(unix)]
#[test]
fn the_gate_fixture_reads_windows_result_paths_from_its_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("gate.sh");
    std::fs::write(&script, GATE).unwrap();
    for prefix in ["", r"\\?\"] {
        let result = r"C:\gate result.json";
        let prompt = dir.path().join("prompt.md");
        std::fs::write(&prompt, format!("Result path:\n\n    {prefix}{result}\n\n")).unwrap();
        let output = Command::new("sh")
            .arg(&script)
            .arg(&prompt)
            .arg("pass")
            .env("HOME", r"C:\Users\carol")
            .env("GH_TOKEN", FIXTURE_GH_TOKEN)
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "{prefix:?}: {output:?}");
        let path = dir.path().join(result);
        let record: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(record["result"], "pass");
        let notes = record["notes"].as_str().unwrap();
        assert!(notes.starts_with("home=C:/Users/carol "));
        assert!(notes.contains(" token=boundary-fixture-token "));
        std::fs::remove_file(path).unwrap();
    }
}

/// `init`'s folder in a fresh repository, its bundle rewritten to exec
/// gates and its map to `boundary`, runs from the root with no flag at
/// all (decision 0083): the gates run unboxed, the journal and results
/// land in the folder's state, and the source writes land in the tree.
#[test]
fn init_in_the_realm_runs_unboxed_gates_after_journal_results_and_source_writes() {
    for boundary in ["harness", "open"] {
        let ws = Workspace::fresh();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .args(args)
                .current_dir(ws.path())
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&output.stderr);
            assert!(output.status.success(), "{said}");
        };
        git(&["init", "-q", "--initial-branch=main"]);
        // Instrumented seats whose fixed environment clears
        // LLVM_PROFILE_FILE leave their default profile in the tree, and a
        // verified candidate counts every untracked file (decision 0122).
        std::fs::write(ws.path().join(".git/info/exclude"), "*.profraw\n").unwrap();
        let (code, _, stderr) = ws.unmarked(&["init", "."]);
        assert_eq!(code, Some(0), "{stderr}");
        let folder = ws.path().join(".brokkr");
        let mut map: Value =
            serde_json::from_slice(&std::fs::read(folder.join("realms.json")).unwrap()).unwrap();
        map["schema"] = json!("forge.realms/v4");
        map["realms"][0]["boundary"] = json!(boundary);
        std::fs::write(folder.join("realms.json"), map.to_string()).unwrap();
        std::fs::create_dir_all(ws.path().join("src")).unwrap();
        std::fs::write(ws.path().join("src/implementation.txt"), "before\n").unwrap();
        std::fs::write(folder.join("scripts/gate.sh"), GATE).unwrap();
        // The implement seat commits what it wrote, as every implementer
        // charter requires: verify binds the committed candidate (decision
        // 0122 ruling 1), and an uncommitted tree parks it.
        std::fs::write(
            folder.join("scripts/implement.sh"),
            format!(
                "printf 'after\\n' > src/implementation.txt\nprintf 'new\\n' > src/new.txt\n\
                 git -c user.name=Boundary -c user.email=b@example.invalid \
                 -c commit.gpgsign=false add src\n\
                 git -c user.name=Boundary -c user.email=b@example.invalid \
                 -c commit.gpgsign=false commit -qm implemented\n{GATE}"
            ),
        )
        .unwrap();
        std::fs::create_dir_all(folder.join("roles")).unwrap();
        std::fs::write(folder.join("roles/gate.md"), "# gate\n").unwrap();
        let mut policy: Value = serde_json::from_str(POLICY).unwrap();
        policy["phases"]
            .as_array_mut()
            .unwrap()
            .push(json!("implement"));
        policy["initial"] = json!("implement");
        policy["rules"].as_array_mut().unwrap().push(json!({
            "id": "IMPLEMENT-PASS", "from": "implement", "result": "pass",
            "next": "verify", "reason": "implementation concluded"
        }));
        std::fs::write(folder.join("policy.json"), policy.to_string()).unwrap();
        let mut implement = gate_seat(&["pass"]);
        implement["class"] = json!("work");
        implement["driver"]["command"][5] = json!("./scripts/implement.sh");
        std::fs::write(
            folder.join("bundle.json"),
            json!({"name": "init-in-place", "policy": "policy.json", "seats": {
                "implement": implement,
                "verify": gate_seat(&["pass", "fail"]),
                "review": gate_seat(&["clean"])
            }})
            .to_string(),
        )
        .unwrap();
        let author = [
            "-c",
            "user.name=Boundary Test",
            "-c",
            "user.email=b@example.invalid",
        ];
        git(&[&author[..], &["add", "."]].concat());
        git(&[
            &author[..],
            &["-c", "commit.gpgsign=false", "commit", "-qm", "initial"],
        ]
        .concat());
        // An existing journal is inside the bundle at compile, and every
        // attempt writes another result beneath that same root.
        let db = folder.join("state/forge.db");
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        drop(brokkr_store::Store::open(&db).unwrap());
        let (code, _, stderr) = ws.unmarked(&["run", "--feature", "init in place"]);
        let events = Workspace::events_in(&db, &run_id(&stderr));
        assert_eq!(code, Some(0), "{boundary}: {stderr}\n{events:#?}");
        assert_eq!(events.last().unwrap()["type"], "run/completed");
        assert_eq!(
            events
                .iter()
                .filter(|event| event["type"] == "effect/succeeded")
                .count(),
            3
        );
        assert_eq!(
            std::fs::read_to_string(ws.path().join("src/implementation.txt")).unwrap(),
            "after\n"
        );
        assert!(ws.path().join("src/new.txt").is_file());
        assert!(
            std::fs::read_dir(folder.join("state/results"))
                .unwrap()
                .count()
                >= 3
        );
        assert!(!ws.path().join(".forge").exists());
    }
}

#[test]
fn a_plain_compile_has_no_boundary_map_and_resume_keeps_its_pinned_namespace() {
    let ws = Workspace::new("namespace");
    let path = ws.bundle_dir().join("bundle.json");
    let mut config: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for seat in config["seats"].as_object_mut().unwrap().values_mut() {
        seat.as_object_mut().unwrap().remove("hands");
        seat["class"] = json!("work");
    }
    std::fs::write(path, config.to_string()).unwrap();
    let (code, stdout, stderr) = ws.brokkr(&["library", "compile", "--bundle", "bundle"]);
    assert_eq!(code, Some(0), "{stderr}");
    let compiled: Value = serde_json::from_str(&stdout).unwrap();
    assert!(compiled["manifest"].get("hands").is_none());
    assert!(compiled["manifest"].get("boundary").is_none());
    assert!(compiled.get("boundary").is_none());
    let (code, _, stderr) = ws.run();
    assert_eq!(
        code,
        Some(0),
        "{stderr}\n{:#?}",
        ws.events(&run_id(&stderr))
    );
    let id = run_id(&stderr);
    let before = ws.events(&id);
    assert_eq!(
        before[0]["payload"]["manifest"]["realms"]["map"]["realms"][0]["boundary"],
        "namespace"
    );
    ws.map("harness");
    let (code, _, stderr) = ws.brokkr(&[
        "resume",
        "--run",
        &id,
        "--bundle",
        "bundle",
        "--db",
        ws.db().to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(ws.events(&id), before);
}

/// Drive the actual failing assertion in another test process: the
/// plain run inherits its environment and records a result before its
/// event dump reaches diagnostics. No process-global environment edits
/// and no real credential are needed to exercise the leak.
#[test]
fn a_plain_run_failure_does_not_print_the_parent_token() {
    let parent_token = "BOUNDARY_PARENT_GH_TOKEN_must_not_leak";
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "boundary_verbs::a_plain_compile_has_no_boundary_map_and_resume_keeps_its_pinned_namespace",
            "--nocapture",
        ])
        .env("GH_TOKEN", parent_token)
        // The fixture interpolates the marker into JSON. This value
        // produces a valid `fail` result and a stopped run, so the
        // assertion prints events after the token-bearing result lands.
        .env("BROKKR_HANDS_BOX", r#"", "result":"fail"#)
        .output()
        .unwrap();
    let diagnostics = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.status.code(), Some(101), "{diagnostics}");
    assert!(diagnostics.contains("run/stopped"), "{diagnostics}");
    assert!(diagnostics.contains("effect/succeeded"), "{diagnostics}");
    assert!(
        !diagnostics.contains(parent_token),
        "failure diagnostics leaked the planted parent token"
    );
    assert!(
        diagnostics.contains("token=boundary-fixture-token"),
        "the event dump must retain the fixture's dummy token: {diagnostics}"
    );
}

/// Ruling 2, the three verbs: a `seatbelt` realm refuses `run`, `resume`
/// and `rerun` naming the boundary, its slice and the seat, and no
/// journal row is written and no seat spawned.
#[test]
fn run_resume_and_rerun_refuse_an_unbuilt_boundary_before_the_journal() {
    let ws = Workspace::new("seatbelt");
    let (code, _, stderr) = ws.run();
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.contains("`seatbelt` boundary is built by slice (ii)"),
        "{stderr}"
    );
    assert!(stderr.contains("[\"review\", \"verify\"]"), "{stderr}");
    assert!(!ws.db().exists(), "no journal was opened");

    // A run started under `harness` and pinned; then the realm moves to
    // `seatbelt` and both `resume` and `rerun` refuse the same way.
    ws.map("harness");
    let (code, _, stderr) = ws.run();
    assert_eq!(
        code,
        Some(0),
        "{stderr}\n{:#?}",
        ws.events(&run_id(&stderr))
    );
    let first = run_id(&stderr);
    let bundle = ws.bundle_dir();
    let db = ws.db();
    let bundle_arg = bundle.to_str().unwrap();
    let db_arg = db.to_str().unwrap();
    let config_path = bundle.join("bundle.json");
    let config = std::fs::read(&config_path).unwrap();
    std::fs::write(&config_path, "{}").unwrap();
    let (code, _, stderr) = ws.brokkr(&[
        "runs", "rerun", "--run", &first, "--bundle", bundle_arg, "--db", db_arg,
    ]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("bundle"), "{stderr}");
    assert_eq!(
        brokkr_store::Store::open(&db)
            .unwrap()
            .list_runs()
            .unwrap()
            .len(),
        1
    );
    std::fs::write(config_path, config).unwrap();
    ws.map("seatbelt");
    let (code, _, stderr) = ws.brokkr(&[
        "runs", "rerun", "--run", &first, "--bundle", bundle_arg, "--db", db_arg,
    ]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.contains("`seatbelt` boundary is built by slice (ii)"),
        "{stderr}"
    );
    let store = brokkr_store::Store::open(&db).unwrap();
    assert_eq!(
        store.list_runs().unwrap().len(),
        1,
        "the rerun wrote no run"
    );

    // `resume` reads the pinned world, never the workspace's map: a run
    // pinned under `seatbelt` by hand refuses at resume by the same rule.
    let world = brokkr_runtime::realms::World::discover(ws.path(), None)
        .unwrap()
        .unwrap();
    let compiled = brokkr_runtime::Bundle::compile_under(
        &bundle,
        &workspace_root().join("agents"),
        &workspace_root().join("adapters"),
        brokkr_core::realms::Boundary::Seatbelt,
    )
    .unwrap();
    let pinned = world.pinned(&compiled.manifest, Some(ws.path())).unwrap();
    let mut store = brokkr_store::Store::open(&db).unwrap();
    store
        .create_run("pinned-seatbelt", "boundary proof", "gated", &pinned)
        .unwrap();
    drop(store);
    ws.map("harness");
    let (code, _, stderr) = ws.brokkr(&[
        "resume",
        "--run",
        "pinned-seatbelt",
        "--bundle",
        bundle_arg,
        "--db",
        db_arg,
    ]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.contains("`seatbelt` boundary is built by slice (ii)"),
        "{stderr}"
    );
    let store = brokkr_store::Store::open(&db).unwrap();
    assert!(
        store.load("pinned-seatbelt").unwrap().is_empty(),
        "resume wrote no row"
    );
}

/// Rulings 1, 3 and 4 end to end: under a `harness` realm the exec gate
/// runs unboxed — no box, a private home, no token in its environment —
/// `effect/started` carries the boundary entry, the finishing checkpoint
/// and the result carry the plain word, the export verifies and carries
/// no adjective, `rerun` compiles in the discovered realm and pins it,
/// and `compile` prints the boundary under the hands site.
#[test]
#[expect(clippy::too_many_lines, reason = "baseline 2026-09, #288")]
fn a_harness_realm_runs_its_exec_gate_unboxed_and_records_the_word() {
    let ws = Workspace::new("harness");
    let (code, _, stderr) = ws.run();
    assert_eq!(
        code,
        Some(0),
        "{stderr}\n{:#?}",
        ws.events(&run_id(&stderr))
    );
    let id = run_id(&stderr);
    let events = ws.events(&id);
    let started: Vec<&Value> = events
        .iter()
        .filter(|event| event["type"] == "effect/started")
        .collect();
    assert_eq!(started.len(), 2, "verify then review");
    for event in &started {
        assert_eq!(
            event["payload"]["boundary"],
            json!([{"member": null, "boundary": "harness", "gate": true}])
        );
    }
    let manifest = &events[0]["payload"]["manifest"];
    assert_eq!(
        manifest["boundary"],
        json!({"review": "harness", "verify": "harness"})
    );
    assert_eq!(manifest["realms"]["realm"], "app");
    let finished = events
        .iter()
        .filter(|event| event["type"] == "effect/checkpointed")
        .map(|event| &event["payload"]["checkpoint"])
        .find(|checkpoint| checkpoint["step"] == "exec-session-finished")
        .expect("the exec driver's finishing checkpoint");
    assert_eq!(finished["boundary"], "harness");
    assert_eq!(finished["model"], "not applicable");
    let results: Vec<&Value> = events
        .iter()
        .filter(|event| event["type"] == "effect/succeeded")
        .map(|event| &event["payload"]["result"])
        .collect();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["result"], "pass");
    assert_eq!(results[1]["result"], "clean");
    let result = results[0];
    assert_eq!(result["boundary"], "harness");
    let notes = result["notes"].as_str().unwrap();
    assert!(notes.contains("token=unset"), "{notes}");
    assert!(
        notes.contains("marker=unset") || std::env::var_os("BROKKR_HANDS_BOX").is_some(),
        "{notes}"
    );
    let reported_home = notes
        .strip_prefix("home=")
        .unwrap()
        .split(" token=")
        .next()
        .unwrap();
    // The unboxed seat's HOME stands under the engine's protected per-user
    // root at the run state's key, never in the worktree (#1091 ar14, W2).
    use brokkr_hands::hands::{Keyed, SEAT_SCRATCH};
    let keyed = Keyed::of(
        &ws.home.path().canonicalize().unwrap(),
        &ws.path().join(".forge"),
    );
    let expected_scratch = keyed.path().join(SEAT_SCRATCH).canonicalize().unwrap();
    assert!(!ws.path().join(".forge").join(SEAT_SCRATCH).exists());
    let reported_home = Path::new(reported_home)
        .canonicalize()
        .unwrap_or_else(|error| {
            panic!("cannot resolve the gate's reported home: {error}; {notes}")
        });
    assert!(reported_home.starts_with(expected_scratch), "{notes}");
    assert!(
        !notes.contains("/runtime/home"),
        "no box was built: {notes}"
    );
    let words: Vec<&str> = events
        .iter()
        .flat_map(|event| event["payload"]["checkpoint"]["boundary"].as_str())
        .collect();
    assert!(words.iter().all(|word| *word == "harness"), "{words:?}");

    // The export is the record itself: the plain word, verified, no
    // adjective anywhere in it.
    let out = ws.path().join("export");
    let db = ws.db();
    let (code, _, stderr) = ws.brokkr(&[
        "journal",
        "export",
        "--run",
        &id,
        "--out",
        out.to_str().unwrap(),
        "--db",
        db.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{stderr}");
    let journal = out.join(format!("{id}.ndjson"));
    let text = std::fs::read_to_string(&journal).unwrap();
    assert!(text.contains("\"boundary\":\"harness\""), "{text}");
    assert!(!text.contains("unboxed"), "the data carries the plain word");
    let (code, stdout, stderr) = ws.brokkr(&["journal", "verify", journal.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{stderr}");
    let verified: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(verified["chain"], "verified");
    assert_eq!(verified["state"]["status"], "completed");

    // `rerun` compiles in the discovered realm as `run` does: the new
    // run's manifest carries the realms pin and the boundary map.
    let bundle = ws.bundle_dir();
    let (code, _, stderr) = ws.brokkr(&[
        "runs",
        "rerun",
        "--run",
        &id,
        "--bundle",
        bundle.to_str().unwrap(),
        "--db",
        db.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(0), "{stderr}");
    let rerun = run_id(&stderr);
    assert_ne!(rerun, id);
    let events = ws.events(&rerun);
    assert_eq!(
        events[0]["payload"]["manifest"]["boundary"],
        json!({"review": "harness", "verify": "harness"})
    );
    assert_eq!(events[0]["payload"]["manifest"]["realms"]["realm"], "app");

    // `compile` prints the manifest, whose `boundary` map sits under
    // `hands` with the same keys — and a bundle boxing nothing prints
    // neither key.
    let (code, stdout, stderr) =
        ws.brokkr(&["library", "compile", "--bundle", bundle.to_str().unwrap()]);
    assert_eq!(code, Some(0), "{stderr}");
    let view: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(
        view["manifest"]["boundary"],
        json!({"review": "harness", "verify": "harness"})
    );
    assert_eq!(
        view["manifest"]["hands"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        view["manifest"]["boundary"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>()
    );
    assert!(
        view.get("boundary").is_none(),
        "no second copy beside the manifest"
    );
    let root = workspace_root();
    let out = crate::built::brokkr(["library", "compile", "--bundle", "recipes/self"])
        .current_dir(&root)
        .output()
        .unwrap();
    let own: Value = serde_json::from_slice(&out.stdout).unwrap();
    let boundary = own["manifest"]["boundary"].as_object().unwrap();
    let hands = own["manifest"]["hands"].as_object().unwrap();
    assert_eq!(
        boundary.keys().collect::<Vec<_>>(),
        hands.keys().collect::<Vec<_>>()
    );
    assert!(
        boundary.values().all(|word| word == "namespace"),
        "{boundary:?}"
    );
}

/// Ruling 2, `doctor` through the binary: in a `harness` realm with no
/// bubblewrap the `boundaries` line offers `harness` and `open`, and the
/// bundle's hands line stays healthy.
#[test]
fn doctor_reads_the_realms_boundary_from_the_workspace_map() {
    let Some(alone) = crate::isolated::alone() else {
        return;
    };
    let ws = Workspace::new("harness");
    let empty = ws.path().join("empty-path");
    std::fs::create_dir_all(&empty).unwrap();
    // The bundle's compile asks git which trees it ignores (#908); this
    // PATH exists to hide bwrap, sandbox-exec and docker alone.
    crate::brokkr_folder::plant_git(&empty);
    let bundle = ws.bundle_dir();
    let doctor = || {
        let mut doctor = alone.brokkr(["doctor", "--bundle", bundle.to_str().unwrap()]);
        let out = doctor.env("PATH", &empty).current_dir(ws.path()).output();
        String::from_utf8_lossy(&out.unwrap().stdout).into_owned()
    };
    let stdout = doctor();
    assert!(
        stdout.contains(
            "boundaries: container · harness · open offered; namespace needs bwrap on PATH (not found)"
        ),
        "{stdout}"
    );
    assert!(
        stdout.contains(
            "ok       hands: seats [\"review\", \"verify\"] declare hands and can run under `harness`"
        ),
        "{stdout}"
    );
    ws.map("container");
    let stdout = doctor();
    assert!(
        stdout.contains(
            "ok       hands: seats [\"review\", \"verify\"] declare hands and can run under \
             `container` — outer container boundary (no nested bwrap)"
        ),
        "{stdout}"
    );
}

/// #920: an inline Claude gate under `harness` with no hands and no composed
/// write permission is refused by both `library compile` and `doctor --bundle`,
/// naming the seat and the missing `hands.harness.gate` fragment.
#[test]
fn compile_and_doctor_refuse_inline_claude_gate_under_harness() {
    let ws = Workspace::new("harness");
    std::fs::copy(
        workspace_root().join("adapters/claude.json"),
        ws.path().join("adapters/claude.json"),
    )
    .unwrap();
    let bundle = ws.bundle_dir();
    let mut config: Value =
        serde_json::from_slice(&std::fs::read(bundle.join("bundle.json")).unwrap()).unwrap();
    config["seats"]["review"] = json!({
        "role": "roles/gate.md",
        "results": ["clean"],
        "class": "gate",
        "driver": {
            "command": [
                "{brokkr}", "driver", "claude", "--",
                "--model", "claude-opus-5-5", "--effort", "high"
            ]
        }
    });
    std::fs::write(
        bundle.join("bundle.json"),
        serde_json::to_vec_pretty(&config).unwrap(),
    )
    .unwrap();

    let dir = bundle.to_str().unwrap();
    let (compile_code, _, compile_stderr) = ws.brokkr(&["library", "compile", "--bundle", dir]);
    assert_ne!(
        compile_code,
        Some(0),
        "compile must refuse: {compile_stderr}"
    );
    assert!(
        compile_stderr
            .contains("seat 'review' is an inline 'claude' gate under the `harness` boundary"),
        "{compile_stderr}"
    );
    assert!(
        compile_stderr.contains("provider 'claude' declares no `hands.harness.gate` fragment"),
        "{compile_stderr}"
    );

    if let Some(alone) = crate::isolated::alone() {
        let empty = ws.path().join("empty-path");
        std::fs::create_dir_all(&empty).unwrap();
        crate::brokkr_folder::plant_git(&empty);
        let out = alone
            .brokkr(["doctor", "--bundle", dir])
            .env("PATH", &empty)
            .current_dir(ws.path())
            .output()
            .unwrap();
        let doctor_stdout = String::from_utf8_lossy(&out.stdout);
        let doctor_stderr = String::from_utf8_lossy(&out.stderr);
        assert_ne!(
            out.status.code(),
            Some(0),
            "doctor --bundle must report unhealthy: stdout={doctor_stdout}\nstderr={doctor_stderr}"
        );
        assert!(
            doctor_stdout
                .contains("seat 'review' is an inline 'claude' gate under the `harness` boundary"),
            "{doctor_stdout}"
        );
        assert!(
            doctor_stdout.contains("provider 'claude' declares no `hands.harness.gate` fragment"),
            "{doctor_stdout}"
        );
    }
}
