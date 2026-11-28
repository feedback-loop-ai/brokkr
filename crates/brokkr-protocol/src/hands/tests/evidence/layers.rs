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
    let alias = line(40, "8:1", RUN_STATES, "/srv/states");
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
        Ok((
            PathBuf::from("/srv/states/k/scratch/up"),
            known(Path::new("/srv/states/k/scratch/up")),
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
    let descendant = line(41, "8:1", &format!("{RUN_STATES}/k/up"), "/mnt/layers/up");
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
    let parent_bind = line(42, "8:1", "/home/u/.local/state/brokkr", "/srv/parent");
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

    let other_dev = line(43, "8:2", &format!("{RUN_STATES}/k/scratch"), "/data");
    let unrelated = line(44, "8:1", "/home/u/src", "/srv/src");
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

    // Stacked records at `/srv/stack`: last record in table order (top) decides.
    let stack_alias = line(45, "8:1", RUN_STATES, "/srv/stack");
    let stack_unrelated = line(46, "8:1", "/home/u/src", "/srv/stack");
    let stack_ov = overlay("/w/sub", &writes("/srv/stack/k/up", "/wk"));
    assert_eq!(
        verdict(
            &own,
            &[
                stack_alias.clone(),
                stack_unrelated.clone(),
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
            &[stack_unrelated, stack_alias, stack_ov],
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
