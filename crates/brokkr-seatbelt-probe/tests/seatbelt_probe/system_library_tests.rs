//! Falsification tests for issue #267: bounded system-library corrections in
//! both Stage 1 (`validate_inputs`) and Stage 3 (`check_baseline_anchor`).

use super::{
    check_baseline_anchor, check_startup_candidate, render_candidate_profile, render_refusals,
    unit, validate_inputs, Baseline, BaselineKind, CheckInputs, CheckRefusal, HandsElement,
    LedgerClass, LedgerEntry, SystemLibraryCorrection, STARTUP_NEGATIVE_ALLOWANCES,
    STARTUP_RULE_LEDGER,
};

fn fixed_inputs() -> CheckInputs {
    let cell = "/private/var/folders/xy/T/brokkr-seatbelt-probe-1/startup-1-s1";
    CheckInputs {
        cell_root: cell.to_string(),
        payload_root: format!("{cell}/payload"),
        inputs_dir: format!("{cell}/inputs"),
        helper: "/private/var/folders/xy/T/brokkr-seatbelt-probe-1/bin/seatbelt-probe-helper"
            .to_string(),
    }
}

fn corrected_entry(filter: &str, replaces: &str, resolved: &str, evidence: &str) -> LedgerEntry {
    LedgerEntry {
        unit: unit("file-read*", filter, resolved),
        class: LedgerClass::Baseline(Baseline {
            kind: BaselineKind::HandsElement(HandsElement::SystemLibrary),
            justification: "system-library correction under test".to_string(),
            correction: Some(SystemLibraryCorrection {
                replaces: replaces.to_string(),
                resolved: resolved.to_string(),
                evidence: evidence.to_string(),
            }),
        }),
    }
}

fn ledger_with_correction(entry: LedgerEntry) -> Vec<LedgerEntry> {
    let mut ledger = STARTUP_RULE_LEDGER.clone();
    let idx = ledger
        .iter()
        .position(|candidate| {
            matches!(
                &candidate.class,
                LedgerClass::Baseline(Baseline {
                    kind: BaselineKind::HandsElement(HandsElement::SystemLibrary),
                    ..
                })
            ) && candidate.unit.filter.as_ref().map(|f| f.target.as_str())
                == Some("/System/Volumes/Preboot/Cryptexes/OS")
        })
        .expect("committed cryptex system-library entry must exist");
    ledger[idx] = entry;
    ledger
}

fn assert_system_library_refusal(label: &str, stage: &str, refusals: &[CheckRefusal]) {
    assert!(
        refusals
            .iter()
            .any(|refusal| matches!(refusal, CheckRefusal::SystemLibrary { .. })),
        "{label}: expected SystemLibrary refusal in {stage}, got {}",
        render_refusals(refusals)
    );
}

fn assert_refused_in_stages_1_and_3(
    label: &str,
    entry: &LedgerEntry,
    ledger: &[LedgerEntry],
    inputs: &CheckInputs,
) {
    let stage1 = validate_inputs(inputs, ledger).expect_err(label);
    assert_system_library_refusal(label, "validate_inputs", &stage1);

    let mut stage3 = Vec::new();
    check_baseline_anchor(entry, &mut stage3);
    assert_system_library_refusal(label, "check_baseline_anchor", &stage3);
}

fn assert_refused_in_all_stages(label: &str, entry: LedgerEntry, inputs: &CheckInputs) {
    let ledger = ledger_with_correction(entry.clone());
    assert_refused_in_stages_1_and_3(label, &entry, &ledger, inputs);

    let profile = render_candidate_profile(&ledger, inputs);
    let full = check_startup_candidate(&profile, &ledger, &STARTUP_NEGATIVE_ALLOWANCES, inputs)
        .expect_err(label);
    assert_system_library_refusal(label, "check_startup_candidate", &full);
}

#[test]
fn non_system_library_correction_paths_are_refused_in_both_stages() {
    let inputs = fixed_inputs();
    for (label, resolved) in [
        ("users root", "/Users"),
        ("user home", "/Users/runner"),
        ("opt tree", "/opt/NotASystemLibrary"),
        ("applications", "/Applications"),
        ("external volume", "/Volumes/External"),
        ("system volumes parent", "/System/Volumes"),
        ("preboot parent", "/System/Volumes/Preboot"),
        ("private var", "/private/var/db"),
    ] {
        let entry = corrected_entry(
            "subpath",
            "/System/Volumes/Preboot/Cryptexes/OS",
            resolved,
            "native denial evidence",
        );
        assert_refused_in_all_stages(label, entry, &inputs);
    }
}

#[test]
fn system_library_correction_cannot_bypass_denial_control_disjointness() {
    let inputs = fixed_inputs();
    // Including `literal` parents like `/private/etc` that `covers()` alone
    // does not catch against `/private/etc/passwd`, plus children and direct
    // denial targets.
    for (label, filter, resolved) in [
        ("literal parent of passwd", "literal", "/private/etc"),
        ("subpath parent of passwd", "subpath", "/private/etc"),
        ("direct passwd", "literal", "/private/etc/passwd"),
        ("symlink etc parent", "literal", "/etc"),
        ("literal parent of host write", "literal", "/private/tmp"),
        (
            "child of host write control",
            "subpath",
            "/private/tmp/brokkr-probe-denial-write/child",
        ),
        (
            "data volume credential",
            "literal",
            "/System/Volumes/Data/private/etc/passwd",
        ),
    ] {
        let entry = corrected_entry(
            filter,
            "/System/Library",
            resolved,
            "native denial evidence",
        );
        assert_refused_in_all_stages(label, entry, &inputs);
    }
}

#[test]
fn cell_root_overlapping_a_recorded_system_library_correction_fails_validate_inputs() {
    let entry = corrected_entry(
        "subpath",
        "/System/Volumes/Preboot/Cryptexes/OS",
        "/System/Cryptexes/OS",
        "native denial evidence: OS cryptex resolved under /System/Cryptexes/OS",
    );
    let ledger = ledger_with_correction(entry);

    for (label, cell_root) in [
        ("equal to correction", "/System/Cryptexes/OS"),
        ("under correction", "/System/Cryptexes/OS/cell"),
        ("contains correction", "/System/Cryptexes"),
    ] {
        let inputs = CheckInputs {
            cell_root: cell_root.to_string(),
            payload_root: format!("{cell_root}/payload"),
            inputs_dir: format!("{cell_root}/inputs"),
            helper: "/private/var/folders/xy/T/brokkr-seatbelt-probe-1/bin/seatbelt-probe-helper"
                .to_string(),
        };
        let refusals = validate_inputs(&inputs, &ledger).expect_err(label);
        assert!(
            refusals.iter().any(|refusal| matches!(
                refusal,
                CheckRefusal::Input {
                    rule: "system-library-overlap",
                    ..
                }
            )),
            "{label}: expected system-library-overlap refusal, got {}",
            render_refusals(&refusals)
        );
    }
}

#[test]
fn non_canonical_noop_non_path_and_misplaced_corrections_are_refused() {
    let inputs = fixed_inputs();

    for (label, resolved) in [
        ("dotdot traversal", "/System/Library/../Users"),
        ("trailing slash", "/System/Cryptexes/OS/"),
        ("relative path", "System/Library"),
    ] {
        let entry = corrected_entry("subpath", "/System/Library", resolved, "evidence");
        let ledger = ledger_with_correction(entry.clone());
        assert_refused_in_stages_1_and_3(label, &entry, &ledger, &inputs);
    }

    let noop = corrected_entry("subpath", "/System/Library", "/System/Library", "evidence");
    let mut noop_refusals = Vec::new();
    check_baseline_anchor(&noop, &mut noop_refusals);
    assert_system_library_refusal("noop correction", "check_baseline_anchor", &noop_refusals);

    let non_path = corrected_entry(
        "sysctl-name",
        "/System/Volumes/Preboot/Cryptexes/OS",
        "/System/Cryptexes/OS",
        "evidence",
    );
    let mut non_path_refusals = Vec::new();
    check_baseline_anchor(&non_path, &mut non_path_refusals);
    assert!(
        non_path_refusals.iter().any(|refusal| matches!(
            refusal,
            CheckRefusal::AnchorTarget {
                kind: "system library",
                ..
            }
        )),
        "{}",
        render_refusals(&non_path_refusals)
    );

    let misplaced = LedgerEntry {
        unit: unit("file-read*", "subpath", "/usr/bin"),
        class: LedgerClass::Baseline(Baseline {
            kind: BaselineKind::HandsElement(HandsElement::Toolchain),
            justification: "toolchain".to_string(),
            correction: Some(SystemLibraryCorrection {
                replaces: "/System/Library".to_string(),
                resolved: "/System/Cryptexes/OS".to_string(),
                evidence: "misplaced".to_string(),
            }),
        }),
    };
    let mut misplaced_refusals = Vec::new();
    check_baseline_anchor(&misplaced, &mut misplaced_refusals);
    assert_system_library_refusal(
        "misplaced correction",
        "check_baseline_anchor",
        &misplaced_refusals,
    );
}

#[test]
fn bounded_mac_system_library_corrections_pass_both_stages_and_full_check() {
    let inputs = fixed_inputs();
    for (replaces, resolved) in [
        (
            "/System/Volumes/Preboot/Cryptexes/OS",
            "/System/Cryptexes/OS",
        ),
        (
            "/System/Volumes/Preboot/Cryptexes/OS",
            "/System/Volumes/Preboot/Cryptexes/OS/System/Library",
        ),
        ("/System/Library", "/System/Library/Frameworks"),
    ] {
        let entry = corrected_entry("subpath", replaces, resolved, "native denial evidence");
        let ledger = ledger_with_correction(entry.clone());

        validate_inputs(&inputs, &ledger).unwrap_or_else(|e| {
            panic!(
                "validate_inputs failed for {resolved}: {}",
                render_refusals(&e)
            )
        });
        let mut stage3 = Vec::new();
        check_baseline_anchor(&entry, &mut stage3);
        assert!(
            stage3.is_empty(),
            "check_baseline_anchor failed for {resolved}: {}",
            render_refusals(&stage3)
        );
        let profile = render_candidate_profile(&ledger, &inputs);
        check_startup_candidate(&profile, &ledger, &STARTUP_NEGATIVE_ALLOWANCES, &inputs)
            .unwrap_or_else(|e| {
                panic!(
                    "check_startup_candidate failed for {resolved}: {}",
                    render_refusals(&e)
                )
            });
    }
}
