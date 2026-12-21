//! Unboxed ordinary work through the pins for every corpus layout whose
//! expectation is `Arms` (design DD15; task 7.2). Each operation is the
//! shared table's own script and host postcondition, followed by a clean
//! pinned close.

use std::collections::BTreeSet;

use super::*;
use crate::hands::git::corpus::{expect, operations, Expect, Layout};
use crate::hands::HandsBoundary;

fn git_lfs_present() -> bool {
    std::process::Command::new("git")
        .args(["lfs", "version"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[test]
fn every_arms_layout_runs_its_exact_operation_table_through_the_pins() {
    let lfs = git_lfs_present();
    let mut expected = BTreeSet::new();
    let mut executed = BTreeSet::new();
    let mut skipped = Vec::new();
    for &layout in Layout::ALL {
        let boundary = HandsBoundary::Container;
        let ops = operations(layout, boundary);
        if matches!(expect(layout, boundary), Expect::RefusedAtArm(_)) {
            assert!(
                ops.is_empty(),
                "{layout:?}: refused layouts carry no operations"
            );
            continue;
        }
        assert!(
            matches!(expect(layout, boundary), Expect::Arms),
            "{layout:?}: unboxed layouts arm"
        );
        for &operation in ops {
            let key = (format!("{layout:?}"), operation.name());
            expected.insert(key.clone());
            if operation.requires_git_lfs() && !lfs {
                skipped.push(key);
                continue;
            }
            let fixture = layout.build();
            let git = GitEnvironment::from(&fixture);
            let pins = GitPins::arm_in(&fixture.repo, GitPinTrust::Namespace, &git)
                .unwrap_or_else(|error| panic!("{layout:?} arm: {error}"));
            let script = operation.script(layout, &fixture).join("\n");
            let status = std::process::Command::new("sh")
                .arg("-c")
                .arg(&script)
                .current_dir(&fixture.repo)
                .env_clear()
                .status()
                .unwrap();
            assert!(
                status.success(),
                "{layout:?} {}: script exited {status:?}\n{script}",
                operation.name()
            );
            operation.verify(layout, &fixture, boundary);
            pins.verify_entry()
                .unwrap_or_else(|error| panic!("{layout:?} {} close: {error}", operation.name()));
            executed.insert(key);
        }
    }
    let applicable: BTreeSet<_> = expected
        .iter()
        .filter(|pair| !skipped.contains(pair))
        .cloned()
        .collect();
    assert_eq!(executed, applicable, "executed pairs differ from the table");
    assert_eq!(
        skipped.len(),
        expected.len() - applicable.len(),
        "only the missing git-lfs operation may be skipped"
    );
}
