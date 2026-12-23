//! The follow-ups of #1052 part 1 (#1056): the 0.2.2 judge refuses a
//! common hands row left enabled, directly and by its id, and the two
//! version tables name the same measured releases both ways. And
//! 0.2.2-rc.5 and 0.3.0-rc.4 are measured releases, each with its own
//! composed set and overlay.

use super::super::composition::{
    judge, rows, Composition, ADDED_0_2_2, ADDED_0_2_2_RC5, ADDED_0_3_0_RC4, MEASURED_COMPOSITION,
    REMOVED_0_2_2, REMOVED_0_2_2_RC5, REMOVED_0_3_0_RC4,
};
use super::super::route_overlay::{self, Overlay, Refused};
use super::super::{hands_rows, measured, Mode, Refusal, Release, MEASURED_VERSIONS};
#[cfg(unix)]
use super::{dump_of, measured_dump_0_2_2};
use super::{s, server_row, MEASURED_HEAD};

/// 0.2.2-rc.5's measured 102 rows: 0.2.2-rc.1's set with rc.5's own delta.
#[cfg(unix)]
fn measured_rows_0_2_2_rc5() -> Vec<(&'static str, &'static str)> {
    let mut rows: Vec<(&str, &str)> = MEASURED_COMPOSITION
        .into_iter()
        .filter(|row| !REMOVED_0_2_2.contains(row) && !REMOVED_0_2_2_RC5.contains(row))
        .collect();
    rows.extend(ADDED_0_2_2);
    rows.extend(ADDED_0_2_2_RC5);
    rows
}

/// [`measured_rows_0_2_2_rc5`] as a seat's `--dump-config` writes them,
/// every pinned row disabled.
#[cfg(unix)]
fn measured_dump_0_2_2_rc5() -> String {
    dump_of(Release::V0_2_2Rc5, &measured_rows_0_2_2_rc5())
}

/// 0.3.0-rc.4's measured 107 rows as a seat's `--dump-config` writes them:
/// the 106 of a plain dump and Brokkr's hands row, every pinned row
/// disabled and `agent-preset-registry` spelling its `disabled: false`.
#[cfg(unix)]
fn measured_dump_0_3_0_rc4() -> String {
    let mut rows = measured_rows_0_2_2_rc5();
    rows.retain(|row| !REMOVED_0_3_0_RC4.contains(row));
    rows.extend(ADDED_0_3_0_RC4);
    let preset = "  name: '@deepseek-ai/dsh-agent-preset-registry'\n";
    dump_of(Release::V0_3_0Rc4, &rows).replace(preset, &format!("{preset}  disabled: false\n"))
}

/// 0.2.2-rc.5's composed tree is admitted: 0.2.2-rc.1's set plus the two
/// team rows, `deepseek-account` under its new package, and Brokkr's
/// hands row; the team host row stays enabled and its tool row is pinned.
#[cfg(unix)]
#[test]
fn a_0_2_2_rc5_tree_is_admitted() {
    assert_eq!(
        ADDED_0_2_2_RC5,
        [
            ("agent-team", "@deepseek-ai/dsh-agent-team"),
            ("tool-agent-team", "@deepseek-ai/dsh-tool-agent-team"),
            ("deepseek-account", "@deepseek-ai/dsh-deepseek-account"),
        ]
    );
    assert_eq!(
        REMOVED_0_2_2_RC5,
        [(
            "deepseek-account",
            "@deepseek-ai/dsh-deepseek-account-platform"
        )]
    );
    let parsed = rows(measured_dump_0_2_2_rc5().as_bytes()).unwrap();
    assert_eq!(parsed.len(), 102);
    let state = |id: &str| {
        parsed
            .iter()
            .find(|row| row.id == id)
            .map(|row| row.disabled)
    };
    assert_eq!(state("agent-team"), Some(false));
    assert_eq!(state("tool-agent-team"), Some(true));
    assert_eq!(state("tool-executor-ptc"), Some(true));
    assert_eq!(judge(Release::V0_2_2Rc5, &parsed), Ok(()));
}

/// Each release admits only its own set: a 0.2.2-rc.1 tree carrying an
/// rc.5 row is refused naming 0.2.2-rc.1, and an rc.5 tree carrying the
/// old `deepseek-account` package is refused naming 0.2.2-rc.5.
#[cfg(unix)]
#[test]
fn a_0_2_2_rc5_row_is_refused_under_another_release() {
    for (id, name) in ADDED_0_2_2_RC5 {
        let mut dump = measured_dump_0_2_2();
        dump.push_str(&format!("- id: {id}\n  name: '{name}'\n  disabled: true\n"));
        let dump = dump.replace(
            "- id: deepseek-account\n  name: '@deepseek-ai/dsh-deepseek-account-platform'\n",
            "",
        );
        assert_eq!(
            judge(Release::V0_2_2, &rows(dump.as_bytes()).unwrap()).err(),
            Some(Composition::Unmeasured {
                id: id.into(),
                name: name.into(),
                release: "0.2.2-rc.1",
            }),
            "{id}"
        );
    }
    let old = "- id: deepseek-account\n  name: '@deepseek-ai/dsh-deepseek-account-platform'\n";
    let dump = measured_dump_0_2_2_rc5().replace(
        "- id: deepseek-account\n  name: '@deepseek-ai/dsh-deepseek-account'\n",
        old,
    );
    assert_eq!(
        judge(Release::V0_2_2Rc5, &rows(dump.as_bytes()).unwrap()).err(),
        Some(Composition::Unmeasured {
            id: "deepseek-account".into(),
            name: "@deepseek-ai/dsh-deepseek-account-platform".into(),
            release: "0.2.2-rc.5",
        })
    );
}

/// An rc.5 tree whose agent-team tool row is switched on is refused by
/// its id: the overlay pins it, so a profile enabling it cannot survive.
#[cfg(unix)]
#[test]
fn a_0_2_2_rc5_tree_with_the_team_tool_enabled_is_refused() {
    let mut parsed = rows(measured_dump_0_2_2_rc5().as_bytes()).unwrap();
    let team = parsed
        .iter_mut()
        .find(|row| row.id == "tool-agent-team")
        .expect("the measured rc.5 tree names the team tool row");
    team.disabled = false;
    assert_eq!(
        judge(Release::V0_2_2Rc5, &parsed).err(),
        Some(Composition::Enabled {
            id: "tool-agent-team".into(),
        })
    );
}

/// 0.2.2-rc.5 is named whole; its neighbours and the bare release are
/// not, and their refusal names every measured release.
#[test]
fn only_0_2_2_rc5_whole_is_the_new_release() {
    assert_eq!(Release::named("0.2.2-rc.5"), Some(Release::V0_2_2Rc5));
    for version in [
        "0.2.2-rc.2",
        "0.2.2-rc.3",
        "0.2.2-rc.4",
        "0.2.2",
        "0.2.2-rc.50",
    ] {
        assert_eq!(Release::named(version), None, "{version}");
        assert_eq!(
            measured(Some(version.into())),
            Err(Refusal::Unmeasured {
                observed: format!("dsh '{version}'")
            })
        );
    }
    assert_eq!(
        measured(Some("0.2.2-rc.4".into())).unwrap_err().to_string(),
        "refusing to invoke the dsh driver: dsh '0.2.2-rc.4' is not a dsh release its hands rows \
         were measured on (0.2.1-rc.2, 0.2.1-rc.3, 0.2.2-rc.1, 0.2.2-rc.5, 0.3.0-rc.4), and a tool \
         row nobody measured could stay enabled beside the box, so the seat is not served its \
         native tools (#896)"
    );
}

/// The rc.5 hands overlay is pinned byte for byte: the ten common rows,
/// the sandbox, the programmatic executor, then the team tool row and
/// Brokkr's server. The bounded reader requires the team pin on rc.5 and
/// refuses it on rc.1.
#[test]
fn the_0_2_2_rc5_overlay_is_pinned() {
    let args = s(&["hands"]);
    let pins =
        "- id: tool-executor-ptc\n  disabled: true\n- id: tool-agent-team\n  disabled: true\n";
    assert_eq!(
        hands_rows(Release::V0_2_2Rc5, Mode::ReadOnly, "/bin/brokkr", &args).unwrap(),
        format!(
            "{MEASURED_HEAD}read-only\n{pins}{}",
            server_row("/bin/brokkr", &args)
        )
    );
    let rc1 = format!("{MEASURED_HEAD}read-only\n- id: tool-executor-ptc\n  disabled: true\n");
    let missing = route_overlay::hands(rc1.as_bytes(), Release::V0_2_2Rc5);
    assert_eq!(
        missing,
        Err(Refused(Overlay::HandsRowMissing("tool-agent-team")))
    );
    let rc5 = format!("{MEASURED_HEAD}read-only\n{pins}");
    assert_eq!(
        route_overlay::hands(rc5.as_bytes(), Release::V0_2_2Rc5),
        Ok(())
    );
    assert_eq!(
        route_overlay::hands(rc5.as_bytes(), Release::V0_2_2),
        Err(Refused(Overlay::HandsRow("tool-agent-team".into())))
    );
}

/// A row neither rc.5's own delta nor 0.2.2-rc.1's set carries is refused
/// in an rc.5 tree, naming 0.2.2-rc.5: 0.2.1's `tool-subagent-list-agents`,
/// which 0.2.2 removed, is not inherited by the release that builds on it.
#[cfg(unix)]
#[test]
fn a_row_no_0_2_2_release_measured_is_refused_in_an_rc5_tree() {
    let (id, name) = REMOVED_0_2_2[0];
    let mut dump = measured_dump_0_2_2_rc5();
    dump.push_str(&format!("- id: {id}\n  name: '{name}'\n  disabled: true\n"));
    assert_eq!(
        judge(Release::V0_2_2Rc5, &rows(dump.as_bytes()).unwrap()).err(),
        Some(Composition::Unmeasured {
            id: id.into(),
            name: name.into(),
            release: "0.2.2-rc.5",
        })
    );
}

/// 0.3.0-rc.4's composed tree is admitted: 0.2.2-rc.5's set less three
/// rows and plus eight. The native registry, the tool calling the model is
/// still offered, stays enabled; the programmatic one, the team tool and
/// the upstream skills are disabled.
#[cfg(unix)]
#[test]
fn a_0_3_0_rc4_tree_is_admitted() {
    let package = |id: &'static str| (id, format!("@deepseek-ai/dsh-{id}"));
    assert_eq!(
        ADDED_0_3_0_RC4.map(|(id, name)| (id, name.to_string())),
        [
            "agent-preset-registry",
            "cli-account",
            "deepseek-auth",
            "session-data-persisted",
            "tool-registry-native",
            "tool-registry-ptc",
            "upstream-skills",
            "working-directory-context",
        ]
        .map(package)
    );
    assert_eq!(
        REMOVED_0_3_0_RC4.map(|(id, name)| (id, name.to_string())),
        [
            "tool-executor-native",
            "tool-executor-ptc",
            "tool-working-directory",
        ]
        .map(package)
    );
    let parsed = rows(measured_dump_0_3_0_rc4().as_bytes()).unwrap();
    let plain = parsed.iter().filter(|row| row.id != "brokkr-hands");
    assert_eq!((parsed.len(), plain.count()), (107, 106));
    let states = [
        "agent-preset-registry",
        "tool-registry-native",
        "agent-team",
        "tool-registry-ptc",
        "tool-agent-team",
        "upstream-skills",
    ]
    .map(|id| parsed.iter().any(|row| row.id == id && row.disabled));
    assert_eq!(states, [false, false, false, true, true, true]);
    assert_eq!(judge(Release::V0_3_0Rc4, &parsed), Ok(()));
}

/// Neither release admits the other's rows: each row 0.3.0-rc.4 removed,
/// and one no 0.2.2 release carried, is refused in its tree, and each row
/// it added is refused in a 0.2.2-rc.5 tree, naming the release judged.
#[cfg(unix)]
#[test]
fn a_0_3_0_rc4_tree_and_a_0_2_2_rc5_tree_refuse_each_others_rows() {
    let gone = REMOVED_0_3_0_RC4.into_iter().chain(REMOVED_0_2_2);
    let gone = gone.map(|row| (Release::V0_3_0Rc4, "0.3.0-rc.4", row));
    let new = ADDED_0_3_0_RC4.map(|row| (Release::V0_2_2Rc5, "0.2.2-rc.5", row));
    for (judged, release, (id, name)) in gone.chain(new) {
        let measured = match judged {
            Release::V0_3_0Rc4 => measured_dump_0_3_0_rc4(),
            _ => measured_dump_0_2_2_rc5(),
        };
        let tree = format!("{measured}- id: {id}\n  name: '{name}'\n  disabled: true\n");
        let refusal = Composition::Unmeasured {
            id: id.into(),
            name: name.into(),
            release,
        };
        assert_eq!(
            judge(judged, &rows(tree.as_bytes()).unwrap()),
            Err(refusal),
            "{id}"
        );
    }
}

/// Every row the 0.3.0-rc.4 overlay disables is one its judge requires
/// disabled: a tree that leaves any one of the thirteen enabled is refused
/// by that row's id.
#[cfg(unix)]
#[test]
fn a_0_3_0_rc4_tree_with_any_pinned_row_enabled_is_refused() {
    let measured = rows(measured_dump_0_3_0_rc4().as_bytes()).unwrap();
    for id in [
        "tool-bash",
        "tool-pwsh",
        "tool-jobs",
        "tool-fs",
        "tool-fs-search",
        "tool-skill",
        "tool-subagent",
        "tool-subagent-fork",
        "tool-workflow",
        "tool-web",
        "tool-registry-ptc",
        "tool-agent-team",
        "upstream-skills",
    ] {
        let mut tree = measured.clone();
        for row in tree.iter_mut().filter(|row| row.id == id) {
            row.disabled = false;
        }
        assert_eq!(
            judge(Release::V0_3_0Rc4, &tree),
            Err(Composition::Enabled { id: id.into() })
        );
    }
}

/// 0.3.0-rc.4 is named whole: its neighbours, the bare release and a
/// longer version that starts with it are measured nowhere.
#[test]
fn only_0_3_0_rc4_whole_is_that_release() {
    let observe = |version: &str| measured(Some(version.into()));
    assert_eq!(observe("0.3.0-rc.4"), Ok(Release::V0_3_0Rc4));
    for version in ["0.3.0-rc.3", "0.3.0-rc.5", "0.3.0-rc.40", "0.3.0", "0.3.1"] {
        let observed = format!("dsh '{version}'");
        assert_eq!(observe(version), Err(Refusal::Unmeasured { observed }));
    }
}

/// The 0.3.0-rc.4 hands overlay is pinned byte for byte: the ten common
/// rows, the sandbox, the three rows that release pins after it, and
/// Brokkr's server. It never names the executor row that release removed,
/// and the bounded reader refuses the block with any one pin left out.
#[test]
fn the_0_3_0_rc4_overlay_is_pinned() {
    let args = s(&["hands"]);
    let after = ["tool-registry-ptc", "tool-agent-team", "upstream-skills"];
    let block = |pins: &[&str]| {
        let pins = pins
            .iter()
            .map(|id| format!("- id: {id}\n  disabled: true\n"));
        format!(
            "{MEASURED_HEAD}workspace-write\n{}",
            pins.collect::<String>()
        )
    };
    let written = hands_rows(
        Release::V0_3_0Rc4,
        Mode::WorkspaceWrite,
        "/bin/brokkr",
        &args,
    );
    let server = server_row("/bin/brokkr", &args);
    assert_eq!(written, Ok(format!("{}{server}", block(&after))));
    for dropped in after {
        let kept: Vec<&str> = after.into_iter().filter(|id| *id != dropped).collect();
        assert_eq!(
            route_overlay::hands(block(&kept).as_bytes(), Release::V0_3_0Rc4),
            Err(Refused(Overlay::HandsRowMissing(dropped)))
        );
    }
}

/// A 0.2.2-rc.1 tree with one of the ten common hands rows switched on is
/// refused by the judge itself, naming that row: the ten are the rows the
/// release's own overlay pins disabled, not merely a side effect of the
/// fixture's generator.
#[cfg(unix)]
#[test]
fn a_0_2_2_tree_with_a_common_row_enabled_is_refused() {
    for id in ["tool-bash", "tool-fs"] {
        let mut parsed = rows(measured_dump_0_2_2().as_bytes()).unwrap();
        let row = parsed
            .iter_mut()
            .find(|row| row.id == id)
            .expect("the measured 0.2.2 tree names the common row");
        row.disabled = false;
        assert_eq!(
            judge(Release::V0_2_2, &parsed).err(),
            Some(Composition::Enabled { id: id.into() }),
            "{id}"
        );
    }
}

/// The measured-version table and the release variants' own version lists
/// name the same releases both ways: a version added to either table alone
/// is caught here, by name.
#[test]
fn the_version_tables_name_the_same_measured_releases_both_ways() {
    let listed: Vec<&str> = Release::ALL
        .into_iter()
        .flat_map(|release| release.versions().iter().copied())
        .collect();
    for version in &listed {
        assert!(
            MEASURED_VERSIONS.contains(version),
            "{version} is listed by a release but missing from MEASURED_VERSIONS"
        );
    }
    for version in MEASURED_VERSIONS {
        let named = Release::ALL
            .into_iter()
            .filter(|release| release.versions().contains(&version))
            .count();
        assert_eq!(
            named, 1,
            "{version} must be named by exactly one release, not {named}"
        );
    }
    assert_eq!(
        listed.len(),
        MEASURED_VERSIONS.len(),
        "both tables name the same number of versions: {listed:?}"
    );
}
