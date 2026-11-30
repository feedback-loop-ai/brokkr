use super::*;

fn words(argv: &[&str]) -> Vec<String> {
    argv.iter().map(|word| word.to_string()).collect()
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
    bwrap.replace(words(&["bwrap", "--bind-fd", "7", "/b"]));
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
            assert_eq!(
                refused,
                MountOrder {
                    masked: "/git/config".into(),
                    shadowing: target.into(),
                }
            );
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
