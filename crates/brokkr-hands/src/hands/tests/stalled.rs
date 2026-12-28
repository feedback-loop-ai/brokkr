//! A call whose working repository Git gives no answer of has no commit
//! identity to run under: every way a call runs refuses with that cause,
//! after one wait, before it starts anything.

use super::*;
use crate::hands::corpus::{stall_included_config, stalled, Layout, Ordinary};
use crate::hands::sealed::Masks;

/// Mutation: `Bounded::run`, `Passed::run` or `prepare_call` taking an
/// unanswered identity for an empty one.
#[test]
fn a_call_without_an_answered_identity_is_refused_with_the_cause() {
    let test =
        "hands::tests::stalled::a_call_without_an_answered_identity_is_refused_with_the_cause";
    if !brokkr_protocol::process::in_its_own_engine(test) {
        return;
    }
    let (_dir, root, work) = fixture();
    let spec = HandsSpec::default();
    // The reach is of a plain directory, so the identity is the first
    // question the stalled repository is asked.
    let reach = &sealed(&spec, &work, &root);
    let repository = Layout::Ordinary(Ordinary::Plain).build();
    let workdir = repository.repo.as_path();
    stall_included_config(workdir);
    let held = &Anchor::open(&root.join("session")).unwrap();
    let scratch = &held.below(Path::new("scratch")).unwrap();
    let ran = root.join("ran");
    let command = format!("touch '{}'", ran.display());
    let bounded = || {
        let bounded = super::super::call::Bounded {
            spec: &spec,
            workdir,
            artifacts: &root,
            sealed: reach,
            scratch,
            writes: held,
            identity: None,
            masks: Masks::Named,
        };
        let ran = bounded.run(Path::new("/bin/true"), &command, Duration::from_secs(5));
        ran.map(|_| ())
    };
    let argv = ["/bin/sh", "-c", &command].map(String::from);
    let passed = || {
        let passed = super::super::call::Passed {
            spec: &spec,
            workdir,
            artifacts: &root,
            sealed: reach,
            session: held,
            identity: None,
            bundle_root: None,
            masks: Masks::Named,
        };
        passed.run(Path::new("/bin/true"), &argv).map(|_| ())
    };
    let allowlist = EnvAllowlist::default();
    let session = root.join("container");
    let container = || run_container(&spec, workdir, &session, &allowlist, &argv).map(|_| ());
    type Call<'a> = &'a dyn Fn() -> Result<(), String>;
    let calls: [(&str, Call<'_>); 3] = [
        ("namespace", &bounded),
        ("namespace", &passed),
        ("container", &container),
    ];
    let canonical = workdir.canonicalize().unwrap();
    for (boundary, call) in calls {
        let refused = format!(
            "{boundary}: git gave no answer at '{}': git question reached its deadline",
            canonical.display()
        );
        assert_eq!(stalled(call), (Err(refused), 1));
    }
    assert!(!ran.exists());
}
