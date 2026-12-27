use super::{ResumePin, ResumeVersion};

fn pin(applies_to: &str, semver_compatible: bool) -> ResumePin {
    ResumePin {
        applies_to: applies_to.into(),
        semver_compatible,
    }
}

/// The note of a compatible rejoin, or the verdict's own word.
fn judged(pin: &ResumePin, observed: &str, originating: Option<&str>) -> String {
    match pin.judge(observed, originating) {
        ResumeVersion::Measured => "measured".into(),
        ResumeVersion::Compatible(note) => note.to_string(),
        ResumeVersion::Unverified => "unverified".into(),
    }
}

#[test]
fn a_declared_range_admits_later_releases_of_the_measured_major() {
    let claude = pin("2.1.336", true);
    for (observed, originating, verdict) in [
        ("2.1.336", Some("2.1.336"), "measured"),
        (
            "2.1.356",
            Some("2.1.336"),
            "unmeasured harness 2.1.356 (measured 2.1.336, root 2.1.336)",
        ),
        (
            "2.1.356",
            Some("2.1.356"),
            "unmeasured harness 2.1.356 (measured 2.1.336, root 2.1.356)",
        ),
        // The installed version is the measured one; the root's is not.
        (
            "2.1.336",
            Some("2.1.340"),
            "unmeasured harness 2.1.336 (measured 2.1.336, root 2.1.340)",
        ),
        // Numbers order as numbers: as text "2.10.0" is below "2.9.0".
        (
            "2.10.0",
            Some("2.9.0"),
            "unmeasured harness 2.10.0 (measured 2.1.336, root 2.9.0)",
        ),
    ] {
        assert_eq!(
            judged(&claude, observed, originating),
            verdict,
            "{observed} over {originating:?}"
        );
    }
}

#[test]
fn a_version_outside_the_range_is_unverified_on_either_side() {
    let claude = pin("2.1.336", true);
    for outside in [
        "2.1.335",
        "2.0.999",
        "1.9.999",
        "3.0.0",
        "0.2.2",
        "2.1.356-rc.1",
        "2.1.356+build.7",
        "2.1",
        "2.1.356.1",
        "2.1.0356",
        "2.1.+356",
        "2.1.",
        "2.1.99999999999999999999",
        "v2.1.356",
        "",
    ] {
        assert_eq!(
            claude.judge(outside, Some("2.1.336")),
            ResumeVersion::Unverified,
            "installed {outside:?}"
        );
        assert_eq!(
            claude.judge("2.1.336", Some(outside)),
            ResumeVersion::Unverified,
            "root {outside:?}"
        );
    }
}

#[test]
fn a_root_of_unknown_version_is_taken_by_the_measured_version_alone() {
    let claude = pin("2.1.336", true);
    assert_eq!(claude.judge("2.1.336", None), ResumeVersion::Measured);
    assert_eq!(claude.judge("2.1.356", None), ResumeVersion::Unverified);
}

/// Major 0 and prereleases promise nothing, and neither does a shape that
/// declares no range, so each is held to exact equality.
#[test]
fn versions_without_a_semver_promise_stay_exact() {
    for (measured, declared, later) in [
        ("0.179.0", true, "0.179.1"),
        ("0.2.2-rc.5", true, "0.2.2-rc.6"),
        ("2.1.336-rc.1", true, "2.1.336"),
        ("2.1.336", false, "2.1.356"),
    ] {
        let exact = pin(measured, declared);
        assert_eq!(
            exact.judge(measured, Some(measured)),
            ResumeVersion::Measured,
            "{measured}"
        );
        assert_eq!(
            exact.judge(later, Some(later)),
            ResumeVersion::Unverified,
            "{measured} -> {later}"
        );
        assert_eq!(
            exact.judge(measured, Some(later)),
            ResumeVersion::Unverified,
            "{measured} over {later}"
        );
    }
}
