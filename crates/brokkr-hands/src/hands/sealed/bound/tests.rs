//! #1091 ar15, H2: a writable source that is a bind of the protected
//! root's inside, or of its chain, is refused; an unrelated bind of the
//! same filesystem and the same place on another are admitted.

use super::*;

/// The protected root, as a test's HOME names it.
const HOME: &str = "/home/u";
pub(super) const ROOT: &str = "/home/u/.local/state/brokkr/run-states";

/// A place on the device `dev` at `within`.
pub(super) fn place(dev: (u32, u32), within: &str) -> Place {
    Place {
        dev,
        within: PathBuf::from(within),
    }
}

/// #1091 ar15, H2: the judgment alone, on every platform. With the root
/// placed at `ROOT` on 8:1, a source placed at `run-states/<key>/scratch`
/// or at `run-states` itself on 8:1, or on its chain (`/home/u`), is
/// refused, typed; one at an unrelated directory of 8:1, and one at the
/// root's own place on 8:2, are admitted.
#[test]
fn a_source_placed_inside_the_root_or_on_its_chain_is_refused() {
    let places = Places {
        root: place((8, 1), ROOT),
        chain: Vec::new(),
    };
    let root = (Path::new(ROOT), &places);
    let judge = |at: &Place| judged(Path::new("/srv/view"), (at.dev, &at.within), root);
    let inside = |within: &str| Bound::Inside {
        view: PathBuf::from("/srv/view"),
        within: PathBuf::from(within),
        root: PathBuf::from(ROOT),
    };
    let scratch = format!("{ROOT}/k/scratch");
    for within in [scratch.as_str(), ROOT, "/home/u"] {
        assert_eq!(
            judge(&place((8, 1), within)),
            Err(inside(within)),
            "{within}"
        );
    }
    assert_eq!(judge(&place((8, 1), "/home/u/src")), Ok(()));
    assert_eq!(judge(&place((8, 2), &scratch)), Ok(()));
    assert_eq!(
        inside("/r/k").to_string(),
        "hands box: the writable source '/srv/view' shows '/r/k' in its filesystem, inside the \
         engine's \
             protected per-user root '/home/u/.local/state/brokkr/run-states' or on the way \
         to it; no box is built with it writable"
    );
}

/// A mount table: `/` on 8:1, a bind of `run-states/k/scratch` at
/// `/srv/scratch` (2), a bind of `run-states` at `/srv/states` (3), a bind
/// of the unrelated `/home/u/src` at `/srv/src` (4), all on 8:1, and the
/// same place as (2) on 8:2 at `/data` (5).
const PLANTED: &str = "\
1 0 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw
2 1 8:1 /home/u/.local/state/brokkr/run-states/k/scratch /srv/scratch rw,relatime - ext4 /dev/sda1 rw
3 1 8:1 /home/u/.local/state/brokkr/run-states /srv/states rw,relatime - ext4 /dev/sda1 rw
4 1 8:1 /home/u/src /srv/src rw,relatime - ext4 /dev/sda1 rw
5 1 8:2 /home/u/.local/state/brokkr/run-states/k/scratch /data rw,relatime - ext4 /dev/sdb1 rw
";

/// The planted table with the root's deepest standing ancestor, `/home/u`,
/// on the mount `/` (1).
fn planted() -> Mounted {
    on_home_mount(Ok(PLANTED.into()), Contained::Mount(1)).unwrap()
}

/// The table `table` placed with HOME the root's deepest standing ancestor
/// and every chain directory on the one mount `mount`: the chain unbroken.
fn on_home_mount(table: std::io::Result<Vec<u8>>, mount: Contained) -> Result<Mounted, Bound> {
    let home = Path::new(HOME);
    Mounted::of_table(Path::new(ROOT), home, table, Ok(Vec::new()), |_| mount)
}

/// #1091 ar15, H2: a planted mount table, parsed by the one mountinfo
/// parser and judged. The bind of `run-states/k/scratch` at an unrelated
/// path and the bind of `run-states` itself are refused, each a source in
/// them as well; the bind of an unrelated directory on the same device and
/// the same place on another device are admitted. Removal control: skip
/// the mount judgment (`Mounted::refuse` answering `Ok` before `judged`),
/// and the planted descendant-bind case is admitted.
#[test]
fn a_bind_of_the_roots_inside_is_refused_and_an_unrelated_bind_admitted() {
    let mounted = planted();
    let refuse = |at: &str, id| mounted.refuse(Path::new(at), Contained::Mount(id));
    let inside = |view: &str, within: &str| Bound::Inside {
        view: PathBuf::from(view),
        within: PathBuf::from(within),
        root: PathBuf::from(ROOT),
    };
    let scratch = format!("{ROOT}/k/scratch");
    assert_eq!(
        refuse("/srv/scratch", 2),
        Err(inside("/srv/scratch", &scratch))
    );
    let deep = format!("{scratch}/attempt");
    assert_eq!(
        refuse("/srv/scratch/attempt", 2),
        Err(inside("/srv/scratch/attempt", &deep))
    );
    assert_eq!(refuse("/srv/states", 3), Err(inside("/srv/states", ROOT)));
    assert_eq!(refuse("/srv/src", 4), Ok(()));
    assert_eq!(refuse("/data", 5), Ok(()));
    assert_eq!(refuse("/home/u/src", 1), Ok(()));
}

/// A source on the base mount is admitted alone. Each recursive mount
/// must then pass the same judgment, including at the source itself.
#[test]
fn a_recursive_bind_judges_every_mount_at_or_below_the_source() {
    let source = Path::new("/srv/view");
    let check = |table: &str| {
        let mounted = on_home_mount(Ok(table.into()), Contained::Mount(1)).unwrap();
        mounted.refuse(source, Contained::Mount(1))
    };
    assert_eq!(check(PLANTED), Ok(()));
    let scratch = format!("{ROOT}/k/scratch");
    for (point, dev, within, refused) in [
        ("/srv/view/sub", "8:1", scratch.as_str(), true),
        ("/srv/view/sub", "8:1", ROOT, true),
        ("/srv/view/sub", "8:1", "/home/u", true),
        ("/srv/view/sub", "8:1", "/home/u/src", false),
        ("/srv/view/sub", "8:2", scratch.as_str(), false),
        ("/srv/view/sub/deep", "8:1", scratch.as_str(), true),
        ("/srv/view", "8:1", scratch.as_str(), true),
        ("/srv/view-other/sub", "8:1", scratch.as_str(), false),
    ] {
        let table = format!("{PLANTED}6 1 {dev} {within} {point} rw - ext4 /dev/sda rw\n");
        let inside = Bound::Inside {
            view: source.to_path_buf(),
            within: PathBuf::from(within),
            root: PathBuf::from(ROOT),
        };
        assert_eq!(
            check(&table),
            if refused { Err(inside) } else { Ok(()) },
            "{point} {dev} {within}"
        );
    }
}

/// #1091 ar17, H2c: each chain directory is placed by its own mount. With
/// run-states a mount of its own on HOME's device and on another,
/// `.local/state` a mount of its own, `.local/state/brokkr` one, and HOME
/// on another filesystem than run-states, the writable source is admitted
/// on its own; a record below it of a chain directory, or of run-states,
/// on that directory's filesystem is refused, as the source and below it;
/// an unrelated directory on either filesystem is admitted. Removal
/// control: judge against the root's place alone (`Places::shows` without
/// the chain), and the first case, run-states on 8:1 with a nested record
/// of `.local/state/brokkr`, is admitted.
#[test]
fn a_recursive_bind_judges_each_directory_across_a_mount_crossing() {
    let source = Path::new("/srv/view");
    let sub = source.join("sub");
    for (point, device, alias_device, alias) in [
        (ROOT, "8:1", "8:1", "/home/u/.local/state/brokkr"),
        (ROOT, "8:2", "8:1", "/home/u/.local/state/brokkr"),
        ("/home/u/.local/state", "8:2", "8:2", "/data/state/brokkr"),
        (
            "/home/u/.local/state/brokkr",
            "8:2",
            "8:2",
            "/data/state/run-states",
        ),
        (ROOT, "8:2", "8:1", HOME),
    ] {
        let table = format!("{PLANTED}6 1 {device} /data/state {point} rw - ext4 /dev/sda rw\n");
        let mounted = |table: String| {
            let mount_at = |at: &Path| {
                if at.starts_with(point) {
                    Contained::Mount(6)
                } else {
                    Contained::Mount(1)
                }
            };
            let root = Path::new(ROOT);
            Mounted::of_table(root, root, Ok(table.into()), Ok(Vec::new()), mount_at).unwrap()
        };
        let bare = Contained::Mount(1);
        assert_eq!(mounted(table.clone()).refuse(source, bare), Ok(()));
        let nested = |dev, within| {
            mounted(format!(
                "{table}7 1 {dev} {within} {} rw - ext4 /dev/sda rw\n",
                sub.display()
            ))
        };
        let inside = |view: &Path| Bound::Inside {
            view: view.to_path_buf(),
            within: PathBuf::from(alias),
            root: PathBuf::from(ROOT),
        };
        let unsafe_view = nested(alias_device, alias);
        assert_eq!(
            unsafe_view.refuse(source, bare),
            Err(inside(source)),
            "{point} {device} {alias}"
        );
        assert_eq!(
            unsafe_view.refuse(&sub, Contained::Mount(7)),
            Err(inside(&sub))
        );
        assert_eq!(nested("8:1", "/home/u/src").refuse(source, bare), Ok(()));
        assert_eq!(nested(device, "/data/other").refuse(source, bare), Ok(()));
    }
}

/// #1091 ar18, F1: the chain runs from run-states up to `/`, `/` included,
/// so no chain directory's mount-point dentry lies on an unplaced
/// filesystem. With HOME its own mount (8:3 at `/home/u`), a nested record
/// of `/home` on the parent filesystem (8:1) is refused while `/srv/view`
/// alone is admitted; with `/home` its own mount (8:2 at `/home`), a
/// nested record of `/home`'s root on 8:2 is refused; a nested record of
/// `/` on 8:1 is refused in both layouts; unrelated directories (`/usr`
/// and `/home/other` on 8:1, `/home/other` as `(8:2, '/other')` on 8:2,
/// and `/home/u/other` as `(8:3, '/other')` on 8:3) are admitted. Removal
/// control: stop the chain at HOME again, and the first case (`/home` on
/// 8:1 when HOME is 8:3) is admitted.
#[test]
fn the_chain_runs_up_to_root_across_mounts_above_home() {
    let source = Path::new("/srv/view");
    let sub = source.join("sub");
    let bare = Contained::Mount(1);
    let root = Path::new(ROOT);
    let check = |point: &str, device: &str, refused: &[(&str, &str)], admitted: &[(&str, &str)]| {
        let base = format!("{PLANTED}6 1 {device} / {point} rw - ext4 /dev/sdc1 rw\n");
        let load = |table: String| {
            let mount_at = |at: &Path| {
                if at.starts_with(point) {
                    Contained::Mount(6)
                } else {
                    bare
                }
            };
            Mounted::of_table(root, root, Ok(table.into()), Ok(Vec::new()), mount_at).unwrap()
        };
        assert_eq!(load(base.clone()).refuse(source, bare), Ok(()));
        let with_sub = |dev: &str, within: &str| {
            load(format!(
                "{base}7 1 {dev} {within} {} rw - ext4 /dev/sda1 rw\n",
                sub.display()
            ))
        };
        for &(dev, within) in refused {
            let expected = |view: &Path| {
                Err(Bound::Inside {
                    view: view.to_path_buf(),
                    within: PathBuf::from(within),
                    root: PathBuf::from(ROOT),
                })
            };
            let mounted = with_sub(dev, within);
            assert_eq!(
                mounted.refuse(source, bare),
                expected(source),
                "{point} {device} <- {dev} {within}"
            );
            assert_eq!(
                mounted.refuse(&sub, Contained::Mount(7)),
                expected(&sub),
                "{point} {device} <- {dev} {within} (direct)"
            );
        }
        for &(dev, within) in admitted {
            assert_eq!(
                with_sub(dev, within).refuse(source, bare),
                Ok(()),
                "{point} {device} admits {dev} {within}"
            );
        }
    };
    check(
        HOME,
        "8:3",
        &[("8:1", "/home"), ("8:1", "/")],
        &[("8:1", "/usr"), ("8:1", "/home/other"), ("8:3", "/other")],
    );
    check(
        "/home",
        "8:2",
        &[("8:2", "/"), ("8:1", "/")],
        &[("8:1", "/usr"), ("8:2", "/other")],
    );
}

/// #1091 ar15, H2: a mount table that cannot be read or does not parse,
/// and a source or a root the kernel names no mount for, or whose mount no
/// record holds, each refuses, typed, and never admits.
#[test]
fn a_mount_table_that_does_not_place_a_source_refuses() {
    let root = Path::new(ROOT);
    let unmapped = |at: &str, cause| Bound::Unmapped {
        at: PathBuf::from(at),
        cause,
    };
    let unread = Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
    let named = Contained::Mount(1);
    let refused = on_home_mount(unread, named).err();
    let denied = Unmapped::Unread(std::io::ErrorKind::PermissionDenied);
    assert_eq!(refused, Some(unmapped(ROOT, denied)));
    let refused = on_home_mount(Ok(b"not a table\n".to_vec()), named).err();
    assert_eq!(refused, Some(unmapped(ROOT, Unmapped::Unparsed)));
    let refused = on_home_mount(Ok(PLANTED.into()), Contained::Unnamed).err();
    assert_eq!(refused, Some(unmapped(ROOT, Unmapped::Unnamed)));
    let mount_at = |at: &Path| {
        if at == root {
            named
        } else {
            Contained::Mount(9)
        }
    };
    let refused = Mounted::of_table(root, root, Ok(PLANTED.into()), Ok(Vec::new()), mount_at).err();
    assert_eq!(refused, Some(unmapped(ROOT, Unmapped::Unrecorded)));
    let mounted = planted();
    let refused = mounted.refuse(Path::new("/srv/src"), Contained::Mount(9));
    assert_eq!(refused, Err(unmapped("/srv/src", Unmapped::Unrecorded)));
    let elsewhere = mounted.refuse(Path::new("/elsewhere"), Contained::Mount(4));
    assert_eq!(elsewhere, Err(unmapped("/elsewhere", Unmapped::Unrecorded)));
    let words = unmapped("/w", Unmapped::Unnamed).to_string();
    assert_eq!(
        words,
        "hands box: the mount table does not place '/w': the kernel names no mount for it; no \
         box is built"
    );
    #[cfg(target_os = "linux")]
    {
        let (_dir, root, work) = crate::hands::tests::fixture();
        crate::hands::tests::homed(&root);
        let views = [(work.clone(), work.clone())];
        crate::hands::tests::allow_boxed_without_sysfs();
        let missing = confirm(&root.join("home"), &views, &[]);
        assert_eq!(
            missing,
            Err(Bound::Unmapped {
                at: work,
                cause: Unmapped::Unrecorded,
            })
        );
    }
    let found = placed(
        &[],
        Contained::Unobserved(std::io::ErrorKind::NotFound),
        root,
    );
    assert_eq!(found, Err(Unmapped::Unnamed));
}

/// #1091 ar19, H1: no box spawns while any record's mount point lies strictly
/// inside `run-states`, compared by path component. An interior mount at
/// `<run-states>/<key>` on 8:2 refuses both with a nested bind of that 8:2
/// directory beneath an unrelated writable source and with no nested bind at
/// all; a deeper interior mount at `<run-states>/<key>/scratch/x` on 8:3
/// refuses too. `run-states` itself as a mount point and prefix-sharing
/// siblings (`<run-states>-other`, `<run-states>x`) are not inside and are
/// judged as before. Removal control: drop `refuse_interior_mount` from
/// `Mounted::of_table`, and the first planted case is admitted.
#[test]
fn a_mount_strictly_inside_run_states_refuses_every_box() {
    let source = Path::new("/srv/view");
    let sub = source.join("sub");
    let root = Path::new(ROOT);
    let bare = Contained::Mount(1);
    let check = |table: String, mount_at: &dyn Fn(&Path) -> Contained| {
        Mounted::of_table(root, root, Ok(table.into()), Ok(Vec::new()), |at| {
            mount_at(at)
        })
        .and_then(|mounted| mounted.refuse(source, bare))
    };

    let keyed = format!("{ROOT}/k");
    let interior = format!("{PLANTED}6 1 8:2 / {keyed} rw - ext4 /dev/sdb1 rw\n");
    let nested = format!(
        "{interior}7 1 8:2 / {} rw - ext4 /dev/sdb1 rw\n",
        sub.display()
    );
    let refused_keyed = Bound::InteriorMount {
        point: PathBuf::from(&keyed),
        root: PathBuf::from(ROOT),
    };
    assert_eq!(check(nested, &|_| bare), Err(refused_keyed.clone()));
    assert_eq!(check(interior, &|_| bare), Err(refused_keyed.clone()));
    assert_eq!(
        refused_keyed.to_string(),
        format!(
            "hands box: a mount stands at '{keyed}', inside '{ROOT}'; no box is built while a \
             mount stands inside the engine's \
             protected per-user root"
        )
    );

    let deep = format!("{ROOT}/k/scratch/x");
    let deeper = format!("{PLANTED}6 1 8:3 / {deep} rw - ext4 /dev/sdc1 rw\n");
    assert_eq!(
        check(deeper, &|_| bare),
        Err(Bound::InteriorMount {
            point: PathBuf::from(&deep),
            root: PathBuf::from(ROOT),
        })
    );

    let own_mount = format!("{PLANTED}6 1 8:2 /data/root {ROOT} rw - ext4 /dev/sdb1 rw\n");
    let on_root = |at: &Path| {
        if at == root {
            Contained::Mount(6)
        } else {
            bare
        }
    };
    assert_eq!(check(own_mount.clone(), &on_root), Ok(()));
    let exposed_own = format!(
        "{own_mount}7 1 8:2 /data/root/k/scratch {} rw - ext4 /dev/sdb1 rw\n",
        sub.display()
    );
    assert_eq!(
        check(exposed_own, &on_root),
        Err(Bound::Inside {
            view: source.to_path_buf(),
            within: PathBuf::from("/data/root/k/scratch"),
            root: PathBuf::from(ROOT),
        })
    );

    for sibling in [format!("{ROOT}-other"), format!("{ROOT}x")] {
        let table = format!("{PLANTED}6 1 8:2 / {sibling} rw - ext4 /dev/sdb1 rw\n");
        assert_eq!(check(table, &|_| bare), Ok(()), "{sibling}");
    }
}

/// Check `table` with `ROOT` on mount 1 and `source` on mount 1, no loops.
pub(super) fn check_bare(table: &str, source: &str) -> Result<(), Bound> {
    let root = Path::new(ROOT);
    let bare = Contained::Mount(1);
    Mounted::of_table(
        root,
        root,
        Ok(table.as_bytes().to_vec()),
        Ok(Vec::new()),
        |_| bare,
    )
    .and_then(|mounted| mounted.refuse(Path::new(source), bare))
}

/// Expected `Bound::OverlayWrite` refusal against `ROOT`.
pub(super) fn overlay_write(point: &str, layer: &str) -> Result<(), Bound> {
    Err(Bound::OverlayWrite {
        point: PathBuf::from(point),
        layer: PathBuf::from(layer),
        root: PathBuf::from(ROOT),
    })
}

/// #1091 ar20, H2a: no box is built while any overlay record in the mount table
/// has a written layer (upper or work directory) that is `run-states`, lies
/// inside it, or holds it, compared by path component, or has an unparseable
/// option list. Covers the adversarial probe beneath `/srv/view`, at `/srv/view`
/// itself, an unreached overlay anywhere in the table, `run-states` itself and
/// its holders (parent and `/`), prefix-sharing siblings (`<run-states>-other`)
/// and unrelated layers, a read-only overlay, and unparseable options. Removal
/// control: drop `refuse_overlay_layer` from `refuse_table`, and the unreached
/// overlay case is admitted.
#[test]
fn an_overlay_writing_into_run_states_refuses_every_box() {
    let source = Path::new("/srv/view");
    let root = Path::new(ROOT);
    let bare = Contained::Mount(1);
    let with_overlay = |point: &str, supers: &str| {
        format!(
            "{PLANTED}7 1 0:50 / {point} rw - overlay overlay {supers}
"
        )
    };
    let check = |table: String, mount: Contained| {
        Mounted::of_table(root, root, Ok(table.into()), Ok(Vec::new()), |_| bare)
            .and_then(|mounted| mounted.refuse(source, mount))
    };

    let up = format!("{ROOT}/k/scratch/up");
    let work = format!("{ROOT}/k/scratch/work");
    let probe = format!("rw,lowerdir=/l,upperdir={up},workdir={work}");

    // Adversarial probe: beneath /srv/view and at /srv/view itself.
    assert_eq!(
        check(with_overlay("/srv/view/sub", &probe), bare),
        overlay_write("/srv/view/sub", &up)
    );
    assert_eq!(
        check(with_overlay("/srv/view", &probe), Contained::Mount(7)),
        overlay_write("/srv/view", &up)
    );
    // Unreached overlay anywhere in the table: refused by (a) alone.
    assert_eq!(
        check(with_overlay("/elsewhere/ov", &probe), bare),
        overlay_write("/elsewhere/ov", &up)
    );
    // Workdir inside run-states while upperdir is unrelated.
    let work_only = format!("rw,lowerdir=/l,upperdir=/tmp/up,workdir={work}");
    assert_eq!(
        check(with_overlay("/elsewhere/ov", &work_only), bare),
        overlay_write("/elsewhere/ov", &work)
    );
    // Upperdir is run-states itself, its parent, or `/`.
    for holder in [ROOT, "/home/u/.local/state/brokkr", "/"] {
        let supers = format!("rw,lowerdir=/l,upperdir={holder},workdir=/tmp/work");
        assert_eq!(
            check(with_overlay("/srv/view/sub", &supers), bare),
            overlay_write("/srv/view/sub", holder),
            "{holder}"
        );
    }

    // Operator words pinned once.
    let err = Bound::OverlayWrite {
        point: PathBuf::from("/srv/view/sub"),
        layer: PathBuf::from(&up),
        root: PathBuf::from(ROOT),
    };
    assert_eq!(
        err.to_string(),
        format!(
            "hands box: the overlay at '/srv/view/sub' writes layer '{up}', inside or holding \
             '{ROOT}'; no box is \
         built while an overlay it reaches writes inside the engine's \
             protected per-user root"
        )
    );

    // Sibling prefix `<run-states>-other`, unrelated directory, and read-only overlay pass.
    for supers in [
        format!("rw,lowerdir=/l,upperdir={ROOT}-other/up,workdir={ROOT}-other/work"),
        "rw,lowerdir=/l,upperdir=/tmp/up,workdir=/tmp/work".to_string(),
        "ro,lowerdir=/l".to_string(),
    ] {
        assert_eq!(
            check(with_overlay("/srv/view/sub", &supers), bare),
            Ok(()),
            "{supers}"
        );
    }

    // Unparseable overlay options (both non-whole and malformed written layers) refuse as Unparsed.
    for bad in [
        "rw,,lowerdir=/l,upperdir=/tmp/up,workdir=/tmp/work",
        "rw,lowerdir=/l,upperdir=/tmp/up",
        "rw,lowerdir=l/AB:l/CD,upperdir=diff,workdir=/var/lib/docker/overlay2/x/work",
        "rw,lowerdir=l/AB:l/CD,upperdir,workdir=/var/lib/docker/overlay2/x/work",
        "rw,lowerdir=l/AB:l/CD,upperdir=/tmp/up\\9,workdir=/tmp/work",
        "rw,lowerdir=l/AB:l/CD,upperdir=/tmp/up\\134,workdir=/tmp/work",
    ] {
        assert_eq!(
            check(with_overlay("/elsewhere/ov", bad), bare),
            Err(Bound::Unmapped {
                at: PathBuf::from("/elsewhere/ov"),
                cause: Unmapped::Unparsed,
            }),
            "{bad}"
        );
    }

    // #1091 ar21, L1: Docker/containerd compact lowerdirs elsewhere in the table are admitted.
    let docker =
        "rw,lowerdir=l/AB:l/CD,upperdir=/var/lib/docker/overlay2/x/diff,workdir=/var/lib/docker/overlay2/x/work";
    assert_eq!(
        check(with_overlay("/var/lib/docker/merged", docker), bare),
        Ok(())
    );
}

/// #1091 ar21, H4a: a written overlay layer is judged by where it stands in
/// the mount table (deepest ancestor by component, last record on ties), never
/// solely by its spelling. Aliases of `run-states`, of its descendants, and of
/// its parent refuse naming the spelled layer as the table shows it; unrelated
/// binds on the same device and matching paths on another device pass; stacked
/// records at one mount point follow the top (last) record; and an absolute
/// layer no record holds refuses as `Unmapped`. Removal control: drop
/// `places.shows` from `judge_overlay_layer`, and `adv_probe_overlay_through_alias`
/// is admitted.
#[test]
fn an_overlay_written_layer_is_judged_by_its_placement_in_the_table() {
    let root = Path::new(ROOT);
    let check = |table: String| check_bare(&table, "/srv/view");
    // Adversarial probe `adv_probe_overlay_through_alias`: PLANTED binds run-states at `/srv/states`.
    let alias_probe = format!(
        "{PLANTED}7 1 0:50 / /srv/view/sub rw - overlay overlay rw,lowerdir=/l,upperdir=/srv/states/k/scratch/up,workdir=/srv/states/k/scratch/work\n"
    );
    assert_eq!(
        check(alias_probe),
        overlay_write("/srv/view/sub", "/srv/states/k/scratch/up")
    );

    // Correctness variant: bind of a descendant inside run-states at `/mnt/layers/up`.
    let descendant_table = format!(
        "{PLANTED}41 1 8:1 {ROOT}/k/up /mnt/layers/up rw,relatime - ext4 /dev/sda1 rw\n7 1 0:50 / /srv/view/sub rw - overlay overlay rw,lowerdir=/l,upperdir=/mnt/layers/up,workdir=/tmp/work\n"
    );
    assert_eq!(
        check(descendant_table),
        overlay_write("/srv/view/sub", "/mnt/layers/up")
    );

    // Bind of run-states' parent at `/srv/parent`, upperdir inside run-states through it.
    let parent_table = format!(
        "{PLANTED}42 1 8:1 /home/u/.local/state/brokkr /srv/parent rw,relatime - ext4 /dev/sda1 rw\n7 1 0:50 / /srv/view/sub rw - overlay overlay rw,lowerdir=/l,upperdir=/srv/parent/run-states/k/up,workdir=/tmp/work\n"
    );
    assert_eq!(
        check(parent_table),
        overlay_write("/srv/view/sub", "/srv/parent/run-states/k/up")
    );

    // Another device (8:2) with matching within (`/data` in PLANTED), and unrelated bind on 8:1 (`/srv/src`).
    for supers in [
        "rw,lowerdir=/l,upperdir=/data/up,workdir=/data/work",
        "rw,lowerdir=/l,upperdir=/srv/src/up,workdir=/srv/src/work",
    ] {
        let table = format!("{PLANTED}7 1 0:50 / /srv/view/sub rw - overlay overlay {supers}\n");
        assert_eq!(check(table), Ok(()), "{supers}");
    }

    // Stacked records at `/srv/stack`: H6's walk resolves through the top mount (44),
    // while F1 still refuses the overlay because hidden record 43 binds `ROOT` beneath it.
    let top_unrelated = format!(
        "{PLANTED}43 1 8:1 {ROOT} /srv/stack rw,relatime - ext4 /dev/sda1 rw\n44 43 8:1 /home/u/src /srv/stack rw,relatime - ext4 /dev/sda1 rw\n7 1 0:50 / /srv/view/sub rw - overlay overlay rw,lowerdir=/l,upperdir=/srv/stack/k/up,workdir=/tmp/work\n"
    );
    let parsed_top = records(top_unrelated.as_bytes(), MOUNT_RECORDS).unwrap();
    assert_eq!(
        place_at(&parsed_top, Path::new("/srv/stack/k/up")),
        Some(place((8, 1), "/home/u/src/k/up"))
    );
    assert_eq!(
        check(top_unrelated),
        overlay_write("/srv/view/sub", "/srv/stack/k/up")
    );

    let top_alias = format!(
        "{PLANTED}43 1 8:1 /home/u/src /srv/stack rw,relatime - ext4 /dev/sda1 rw\n44 43 8:1 {ROOT} /srv/stack rw,relatime - ext4 /dev/sda1 rw\n7 1 0:50 / /srv/view/sub rw - overlay overlay rw,lowerdir=/l,upperdir=/srv/stack/k/up,workdir=/tmp/work\n"
    );
    assert_eq!(
        check(top_alias),
        overlay_write("/srv/view/sub", "/srv/stack/k/up")
    );

    // An absolute written layer held by no record in the table refuses as Unmapped.
    let no_root_table = "7 1 0:50 / /srv/view/sub rw - overlay overlay rw,lowerdir=/l,upperdir=/elsewhere/up,workdir=/elsewhere/work\n";
    let parsed = records(no_root_table.as_bytes(), MOUNT_RECORDS).unwrap();
    let places = Places {
        root: place((8, 1), ROOT),
        chain: Vec::new(),
    };
    assert_eq!(
        refuse_overlay_layer(&parsed, root, &places),
        Err(Bound::Unmapped {
            at: PathBuf::from("/elsewhere/up"),
            cause: Unmapped::Unrecorded,
        })
    );
}

/// #1091 ar22, H6: a path's mount is resolved by the kernel's parent-id walk
/// rather than a flat deepest-prefix scan. Covers: `adv21_probe_shadowed_child_table`,
/// correctness's `/mnt/layers` variant, two records stacked at `/`, an unshadowed
/// deeper child, a table without a single root (two roots or ambiguous siblings),
/// a looping parent chain, and a relative path. Removal control: put the flat
/// deepest-prefix rule back in `place_at`, and `adv21_probe_shadowed_child_table`
/// is admitted.
#[test]
fn path_mount_walk_resolves_through_parent_hierarchy() {
    let source = Path::new("/x/view");
    let root = Path::new(ROOT);
    let check = |table: String| check_bare(&table, "/x/view");

    // Adversarial probe `adv21_probe_shadowed_child_table`: 6 at `/srv` (parent 1)
    // shadows 5 at `/srv/run-states` (parent 1), so `/srv/run-states/k/up` resolves
    // through 6 into `<run-states>/k/up`.
    let shadowed_probe = concat!(
        "1 0 8:1 / / rw,relatime - ext4 /dev/sda1 rw\n",
        "5 1 0:40 / /srv/run-states rw,relatime - tmpfs tmpfs rw\n",
        "6 1 8:1 /home/u/.local/state/brokkr /srv rw,relatime - ext4 /dev/sda1 rw\n",
        "7 1 0:50 / /x/view/sub rw - overlay overlay ",
        "rw,lowerdir=/l,upperdir=/srv/run-states/k/up,workdir=/srv/run-states/k/work\n",
    );
    assert_eq!(
        check(shadowed_probe.to_string()),
        overlay_write("/x/view/sub", "/srv/run-states/k/up")
    );

    // Deeper child mounted on top of 6 (parent 6, not shadowed): H6's walk resolves to 5 (tmpfs),
    // while F1 refuses the overlay because prefix record 6 projects `/srv/run-states/k/up` into
    // `run-states` (mountinfo cannot prove 5 predated 7).
    let unshadowed = concat!(
        "1 0 8:1 / / rw,relatime - ext4 /dev/sda1 rw\n",
        "6 1 8:1 /home/u/.local/state/brokkr /srv rw,relatime - ext4 /dev/sda1 rw\n",
        "5 6 0:40 / /srv/run-states rw,relatime - tmpfs tmpfs rw\n",
        "7 1 0:50 / /x/view/sub rw - overlay overlay ",
        "rw,lowerdir=/l,upperdir=/srv/run-states/k/up,workdir=/srv/run-states/k/work\n",
    );
    let parsed_unshadowed = records(unshadowed.as_bytes(), MOUNT_RECORDS).unwrap();
    assert_eq!(
        place_at(&parsed_unshadowed, Path::new("/srv/run-states/k/up")),
        Some(place((0, 40), "/k/up"))
    );
    assert_eq!(
        check(unshadowed.to_string()),
        overlay_write("/x/view/sub", "/srv/run-states/k/up")
    );

    // Correctness's `/mnt/layers` variant: child 3 at `/mnt/layers/k` (parent 2, 8:2)
    // shadowed by 4 stacked over 2 at `/mnt/layers` (parent 2, binding run-states).
    let mnt_layers = format!(
        "1 0 8:1 / / rw,relatime - ext4 /dev/sda1 rw\n\
         2 1 8:3 / /mnt/layers rw,relatime - ext4 /dev/sdc1 rw\n\
         3 2 8:2 / /mnt/layers/k rw,relatime - ext4 /dev/sdb1 rw\n\
         4 2 8:1 {ROOT} /mnt/layers rw,relatime - ext4 /dev/sda1 rw\n\
         7 1 0:50 / /x/view/sub rw - overlay overlay \
         rw,lowerdir=/l,upperdir=/mnt/layers/k/up,workdir=/mnt/layers/k/work\n"
    );
    assert_eq!(
        check(mnt_layers),
        overlay_write("/x/view/sub", "/mnt/layers/k/up")
    );

    // Two records stacked at `/`: top record (2, parent 1) decides.
    let stacked_root_alias = concat!(
        "1 0 8:2 / / rw,relatime - ext4 /dev/sdb1 rw\n",
        "2 1 8:1 / / rw,relatime - ext4 /dev/sda1 rw\n",
        "7 2 0:50 / /x/view/sub rw - overlay overlay ",
        "rw,lowerdir=/l,upperdir=/home/u/.local/state/brokkr/run-states/k/up,workdir=/tmp/work\n",
    );
    let mounted_top_alias = Mounted::of_table(
        root,
        root,
        Ok(stacked_root_alias.into()),
        Ok(Vec::new()),
        |_| Contained::Mount(2),
    );
    assert_eq!(
        mounted_top_alias.map(|_| ()),
        overlay_write("/x/view/sub", &format!("{ROOT}/k/up"))
    );

    let stacked_root_other = concat!(
        "1 0 8:1 / / rw,relatime - ext4 /dev/sda1 rw\n",
        "2 1 8:2 / / rw,relatime - ext4 /dev/sdb1 rw\n",
        "7 2 0:50 / /x/view/sub rw - overlay overlay ",
        "rw,lowerdir=/l,upperdir=/srv/up,workdir=/srv/work\n",
    );
    let mounted_top_other = Mounted::of_table(
        root,
        root,
        Ok(stacked_root_other.into()),
        Ok(Vec::new()),
        |_| Contained::Mount(2),
    )
    .unwrap();
    assert_eq!(
        mounted_top_other.refuse(source, Contained::Mount(2)),
        Ok(())
    );
    let parsed_stack = records(stacked_root_other.as_bytes(), MOUNT_RECORDS).unwrap();
    assert_eq!(
        place_at(&parsed_stack, Path::new("/srv/up")),
        Some(place((8, 2), "/srv/up"))
    );
}

/// #1091 ar22, H6: tables without a single root, tables with ambiguous sibling
/// mounts at the same `(parent, point)`, looping parent chains, and relative
/// paths refuse fail-closed in the kernel-style mount walk.
#[test]
fn path_mount_walk_refuses_ambiguous_rootless_looping_and_relative_inputs() {
    let check = |table: String| check_bare(&table, "/x/view");
    let parsed_stack = records(PLANTED.as_bytes(), MOUNT_RECORDS).unwrap();

    // Table with two roots at `/` (no single root) and table with ambiguous siblings refuse.
    let two_roots = concat!(
        "1 0 8:1 / / rw,relatime - ext4 /dev/sda1 rw\n",
        "2 0 8:2 / / rw,relatime - ext4 /dev/sdb1 rw\n",
        "7 1 0:50 / /x/view/sub rw - overlay overlay rw,lowerdir=/l,upperdir=/tmp/up,workdir=/tmp/work\n",
    );
    assert_eq!(
        check(two_roots.to_string()),
        Err(Bound::Unmapped {
            at: PathBuf::from("/tmp/up"),
            cause: Unmapped::Unrecorded,
        })
    );

    let ambiguous_children = concat!(
        "1 0 8:1 / / rw,relatime - ext4 /dev/sda1 rw\n",
        "43 1 8:1 /home/u/src /srv/stack rw,relatime - ext4 /dev/sda1 rw\n",
        "44 1 8:1 /home/u/other /srv/stack rw,relatime - ext4 /dev/sda1 rw\n",
        "7 1 0:50 / /x/view/sub rw - overlay overlay rw,lowerdir=/l,upperdir=/srv/stack/up,workdir=/tmp/work\n",
    );
    assert_eq!(
        check(ambiguous_children.to_string()),
        Err(Bound::Unmapped {
            at: PathBuf::from("/srv/stack/up"),
            cause: Unmapped::Unrecorded,
        })
    );

    // Relative path and looping parent chain return `None` from `resolve_record` / `place_at`.
    assert_eq!(
        resolve_record(&parsed_stack, Path::new("relative/up")),
        None
    );
    let rec = |id, parent, point: &str| Record {
        id,
        parent,
        dev: (8, 1),
        root: PathBuf::from("/"),
        point: PathBuf::from(point),
        writable: true,
        local: true,
        filesystem: "ext4".into(),
        source: "/dev/sda1".into(),
        supers: vec![b"rw".to_vec()],
    };
    let looping = [
        rec(1, 0, "/"),
        rec(2, 1, "/srv"),
        rec(3, 2, "/srv"),
        rec(2, 3, "/srv"),
    ];
    assert_eq!(place_at(&looping, Path::new("/srv/up")), None);
}

/// #1091 ar22, H7: no box is built while any bound loop device is backed by a
/// file placed inside `run-states` (whether used as XFS `logdev`/`rtdev`,
/// under an overlay's upper layer, or spelled through a bind alias). Snap
/// packages under `/var/lib/snapd/snaps`, unlinked `(deleted)` backings, and
/// hosts with no loop devices pass. Relative/unplaceable backing paths and
/// unreadable `/sys/block` listings refuse. Removal control: drop
/// `refuse_loop_backings` from `check_table_mounts`, and the XFS `logdev`
/// case is admitted.
#[test]
fn bound_loop_devices_backed_inside_run_states_refuse_every_box() {
    let source = Path::new("/w");
    let root = Path::new(ROOT);
    let bare = Contained::Mount(1);
    let entry = |device: &str, backing: &str| LoopBacking {
        device: PathBuf::from(device),
        backing: PathBuf::from(backing),
    };
    let check = |table: &str, loops: LoopBackings| {
        Mounted::of_table(root, root, Ok(table.into()), loops, |_| bare)
            .and_then(|mounted| mounted.refuse(source, bare))
    };
    let loop_refused = |device: &str, backing: &str| {
        Err(Bound::LoopBacking {
            device: PathBuf::from(device),
            backing: PathBuf::from(backing),
            root: PathBuf::from(ROOT),
        })
    };

    // XFS on NVMe with `logdev=/dev/loop4`, loop4 backed by a file inside run-states.
    let xfs_table = format!(
        "{PLANTED}32 1 259:5 / /w/img rw,relatime - xfs /dev/nvme0n1p5 \
         rw,attr2,inode64,logdev=/dev/loop4,noquota\n"
    );
    let img = format!("{ROOT}/k/log.img");
    assert_eq!(
        check(&xfs_table, Ok(vec![entry("loop4", &img)])),
        loop_refused("loop4", &img)
    );

    // Adversarial A2: overlay upper on a loop-mounted filesystem whose image lies inside run-states.
    let ov_loop_table = format!(
        "{PLANTED}31 1 7:3 / /mnt/img rw,relatime - ext4 /dev/loop3 rw\n\
         30 1 0:50 / /w/sub rw - overlay overlay rw,lowerdir=/l,upperdir=/mnt/img/up,workdir=/mnt/img/work\n"
    );
    let upper_img = format!("{ROOT}/k/upper.img");
    assert_eq!(
        check(&ov_loop_table, Ok(vec![entry("loop3", &upper_img)])),
        loop_refused("loop3", &upper_img)
    );

    // Loop backed by a file spelled through a bind alias of run-states (`/srv/states` in PLANTED).
    assert_eq!(
        check(PLANTED, Ok(vec![entry("loop5", "/srv/states/k/disk.img")])),
        loop_refused("loop5", "/srv/states/k/disk.img")
    );

    // Snap-style loop under `/var/lib/snapd/snaps`, `(deleted)` backing, and no loops: admitted.
    assert_eq!(
        check(
            PLANTED,
            Ok(vec![entry("loop0", "/var/lib/snapd/snaps/core22_1.snap")])
        ),
        Ok(())
    );
    let deleted = format!("{ROOT}/k/unlinked.img (deleted)");
    assert_eq!(check(PLANTED, Ok(vec![entry("loop6", &deleted)])), Ok(()));
    assert_eq!(check(PLANTED, Ok(Vec::new())), Ok(()));

    // Relative backing path, absolute backing in rootless table, and unreadable listing refuse.
    assert_eq!(
        check(PLANTED, Ok(vec![entry("loop7", "relative/img")])),
        Err(Bound::Unmapped {
            at: PathBuf::from("relative/img"),
            cause: Unmapped::Unrecorded,
        })
    );
    let denied = std::io::ErrorKind::PermissionDenied;
    assert_eq!(
        check(PLANTED, Err((PathBuf::from("/sys/block"), denied))),
        Err(Bound::LoopUnread {
            at: PathBuf::from("/sys/block"),
            cause: denied,
        })
    );
    let two_roots = "1 0 8:1 / / rw - ext4 /dev/sda1 rw\n2 0 8:2 / / rw - ext4 /dev/sdb1 rw\n";
    assert_eq!(
        check(
            two_roots,
            Ok(vec![entry("loop8", "/var/lib/snapd/snaps/core22_1.snap")])
        ),
        Err(Bound::Unmapped {
            at: PathBuf::from("/var/lib/snapd/snaps/core22_1.snap"),
            cause: Unmapped::Unrecorded,
        })
    );

    // Operator words pinned once for both new variants.
    assert_eq!(
        Bound::LoopBacking {
            device: PathBuf::from("loop4"),
            backing: PathBuf::from(&img),
            root: PathBuf::from(ROOT),
        }
        .to_string(),
        format!(
            "hands box: the loop device 'loop4' is backed by '{img}', inside or holding '{ROOT}'; \
             no box is built while a loop device is backed by a file inside the engine's protected \
             per-user root"
        )
    );
    assert_eq!(
        Bound::LoopUnread {
            at: PathBuf::from("/sys/block"),
            cause: denied,
        }
        .to_string(),
        "hands box: loop backing at '/sys/block' cannot be read (permission denied); no box is built"
    );
}
