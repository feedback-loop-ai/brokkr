use super::*;
use std::os::unix::fs::{symlink, PermissionsExt};

#[test]
fn slice_b_observe_edges() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let owner = BudgetOwner::SharedConfig;
    let place = Place::new(0, 0, RecordClass::Content);

    let mut observer = Observer::new(None);

    // record_reached on missing path (symlink_metadata error closure).
    assert!(observer
        .record_reached(&root.join("missing"), &owner, place, RouteUse::Direction)
        .is_err());

    // record_reached on unreadable regular file with RouteUse::Direction (not Config).
    let secret = root.join("secret");
    std::fs::write(&secret, "top").unwrap();
    std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o000)).unwrap();
    let dir_err = observer.record_reached(&secret, &owner, place, RouteUse::Direction);
    std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(dir_err.is_err());

    // start_content_root on missing path (meta error closure).
    assert!(observer
        .start_content_root(
            &root.join("no-root"),
            &root.join("no-root"),
            Scope::Whole,
            owner.clone(),
            place,
            false
        )
        .is_err());

    // visit_child and visit_data_link with "/" (file_name() == None).
    observer
        .visit_child(Path::new("/"), Path::new("/"), Scope::Whole, &owner, place)
        .unwrap();
    let root_meta = std::fs::symlink_metadata("/").unwrap();
    observer
        .visit_data_link(Path::new("/"), &root_meta, Path::new("/"), &owner, place)
        .unwrap();

    // visit_record_symlink with name "hooks" in non-Admin scope (Scope::Whole) -> hits
    // both `scope == Scope::Admin && name == b"hooks"` false branch and `(other, _) => other`.
    let target_dir = root.join("hook_target");
    std::fs::create_dir(&target_dir).unwrap();
    let whole_hooks = root.join("hooks");
    symlink(&target_dir, &whole_hooks).unwrap();
    let link_meta = std::fs::symlink_metadata(&whole_hooks).unwrap();
    observer
        .visit_record_symlink(&whole_hooks, &link_meta, Scope::Whole, &owner, place)
        .unwrap();

    // is_module_root: HEAD is a symlink (true) and HEAD is a directory (false).
    let mod_sym = root.join("mod_sym");
    std::fs::create_dir(&mod_sym).unwrap();
    symlink(&secret, mod_sym.join("HEAD")).unwrap();
    assert!(observer.is_module_root(&mod_sym).unwrap());

    let mod_dir = root.join("mod_dir");
    std::fs::create_dir_all(mod_dir.join("HEAD")).unwrap();
    assert!(!observer.is_module_root(&mod_dir).unwrap());

    // observe_alternates: non-existent objects dir (canonical_dir == None).
    observer
        .observe_alternates(&root.join("no_objects"), owner.clone(), place, &owner)
        .unwrap();

    // observe_alternates: info/alternates is a directory (!kind.is_file()).
    let obj_dir_alt = root.join("obj_dir_alt");
    std::fs::create_dir_all(obj_dir_alt.join("info/alternates")).unwrap();
    observer
        .observe_alternates(&obj_dir_alt, owner.clone(), place, &owner)
        .unwrap();
    // Second call on same objects dir hits alternates_seen.insert == false.
    observer
        .observe_alternates(&obj_dir_alt, owner.clone(), place, &owner)
        .unwrap();

    // observe_alternates: invalid quoted line -> answers_unquote error closure.
    let obj_bad_quote = root.join("obj_bad_quote");
    std::fs::create_dir_all(obj_bad_quote.join("info")).unwrap();
    std::fs::write(obj_bad_quote.join("info/alternates"), "\"unterminated\n").unwrap();
    assert!(observer
        .observe_alternates(&obj_bad_quote, owner.clone(), place, &owner)
        .is_err());

    // observe_alternates: empty quoted string `""` (raw.is_empty()) and line pointing to a regular file (!is_dir()).
    let obj_edges = root.join("obj_edges");
    std::fs::create_dir_all(obj_edges.join("info")).unwrap();
    std::fs::write(
        obj_edges.join("info/alternates"),
        format!("\"\"\n{}\n", secret.display()),
    )
    .unwrap();
    observer
        .observe_alternates(&obj_edges, owner.clone(), place, &owner)
        .unwrap();
}
