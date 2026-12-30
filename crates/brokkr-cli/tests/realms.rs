//! The map is the world, chosen at invocation (decision 0023, phase 1),
//! proved through the shipped binary: what an operator types is what is
//! opened, pinned and read back.

use std::path::{Path, PathBuf};
use std::process::Command;

use brokkr_core::realms::{GrantDialect, RealmMap};
use brokkr_core::EventType;
use serde_json::{json, Value};

use crate::git::git;
use crate::isolated::{alone, Alone};

pub(crate) const POLICY: &str = r#"{
  "schema": "forge.phase-machine/v1",
  "phases": ["implement", "review", "done"],
  "initial": "implement",
  "terminal": ["done"],
  "rules": [
    {"id": "IMPL-OK", "from": "implement", "result": "complete", "next": "review",
     "reason": "Implementation complete."},
    {"id": "REVIEW-CLEAN", "from": "review", "result": "clean", "next": "done",
     "reason": "Clean review; done."}
  ]
}"#;

struct Workspace {
    dir: tempfile::TempDir,
}

impl Workspace {
    /// A workspace with a one-phase bundle, a git realm, and — when
    /// asked — a map at its root naming that realm and a journal that is
    /// NOT the default one, so "which journal was opened" is answerable.
    fn new(map: Option<Value>) -> Workspace {
        let ws = Workspace {
            dir: tempfile::tempdir().unwrap(),
        };
        // A run with no --repo operates the workspace, whose review is
        // checked on a head (fix round 0109a1r3, H1).
        crate::brokkr_folder::clean_head(&ws.path());
        let bundle = ws.path().join("bundle");
        std::fs::create_dir_all(bundle.join("roles")).unwrap();
        std::fs::create_dir_all(ws.path().join("state")).unwrap();
        std::fs::write(bundle.join("policy.json"), POLICY).unwrap();
        std::fs::write(bundle.join("roles/role.md"), "# role\n").unwrap();
        let script = ws.path().join("script.json");
        std::fs::write(
            &script,
            json!({"seats": {
                "implement": [{"behavior": "succeed", "result": {"result": "complete"}}],
                "review": [{"behavior": "succeed", "result": {"result": "clean"}}],
            }})
            .to_string(),
        )
        .unwrap();
        crate::fake_office::hire(&ws.path(), &script, &ws.path().join("state"));
        let seat = crate::fake_office::seat;
        std::fs::write(
            bundle.join("bundle.json"),
            json!({
                "name": "mapped",
                "policy": "policy.json",
                "seats": {
                    "implement": seat(&["complete"]),
                    "review": seat(&["clean"]),
                },
            })
            .to_string(),
        )
        .unwrap();
        if let Some(map) = map {
            std::fs::write(ws.path().join("realms.json"), map.to_string()).unwrap();
        }
        ws
    }

    /// The workspace, `ws` in the temporary directory, whose HOME stands
    /// beside it there ([`Workspace::run`]).
    fn path(&self) -> PathBuf {
        self.dir.path().join("ws")
    }

    /// Every invocation runs FROM the workspace, so `./realms.json` is
    /// discovered exactly as an operator standing there would find it. Its
    /// HOME lies outside the tree a run operates (L3 of U8a2a's fourth
    /// review): a coordination root inside it would be in its writers'
    /// reach.
    fn run(&self, args: &[&str]) -> (Option<i32>, String, String) {
        self.ran(&mut crate::built::brokkr(args))
    }

    /// `brokkr doctor` as [`Workspace::run`] runs a verb, alone in a PID
    /// namespace of its own (#1137i).
    fn doctor(&self, alone: &Alone) -> (Option<i32>, String, String) {
        let state = tempfile::tempdir_in("/var/tmp").unwrap();
        let mut cmd = alone.brokkr(["doctor"]);
        cmd.env("XDG_STATE_HOME", state.path());
        self.ran(&mut cmd)
    }

    /// `command`, run as [`Workspace::run`] runs it.
    fn ran(&self, command: &mut Command) -> (Option<i32>, String, String) {
        crate::engine::library(&self.path());
        let out = command
            .env("HOME", crate::engine::home_in(self.dir.path()))
            .current_dir(self.path())
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn brokkr_run(&self, extra: &[&str]) -> (Option<i32>, String, String) {
        let mut args = vec!["run", "--bundle", "bundle", "--feature", "mapped feature"];
        args.extend_from_slice(extra);
        let (code, _, stderr) = self.run(&args);
        let run_id = stderr
            .lines()
            .find_map(|line| line.strip_prefix("run started: "))
            .unwrap_or_default()
            .trim()
            .to_string();
        (code, run_id, stderr)
    }
}

/// The map this workspace carries: one realm, this tree, and a journal
/// that is deliberately not `.forge/forge.db`.
fn map_over(realm_path: &str) -> Value {
    json!({
        "schema": "forge.realms/v1",
        "realms": [{"name": "brokkr", "path": realm_path, "default_branch": "main"}],
        "journal": "state/world.db",
    })
}

/// A repository with one commit of its own. The file it adds, that
/// file's content and the commit message are all `name`, so two
/// repositories built in the same second are still two trees and two
/// shas — a shared tree and a shared message would give them ONE sha and
/// silently turn a two-repository proof back into a one-tree one.
fn git_repo(repo: &Path, name: &str) -> String {
    std::fs::create_dir_all(repo).unwrap();
    git(repo, &["init", "-q"]);
    git(repo, &["config", "user.name", "Brokkr Test"]);
    git(repo, &["config", "user.email", "brokkr@test"]);
    git(repo, &["config", "commit.gpgSign", "false"]);
    std::fs::write(repo.join(format!("{name}.txt")), name).unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-q", "-m", name]);
    let out = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(repo)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// `brokkr system realms` lists the world: every realm with its path, default
/// branch and current HEAD, and the journal the world writes.
#[test]
fn the_realms_verb_lists_the_world_and_writes_nothing() {
    let ws = Workspace::new(Some(map_over("realm")));
    let head = git_repo(&ws.path().join("realm"), "first");

    let (code, out, stderr) = ws.run(&["system", "realms"]);
    assert_eq!(code, Some(0), "{stderr}");
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].starts_with("map      "), "{out}");
    assert!(lines[0].ends_with("realms.json"), "{out}");
    // Paths print platform-native; the pin normalizes for the compare.
    assert_eq!(lines[1].replace('\\', "/"), "journal  ./state/world.db");
    assert_eq!(lines[2], format!("realm    brokkr  realm  main  {head}"));
    assert_eq!(lines.len(), 3, "{out}");

    // `--json` is the same derivation, spelled for a script.
    let (code, json, stderr) = ws.run(&["system", "realms", "--json"]);
    assert_eq!(code, Some(0), "{stderr}");
    let view: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(
        view["journal"].as_str().unwrap().replace('\\', "/"),
        "./state/world.db"
    );
    assert!(view["map"].as_str().unwrap().ends_with("realms.json"));
    // Every realm carries its effective journal (decision 0026 ruling
    // 1); this world has one hearth, so it is the world's own.
    let journal = view["realms"][0]["journal"]
        .as_str()
        .unwrap()
        .replace('\\', "/");
    assert_eq!(journal, "./state/world.db");
    assert_eq!(
        view["realms"],
        json!([{"name": "brokkr", "path": "realm", "default_branch": "main",
                "head": head, "journal": view["realms"][0]["journal"]}])
    );

    // A readout writes nothing: no journal was created by asking.
    assert!(!ws.path().join("state/world.db").exists());
    assert!(!ws.path().join(".forge").exists());

    // And the lore stays out of the machine's mouth (0019 law 4).
    assert!(!out.to_lowercase().contains("yggdrasil"), "{out}");
    assert!(!json.to_lowercase().contains("yggdrasil"), "{json}");
}

// ---------------------- two DISTINCT repositories (phase 2 slice (i))

/// A map naming two realms in two SEPARATE repositories: each its own
/// path, its own default branch, its own hearth. The shape proof 1
/// proved inside `brokkr-runtime`; built again here because that
/// fixture is `#[cfg(test)]`-private to its crate and cannot be called
/// from an integration test that drives the shipped binary. This is a
/// different surface, not a duplicate of it.
fn two_repository_map() -> Value {
    json!({
        "schema": "forge.realms/v2",
        "realms": [
            {"name": "alpha", "path": "alpha", "default_branch": "main",
             "journal": "state/alpha.db"},
            {"name": "beta", "path": "beta", "default_branch": "trunk",
             "journal": "state/beta.db"},
        ],
        "journal": "state/world.db",
    })
}

/// The two repositories that map names, each with its own commit.
fn two_repositories(ws: &Workspace) -> (String, String) {
    let alpha = git_repo(&ws.path().join("alpha"), "alpha");
    let beta = git_repo(&ws.path().join("beta"), "beta");
    assert_ne!(alpha, beta, "two repositories, two commits, two shas");
    (alpha, beta)
}

/// The heads a run recorded in a named hearth, read back out of that
/// journal — the only place the CLI's fleet surfaces keep them.
fn recorded_heads(db: &Path, run_id: &str) -> Value {
    let store = brokkr_store::Store::open_read_only(db).unwrap();
    let events = store.load(run_id).unwrap();
    events
        .iter()
        .find_map(|event| {
            event
                .payload
                .get("inputs")
                .and_then(|inputs| inputs.get("reviewed_heads"))
                .cloned()
        })
        .unwrap_or_else(|| panic!("run {run_id} recorded no heads in {}", db.display()))
}

/// Phase 2 slice (i), proof 2: `brokkr system realms` over two REAL
/// repositories prints each realm's OWN head — two different shas, not
/// one repeated — with its own path, its own branch and, in this
/// many-hearth world, its own journal (decision 0026 ruling 1).
///
/// Every multi-realm map this suite exercised before pointed both realms
/// at `.`: one tree, so one head, so a readout that printed realm 0's
/// head twice would have passed. Two repositories is what makes that
/// copy-paste bug visible, and asserting it is the whole point.
#[test]
fn the_realms_verb_lists_two_repositories_each_by_its_own_head() {
    let ws = Workspace::new(Some(two_repository_map()));
    let (alpha_head, beta_head) = two_repositories(&ws);

    let (code, out, stderr) = ws.run(&["system", "realms"]);
    assert_eq!(code, Some(0), "{stderr}");
    // Paths print platform-native; columns are aligned by padding, so
    // the cells are read as cells rather than by counting spaces.
    let out = out.replace('\\', "/");
    let realms: Vec<Vec<&str>> = out
        .lines()
        .filter(|line| line.starts_with("realm    "))
        .map(|line| line.split_whitespace().collect())
        .collect();
    assert_eq!(realms.len(), 2, "{out}");
    assert_eq!(
        realms[0],
        vec![
            "realm",
            "alpha",
            "alpha",
            "main",
            alpha_head.as_str(),
            "./state/alpha.db"
        ],
        "{out}"
    );
    assert_eq!(
        realms[1],
        vec![
            "realm",
            "beta",
            "beta",
            "trunk",
            beta_head.as_str(),
            "./state/beta.db"
        ],
        "{out}"
    );
    // Said plainly, because it is the regression: neither realm's line
    // carries the other's sha, and the two shas are not the same string.
    assert!(!realms[0].contains(&beta_head.as_str()), "{out}");
    assert!(!realms[1].contains(&alpha_head.as_str()), "{out}");
    assert_eq!(
        out.matches(&alpha_head).count(),
        1,
        "one head, printed once: {out}"
    );

    // `--json` is the same derivation, and names each hearth distinctly.
    let (code, listed, stderr) = ws.run(&["system", "realms", "--json"]);
    assert_eq!(code, Some(0), "{stderr}");
    let view: Value = serde_json::from_str(&listed).unwrap();
    let journal = |index: usize| {
        view["realms"][index]["journal"]
            .as_str()
            .unwrap()
            .replace('\\', "/")
    };
    assert_eq!(journal(0), "./state/alpha.db");
    assert_eq!(journal(1), "./state/beta.db");
    assert_eq!(
        view["journal"].as_str().unwrap().replace('\\', "/"),
        "./state/world.db",
        "the world's own journal is neither realm's"
    );
    assert_eq!(
        view["realms"],
        json!([
            {"name": "alpha", "path": "alpha", "default_branch": "main",
             "head": alpha_head, "journal": view["realms"][0]["journal"]},
            {"name": "beta", "path": "beta", "default_branch": "trunk",
             "head": beta_head, "journal": view["realms"][1]["journal"]},
        ])
    );

    // A readout of two repositories still writes nothing to either.
    for hearth in ["state/world.db", "state/alpha.db", "state/beta.db"] {
        assert!(!ws.path().join(hearth).exists(), "{hearth} was created");
    }
}

/// `brokkr runs` of `ws`, a world whose `alpha` and `beta` hearths hold
/// one shipped run each: each realm's heading, its run and its tally
/// (decision 0064 ruling 6), a blank line parting the two (decision 0026
/// ruling 3), and nothing else.
fn lists_alpha_then_beta(ws: &Workspace, (alpha_run, beta_run): (&str, &str)) {
    let (code, grouped, stderr) = ws.run(&["runs"]);
    assert_eq!(code, Some(0), "{stderr}");
    let lines: Vec<&str> = grouped.lines().collect();
    assert!(lines[0].starts_with("alpha · 1 run · "), "{grouped}");
    assert!(lines[1].starts_with(&format!("  {alpha_run}")), "{grouped}");
    assert_eq!(lines[2..4], ["endings  1 shipped", ""], "{grouped}");
    assert!(lines[4].starts_with("beta · 1 run · "), "{grouped}");
    assert!(lines[5].starts_with(&format!("  {beta_run}")), "{grouped}");
    assert_eq!(lines.len(), 7, "{grouped}");
}

/// Phase 2 slice (i), proof 5, the `runs` half: the fleet of a world of
/// two REAL repositories, grouped by realm and read side by side
/// (decision 0026 rulings 3 and 5).
///
/// `a_many_hearth_world_lists_its_fleet_grouped_by_realm` above already
/// proves the GROUPING — but its realms are both `.`, one tree, two
/// journals, so nothing in it could tell a world of two repositories
/// from a world of one read twice. What is new here is that the realms
/// are two distinct git trees at two distinct heads, and the proof of it
/// is that each hearth's run recorded its OWN repository's head under
/// its OWN realm's name. Merging the two hearths, or reading one repo
/// for both, would put the same sha in both journals.
#[test]
fn a_many_hearth_world_of_two_repositories_lists_its_fleet_grouped_by_realm() {
    let ws = Workspace::new(Some(two_repository_map()));
    let (alpha_head, beta_head) = two_repositories(&ws);
    let (code, alpha_run, stderr) = ws.brokkr_run(&["--repo", "alpha", "--db", "state/alpha.db"]);
    assert_eq!(code, Some(0), "{stderr}");
    let (code, beta_run, stderr) = ws.brokkr_run(&["--repo", "beta", "--db", "state/beta.db"]);
    assert_eq!(code, Some(0), "{stderr}");

    // One section per realm, in map order, each holding only its own run.
    lists_alpha_then_beta(&ws, (&alpha_run, &beta_run));

    // `--json` is the SAME grouping: never a merged list.
    let (code, listed, stderr) = ws.run(&["runs", "--json"]);
    assert_eq!(code, Some(0), "{stderr}");
    let view: Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(view["count"], json!(2));
    assert_eq!(view["realms"][0]["realm"], json!("alpha"));
    assert_eq!(view["realms"][0]["runs"].as_array().unwrap().len(), 1);
    assert_eq!(view["realms"][0]["runs"][0]["run_id"], json!(alpha_run));
    assert_eq!(view["realms"][1]["realm"], json!("beta"));
    assert_eq!(view["realms"][1]["runs"].as_array().unwrap().len(), 1);
    assert_eq!(view["realms"][1]["runs"][0]["run_id"], json!(beta_run));

    // And what makes this two repositories rather than one tree read
    // twice: each hearth's run recorded its own tree's head, keyed by
    // its own realm — two shas, never one, never the neighbour's.
    let alpha_heads = recorded_heads(&ws.path().join("state/alpha.db"), &alpha_run);
    let beta_heads = recorded_heads(&ws.path().join("state/beta.db"), &beta_run);
    assert_eq!(alpha_heads, json!({ "alpha": alpha_head }));
    assert_eq!(beta_heads, json!({ "beta": beta_head }));
    assert_ne!(alpha_heads, beta_heads);
}

/// The whole point, end to end: the map names the journal, the run
/// writes there, and every read surface opens the same one — with no
/// flag but the map itself.
#[test]
fn the_map_chooses_the_journal_for_the_run_and_for_every_read_surface() {
    let ws = Workspace::new(Some(map_over(".")));
    let (code, run_id, stderr) = ws.brokkr_run(&[]);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(
        ws.path().join("state/world.db").is_file(),
        "the map's journal"
    );
    assert!(
        !ws.path().join(".forge/forge.db").exists(),
        "and not the default one"
    );

    // A map found rather than typed still moved where the journal is,
    // and every surface says so once, on stderr, before opening it.
    let announced = |stderr: &str| {
        stderr
            .lines()
            .any(|line| line.starts_with("note: the journal is ") && line.contains("world.db"))
    };
    assert!(announced(&stderr), "{stderr}");

    let (code, listed, stderr) = ws.run(&["runs", "--json"]);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(listed.contains(&run_id), "{listed}");
    assert!(announced(&stderr), "{stderr}");

    for surface in [
        vec!["runs", "inspect", "--run", "latest", "--json"],
        vec!["journal", "export", "--run", "latest", "--out", "exported"],
    ] {
        let (code, _, stderr) = ws.run(&surface);
        assert_eq!(code, Some(0), "{surface:?}: {stderr}");
    }
    assert!(ws
        .path()
        .join(format!("exported/{run_id}.ndjson"))
        .is_file());

    // `--db` outranks the map's journal: the read goes to the journal
    // named, which is not there, so it refuses by that name and creates
    // nothing (#375) — and the operator's own answer is not announced
    // back to them.
    let (code, listed, stderr) = ws.run(&["runs", "--json", "--db", "state/other.db"]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(listed.is_empty(), "{listed}");
    assert!(
        stderr.contains("journal does not exist: state/other.db; a read never creates one"),
        "{stderr}"
    );
    assert!(!ws.path().join("state/other.db").exists());
    assert!(!announced(&stderr), "{stderr}");
}

/// `inspect` resolves the journal once, so an ambient map is announced once,
/// by the one note that names the journal it redirected to — never again as
/// an adopted-but-unchanged map (#1455 final round,
/// `adv-inspect-double-map-notice`).
#[test]
fn inspect_announces_an_ambient_map_exactly_once() {
    let ws = Workspace::new(Some(map_over(".")));
    let (code, _, stderr) = ws.brokkr_run(&[]);
    assert_eq!(code, Some(0), "{stderr}");

    let (code, _, stderr) = ws.run(&["runs", "inspect", "--run", "latest", "--json"]);
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(
        stderr,
        "note: the journal is ./state/world.db, named by the map ./realms.json found in \
         this workspace rather than typed with --realms; --db outranks it\n"
    );
}

/// #374: the recovery verbs address the journal `run` wrote. In a mapped
/// world a parked run is resumed, stopped and concluded with no `--db`
/// anywhere, every step lands in the map's journal, and the default one
/// is never so much as created. The read verbs that took only `--db`
/// before find the run there too.
#[test]
fn the_recovery_verbs_address_the_maps_journal_with_no_db() {
    let ws = Workspace::new(Some(map_over(".")));
    // The implementer vanishes, so the run — and its rerun — parks
    // awaiting an operator.
    std::fs::write(
        ws.path().join("script.json"),
        json!({"seats": {
            "implement": [{"behavior": "vanish"}, {"behavior": "vanish"}],
            "review": [{"behavior": "succeed", "result": {"result": "clean"}}],
        }})
        .to_string(),
    )
    .unwrap();
    let (code, run_id, stderr) = ws.brokkr_run(&[]);
    assert_eq!(code, Some(2), "{stderr}");
    let world = ws.path().join("state/world.db");
    let default = ws.path().join(".forge/forge.db");
    let last_event = || {
        let store = brokkr_store::Store::open_read_only(&world).unwrap();
        let events = store.load(&run_id).unwrap();
        events.last().unwrap().event_type
    };

    let (code, _, stderr) = ws.run(&["resume", "--run", &run_id, "--bundle", "bundle"]);
    assert_eq!(code, Some(2), "resumed and still parked: {stderr}");

    let stop = [
        "runs",
        "operator",
        "stop",
        "--run",
        &run_id,
        "--cause",
        "withdrawn",
    ];
    let (code, _, stderr) = ws.run(&[&stop[..], &["--reason", "done"]].concat());
    assert_eq!(code, Some(0), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "recorded operator stop; continue with: brokkr resume --run {run_id}"
        )),
        "{stderr}"
    );
    assert_eq!(last_event(), EventType::OperatorAccepted);

    // The stop in force names the cause the conclusion names, so nothing
    // follows `run/stopped` (decision 0064 choice 4 (a)).
    let conclude = ["runs", "conclude", "--run", &run_id, "--cause", "withdrawn"];
    let (code, _, stderr) = ws.run(&[&conclude[..], &["--reason", "closing"]].concat());
    assert_eq!(code, Some(3), "concluded as stopped: {stderr}");
    assert_eq!(last_event(), EventType::RunStopped);

    for verb in [
        vec!["stats", "costs", "--run", &run_id],
        vec!["runs", "replay", "--run", &run_id],
        vec!["stats", "ledger", "--run", &run_id],
        vec!["runs", "compare", &run_id, &run_id],
    ] {
        let (code, _, stderr) = ws.run(&verb);
        assert_eq!(code, Some(0), "{verb:?}: {stderr}");
    }
    let (code, _, stderr) = ws.run(&["runs", "rerun", "--run", &run_id, "--bundle", "bundle"]);
    assert_eq!(code, Some(2), "{stderr}");
    assert!(
        stderr.contains(&format!("rerun of {run_id} as ")),
        "{stderr}"
    );
    let runs = brokkr_store::Store::open_read_only(&world)
        .unwrap()
        .list_runs()
        .unwrap();
    assert_eq!(runs.len(), 2, "the rerun is in the map's journal: {runs:?}");
    if let Some(alone) = alone() {
        let (_, readout, _) = ws.doctor(&alone);
        assert!(
            readout.contains(&format!("{} opens", world.display())),
            "{readout}"
        );
    }
    assert!(!default.exists(), "no verb opened the default journal");
}

/// Many hearths (decision 0026 rulings 1, 3 and 5), through the shipped
/// binary: a v2 map whose realms name different journals lists its fleet
/// GROUPED by realm on both surfaces, a world with one hearth lists its
/// runs under its one heading, and reading a world creates no journal in
/// it.
#[test]
fn a_many_hearth_world_lists_its_fleet_grouped_by_realm() {
    let ws = Workspace::new(Some(map_over(".")));
    let (code, alpha_run, stderr) = ws.brokkr_run(&[]);
    assert_eq!(code, Some(0), "{stderr}");
    // A second run in another journal, named outright: `--db` outranks
    // the map for a fleet read exactly as it does for a single run.
    let (code, beta_run, stderr) = ws.brokkr_run(&["--db", "state/beta.db"]);
    assert_eq!(code, Some(0), "{stderr}");

    // The v1 map is ONE hearth: one listing under its one heading
    // (decision 0064 ruling 6), and only the runs that journal holds.
    let (code, flat, stderr) = ws.run(&["runs"]);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(flat.contains(&alpha_run), "{flat}");
    assert!(
        !flat.contains(&beta_run),
        "another journal is another hearth: {flat}"
    );
    let heading = "brokkr · 1 run · 0 want a ruling · 0 want an action · ";
    assert!(flat.starts_with(heading), "one heading: {flat}");
    assert_eq!(flat.matches(" · 1 run · ").count(), 1, "{flat}");

    // The degenerate many-hearth case — a v2 realm naming the journal
    // the world already names — is still one hearth, and still flat.
    let mut degenerate = map_over(".");
    degenerate["schema"] = json!("forge.realms/v2");
    degenerate["realms"][0]["journal"] = json!("state/world.db");
    std::fs::write(ws.path().join("realms.json"), degenerate.to_string()).unwrap();
    let (code, same, stderr) = ws.run(&["runs"]);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(same.contains(&alpha_run), "{same}");
    assert!(same.starts_with(heading), "{same}");
    assert_eq!(same.matches(" · 1 run · ").count(), 1, "{same}");

    // Two hearths: one section per realm, each under its own heading.
    let many = json!({
        "schema": "forge.realms/v2",
        "realms": [
            {"name": "alpha", "path": ".", "default_branch": "main"},
            {"name": "beta", "path": ".", "default_branch": "main",
             "journal": "state/beta.db"},
        ],
        "journal": "state/world.db",
    });
    std::fs::write(ws.path().join("realms.json"), many.to_string()).unwrap();
    lists_alpha_then_beta(&ws, (&alpha_run, &beta_run));

    // `--json` is the SAME grouping: one derivation, two renderings.
    let (code, listed, stderr) = ws.run(&["runs", "--json"]);
    assert_eq!(code, Some(0), "{stderr}");
    let view: Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(view["count"], json!(2));
    assert_eq!(view["realms"][0]["realm"], json!("alpha"));
    assert_eq!(view["realms"][0]["runs"][0]["run_id"], json!(alpha_run));
    assert_eq!(view["realms"][1]["realm"], json!("beta"));
    assert_eq!(view["realms"][1]["runs"][0]["run_id"], json!(beta_run));

    // Ruling 5: a fleet read writes to no journal it reads, and creates
    // none — a hearth whose journal is not there yet says so instead.
    let ghostly = json!({
        "schema": "forge.realms/v2",
        "realms": [
            {"name": "alpha", "path": ".", "default_branch": "main"},
            {"name": "ghost", "path": ".", "default_branch": "main",
             "journal": "state/ghost.db"},
        ],
        "journal": "state/world.db",
    });
    std::fs::write(ws.path().join("realms.json"), ghostly.to_string()).unwrap();
    let before = std::fs::read(ws.path().join("state/world.db")).unwrap();
    let (code, listed, stderr) = ws.run(&["runs"]);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(listed.contains("ghost · 0 runs · "), "{listed}");
    assert!(
        !ws.path().join("state/ghost.db").exists(),
        "a read created a journal"
    );
    assert_eq!(
        std::fs::read(ws.path().join("state/world.db")).unwrap(),
        before,
        "a fleet read moved a byte of a journal it read"
    );

    // And `brokkr system realms` names each realm's own hearth.
    let (code, world, stderr) = ws.run(&["system", "realms", "--json"]);
    assert_eq!(code, Some(0), "{stderr}");
    let world: Value = serde_json::from_str(&world).unwrap();
    assert!(world["realms"][0]["journal"]
        .as_str()
        .unwrap()
        .ends_with("world.db"));
    assert!(world["realms"][1]["journal"]
        .as_str()
        .unwrap()
        .ends_with("ghost.db"));
}

/// A running run written straight into a journal, and — when asked — a
/// third event inserted verbatim behind it whose `previous_hash` names no
/// event, so `Store::load` refuses the run at `verify_chain`.
fn journal_run(db: &Path, run_id: &str, broken: bool) {
    use brokkr_core::envelope::EventType;
    let mut store = brokkr_store::Store::open(db).unwrap();
    store
        .create_run(run_id, "feature", "test", &json!({"files": {}}))
        .unwrap();
    for (kind, payload) in [
        (
            EventType::RunStarted,
            json!({"feature": "feature", "manifest": {}}),
        ),
        (EventType::PhaseEntered, json!({"phase": "implement"})),
    ] {
        store
            .append_next(run_id, kind, payload, None, None)
            .unwrap();
    }
    if broken {
        let events = store.load(run_id).unwrap();
        let conn = rusqlite::Connection::open(db).unwrap();
        brokkr_store::test_support::plant_broken_link(&conn, &events[1], 3).unwrap();
        brokkr_store::test_support::lags(&mut store, &[run_id]);
    }
}

/// A one-run read serves the run's own `RunRow`, field for field the row
/// the paged read lists for it, and refuses an id that names no run by
/// that name.
#[test]
fn read_surfaces_one_run_row_equals_its_paged_row_and_an_unknown_id_refuses_by_name() {
    let ws = Workspace::new(None);
    let world = ws.path().join("state/world.db");
    journal_run(&world, "one", false);
    journal_run(&world, "two", false);
    let (code, page, stderr) = ws.run(&["runs", "--json", "--db", "state/world.db"]);
    assert_eq!(code, Some(0), "{stderr}");
    let page: Value = serde_json::from_str(&page).unwrap();
    let every = page["runs"].as_array().unwrap();
    assert_eq!(every.len(), 2, "{page}");
    for id in ["one", "two"] {
        let (code, one, stderr) =
            ws.run(&["runs", "--json", "--run", id, "--db", "state/world.db"]);
        assert_eq!(code, Some(0), "{stderr}");
        let view: Value = serde_json::from_str(&one).unwrap();
        let expected = every
            .iter()
            .find(|row| row["run_id"] == id)
            .unwrap_or_else(|| panic!("{page}"));
        assert_eq!(view["view_version"], brokkr_view::VIEW_VERSION);
        assert_eq!(view["count"], 1, "{one}");
        assert_eq!(view["runs"], json!([expected]), "{one}");
        assert_eq!(view.get("next"), None, "{one}");
        assert_eq!(view.get("behind"), None, "{one}");
    }

    let (code, _, stderr) = ws.run(&[
        "runs",
        "--json",
        "--run",
        "absent",
        "--db",
        "state/world.db",
    ]);
    assert_ne!(code, Some(0), "an unknown run is refused");
    assert!(stderr.contains("run 'absent' not found"), "{stderr}");
}

/// `--run` reads one hearth's run, so a world of several hearths refuses
/// it by name, as it refuses `--limit` and `--after`; on one hearth and
/// without `--json`, the one row prints as the listing's table does, with
/// no other run beside it.
#[test]
fn one_run_read_refuses_a_many_hearth_world_and_prints_its_row_as_text() {
    let ws = Workspace::new(Some(two_hearth_map()));
    let world = ws.path().join("state/world.db");
    journal_run(&world, "solo-run", false);
    journal_run(&world, "other-run", false);
    journal_run(&ws.path().join("state/beta.db"), "beta-run", false);

    // Each paging flag alone is refused by name, so each operand of the
    // refusal's condition is the one that fails it once.
    for paging in [
        ["--run", "solo-run"],
        ["--after", "older:5:solo-run"],
        ["--limit", "1"],
    ] {
        let (code, out, stderr) = ws.run(&["runs", paging[0], paging[1]]);
        assert_ne!(code, Some(0), "{paging:?}: {out}");
        assert!(
            stderr.contains(
                "--limit, --after and --run page one hearth's runs, and this world has 2 hearths: \
                 name one journal with --db"
            ),
            "{paging:?}: {stderr}"
        );
    }

    let (code, text, stderr) = ws.run(&["runs", "--run", "solo-run", "--db", "state/world.db"]);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(
        serde_json::from_str::<Value>(&text).is_err(),
        "a table, not JSON: {text}"
    );
    assert!(text.contains("solo-run"), "{text}");
    assert!(
        !text.contains("other-run") && !text.contains("beta-run"),
        "{text}"
    );
}

/// One broken chain (#377), through the shipped binary: `runs` lists
/// every healthy run and one quarantined row naming the broken run, the
/// same way whether its journal is the world's only hearth or one of
/// several — where the one hearth used to exit 1 and the many-hearth
/// listing collapsed the whole hearth to a detail line.
#[test]
fn one_broken_chain_is_one_quarantined_row_in_every_runs_listing() {
    let ws = Workspace::new(Some(two_hearth_map()));
    let world = ws.path().join("state/world.db");
    journal_run(&world, "healthy", false);
    journal_run(&world, "broken", true);
    journal_run(&ws.path().join("state/beta.db"), "beta-run", false);
    const REFUSAL: &str = "chain: event 3: previous_hash does not match event 2";
    let sorted = |runs: &Value| -> Vec<Value> {
        let mut runs = runs.as_array().unwrap().clone();
        runs.sort_by_key(|row| row["run_id"].as_str().unwrap().to_string());
        runs
    };

    let (code, listed, stderr) = ws.run(&["runs", "--json"]);
    assert_eq!(code, Some(0), "{stderr}");
    let view: Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(view["count"], json!(3), "{listed}");
    assert_eq!(view["realms"][0]["detail"], Value::Null, "{listed}");
    let alpha = sorted(&view["realms"][0]["runs"]);
    assert_eq!(alpha[0]["run_id"], "broken");
    assert_eq!(alpha[0]["status"], Value::Null);
    assert_eq!(alpha[0]["detail"], REFUSAL);
    assert_eq!(alpha[1]["run_id"], "healthy");
    assert_eq!(alpha[1]["status"], "running");
    assert_eq!(view["realms"][1]["runs"][0]["run_id"], "beta-run");

    let (code, listed, stderr) = ws.run(&["runs", "--json", "--db", "state/world.db"]);
    assert_eq!(
        code,
        Some(0),
        "the one-hearth listing survives it: {stderr}"
    );
    let view: Value = serde_json::from_str(&listed).unwrap();
    let runs = sorted(&view["runs"]);
    assert_eq!(runs.len(), 2, "{listed}");
    assert_eq!(runs[0]["run_id"], "broken");
    assert_eq!(runs[0]["status"], Value::Null);
    assert_eq!(runs[0]["detail"], REFUSAL);
    assert_eq!(runs[1]["run_id"], "healthy");
    assert_eq!(runs[1]["status"], "running");
}

/// #820 F2, through the shipped binary: a page of `runs` names its next
/// page's command with the `--db` and `--realms` it was called with, and
/// that command, run as printed, lists the run the first page did not.
#[test]
fn the_next_page_command_runs_as_printed_against_the_journal_it_was_called_with() {
    let ws = Workspace::new(Some(map_over(".")));
    let world = ws.path().join("state/world.db");
    journal_run(&world, "first", false);
    journal_run(&world, "second", false);
    let listed = |page: &str| ["first", "second"].map(|run| page.contains(run));
    for called in [
        vec!["--realms", "realms.json"],
        vec!["--db", "state/world.db"],
        vec!["--db", "state/world.db", "--realms", "realms.json"],
    ] {
        let mut args = vec!["runs"];
        args.extend(&called);
        args.extend(["--limit", "1"]);
        let (code, page, stderr) = ws.run(&args);
        assert_eq!(code, Some(0), "{stderr}");
        let hint = page.lines().last().unwrap();
        let typed = format!("next page  brokkr {} --after ", args.join(" "));
        let next = hint
            .strip_prefix(&typed)
            .unwrap_or_else(|| panic!("{page}"));
        let next_args: Vec<&str> = args.iter().copied().chain(["--after", next]).collect();
        let (code, next_page, stderr) = ws.run(&next_args);
        assert_eq!(code, Some(0), "{stderr}");
        let [first, second] = listed(&page);
        assert_eq!(listed(&next_page), [!first, !second], "{page}{next_page}");
        assert_ne!(first, second, "{page}");
    }
}

/// Pinned AND embedded: the exported manifest carries the map's content
/// hash and the map itself, so the world a run believed in survives the
/// file it was read from.
#[test]
fn the_run_manifest_pins_the_maps_hash_and_embeds_the_map() {
    let ws = Workspace::new(Some(map_over(".")));
    let (code, run_id, stderr) = ws.brokkr_run(&[]);
    assert_eq!(code, Some(0), "{stderr}");
    let (code, _, stderr) = ws.run(&["journal", "export", "--run", &run_id, "--out", "exported"]);
    assert_eq!(code, Some(0), "{stderr}");

    let manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(ws.path().join(format!("exported/{run_id}.manifest.json")))
            .unwrap(),
    )
    .unwrap();
    let pin = &manifest["realms"];
    assert_eq!(pin["map"], map_over("."));
    assert_eq!(
        pin["source"].as_str().unwrap().replace('\\', "/"),
        "./realms.json"
    );
    assert_eq!(
        pin["sha256"].as_str().unwrap(),
        brokkr_core::canonical::sha256_hex(&map_over("."))
    );

    // The map is workspace data, not bundle data: the bundle's own
    // pinned files are untouched by adopting one.
    let (code, compiled, _) = ws.run(&["library", "compile", "--bundle", "bundle"]);
    assert_eq!(code, Some(0));
    let compiled: Value = serde_json::from_str(&compiled).unwrap();
    assert_eq!(compiled["manifest"]["files"], manifest["files"]);
    assert!(compiled["manifest"].get("realms").is_none());

    // And the run stays resumable under that exact bundle.
    let (code, _, stderr) = ws.run(&[
        "resume",
        "--bundle",
        "bundle",
        "--run",
        &run_id,
        "--db",
        "state/world.db",
    ]);
    assert_eq!(code, Some(0), "{stderr}");
}

/// The other half of the same testimony (decision 0057, run-manifest/v10):
/// what the run STOOD ON. A realm publishes a file; the run records the
/// digest the loader observed for it, the export carries it, and
/// `verify-run` accepts that journal offline. Proved through the shipped
/// binary, because "answerable from the journal alone" is a claim about
/// what an operator can read back, not about an internal call.
#[test]
fn the_run_manifest_records_the_crossing_the_run_stood_on() {
    let ws = Workspace::new(None);
    let bytes = "{\"title\": \"orders\"}\n";
    std::fs::create_dir_all(ws.path().join("contracts")).unwrap();
    std::fs::write(ws.path().join("contracts/orders.v1.schema.json"), bytes).unwrap();
    let mut map = map_over(".");
    map["schema"] = json!("forge.realms/v5");
    map["realms"][0]["publishes"] =
        json!([{"name": "orders.api", "path": "contracts/orders.v1.schema.json"}]);
    std::fs::write(ws.path().join("realms.json"), map.to_string()).unwrap();

    let (code, run_id, stderr) = ws.brokkr_run(&[]);
    assert_eq!(code, Some(0), "{stderr}");
    let (code, _, stderr) = ws.run(&["journal", "export", "--run", &run_id, "--out", "exported"]);
    assert_eq!(code, Some(0), "{stderr}");
    let manifest: Value = serde_json::from_str(
        &std::fs::read_to_string(ws.path().join(format!("exported/{run_id}.manifest.json")))
            .unwrap(),
    )
    .unwrap();

    // Keyed by the publishing realm and the crossing's name, carrying the
    // sha256 over the published file's RAW bytes — observed at load, and
    // declared nowhere in this map, which has no consumer at all.
    let crossing = &manifest["crossings"]["brokkr"]["orders.api"];
    assert_eq!(
        crossing["sha256"],
        json!(brokkr_core::canonical::sha256_bytes(bytes.as_bytes()))
    );
    assert!(
        crossing["source"]
            .as_str()
            .unwrap()
            .replace('\\', "/")
            .ends_with("contracts/orders.v1.schema.json"),
        "{crossing}"
    );

    // The export verifies offline: chain, envelopes and fold, over a
    // journal whose run/started carries the crossing inside its manifest.
    let (code, out, stderr) = ws.run(&["journal", "verify", &format!("exported/{run_id}.ndjson")]);
    assert_eq!(code, Some(0), "{stderr}{out}");
    let journal =
        std::fs::read_to_string(ws.path().join(format!("exported/{run_id}.ndjson"))).unwrap();
    assert!(journal.contains("\"crossings\""), "it rides in run/started");

    // And the run stays resumable under its exact bundle: the crossing is
    // workspace data, so it moved no bundle digest.
    let (code, _, stderr) = ws.run(&[
        "resume",
        "--bundle",
        "bundle",
        "--run",
        &run_id,
        "--db",
        "state/world.db",
    ]);
    assert_eq!(code, Some(0), "{stderr}");
}

// ---------------------- a moved crossing refuses the run (decision 0057)

/// The bytes this workspace's realm publishes while the pin is true.
const PUBLISHED: &str = "{\"title\": \"orders\"}\n";

/// A map that draws a crossing across two realms: this tree publishes
/// `orders.api`, a second realm pins its bytes. Two realms, because
/// decision 0057 ruling 3.6 refuses a realm that consumes its own
/// published crossing. Returns the published file and the pin the map
/// carries for it.
fn crossing_map(ws: &Workspace) -> (PathBuf, String) {
    let published = ws.path().join("contracts/orders.v1.schema.json");
    std::fs::create_dir_all(published.parent().unwrap()).unwrap();
    std::fs::write(&published, PUBLISHED).unwrap();
    std::fs::create_dir_all(ws.path().join("client")).unwrap();
    let pin = brokkr_core::canonical::sha256_bytes(PUBLISHED.as_bytes());
    let map = json!({
        "schema": "forge.realms/v5",
        "realms": [
            {"name": "brokkr", "path": ".", "default_branch": "main",
             "publishes": [{"name": "orders.api",
                            "path": "contracts/orders.v1.schema.json"}]},
            {"name": "client", "path": "client", "default_branch": "main",
             "consumes": [{"name": "orders.api", "realm": "brokkr", "sha256": pin}]},
        ],
        "journal": "state/world.db",
    });
    std::fs::write(ws.path().join("realms.json"), map.to_string()).unwrap();
    (published, pin)
}

/// One byte moves in the publishing realm's tree; the map is untouched.
/// Returns the digest the file now hashes to.
fn move_the_crossing(published: &Path) -> String {
    std::fs::write(published, "{\"title\": \"Orders\"}\n").unwrap();
    brokkr_core::canonical::sha256_bytes(&std::fs::read(published).unwrap())
}

/// The four facts item 4 of the slice asks every refusal to carry: which
/// realm, which crossing, the digest it was pinned at and the digest that
/// is there now — plus the file, so a reader can act without opening
/// either repository.
fn names_what_moved(stderr: &str, pinned: &str, observed: &str) {
    assert!(
        stderr.contains("realm 'client' consumes crossing 'orders.api'"),
        "{stderr}"
    );
    assert!(stderr.contains("from realm 'brokkr'"), "{stderr}");
    assert!(stderr.contains(pinned), "the pinned digest: {stderr}");
    assert!(stderr.contains(observed), "the observed digest: {stderr}");
    assert!(stderr.contains("orders.v1.schema.json"), "{stderr}");
}

fn crossing_refusal(args: &[&str]) {
    let ws = Workspace::new(None);
    let (published, pin) = crossing_map(&ws);
    let observed = move_the_crossing(&published);
    let (code, _, stderr) = ws.run(&[args, &["--realms", "realms.json"]].concat());
    assert_eq!(code, Some(1), "{stderr}");
    names_what_moved(&stderr, &pin, &observed);
}

#[test]
fn moved_crossing_refuses_sqlite_export() {
    crossing_refusal(&["journal", "export", "--run", "latest", "--out", "out"]);
}

#[test]
fn moved_crossing_refuses_sqlite_watch() {
    crossing_refusal(&["watch", "--once", "--run", "latest"]);
}

#[test]
fn moved_crossing_precedes_import_credentials_and_files() {
    for target in ["http://127.0.0.1:8080", "fs:absent"] {
        crossing_refusal(&[
            "journal",
            "import",
            "--store",
            target,
            "--from",
            "absent.ndjson",
        ]);
    }
}

/// Decision 0057, made a run-start law on decision 0046's Addendum's
/// terms: a consumed crossing whose publisher's bytes have moved refuses
/// `run`, `rerun` and `resume` before any seat spawns, and the refusal
/// names what moved. The three verbs word it identically because all
/// three read the one `WorldError::CrossingMoved` — `run` and `rerun`
/// through the loader, `resume` through the fence its replayed world
/// needs because its world is rehydrated from a manifest and has met no
/// disk.
///
/// The proof that nothing was continued is the run itself: exported
/// before the bytes moved and again after they are put back, byte for
/// byte the same journal.
#[test]
fn a_moved_crossing_refuses_run_rerun_and_resume_before_any_seat_spawns() {
    let ws = Workspace::new(None);
    let (published, pin) = crossing_map(&ws);
    let (code, run_id, stderr) = ws.brokkr_run(&[]);
    assert_eq!(code, Some(0), "{stderr}");
    let export = |out: &str| {
        let (code, _, stderr) = ws.run(&["journal", "export", "--run", &run_id, "--out", out]);
        assert_eq!(code, Some(0), "{stderr}");
        std::fs::read_to_string(ws.path().join(format!("{out}/{run_id}.ndjson"))).unwrap()
    };
    let before = export("before");

    let observed = move_the_crossing(&published);
    assert_ne!(observed, pin);

    // `run`: refused by the loader, before a run id exists to print.
    let (code, started, stderr) = ws.brokkr_run(&[]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(started.is_empty(), "no run was started: {stderr}");
    names_what_moved(&stderr, &pin, &observed);

    // `rerun`: a new run stands where `run` stands, so it refuses there.
    let (code, _, stderr) = ws.run(&[
        "runs",
        "rerun",
        "--run",
        &run_id,
        "--bundle",
        "bundle",
        "--db",
        "state/world.db",
    ]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        !stderr.contains("rerun of"),
        "no rerun was started: {stderr}"
    );
    names_what_moved(&stderr, &pin, &observed);

    // `resume`: the gap this slice closed. The engine is built and the
    // bundle matches its pin, and the drive never begins.
    let (code, _, stderr) = ws.run(&[
        "resume",
        "--run",
        &run_id,
        "--bundle",
        "bundle",
        "--db",
        "state/world.db",
    ]);
    assert_eq!(code, Some(1), "{stderr}");
    names_what_moved(&stderr, &pin, &observed);

    // Put the contract back, and the run is exactly where it was: not one
    // event was appended by any of the three refusals.
    std::fs::write(&published, PUBLISHED).unwrap();
    assert_eq!(export("after"), before, "a refusal continued the run");
}

/// `brokkr library compile` shows each realm's crossings and never writes one
/// into the bundle (decision 0046 ruling 1's shape, decision 0057 ruling
/// 1's home): the printed view carries the publisher's file and observed
/// digest and the consumer's pin, `bundle.manifest` carries neither, and
/// the bundle's digest is the digest the same bundle compiles to in the
/// same realm of a world that draws no crossing.
///
/// And compile refuses a moved crossing too — before any prompt exists to
/// leak, which is decision 0021 ruling 2's reason for a compile-time
/// check.
#[test]
fn compile_shows_each_realms_crossings_and_refuses_one_that_moved() {
    let ws = Workspace::new(None);
    let (published, pin) = crossing_map(&ws);
    let (code, out, stderr) = ws.run(&["library", "compile", "--bundle", "bundle"]);
    assert_eq!(code, Some(0), "{stderr}");
    let view: Value = serde_json::from_str(&out).unwrap();

    // Under the realm that publishes it: the declared path, the file the
    // loader read and the digest of the bytes that were there.
    let publishes = &view["crossings"]["brokkr"]["publishes"][0];
    assert_eq!(publishes["name"], json!("orders.api"));
    assert_eq!(publishes["path"], json!("contracts/orders.v1.schema.json"));
    assert_eq!(publishes["sha256"], json!(pin));
    assert!(publishes["source"]
        .as_str()
        .unwrap()
        .replace('\\', "/")
        .ends_with("contracts/orders.v1.schema.json"));
    assert_eq!(view["crossings"]["brokkr"]["consumes"], json!([]));

    // And under the realm that consumes it: the publisher and the pin.
    assert_eq!(
        view["crossings"]["client"]["consumes"][0],
        json!({"name": "orders.api", "realm": "brokkr", "sha256": pin})
    );

    // Never in the bundle. A crossing is the realm's, and what a run
    // stood on is recorded at run start (run-manifest/v10) — so no
    // bundle digest moves for one.
    assert!(
        view["manifest"].get("crossings").is_none(),
        "{}",
        view["manifest"]
    );
    let digest = view["digest"].clone();

    // A moved crossing refuses the compile, in the same words.
    let observed = move_the_crossing(&published);
    let (code, _, stderr) = ws.run(&["library", "compile", "--bundle", "bundle"]);
    assert_eq!(code, Some(1), "{stderr}");
    names_what_moved(&stderr, &pin, &observed);

    // And the same bundle in the same realm, in a world that draws no
    // crossing, compiles to the same digest and prints no `crossings` key
    // at all. The realm keeps its NAME here: since decision 0065 a bundle's
    // capability authority names the realm it was resolved in, so a map
    // that names the realm and no map at all are different authorities —
    // which is what the last two lines hold, and not the crossing's doing.
    std::fs::write(ws.path().join("realms.json"), map_over(".").to_string()).unwrap();
    let (code, out, stderr) = ws.run(&["library", "compile", "--bundle", "bundle"]);
    assert_eq!(code, Some(0), "{stderr}");
    let plain: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(plain["digest"], digest, "a crossing moved a bundle digest");
    assert!(plain.get("crossings").is_none(), "{plain}");
    assert_eq!(plain["manifest"]["capabilities"]["realm"], json!("brokkr"));

    std::fs::remove_file(ws.path().join("realms.json")).unwrap();
    let (code, out, stderr) = ws.run(&["library", "compile", "--bundle", "bundle"]);
    assert_eq!(code, Some(0), "{stderr}");
    let unmapped: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        unmapped["manifest"]["capabilities"]["realm"],
        json!("<unmapped>")
    );
    assert_eq!(unmapped["manifest"]["capabilities"]["grants"], json!({}));
}

/// `brokkr doctor` reports and never refuses (decision 0046's Addendum),
/// through the shipped binary: a moved crossing is its realm's line,
/// keyed to the realm and the crossing, and every other line doctor would
/// have printed is still printed. The world is not "broken"; one contract
/// moved, and doctor says which.
#[test]
fn doctor_names_the_realm_and_the_crossing_that_moved_and_reports_everything_else() {
    let Some(alone) = alone() else { return };
    let ws = Workspace::new(None);
    let (published, pin) = crossing_map(&ws);
    let (code, sound, _) = ws.doctor(&alone);
    assert_eq!(code, Some(0), "{sound}");
    assert!(
        sound.contains("ok       crossings brokkr: 1 published file(s) present, 0 pin(s) matching"),
        "{sound}"
    );
    assert!(
        sound.contains("ok       crossings client: 0 published file(s) present, 1 pin(s) matching"),
        "{sound}"
    );

    let observed = move_the_crossing(&published);
    let (code, moved, _) = ws.doctor(&alone);
    assert_eq!(
        code,
        Some(1),
        "an unhealthy readout, not a refusal: {moved}"
    );
    assert!(
        moved.contains("MISSING  crossings client 'orders.api': "),
        "{moved}"
    );
    names_what_moved(&moved, &pin, &observed);
    // The publisher is still sound and still says so, and nothing
    // collapsed into a single "realms map" line.
    assert!(moved.contains("ok       crossings brokkr: "), "{moved}");
    assert!(!moved.contains("realms map"), "{moved}");
    // Every other line doctor prints is still there, unchanged.
    for line in [
        "ok       house rules:",
        "ok       dialect brokkr:",
        "boundaries:",
    ] {
        assert!(moved.contains(line), "{line} is gone: {moved}");
    }

    // And when the published file is gone rather than moved, the pin that
    // met no bytes is never counted among the matching ones: the missing
    // file is the publisher's line, the consumer's pin is a warn naming
    // who owes the bytes, and doctor claims no contract verified.
    std::fs::remove_file(&published).unwrap();
    let (code, gone, _) = ws.doctor(&alone);
    assert_eq!(code, Some(1), "{gone}");
    assert!(
        gone.contains("MISSING  crossings brokkr 'orders.api': "),
        "{gone}"
    );
    assert!(
        gone.contains(
            "warn     crossings client 'orders.api': pin not checked: realm 'brokkr' \
             publishes it and its file could not be read"
        ),
        "{gone}"
    );
    assert!(
        !gone.contains("crossings client: "),
        "an unchecked pin was reported as matching: {gone}"
    );
}

/// A world that never drew a crossing behaves at every one of the five
/// verbs exactly as it did before this slice: no line added, no digest
/// moved, no refusal invented.
#[test]
fn a_world_with_no_crossing_behaves_at_every_verb_as_it_always_did() {
    let ws = Workspace::new(Some(map_over(".")));
    let (code, run_id, stderr) = ws.brokkr_run(&[]);
    assert_eq!(code, Some(0), "{stderr}");
    for verb in [
        vec![
            "resume",
            "--run",
            &run_id,
            "--bundle",
            "bundle",
            "--db",
            "state/world.db",
        ],
        vec![
            "runs",
            "rerun",
            "--run",
            &run_id,
            "--bundle",
            "bundle",
            "--db",
            "state/world.db",
        ],
    ] {
        let (code, _, stderr) = ws.run(&verb);
        assert_eq!(code, Some(0), "{verb:?}: {stderr}");
    }
    let (code, compiled, stderr) = ws.run(&["library", "compile", "--bundle", "bundle"]);
    assert_eq!(code, Some(0), "{stderr}");
    let compiled: Value = serde_json::from_str(&compiled).unwrap();
    assert!(compiled.get("crossings").is_none(), "{compiled}");
    let Some(alone) = alone() else { return };
    let (_, readout, _) = ws.doctor(&alone);
    assert!(!readout.contains("crossings"), "{readout}");
}

/// Phase 2 slice (vi): `brokkr system realms` reads out each realm's crossings —
/// what it publishes, what it consumes, and each pin's state — and does
/// so without refusing and without writing, because it is a read surface
/// (decision 0023 ruling 6). A moved pin is a line, not the end of the
/// readout; an unreadable publisher leaves its consumer unchecked and
/// never matching.
#[test]
fn the_realms_verb_reads_out_the_crossings_each_realm_draws() {
    let ws = Workspace::new(None);
    let (published, pin) = crossing_map(&ws);

    // Sound: the publisher's file and the consumer's matching pin, in
    // text and as values a script branches on.
    let (code, out, stderr) = ws.run(&["system", "realms"]);
    assert_eq!(code, Some(0), "{stderr}");
    let out = out.replace('\\', "/");
    assert!(out.contains("  publishes  orders.api"), "{out}");
    assert!(out.contains("contracts/orders.v1.schema.json"), "{out}");
    assert!(out.contains("  consumes   orders.api"), "{out}");
    assert!(out.contains("brokkr  matching"), "{out}");

    let (code, listed, stderr) = ws.run(&["system", "realms", "--json"]);
    assert_eq!(code, Some(0), "{stderr}");
    let view: Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(view["realms"][0]["publishes"][0]["name"], "orders.api");
    assert_eq!(
        view["realms"][0]["publishes"][0]["path"],
        "contracts/orders.v1.schema.json"
    );
    assert_eq!(
        view["realms"][1]["consumes"][0],
        json!({"name": "orders.api", "realm": "brokkr",
               "pin": "matching", "detail": null})
    );

    // Moved: one byte in the publishing tree, and the readout REPORTS it
    // rather than refusing or writing a journal.
    let observed = move_the_crossing(&published);
    let (code, moved, stderr) = ws.run(&["system", "realms"]);
    assert_eq!(code, Some(0), "a read surface refuses nothing: {stderr}");
    let moved = moved.replace('\\', "/");
    assert!(moved.contains("brokkr  moved"), "{moved}");
    assert!(moved.contains(&pin), "the pinned digest: {moved}");
    assert!(moved.contains(&observed), "the observed digest: {moved}");

    // Unchecked: the publisher's file is gone. The publisher still
    // declares its crossing, the consumer's pin is never called matching,
    // and the read still exits clean.
    std::fs::remove_file(&published).unwrap();
    let (code, gone, stderr) = ws.run(&["system", "realms"]);
    assert_eq!(code, Some(0), "{stderr}");
    let gone = gone.replace('\\', "/");
    assert!(gone.contains("brokkr  unchecked"), "{gone}");
    assert!(
        gone.contains("realm 'brokkr' publishes it and its file could not be read"),
        "{gone}"
    );
    assert!(
        !gone.contains("  matching"),
        "unchecked is not matching: {gone}"
    );

    // A read wrote nothing to the world it read.
    for journal in ["state/world.db", "state/alpha.db", "state/beta.db"] {
        assert!(!ws.path().join(journal).exists(), "{journal} was created");
    }
}

/// A world that never drew a map notices nothing: same default journal,
/// same manifest, no realm key anywhere in the journal.
#[test]
fn a_workspace_with_no_map_runs_exactly_as_it_always_did() {
    let ws = Workspace::new(None);
    let (code, run_id, stderr) = ws.brokkr_run(&[]);
    assert_eq!(code, Some(0), "{stderr}");
    assert!(ws.path().join(".forge/forge.db").is_file());
    ws.run(&["journal", "export", "--run", &run_id, "--out", "exported"]);
    let journal =
        std::fs::read_to_string(ws.path().join(format!("exported/{run_id}.ndjson"))).unwrap();
    for key in ["\"realms\"", "\"realm_facts\"", "\"crossings\""] {
        assert!(!journal.contains(key), "an unmapped run journaled {key}");
    }
}

/// A map named and missing, or present and malformed, is a refusal
/// before any seat spawns — never a silent fallback to the default
/// world. The proof is that nothing was written at all.
#[test]
fn a_missing_or_malformed_map_refuses_before_any_seat_spawns() {
    let ws = Workspace::new(None);
    let (code, run_id, _) = ws.brokkr_run(&["--realms", "clientx.json"]);
    assert_eq!(code, Some(1));
    assert!(run_id.is_empty(), "no run was started");
    assert!(!ws.path().join(".forge").exists(), "no journal was opened");
    let (_, _, stderr) = ws.run(&[
        "run",
        "--bundle",
        "bundle",
        "--feature",
        "f",
        "--realms",
        "clientx.json",
    ]);
    assert!(stderr.contains("no realms map at"), "{stderr}");

    // The same refusal for the map this workspace carries, unnamed.
    std::fs::write(ws.path().join("realms.json"), "{ not a map").unwrap();
    let (code, _, stderr) = ws.run(&["runs", "--json"]);
    assert_eq!(code, Some(1));
    assert!(stderr.contains("not a readable realms map"), "{stderr}");
    assert!(stderr.contains("realms.json"), "{stderr}");

    // Including a map that names a version this build does not read:
    // an addition is a version, not drift inside one already published.
    let mut future = map_over(".");
    future["schema"] = json!("forge.realms/v11");
    std::fs::write(ws.path().join("realms.json"), future.to_string()).unwrap();
    let (code, _, stderr) = ws.run(&["system", "realms"]);
    assert_eq!(code, Some(1));
    assert!(stderr.contains("forge.realms/v11"), "{stderr}");

    // And a v1 map reaching for v2's one new word: the version is the
    // promise, so the word is refused under the label that forbids it.
    let mut drifted = map_over(".");
    drifted["realms"][0]["journal"] = json!("other.db");
    std::fs::write(ws.path().join("realms.json"), drifted.to_string()).unwrap();
    let (code, _, stderr) = ws.run(&["system", "realms"]);
    assert_eq!(code, Some(1));
    assert!(stderr.contains("names its own journal"), "{stderr}");
}

/// The committed bytes of one path under `root`, as `git show HEAD:<path>`
/// prints them — HEAD's blob, never the working tree's copy. A git that
/// fails (no repository, or no such path at HEAD) is refused with its own
/// stderr, so a caller cannot mistake an empty read for a committed one.
/// It lives here, not in `support/tracked.rs`, because the shared support
/// module is also compiled by the lib's `cli_reference_tests`, where an
/// `at_head` only this file uses is dead code, and
/// `layering::test_targets` holds a support module to carrying no test of
/// the binary's own.
fn at_head(root: &Path, path: &str) -> Vec<u8> {
    let spec = format!("HEAD:{path}");
    let output = std::process::Command::new("git")
        .current_dir(root)
        .args(["show", &spec])
        .output()
        .expect("git show");
    assert!(
        output.status.success(),
        "git show {spec} failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    output.stdout
}

/// The HEAD helper reads the committed blob, not the working tree: a
/// scratch repository commits one map, the working tree is edited to
/// another, and the helper still returns the committed one. This is the
/// removal control decision 0101's ruling 5 names for the stock-map test.
#[test]
fn the_head_helper_reads_the_committed_map() {
    const COMMITTED: &str = "{\"journal\":\"committed.db\"}\n";
    const WORKING: &str = "{\"journal\":\"working.db\"}\n";
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let config = dir.path().join("empty.gitconfig");
    std::fs::write(&config, "").unwrap();
    std::fs::create_dir(&root).unwrap();
    // The host's git configuration is isolated: a global
    // `commit.gpgSign` or a system hook must not decide whether this
    // scratch repo commits.
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&root)
            .env("GIT_CONFIG_GLOBAL", &config)
            .env("GIT_CONFIG_SYSTEM", &config)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    };
    git(&["init", "-q"]);
    std::fs::write(root.join("realms.json"), COMMITTED).unwrap();
    git(&["add", "realms.json"]);
    git(&[
        "-c",
        "user.name=Brokkr Test",
        "-c",
        "user.email=brokkr@test",
        "-c",
        "commit.gpgSign=false",
        "commit",
        "-q",
        "-m",
        "the committed map",
    ]);
    std::fs::write(root.join("realms.json"), WORKING).unwrap();
    assert_eq!(
        std::fs::read(root.join("realms.json")).unwrap(),
        WORKING.as_bytes()
    );
    assert_eq!(at_head(&root, "realms.json"), COMMITTED.as_bytes());
}

/// This repository carries its own map (ruling 1), and it is the
/// bootstrap world: one realm, this repository, the journal this
/// repository has always written, and the one grant the operator ruled on
/// 2026-11-24 (#1329): read-only web, `web-fetch` and `web-search`, to the
/// `researcher` office and no other. The committed blob is read (decision
/// 0101 ruling 5), so a developer's uncommitted edit to the working map
/// cannot make this test pass or fail.
#[test]
fn the_repository_carries_the_bootstrap_map() {
    let root: PathBuf = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let text =
        String::from_utf8(at_head(&root, "realms.json")).expect("realms.json at HEAD is UTF-8");
    let (map, content) = RealmMap::parse("HEAD:realms.json", &text).unwrap();
    assert_eq!(
        content,
        json!({
            "schema": "forge.realms/v9",
            "realms": [{"name": "brokkr", "path": ".", "default_branch": "main",
                        "house": "docs/house-rules.md", "dialect": "openspec",
                        "capabilities": {
                            "web-fetch": {"dialects": {"claude": "claude-native-fetch", "dsh": "dsh-native-fetch"},
                                          "offices": ["researcher"]},
                            "web-search": {"dialects": {"claude": "claude-native-search", "dsh": "dsh-native-search"},
                                           "offices": ["researcher"]},
                        }}],
            "journal": ".forge/forge.db",
        })
    );
    assert_eq!(map.schema, "forge.realms/v9");
    assert_eq!(map.journal, ".forge/forge.db");
    assert_eq!(map.realms.len(), 1, "the bootstrap map names one realm");
    let realm = &map.realms[0];
    assert_eq!(realm.name, "brokkr");
    assert_eq!(realm.path, ".");
    assert_eq!(realm.default_branch, "main");
    assert_eq!(realm.house.as_deref(), Some("docs/house-rules.md"));
    assert_eq!(realm.dialect.as_deref(), Some("openspec"));
    let granted: Vec<_> = realm
        .grants
        .iter()
        .map(|(name, grant)| (name.as_str(), &grant.dialect, grant.offices.as_deref()))
        .collect();
    let researcher = ["researcher".to_owned()];
    assert_eq!(
        granted,
        [
            (
                "web-fetch",
                &GrantDialect::PerProvider(
                    [
                        ("claude".into(), "claude-native-fetch".into()),
                        ("dsh".into(), "dsh-native-fetch".into())
                    ]
                    .into()
                ),
                Some(&researcher[..])
            ),
            (
                "web-search",
                &GrantDialect::PerProvider(
                    [
                        ("claude".into(), "claude-native-search".into()),
                        ("dsh".into(), "dsh-native-search".into())
                    ]
                    .into()
                ),
                Some(&researcher[..])
            ),
        ],
        "the realm grants read-only web to the researcher office alone"
    );

    // A `World` still answers the journal and realm lookups, from an
    // isolated copy of the very same HEAD bytes: the repository's `docs/`
    // and `dialects/` are linked in, so no path is read from the tracked
    // map's directory and no file is written at the repository root.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("realms.json"), &text).unwrap();
    for tree in ["docs", "dialects"] {
        std::os::unix::fs::symlink(root.join(tree), dir.path().join(tree)).unwrap();
    }
    let world = brokkr_runtime::World::load(&dir.path().join("realms.json")).unwrap();
    assert_eq!(world.journal(), dir.path().join(".forge/forge.db"));
    assert_eq!(world.realm_for(dir.path()).unwrap().name, "brokkr");
}

/// A world of two hearths, `alpha` on the world's journal and `beta` on its
/// own: the shape a `--run` must refuse to page, because it names two.
fn two_hearth_map() -> Value {
    let mut map = map_over(".");
    map["schema"] = json!("forge.realms/v2");
    map["realms"] = json!([
        {"name": "alpha", "path": ".", "default_branch": "main"},
        {"name": "beta", "path": ".", "default_branch": "main",
         "journal": "state/beta.db"},
    ]);
    map
}
