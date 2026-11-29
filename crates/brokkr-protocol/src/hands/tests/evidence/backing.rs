//! #1091 ar21, M3 and H5: own-mount loop exemptions and block-device backing
//! walk through sysfs.

use super::*;
use crate::hands::evidence::{backing_in, loop_backings_in, BACKING_LIMIT};
use crate::hands::sealed::LoopBacking;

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

/// #1091 ar21, L3 & H5: `judge_backing` names every `Backing` variant
/// explicitly through `Facts::backing`, refusing an omitted observation as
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
        blocks: std::collections::BTreeMap::from([(
            PathBuf::from("/dev/sda1"),
            Block::Device((259, 7)),
        )]),
        ..Facts::default()
    };
    assert_eq!(
        reached(&records, &root, &run_states, &facts),
        Err(Unprotected::Stacked("/w/part".into()))
    );
}

fn dev_target(dev: (u32, u32), btrfs: bool) -> BackingTarget {
    BackingTarget { dev, btrfs }
}

/// #1091 ar21, H5: btrfs mounts beneath a writable source are judged by
/// their source block device and every member of their filesystem. Removal
/// control: dropping the source walk admits `adv_probe_btrfs_loop`.
#[test]
fn btrfs_mounts_refuse_loop_backing_and_admit_plain_nvme() {
    let own = line(21, "8:1", "/", "/");

    // Adversarial probe `adv_probe_btrfs_loop`: btrfs on /dev/loop3 (0:62) beneath /w.
    let btrfs_loop = "30 1 0:62 / /w/img rw,relatime shared:1 - btrfs /dev/loop3 rw,space_cache=v2,subvolid=5,subvol=/".to_string();
    let obs_btrfs_loop = Observe {
        blocks: &[("/dev/loop3", Block::Device((7, 3)))],
        backings: &[(dev_target((7, 3), true), Backing::Loop)],
        ..Observe::default()
    };
    assert_eq!(
        judge(&[own.clone(), btrfs_loop], ROOT, &SOURCES, &obs_btrfs_loop),
        Err(Unprotected::Stacked("/w/img".into()))
    );

    // Two-member btrfs whose source is NVMe (259:3) and second member is a loop device: refused.
    let btrfs_two =
        "30 1 0:63 / /w/btrfs rw,relatime shared:1 - btrfs /dev/nvme0n1p3 rw".to_string();
    let obs_btrfs_two = Observe {
        blocks: &[("/dev/nvme0n1p3", Block::Device((259, 3)))],
        backings: &[(dev_target((259, 3), true), Backing::Loop)],
        ..Observe::default()
    };
    assert_eq!(
        judge(
            &[own.clone(), btrfs_two.clone()],
            ROOT,
            &SOURCES,
            &obs_btrfs_two
        ),
        Err(Unprotected::Stacked("/w/btrfs".into()))
    );

    // Plain btrfs (Fedora default: /dev/nvme0n1p3, 259:3, no loop): admitted.
    let obs_btrfs_plain = Observe {
        blocks: &[("/dev/nvme0n1p3", Block::Device((259, 3)))],
        backings: &[(dev_target((259, 3), true), Backing::Plain)],
        ..Observe::default()
    };
    assert_eq!(
        judge(
            &[own.clone(), btrfs_two.clone()],
            ROOT,
            &SOURCES,
            &obs_btrfs_plain
        ),
        Ok(())
    );
    let obs_btrfs_missing = Observe {
        blocks: &[("/dev/nvme0n1p3", Block::Other)],
        ..Observe::default()
    };
    assert_eq!(
        judge(&[own, btrfs_two], ROOT, &SOURCES, &obs_btrfs_missing),
        Err(Unprotected::Stacked("/w/btrfs".into()))
    );
}

/// #1091 ar21, H5: dm, md, and ext4 mounts beneath a writable source refuse
/// loop slaves, non-block sources, walks past the bound, and renamed `/dev`
/// nodes while admitting dm-crypt over plain NVMe.
#[test]
fn dm_md_and_ext4_mounts_refuse_loop_unobserved_and_deep_backing() {
    let own = line(21, "8:1", "/", "/");

    let dm_loop = "30 1 253:4 / /w/dm rw,relatime - ext4 /dev/mapper/img rw".to_string();
    let obs_dm_loop = Observe {
        blocks: &[("/dev/mapper/img", Block::Device((253, 4)))],
        backings: &[(dev_target((253, 4), false), Backing::Loop)],
        ..Observe::default()
    };
    assert_eq!(
        judge(&[own.clone(), dm_loop], ROOT, &SOURCES, &obs_dm_loop),
        Err(Unprotected::Stacked("/w/dm".into()))
    );

    let dm_plain = "30 1 253:0 / /w/crypt rw,relatime - ext4 /dev/mapper/crypt rw".to_string();
    let obs_dm_plain = Observe {
        blocks: &[("/dev/mapper/crypt", Block::Device((253, 0)))],
        backings: &[(dev_target((253, 0), false), Backing::Plain)],
        ..Observe::default()
    };
    assert_eq!(
        judge(&[own.clone(), dm_plain], ROOT, &SOURCES, &obs_dm_plain),
        Ok(())
    );

    let md_loop = "30 1 9:0 / /w/md rw,relatime - ext4 /dev/md0 rw".to_string();
    let obs_md_loop = Observe {
        blocks: &[("/dev/md0", Block::Device((9, 0)))],
        backings: &[(dev_target((9, 0), false), Backing::Loop)],
        ..Observe::default()
    };
    assert_eq!(
        judge(&[own.clone(), md_loop], ROOT, &SOURCES, &obs_md_loop),
        Err(Unprotected::Stacked("/w/md".into()))
    );

    for (block, backing) in [
        (Block::Other, Backing::Plain),
        (
            Block::Unobserved(std::io::ErrorKind::NotFound),
            Backing::Plain,
        ),
        (Block::Device((8, 2)), Backing::TooDeep),
    ] {
        let ext = "30 1 8:2 / /w/m rw,relatime - ext4 /dev/sda2 rw".to_string();
        let obs = Observe {
            blocks: &[("/dev/sda2", block)],
            backings: &[(dev_target((8, 2), false), backing)],
            ..Observe::default()
        };
        assert_eq!(
            judge(&[own.clone(), ext], ROOT, &SOURCES, &obs),
            Err(Unprotected::Stacked("/w/m".into()))
        );
    }

    let renamed = "30 1 259:0 / /w/renamed rw,relatime - ext4 /dev/sda1 rw".to_string();
    let obs_renamed = Observe {
        blocks: &[("/dev/sda1", Block::Device((8, 1)))],
        backings: &[
            (dev_target((8, 1), false), Backing::Plain),
            (dev_target((259, 0), false), Backing::Loop),
        ],
        ..Observe::default()
    };
    assert_eq!(
        judge(&[own, renamed], ROOT, &SOURCES, &obs_renamed),
        Err(Unprotected::Stacked("/w/renamed".into()))
    );
}

/// #1091 ar21, H5: `backing_in` follows btrfs members, partitions' parents,
/// and `slaves/` in `/sys`, refusing loop devices (direct major 7, loop
/// partition, dm over loop, md over loop partition, two-member btrfs with a
/// loop member) while admitting Fedora plain btrfs over NVMe, dm-crypt over
/// NVMe, and diamond md over two partitions of one plain disk. Removal
/// control: drop the `slaves/` walk from `inspect_device`, and the dm-over-loop
/// case returns `Backing::Plain`.
#[test]
fn sysfs_backing_walk_traces_btrfs_members_dm_slaves_md_and_partitions() {
    let (_dir, root, _work) = fixture();
    let sys = made(&root, "sys");
    let block = made(&sys, "dev/block");

    // Plain NVMe disk + partition 259:3 (Fedora btrfs & dm-crypt backing).
    let nvme = made(&sys, "devices/pci/nvme0n1");
    let _nvme_slaves = made(&nvme, "slaves");
    let nvme_p3 = made(&nvme, "nvme0n1p3");
    std::fs::write(nvme_p3.join("partition"), "3\n").unwrap();
    std::os::unix::fs::symlink(&nvme_p3, block.join("259:3")).unwrap();

    // Plain SATA disk with two partitions (for md diamond test).
    let sda = made(&sys, "devices/pci/sda");
    let sda1 = made(&sda, "sda1");
    let sda2 = made(&sda, "sda2");
    std::fs::write(sda1.join("partition"), "1\n").unwrap();
    std::fs::write(sda2.join("partition"), "2\n").unwrap();
    std::os::unix::fs::symlink(&sda1, block.join("8:1")).unwrap();

    // Loop device 7:3 and loop partition 259:0 (loop0/loop0p1).
    let loop3 = made(&sys, "devices/virtual/block/loop3");
    let _loop3_dir = made(&loop3, "loop");
    std::os::unix::fs::symlink(&loop3, block.join("7:3")).unwrap();
    let loop0 = made(&sys, "devices/virtual/block/loop0");
    let _loop0_dir = made(&loop0, "loop");
    let loop0p1 = made(&loop0, "loop0p1");
    std::fs::write(loop0p1.join("partition"), "1\n").unwrap();
    std::os::unix::fs::symlink(&loop0p1, block.join("259:0")).unwrap();

    // dm-crypt over NVMe partition (253:0 -> slaves/nvme0n1p3): Plain.
    let dm0 = made(&sys, "devices/virtual/block/dm-0");
    let dm0_slaves = made(&dm0, "slaves");
    std::os::unix::fs::symlink(&nvme_p3, dm0_slaves.join("nvme0n1p3")).unwrap();
    std::os::unix::fs::symlink(&dm0, block.join("253:0")).unwrap();

    // dm over loop (253:4 -> slaves/loop3): Loop.
    let dm4 = made(&sys, "devices/virtual/block/dm-4");
    let dm4_slaves = made(&dm4, "slaves");
    std::os::unix::fs::symlink(&loop3, dm4_slaves.join("loop3")).unwrap();
    std::os::unix::fs::symlink(&dm4, block.join("253:4")).unwrap();

    // md0 over two disks, one a loop partition (sda1 + loop0p1): Loop.
    let md0 = made(&sys, "devices/virtual/block/md0");
    let md0_slaves = made(&md0, "slaves");
    std::os::unix::fs::symlink(&sda1, md0_slaves.join("sda1")).unwrap();
    std::os::unix::fs::symlink(&loop0p1, md0_slaves.join("loop0p1")).unwrap();
    std::os::unix::fs::symlink(&md0, block.join("9:0")).unwrap();

    // md1 diamond over sda1 + sda2 (shared parent sda visited once): Plain.
    let md1 = made(&sys, "devices/virtual/block/md1");
    let md1_slaves = made(&md1, "slaves");
    std::os::unix::fs::symlink(&sda1, md1_slaves.join("sda1")).unwrap();
    std::os::unix::fs::symlink(&sda2, md1_slaves.join("sda2")).unwrap();
    std::os::unix::fs::symlink(&md1, block.join("9:1")).unwrap();

    // btrfs: features/ (skipped), single-member NVMe fsid, and two-member NVMe+loop fsid.
    let _features = made(&sys, "fs/btrfs/features");
    let plain_devs = made(&sys, "fs/btrfs/1111/devices");
    std::os::unix::fs::symlink(&nvme_p3, plain_devs.join("nvme0n1p3")).unwrap();

    assert_eq!(backing_in(&sys, dev_target((7, 3), true)), Backing::Loop);
    assert_eq!(backing_in(&sys, dev_target((259, 3), true)), Backing::Plain);
    assert_eq!(
        backing_in(&sys, dev_target((253, 0), false)),
        Backing::Plain
    );
    assert_eq!(backing_in(&sys, dev_target((253, 4), false)), Backing::Loop);
    assert_eq!(backing_in(&sys, dev_target((9, 0), false)), Backing::Loop);
    assert_eq!(backing_in(&sys, dev_target((9, 1), false)), Backing::Plain);

    // Two-member btrfs where the second member is loop3: Loop.
    let mixed_devs = made(&sys, "fs/btrfs/2222/devices");
    std::os::unix::fs::symlink(&sda1, mixed_devs.join("sda1")).unwrap();
    std::os::unix::fs::symlink(&loop3, mixed_devs.join("loop3")).unwrap();
    assert_eq!(backing_in(&sys, dev_target((8, 1), true)), Backing::Loop);
    // Querying both fsids once both exist guarantees at least one skips a
    // non-matching fsid before finding its own, whatever `read_dir` order.
    assert_eq!(backing_in(&sys, dev_target((259, 3), true)), Backing::Plain);
}

/// #1091 ar21, H5: unreadable `slaves/`, `partition`, or `fs/btrfs` entries,
/// unmatched btrfs devices, and walks past `BACKING_LIMIT` all refuse
/// fail-closed.
#[test]
fn sysfs_backing_walk_refuses_unreadable_entries_and_depth_past_bound() {
    let (_dir, root, _work) = fixture();
    let sys = made(&root, "sys");
    let block = made(&sys, "dev/block");

    // Unreadable slaves/ entry (dangling symlink) and non-directory slaves entry.
    let dm_bad_link = made(&sys, "devices/virtual/block/dm-bad-link");
    let bad_slaves = made(&dm_bad_link, "slaves");
    std::os::unix::fs::symlink(root.join("missing"), bad_slaves.join("gone")).unwrap();
    std::os::unix::fs::symlink(&dm_bad_link, block.join("253:10")).unwrap();
    assert_eq!(
        backing_in(&sys, dev_target((253, 10), false)),
        Backing::Unobserved(std::io::ErrorKind::NotFound)
    );

    let dm_bad_dir = made(&sys, "devices/virtual/block/dm-bad-dir");
    std::fs::write(dm_bad_dir.join("slaves"), "not-a-dir").unwrap();
    std::os::unix::fs::symlink(&dm_bad_dir, block.join("253:11")).unwrap();
    assert!(matches!(
        backing_in(&sys, dev_target((253, 11), false)),
        Backing::Unobserved(_)
    ));

    // Unreadable `partition` attribute (symlink loop).
    let bad_part = made(&sys, "devices/virtual/block/bad-part");
    std::os::unix::fs::symlink("partition", bad_part.join("partition")).unwrap();
    std::os::unix::fs::symlink(&bad_part, block.join("253:12")).unwrap();
    assert!(matches!(
        backing_in(&sys, dev_target((253, 12), false)),
        Backing::Unobserved(_)
    ));

    // btrfs with absent `/sys/fs/btrfs`, unmatched device, and non-dir `devices` file.
    let plain = made(&sys, "devices/pci/sdb");
    std::os::unix::fs::symlink(&plain, block.join("8:16")).unwrap();
    assert_eq!(
        backing_in(&sys, dev_target((8, 16), true)),
        Backing::Unobserved(std::io::ErrorKind::NotFound)
    );
    let _btrfs_root = made(&sys, "fs/btrfs/features");
    assert_eq!(
        backing_in(&sys, dev_target((8, 16), true)),
        Backing::Unobserved(std::io::ErrorKind::NotFound)
    );
    let bad_fsid = made(&sys, "fs/btrfs/bad-fsid");
    std::fs::write(bad_fsid.join("devices"), "not-a-dir").unwrap();
    assert!(matches!(
        backing_in(&sys, dev_target((8, 16), true)),
        Backing::Unobserved(_)
    ));

    // Walk past BACKING_LIMIT: chain of BACKING_LIMIT + 1 stacked slaves returns TooDeep.
    let mut prev = made(&sys, "devices/chain/d0");
    for i in 1..=BACKING_LIMIT {
        let next = made(&sys, &format!("devices/chain/d{i}"));
        let slaves = made(&next, "slaves");
        std::os::unix::fs::symlink(&prev, slaves.join(format!("d{}", i - 1))).unwrap();
        prev = next;
    }
    std::os::unix::fs::symlink(&prev, block.join("253:99")).unwrap();
    assert_eq!(
        backing_in(&sys, dev_target((253, 99), false)),
        Backing::TooDeep
    );
}

/// #1091 ar20, H3; ar21, H5: in the evidence verdict's judged set, a loop
/// device (major 7) or a partition of one (major 259 whose sysfs parent holds
/// `loop/`, or whose sysfs entry cannot be read) refuses as
/// `Unprotected::Stacked`. An NVMe partition (259:N, planted as
/// `Backing::Plain`) beneath a writable source and a loop mount beneath no
/// writable source are judged as today.
#[test]
fn a_loop_backed_mount_in_the_judged_set_refuses_as_stacked() {
    let own = line(21, "8:1", "/", "/");

    let loop_mount = line(30, "7:3", "/", "/w/loop");
    assert_eq!(
        verdict(&own, &[loop_mount], ROOT, &SOURCES),
        Err(Unprotected::Stacked("/w/loop".into()))
    );

    let outside_loop = line(30, "7:3", "/", "/snap/foo/1");
    assert_eq!(verdict(&own, &[outside_loop], ROOT, &SOURCES), Ok(()));

    let target = |dev| BackingTarget { dev, btrfs: false };

    let part = line(30, "259:0", "/", "/w/part");
    let obs_loop = Observe {
        backings: &[(target((259, 0)), Backing::Loop)],
        ..Observe::default()
    };
    assert_eq!(
        judge(&[own.clone(), part], ROOT, &SOURCES, &obs_loop),
        Err(Unprotected::Stacked("/w/part".into()))
    );

    let nvme = line(30, "259:1", "/", "/w/nvme");
    let obs_nvme = Observe {
        backings: &[(target((259, 1)), Backing::Plain)],
        ..Observe::default()
    };
    assert_eq!(
        judge(&[own.clone(), nvme], ROOT, &SOURCES, &obs_nvme),
        Ok(())
    );

    let unreadable = line(30, "259:2", "/", "/w/unreadable");
    let obs_unreadable = Observe {
        backings: &[(
            target((259, 2)),
            Backing::Unobserved(std::io::ErrorKind::PermissionDenied),
        )],
        ..Observe::default()
    };
    assert_eq!(
        judge(&[own.clone(), unreadable], ROOT, &SOURCES, &obs_unreadable),
        Err(Unprotected::Stacked("/w/unreadable".into()))
    );

    let vfat_loop = "30 1 7:3 / /w/vfat rw,relatime - vfat /dev/loop3 rw".to_string();
    let obs_vfat_loop = Observe {
        blocks: &[("/dev/loop3", Block::Device((7, 3)))],
        ..Observe::default()
    };
    assert_eq!(
        judge(&[own.clone(), vfat_loop], ROOT, &SOURCES, &obs_vfat_loop),
        Err(Unprotected::Stacked("/w/vfat".into()))
    );
    let vfat_nvme = "30 1 259:1 / /w/vfat rw,relatime - vfat /dev/nvme0n1p1 rw".to_string();
    let obs_vfat_nvme = Observe {
        blocks: &[("/dev/nvme0n1p1", Block::Device((259, 1)))],
        backings: &[(target((259, 1)), Backing::Plain)],
        ..Observe::default()
    };
    assert_eq!(
        judge(&[own, vfat_nvme], ROOT, &SOURCES, &obs_vfat_nvme),
        Ok(())
    );

    let (_dir, root, _work) = fixture();
    let sys = made(&root, "sys");
    let block_dir = made(&sys, "dev/block");
    let loop_parent = made(&sys, "devices/virtual/block/loop0");
    let loop_part = made(&loop_parent, "loop0p1");
    std::fs::write(loop_part.join("partition"), "1\n").unwrap();
    let _loop_dir = made(&loop_parent, "loop");
    std::os::unix::fs::symlink(&loop_part, block_dir.join("259:0")).unwrap();
    let nvme_part = made(&sys, "devices/pci/nvme0n1/nvme0n1p1");
    std::fs::write(nvme_part.join("partition"), "1\n").unwrap();
    std::os::unix::fs::symlink(&nvme_part, block_dir.join("259:1")).unwrap();
    std::os::unix::fs::symlink("/", block_dir.join("259:3")).unwrap();
    let bad_parent = made(&sys, "devices/bad");
    let bad_part = made(&bad_parent, "badp1");
    std::fs::write(bad_part.join("partition"), "1\n").unwrap();
    std::os::unix::fs::symlink("loop", bad_parent.join("loop")).unwrap();
    std::os::unix::fs::symlink(&bad_part, block_dir.join("259:4")).unwrap();
    let bad_kind = std::fs::metadata(bad_parent.join("loop"))
        .unwrap_err()
        .kind();
    assert_ne!(bad_kind, std::io::ErrorKind::NotFound);

    assert_eq!(backing_in(&sys, target((259, 0))), Backing::Loop);
    assert_eq!(backing_in(&sys, target((259, 1))), Backing::Plain);
    assert_eq!(
        backing_in(&sys, target((259, 2))),
        Backing::Unobserved(std::io::ErrorKind::NotFound)
    );
    assert_eq!(
        backing_in(&sys, target((259, 3))),
        Backing::Unobserved(std::io::ErrorKind::NotFound)
    );
    assert_eq!(
        backing_in(&sys, target((259, 4))),
        Backing::Unobserved(bad_kind)
    );
}

/// #1091 ar22, H7: `loop_backings_in` reads every `<sysfs>/block/*/loop/backing_file`
/// (whatever the block device's name), strips a single trailing newline, skips
/// non-loop entries or devices whose `loop/backing_file` vanished (`NotFound`),
/// and refuses an unreadable `<sysfs>/block` or unreadable `backing_file`.
#[test]
fn sysfs_loop_backing_scan_reads_bound_loops_and_refuses_unreadable_entries() {
    let dir = tempfile::tempdir().unwrap();
    let sysfs = dir.path();

    // Missing `<sysfs>/block` refuses with NotFound.
    assert_eq!(
        loop_backings_in(sysfs),
        Err((sysfs.join("block"), std::io::ErrorKind::NotFound))
    );

    // Empty `<sysfs>/block` returns no loop devices.
    let block = sysfs.join("block");
    std::fs::create_dir_all(&block).unwrap();
    assert_eq!(loop_backings_in(sysfs), Ok(Vec::new()));

    // Non-loop block device (`nvme0n1`) and unbound loop (`loop9`, no `loop/backing_file`) are skipped.
    std::fs::create_dir_all(block.join("nvme0n1")).unwrap();
    std::fs::create_dir_all(block.join("loop9")).unwrap();
    // Bound loop devices: one with trailing newline, one without, one with custom name.
    std::fs::create_dir_all(block.join("loop0/loop")).unwrap();
    std::fs::write(
        block.join("loop0/loop/backing_file"),
        b"/var/lib/snapd/snaps/core22_1.snap\n",
    )
    .unwrap();
    std::fs::create_dir_all(block.join("customloop/loop")).unwrap();
    std::fs::write(
        block.join("customloop/loop/backing_file"),
        b"/tmp/no-newline.img",
    )
    .unwrap();

    let mut found = loop_backings_in(sysfs).unwrap();
    found.sort_by(|a, b| a.device.cmp(&b.device));
    assert_eq!(
        found,
        vec![
            LoopBacking {
                device: PathBuf::from("customloop"),
                backing: PathBuf::from("/tmp/no-newline.img"),
            },
            LoopBacking {
                device: PathBuf::from("loop0"),
                backing: PathBuf::from("/var/lib/snapd/snaps/core22_1.snap"),
            },
        ]
    );

    // Unreadable `backing_file` (directory instead of regular file -> IsADirectory) refuses.
    let bad_backing = block.join("loop4/loop/backing_file");
    std::fs::create_dir_all(&bad_backing).unwrap();
    assert_eq!(
        loop_backings_in(sysfs),
        Err((bad_backing, std::io::ErrorKind::IsADirectory))
    );
}

/// A judged `tmpfs` mount under a writable source is `Kind::Local { block: false }`,
/// so no block backing observation is required.
#[test]
fn a_local_tmpfs_mount_beneath_a_writable_source_needs_no_block_backing() {
    let own = line(21, "8:1", "/", "/");
    let scratch = line(22, "0:99", "/", "/w/tmp").replace(" - ext4 /dev/sda1", " - tmpfs tmpfs");
    let lines = [own, scratch];
    let observe = Observe {
        mounts: &[("/w", Contained::Mount(21))],
        blocks: &[("/dev/sda1", Block::Device((8, 1)))],
        ..Observe::default()
    };
    assert_eq!(judge(&lines, ROOT, &SOURCES, &observe), Ok(()));
}

/// A non-local filesystem (even when its name is not `tmpfs`) is classified as
/// `Kind::Unknown`, never `Kind::Local`: an own mount on an unknown filesystem
/// whose source is not observed as its own block device is refused rather than
/// exempted by `Kind::Local`.
#[test]
fn a_non_local_filesystem_is_never_classified_as_local() {
    let own = line(21, "8:1", "/", "/").replace(" - ext4 /dev/sda1", " - unknownfs /dev/sda1");
    let lines = [own];
    let observe = Observe {
        mounts: &[("/w", Contained::Mount(21))],
        blocks: &[("/dev/sda1", Block::Other)],
        ..Observe::default()
    };
    assert_eq!(
        judge(&lines, ROOT, &SOURCES, &observe),
        Err(Unprotected::Stacked(PathBuf::from("/")))
    );
}
