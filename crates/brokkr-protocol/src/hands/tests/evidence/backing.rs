//! #1091 ar21, M3 and H5: own-mount loop exemptions and block-device backing
//! walk through sysfs.

use super::*;

/// #1091 ar21, M3: the loop rule is skipped for exactly the evidence root's
/// own mount (`root.own`) and the mount holding `run-states` (`run_states.own`),
/// by mount id. Any other judged loop mount beneath a writable source still
/// refuses as `Unprotected::Stacked`. Removal control: remove the exemption in
/// `judge_local`, and the evidence root's own loop mount at `/w` refuses as
/// `Stacked("/w")`.
#[test]
fn the_two_own_mounts_are_exempt_from_the_loop_rule() {
    let root_fs = line(1, "8:1", "/", "/");

    // Worktree on an ext4 loop image at 7:3 (`21 1 7:3 / /w`), outside every
    // writable source, as the evidence root's own mount: admitted as at f7a1a8017.
    let loop_evidence_own = line(21, "7:3", "/", "/w");
    assert_eq!(
        verdict(
            &loop_evidence_own,
            std::slice::from_ref(&root_fs),
            ROOT,
            &["/s/rw"]
        ),
        Ok(())
    );

    // Evidence root's own loop mount also holding the writable worktree `/w`: admitted.
    assert_eq!(
        verdict(
            &loop_evidence_own,
            std::slice::from_ref(&root_fs),
            ROOT,
            &["/w"]
        ),
        Ok(())
    );

    // Run-states's own mount on a loop device (mount 22 on 7:4), holding private
    // HOME/TMPDIR writable sources under run-states: admitted.
    let own = line(21, "8:1", "/", "/");
    let loop_run_states = line(22, "7:4", "/", RUN_STATES);
    let p_home = format!("{RUN_STATES}/k/hands/home");
    assert_eq!(
        verdict(
            &own,
            std::slice::from_ref(&loop_run_states),
            ROOT,
            &["/w", p_home.as_str()],
        ),
        Ok(())
    );

    // Unknown filesystem (vfat) on the evidence root's own loop mount with a
    // matching block device: admitted (own mount skips the loop rule).
    let vfat_own = "21 1 7:3 / /w rw,relatime - vfat /dev/loop3 rw".to_string();
    let obs_vfat = Observe {
        blocks: &[("/dev/loop3", Block::Device((7, 3)))],
        ..Observe::default()
    };
    assert_eq!(
        judge(&[root_fs, vfat_own], ROOT, &["/s/rw"], &obs_vfat),
        Ok(())
    );

    // A loop mount beneath a writable source that is neither `root.own` nor
    // `run_states.own` still refuses as `Stacked`.
    let other_loop = line(30, "7:5", "/", "/w/img");
    assert_eq!(
        verdict(&own, &[loop_run_states, other_loop], ROOT, &SOURCES),
        Err(Unprotected::Stacked("/w/img".into()))
    );
}

/// #1091 ar21, L3: `refuse_loop` names every `BlockExt` variant explicitly
/// through `Facts::block_ext`, refusing an omitted major-259 observation as
/// `Unprotected::Stacked`.
#[test]
fn an_omitted_block_ext_observation_refuses_fail_closed() {
    let lines = [line(21, "8:1", "/", "/"), line(30, "259:7", "/", "/w/part")];
    let records = super::super::namespace::sources::host::records(&table(&lines), 64).unwrap();
    let canonical = Path::new(ROOT);
    let holders = canonical.ancestors().map(known).collect();
    let root = Root {
        canonical,
        own: 21,
        holders: &holders,
    };
    let rs = Path::new(RUN_STATES);
    let rs_holders = rs.ancestors().map(known).collect();
    let (rs_own, rs_places) =
        crate::hands::sealed::bound::Places::of_owned(rs, rs, &records, |_| Contained::Mount(21))
            .unwrap();
    let run_states = RunStates {
        canonical: rs,
        own: rs_own,
        holders: &rs_holders,
        places: &rs_places,
    };
    let facts = Facts {
        sources: vec![Source {
            path: "/w".into(),
            mount: Contained::Mount(21),
        }],
        ..Facts::default()
    };
    assert_eq!(
        reached(&records, &root, &run_states, &facts),
        Err(Unprotected::Stacked("/w/part".into()))
    );
}
