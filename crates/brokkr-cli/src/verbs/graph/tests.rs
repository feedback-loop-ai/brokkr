//! `brokkr stats graph`'s own part (#568, the Library): the realm it draws in,
//! where a recipe's table resolves, the journal it hands over, the lines it
//! paints, and its refusals. The journals are synthetic, written here.

use brokkr_core::policy::Machine;
use brokkr_core::EventType;
use brokkr_store::Store;
use clap::Parser;
use serde_json::{json, Value};

use std::ffi::OsString;

use super::*;
use crate::tui::{drawn_links, width_of};
use crate::verbs::analytics::{shown, CrossRunCmd};
use crate::{Cli, Cmd, Exit};
use brokkr_view::RuleKind;

/// The repository root: its `recipes/` holds `self`, which composes
/// `panel-review` over its base.
fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A journal under `dir`, written one run at a time.
struct Journal {
    store: Store,
}

impl Journal {
    fn at(dir: &Path) -> Journal {
        Journal {
            store: Store::open(&dir.join("forge.db")).unwrap(),
        }
    }

    /// A run of the recipe `manifest` names, through `events`.
    fn run(&mut self, run_id: &str, manifest: &Value, events: &[(EventType, Value)]) {
        let recipe = manifest["bundle_name"].as_str().unwrap();
        self.store
            .create_run(run_id, "Draw the graph", recipe, manifest)
            .unwrap();
        let start = json!({"feature": "Draw the graph\nwith its counts", "manifest": manifest});
        let started = [(EventType::RunStarted, start)];
        for (event_type, payload) in started.iter().chain(events) {
            self.store
                .append_next(run_id, *event_type, payload.clone(), None, None)
                .unwrap();
        }
    }
}

fn entered(phase: &str) -> (EventType, Value) {
    (EventType::PhaseEntered, json!({"phase": phase}))
}

fn ruled(rule: &str, from: &str, next: Option<&str>) -> (EventType, Value) {
    let decided = json!({"from": from, "result": "resolved", "rule_id": rule, "next": next,
                         "severity": next.map(|_| "normal"), "inputs": {}, "problem": null});
    (EventType::TransitionDecided, decided)
}

/// One seat's attempt that succeeded with `result`.
fn seat(phase: &str, result: &str) -> [(EventType, Value); 3] {
    [
        (
            EventType::EffectRequested,
            json!({"effect_id": phase, "seat": phase, "phase": phase}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": phase, "attempt_id": phase}),
        ),
        (
            EventType::EffectSucceeded,
            json!({"effect_id": phase, "attempt_id": phase, "result": {"result": result}}),
        ),
    ]
}

fn asked<'a>(recipe: &'a str, now: &'a str) -> Asked<'a> {
    Asked {
        recipe,
        realm: UNMAPPED,
        range: Range::Day,
        now,
    }
}

/// The bundle `compiles` holds for the recipe asked for.
fn bundle_of(compiles: Compiles) -> Bundle {
    let Compiled::Bundle(bundle) = compiles.asked else {
        panic!("the recipe asked for compiled");
    };
    *bundle
}

/// What compiling a shelf on which nothing resolves found.
fn unshelved() -> Compiles {
    Compiles {
        asked: Compiled::NotOnShelf,
        refused: Vec::new(),
    }
}

/// A folder `brokkr init` scaffolded, read through its links, with the
/// harness it seats found under `bin`.
fn adopter(dir: &Path) -> PathBuf {
    let repo = std::fs::canonicalize(dir).unwrap();
    let bins = repo.join("bin");
    std::fs::create_dir(&bins).unwrap();
    std::fs::write(bins.join("claude"), "").unwrap();
    crate::init::init(&repo, bins.as_os_str(), "linux", &repo, None).unwrap();
    repo
}

fn hearth(dir: &Path) -> Vec<Hearth> {
    vec![Hearth {
        realms: Vec::new(),
        journal: dir.join("forge.db"),
    }]
}

#[test]
fn the_realm_is_the_named_one_the_workspaces_or_the_maps_first() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("tree");
    std::fs::create_dir(&workspace).unwrap();
    assert_eq!(
        place(None, None, &workspace),
        Ok((UNMAPPED.to_string(), workspace.clone()))
    );
    assert_eq!(
        place(None, Some("named"), &workspace),
        Ok(("named".to_string(), workspace.clone()))
    );
    let map = dir.path().join("realms.json");
    std::fs::write(
        &map,
        r#"{"schema":"forge.realms/v1",
            "realms":[{"name":"first","path":"elsewhere","default_branch":"main"},
                      {"name":"solo","path":"tree","default_branch":"main"}],
            "journal":"j.db"}"#,
    )
    .unwrap();
    let world = World::load(&map).unwrap();
    let solo = world.path_of(&world.map.realms[1]);
    let first = world.path_of(&world.map.realms[0]);
    assert_eq!(
        place(Some(&world), None, &workspace),
        Ok(("solo".to_string(), solo.clone()))
    );
    assert_eq!(
        place(Some(&world), None, dir.path()),
        Ok(("first".to_string(), first))
    );
    assert_eq!(
        place(Some(&world), Some("solo"), dir.path()),
        Ok(("solo".to_string(), solo))
    );
    let unknown = place(Some(&world), Some("nope"), dir.path()).unwrap_err();
    assert_eq!(
        unknown,
        UnknownRealm {
            realm: "nope".into(),
            known: vec!["first".into(), "solo".into()]
        }
    );
    assert_eq!(
        unknown.to_string(),
        "no realm 'nope' in the map: it names first, solo"
    );
}

#[test]
fn a_bundle_directory_is_found_by_the_name_its_bundle_json_gives_it() {
    let dir = tempfile::tempdir().unwrap();
    let write = |path: &str, bytes: &str| {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    };
    write("a/bundle.json", r#"{"name": "alpha"}"#);
    write("deep/b/bundle.json", r#"{"name": "beta", "cost": "low"}"#);
    // Three down, hidden, build output, unreadable, and a file: none.
    write("deep/b/c/bundle.json", r#"{"name": "too-deep"}"#);
    write(".hidden/bundle.json", r#"{"name": "hidden"}"#);
    write("target/x/bundle.json", r#"{"name": "built"}"#);
    write("node_modules/y/bundle.json", r#"{"name": "vendored"}"#);
    write("bad/bundle.json", "not json");
    write("file.txt", "");
    // The shelf the folder resolves by name, ahead of its bundles.
    std::fs::create_dir_all(dir.path().join("recipes/one")).unwrap();
    let found = shelf(dir.path()).unwrap();
    let named: Vec<(&str, PathBuf)> = found
        .iter()
        .map(|(name, path)| {
            (
                name.as_str(),
                path.strip_prefix(dir.path()).unwrap().to_path_buf(),
            )
        })
        .collect();
    assert_eq!(
        named,
        [
            ("one", PathBuf::from("recipes/one")),
            ("alpha", PathBuf::from("a")),
            ("beta", PathBuf::from("deep/b")),
        ]
    );
    assert_eq!(bundles(&dir.path().join("absent"), BUNDLE_DEPTH), []);
}

#[test]
fn an_adopters_implicit_bundle_resolves_and_is_drawn_with_its_dormant_rules() {
    let dir = tempfile::tempdir().unwrap();
    let repo = adopter(dir.path());
    // A visible bundle beside the folder still resolves after it.
    std::fs::create_dir(repo.join("other")).unwrap();
    std::fs::write(repo.join("other/bundle.json"), r#"{"name": "other"}"#).unwrap();
    let shelf = shelf(&repo).unwrap();
    assert_eq!(
        shelf,
        [
            ("starter".to_string(), repo.join(".brokkr")),
            ("other".to_string(), repo.join("other")),
        ]
    );
    let compiles = compiled(None, &repo, &shelf, "starter").unwrap();
    // The bundle beside it is a name and no recipe, so it does not compile.
    assert_eq!(compiles.refused, ["other"]);
    let bundle = bundle_of(compiles);
    let journal = repo.join(".brokkr/state");
    let first = &bundle.machine.rules[0];
    let mut events = vec![entered(&first.from)];
    events.extend(seat(&first.from, &first.result));
    Journal::at(&journal).run("live", &bundle.manifest, &events);
    let now = now_rfc3339();
    let compiles = Compiles {
        asked: Compiled::Bundle(Box::new(bundle.clone())),
        refused: vec!["other".into()],
    };
    let view = derive(
        &hearth(&journal),
        &compiles,
        &shelf,
        &asked("starter", &now),
    )
    .unwrap();
    assert_eq!(view.does_not_compile, ["other"]);
    assert_eq!(
        (&view.table, view.runs, view.rules.len()),
        (&Table::Resolved, 1, bundle.machine.rules.len())
    );
    assert_eq!(view.never_fired.count, bundle.machine.rules.len());
}

#[test]
fn a_composed_recipe_is_drawn_from_its_table_with_its_traffic_and_drift() {
    let repository = repository();
    let shelf = shelf(&repository).unwrap();
    let bundle = bundle_of(compiled(None, &repository, &shelf, "self").unwrap());
    let first = &bundle.machine.rules[0];
    let next = first.next.as_deref().unwrap();
    // The same table, but its base layer as it was before it moved.
    let mut moved = bundle.manifest.clone();
    let files = moved["files"].as_object_mut().unwrap();
    let base = files
        .keys()
        .find(|key| key.starts_with("@compose/"))
        .unwrap()
        .clone();
    files.insert(base, json!("an earlier base"));
    let dir = tempfile::tempdir().unwrap();
    let mut journal = Journal::at(dir.path());
    // Each ruling follows the seat whose result it rules, as the fold
    // requires.
    let mut shipped = vec![entered(&first.from)];
    shipped.extend(seat(&first.from, &first.result));
    shipped.extend([ruled(&first.id, &first.from, Some(next)), entered(next)]);
    shipped.extend(seat(next, "resolved"));
    shipped.extend([ruled("OLD-RULE", next, Some("done")), entered("done")]);
    shipped.push((EventType::RunCompleted, json!({})));
    journal.run("shipped", &bundle.manifest, &shipped);
    let mut stopped = vec![entered(&first.from)];
    stopped.extend(seat(&first.from, &first.result));
    stopped.extend([ruled(&first.id, &first.from, Some("stop")), entered("stop")]);
    stopped.push((EventType::RunStopped, json!({})));
    journal.run("stopped", &moved, &stopped);
    let now = now_rfc3339();
    let compiles = Compiles {
        asked: Compiled::Bundle(Box::new(bundle.clone())),
        refused: Vec::new(),
    };
    let view = derive(&hearth(dir.path()), &compiles, &shelf, &asked("self", &now)).unwrap();
    assert_eq!(
        (view.recipe.as_str(), &view.table),
        ("self", &Table::Resolved)
    );
    assert_eq!(view.drifted_runs, 1, "only the run under the earlier base");
    assert_eq!(
        serde_json::to_value(&view).unwrap()["view_version"],
        json!(2)
    );
    let painted = paint(&view, &Style::plain(1000));
    let lines: Vec<&str> = painted.lines().collect();
    assert_eq!(
        lines[0],
        format!("world / self · {} → {now} · 2 runs", view.from)
    );
    // The header, two tables of a header row each a blank line apart, and
    // the four lines under them.
    assert_eq!(
        lines.len(),
        1 + 1 + view.states.len() + 1 + 1 + view.rules.len() + 4
    );
    assert_eq!(lines[2 + view.states.len()], "", "{painted}");
    let words = |line: &str| {
        line.split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>()
    };
    let intake = [&first.from, "2", "0m", "0m", "not", "reported", "—", "—"];
    assert!(lines.iter().any(|line| words(line) == intake), "{painted}");
    let rule = [&first.id, "2", &first.from, next, "forward"];
    assert!(lines.iter().any(|line| words(line) == rule), "{painted}");
    assert_eq!(
        &lines[lines.len() - 4..],
        [
            "retired OLD-RULE · 1",
            "drift  1 run ran under an earlier version of a base this recipe composes, \
             which may not have changed this table",
            "ends   1 done · 1 stop by a rule · 0 stopped by you · 0 open",
            "ledger 1 of 1 shipped (100%) · 0 excluded · 1 unclassified",
        ]
    );
}

#[test]
fn a_recipe_only_runs_carry_is_drawn_from_them_and_its_live_run_named() {
    let dir = tempfile::tempdir().unwrap();
    let mut journal = Journal::at(dir.path());
    let gone = json!({"bundle_name": "gone"});
    journal.run("live", &gone, &[entered("work")]);
    let now = now_rfc3339();
    let view = derive(&hearth(dir.path()), &unshelved(), &[], &asked("gone", &now)).unwrap();
    let painted = paint(&view, &Style::plain(80));
    assert_eq!(
        painted,
        format!(
            "world / gone · {} → {now} · 1 runs\n\
             this recipe's table was not found in world\n\
             STATE  ENTERED  MEDIAN  P90          COST  TOKENS  CACHE\n\
             work         1       —    —  not reported       —      —\n\
             \n\
             RULE  COUNT  FROM  TO  KIND\n\
             ends   0 done · 0 stop by a rule · 0 stopped by you · 1 open\n\
             ledger 0 of 0 shipped (—) · 0 excluded · 0 unclassified\n\
             live   Draw the graph · work\n",
            view.from
        )
    );
}

#[test]
fn an_unknown_recipe_is_refused_naming_the_recipes_the_realm_knows() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("recipes/one")).unwrap();
    std::fs::create_dir_all(dir.path().join("two")).unwrap();
    std::fs::write(dir.path().join("two/bundle.json"), r#"{"name": "two"}"#).unwrap();
    let shelf = shelf(dir.path()).unwrap();
    let nothing = compiled(None, dir.path(), &shelf, "nosuch").unwrap();
    assert!(
        matches!(nothing.asked, Compiled::NotOnShelf),
        "no table resolves for a name nothing gives"
    );
    let refused = derive(
        &hearth(dir.path()),
        &nothing,
        &shelf,
        &asked("nosuch", &now_rfc3339()),
    );
    assert_eq!(
        refused.unwrap_err().to_string(),
        "no recipe 'nosuch' in world: the recipes it knows are one and two"
    );
}

#[test]
fn a_recipe_that_does_not_compile_is_drawn_with_its_refusal_and_named_among_the_realms() {
    let dir = tempfile::tempdir().unwrap();
    let repo = adopter(dir.path());
    // The adapter as a library written for an older Brokkr carries it: a
    // key this Brokkr does not know.
    let adapter = repo.join(".brokkr/adapters/claude.json");
    let mut written: Value = serde_json::from_slice(&std::fs::read(&adapter).unwrap()).unwrap();
    written["binding_grant"] = json!({"network": true});
    std::fs::write(&adapter, serde_json::to_vec(&written).unwrap()).unwrap();
    let shelf = shelf(&repo).unwrap();
    let compiles = compiled(None, &repo, &shelf, "starter").unwrap();
    assert_eq!(compiles.refused, ["starter"]);
    let Compiled::Refused { reason, bundle } = &compiles.asked else {
        panic!("the starter does not compile");
    };
    let named = format!(
        "adapter 'claude' ({}) has unknown key 'binding_grant'; known keys: ",
        adapter.display()
    );
    assert!(reason.starts_with(&named), "{reason}");
    assert_eq!(bundle, ".brokkr");
    let journal = tempfile::tempdir().unwrap();
    Journal::at(journal.path());
    let now = now_rfc3339();
    let view = derive(
        &hearth(journal.path()),
        &compiles,
        &shelf,
        &asked("starter", &now),
    )
    .unwrap();
    let text = "starter doesn't compile against this Brokkr";
    assert_eq!(
        (&view.table, &view.recipes, &view.does_not_compile),
        (
            &Table::Refused {
                text: text.into(),
                reason: reason.clone(),
                bundle: ".brokkr".into(),
            },
            &vec!["starter".to_string()],
            &vec!["starter".to_string()],
        )
    );
    assert_eq!((view.runs, view.states.len()), (0, 0));
    // No run carries it, so there is no state to draw: the refusal is
    // printed as it was, with no drawing above it.
    let plain = Style::plain(80);
    assert_eq!(readout(&view, PIPED_WIDTH, &plain), paint(&view, &plain));
    assert_eq!(
        paint(&view, &Style::plain(80)),
        format!(
            "world / starter · {} → {now} · 0 runs\n{text}\n  {reason}\n  bundle .brokkr\n\
             STATE  ENTERED  MEDIAN  P90  COST  TOKENS  CACHE\n\
             \n\
             RULE  COUNT  FROM  TO  KIND\n\
             ends   0 done · 0 stop by a rule · 0 stopped by you · 0 open\n\
             ledger 0 of 0 shipped (—) · 0 excluded · 0 unclassified\n",
            view.from
        )
    );
}

#[test]
fn a_name_resolves_to_its_first_directory_and_is_compiled_once() {
    let dir = tempfile::tempdir().unwrap();
    let repo = adopter(dir.path());
    // A bundle beside the folder giving the starter's name: no recipe, and
    // never the one the name resolves to.
    std::fs::create_dir(repo.join("again")).unwrap();
    std::fs::write(repo.join("again/bundle.json"), r#"{"name": "starter"}"#).unwrap();
    let shelf = shelf(&repo).unwrap();
    assert_eq!(shelf.len(), 2);
    let compiles = compiled(None, &repo, &shelf, "starter").unwrap();
    assert_eq!(compiles.refused, Vec::<String>::new());
    assert!(matches!(compiles.asked, Compiled::Bundle(_)));
}

#[test]
fn a_refusal_reads_without_the_bundle_words_that_wrap_it() {
    let composed = CompileError::Invalid("bundle: dialect 'speckit' declares phase 'specify' validate unsupported (composed: triage -> fast)".into());
    assert_eq!(
        reason_of(&composed),
        "dialect 'speckit' declares phase 'specify' validate unsupported (composed: triage -> fast)"
    );
    let io = CompileError::Io(std::io::Error::other("gone"));
    assert_eq!(reason_of(&io), "bundle io: gone");
}

#[test]
fn a_refused_bundle_is_named_in_the_realms_folder_however_the_two_are_spelled() {
    let dir = tempfile::tempdir().unwrap();
    let real = std::fs::canonicalize(dir.path()).unwrap().join("real");
    std::fs::create_dir_all(real.join("recipes/x")).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert_eq!(within(&real.join("recipes/x"), &link), "recipes/x");
    let elsewhere = dir.path().join("elsewhere");
    assert_eq!(within(&elsewhere, &link), elsewhere.display().to_string());
}

#[test]
fn a_realm_that_cannot_compile_any_recipe_fails_the_graph_rather_than_naming_them() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("tree");
    std::fs::create_dir_all(folder.join("recipes/one")).unwrap();
    let map = dir.path().join("realms.json");
    std::fs::write(
        &map,
        r#"{"schema":"forge.realms/v3",
            "realms":[{"name":"solo","path":"tree","default_branch":"main","dialect":"nosuch"}],
            "journal":"j.db"}"#,
    )
    .unwrap();
    let world = World::load(&map).unwrap();
    let folder = world.path_of(&world.map.realms[0]);
    let shelf = shelf(&folder).unwrap();
    let failed = compiled(Some(&world), &folder, &shelf, "one")
        .err()
        .unwrap();
    assert!(
        matches!(
            failed.downcast_ref::<LaunchError>(),
            Some(LaunchError::World(_))
        ),
        "{failed}"
    );
}

#[test]
fn the_verb_prints_the_view_as_lines_or_verbatim() {
    let dir = tempfile::tempdir().unwrap();
    Journal::at(dir.path()).run("live", &json!({"bundle_name": "gone"}), &[entered("work")]);
    for json in [false, true] {
        let args = GraphArgs {
            recipe: Some("gone".into()),
            realm: None,
            range: Range::Week,
            realms: None,
            db: Some(dir.path().join("forge.db")),
            json,
        };
        assert_eq!(graph(dir.path(), args).unwrap(), Exit::Completed.into());
    }
    // Through the command line, naming no recipe: the realm's busiest.
    let db = dir.path().join("forge.db");
    let cli = Cli::try_parse_from([
        "brokkr".as_ref(),
        "stats".as_ref(),
        "graph".as_ref(),
        "--db".as_ref(),
        db.as_os_str(),
    ]);
    let drawn = crate::run_with(
        cli.unwrap(),
        dir.path(),
        crate::ui::serve,
        None,
        None,
        crate::run_tui,
    );
    assert_eq!(drawn.unwrap(), Exit::Completed.into());
    let unknown = GraphArgs {
        recipe: Some("nosuch".into()),
        realm: None,
        range: Range::Week,
        realms: None,
        db: Some(dir.path().join("forge.db")),
        json: true,
    };
    assert_eq!(
        graph(dir.path(), unknown).unwrap_err().to_string(),
        "no recipe 'nosuch' in world: the recipes it knows are gone"
    );
}

#[test]
fn clap_takes_the_recipe_and_refuses_a_range_outside_the_three() {
    // The range is analytics' own parser, refusal and all (its tests).
    let refused = Cli::try_parse_from([
        "brokkr", "stats", "graph", "--recipe", "self", "--range", "2d",
    ]);
    assert!(refused.is_err(), "2d is no range");
    let unnamed = Cli::try_parse_from(["brokkr", "stats", "graph"]).unwrap();
    let Cmd::CrossRun(CrossRunCmd::Graph(args)) = unnamed.command else {
        panic!("brokkr stats graph is the graph verb");
    };
    assert_eq!(args.recipe, None, "Brokkr picks the recipe");
}

#[test]
fn with_no_recipe_named_the_busiest_is_drawn_else_the_first_known() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("recipes/zeta")).unwrap();
    std::fs::create_dir_all(dir.path().join("recipes/alpha")).unwrap();
    let shelf = shelf(dir.path()).unwrap();
    let now = now_rfc3339();
    let chose = |hearths: &[Hearth]| chosen(hearths, &shelf, UNMAPPED, Range::Week, &now);
    // No run yet: the first the realm knows by name.
    assert_eq!(chose(&hearth(dir.path())).unwrap(), "alpha");
    let mut journal = Journal::at(dir.path());
    // Two runs of beta, one of zeta and one of alpha; beta is the busiest.
    for (run_id, recipe) in [
        ("b1", "beta"),
        ("z1", "zeta"),
        ("b2", "beta"),
        ("a1", "alpha"),
    ] {
        journal.run(run_id, &json!({"bundle_name": recipe}), &[entered("work")]);
    }
    assert_eq!(chose(&hearth(dir.path())).unwrap(), "beta");
    let unclocked = chosen(&hearth(dir.path()), &shelf, UNMAPPED, Range::Week, "noon");
    assert_eq!(
        unclocked.unwrap_err().to_string(),
        "the clock read 'noon', which is not an RFC 3339 time"
    );
    let empty = tempfile::tempdir().unwrap();
    let none = chosen(&hearth(empty.path()), &[], "brokkr", Range::Week, &now);
    let none = none.unwrap_err();
    assert_eq!(
        none.downcast_ref::<NoRecipe>(),
        Some(&NoRecipe {
            realm: "brokkr".into()
        })
    );
    assert_eq!(
        none.to_string(),
        "no recipe in brokkr: none is installed and no run in the range names one"
    );
}

/// The graph of `gone`, a recipe only its runs carry: one run worked and
/// parked in review by `parked`, another still at work.
fn drawn(parked: &str) -> GraphView {
    let dir = tempfile::tempdir().unwrap();
    let mut journal = Journal::at(dir.path());
    let gone = json!({"bundle_name": "gone"});
    let mut worked = vec![entered("work")];
    worked.extend(seat("work", "resolved"));
    worked.extend([ruled("WORK-OK", "work", Some("review")), entered("review")]);
    worked.extend(seat("review", "resolved"));
    worked.push(ruled(parked, "review", None));
    journal.run("worked", &gone, &worked);
    journal.run("live", &gone, &[entered("work")]);
    let now = now_rfc3339();
    derive(&hearth(dir.path()), &unshelved(), &[], &asked("gone", &now)).unwrap()
}

#[test]
fn the_states_and_rules_are_painted_as_two_aligned_tables() {
    let mut view = drawn("REVIEW-PARK");
    // The two runs' read order is not the painter's to pin: fix it by id.
    view.live.sort_by(|a, b| a.run_id.cmp(&b.run_id));
    // The first state as a reported one reads: its cost and tokens.
    let work = &mut view.states[0];
    work.entered = 33;
    work.cost.text = "$325.28".into();
    let tokens = &mut work.tokens;
    for (cell, text) in [
        (&mut tokens.total, "1363.30M tok"),
        (&mut tokens.input, "1359.93M"),
        (&mut tokens.output, "3.38M"),
        (&mut tokens.cache_hit, "99.0%"),
    ] {
        (cell.text, cell.absent) = (text.into(), false);
    }
    assert_eq!(
        paint(&view, &Style::plain(200)),
        format!(
            "world / gone · {} → {} · 2 runs\n\
             this recipe's table was not found in world\n\
             STATE   ENTERED  MEDIAN  P90          COST                             TOKENS  CACHE\n\
             work         33      0m   0m       $325.28  Σ 1363.30M tok ↑ 1359.93M ↓ 3.38M  99.0%\n\
             review        1       —    —  not reported                                  —      —\n\
             \n\
             RULE         COUNT  FROM    TO      KIND\n\
             WORK-OK          1  work    review  forward\n\
             REVIEW-PARK      1  review  park    self\n\
             ends   0 done · 0 stop by a rule · 0 stopped by you · 2 open\n\
             ledger 0 of 0 shipped (—) · 0 excluded · 0 unclassified\n\
             live   Draw the graph · work\n\
             live   Draw the graph · review\n",
            view.from, view.to
        )
    );
}

/// The table lines `painted` holds: from under its notes to its ends.
fn table_lines(painted: &str) -> Vec<String> {
    painted
        .lines()
        .skip(2)
        .take_while(|line| !line.starts_with("ends"))
        .map(String::from)
        .collect()
}

#[test]
fn a_narrow_terminal_clamps_the_name_column_and_keeps_the_numbers_whole() {
    let tables = |view: &GraphView| table_lines(&paint(view, &Style::plain(40)));
    // 40 columns that hold every cell at one-space gaps: the gaps give way
    // and every name stays whole.
    assert_eq!(
        tables(&drawn("REVIEW-PARK"))[4..],
        [
            "RULE        COUNT FROM   TO     KIND",
            "WORK-OK         1 work   review forward",
            "REVIEW-PARK     1 review park   self",
        ]
    );
    // 40 columns that do not: each table gives its overflow up from its
    // widest text column, down to eight cells.
    let mut view = drawn("REVIEW-PARKS-THE-RUN-FOR-THE-OPERATOR");
    view.states[1].name = "review-with-a-long-name".into();
    assert_eq!(
        tables(&view),
        [
            "STATE    ENTERED MEDIAN P90         COST TOKENS CACHE",
            "work           2     0m  0m not reported      —     —",
            "review-…       1      —   — not reported      —     —",
            "",
            "RULE         COUNT FROM   TO     KIND",
            "WORK-OK          1 work   review forward",
            "REVIEW-PARK…     1 review park   self",
        ]
    );
}

#[test]
fn json_prints_the_view_model_verbatim_and_never_the_tables() {
    let view = drawn("REVIEW-PARK");
    let painted = |view: &GraphView| paint(view, &Style::plain(80));
    let verbatim = format!("{}\n", serde_json::to_string_pretty(&view).unwrap());
    assert_eq!(shown(&view, true, painted).unwrap(), verbatim);
    assert_eq!(shown(&view, false, painted).unwrap(), painted(&view));
}

#[test]
fn no_color_paints_no_escape_byte_and_colour_bolds_only_the_header_rows() {
    // A journal-authored rule id that would clear the operator's screen.
    let mut view = drawn("PARK\x1b[2J");
    // And journal text on the lines under the tables.
    view.live
        .retain(|live| live.state.as_deref() == Some("review"));
    view.live[0].label = "Draw\x1b[2J".into();
    view.live[0].state = Some("review\x1b[2J".into());
    view.drift_text = Some("drifted\x1b[2J".into());
    let plain = readout(&view, PIPED_WIDTH, &Style::plain(80));
    assert!(!plain.contains('\x1b'), "{plain:?}");
    assert!(
        plain.contains("\n  review ⊙ park  1 · PARK[2J\n"),
        "{plain:?}"
    );
    assert!(
        plain.contains("\nPARK[2J      1  review  park    self\n"),
        "{plain:?}"
    );
    assert!(
        plain.ends_with("\ndrift  drifted[2J\nends   0 done · 0 stop by a rule · 0 stopped by you · 2 open\nledger 0 of 0 shipped (—) · 0 excluded · 0 unclassified\nlive   Draw[2J · review[2J\n"),
        "{plain:?}"
    );
    let coloured = readout(
        &view,
        PIPED_WIDTH,
        &Style {
            color: true,
            width: 80,
        },
    );
    let escaped: Vec<&str> = coloured
        .lines()
        .filter(|line| line.contains('\x1b'))
        .collect();
    assert_eq!(
        escaped,
        [
            "\x1b[1mSTATE   ENTERED  MEDIAN  P90          COST  TOKENS  CACHE\x1b[0m",
            "\x1b[1mRULE     COUNT  FROM    TO      KIND\x1b[0m",
        ]
    );
}

#[test]
fn readout_sanitizes_control_and_format_characters_across_drawing_sites() {
    #[derive(Clone, Copy)]
    enum Site {
        ParkId,
        DormantId,
        ListedEndpoint,
        NarrowState,
    }

    let dir = tempfile::tempdir().unwrap();
    let machine = table(
        &["work", "mid", "review"],
        &[
            ("WORK-JUMP", "work", "complete", Some("review")),
            ("WORK-MID", "work", "blocked", Some("mid")),
            ("MID-OK", "mid", "complete", Some("review")),
            ("REVIEW-PARK", "review", "blocked", None),
            ("REVIEW-DONE", "review", "complete", Some("done")),
            ("REVIEW-STOP", "review", "broken", Some("stop")),
        ],
    );
    let steps = [
        ("work", "complete", "WORK-JUMP", Some("review")),
        ("review", "blocked", "REVIEW-PARK", None),
    ];
    let payloads = [
        ("esc", "hit\x1b[2Jend", "hit[2Jend"),
        ("newline", "hit\nend", "hitend"),
        ("tab", "hit\tend", "hitend"),
        ("bidi", "hit\u{202e}end", "hit<U+202E>end"),
    ];
    let sites = [
        (Site::ParkId, "park", 80),
        (Site::DormantId, "dormant", 80),
        (Site::ListedEndpoint, "listed", 80),
        (Site::NarrowState, "narrow", 5),
    ];

    for (site, site_name, drawing_width) in sites {
        for (kind, hostile, expected) in payloads {
            let sub = dir.path().join(format!("{site_name}-{kind}"));
            let mut view = one_run(&sub, &machine, "safe", &steps);
            let fragment = match site {
                Site::ParkId => {
                    view.rules[3].id = hostile.into();
                    format!("review ⊙ park 1 · {expected} ")
                }
                Site::DormantId => {
                    view.rules[1].id = hostile.into();
                    format!("never fired 4 of 6 {expected} ")
                }
                Site::ListedEndpoint => {
                    let from = format!("f{hostile}");
                    let next = format!("n{hostile}");
                    view.states[0].name = from.clone();
                    view.states[2].name = next.clone();
                    view.links[0].from = from.clone();
                    view.links[0].next = next.clone();
                    view.rules[0].from = from;
                    view.rules[0].next = Some(next);
                    format!("f{expected} ──ᐳ n{expected} 1 ")
                }
                Site::NarrowState => {
                    view.states[0].name = hostile.into();
                    view.links[0].from = hostile.into();
                    view.rules[0].from = hostile.into();
                    format!("{expected} 1 · 0m ")
                }
            };
            let out = readout(&view, drawing_width, &Style::plain(80));
            let split = out.find("\nworld / ").expect("drawing above header");
            let (drawing, tables) = (&out[..split], &out[split + 1..]);
            assert!(!out.contains('\x1b'), "{site_name}/{kind}: {out:?}");
            assert!(!out.contains('\u{202e}'), "{site_name}/{kind}: {out:?}");
            for line in out.lines() {
                assert!(
                    !line.chars().any(char::is_control),
                    "{site_name}/{kind} raw control in {line:?}"
                );
            }
            held(drawing, drawing_width);
            held(tables, 80);
            let read = unbroken(drawing);
            assert!(
                read.contains(&fragment),
                "{site_name}/{kind} missing {fragment:?} in {read:?}"
            );
        }
    }
}

#[test]
fn every_text_column_gives_way_before_a_row_overflows_and_every_number_stays_whole() {
    let long = "a-state-named-at-length-for-a-narrow-terminal";
    let mut view = drawn("REVIEW-PARK");
    view.states[1].name = long.into();
    view.rules[0].next = Some(format!("{long}-too"));
    view.rules[0].count = 1_234_567;
    view.rules[1].from = long.into();
    let lines = table_lines(&paint(&view, &Style::plain(60)));
    assert_eq!(
        lines,
        [
            "STATE           ENTERED MEDIAN P90         COST TOKENS CACHE",
            "work                  2     0m  0m not reported      —     —",
            "a-state-named-…       1      —   — not reported      —     —",
            "",
            "RULE          COUNT FROM            TO               KIND",
            "WORK-OK     1234567 work            a-state-named-a… forward",
            "REVIEW-PARK       1 a-state-named-… park             self",
        ]
    );
    let widest = lines.iter().map(|line| width_of(line)).max();
    assert_eq!(widest, Some(60));
}

#[test]
fn a_wide_name_is_measured_in_the_cells_the_terminal_draws() {
    let mut view = drawn("REVIEW-PARK");
    view.states[0].name = "界界界".into();
    view.states[1].name = "界".repeat(12);
    // Room for every cell: the column is the 24 cells twelve 界 draw.
    let lines = table_lines(&paint(&view, &Style::plain(200)));
    assert_eq!(
        lines[..3],
        [
            "STATE                     ENTERED  MEDIAN  P90          COST  TOKENS  CACHE",
            "界界界                          2      0m   0m  not reported       —      —",
            "界界界界界界界界界界界界        1       —    —  not reported       —      —",
        ]
    );
    // Too little: the name gives way to eight cells, its ellipsis one.
    let lines = table_lines(&paint(&view, &Style::plain(53)));
    assert_eq!(
        lines[..3],
        [
            "STATE    ENTERED MEDIAN P90         COST TOKENS CACHE",
            "界界界         2     0m  0m not reported      —     —",
            "界界界…        1      —   — not reported      —     —",
        ]
    );
}

#[test]
fn a_decomposed_accent_costs_no_cell_and_never_clamps_the_name_it_marks() {
    let mut view = drawn("REVIEW-PARK");
    // Four cells the terminal draws from eight `char`s, in the five STATE's
    // header gives the column.
    view.states[0].name = "e\u{301}".repeat(4);
    view.states[1].name = "ab".into();
    let lines = table_lines(&paint(&view, &Style::plain(200)));
    assert_eq!(
        lines[..3],
        [
            "STATE  ENTERED  MEDIAN  P90          COST  TOKENS  CACHE",
            "e\u{301}e\u{301}e\u{301}e\u{301}         2      0m   0m  not reported       —      —",
            "ab           1       —    —  not reported       —      —",
        ]
    );
}

/// What the verb prints of a run in `dir` that entered `work` under a
/// recipe gone from the shelf, on a terminal whose stdout measures
/// `stdout` columns, under `NO_COLOR` as `no_color` gives it.
fn verb_drawn(dir: &Path, no_color: Option<&str>, stdout: u16) -> String {
    let args = GraphArgs {
        recipe: Some("gone".into()),
        realm: None,
        range: Range::Week,
        realms: None,
        db: Some(dir.join("forge.db")),
        json: false,
    };
    let env = |name: &str| match name {
        "NO_COLOR" => no_color.map(OsString::from),
        _ => None,
    };
    let measure = |width| Style::measure_in(true, env, width, || Some(stdout));
    graph_with(dir, args, measure).unwrap()
}

#[test]
fn no_color_turns_off_the_colour_a_terminal_would_otherwise_take() {
    let dir = tempfile::tempdir().unwrap();
    Journal::at(dir.path()).run("live", &json!({"bundle_name": "gone"}), &[entered("work")]);
    let drawn = |no_color: Option<&str>| verb_drawn(dir.path(), no_color, 120);
    let plain = drawn(Some("1"));
    assert!(!plain.contains('\x1b'), "{plain:?}");
    let coloured = drawn(None);
    let header = "\x1b[1mSTATE  ENTERED  MEDIAN  P90          COST  TOKENS  CACHE\x1b[0m\n";
    assert!(coloured.contains(header), "{coloured:?}");
}

/// The verb sizes its tables by the stdout it writes to (#1167): with no
/// `COLUMNS`, a 40-cell stdout narrows the gaps the default 80 keeps.
#[test]
fn the_verb_sizes_its_tables_by_the_stdout_it_writes_to() {
    let dir = tempfile::tempdir().unwrap();
    Journal::at(dir.path()).run("live", &json!({"bundle_name": "gone"}), &[entered("work")]);
    let narrow = verb_drawn(dir.path(), Some("1"), 40);
    let header = "\nSTATE ENTERED MEDIAN P90         COST TOKENS CACHE\n";
    assert!(narrow.contains(header), "{narrow}");
}

// ------------------------------------------------------------- the drawing

/// A table whose rows are `states` in order, ending in `done` and beneath
/// it `stop`, ruled by `rules` of `(id, from, result, next)`; a rule with
/// no next parks.
fn table(states: &[&str], rules: &[(&str, &str, &str, Option<&str>)]) -> Machine {
    let rules: Vec<Value> = (rules.iter())
        .map(|(id, from, result, next)| {
            let mut rule = json!({"id": id, "from": from, "result": result, "reason": id});
            match next {
                Some(next) => rule["next"] = json!(next),
                None => rule["park"] = json!(true),
            }
            rule
        })
        .collect();
    let mut phases: Vec<&str> = states.to_vec();
    phases.extend(["done", "stop"]);
    Machine::from_table(&json!({
        "schema": brokkr_core::policy::TABLE_SCHEMA_V2,
        "phases": phases,
        "initial": states[0],
        "terminal": ["done", "stop"],
        "rules": rules,
    }))
    .unwrap()
}

/// The reforge loop's table: implement, review and ship, review sending
/// the work back, holding it, or stopping it, and ship retrying itself.
fn reforging() -> Machine {
    table(
        &["implement", "review", "ship"],
        &[
            ("IMPL-OK", "implement", "complete", Some("review")),
            ("REVIEW-CLEAN", "review", "clean", Some("ship")),
            ("REVIEW-REFORGE", "review", "residual", Some("implement")),
            ("REVIEW-HOLD", "review", "hold", None),
            ("REVIEW-STOP", "review", "blocked", Some("stop")),
            ("SHIP-RETRY", "ship", "retry", Some("ship")),
            ("SHIP-OK", "ship", "complete", Some("done")),
        ],
    )
}

/// One step of a run: the state it is in, its seat's result, and the rule
/// that moves it on, or parks it when there is no next.
type Step<'a> = (&'a str, &'a str, &'a str, Option<&'a str>);

/// The events of a run through `steps`: it enters each state, its seat
/// says the result, and the rule moves it.
fn walked(steps: &[Step]) -> Vec<(EventType, Value)> {
    let mut events = vec![entered(steps[0].0)];
    for (state, result, rule, next) in steps {
        events.extend(seat(state, result));
        events.push(ruled(rule, state, *next));
        events.extend(next.map(entered));
    }
    events
}

/// `recipe`'s graph over the journal in `dir`, drawn from `machine`.
fn view_of(dir: &Path, machine: &Machine, recipe: &str) -> GraphView {
    let manifest = json!({"bundle_name": recipe});
    let now = now_rfc3339();
    let view = read_hearths(&hearth(dir), |grouped| {
        brokkr_view::graph(&GraphQuery {
            hearths: grouped,
            recipe,
            realm: UNMAPPED,
            table: GraphResolution::Compiled(GraphTable {
                machine,
                manifest: &manifest,
            }),
            shelved: &[],
            does_not_compile: &[],
            range: Range::Day,
            now: &now,
        })
    });
    view.unwrap()
}

/// The reforge table's journal: one run reforged twice and shipped on a
/// retry, one reforged once and shipped.
fn reforged(dir: &Path) -> GraphView {
    let manifest = json!({"bundle_name": "reforge"});
    let reforge = ("review", "residual", "REVIEW-REFORGE", Some("implement"));
    let implement = ("implement", "complete", "IMPL-OK", Some("review"));
    let clean = ("review", "clean", "REVIEW-CLEAN", Some("ship"));
    let ship = ("ship", "complete", "SHIP-OK", Some("done"));
    let retry = ("ship", "retry", "SHIP-RETRY", Some("ship"));
    let mut journal = Journal::at(dir);
    let mut twice = walked(&[
        implement, reforge, implement, reforge, implement, clean, retry, ship,
    ]);
    twice.push((EventType::RunCompleted, json!({})));
    journal.run("twice", &manifest, &twice);
    let mut once = walked(&[implement, reforge, implement, clean, ship]);
    once.push((EventType::RunCompleted, json!({})));
    journal.run("once", &manifest, &once);
    view_of(dir, &reforging(), "reforge")
}

#[test]
fn a_linear_recipe_is_drawn_on_one_rail_with_each_rules_runs_above_its_arrow() {
    let dir = tempfile::tempdir().unwrap();
    let machine = table(
        &["plan", "build", "ship"],
        &[
            ("PLAN-OK", "plan", "complete", Some("build")),
            ("BUILD-OK", "build", "complete", Some("ship")),
            ("BUILD-FAIL", "build", "fail", Some("stop")),
            ("SHIP-OK", "ship", "complete", Some("done")),
        ],
    );
    let manifest = json!({"bundle_name": "linear"});
    let mut journal = Journal::at(dir.path());
    for run_id in ["first", "second"] {
        let mut events = walked(&[
            ("plan", "complete", "PLAN-OK", Some("build")),
            ("build", "complete", "BUILD-OK", Some("ship")),
            ("ship", "complete", "SHIP-OK", Some("done")),
        ]);
        events.push((EventType::RunCompleted, json!({})));
        journal.run(run_id, &manifest, &events);
    }
    let view = view_of(dir.path(), &machine, "linear");
    let drawing = rail_drawn(&view, PIPED_WIDTH);
    insta::assert_snapshot!("graph_linear", drawing);
    // The drawing comes first, and main's tables and lines follow it unchanged.
    let plain = Style::plain(80);
    let full = readout(&view, PIPED_WIDTH, &plain);
    assert_eq!(
        full.strip_prefix(&drawing),
        Some(paint(&view, &plain).as_str())
    );
}

/// `view` drawn at `width`, every line of it held within `width`, and
/// every link the range took either drawn by a rail or listed under it
/// with its count, never both and never neither: none is lost.
fn rail_drawn(view: &GraphView, width: usize) -> String {
    let (drawing, drawn) = drawn_links(view, width);
    held(&drawing, width);
    let read = unbroken(&drawing);
    let taken = (view.links.iter().enumerate()).filter(|(_, link)| link.count > 0);
    for (at, link) in taken {
        let (from, next, count) = (&link.from, &link.next, link.count);
        let listed = match link.kind {
            RuleKind::Back => format!(" {next} ᐸ── {from} ×{count} "),
            RuleKind::Terminal => format!(" {from} ──ᐳ ⊗ {next} {count} "),
            RuleKind::Forward | RuleKind::SelfLoop => format!(" {from} ──ᐳ {next} {count} "),
        };
        assert_ne!(
            drawn.contains(&at),
            read.contains(&listed),
            "{listed}\n{drawing}"
        );
    }
    drawing
}

/// Every line of `drawing` within `width` in display columns, as the
/// drawing measures them: a double-width glyph counts two.
fn held(drawing: &str, width: usize) {
    for line in drawing.lines() {
        assert!(width_of(line) <= width, "{width}: {line}\n{drawing}");
    }
}

/// `drawing`'s lines read as one: a word continued `…` to `…` joined, and
/// every run of blanks one blank.
fn unbroken(drawing: &str) -> String {
    let mut read = String::new();
    for line in drawing.lines() {
        let line = line.trim_start();
        match (read.strip_suffix('…'), line.strip_prefix('…')) {
            (Some(kept), Some(rest)) => read = format!("{kept}{rest}"),
            _ => read = format!("{read} {line}"),
        }
    }
    read.split_whitespace().collect::<Vec<_>>().join(" ") + " "
}

/// `recipe`'s graph over one run through `steps` to completion, planted in
/// `dir` and drawn from `machine`.
fn one_run(dir: &Path, machine: &Machine, recipe: &str, steps: &[Step]) -> GraphView {
    let mut events = walked(steps);
    events.push((EventType::RunCompleted, json!({})));
    Journal::at(dir).run(recipe, &json!({"bundle_name": recipe}), &events);
    view_of(dir, machine, recipe)
}

/// The back links `view` took, each drawn as a return arc at `width`.
fn arcs_drawn(view: &GraphView, width: usize) {
    let (drawing, drawn) = drawn_links(view, width);
    for (at, link) in view.links.iter().enumerate() {
        if link.kind == RuleKind::Back && link.count > 0 {
            assert!(drawn.contains(&at), "{link:?}\n{drawing}");
        }
    }
}

#[test]
fn a_reforge_loop_taken_more_than_once_is_a_return_arc_with_its_count() {
    let dir = tempfile::tempdir().unwrap();
    let view = reforged(dir.path());
    insta::assert_snapshot!("graph_reforged", rail_drawn(&view, PIPED_WIDTH));
}

/// The row `a` to `d` over one run that `c` sends back to `c_back` once
/// and `d` to `d_back` once, each walked forward again from there.
fn sent_back(dir: &Path, c_back: &'static str, d_back: &'static str) -> GraphView {
    let machine = table(
        &["a", "b", "c", "d"],
        &[
            ("A-OK", "a", "complete", Some("b")),
            ("B-OK", "b", "complete", Some("c")),
            ("C-OK", "c", "complete", Some("d")),
            ("C-BACK", "c", "residual", Some(c_back)),
            ("D-BACK", "d", "residual", Some(d_back)),
            ("D-OK", "d", "complete", Some("done")),
            ("D-STOP", "d", "blocked", Some("stop")),
        ],
    );
    let on: [Step; 3] = [
        ("a", "complete", "A-OK", Some("b")),
        ("b", "complete", "B-OK", Some("c")),
        ("c", "complete", "C-OK", Some("d")),
    ];
    let back = |at: &str| (on.iter()).position(|step| step.0 == at).unwrap();
    let mut steps = on[..2].to_vec();
    steps.push(("c", "residual", "C-BACK", Some(c_back)));
    steps.extend(&on[back(c_back)..]);
    steps.push(("d", "residual", "D-BACK", Some(d_back)));
    steps.extend(&on[back(d_back)..]);
    steps.push(("d", "complete", "D-OK", Some("done")));
    one_run(dir, &machine, "sent", &steps)
}

#[test]
fn a_return_arc_nested_in_another_rides_a_row_of_its_own_with_its_count() {
    let dir = tempfile::tempdir().unwrap();
    let view = sent_back(dir.path(), "b", "a");
    // b ᐸ c rides the arc row, and a ᐸ d, whose span holds it, the row
    // under it, rising past it to its states: both arcs, both counts.
    let drawing = rail_drawn(&view, PIPED_WIDTH);
    insta::assert_snapshot!("graph_nested", drawing);
    arcs_drawn(&view, PIPED_WIDTH);
    assert_eq!(drawing.matches(" ×1 ").count(), 2, "{drawing}");
}

/// The delivery recipe's shape: implement, verify, review and ship, verify
/// sending the work back three times and review once, both to implement.
fn delivered(dir: &Path) -> GraphView {
    let states = ["implement", "verify", "review", "ship"];
    let machine = table(
        &states,
        &[
            ("IMPL-OK", "implement", "complete", Some("verify")),
            ("VERIFY-OK", "verify", "pass", Some("review")),
            ("VERIFY-FAIL", "verify", "fail", Some("implement")),
            ("REVIEW-CLEAN", "review", "clean", Some("ship")),
            ("REVIEW-REFORGE", "review", "residual", Some("implement")),
            ("REVIEW-STOP", "review", "blocked", Some("stop")),
            ("SHIP-OK", "ship", "complete", Some("done")),
        ],
    );
    let implement = ("implement", "complete", "IMPL-OK", Some("verify"));
    let pass = ("verify", "pass", "VERIFY-OK", Some("review"));
    let fail = ("verify", "fail", "VERIFY-FAIL", Some("implement"));
    let reforge = ("review", "residual", "REVIEW-REFORGE", Some("implement"));
    let clean = ("review", "clean", "REVIEW-CLEAN", Some("ship"));
    let ship = ("ship", "complete", "SHIP-OK", Some("done"));
    let manifest = json!({"bundle_name": "delivery"});
    let mut journal = Journal::at(dir);
    let runs = [
        vec![implement, fail, implement, pass, reforge, implement, pass],
        vec![implement, fail, implement, fail, implement, pass],
    ];
    for (index, mut steps) in runs.into_iter().enumerate() {
        steps.extend([clean, ship]);
        let mut events = walked(&steps);
        events.push((EventType::RunCompleted, json!({})));
        journal.run(&format!("run-{index}"), &manifest, &events);
    }
    view_of(dir, &machine, "delivery")
}

#[test]
fn the_delivery_shape_draws_its_two_reforges_as_nested_return_arcs() {
    let dir = tempfile::tempdir().unwrap();
    let view = delivered(dir.path());
    let drawing = rail_drawn(&view, PIPED_WIDTH);
    insta::assert_snapshot!("graph_delivery", drawing);
    arcs_drawn(&view, PIPED_WIDTH);
    // verify ᐸ implement ×3 rides the arc row, review's ×1 the row under.
    let rows: Vec<&str> = drawing.lines().filter(|line| line.contains('ᐸ')).collect();
    assert_eq!(rows.len(), 2, "{drawing}");
    assert!(
        rows[0].contains(" ×3 ") && rows[1].contains(" ×1 "),
        "{drawing}"
    );
}

#[test]
fn a_self_loops_count_and_a_forward_links_count_never_share_a_column() {
    let dir = tempfile::tempdir().unwrap();
    let machine = table(
        &["a", "b"],
        &[
            ("A-AGAIN", "a", "retry", Some("a")),
            ("A-OK", "a", "complete", Some("b")),
            ("B-OK", "b", "complete", Some("done")),
            ("B-STOP", "b", "blocked", Some("stop")),
        ],
    );
    let mut events = walked(&[
        ("a", "retry", "A-AGAIN", Some("a")),
        ("a", "complete", "A-OK", Some("b")),
        ("b", "complete", "B-OK", Some("done")),
    ]);
    events.push((EventType::RunCompleted, json!({})));
    Journal::at(dir.path()).run("loud", &json!({"bundle_name": "loud"}), &events);
    let mut view = view_of(dir.path(), &machine, "loud");
    // Review 2's case: entered `1 · 0m`, ten thousand runs to itself and
    // ten thousand on: the two counts would share a column on one row.
    let leaving = |view: &mut GraphView, count| {
        for link in view.links.iter_mut().filter(|link| link.from == "a") {
            link.count = count;
        }
    };
    leaving(&mut view, 10_000);
    let drawing = rail_drawn(&view, PIPED_WIDTH);
    insta::assert_snapshot!("graph_counts_apart", drawing);
    let words: Vec<&str> = drawing.split_whitespace().collect();
    assert!(
        words.contains(&"↻10000") && words.contains(&"10000"),
        "{drawing}"
    );
    // Where the count is wider than the room before its arrow, the link
    // is listed whole.
    leaving(&mut view, 1_000_000_000_000);
    let drawing = rail_drawn(&view, 24);
    assert!(drawing.contains("  a ──ᐳ b  1000000000000\n"), "{drawing}");
    // And where a self-loop's count is wider than the room left on its rail,
    // it is listed whole under the rails too.
    let narrow = rail_drawn(&view, 14);
    assert!(
        unbroken(&narrow).contains(" a ──ᐳ a 1000000000000 "),
        "{narrow}"
    );
}

#[test]
fn a_parked_run_is_live_on_its_state_and_a_stopped_one_takes_the_road_down_to_stop() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = json!({"bundle_name": "reforge"});
    let implement = ("implement", "complete", "IMPL-OK", Some("review"));
    let mut journal = Journal::at(dir.path());
    let held = walked(&[implement, ("review", "hold", "REVIEW-HOLD", None)]);
    journal.run("held", &manifest, &held);
    let blocked = ("review", "blocked", "REVIEW-STOP", Some("stop"));
    let mut stopped = walked(&[implement, blocked]);
    stopped.push((EventType::RunStopped, json!({})));
    journal.run("stopped", &manifest, &stopped);
    let view = view_of(dir.path(), &reforging(), "reforge");
    let drawing = rail_drawn(&view, PIPED_WIDTH);
    insta::assert_snapshot!("graph_parked", drawing);
    assert!(drawing.contains("╰─ 1 ─ᐳ ⊗ stop"), "{drawing}");
    // At 12 columns the road has no room for its head and a letter past
    // its state: the rule is listed whole instead (`drawn` checks it).
    let narrow = rail_drawn(&view, 12);
    assert!(!narrow.contains("╰─ 1 ─ᐳ"), "{narrow}");
}

#[test]
fn a_road_down_rides_under_return_arcs_and_disjoint_arcs_share_one_row() {
    let dir = tempfile::tempdir().unwrap();
    let mut view = returned(
        dir.path(),
        &["a", "b", "c", "d", "e", "f"],
        &[(2, 0), (4, 3)],
    );
    let stop = (view.links.iter_mut())
        .find(|link| link.from == "f" && link.next == "stop")
        .expect("f -> stop link");
    stop.count = 1;
    let drawing = rail_drawn(&view, PIPED_WIDTH);
    arcs_drawn(&view, PIPED_WIDTH);
    let lines: Vec<&str> = drawing.lines().collect();
    // Narrower `e -> d` is dealt first and wider disjoint `c -> a` sits left
    // of it on the same arc row; `f -> stop` is disjoint from both yet rides
    // on the row below them because roads down sit under every return arc.
    let return_row = lines
        .iter()
        .position(|line| line.matches("×1").count() == 2)
        .expect("both disjoint return arcs share one row");
    let down_row = lines
        .iter()
        .position(|line| line.contains("╰─ 1 ─ᐳ ⊗ stop"))
        .expect("road down to stop drawn");
    assert_eq!(down_row, return_row + 1, "{drawing}");
}

#[test]
fn two_return_arcs_that_cross_ride_two_rows_one_passing_through_the_other() {
    let dir = tempfile::tempdir().unwrap();
    // a ᐸ c and b ᐸ d: each holds one end of the other.
    let view = sent_back(dir.path(), "a", "b");
    let drawing = rail_drawn(&view, PIPED_WIDTH);
    insta::assert_snapshot!("graph_crossed", drawing);
    arcs_drawn(&view, PIPED_WIDTH);
    assert!(drawing.contains('┼'), "{drawing}");
}

#[test]
fn arcs_a_fold_cuts_keep_one_row_each_across_it_so_nested_and_crossed_read_apart() {
    let dir = tempfile::tempdir().unwrap();
    let (nested, crossed) = (dir.path().join("nested"), dir.path().join("crossed"));
    // At 30 columns a and b stand on the first rail, c and d on the next:
    // c ᐸ b and d ᐸ a nest across the fold, a ᐸ c and b ᐸ d cross it.
    let nested = rail_drawn(&sent_back(&nested, "b", "a"), 30);
    let crossed = rail_drawn(&sent_back(&crossed, "a", "b"), 30);
    assert_ne!(nested, crossed);
    // Each link lands on the first rail on the row its departing half
    // rides on the next: the rows under the names pair the states it joins.
    for (drawing, pairs) in [
        (&nested, [('a', 'd'), ('b', 'c')]),
        (&crossed, [('a', 'c'), ('b', 'd')]),
    ] {
        let lines: Vec<&str> = drawing.lines().collect();
        let row = |name: char, corner: char| {
            let named = |line: &&str| line.split_whitespace().any(|word| word == name.to_string());
            let names = lines.iter().position(named).unwrap();
            let column = lines[names].chars().position(|glyph| glyph == name);
            (1..lines.len() - names)
                .find(|below| lines[names + below].chars().nth(column.unwrap()) == Some(corner))
        };
        for (to, from) in pairs {
            assert_eq!(row(to, '╰'), row(from, '╯'), "{to} ᐸ {from}\n{drawing}");
            assert!(row(to, '╰').is_some(), "{drawing}");
        }
    }
    insta::assert_snapshot!("graph_nested_30", nested);
    insta::assert_snapshot!("graph_crossed_30", crossed);
}

/// The row `states` over one run that walks it and is sent back once by
/// each of `backs`, `(from, to)` by place in the row and in the order
/// walked, then walks on to `done`.
fn returned(dir: &Path, states: &[&str], backs: &[(usize, usize)]) -> GraphView {
    let ids: Vec<[String; 2]> = (states.iter())
        .map(|state| [format!("{state}-OK"), format!("{state}-BACK")].map(|id| id.to_uppercase()))
        .collect();
    let last = states.len() - 1;
    let next = |at: usize| states.get(at + 1).copied().unwrap_or("done");
    let on = |at: usize| (states[at], "complete", ids[at][0].as_str(), Some(next(at)));
    fn ruled((state, result, id, next): Step<'_>) -> (&str, &str, &str, Option<&str>) {
        (id, state, result, next)
    }
    let mut rules: Vec<_> = (0..=last).map(on).map(ruled).collect();
    rules.push(("STOP", states[last], "blocked", Some("stop")));
    let mut steps: Vec<Step> = Vec::new();
    let mut at = 0;
    for (from, to) in backs {
        let back = (
            states[*from],
            "residual",
            ids[*from][1].as_str(),
            Some(states[*to]),
        );
        rules.push(ruled(back));
        steps.extend((at..*from).map(on));
        steps.push(back);
        at = *to;
    }
    steps.extend((at..=last).map(on));
    one_run(dir, &table(states, &rules), "returned", &steps)
}

/// Each fold of `drawing` (its rails each have a `⏺`, every state having
/// been entered) leaves its rail by the same arc rows, counted from the
/// rail, as the next rail is entered by: a link's `›` and its `‹` stand
/// on one row. The rows that pass the fold, in their order.
fn lanes_kept(drawing: &str) -> Vec<Vec<usize>> {
    let lines: Vec<&str> = drawing.lines().collect();
    let mut rails: Vec<usize> = (0..lines.len())
        .filter(|at| lines[*at].contains('⏺'))
        .collect();
    rails.push(lines.len());
    let rows = |rail: usize, end: usize, mark: fn(&str) -> bool| -> Vec<usize> {
        (rail + 1..end)
            .filter(|at| mark(lines[*at]))
            .map(|at| at - rail)
            .collect()
    };
    let mut passed = Vec::new();
    for rail in rails.windows(3) {
        let leaving = rows(rail[0], rail[1], |line| line.ends_with('›'));
        let entering = rows(rail[1], rail[2], |line| line.starts_with('‹'));
        assert_eq!(
            leaving, entering,
            "the fold under line {}\n{drawing}",
            rail[0]
        );
        passed.push(leaving);
    }
    passed
}

#[test]
fn a_link_passing_under_a_rail_keeps_its_row_where_a_shallower_one_has_ended() {
    let dir = tempfile::tempdir().unwrap();
    let kept = |name: &str, states: &[&str], links: &[(usize, usize)], width| {
        let view = returned(&dir.path().join(name), states, links);
        let drawing = rail_drawn(&view, width);
        (lanes_kept(&drawing), drawing, view)
    };
    let five_lanes = [vec![2, 3], vec![2, 3], vec![3], vec![3], vec![]];
    // Review 2's C1, correctness's shape: at 12 columns one state to a
    // rail, c ᐸ a ends on c's rail and e ᐸ a passes under d's on its own.
    let (lanes, drawing, view) = kept("five", &["a", "b", "c", "d", "e"], &[(2, 0), (4, 0)], 12);
    arcs_drawn(&view, 12);
    assert_eq!(lanes, five_lanes, "{drawing}");
    // Adversarial's: at 30 columns two states to a rail, c ᐸ b and j ᐸ g
    // ride the first lane, h ᐸ a the second, alone under e and f's rail.
    let states = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
    let (lanes, drawing, view) = kept("ten", &states, &[(2, 1), (7, 0), (9, 6)], 30);
    arcs_drawn(&view, 30);
    assert_eq!(
        lanes,
        [vec![2, 3], vec![3], vec![3], vec![2], vec![]],
        "{drawing}"
    );
    // A state whose name paints blank, narrow or wide, keeps its name row
    // under a rail a link passes, so e ᐸ a holds its row there too.
    for (at, blank) in [" ", "\u{2003}"].into_iter().enumerate() {
        let shape = format!("blank{at}");
        let (lanes, drawing, _) = kept(&shape, &["a", "b", "c", blank, "e"], &[(2, 0), (4, 0)], 12);
        assert_eq!(lanes, five_lanes, "{drawing}");
    }
}

#[test]
fn a_range_with_no_runs_draws_the_table_with_no_traffic() {
    let dir = tempfile::tempdir().unwrap();
    Journal::at(dir.path());
    let view = view_of(dir.path(), &reforging(), "reforge");
    assert_eq!(view.runs, 0);
    insta::assert_snapshot!("graph_no_runs", rail_drawn(&view, PIPED_WIDTH));
}

#[test]
fn at_80_columns_a_wide_recipe_folds_whole_states_and_draws_its_arcs_across_the_fold() {
    let dir = tempfile::tempdir().unwrap();
    let states = [
        "specification-intake",
        "implementation-planning",
        "implementation",
        "verification-and-review",
        "release-shipping",
    ];
    let rule = |id, at: usize, result, next: usize| (id, states[at], result, Some(states[next]));
    let machine = table(
        &states,
        &[
            rule("INTAKE-COMPLETE", 0, "complete", 1),
            rule("PLANNING-COMPLETE", 1, "complete", 2),
            rule("IMPLEMENTATION-COMPLETE", 2, "complete", 3),
            rule("REVIEW-CLEAN", 3, "clean", 4),
            rule("REVIEW-RESIDUAL", 3, "residual", 2),
            rule("REVIEW-RESPECIFY", 3, "unclear", 0),
            ("REVIEW-BLOCKED", states[3], "blocked", Some("stop")),
            ("PLANNING-ABANDONED", states[1], "abandoned", Some("stop")),
            ("RELEASE-SHIPPED", states[4], "complete", Some("done")),
            ("RELEASE-WITHDRAWN", states[4], "withdrawn", Some("stop")),
        ],
    );
    let step =
        |at: usize, result, rule, next: usize| (states[at], result, rule, Some(states[next]));
    let steps = [
        step(0, "complete", "INTAKE-COMPLETE", 1),
        step(1, "complete", "PLANNING-COMPLETE", 2),
        step(2, "complete", "IMPLEMENTATION-COMPLETE", 3),
        step(3, "residual", "REVIEW-RESIDUAL", 2),
        step(2, "complete", "IMPLEMENTATION-COMPLETE", 3),
        step(3, "unclear", "REVIEW-RESPECIFY", 0),
        step(0, "complete", "INTAKE-COMPLETE", 1),
        step(1, "complete", "PLANNING-COMPLETE", 2),
        step(2, "complete", "IMPLEMENTATION-COMPLETE", 3),
        step(3, "clean", "REVIEW-CLEAN", 4),
        (states[4], "complete", "RELEASE-SHIPPED", Some("done")),
    ];
    let view = one_run(dir.path(), &machine, "wide", &steps);
    let drawing = rail_drawn(&view, 80);
    insta::assert_snapshot!("graph_wide_80", drawing);
    // No label is cut: every state's whole name is drawn, and nothing is
    // clamped.
    for state in states {
        assert!(drawing.contains(state), "{state}\n{drawing}");
    }
    assert!(!drawing.contains('…'), "{drawing}");
    // Both back links leave the second rail for the first: each is drawn
    // as its landing half out to `›` and its departing half in from `‹`.
    arcs_drawn(&view, 80);
    let lines = || drawing.lines().filter(|line| !line.contains('⏺'));
    let landing = lines().filter(|line| line.contains('ᐸ') && line.ends_with('›'));
    let leaving = lines().filter(|line| line.starts_with('‹'));
    assert_eq!((landing.count(), leaving.count()), (2, 2), "{drawing}");
}

#[test]
fn at_80_columns_a_long_link_across_the_fold_wraps_and_a_long_id_continues() {
    let dir = tempfile::tempdir().unwrap();
    let (first, second) = (
        "the-specification-intake-and-its-triage",
        "the-implementation-planning-and-staffing",
    );
    // The longest id a table admits: 64 columns.
    let long = "A-RULE-WHOSE-ID-RUNS-AS-WIDE-AS-THE-TABLE-ADMITS-AND-STILL-HOLDS";
    let machine = table(
        &[first, second],
        &[
            ("INTAKE-OK", first, "complete", Some(second)),
            ("PLANNING-OK", second, "complete", Some("done")),
            (long, second, "abandoned", Some("stop")),
        ],
    );
    let mut events = walked(&[
        (first, "complete", "INTAKE-OK", Some(second)),
        (second, "complete", "PLANNING-OK", Some("done")),
    ]);
    events.push((EventType::RunCompleted, json!({})));
    Journal::at(dir.path()).run("long", &json!({"bundle_name": "long"}), &events);
    let view = view_of(dir.path(), &machine, "long");
    let drawing = rail_drawn(&view, 80);
    insta::assert_snapshot!("graph_long_80", drawing);
    // The link the fold split runs out to `›` and in from `‹`.
    assert!(drawing.contains("‹──────────────────ᐳ⏺"), "{drawing}");
    // At the narrowest width the id is wider than a line: it is continued,
    // `…` to `…`, and reads whole with its breaks taken out.
    let narrowest = rail_drawn(&view, 40);
    assert!(!narrowest.contains(long), "{narrowest}");
    assert!(
        narrowest.replace("…\n   …", "").contains(long),
        "{narrowest}"
    );
}

/// A journal holding a one-state recipe (`reforge`) and a seven-state recipe
/// (`wide`) whose single rail is 82 columns wide — fitting 100 columns on one
/// rail and folding onto two at 80.
fn width_fixture(dir: &Path) {
    let mut journal = Journal::at(dir);
    journal.run(
        "live",
        &json!({"bundle_name": "reforge"}),
        &[entered("implement")],
    );
    let wide = walked(&[
        ("intake", "resolved", "STEP-1", Some("triage")),
        ("triage", "resolved", "STEP-2", Some("design")),
        ("design", "resolved", "STEP-3", Some("implement")),
        ("implement", "resolved", "STEP-4", Some("review")),
        ("review", "resolved", "STEP-5", Some("verify")),
        ("verify", "resolved", "STEP-6", Some("ship")),
    ]);
    journal.run("wide-run", &json!({"bundle_name": "wide"}), &wide);
}

#[test]
fn the_terminals_width_is_the_drawings_and_a_pipe_draws_at_the_stated_width() {
    let measure = |tty: bool, columns: Option<&str>, stdout: Option<u16>| {
        let env = |name: &str| match name {
            "COLUMNS" => columns.map(OsString::from),
            _ => None,
        };
        let measured = Style::measure_in(tty, env, Width::Stdout, || stdout);
        (measured.found.unwrap_or(PIPED_WIDTH), measured.style.width)
    };
    assert_eq!(measure(true, None, Some(80)), (80, 80));
    // Unreadable size, 0-column pty, or pipe: drawing takes PIPED_WIDTH (100),
    // tables keep Width::Stdout's default (80).
    assert_eq!(measure(true, None, None), (PIPED_WIDTH, 80));
    assert_eq!(measure(true, None, Some(0)), (PIPED_WIDTH, 80));
    assert_eq!(measure(false, None, Some(80)), (PIPED_WIDTH, 80));
    // A known positive width is fitted by the drawing however narrow, while
    // the tables keep their 20-column floor.
    let narrow = [39, 12, 1].map(|columns| measure(true, None, Some(columns)));
    assert_eq!(narrow, [(39, 39), (12, 20), (1, 20)]);
    // COLUMNS wins for both parts (capped at the style ceiling); invalid or
    // zero COLUMNS falls through to stdout.
    assert_eq!(measure(false, Some("12"), None), (12, 20));
    assert_eq!(measure(true, Some("100000"), Some(60)), (1000, 1000));
    assert_eq!(measure(true, Some("0"), Some(39)), (39, 39));
    // Width::Columns leaves `found` unset.
    let cols_only = Style::measure_in(true, |_| None, Width::Columns, || Some(60));
    assert_eq!((cols_only.found, cols_only.style.width), (None, 80));

    // End-to-end through `graph_with`: a narrow 12-column stdout fits the
    // drawing to 12 while keeping the tables at their 20-column floor, and a
    // piped stdout draws at 100 above 80-column tables.
    let dir = tempfile::tempdir().unwrap();
    width_fixture(dir.path());
    let args = |recipe: &str| GraphArgs {
        recipe: Some(recipe.into()),
        realm: None,
        range: Range::Week,
        realms: None,
        db: Some(dir.path().join("forge.db")),
        json: false,
    };
    let no_color = |name: &str| (name == "NO_COLOR").then(|| OsString::from("1"));
    let narrow_out = graph_with(dir.path(), args("reforge"), |w| {
        Style::measure_in(true, no_color, w, || Some(12))
    })
    .unwrap();
    let (drawing_part, tables_part) = narrow_out
        .split_once("\nworld / reforge")
        .expect("drawing above header");
    held(drawing_part, 12);
    assert!(
        tables_part.contains("RULE COUNT FROM TO KIND\n"),
        "{tables_part}"
    );
    let piped_out = graph_with(dir.path(), args("wide"), |w| {
        Style::measure_in(false, no_color, w, || Some(40))
    })
    .unwrap();
    let (piped_drawing, piped_tables) = piped_out
        .split_once("\nworld / wide")
        .expect("piped drawing above header");
    // Seven states fit on one rail at 100 columns (widest line 82 cols),
    // whereas an 80-column fallback would fold them onto two rails with `›`/`‹`.
    assert_eq!(
        piped_drawing,
        "             1           1           1           1           1           1\n\
         \x20  ⏺ 1 · 0m───ᐳ⏺ 1 · 0m───ᐳ⏺ 1 · 0m───ᐳ⏺ 1 · 0m───ᐳ⏺ 1 · 0m───ᐳ⏺ 1 · 0m───ᐳ∙ 1 · —\n\
         \x20  intake      triage      design     implement    review      verify       ship\n\
         never fired 0 of 6\n\
         nodes: runs entered · median stay · ∙ a live run · · never entered\n\
         arrows: runs moved · ↻ to itself · ×n back · none where no run moved\n\
         ⊗ a terminal · ╰─ n ─ᐳ ⊗ the road down to one beneath the row\n\
         › ‹ a rail the next continues, with its arrows and arcs\n"
    );
    assert!(
        piped_tables.contains("implement        1"),
        "{piped_tables}"
    );
    let columns_30 = |name: &str| match name {
        "NO_COLOR" => Some(OsString::from("1")),
        "COLUMNS" => Some(OsString::from("30")),
        _ => None,
    };
    let col_out = graph_with(dir.path(), args("reforge"), |w| {
        Style::measure_in(false, columns_30, w, || None)
    })
    .unwrap();
    let (col_drawing, col_tables) = col_out
        .split_once("\nworld / reforge")
        .expect("COLUMNS=30 drawing above header");
    held(col_drawing, 30);
    assert!(
        col_tables.contains("RULE  COUNT  FROM  TO  KIND\n") && col_tables.contains("impleme…"),
        "{col_tables}"
    );
}

#[test]
fn a_narrow_terminal_is_fitted_one_state_to_a_rail_with_every_arc_still_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let (delivery, reforge) = (dir.path().join("delivery"), dir.path().join("reforge"));
    let views = [delivered(&delivery), reforged(&reforge)];
    for width in [39, 24, 12] {
        for view in &views {
            // `rail_drawn` holds every line, the legend's too, within the width.
            rail_drawn(view, width);
            arcs_drawn(view, width);
        }
    }
    insta::assert_snapshot!("graph_delivery_24", rail_drawn(&views[0], 24));
    insta::assert_snapshot!("graph_delivery_12", rail_drawn(&views[0], 12));
    // Under the twelve columns a node and a clamped label need, the states
    // are written as lines, held to the width like the lines under them.
    Journal::at(&dir.path().join("none"));
    let none = view_of(&dir.path().join("none"), &reforging(), "reforge");
    insta::assert_snapshot!("graph_no_runs_8", rail_drawn(&none, 8));
    // Down to one column, the indents yield and no line passes the width;
    // from the three a continued piece needs, every taken link still reads
    // whole.
    for width in 1..=12 {
        for view in views.iter().chain([&none]) {
            held(&recipe_graph(view, width), width);
            if width >= 3 {
                rail_drawn(view, width);
            }
        }
    }
    insta::assert_snapshot!("graph_reforged_3", rail_drawn(&views[1], 3));
}

#[test]
fn a_state_named_wider_than_the_terminal_is_clamped_on_its_rail() {
    let dir = tempfile::tempdir().unwrap();
    let wide = "a-state-whose-name-runs-wider-than-the-terminal";
    let machine = table(
        &[wide, "ship"],
        &[
            ("WIDE-OK", wide, "complete", Some("ship")),
            ("WIDE-AGAIN", "ship", "residual", Some(wide)),
            ("SHIP-OK", "ship", "complete", Some("done")),
            ("SHIP-STOP", "ship", "blocked", Some("stop")),
        ],
    );
    let steps = [
        (wide, "complete", "WIDE-OK", Some("ship")),
        ("ship", "residual", "WIDE-AGAIN", Some(wide)),
        (wide, "complete", "WIDE-OK", Some("ship")),
        ("ship", "complete", "SHIP-OK", Some("done")),
    ];
    let view = one_run(dir.path(), &machine, "named", &steps);
    let drawing = rail_drawn(&view, 30);
    insta::assert_snapshot!("graph_name_wider_30", drawing);
    arcs_drawn(&view, 30);
    assert!(drawing.contains("a-state-whose-name-runs…"), "{drawing}");
}

#[test]
fn a_state_named_in_double_width_glyphs_is_held_to_the_width_in_display_columns() {
    let dir = tempfile::tempdir().unwrap();
    let wide = "界界界";
    let view = returned(dir.path(), &[wide, "ship"], &[(1, 0)]);
    // Review 2's C2: a piece took its first glyph whatever its room, so
    // `界` drew 3 columns at 2, 4 at 3 and 5 at 4.
    for width in 1..=12 {
        held(&recipe_graph(&view, width), width);
    }
    // From the four columns a glyph and both its marks need, every taken
    // link reads whole; at one column a glyph is written as `…`.
    for width in 4..=6 {
        rail_drawn(&view, width);
    }
    let narrowest = recipe_graph(&view, 1);
    assert!(!narrowest.contains('界'), "{narrowest}");
    assert!(narrowest.starts_with("…\n…\n…\n"), "{narrowest}");
}

#[test]
fn a_state_name_with_combining_marks_that_fits_its_rail_is_painted_whole() {
    let dir = tempfile::tempdir().unwrap();
    // Multi-scalar names that measure ten display columns and ten scalars fit
    // width 16's ten-column rail budget unclamped and must not be clipped.
    let ship_col = |drawing: &str| {
        let row = drawing.lines().find(|l| l.contains("ship")).expect("ship");
        width_of(row.split("ship").next().unwrap())
    };
    let baseline = ship_col(&rail_drawn(
        &returned(&dir.path().join("base"), &["a", "ship"], &[(1, 0)]),
        PIPED_WIDTH,
    ));
    for (tag, name) in [
        ("marked", "界\u{0301}界\u{0301}界\u{0301}界\u{0301}xy"),
        ("emoji", "👍🏽👍🏽👍🏽👍🏽xy"),
    ] {
        assert_eq!((width_of(name), name.chars().count()), (10, 10), "{tag}");
        let drawing = rail_drawn(
            &returned(&dir.path().join(tag), &[name, "ship"], &[(1, 0)]),
            16,
        );
        assert!(drawing.contains(name), "{tag} clipped:\n{drawing}");
    }
    // Combining marks, narrowing text selectors and skin-tone clusters must
    // neither vanish nor shift a neighbouring label on the rail.
    assert_eq!((width_of("\u{2764}"), width_of("\u{2764}\u{fe0f}")), (1, 2));
    assert_eq!((width_of("\u{231a}"), width_of("\u{231a}\u{fe0e}")), (2, 1));
    for (tag, name) in [
        ("narrow", "a\u{0301}b"),
        ("leading", "\u{0301}a"),
        ("alone", "\u{0301}"),
        ("watch", "\u{231a}\u{fe0e}"),
        ("thumb", "👍🏽"),
    ] {
        let view = returned(&dir.path().join(tag), &[name, "ship"], &[(1, 0)]);
        let wide = rail_drawn(&view, PIPED_WIDTH);
        assert!(wide.contains(name), "{tag} missing in:\n{wide}");
        assert_eq!(ship_col(&wide), baseline, "{tag} shifted ship:\n{wide}");
    }
    let widened = "\u{2764}\u{fe0f}x";
    let mut view = returned(&dir.path().join("widened"), &["build"], &[]);
    (view.states.iter_mut())
        .filter(|s| s.name == "stop")
        .for_each(|s| s.name = widened.into());
    (view.links.iter_mut())
        .filter(|l| l.next == "stop")
        .for_each(|l| (l.next, l.count) = (widened.into(), 1));
    let drawing = rail_drawn(&view, PIPED_WIDTH);
    assert!(
        drawing.contains(&format!("╰─ 1 ─ᐳ ⊗ {widened}\n")),
        "widened cluster must consume two cells and leave no trailing dash:\n{drawing}"
    );
}

#[test]
fn a_beneath_terminal_self_loop_is_drawn_once_as_a_self_loop_not_also_a_road_down() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = json!({"bundle_name": "gone"});
    let mut journal = Journal::at(dir.path());
    let mut halted = walked(&[("build", "fail", "BUILD-HALT", Some("halt"))]);
    halted.push((EventType::RunCompleted, json!({})));
    journal.run("halted", &manifest, &halted);
    let mut looped = walked(&[
        ("build", "fail", "BUILD-HALT", Some("halt")),
        ("halt", "retry", "HALT-AGAIN", Some("halt")),
        ("halt", "done", "HALT-DONE", Some("done")),
    ]);
    looped.push((EventType::RunCompleted, json!({})));
    journal.run("looped", &manifest, &looped);
    // `Window::holds` is half-open `[from, to)` at millisecond resolution while
    // `Store::append_next` stamps whole seconds, so querying at `now_rfc3339()`
    // during millisecond 0 of a crossed second excludes `"looped"`.
    let now = brokkr_core::stamp::write_millis(
        time::OffsetDateTime::now_utc() + time::Duration::seconds(2),
    )
    .unwrap();
    let view = read_hearths(&hearth(dir.path()), |grouped| {
        brokkr_view::graph(&GraphQuery {
            hearths: grouped,
            recipe: "gone",
            realm: UNMAPPED,
            table: GraphResolution::NotFound,
            shelved: &[],
            does_not_compile: &[],
            range: Range::Day,
            now: &now,
        })
    })
    .unwrap();
    let halt = view.states.iter().find(|s| s.name == "halt").unwrap();
    assert_eq!(halt.place, brokkr_view::Place::Beneath);
    let self_link = (view.links.iter())
        .find(|l| l.from == "halt" && l.next == "halt")
        .unwrap();
    assert_eq!((self_link.kind, self_link.count), (RuleKind::Terminal, 1));
    let drawing = rail_drawn(&view, PIPED_WIDTH);
    assert!(drawing.contains("↻1"), "{drawing}");
    assert!(drawing.contains("╰─ 2 ─ᐳ ⊗ halt"), "{drawing}");
    assert!(!drawing.contains("╰─ 1 ─ᐳ ⊗ halt"), "{drawing}");
}

#[test]
fn a_road_down_never_reuses_a_row_across_a_deeper_roads_stem() {
    let dir = tempfile::tempdir().unwrap();
    let stop_from = |sub: &str, states: &[&str], stops: &[&str]| {
        let mut view = returned(&dir.path().join(sub), states, &[]);
        view.links.retain(|l| l.next != "stop");
        for &from in stops {
            view.links.push(brokkr_view::Link {
                from: from.into(),
                next: "stop".into(),
                kind: RuleKind::Terminal,
                count: 1,
                rules: 1,
                outcomes: Vec::new(),
                text: String::new(),
            });
        }
        rail_drawn(&view, PIPED_WIDTH)
    };
    let tight = stop_from(
        "tight",
        &["intake", "implement", "verify"],
        &["intake", "implement", "verify"],
    );
    let rows: Vec<&str> = tight
        .lines()
        .filter(|l| l.contains("╰─ 1 ─ᐳ ⊗ stop"))
        .collect();
    assert_eq!(rows.len(), 3, "{tight}");
    let mid = width_of(rows[1].split('╰').next().unwrap());
    let left = width_of(rows[2].split('╰').next().unwrap());
    assert_eq!(rows[0].chars().nth(mid), Some('│'), "{tight}");
    assert_eq!(
        (rows[0].chars().nth(left), rows[1].chars().nth(left)),
        (Some('│'), Some('│')),
        "{tight}"
    );
    let spaced = stop_from(
        "spaced",
        &["a", "middle-phase", "implement", "verify"],
        &["a", "implement", "verify"],
    );
    let rows: Vec<&str> = spaced
        .lines()
        .filter(|l| l.contains("╰─ 1 ─ᐳ ⊗ stop"))
        .collect();
    assert_eq!(
        (rows.len(), rows[0].matches("╰─ 1 ─ᐳ ⊗ stop").count()),
        (2, 2),
        "{spaced}"
    );
}

/// `json` with the stamps of this run's clock, and the stays it measured
/// to the millisecond, put in words: the rest is the wire's own bytes.
fn steadied(view: &GraphView, json: &str) -> String {
    let mut json = json.to_string();
    let stamps = (view.rules.iter()).flat_map(|rule| rule.latest.iter().map(|run| &run.at));
    for stamp in stamps.chain([&view.from, &view.to]) {
        json = json.replace(stamp.as_str(), "<stamp>");
    }
    let lines = json.lines().map(|line| {
        let millis = line.trim_start().strip_prefix("\"millis\": ");
        match millis.filter(|millis| !millis.starts_with("null")) {
            Some(_) => format!("{}\"millis\": <millis>,", &line[..line.find('"').unwrap()]),
            None => line.to_string(),
        }
    });
    lines.collect::<Vec<String>>().join("\n")
}

#[test]
fn the_json_is_the_view_model_verbatim_as_before_the_drawing() {
    let dir = tempfile::tempdir().unwrap();
    let view = reforged(dir.path());
    let json = serde_json::to_string_pretty(&view).unwrap();
    insta::assert_snapshot!("graph_json", steadied(&view, &json));
}
