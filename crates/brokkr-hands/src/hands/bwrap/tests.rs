use super::*;

fn words(argv: &[&str]) -> Vec<String> {
    argv.iter().map(|word| word.to_string()).collect()
}

fn shadowed(masked: &str, shadowing: &str) -> MountOrder {
    MountOrder {
        refusal: Refusal::Shadowed {
            masked: masked.into(),
            shadowing: shadowing.into(),
        },
    }
}

#[test]
fn each_mount_kind_spells_one_flag_and_reads_back_from_it() {
    let table = [
        (Mount::Bind, "--bind", true),
        (Mount::BindTry, "--bind-try", true),
        (Mount::RoBind, "--ro-bind", false),
        (Mount::RoBindTry, "--ro-bind-try", false),
    ];
    for (mount, flag, writable) in table {
        assert_eq!(mount.flag(), flag);
        assert_eq!(Mount::from_flag(flag), Some(mount));
        assert_eq!(mount.writable(), writable, "{flag}");
    }
    for other in ["--dev-bind", "--tmpfs", "--bind-fd", "bind", ""] {
        assert_eq!(Mount::from_flag(other), None, "{other:?}");
    }
}

#[test]
fn every_call_writes_the_words_the_house_has_always_written() {
    let mut bwrap = Bwrap::default();
    bwrap.flags(["bwrap", "--die-with-parent"]);
    bwrap.made("--dir", "/etc");
    bwrap.bind(Mount::RoBindTry, Path::new("/usr"), Path::new("/usr"));
    bwrap.bind(Mount::Bind, Path::new("/host/work"), Path::new("/work"));
    bwrap.bind_in_place(Mount::RoBind, Path::new("/staged/HEAD"));
    bwrap.mask(
        Path::new("/trusted/config-mask"),
        Path::new("/work/.git/config"),
    );
    bwrap.tmpfs(Path::new("/work/.git/hooks"));
    bwrap.flags([String::from("--")]);
    assert_eq!(
        bwrap.words(),
        words(&[
            "bwrap",
            "--die-with-parent",
            "--dir",
            "/etc",
            "--ro-bind-try",
            "/usr",
            "/usr",
            "--bind",
            "/host/work",
            "/work",
            "--ro-bind",
            "/staged/HEAD",
            "/staged/HEAD",
            "--ro-bind",
            "/trusted/config-mask",
            "/work/.git/config",
            "--tmpfs",
            "/work/.git/hooks",
            "--",
        ])
    );
    assert_eq!(bwrap.finish().unwrap().len(), 19);
}

#[test]
fn a_rewrite_keeps_the_words_it_is_given_and_a_rebuilt_argv_starts_from_its_words() {
    let mut bwrap = Bwrap::from_words(words(&["bwrap", "--bind", "/a", "/b"]));
    assert_eq!(bwrap.words(), words(&["bwrap", "--bind", "/a", "/b"]));
    bwrap.replace(words(&["bwrap", "--bind-fd", "7", "/b"]), &[]);
    assert_eq!(
        bwrap.finish().unwrap(),
        words(&["bwrap", "--bind-fd", "7", "/b"])
    );
}

#[test]
fn masks_that_follow_the_binds_they_sit_under_are_built() {
    let mut bwrap = Bwrap::default();
    bwrap.bind_in_place(Mount::Bind, Path::new("/git"));
    bwrap.mask(Path::new("/m"), Path::new("/git/config"));
    bwrap.bind_in_place(Mount::RoBind, Path::new("/git/HEAD"));
    bwrap.tmpfs(Path::new("/git/hooks"));
    bwrap.bind_in_place(Mount::Bind, Path::new("/store"));
    bwrap.mask(Path::new("/m"), Path::new("/store/objects/info/alternates"));
    assert_eq!(bwrap.finish().unwrap().len(), 17);
}

#[test]
fn a_mount_that_would_put_a_mask_back_is_refused_by_both_paths() {
    let masks: [fn(&mut Bwrap); 2] = [
        |bwrap| bwrap.mask(Path::new("/m"), Path::new("/git/config")),
        |bwrap| bwrap.tmpfs(Path::new("/git/config")),
    ];
    let shadowing = [
        (Mount::Bind, "/git/config"),
        (Mount::RoBindTry, "/git/config"),
        (Mount::Bind, "/git"),
        (Mount::RoBind, "/"),
    ];
    for mask in masks {
        for (mount, target) in shadowing {
            let mut bwrap = Bwrap::default();
            mask(&mut bwrap);
            bwrap.bind(mount, Path::new("/host"), Path::new(target));
            let refused = bwrap.finish().unwrap_err();
            assert_eq!(refused, shadowed("/git/config", target));
        }
    }
}

#[test]
fn a_mount_below_a_mask_or_beside_it_and_a_plain_bind_shadowed_are_not_refused() {
    let mut below = Bwrap::default();
    below.tmpfs(Path::new("/git/hooks"));
    below.bind_in_place(Mount::Bind, Path::new("/git/hooks/pre-commit"));
    below.bind_in_place(Mount::Bind, Path::new("/git/hooks-other"));
    assert_eq!(below.finish().unwrap().len(), 8);

    // A bind later bound over a plain bind is the house's ordinary
    // layering: only a mask is a boundary.
    let mut layered = Bwrap::default();
    layered.bind_in_place(Mount::RoBindTry, Path::new("/usr"));
    layered.bind_in_place(Mount::Bind, Path::new("/usr"));
    assert_eq!(layered.finish().unwrap().len(), 6);
}

#[test]
fn the_refusal_names_both_paths_in_the_words_it_always_carries() {
    let mut bwrap = Bwrap::default();
    bwrap.tmpfs(Path::new("/runtime/home"));
    bwrap.bind_in_place(Mount::Bind, Path::new("/runtime"));
    assert_eq!(
        bwrap.finish().unwrap_err().to_string(),
        "the mount at /runtime comes after the mask at /runtime/home and covers it, which \
         would put back what the mask hides; a mask follows the binds it sits under"
    );
}

#[test]
fn a_null_mask_writes_the_words_of_a_read_only_bind_and_is_a_mask() {
    let mut bwrap = Bwrap::default();
    bwrap.null_mask(Path::new("/work/.env"));
    let mut plain = Bwrap::default();
    plain.bind(
        Mount::RoBind,
        Path::new("/dev/null"),
        Path::new("/work/.env"),
    );
    assert_eq!(
        bwrap.words(),
        words(&["--ro-bind", "/dev/null", "/work/.env"])
    );
    assert_eq!(bwrap.words(), plain.words());
    bwrap.bind_in_place(Mount::Bind, Path::new("/work"));
    assert_eq!(bwrap.finish().unwrap_err(), shadowed("/work/.env", "/work"));
    // The same words as a plain bind are no mask: a bind over it is layering.
    plain.bind_in_place(Mount::Bind, Path::new("/work"));
    assert_eq!(plain.finish().unwrap().len(), 6);
}

#[test]
fn an_overlay_is_a_mount_a_mask_must_not_sit_under() {
    let overlay = words(&["--overlay-src", "/lower", "--tmp-overlay", "/work"]);
    let mut covered = Bwrap::default();
    covered.null_mask(Path::new("/work/.env"));
    covered.overlaid(Path::new("/work"), overlay.clone());
    assert_eq!(
        covered.finish().unwrap_err(),
        shadowed("/work/.env", "/work")
    );
    let mut ordered = Bwrap::default();
    ordered.overlaid(Path::new("/work"), overlay.clone());
    ordered.null_mask(Path::new("/work/.env"));
    let mut expected = overlay;
    expected.extend(words(&["--ro-bind", "/dev/null", "/work/.env"]));
    assert_eq!(ordered.finish().unwrap(), expected);
}

#[test]
fn a_mount_a_rewrite_dropped_shadows_nothing() {
    let build = || {
        let mut bwrap = Bwrap::default();
        bwrap.null_mask(Path::new("/data/app/.env"));
        assert_eq!(bwrap.placed(), 1);
        bwrap.bind_in_place(Mount::RoBindTry, Path::new("/data"));
        assert_eq!(bwrap.placed(), 2);
        bwrap
    };
    let kept = words(&["--ro-bind", "/dev/null", "/data/app/.env"]);
    let mut dropped = build();
    dropped.replace(kept.clone(), &[1]);
    assert_eq!(dropped.finish().unwrap(), kept);
    // The same rewrite that names nothing dropped leaves the mount in force.
    let mut left = build();
    left.replace(kept, &[]);
    assert_eq!(
        left.finish().unwrap_err(),
        shadowed("/data/app/.env", "/data")
    );
}

fn parent_dir(target: &str) -> MountOrder {
    MountOrder {
        refusal: Refusal::ParentDir(target.into()),
    }
}

/// `/data/x/..` is `/data` to a reader of the words and may be anywhere to
/// the box, so a bind spelled so after a mask at `/data/app/.env` is
/// refused, not taken for a mount beside it.
#[test]
fn a_bind_spelled_with_a_parent_segment_is_refused_after_a_mask() {
    for mount in Mount::ALL {
        let mut bwrap = Bwrap::default();
        bwrap.null_mask(Path::new("/data/app/.env"));
        bwrap.bind_in_place(mount, Path::new("/data/x/.."));
        assert_eq!(bwrap.finish().unwrap_err(), parent_dir("/data/x/.."));
    }
}

type Place = fn(&mut Bwrap, &Path);

/// Each call that places a mount, by its kind.
const KINDS: [(&str, Place); 4] = [
    ("overlay", |bwrap, target| {
        bwrap.overlaid(target, words(&["--tmp-overlay", "/work"]));
    }),
    ("tmpfs", |bwrap, target| bwrap.tmpfs(target)),
    ("mask", |bwrap, target| bwrap.null_mask(target)),
    ("bind", |bwrap, target| {
        bwrap.bind(Mount::Bind, Path::new("/host"), target);
    }),
];

/// A `..` is refused in every kind of target, wherever it stands and with
/// no mask placed at all.
#[test]
fn a_parent_segment_is_refused_in_every_kind_of_mount_target() {
    for (kind, place) in KINDS {
        for target in ["/a/..", "/a/../b", "../a", "/a/b/../.."] {
            let mut bwrap = Bwrap::default();
            place(&mut bwrap, Path::new(target));
            assert_eq!(bwrap.finish().unwrap_err(), parent_dir(target), "{kind}");
        }
    }
}

/// A `..` is checked on the mounts the argv still holds, and a name that
/// only contains dots is no parent segment; a `.` segment and a doubled
/// or trailing `/` are the same path and are still read as one.
#[test]
fn only_a_parent_segment_is_refused_and_a_dropped_one_is_not() {
    let mut named = Bwrap::default();
    named.bind_in_place(Mount::Bind, Path::new("/a/..b"));
    named.bind_in_place(Mount::Bind, Path::new("/a/b.."));
    named.bind_in_place(Mount::Bind, Path::new("/a/./c//"));
    assert_eq!(named.finish().unwrap().len(), 9);

    let mut dropped = Bwrap::default();
    dropped.bind_in_place(Mount::Bind, Path::new("/a/.."));
    dropped.replace(Vec::new(), &[0]);
    assert_eq!(dropped.finish().unwrap(), Vec::<String>::new());

    let mut spelled = Bwrap::default();
    spelled.null_mask(Path::new("/data/app/.env"));
    spelled.bind_in_place(Mount::Bind, Path::new("/data/./"));
    assert_eq!(
        spelled.finish().unwrap_err(),
        shadowed("/data/app/.env", "/data/./")
    );
}

#[test]
fn the_parent_refusal_names_the_target_in_its_own_words() {
    assert_eq!(
        parent_dir("/data/x/..").to_string(),
        "the mount at /data/x/.. spells a `..` segment, which the box resolves through its own \
         symlinks, so the mounts it covers cannot be told; a mount target is spelled without it"
    );
}

fn relative(target: &str) -> MountOrder {
    MountOrder {
        refusal: Refusal::Relative(target.into()),
    }
}

/// `data` is no path under `/data` to a reader of the words and may be one
/// to the box, so a relative bind after a mask at `/data/app/.env` is
/// refused, not taken for a mount beside it.
#[test]
fn a_relative_bind_is_refused_after_a_mask() {
    for mount in Mount::ALL {
        for target in ["data", "./data", "."] {
            let mut bwrap = Bwrap::default();
            bwrap.null_mask(Path::new("/data/app/.env"));
            bwrap.bind_in_place(mount, Path::new(target));
            assert_eq!(bwrap.finish().unwrap_err(), relative(target));
        }
    }
}

#[test]
fn a_relative_target_is_refused_in_every_kind_of_mount_target() {
    for (kind, place) in KINDS {
        for target in ["data", "./data", ".", ""] {
            let mut bwrap = Bwrap::default();
            place(&mut bwrap, Path::new(target));
            assert_eq!(bwrap.finish().unwrap_err(), relative(target), "{kind}");
        }
    }
}

#[test]
fn a_made_target_is_held_to_the_spelling_of_a_mounted_one() {
    let refused = [
        ("data", relative("data")),
        ("./data", relative("./data")),
        (".", relative(".")),
        ("", relative("")),
        ("/a/..", parent_dir("/a/..")),
        ("../a", parent_dir("../a")),
    ];
    for flag in ["--proc", "--dev", "--dir"] {
        for (target, refusal) in &refused {
            let mut bwrap = Bwrap::default();
            bwrap.made(flag, target);
            assert_eq!(&bwrap.finish().unwrap_err(), refusal, "{flag}");
        }
        let mut rooted = Bwrap::default();
        rooted.made(flag, "/a");
        assert_eq!(rooted.finish().unwrap(), words(&[flag, "/a"]));
    }
}

#[test]
fn the_relative_refusal_names_the_target_in_its_own_words() {
    assert_eq!(
        relative("./data").to_string(),
        "the mount at ./data is not absolute, so the mounts it covers cannot be told; a mount \
         target is spelled from `/`"
    );
}
