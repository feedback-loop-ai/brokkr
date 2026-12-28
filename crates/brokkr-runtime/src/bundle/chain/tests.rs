//! Unit tests for single-bound-read TOCTOU refusal on chain documents
//! (design D7; decision 0136, Slice 2).

use brokkr_core::chain::{ChainManifestRecord, ChainStageRecord, RecipeOutline, StageIndex};
use brokkr_core::policy::{Machine, TABLE_SCHEMA_V2};

pub(crate) fn stage_record(
    id: &str,
    recipe: &str,
    continue_on: Option<&str>,
    phases: &[&str],
    protected: &[&str],
) -> ChainStageRecord {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "recipe": recipe,
        "base_recipe_digest": "a".repeat(64),
        "stage_digest": "b".repeat(64),
        "continue_on": continue_on,
        "phases": phases,
        "protected_phases": protected
    }))
    .expect("fixture stage record")
}

fn test_compile_ctx<'a>(
    engine: &'a crate::argv::Executable,
    shelves: &'a crate::places::Shelves,
    caps: &'a crate::capabilities::CapabilityContext,
    root: &'a std::path::Path,
) -> super::ChainCompileCtx<'a> {
    super::ChainCompileCtx {
        engine,
        shelves,
        roots: (root, root),
        realm: (None, None, crate::bundle::RealmLaw::of(None, None)),
        capabilities: caps,
        workdir: root,
    }
}

pub(crate) fn single_stage_index(id: &str, phases: &[&str], protected: &[&str]) -> StageIndex {
    ChainManifestRecord {
        stages: vec![stage_record(id, "r1", None, phases, protected)],
        outline: RecipeOutline::default(),
    }
    .stage_index()
}

#[cfg(unix)]
fn write_scripted_stage_recipe(
    library: &crate::bundle::compose_tests::Library,
    name: &str,
    script_name: &str,
    body: &str,
) -> (std::path::PathBuf, std::path::PathBuf) {
    use crate::bundle::compose_tests::{base_bundle, base_policy};
    let rel = format!("./scripts/{script_name}");
    let mut doc = base_bundle();
    doc["name"] = serde_json::json!(name);
    doc["seats"]["work"]["driver"]["command"] =
        serde_json::json!(["{brokkr}", "driver", "exec", "--", "sh", rel]);
    let dir = library.recipe(name, &doc, Some(&base_policy()));
    std::fs::create_dir_all(dir.join("scripts")).unwrap();
    let script = dir.join("scripts").join(script_name);
    std::fs::write(&script, body).unwrap();
    (dir, script)
}

#[cfg(unix)]
fn assert_divergent_layer(
    outcome: Result<crate::bundle::Bundle, crate::bundle::CompileError>,
    expected_chain: &str,
    expected_dir: &std::path::Path,
) {
    match outcome {
        Err(crate::bundle::CompileError::Chain(err)) => match err.as_ref() {
            super::ChainError::DivergentStageLayer { chain, dir } => {
                assert_eq!(chain, expected_chain);
                assert_eq!(dir, expected_dir);
            }
            other => panic!("expected DivergentStageLayer, got {other:?}"),
        },
        other => panic!("expected ChainError::DivergentStageLayer, got {other:?}"),
    }
}

#[cfg(unix)]
fn assert_chain_document_replacement_refused(equal_bytes: bool) {
    use std::os::unix::fs::symlink;

    use serde_json::json;

    use super::ChainError;
    use crate::bundle::compose_tests::{base_bundle, base_policy, Library};
    use crate::bundle::{Bundle, CompileError, ReadStage, READ_HOOK};

    let library = Library::new();
    let mut stage_a = base_bundle();
    stage_a["name"] = json!("stage-a");
    library.recipe("stage-a", &stage_a, Some(&base_policy()));
    let mut stage_b = base_bundle();
    stage_b["name"] = json!("stage-b");
    library.recipe("stage-b", &stage_b, Some(&base_policy()));

    let chain_doc = json!({
        "name": "paired",
        "stages": [
            {"id": "first", "recipe": "stage-a"},
            {"id": "second", "recipe": "stage-b"}
        ]
    });
    let chain_dir = library.recipe("paired", &chain_doc, None);
    let link = chain_dir.join("bundle.json");
    let target = chain_dir.join("doc.json");
    std::fs::rename(&link, &target).unwrap();
    symlink("doc.json", &link).unwrap();

    let replacement = if equal_bytes {
        std::fs::read(&target).unwrap()
    } else {
        let mut altered = chain_doc;
        altered["description"] = json!("replaced after bound read");
        serde_json::to_vec(&altered).unwrap()
    };

    let mut action = Some(move || {
        std::fs::remove_file(&link).unwrap();
        std::fs::write(&link, &replacement).unwrap();
    });
    READ_HOOK.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |stage, reached| {
            if stage != ReadStage::Verified || reached != target {
                return;
            }
            if let Some(act) = action.take() {
                act();
            }
        }));
    });

    let empty = tempfile::tempdir().unwrap();
    let outcome = Bundle::compile_with(&chain_dir, empty.path(), empty.path());
    READ_HOOK.with(|hook| *hook.borrow_mut() = None);

    let err = match outcome {
        Err(CompileError::Chain(err)) => err,
        Err(other) => {
            panic!("expected ChainError::ChangedDuringCompile for equal_bytes={equal_bytes}, got {other:?}")
        }
        Ok(_) => panic!("expected replacement refusal for equal_bytes={equal_bytes}, got Ok"),
    };
    match err.as_ref() {
        ChainError::ChangedDuringCompile { chain } => {
            assert_eq!(chain, "paired", "equal_bytes={equal_bytes}");
        }
        other => {
            panic!("expected ChangedDuringCompile for equal_bytes={equal_bytes}, got {other:?}")
        }
    }
}

#[cfg(unix)]
#[test]
fn chain_document_replaced_after_bound_read_is_refused() {
    for equal_bytes in [true, false] {
        assert_chain_document_replacement_refused(equal_bytes);
    }
}

#[test]
fn enforce_stage_protected_phases_refuses_bypass_and_error_formats_cleanly() {
    use brokkr_core::policy::{Machine, TABLE_SCHEMA_V2};
    use serde_json::json;

    use super::{ChainError, LeafStageGuard, StageJointMismatch};

    let bypass_table = json!({
        "schema": TABLE_SCHEMA_V2,
        "phases": ["a__work", "a__review", "done", "stop"],
        "initial": "a__work",
        "terminal": ["done", "stop"],
        "rules": [
            {"id": "W-SKIP", "from": "a__work", "result": "complete", "next": "done", "reason": "skip"},
            {"id": "W-REV", "from": "a__work", "result": "needs-review", "next": "a__review", "reason": "review"},
            {"id": "R-OK", "from": "a__review", "result": "clean", "next": "done", "reason": "ok"},
            {"id": "R-STOP", "from": "a__review", "result": "fail", "next": "stop", "severity": "hard", "reason": "stop"}
        ]
    });
    let machine = Machine::from_table(&bypass_table).expect("valid machine");
    let guards = vec![LeafStageGuard {
        stage: "a".into(),
        entry: "a__work".into(),
        protected_phases: vec!["a__review".into()],
    }];
    let err = super::flatten::enforce_stage_protected_phases("demo", &guards, &machine)
        .expect_err("bypassing a__review must refuse");
    match err {
        ChainError::ProtectedPhaseBypassed {
            chain,
            stage,
            protected,
            terminal,
        } => {
            assert_eq!(chain, "demo");
            assert_eq!(stage, "a");
            assert_eq!(protected, "a__review");
            assert_eq!(terminal, "done");
        }
        other => panic!("expected ProtectedPhaseBypassed, got {other:?}"),
    }

    let joint_err = ChainError::UnsatisfiedStageNeeds(Box::new(StageJointMismatch {
        chain: "c".into(),
        from_stage: "a".into(),
        from_ending: "done".into(),
        to_stage: "b".into(),
        missing: vec!["spec".into()],
        produced: vec!["notes".into()],
    }));
    assert_eq!(
        joint_err.to_string(),
        "chain 'c' joint 'a' (ending 'done') -> 'b' does not satisfy required need(s) [spec]; predecessor produces [notes]"
    );
}

#[test]
fn chain_diff_formats_continue_on_cleanly_without_debug_option_syntax() {
    use brokkr_core::chain::{ChainManifestRecord, ChainStageRecord, RecipeOutline};
    use serde_json::json;

    let mk = |cont: Option<&str>| {
        let rec = ChainManifestRecord {
            stages: vec![ChainStageRecord {
                id: "plan".into(),
                recipe: "r1".into(),
                base_recipe_digest: "a".repeat(64),
                stage_digest: "b".repeat(64),
                continue_on: cont.map(str::to_string),
                junction: None,
                crew_name: None,
                crew_digest: None,
                phases: vec!["plan__work".into()],
                protected_phases: vec!["plan__review".into()],
                stages: Vec::new(),
                instances: Vec::new(),
            }],
            outline: RecipeOutline::default(),
        };
        json!({"chain": rec})
    };

    let diff_some = super::diff::manifest_diff(&mk(Some("done")), &mk(Some("ready")))
        .expect("continue_on change produces diff");
    assert_eq!(
        diff_some,
        "chain differs: stage 'plan' continue_on changed from 'done' to 'ready'"
    );
    let diff_none = super::diff::manifest_diff(&mk(Some("done")), &mk(None))
        .expect("continue_on removal produces diff");
    assert_eq!(
        diff_none,
        "chain differs: stage 'plan' continue_on changed from 'done' to <none>"
    );
}

pub(super) fn compiled_plain_bundle(
) -> (crate::bundle::compose_tests::Library, crate::bundle::Bundle) {
    use crate::bundle::compose_tests::{base_bundle, base_policy, Library};
    use crate::bundle::Bundle;

    let library = Library::new();
    let dir = library.recipe("plain", &base_bundle(), Some(&base_policy()));
    let empty = tempfile::tempdir().unwrap();
    let bundle = Bundle::compile_with(&dir, empty.path(), empty.path()).unwrap();
    (library, bundle)
}

#[test]
fn layer_drift_fails_closed_when_root_has_no_pinned_layer() {
    use serde_json::json;

    use crate::bundle::layer_drift;

    let (_lib, mut bundle) = compiled_plain_bundle();

    let extra_root = tempfile::tempdir().unwrap();
    let extra_dir = extra_root.path().canonicalize().unwrap();
    bundle.roots.push(extra_dir.clone());
    let unpinned =
        layer_drift(&bundle, &extra_dir).expect("unpinned retained root must fail closed");
    assert_eq!(unpinned.0, bundle.name);
    assert!(
        unpinned.1.starts_with("unpinned layer root:"),
        "unexpected message: {}",
        unpinned.1
    );

    let outside = tempfile::tempdir().unwrap();
    let outside_err =
        layer_drift(&bundle, outside.path()).expect("directory outside roots must fail closed");
    assert!(outside_err.1.starts_with("unpinned layer root:"));

    bundle.manifest["files"] = json!(null);
    let no_files_err =
        layer_drift(&bundle, &bundle.dir).expect("missing manifest files must fail closed");
    assert!(no_files_err.1.starts_with("unpinned layer root:"));
}

#[test]
fn site_marks_dialect_resolves_chained_review_and_implement_via_stage_index() {
    use serde_json::json;

    use crate::engine::SiteMarks;

    let (_lib, mut bundle) = compiled_plain_bundle();
    bundle.chain_state.index =
        single_stage_index("a", &["a__implement", "a__review"], &["a__review"]);
    bundle
        .dialect_prompts
        .insert("a__implement".into(), "impl prose".into());
    bundle
        .dialect_prompts
        .insert("a__review".into(), "review prose".into());

    let marks = SiteMarks {
        bundle: &bundle,
        boundary: bundle.boundary,
    };
    let mut impl_no_change = json!({"phase": "a__implement"});
    marks.seat_dialect("a__implement", false, &mut impl_no_change);
    assert!(impl_no_change.get("spec_dialect").is_none());

    let mut impl_with_change = json!({"phase": "a__implement"});
    marks.seat_dialect("a__implement", true, &mut impl_with_change);
    assert_eq!(impl_with_change["spec_dialect"], json!("impl prose"));

    let mut review_seat = json!({"phase": "a__review"});
    marks.seat_dialect("a__review", true, &mut review_seat);
    assert!(review_seat.get("spec_dialect").is_none());

    let mut spec_member = json!({});
    marks.member_dialect("spec-compliance", &review_seat, &mut spec_member);
    assert_eq!(spec_member["spec_dialect"], json!("review prose"));
}

#[cfg(unix)]
fn mutate_on_second_verified_read(
    trigger_path: std::path::PathBuf,
    mutate_path: std::path::PathBuf,
    replacement: &'static [u8],
    run: impl FnOnce() -> Result<crate::bundle::Bundle, crate::bundle::CompileError>,
) -> Result<crate::bundle::Bundle, crate::bundle::CompileError> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use crate::bundle::{ReadStage, READ_HOOK};

    let hits = Arc::new(AtomicUsize::new(0));
    let hits_hook = Arc::clone(&hits);
    READ_HOOK.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |stage, reached| {
            if stage == ReadStage::Verified && reached == trigger_path {
                let seen = hits_hook.fetch_add(1, Ordering::SeqCst) + 1;
                if seen == 2 {
                    std::fs::write(&mutate_path, replacement).unwrap();
                }
            }
        }));
    });
    let outcome = run();
    READ_HOOK.with(|hook| *hook.borrow_mut() = None);
    assert!(
        hits.load(Ordering::SeqCst) >= 2,
        "hook must fire on stage b"
    );
    outcome
}

#[cfg(unix)]
#[test]
fn push_layer_unit_refuses_divergent_digests_and_deduplicates_identical() {
    use std::path::PathBuf;

    use serde_json::{json, Map};

    use super::flatten::push_layer;
    use super::ChainError;
    use crate::bundle::compose::Ancestor;

    let dir = PathBuf::from("/tmp/shared-stage-dir");
    let mut files_a = Map::new();
    files_a.insert("scripts/helper.sh".into(), json!("digest-a"));
    let mut files_b = Map::new();
    files_b.insert("scripts/helper.sh".into(), json!("digest-b"));
    let layer_a = Ancestor {
        name: "shared".into(),
        reached_as: None,
        dir: dir.clone(),
        digest: "d1".into(),
        files: files_a.clone(),
    };
    let mut files_with_folder = files_a;
    files_with_folder.insert("@folder/starter".into(), json!("folder-digest"));
    files_with_folder.insert("@compose/base".into(), json!("compose-digest"));
    let layer_with_reserved = Ancestor {
        name: "shared".into(),
        reached_as: None,
        dir: dir.clone(),
        digest: "d1-folder".into(),
        files: files_with_folder,
    };
    let mut layers = Vec::new();
    push_layer("demo", &mut layers, layer_a.clone()).expect("first insert succeeds");
    push_layer("demo", &mut layers, layer_a.clone()).expect("identical layer deduplicates");
    push_layer("demo", &mut layers, layer_with_reserved.clone())
        .expect("reserved @folder/@compose pins must not cause false divergence");
    assert_eq!(layers.len(), 1);
    let mut reverse_layers = Vec::new();
    push_layer("demo", &mut reverse_layers, layer_with_reserved).expect("first insert succeeds");
    push_layer("demo", &mut reverse_layers, layer_a)
        .expect("sealed ancestor without @folder pin matches leaf with @folder pin");
    assert_eq!(reverse_layers.len(), 1);
    let err = push_layer(
        "demo",
        &mut layers,
        Ancestor {
            name: "shared".into(),
            reached_as: None,
            dir: dir.clone(),
            digest: "d2".into(),
            files: files_b,
        },
    )
    .expect_err("divergent digests for same directory must refuse");
    match err {
        ChainError::DivergentStageLayer { chain, dir: got } => {
            assert_eq!(chain, "demo");
            assert_eq!(got, dir);
        }
        other => panic!("expected DivergentStageLayer, got {other:?}"),
    }
}

#[cfg(unix)]
#[test]
fn push_layer_refuses_divergent_digests_for_shared_directory_and_deduplicates_identical() {
    use serde_json::json;

    use crate::bundle::compose_tests::Library;
    use crate::bundle::Bundle;

    let library = Library::new();
    let (shared_dir, helper) = write_scripted_stage_recipe(
        &library,
        "shared",
        "helper.sh",
        "#!/bin/sh\necho version-a\n",
    );

    let chain_dir = library.recipe(
        "shared-chain",
        &json!({
            "name": "shared-chain",
            "stages": [
                {"id": "a", "recipe": "shared"},
                {"id": "b", "recipe": "shared"}
            ]
        }),
        None,
    );
    let empty = tempfile::tempdir().unwrap();
    let ok = Bundle::compile_with(&chain_dir, empty.path(), empty.path())
        .expect("identical shared stage directory compiles");
    let shared_canon = shared_dir.canonicalize().unwrap();
    assert_eq!(
        ok.chain_state
            .layers
            .iter()
            .filter(|l| l.dir == shared_canon)
            .count(),
        1
    );

    let outcome = mutate_on_second_verified_read(
        shared_dir.join("bundle.json").canonicalize().unwrap(),
        helper,
        b"#!/bin/sh\necho version-b\n",
        || Bundle::compile_with(&chain_dir, empty.path(), empty.path()),
    );
    assert_divergent_layer(outcome, "shared-chain", &shared_canon);
}

#[cfg(unix)]
#[test]
fn push_layer_refuses_divergent_digests_for_shared_extends_ancestor() {
    use serde_json::json;

    use crate::bundle::compose_tests::Library;
    use crate::bundle::Bundle;

    let library = Library::new();
    let (base_dir, base_script) = write_scripted_stage_recipe(
        &library,
        "shared-base",
        "base.sh",
        "#!/bin/sh\necho base-a\n",
    );

    library.recipe(
        "child-a",
        &json!({"name": "child-a", "extends": "shared-base"}),
        None,
    );
    library.recipe(
        "child-b",
        &json!({"name": "child-b", "extends": "shared-base"}),
        None,
    );
    let ext_chain_dir = library.recipe(
        "ext-chain",
        &json!({
            "name": "ext-chain",
            "stages": [
                {"id": "a", "recipe": "child-a"},
                {"id": "b", "recipe": "child-b"}
            ]
        }),
        None,
    );
    let empty = tempfile::tempdir().unwrap();
    let outcome = mutate_on_second_verified_read(
        base_dir.join("bundle.json").canonicalize().unwrap(),
        base_script,
        b"#!/bin/sh\necho base-b\n",
        || Bundle::compile_with(&ext_chain_dir, empty.path(), empty.path()),
    );
    assert_divergent_layer(outcome, "ext-chain", &base_dir.canonicalize().unwrap());
}

#[test]
fn flatten_carries_extends_ancestor_and_nested_chain_layers_into_layer_drift() {
    use serde_json::json;

    use crate::bundle::compose_tests::{base_bundle, base_policy, Library};
    use crate::bundle::{layer_drift, Bundle};

    let library = Library::new();
    let mut base_doc = base_bundle();
    base_doc["name"] = json!("base-scripted");
    base_doc["seats"]["work"]["driver"]["command"] = json!([
        "{brokkr}",
        "driver",
        "exec",
        "--",
        "sh",
        "./scripts/work.sh"
    ]);
    let base_dir = library.recipe("base-scripted", &base_doc, Some(&base_policy()));
    std::fs::create_dir_all(base_dir.join("scripts")).unwrap();
    let script = base_dir.join("scripts/work.sh");
    std::fs::write(&script, "#!/bin/sh\necho ok\n").unwrap();

    let child_dir = library.recipe(
        "child-ext",
        &json!({"name": "child-ext", "extends": "base-scripted"}),
        None,
    );
    let mut plain_doc = base_bundle();
    plain_doc["name"] = json!("plain-leaf");
    let plain_dir = library.recipe("plain-leaf", &plain_doc, Some(&base_policy()));
    library.recipe(
        "inner-ch",
        &json!({"name": "inner-ch", "stages": [{"id": "x", "recipe": "child-ext"}, {"id": "y", "recipe": "plain-leaf"}]}),
        None,
    );
    let outer_dir = library.recipe(
        "outer-ch",
        &json!({"name": "outer-ch", "stages": [{"id": "one", "recipe": "inner-ch"}, {"id": "two", "recipe": "plain-leaf"}]}),
        None,
    );

    let empty = tempfile::tempdir().unwrap();
    let bundle = Bundle::compile_with(&outer_dir, empty.path(), empty.path())
        .expect("nested chain with extends ancestor compiles");
    let base_canon = base_dir.canonicalize().unwrap();
    assert_eq!(layer_drift(&bundle, &base_canon), None);
    assert_eq!(
        layer_drift(&bundle, &child_dir.canonicalize().unwrap()),
        None
    );
    assert_eq!(
        layer_drift(&bundle, &plain_dir.canonicalize().unwrap()),
        None
    );

    std::fs::write(&script, "#!/bin/sh\necho tampered\n").unwrap();
    let (layer_name, reason) =
        layer_drift(&bundle, &base_canon).expect("modified extends script must drift");
    assert_eq!(layer_name, "base-scripted");
    assert!(!reason.starts_with("unpinned layer root:"), "{reason}");
    assert!(reason.contains("scripts/work.sh"), "{reason}");
}

fn chained_change_bundle() -> (crate::bundle::compose_tests::Library, crate::bundle::Bundle) {
    use serde_json::json;

    use crate::bundle::{
        DialectExecution, GateAssessment, Seat, SeatBody, SeatClass, SequenceStep, StepBody,
    };

    let (lib, mut bundle) = compiled_plain_bundle();
    bundle.machine = Machine::from_table(&json!({
        "schema": TABLE_SCHEMA_V2,
        "phases": ["a__specify", "a__design", "a__review", "done", "stop"],
        "initial": "a__specify",
        "terminal": ["done", "stop"],
        "rules": [
            {"id": "a__S-OK", "from": "a__specify", "result": "drafted", "next": "a__design", "reason": "design"},
            {"id": "a__D-OK", "from": "a__design", "result": "drafted", "next": "a__review", "reason": "review"},
            {"id": "a__R-OK", "from": "a__review", "result": "clean", "next": "done", "reason": "done"},
            {"id": "a__R-STOP", "from": "a__review", "result": "fail", "next": "stop", "severity": "hard", "reason": "stop"}
        ]
    }))
    .unwrap();
    let mut template = bundle.seats["review"].clone();
    template.gate = GateAssessment::AllGate;
    let mut specify_seat = template.clone();
    specify_seat.inputs = vec!["change".into()];
    specify_seat.results = vec!["drafted".into()];
    let execution = DialectExecution {
        argv: vec!["check".into(), "{change}".into()],
        state: None,
    };
    let residual = brokkr_core::findings::ResidualPair::declared_in::<&str>(&[]);
    let validate_step = SequenceStep {
        name: "validate".into(),
        class: SeatClass::Gate,
        results: vec!["drafted".into(), "fail".into()],
        body: StepBody::Dialect { execution },
        declares_change: false,
        ends_on: vec![],
        hard_results: vec![],
        residual,
    };
    let design_seat = Seat {
        gate: GateAssessment::AllGate,
        results: vec!["drafted".into(), "fail".into()],
        limits: template.limits,
        inputs: Vec::new(),
        secrets: Vec::new(),
        body: SeatBody::Sequence {
            steps: vec![validate_step],
        },
        gate_read: None,
    };
    let mut review_seat = template;
    review_seat.results = vec!["clean".into(), "fail".into()];
    bundle.seats.clear();
    bundle.seats.insert("a__specify".into(), specify_seat);
    bundle.seats.insert("a__design".into(), design_seat);
    bundle.seats.insert("a__review".into(), review_seat);
    bundle.protected_phase = "a__review".into();
    bundle.protected_phases = vec!["a__review".into()];
    bundle.chain_state.index = single_stage_index(
        "a",
        &["a__specify", "a__design", "a__review"],
        &["a__review"],
    );
    (lib, bundle)
}

#[test]
fn entry_admit_resolves_stage_local_change_sources_and_ignores_standalone_double_underscore() {
    use crate::bundle::entry::{admit, EntryRefusal};

    let (_lib, mut bundle) = chained_change_bundle();
    admit(&bundle, "a__specify").expect("chained a__specify must be admitted as change source");

    let err =
        admit(&bundle, "a__design").expect_err("entering a__design without change must refuse");
    match err.refusal.as_ref() {
        EntryRefusal::NeedsChange { step, sources, .. } => {
            assert_eq!(step, "a__design:validate");
            assert_eq!(sources, &["a__specify"]);
        }
        other => panic!("expected NeedsChange, got {other:?}"),
    }

    bundle.chain_state.index = brokkr_core::chain::StageIndex::default();
    let standalone_err = admit(&bundle, "a__specify")
        .expect_err("standalone a__specify is not a bare CHANGE_SOURCE");
    match standalone_err.refusal.as_ref() {
        EntryRefusal::NeedsChange { sources, .. } => assert!(sources.is_empty(), "{sources:?}"),
        other => panic!("expected NeedsChange with empty sources, got {other:?}"),
    }
}

#[test]
fn merge_stages_fails_closed_on_malformed_stage_bundles() {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    use brokkr_core::crew::CrewManifestRecord;
    use serde_json::json;

    use super::flatten::{final_protected_phase, merge_stages};
    use super::{ChainError, CompiledStage};
    use crate::places::Origin;

    let empty_err = final_protected_phase("demo", &[]).expect_err("empty protected must refuse");
    assert!(matches!(
        empty_err,
        ChainError::MissingProtectedPhase { ref chain } if chain == "demo"
    ));
    assert_eq!(
        empty_err.to_string(),
        "chain 'demo' has no stage carrying a protected phase"
    );

    let (_lib, mut no_files) = compiled_plain_bundle();
    no_files.manifest["files"] = json!(null);
    let err1 = merge_stages(
        "demo",
        Path::new("/tmp"),
        Origin::Library,
        vec![CompiledStage {
            id: "a".into(),
            recipe: "plain".into(),
            continue_on: None,
            bundle: no_files,
            top_level_sites: BTreeSet::new(),
        }],
    )
    .err()
    .expect("missing files map must refuse");
    assert!(matches!(
        err1,
        ChainError::MissingStageFiles { ref chain, ref stage }
            if chain == "demo" && stage == "a"
    ));
    assert_eq!(
        err1.to_string(),
        "chain 'demo' stage 'a' manifest omits pinned 'files' map"
    );

    let (_lib2, mut no_crew) = compiled_plain_bundle();
    no_crew.crew_record = None;
    let err2 = merge_stages(
        "demo",
        Path::new("/tmp"),
        Origin::Library,
        vec![CompiledStage {
            id: "a".into(),
            recipe: "plain".into(),
            continue_on: None,
            bundle: no_crew,
            top_level_sites: BTreeSet::from(["work".to_string()]),
        }],
    )
    .err()
    .expect("missing crew record must refuse");
    assert!(matches!(
        err2,
        ChainError::MissingStageCrewRecord { ref chain, ref stage }
            if chain == "demo" && stage == "a"
    ));
    assert_eq!(
        err2.to_string(),
        "chain 'demo' stage 'a' routed top-level crew sites without a crew record"
    );

    let (_lib3, mut missing_site) = compiled_plain_bundle();
    missing_site.crew_record = Some(CrewManifestRecord {
        base_recipe_digest: "a".repeat(64),
        name: Some("c".into()),
        source: None,
        bindings: BTreeMap::new(),
    });
    let err3 = merge_stages(
        "demo",
        Path::new("/tmp"),
        Origin::Library,
        vec![CompiledStage {
            id: "a".into(),
            recipe: "plain".into(),
            continue_on: None,
            bundle: missing_site,
            top_level_sites: BTreeSet::from(["work".to_string()]),
        }],
    )
    .err()
    .expect("missing site binding must refuse");
    assert!(matches!(
        err3,
        ChainError::MissingStageCrewSite { ref chain, ref stage, ref site }
            if chain == "demo" && stage == "a" && site == "work"
    ));
    assert_eq!(
        err3.to_string(),
        "chain 'demo' stage 'a' crew record omits routed top-level site 'work'"
    );
}

#[test]
fn flatten_chain_fails_closed_when_stages_lack_protected_phases() {
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    use super::flatten::flatten_chain;
    use super::{BoundChainDoc, ChainError, ChainRecipeDoc, CompiledStage};
    use crate::argv::Executable;
    use crate::bundle::{bound_input, CompileError};
    use crate::capabilities::CapabilityContext;
    use crate::places::{Origin, Shelves};

    let tmp = tempfile::tempdir().unwrap();
    let chain_dir = tmp.path().join("c");
    std::fs::create_dir_all(&chain_dir).unwrap();
    std::fs::write(chain_dir.join("bundle.json"), r#"{"name":"c","stages":[]}"#).unwrap();
    let bound = bound_input(&chain_dir, "bundle.json").ok().expect("bound");
    let bound_doc = BoundChainDoc {
        digest: brokkr_core::canonical::sha256_bytes(&bound.bytes),
        bytes: bound.bytes.len() as u64,
        held: bound.held,
    };
    let (_lib4, mut b1) = compiled_plain_bundle();
    let (_lib5, mut b2) = compiled_plain_bundle();
    b1.protected_phases.clear();
    b2.protected_phases.clear();
    let compiled = vec![
        CompiledStage {
            id: "a".into(),
            recipe: "plain".into(),
            continue_on: Some("done".into()),
            bundle: b1,
            top_level_sites: BTreeSet::new(),
        },
        CompiledStage {
            id: "b".into(),
            recipe: "plain".into(),
            continue_on: None,
            bundle: b2,
            top_level_sites: BTreeSet::new(),
        },
    ];
    let doc = ChainRecipeDoc {
        name: "c".into(),
        description: String::new(),
        cost: String::new(),
        outline: None,
        stages: Vec::new(),
    };
    let engine = Executable(Some(PathBuf::from("/bin/true")));
    let shelves = Shelves::default();
    let caps = CapabilityContext::no_grants("<unmapped>", tmp.path());
    let ctx = test_compile_ctx(&engine, &shelves, &caps, tmp.path());
    match flatten_chain(
        &ctx,
        &chain_dir,
        Origin::Library,
        doc,
        bound_doc,
        compiled,
        None,
    ) {
        Err(CompileError::Chain(err)) => match err.as_ref() {
            ChainError::MissingProtectedPhase { chain } => assert_eq!(chain, "c"),
            other => panic!("expected MissingProtectedPhase, got {other:?}"),
        },
        other => panic!("expected ChainError::MissingProtectedPhase, got {other:?}"),
    }
}

fn two_stage_change_bundle(
    with_stage_b_specify: bool,
) -> (crate::bundle::compose_tests::Library, crate::bundle::Bundle) {
    use serde_json::json;

    let (lib, mut bundle) = chained_change_bundle();
    let specify_seat = bundle.seats.get("a__specify").unwrap().clone();
    let design_seat = bundle.seats.get("a__design").unwrap().clone();
    let review_seat = bundle.seats.get("a__review").unwrap().clone();

    let (phases, bridge_next, b_phases) = if with_stage_b_specify {
        (
            vec![
                "a__specify",
                "a__review",
                "b__specify",
                "b__design",
                "b__review",
                "done",
                "stop",
            ],
            "b__specify",
            vec!["b__specify", "b__design", "b__review"],
        )
    } else {
        (
            vec![
                "a__specify",
                "a__review",
                "b__design",
                "b__review",
                "done",
                "stop",
            ],
            "b__design",
            vec!["b__design", "b__review"],
        )
    };
    let mut rules = vec![
        json!({"id": "A1", "from": "a__specify", "result": "drafted", "next": "a__review", "reason": "a"}),
        json!({"id": "A2", "from": "a__review", "result": "clean", "next": bridge_next, "reason": "bridge"}),
        json!({"id": "A3", "from": "a__review", "result": "fail", "next": "stop", "severity": "hard", "reason": "stop"}),
        json!({"id": "B1", "from": "b__design", "result": "drafted", "next": "b__review", "reason": "b"}),
        json!({"id": "B2", "from": "b__review", "result": "clean", "next": "done", "reason": "done"}),
        json!({"id": "B3", "from": "b__review", "result": "fail", "next": "stop", "severity": "hard", "reason": "stop"}),
    ];
    if with_stage_b_specify {
        rules.push(json!({"id": "B0", "from": "b__specify", "result": "drafted", "next": "b__design", "reason": "spec"}));
    }
    bundle.machine = Machine::from_table(&json!({
        "schema": TABLE_SCHEMA_V2,
        "phases": phases,
        "initial": "a__specify",
        "terminal": ["done", "stop"],
        "rules": rules
    }))
    .unwrap();
    bundle.seats.clear();
    bundle
        .seats
        .insert("a__specify".into(), specify_seat.clone());
    bundle.seats.insert("a__review".into(), review_seat.clone());
    if with_stage_b_specify {
        bundle.seats.insert("b__specify".into(), specify_seat);
    }
    bundle.seats.insert("b__design".into(), design_seat);
    bundle.seats.insert("b__review".into(), review_seat);
    bundle.protected_phase = "b__review".into();
    bundle.protected_phases = vec!["a__review".into(), "b__review".into()];
    let stage = |id: &str, recipe: &str, cont: Option<&str>, phases: &[&str], prot: &str| {
        stage_record(id, recipe, cont, phases, &[prot])
    };
    bundle.chain_state.index = ChainManifestRecord {
        stages: vec![
            stage(
                "a",
                "r1",
                Some("done"),
                &["a__specify", "a__review"],
                "a__review",
            ),
            stage("b", "r2", None, &b_phases, "b__review"),
        ],
        outline: RecipeOutline::default(),
    }
    .stage_index();
    (lib, bundle)
}

#[test]
fn entry_admit_rejects_cross_stage_change_source_and_requires_same_stage_source() {
    use crate::bundle::entry::{admit, EntryRefusal};

    let (_lib, without_b_specify) = two_stage_change_bundle(false);
    let err = admit(&without_b_specify, "a__specify")
        .expect_err("a__specify must not satisfy b__design's same-stage {change} requirement");
    match err.refusal.as_ref() {
        EntryRefusal::NeedsChange { step, sources, .. } => {
            assert_eq!(step, "b__design:validate");
            assert!(
                sources.is_empty(),
                "expected no stage-b sources, got {sources:?}"
            );
        }
        other => panic!("expected NeedsChange, got {other:?}"),
    }

    let (_lib2, with_b_specify) = two_stage_change_bundle(true);
    admit(&with_b_specify, "a__specify").expect("same-stage b__specify satisfies b__design");
    let direct_err = admit(&with_b_specify, "b__design")
        .expect_err("entering b__design directly must still refuse");
    match direct_err.refusal.as_ref() {
        EntryRefusal::NeedsChange { step, sources, .. } => {
            assert_eq!(step, "b__design:validate");
            assert_eq!(sources, &["b__specify"]);
        }
        other => panic!("expected NeedsChange, got {other:?}"),
    }
}

#[cfg(unix)]
#[test]
fn chain_compile_accepts_shared_base_and_derived_stage_in_folder_repo_both_orders() {
    use serde_json::json;

    use crate::bundle::compose::folder_tests::{compile, Folder};
    use crate::bundle::layer_drift;

    let folder = Folder::new();
    let recipes = folder.folder().join("recipes");

    let base_dir = recipes.join("base");
    std::fs::create_dir_all(base_dir.join("scripts")).unwrap();
    std::fs::write(
        base_dir.join("scripts/verify-seat.sh"),
        "#!/bin/sh
echo base
",
    )
    .unwrap();
    std::fs::write(
        base_dir.join("policy.json"),
        json!({
            "schema": "forge.phase-machine/v1",
            "phases": ["work", "verify", "done", "stop"],
            "initial": "work",
            "terminal": ["done", "stop"],
            "rules": [
                {"id": "WORK", "from": "work", "result": "complete", "next": "verify", "reason": "w"},
                {"id": "PASS", "from": "verify", "result": "pass", "next": "done", "reason": "p"},
                {"id": "FAIL", "from": "verify", "result": "fail", "next": "stop", "severity": "hard", "reason": "f"}
            ]
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        base_dir.join("bundle.json"),
        json!({
            "name": "base",
            "policy": "policy.json",
            "protected_phase": "verify",
            "seats": {
                "work": {
                    "class": "gate",
                    "results": ["complete"],
                    "limits": {"max_attempts": 2, "timeout_seconds": 60},
                    "driver": {"command": ["{brokkr}", "driver", "exec", "--", "bash", "./scripts/verify-seat.sh", "{prompt_file}"]},
                    "hands": {"kind": "workspace", "network": false}
                },
                "verify": {
                    "class": "gate",
                    "from": "folder",
                    "results": ["pass", "fail"],
                    "limits": {"max_attempts": 2, "timeout_seconds": 60},
                    "driver": {"command": ["{brokkr}", "driver", "exec", "--", "bash", "./scripts/verify-seat.sh", "{prompt_file}"]},
                    "hands": {"kind": "workspace", "network": false}
                }
            }
        })
        .to_string(),
    )
    .unwrap();

    let derived_dir = recipes.join("derived");
    std::fs::create_dir_all(&derived_dir).unwrap();
    std::fs::write(
        derived_dir.join("bundle.json"),
        json!({
            "name": "derived",
            "extends": "base"
        })
        .to_string(),
    )
    .unwrap();

    let shelves = folder.shelves();
    for (chain_name, first, second) in [
        ("base-then-derived", "base", "derived"),
        ("derived-then-base", "derived", "base"),
    ] {
        let chain_dir = recipes.join(chain_name);
        std::fs::create_dir_all(&chain_dir).unwrap();
        std::fs::write(
            chain_dir.join("bundle.json"),
            json!({
                "name": chain_name,
                "stages": [
                    {"id": "a", "recipe": first},
                    {"id": "b", "recipe": second}
                ]
            })
            .to_string(),
        )
        .unwrap();
        let compiled = compile(&chain_dir, &shelves)
            .unwrap_or_else(|err| panic!("{chain_name} must compile in folder repo: {err}"));
        assert_eq!(
            layer_drift(&compiled, &base_dir.canonicalize().unwrap()),
            None,
            "{chain_name}: base layer must be pinned cleanly"
        );
        assert_eq!(
            layer_drift(&compiled, &folder.folder().canonicalize().unwrap()),
            None,
            "{chain_name}: folder layer must be pinned cleanly"
        );
    }
}

#[test]
fn chain_validation_depth_labels_and_recipe_name_refusals() {
    use std::path::{Path, PathBuf};

    use super::{
        check_cycle_and_depth, dir_label, validate_chain_doc, ChainError, ChainRecipeDoc,
        StageSpec, MAX_CHAIN_DEPTH,
    };
    use crate::bundle::CompileError;

    assert_eq!(dir_label(Path::new("/")), "/");
    assert_eq!(dir_label(Path::new("/tmp/alpha")), "alpha");

    let visited: Vec<PathBuf> = (0..MAX_CHAIN_DEPTH)
        .map(|i| PathBuf::from(format!("/lib/c{i}")))
        .collect();
    let depth_err = check_cycle_and_depth(Path::new("/lib/overflow"), &visited).unwrap_err();
    assert!(matches!(
        depth_err,
        CompileError::Chain(ref e) if matches!(e.as_ref(), ChainError::MaxDepth { max, .. } if *max == MAX_CHAIN_DEPTH)
    ));

    let empty_list_err = ChainError::UndeclaredChainOutput {
        chain: "c".into(),
        ending: "done".into(),
        output: "spec".into(),
        produced: Vec::new(),
    };
    let non_empty_list_err = ChainError::UnknownStageEnding {
        chain: "c".into(),
        stage: "a".into(),
        recipe: "r1".into(),
        ending: "missing".into(),
        available: vec!["done".into(), "escalate".into()],
    };
    assert!(empty_list_err.to_string().contains("<none>"));
    assert!(non_empty_list_err.to_string().contains("done, escalate"));

    let spec = |id: &str, recipe: &str| StageSpec {
        id: id.into(),
        recipe: recipe.into(),
        crew: None,
        continue_on: None,
        junction: None,
    };
    let doc = |name: &str, stages: Vec<StageSpec>| ChainRecipeDoc {
        name: name.into(),
        description: String::new(),
        cost: String::new(),
        outline: None,
        stages,
    };
    let empty_name = validate_chain_doc(
        &doc("   ", vec![spec("a", "r1"), spec("b", "r2")]),
        Path::new("bundle.json"),
    )
    .unwrap_err();
    assert!(matches!(
        empty_name,
        CompileError::Chain(ref e) if matches!(e.as_ref(), ChainError::EmptyName { .. })
    ));
    let bad_id = validate_chain_doc(
        &doc("c", vec![spec("Bad_Id", "r1"), spec("b", "r2")]),
        Path::new("bundle.json"),
    )
    .unwrap_err();
    assert!(matches!(
        bad_id,
        CompileError::Chain(ref e) if matches!(e.as_ref(), ChainError::InvalidStageId { .. })
    ));
    for bad_recipe in ["", ".", "..", "a/b", "a\\b", "a\0b"] {
        let err = validate_chain_doc(
            &doc("c", vec![spec("a", bad_recipe), spec("b", "ok")]),
            Path::new("bundle.json"),
        )
        .unwrap_err();
        assert!(
            matches!(
                err,
                CompileError::Chain(ref e) if matches!(e.as_ref(), ChainError::InvalidStageRecipe { .. })
            ),
            "expected InvalidStageRecipe for {bad_recipe:?}, got {err:?}"
        );
    }
}

#[test]
fn chain_crew_partition_empty_resolved_and_personal_shelf_resolution() {
    use std::collections::BTreeMap;

    use brokkr_core::crew::CrewBindingOrigin;

    use super::{partition_top_crew, resolve_stage_dir, ChainError, StageSpec};
    use crate::bundle::crew::{
        CrewInput, CrewSeatSpec, ResolvedCrew, ResolvedSeatBinding, SeatBindingKind,
    };
    use crate::bundle::CompileError;
    use crate::places::{Layout, Origin, Shelves};

    let stage_spec = |id: &str, recipe: &str| StageSpec {
        id: id.into(),
        recipe: recipe.into(),
        crew: None,
        continue_on: None,
        junction: None,
    };
    let dummy_binding = ResolvedSeatBinding {
        kind: SeatBindingKind::Crew(CrewSeatSpec {
            agent: Some("smith".into()),
            models: None,
            efforts: None,
            uniform_effort: None,
            limits: None,
        }),
        origin: CrewBindingOrigin::CliFlag,
    };
    let mut bindings = BTreeMap::new();
    for key in ["a__work", "missing__work", "a__", "bare"] {
        bindings.insert(key.to_string(), dummy_binding.clone());
    }
    let resolved = ResolvedCrew::from_parts(None, None, bindings);
    let (overlays, unmatched) = partition_top_crew(&[stage_spec("a", "r1")], Some(&resolved));
    assert!(overlays["a"].contains_key("work"));
    assert_eq!(unmatched, vec!["a__", "bare", "missing__work"]);

    let empty_crew = ResolvedCrew::from_parts(None, None, BTreeMap::new());
    let tmp = tempfile::tempdir().unwrap();
    assert!(CrewInput::Resolved(empty_crew)
        .into_resolved(tmp.path(), tmp.path())
        .unwrap()
        .is_none());

    let project_root = tmp.path().join("project");
    let project_recipes = project_root.join("recipes");
    let personal_recipes = tmp.path().join("personal");
    std::fs::create_dir_all(project_recipes.join("shared")).unwrap();
    std::fs::create_dir_all(personal_recipes.join("my-chain")).unwrap();
    let layout = Layout::discover(&project_root).unwrap();
    let shelves = Shelves::of(
        &layout,
        Some(&project_recipes),
        Some(personal_recipes.clone()),
    );
    let got = resolve_stage_dir(
        &personal_recipes.join("my-chain"),
        Origin::Personal,
        &shelves,
        "my-chain",
        &stage_spec("a", "shared"),
    )
    .expect("personal chain resolves stage from project shelf");
    assert_eq!(got, project_recipes.join("shared").canonicalize().unwrap());

    std::fs::create_dir_all(personal_recipes.join("shared")).unwrap();
    assert!(resolve_stage_dir(
        &personal_recipes.join("my-chain"),
        Origin::Personal,
        &shelves,
        "my-chain",
        &stage_spec("a", "shared"),
    )
    .is_err());

    #[cfg(unix)]
    {
        let outside = tmp.path().join("outside-recipe");
        std::fs::create_dir_all(&outside).unwrap();
        let escaped = project_recipes.join("escaped");
        std::os::unix::fs::symlink(&outside, &escaped).unwrap();
        let err = resolve_stage_dir(
            &project_recipes.join("host-chain"),
            Origin::Library,
            &Shelves::default(),
            "host-chain",
            &stage_spec("a", "escaped"),
        )
        .unwrap_err();
        assert!(matches!(
            err,
            CompileError::Chain(ref e) if matches!(e.as_ref(), ChainError::StageRecipeOutsideLibrary { .. })
        ));
    }
}

#[test]
fn chain_manifest_diff_covers_every_divergence_arm() {
    use serde_json::json;

    use super::manifest_diff;

    let stage_a = stage_record("a", "r1", Some("done"), &["a__work"], &["a__work"]);
    let stage_b = stage_record("b", "r2", None, &["b__work"], &["b__work"]);
    let rec = |stages: Vec<ChainStageRecord>, needs: &[&str]| {
        json!({
            "chain": ChainManifestRecord {
                stages,
                outline: RecipeOutline {
                    needs: needs.iter().map(|s| (*s).into()).collect(),
                    endings: Default::default(),
                },
            }
        })
    };
    let base = rec(vec![stage_a.clone(), stage_b.clone()], &[]);
    let standalone = json!({});

    assert_eq!(manifest_diff(&standalone, &standalone), None);
    assert_eq!(manifest_diff(&base, &base), None);
    assert!(manifest_diff(&base, &standalone)
        .unwrap()
        .contains("standalone recipe"));
    assert!(manifest_diff(&standalone, &base)
        .unwrap()
        .contains("ordered chain"));
    assert!(
        manifest_diff(&json!({"chain": "bad"}), &base)
            .unwrap()
            .contains("pinned chain metadata"),
        "malformed chain record falls back cleanly"
    );
    assert!(
        manifest_diff(&base, &rec(vec![stage_b.clone(), stage_a.clone()], &[]))
            .unwrap()
            .contains("stages changed")
    );

    let mut diff_recipe = stage_a.clone();
    diff_recipe.recipe = "r9".into();
    assert!(
        manifest_diff(&base, &rec(vec![diff_recipe, stage_b.clone()], &[]))
            .unwrap()
            .contains("recipe changed")
    );

    let mut diff_cont = stage_a.clone();
    diff_cont.continue_on = None;
    assert!(
        manifest_diff(&base, &rec(vec![diff_cont, stage_b.clone()], &[]))
            .unwrap()
            .contains("<none>")
    );

    let mut diff_base = stage_a.clone();
    diff_base.base_recipe_digest = "f".repeat(64);
    assert!(
        manifest_diff(&base, &rec(vec![diff_base, stage_b.clone()], &[]))
            .unwrap()
            .contains("base recipe changed")
    );

    let mut diff_crew_digest = stage_a.clone();
    diff_crew_digest.crew_digest = Some("c".repeat(64));
    assert!(
        manifest_diff(&base, &rec(vec![diff_crew_digest, stage_b.clone()], &[]))
            .unwrap()
            .contains("bound crew changed")
    );

    let mut diff_crew_name = stage_a.clone();
    diff_crew_name.crew_name = Some("fast".into());
    assert!(
        manifest_diff(&base, &rec(vec![diff_crew_name, stage_b.clone()], &[]))
            .unwrap()
            .contains("bound crew changed")
    );

    let mut diff_stage_digest = stage_a.clone();
    diff_stage_digest.stage_digest = "e".repeat(64);
    assert!(
        manifest_diff(&base, &rec(vec![diff_stage_digest, stage_b.clone()], &[]))
            .unwrap()
            .contains("compiled stage digest changed")
    );

    assert!(manifest_diff(
        &base,
        &rec(vec![stage_a.clone(), stage_b.clone()], &["spec"])
    )
    .unwrap()
    .contains("outline changed"));

    let mut diff_phases = stage_a;
    diff_phases.phases.push("a__extra".into());
    assert!(manifest_diff(&base, &rec(vec![diff_phases, stage_b], &[]))
        .unwrap()
        .contains("pinned chain metadata"));
}

#[test]
fn chain_outline_covers_syntax_terminal_and_dedup_branches() {
    use std::collections::{BTreeMap, BTreeSet};

    use brokkr_core::chain::EndingSpec;
    use serde_json::json;

    use super::outline::{
        check_endings_against_terminals, resolve_chain_outline, resolve_standalone_outline,
        validate_outline_syntax,
    };
    use super::{ChainError, CompiledStage};

    let (_lib, plain) = compiled_plain_bundle();
    assert!(matches!(
        validate_outline_syntax("r", &RecipeOutline::default()),
        Err(ChainError::EmptyOutline { .. })
    ));
    let bad_item = RecipeOutline {
        needs: vec!["BAD ITEM".into()],
        endings: BTreeMap::new(),
    };
    assert!(matches!(
        validate_outline_syntax("r", &bad_item),
        Err(ChainError::InvalidOutlineItem { .. })
    ));
    let dup_item = RecipeOutline {
        needs: vec!["spec".into(), "spec".into()],
        endings: BTreeMap::new(),
    };
    assert!(matches!(
        validate_outline_syntax("r", &dup_item),
        Err(ChainError::DuplicateOutlineItem { .. })
    ));
    assert!(matches!(
        resolve_standalone_outline("r", &json!({"outline": {"unknown": 1}}), &plain.machine),
        Err(ChainError::InvalidOutline { .. })
    ));

    let needs_only = resolve_standalone_outline(
        "r",
        &json!({"outline": {"needs": ["spec"]}}),
        &plain.machine,
    )
    .expect("needs-only outline succeeds");
    assert!(needs_only.endings.contains_key("done"));

    let mut only_done = BTreeMap::new();
    only_done.insert("done".into(), EndingSpec::default());
    assert!(matches!(
        check_endings_against_terminals(
            "r",
            only_done.clone(),
            &["done".into(), "escalate".into(), "stop".into()],
        ),
        Err(ChainError::MissingOutlineEnding { terminal, .. }) if terminal == "escalate"
    ));
    let no_stop = check_endings_against_terminals("r", only_done, &["done".into()]).unwrap();
    assert!(!no_stop.contains_key("stop"));

    let stage_with = |id: &str, cont: Option<&str>, needs: &[&str], outputs: &[&str]| {
        let mut b = plain.clone();
        b.outline = RecipeOutline {
            needs: needs.iter().map(|s| (*s).into()).collect(),
            endings: BTreeMap::from([(
                "done".into(),
                EndingSpec {
                    outputs: outputs.iter().map(|s| (*s).into()).collect(),
                },
            )]),
        };
        CompiledStage {
            id: id.into(),
            recipe: format!("r-{id}"),
            continue_on: cont.map(str::to_string),
            bundle: b,
            top_level_sites: BTreeSet::new(),
        }
    };
    let stages = vec![
        stage_with("a", Some("done"), &["brief"], &["shared"]),
        stage_with("b", None, &["shared"], &["shared", "final"]),
    ];
    let missing_needs = resolve_chain_outline(
        "c",
        Some(RecipeOutline {
            needs: vec!["other".into()],
            endings: BTreeMap::new(),
        }),
        &stages,
        &plain.machine,
    );
    assert!(matches!(
        missing_needs,
        Err(ChainError::UnsatisfiedChainNeeds { .. })
    ));
    let inherited = resolve_chain_outline(
        "c",
        Some(RecipeOutline {
            needs: vec!["brief".into()],
            endings: BTreeMap::new(),
        }),
        &stages,
        &plain.machine,
    )
    .expect("chain outline with needs and empty endings derives deduplicated outputs");
    assert_eq!(inherited.endings["done"].outputs, vec!["shared", "final"]);
}

#[test]
fn chain_flatten_covers_capability_maps_and_walk_error() {
    use std::collections::BTreeSet;

    use serde_json::json;

    use super::flatten::merge_capabilities;
    use super::CompiledStage;
    use crate::argv::Executable;
    use crate::bundle::compose_tests::{base_bundle, base_policy, Library};
    use crate::bundle::Bundle;
    use crate::capabilities::{CapabilityContext, UNMAPPED};
    use crate::places::Shelves;

    let (_lib, mut plain) = compiled_plain_bundle();
    plain.manifest["capabilities"]["definitions"] = json!({"def-a": "sha-a"});
    plain.manifest["capabilities"]["dialects"] = json!({"dia-a": "sha-d"});
    let tmp = tempfile::tempdir().unwrap();
    let caps = CapabilityContext::no_grants(UNMAPPED, tmp.path());
    let exe = Executable::current();
    let shelves = Shelves::default();
    let ctx = test_compile_ctx(&exe, &shelves, &caps, tmp.path());
    let cap_stage = CompiledStage {
        id: "a".into(),
        recipe: "r1".into(),
        continue_on: None,
        bundle: plain,
        top_level_sites: BTreeSet::new(),
    };
    let merged_caps = merge_capabilities(&ctx, &[cap_stage]).unwrap();
    assert_eq!(merged_caps["definitions"]["def-a"], "sha-a");
    assert_eq!(merged_caps["dialects"]["dia-a"], "sha-d");

    // APFS on macOS rejects raw non-UTF-8 filename bytes with EILSEQ.
    #[cfg(target_os = "linux")]
    {
        let library = Library::new();
        let mut s_doc = base_bundle();
        s_doc["name"] = json!("leaf");
        library.recipe("leaf", &s_doc, Some(&base_policy()));
        let chain_dir = library.recipe(
            "bad-walk",
            &json!({
                "name": "bad-walk",
                "stages": [
                    {"id": "a", "recipe": "leaf"},
                    {"id": "b", "recipe": "leaf"}
                ]
            }),
            None,
        );
        let non_utf8 = chain_dir
            .join(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"bad-\xff"));
        std::fs::write(&non_utf8, "non-utf8").unwrap();
        assert!(Bundle::compile_with(&chain_dir, tmp.path(), tmp.path()).is_err());
    }
}

#[test]
fn expand_stage_sites_handles_bare_unknown_prefix_and_specialized_instances() {
    use super::flatten::expand_stage_sites;
    use brokkr_core::chain::{ChainStageInstanceRecord, ChainStageRecord};

    assert_eq!(expand_stage_sites(&[], "work"), vec!["work"]);
    assert_eq!(expand_stage_sites(&[], "qa__check"), vec!["qa__check"]);
    let stages = vec![ChainStageRecord {
        id: "build".into(),
        recipe: "build-r".into(),
        base_recipe_digest: "0".repeat(64),
        stage_digest: "1".repeat(64),
        continue_on: None,
        junction: None,
        crew_name: None,
        crew_digest: None,
        phases: vec![],
        protected_phases: vec![],
        stages: vec![],
        instances: vec![
            ChainStageInstanceRecord {
                instance: "build_arm1".into(),
                stage_digest: "1".repeat(64),
                crew_name: None,
                crew_digest: None,
                phases: vec!["implement".into()],
                protected_phases: vec!["review".into()],
                stages: vec![],
            },
            ChainStageInstanceRecord {
                instance: "build_arm2".into(),
                stage_digest: "2".repeat(64),
                crew_name: None,
                crew_digest: None,
                phases: vec!["implement".into()],
                protected_phases: vec!["review".into()],
                stages: vec![],
            },
        ],
    }];
    assert_eq!(
        expand_stage_sites(&stages, "build__implement"),
        vec!["build_arm1__implement", "build_arm2__implement"]
    );
}

#[test]
fn merge_crew_overlay_refuses_model_flag_conflicting_with_stage_crew() {
    use std::collections::BTreeMap;

    use brokkr_core::crew::CrewBindingOrigin;

    use super::merge_crew_overlay;
    use crate::bundle::crew::{
        CrewError, CrewSeatSpec, ResolvedCrew, ResolvedSeatBinding, SeatBindingKind,
    };

    let stage_base = ResolvedCrew::from_parts(
        Some("stage-crew".into()),
        None,
        BTreeMap::from([(
            "work".to_string(),
            ResolvedSeatBinding {
                origin: CrewBindingOrigin::CrewFile,
                kind: SeatBindingKind::Crew(CrewSeatSpec {
                    agent: Some("smith".into()),
                    models: None,
                    efforts: None,
                    uniform_effort: None,
                    limits: None,
                }),
            },
        )]),
    );
    let model_same = BTreeMap::from([(
        "work".to_string(),
        ResolvedSeatBinding {
            origin: CrewBindingOrigin::ModelFlag,
            kind: SeatBindingKind::DeclaredModel("sonnet".into()),
        },
    )]);
    assert!(matches!(
        merge_crew_overlay("a", Some(stage_base.clone()), Some(&model_same)),
        Err(CrewError::ConflictingModelAndCrew { ref seat }) if seat == "a__work"
    ));
    let model_disjoint = BTreeMap::from([(
        "review".to_string(),
        ResolvedSeatBinding {
            origin: CrewBindingOrigin::ModelFlag,
            kind: SeatBindingKind::DeclaredModel("fable".into()),
        },
    )]);
    let merged = merge_crew_overlay("a", Some(stage_base), Some(&model_disjoint))
        .unwrap()
        .expect("merged stage crew");
    assert!(merged.bindings().contains_key("work"));
    assert!(merged.bindings().contains_key("review"));
}
