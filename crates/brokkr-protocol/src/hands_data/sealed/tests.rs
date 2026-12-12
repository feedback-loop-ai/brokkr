//! The reach record on its own (decision 0132 ruling 9): each part a
//! constructor is handed is the part its accessor reads back, and the bytes
//! it is written as, which a reservation an earlier build wrote holds too.

use std::path::Path;

use super::*;

/// A reach with every part present, no two alike.
fn whole() -> Sealed {
    let source = |path: &str, identity| Source::new(path.into(), identity);
    Sealed::new(
        "/home".into(),
        source("/work", Some((1, 2))),
        Some(Git::new(
            source("/work/.git", Some((3, 4))),
            source("/common", None),
        )),
        vec![source("/first", Some((5, 6))), source("/second", None)],
        Some(Store::new("/place".into(), "/spelling".into())),
    )
}

#[test]
fn each_part_a_reach_is_made_of_is_the_part_it_reads_back() {
    let reach = whole();
    let read = |source: &Source| (source.path().to_path_buf(), source.identity());
    let at = |path: &str, identity| (PathBuf::from(path), identity);
    assert_eq!(reach.home(), Some(Path::new("/home")));
    assert_eq!(read(reach.worktree()), at("/work", Some((1, 2))));
    let git = reach.git().unwrap();
    assert_eq!(read(git.dir()), at("/work/.git", Some((3, 4))));
    assert_eq!(read(git.common()), at("/common", None));
    let binds: Vec<_> = reach.binds().iter().map(read).collect();
    assert_eq!(binds, [at("/first", Some((5, 6))), at("/second", None)]);
    let store = reach.store().unwrap();
    assert_eq!(
        (store.place(), store.spelling()),
        (Path::new("/place"), Path::new("/spelling"))
    );
    let nothing = Sealed::default();
    assert_eq!((nothing.git(), nothing.store()), (None, None));
}

#[test]
fn a_reach_is_written_as_its_parts_and_read_back_whole() {
    let written = concat!(
        r#"{"home":"/home","worktree":{"path":"/work","identity":[1,2]},"#,
        r#""git":{"dir":{"path":"/work/.git","identity":[3,4]},"#,
        r#""common":{"path":"/common","identity":null}},"#,
        r#""binds":[{"path":"/first","identity":[5,6]},{"path":"/second","identity":null}],"#,
        r#""store":{"place":"/place","spelling":"/spelling"}}"#,
    );
    assert_eq!(serde_json::to_string(&whole()).unwrap(), written);
    let read = crate::object::json(written, |reader| Sealed::read_driver(reader));
    assert_eq!(read.unwrap(), whole());
}

#[test]
fn private_common_round_trips_wire_and_driver_reader() {
    let source = |path: &str, identity| Source::new(path.into(), identity);
    let private = PrivateCommon::new(
        source("/tmp/store", Some((7, 8))),
        source("/tmp/trusted", Some((9, 10))),
    );
    assert_eq!(private.store().path(), Path::new("/tmp/store"));
    assert_eq!(private.trusted().path(), Path::new("/tmp/trusted"));
    let reach = whole().with_private_common(private.clone());
    assert_eq!(reach.private_common(), Some(&private));
    let json = serde_json::to_string(&reach).unwrap();
    assert!(json.contains(r#""private_common":{"store":{"path":"/tmp/store""#));
    let read = crate::object::json(&json, |reader| Sealed::read_driver(reader)).unwrap();
    assert_eq!(read, reach);
    let direct: Sealed = serde_json::from_str(&json).unwrap();
    assert_eq!(direct, reach);
    assert_eq!(whole().private_common(), None);
}
