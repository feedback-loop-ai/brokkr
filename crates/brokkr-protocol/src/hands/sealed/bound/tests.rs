//! #1091 ar15, H2: a writable source that is a bind of the protected
//! root's inside, or of its chain, is refused; an unrelated bind of the
//! same filesystem and the same place on another are admitted.

use super::*;

/// The protected root, as a test's HOME names it.
const ROOT: &str = "/home/u/.local/state/brokkr/run-states";

/// A place on the device `dev` at `within`.
fn place(dev: (u32, u32), within: &str) -> Place {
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
    let root = (Path::new(ROOT), &place((8, 1), ROOT));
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
        "hands box: the writable source '/srv/view' shows '/r/k' of the filesystem the engine's \
         protected per-user root '/home/u/.local/state/brokkr/run-states' stands on, inside \
         that root or on the way to it; no box is built with it writable"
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
    let standing = (Path::new("/home/u"), Contained::Mount(1));
    Mounted::of_table(Path::new(ROOT), standing, Ok(PLANTED.into())).unwrap()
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
    let standing = (Path::new("/home/u"), Contained::Mount(1));
    let check = |table: &str| {
        let mounted = Mounted::of_table(Path::new(ROOT), standing, Ok(table.into())).unwrap();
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

/// #1091 ar15, H2: a mount table that cannot be read or does not parse,
/// and a source or a root the kernel names no mount for, or whose mount no
/// record holds, each refuses, typed, and never admits.
#[test]
fn a_mount_table_that_does_not_place_a_source_refuses() {
    let root = Path::new(ROOT);
    let standing = (Path::new("/home/u"), Contained::Mount(1));
    let unmapped = |at: &str, cause| Bound::Unmapped {
        at: PathBuf::from(at),
        cause,
    };
    let unread = Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
    let refused = Mounted::of_table(root, standing, unread).err();
    let denied = Unmapped::Unread(std::io::ErrorKind::PermissionDenied);
    assert_eq!(refused, Some(unmapped(ROOT, denied)));
    let refused = Mounted::of_table(root, standing, Ok(b"not a table\n".to_vec())).err();
    assert_eq!(refused, Some(unmapped(ROOT, Unmapped::Unparsed)));
    let unnamed = (Path::new("/home/u"), Contained::Unnamed);
    let refused = Mounted::of_table(root, unnamed, Ok(PLANTED.into())).err();
    assert_eq!(refused, Some(unmapped(ROOT, Unmapped::Unnamed)));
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
