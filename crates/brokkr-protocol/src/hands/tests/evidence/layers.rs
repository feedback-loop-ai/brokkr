//! #1091 ar21, H4b: observed overlay layers in the judged set are placed in
//! the mount table and refused when their place shows `run-states` or its
//! chain, whatever their spelling.

use super::*;
use crate::hands::sealed::bound::Places;

fn overlaid_run_states(point: &str, layer: &str) -> Result<(), Unprotected> {
    Err(Unprotected::OverlaidRunStates {
        point: point.into(),
        layer: layer.into(),
        root: RUN_STATES.into(),
    })
}

/// #1091 ar21, H4b: bind aliases of `run-states`, of its descendants, and of
/// its parent refuse in the verdict naming the spelled layer as the table
/// shows it. Removal control: drop `run_states.places.shows` from
/// `judge_run_states_layer`, and `adv_probe_alias_layer` is admitted.
#[test]
fn a_judged_overlay_layer_placed_inside_run_states_through_an_alias_refuses() {
    let own = line(21, "8:1", "/", "/");

    // Adversarial probe `adv_probe_alias_layer`.
    let alias = child_line(40, 21, "8:1", RUN_STATES, "/srv/states");
    let ov = overlay(
        "/w/sub",
        &writes("/srv/states/k/scratch/up", "/srv/states/k/scratch/work"),
    );
    assert_eq!(
        verdict(&own, &[alias.clone(), ov], ROOT, &SOURCES),
        overlaid_run_states("/w/sub", "/srv/states/k/scratch/up")
    );

    // Symlink spelling into a bind alias: where placement decides, the refusal
    // names the spelled layer as the table shows it.
    let layers = [(
        "/srv/link/up",
        Ok(seen_layer(
            "/srv/states/k/scratch/up",
            known(Path::new("/srv/states/k/scratch/up")),
            Contained::Mount(40),
        )),
    )];
    let obs_link = Observe {
        layers: &layers,
        ..Observe::default()
    };
    assert_eq!(
        judge(
            &[
                own.clone(),
                alias,
                overlay("/w/sub", &writes("/srv/link/up", "/wk")),
            ],
            ROOT,
            &SOURCES,
            &obs_link,
        ),
        overlaid_run_states("/w/sub", "/srv/link/up")
    );

    // Correctness variant: bind of a descendant `<run-states>/k/up` at `/mnt/layers/up`.
    let descendant = child_line(
        41,
        21,
        "8:1",
        &format!("{RUN_STATES}/k/up"),
        "/mnt/layers/up",
    );
    assert_eq!(
        verdict(
            &own,
            &[
                descendant,
                overlay("/w/sub", &writes("/mnt/layers/up", "/wk")),
            ],
            ROOT,
            &SOURCES,
        ),
        overlaid_run_states("/w/sub", "/mnt/layers/up")
    );

    // Bind of run-states' parent at `/srv/parent`, upperdir inside run-states through it.
    let parent_bind = child_line(42, 21, "8:1", "/home/u/.local/state/brokkr", "/srv/parent");
    assert_eq!(
        verdict(
            &own,
            &[
                parent_bind,
                overlay("/w/sub", &writes("/srv/parent/run-states/k/up", "/wk")),
            ],
            ROOT,
            &SOURCES,
        ),
        overlaid_run_states("/w/sub", "/srv/parent/run-states/k/up")
    );
}

/// #1091 ar21, H4b: another device with matching `within` and an unrelated
/// bind on the same device pass; stacked records at one mount point follow
/// the top (last) record; an unmapped canonical layer refuses as `Unmapped`;
/// and `confirm_mounts_with` refuses an unmapped `run-states` chain.
#[test]
fn a_judged_overlay_layer_respects_device_stacking_and_unmapped_tables() {
    let own = line(21, "8:1", "/", "/");

    let other_dev = child_line(43, 21, "8:2", &format!("{RUN_STATES}/k/scratch"), "/data");
    let unrelated = child_line(44, 21, "8:1", "/home/u/src", "/srv/src");
    assert_eq!(
        verdict(
            &own,
            &[
                other_dev,
                overlay("/w/sub", &writes("/data/up", "/data/work")),
            ],
            ROOT,
            &SOURCES,
        ),
        Ok(())
    );
    assert_eq!(
        verdict(
            &own,
            &[
                unrelated,
                overlay("/w/sub", &writes("/srv/src/up", "/srv/src/work")),
            ],
            ROOT,
            &SOURCES,
        ),
        Ok(())
    );

    // Stacked records at `/srv/stack`: top record has the earlier one as parent.
    let stack_ov = overlay("/w/sub", &writes("/srv/stack/k/up", "/wk"));
    assert_eq!(
        verdict(
            &own,
            &[
                child_line(45, 21, "8:1", RUN_STATES, "/srv/stack"),
                child_line(46, 45, "8:1", "/home/u/src", "/srv/stack"),
                stack_ov.clone(),
            ],
            ROOT,
            &SOURCES,
        ),
        Ok(())
    );
    assert_eq!(
        verdict(
            &own,
            &[
                child_line(45, 21, "8:1", "/home/u/src", "/srv/stack"),
                child_line(46, 45, "8:1", RUN_STATES, "/srv/stack"),
                stack_ov,
            ],
            ROOT,
            &SOURCES,
        ),
        overlaid_run_states("/w/sub", "/srv/stack/k/up")
    );

    // Canonical layer held by no record in the table refuses as Unmapped.
    let root_records = super::super::namespace::sources::host::records(&table(&[own]), 64).unwrap();
    let rs = Path::new(RUN_STATES);
    let places = Places::of(rs, rs, &root_records, |_| Contained::Mount(21)).unwrap();
    let only_w = line(21, "8:1", "/w", "/w");
    let unmapped_ov = overlay("/w/sub", &writes("/elsewhere/up", "/elsewhere/work"));
    let obs_places = Observe {
        run_states_places: Some(&places),
        ..Observe::default()
    };
    assert_eq!(
        judge(&[only_w, unmapped_ov], ROOT, &["/w"], &obs_places),
        Err(Unprotected::Unmapped("/elsewhere/up".into()))
    );

    // `confirm_mounts_with` refuses as `Unmapped` when `run-states` cannot be placed.
    let (_dir, dir_root, work) = fixture();
    let artifacts = library(&work);
    let home = made(&dir_root, "home");
    let protected = Protected::observe(&artifacts, &work).unwrap();
    let expected = crate::hands::sealed::kept_root(&home);
    assert_eq!(
        protected.confirm_mounts_with(&home, |_| Contained::Unnamed),
        Err(Unprotected::Unmapped(expected))
    );
}

/// #1091 ar22, H6b: observed overlay layers are placed by their own observed
/// mount id through `placed_id` and cross-checked against `resolve_record`.
/// Covers `adv21_probe_shadowed_child_verdict`, correctness's `/mnt/layers`
/// variant, two records stacked at `/`, an unshadowed deeper child, and
/// disagreement or unobserved/unnamed/unmapped layer mounts. Removal control:
/// put the flat deepest-prefix rule back in `judge_run_states_layer`, and
/// `adv21_probe_shadowed_child_verdict` is admitted.
#[test]
fn observed_layer_placement_follows_mount_walk_and_refuses_disagreement() {
    let own = child_line(21, 0, "8:1", "/", "/");

    // Adversarial probe `adv21_probe_shadowed_child_verdict`: 6 at `/srv`
    // (parent 21) shadows 5 at `/srv/run-states` (parent 21).
    let hidden_tmpfs = "5 21 0:40 / /srv/run-states rw,relatime - tmpfs tmpfs rw".to_string();
    let cover_srv = child_line(6, 21, "8:1", "/home/u/.local/state/brokkr", "/srv");
    let probe_ov = overlay(
        "/w/sub",
        &writes("/srv/run-states/k/up", "/srv/run-states/k/work"),
    );
    assert_eq!(
        verdict(
            &own,
            &[hidden_tmpfs.clone(), cover_srv.clone(), probe_ov.clone()],
            ROOT,
            &SOURCES,
        ),
        overlaid_run_states("/w/sub", "/srv/run-states/k/up")
    );

    // Unshadowed deeper child (5 has parent 6): resolves to tmpfs 5, admitted.
    let unshadowed_tmpfs = "5 6 0:40 / /srv/run-states rw,relatime - tmpfs tmpfs rw".to_string();
    assert_eq!(
        verdict(
            &own,
            &[cover_srv.clone(), unshadowed_tmpfs, probe_ov.clone()],
            ROOT,
            &SOURCES,
        ),
        Ok(())
    );

    // Correctness's `/mnt/layers` variant: child 3 at `/mnt/layers/k` (parent 2, 8:2)
    // shadowed by 4 stacked over 2 at `/mnt/layers` (parent 2, binding run-states).
    let base_layers = child_line(2, 21, "8:3", "/", "/mnt/layers");
    let hidden_child = child_line(3, 2, "8:2", "/", "/mnt/layers/k");
    let cover_layers = child_line(4, 2, "8:1", RUN_STATES, "/mnt/layers");
    let mnt_ov = overlay("/w/sub", &writes("/mnt/layers/k/up", "/mnt/layers/k/work"));
    assert_eq!(
        verdict(
            &own,
            &[base_layers, hidden_child, cover_layers, mnt_ov],
            ROOT,
            &SOURCES,
        ),
        overlaid_run_states("/w/sub", "/mnt/layers/k/up")
    );

    // Two records stacked at `/`: top record (21, parent 1) decides.
    let bottom_root = child_line(1, 0, "8:2", "/", "/");
    let top_root = child_line(21, 1, "8:1", "/", "/");
    let top_ov = overlay("/w/sub", &writes("/u", "/wk"));
    assert_eq!(
        verdict(&bottom_root, &[top_root, top_ov], ROOT, &SOURCES),
        Ok(())
    );
}

/// #1091 ar22, H6b: an observed layer whose mount id disagrees with the
/// mount-table walk, is unobserved or unnamed, or sits in a table without a
/// single root refuses fail-closed.
#[test]
fn observed_layer_placement_refuses_disagreement_and_unproved_mounts() {
    let own = child_line(21, 0, "8:1", "/", "/");
    let hidden_tmpfs = "5 21 0:40 / /srv/run-states rw,relatime - tmpfs tmpfs rw".to_string();
    let cover_srv = child_line(6, 21, "8:1", "/home/u/.local/state/brokkr", "/srv");
    let probe_ov = overlay(
        "/w/sub",
        &writes("/srv/run-states/k/up", "/srv/run-states/k/work"),
    );

    // Observed mount id disagrees with the walk (observed 5, walk names 6): refused as Unmapped.
    let disagree = [(
        "/srv/run-states/k/up",
        Ok(seen_layer(
            "/srv/run-states/k/up",
            known(Path::new("/srv/run-states/k/up")),
            Contained::Mount(5),
        )),
    )];
    let obs_disagree = Observe {
        layers: &disagree,
        ..Observe::default()
    };
    assert_eq!(
        judge(
            &[own.clone(), hidden_tmpfs, cover_srv, probe_ov],
            ROOT,
            &SOURCES,
            &obs_disagree,
        ),
        Err(Unprotected::Unmapped("/srv/run-states/k/up".into()))
    );

    // Unobserved mount on layer -> Unprotected::Unobserved; Unnamed -> Unprotected::Unmapped.
    let denied = std::io::ErrorKind::PermissionDenied;
    let unobserved = [(
        "/u",
        Ok(seen_layer(
            "/u",
            known(Path::new("/u")),
            Contained::Unobserved(denied),
        )),
    )];
    assert_eq!(
        judge(
            &[own.clone(), overlay("/w/sub", &writes("/u", "/wk"))],
            ROOT,
            &SOURCES,
            &Observe {
                layers: &unobserved,
                ..Observe::default()
            },
        ),
        Err(Unprotected::Unobserved("/u".into(), denied))
    );
    let unnamed = [(
        "/u",
        Ok(seen_layer("/u", known(Path::new("/u")), Contained::Unnamed)),
    )];
    assert_eq!(
        judge(
            &[own.clone(), overlay("/w/sub", &writes("/u", "/wk"))],
            ROOT,
            &SOURCES,
            &Observe {
                layers: &unnamed,
                ..Observe::default()
            },
        ),
        Err(Unprotected::Unmapped("/u".into()))
    );

    // Table with two roots at `/` (placed_id succeeds on 21, walk finds no single root): Unmapped.
    let root_records =
        super::super::namespace::sources::host::records(&table(std::slice::from_ref(&own)), 64)
            .unwrap();
    let rs = Path::new(RUN_STATES);
    let places = Places::of(rs, rs, &root_records, |_| Contained::Mount(21)).unwrap();
    let second_root = child_line(22, 0, "8:2", "/", "/");
    let two_root_layer = [(
        "/u",
        Ok(seen_layer(
            "/u",
            known(Path::new("/u")),
            Contained::Mount(21),
        )),
    )];
    assert_eq!(
        judge(
            &[own, second_root, overlay("/w/sub", &writes("/u", "/wk"))],
            ROOT,
            &SOURCES,
            &Observe {
                layers: &two_root_layer,
                run_states_places: Some(&places),
                ..Observe::default()
            },
        ),
        Err(Unprotected::Unmapped("/u".into()))
    );
}

/// #1091 ar22, L1: one parser owns written-layer pairing and decoding for both
/// `written` (verdict path) and `written_layers` (table path). An `upperdir`
/// without a `workdir` refuses on both paths, and dropping the `paired` guard
/// from `parse_written` admits it on both.
#[test]
fn an_upperdir_without_workdir_refuses_on_both_overlay_paths() {
    use crate::hands::evidence::options::{written, written_layers};

    let unpaired: Vec<Vec<u8>> = ["rw", "lowerdir=/l", "upperdir=/tmp/up"]
        .into_iter()
        .map(|s| s.as_bytes().to_vec())
        .collect();
    assert_eq!(written(&unpaired), None);
    assert_eq!(written_layers(&unpaired), None);

    // End-to-end verdict path refuses as Unparsed.
    let own = child_line(21, 0, "8:1", "/", "/");
    assert_eq!(
        verdict(
            &own,
            &[overlay("/w/sub", "rw,lowerdir=/l,upperdir=/tmp/up")],
            ROOT,
            &SOURCES,
        ),
        Err(Unprotected::Unparsed("/w/sub".into()))
    );
}
