use super::*;

/// A settled DSH launch over a synthetic store and a synthetic child, so
/// the Pass C confirmation cases drive production's own
/// `invoke_dsh_launch` without an installed provider.
#[cfg(unix)]
pub(in crate::adapters) fn dsh_stream_launch(
    shim: &std::path::Path,
    root: &std::path::Path,
    rejoining: Option<&str>,
    first_seq: Option<u64>,
) -> DshLaunch {
    DshLaunch {
        git_config: None,
        command: vec![shim.to_string_lossy().into_owned()],
        rejoining: rejoining.map(str::to_string),
        refusal: None,
        observed: Some("0.1.5-rc.1".to_string()),
        wrapper_digest: Some("a".repeat(64)),
        stream_mode: Some(DshStreamMode::LegacyPlugin),
        effortless: false,
        facts: crate::hands::GitFacts::default(),
        staged: None,
        first_seq,
        engine_file: None,
        locator: "seat".to_string(),
        root: root.to_path_buf(),
        persistence_home: dsh_planted_home(root).path().to_path_buf(),
        workdir: ".".to_string(),
        overlay: dsh_seat_overlay_with(None, None, root, None, None).unwrap(),
        home: dsh_planted_home(root),
        hands: None,
    }
}

/// The operator home a seat's `root` was planted under
/// ([`plant_dsh_session`]), given by the caller's own path and never read
/// from the process's `HOME`, which another test may hold away (#1224).
#[cfg(unix)]
fn dsh_planted_home(root: &std::path::Path) -> crate::transcript::DshHome {
    let home = root.parent().expect("a seat root is planted under a home");
    crate::transcript::DshHome::Operator(home.to_path_buf())
}

/// [`dsh_stream_launch`] with no recorded digest and no `--effort` pin.
#[cfg(unix)]
pub(super) fn dsh_effortless_launch(shim: &std::path::Path, root: &std::path::Path) -> DshLaunch {
    DshLaunch {
        wrapper_digest: None,
        effortless: true,
        ..dsh_stream_launch(shim, root, None, None)
    }
}
