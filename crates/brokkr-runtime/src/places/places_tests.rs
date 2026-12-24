use std::path::{Path, PathBuf};

#[path = "../../tests/support/git.rs"]
mod git;
#[path = "../../tests/support/git_child.rs"]
mod git_child;
pub(crate) use git::{run, test_repository};
pub(crate) use git_child::in_clean_git_config;

/// Run the calling test again in a clean child, returning here in the
/// parent ([`in_clean_git_config`]). One line, so a repeated guard makes no
/// clone and costs a file already over its ceiling the fewest lines (#936).
macro_rules! clean_git_config {
    () => {
        if !$crate::places::places_tests::in_clean_git_config() {
            return;
        }
    };
}
pub(crate) use clean_git_config;

use super::{
    base_library, default_map, folder, library, run_local, state_of, unpinned_reason, Kind, Layout,
    Places, PlacesError,
};

/// [`unpinned_reason`] for a fixture whose git questions are answered:
/// these tests plant no repository, so git says the paths are pinned.
fn skips(dir: &Path, name: &str) -> bool {
    unpinned_reason(dir, Path::new(name)).unwrap().is_some()
}

/// Mark `dir` as a recipe library (decision 0083 ruling 4), so a launch
/// from it keeps the library's own `.forge/` layout: the one mark the
/// runtime's launch fixtures plant in a bare temporary workspace.
pub(crate) fn plant_library(dir: &Path) {
    let mark = dir.join("recipes/mark").join(super::BUNDLE);
    std::fs::create_dir_all(mark.parent().unwrap()).unwrap();
    std::fs::write(mark, "{}").unwrap();
}

#[test]
fn a_workspace_without_a_folder_keeps_the_library_layout() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert_eq!(
        Places::of(root).unwrap(),
        Places {
            agents: root.join("agents"),
            adapters: root.join("adapters"),
            recipes: root.join("recipes"),
            map: root.join("realms.json"),
        }
    );
}

#[test]
fn a_workspace_with_a_folder_reads_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = &dir.path().canonicalize().unwrap();
    std::fs::create_dir(root.join(".brokkr")).unwrap();
    assert_eq!(Places::of(root).unwrap(), folder_places(root));
    assert_eq!(state_of(root).unwrap(), Some(root.join(".brokkr/state")));
}

/// The places of the folder at `root`.
fn folder_places(root: &Path) -> Places {
    Places {
        agents: root.join(".brokkr/agents"),
        adapters: root.join(".brokkr/adapters"),
        recipes: root.join(".brokkr/recipes"),
        map: root.join(".brokkr/realms.json"),
    }
}

/// The places are judged at the root the walk reaches (round 634i's
/// first finding): from a subdirectory of a folder repository they are
/// the root folder's, and a `.brokkr` below the root refuses in the
/// CLI's words, as the state does.
#[test]
fn places_are_the_root_folders_from_a_subdirectory() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    test_repository(&root);
    std::fs::create_dir_all(root.join(".brokkr")).unwrap();
    let deep = root.join("src/deep");
    std::fs::create_dir_all(&deep).unwrap();
    assert_eq!(Places::of(&deep).unwrap(), folder_places(&root));
    assert_eq!(default_map(&deep).unwrap(), None);

    std::fs::create_dir(root.join("src/.brokkr")).unwrap();
    let src = root.join("src");
    let nested = |refused: &PlacesError| matches!(refused, PlacesError::Nested { path, root: at } if *path == src && *at == root);
    assert!(nested(&state_of(&deep).unwrap_err()));
    let refused = Places::of(&deep).unwrap_err();
    assert!(nested(&refused), "{refused:?}");
    assert_eq!(
        refused.to_string(),
        format!(
            "{}/.brokkr is not at this repository's root {} (decision 0083); Brokkr reads only \
             {}/.brokkr: move or remove it",
            src.display(),
            root.display(),
            root.display()
        )
    );
}

/// The walk is over the real directory's ancestors (round 634j's first
/// finding): a workspace reached through a link is judged where it
/// stands, so a `.brokkr` above the real directory refuses though the
/// link's own name has none above it; and a workspace that cannot be
/// resolved refuses by name.
#[test]
fn a_linked_workspace_is_walked_from_its_real_directory() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    test_repository(&root);
    plant_library(&root);
    let (real, link) = (root.join("other/deep"), root.join("src"));
    std::fs::create_dir_all(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let layout = Layout::discover(&link).unwrap();
    assert_eq!(
        (layout.cwd(), layout.root()),
        (real.as_path(), root.as_path())
    );
    assert_eq!(layout.workspace(), link);

    std::fs::create_dir(root.join("other/.brokkr")).unwrap();
    let refused = Layout::discover(&link).unwrap_err();
    let other = root.join("other");
    assert!(
        matches!(refused, PlacesError::Nested { ref path, root: ref at } if *path == other && *at == root),
        "{refused:?}"
    );
    assert_eq!(
        refused.to_string(),
        format!(
            "{}/.brokkr is not at this repository's root {} (decision 0083); Brokkr reads only \
             {}/.brokkr: move or remove it",
            other.display(),
            root.display(),
            root.display()
        )
    );

    let gone = root.join("gone");
    let refused = Layout::discover(&gone).unwrap_err();
    assert!(matches!(refused, PlacesError::Unreadable { ref path, .. } if *path == gone));
    assert_eq!(
        refused.to_string(),
        format!(
            "reading {}: No such file or directory (os error 2)",
            gone.display()
        )
    );
}

/// A dispatch judges a workspace's state by the CLI's one rule (round
/// 634c's second finding): no folder, no library mark and no old layout
/// is no place, refused in the CLI's words rather than read as a
/// library's `.forge/`; an old layout's own entry takes the library
/// column, because a dispatch's journal is always named.
#[test]
fn a_workspace_with_no_place_refuses_its_state() {
    let dir = tempfile::tempdir().unwrap();
    let root = &dir.path().canonicalize().unwrap();
    let refused = state_of(root).unwrap_err();
    assert!(
        matches!(refused, PlacesError::NoPlace { ref cwd, root: ref at } if cwd == root && at == root)
    );
    assert_eq!(
        refused.to_string(),
        format!(
            "no .brokkr/ folder from {} up to {}, and {} is not a recipe library (decision \
             0083); nothing was created: run `brokkr init .` from {}",
            root.display(),
            root.display(),
            root.display(),
            root.display()
        )
    );
    for old in [".forge", "bundle.json"] {
        std::fs::write(root.join(old), "").unwrap();
        assert_eq!(state_of(root).unwrap(), None);
        let unescaped = Kind::Bare.state(root, root, false).unwrap_err();
        assert!(matches!(unescaped, PlacesError::NoPlace { .. }));
        std::fs::remove_file(root.join(old)).unwrap();
    }
    plant_library(root);
    assert_eq!(state_of(root).unwrap(), None);

    // From below the repository's root, the walk reaches it as the CLI's
    // does, and a workspace that cannot be made absolute is unreadable.
    test_repository(root);
    std::fs::create_dir_all(root.join("sub")).unwrap();
    assert_eq!(state_of(&root.join("sub")).unwrap(), None);
    let empty = state_of(Path::new("")).unwrap_err();
    assert_eq!(
        empty.to_string(),
        "reading : cannot make an empty path absolute"
    );
}

/// Whether this process reads what its mode bits forbid, as root does:
/// a permission plant does not bite then.
fn reads_anything(locked: &Path) -> bool {
    std::fs::read_dir(locked).is_ok()
}

fn mode(path: &Path, bits: u32) {
    let mode = std::os::unix::fs::PermissionsExt::from_mode(bits);
    std::fs::set_permissions(path, mode).unwrap();
}

/// A library mark that cannot be read refuses by name, never read as no
/// library (round 634c's first finding): an unlistable `recipes/`, and a
/// `bundle.json` whose presence cannot be read or that links to nothing.
#[test]
fn an_unreadable_library_mark_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let root = &dir.path().canonicalize().unwrap();
    let (recipes, recipe) = (root.join("recipes"), root.join("recipes/x"));
    std::fs::create_dir_all(root.join(".brokkr")).unwrap();
    std::fs::create_dir_all(&recipe).unwrap();
    std::fs::write(recipe.join("bundle.json"), "{}").unwrap();
    assert_eq!(Kind::of(root).unwrap(), Kind::Library);
    mode(&recipes, 0o000);
    if reads_anything(&recipes) {
        mode(&recipes, 0o755);
        eprintln!("skipped: this process reads a mode-000 directory, as root does");
        return;
    }
    let listed = Places::of(root).map(|_| ()).unwrap_err().to_string();
    std::fs::remove_dir(root.join(".brokkr")).unwrap();
    let marked = Kind::of(root).map(|_| ()).unwrap_err();
    mode(&recipes, 0o755);
    let denied = |path: &Path| {
        format!(
            "reading {}: Permission denied (os error 13)",
            path.display()
        )
    };
    assert_eq!(listed, denied(&recipes));
    assert!(matches!(marked, PlacesError::Unreadable { ref path, .. } if *path == recipes));

    let bundle = recipe.join("bundle.json");
    mode(&recipe, 0o000);
    let looked_up = library(root).unwrap_err().to_string();
    mode(&recipe, 0o755);
    assert_eq!(looked_up, denied(&bundle));

    std::fs::remove_file(&bundle).unwrap();
    std::os::unix::fs::symlink(root.join("absent.json"), &bundle).unwrap();
    assert_eq!(
        library(root).unwrap_err().to_string(),
        format!(
            "reading {}: No such file or directory (os error 2)",
            bundle.display()
        )
    );
    std::fs::remove_file(&bundle).unwrap();
    assert!(!library(root).unwrap());
}

/// A recipe library keeps its own layout, a `.brokkr` directory beside
/// `recipes/` included (the operator's ruling 1 of 2026-10-13).
#[test]
fn a_library_holding_a_folder_keeps_the_library_layout() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join(".brokkr")).unwrap();
    std::fs::create_dir_all(root.join("recipes/x")).unwrap();
    assert_eq!(folder(root).unwrap(), Some(root.join(".brokkr")));
    std::fs::write(root.join("recipes/x/bundle.json"), "{}").unwrap();
    assert_eq!(folder(root).unwrap(), None);
    assert_eq!(state_of(root).unwrap(), None);
}

/// The entry is judged by what stands at its name: a link to a
/// directory, or a regular file, is no folder, and refuses rather than
/// falling back to the library layout (round 634b's fourth finding).
#[test]
fn a_linked_or_file_folder_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().canonicalize().unwrap();
    let root = real.as_path();
    let refused = |root: &Path| match Places::of(root) {
        Err(PlacesError::NotADirectory { root }) => root,
        other => panic!("{other:?}"),
    };
    std::fs::create_dir(root.join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(root.join("elsewhere"), root.join(".brokkr")).unwrap();
    assert_eq!(refused(root), root);
    std::fs::remove_file(root.join(".brokkr")).unwrap();
    std::fs::write(root.join(".brokkr"), "").unwrap();
    assert_eq!(refused(root), root);
    assert_eq!(
        folder(root).unwrap_err().to_string(),
        format!(
            "{}/.brokkr is not a directory (decision 0083); Brokkr's folder must be one: move \
             or remove it",
            root.display()
        )
    );
}

/// A `.brokkr` entry that cannot be looked up refuses with its path,
/// never read as no folder. Judged at the root itself, with no walk,
/// because a walk meets the loop first at its `.git`.
#[test]
fn a_folder_that_cannot_be_read_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let looped = dir.path().join("loop");
    std::os::unix::fs::symlink(&looped, &looped).unwrap();
    let folder = looped.join(".brokkr");
    let unreadable = std::fs::symlink_metadata(&folder).unwrap_err();
    let refused = Layout::at(looped.clone(), looped.clone(), &looped).unwrap_err();
    assert!(matches!(refused, PlacesError::Unreadable { ref path, .. } if *path == folder));
    assert_eq!(
        refused.to_string(),
        format!("reading {}: {unreadable}", folder.display())
    );
}

/// The default map's one presence rule (round 634b's first finding):
/// nothing is no map, a file or a link to one is the map, and anything
/// else refuses with its path.
#[test]
fn the_default_map_is_a_file_or_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let map = root.join("realms.json");
    assert_eq!(default_map(root).unwrap(), None);
    std::fs::write(root.join("map.json"), "{}").unwrap();
    std::os::unix::fs::symlink(root.join("map.json"), &map).unwrap();
    assert_eq!(default_map(root).unwrap(), Some(map.clone()));
    std::fs::remove_file(&map).unwrap();
    std::fs::write(&map, "{}").unwrap();
    assert_eq!(default_map(root).unwrap(), Some(map.clone()));

    std::fs::remove_file(&map).unwrap();
    std::fs::create_dir(&map).unwrap();
    let refused = default_map(root).unwrap_err();
    assert!(matches!(refused, PlacesError::MapNotAFile { ref path } if *path == map));
    assert_eq!(
        refused.to_string(),
        format!(
            "{} is not a file (decision 0083): the default realms map is a file, or a link to \
             one; move or remove it",
            map.display()
        )
    );
    std::fs::remove_dir(&map).unwrap();
    std::os::unix::fs::symlink(root.join("absent.json"), &map).unwrap();
    let refused = default_map(root).unwrap_err();
    assert!(matches!(refused, PlacesError::MapDangling { ref path } if *path == map));
    assert_eq!(
        refused.to_string(),
        format!(
            "{} is a link to nothing (decision 0083 ruling 4: a linked entry is the entry); mend \
             or remove the link",
            map.display()
        )
    );
    std::fs::remove_file(&map).unwrap();
    std::os::unix::fs::symlink(&map, &map).unwrap();
    let refused = default_map(root).unwrap_err();
    assert!(matches!(refused, PlacesError::Unreadable { ref path, .. } if *path == map));
}

/// Every spelling of one entry is judged at the entry itself (#697): a
/// link to nothing spelled with a trailing separator, or a trailing `.`,
/// fails `NotFound` as the bare spelling does, never read as nothing
/// there, and a file so spelled resolves to the file.
#[test]
fn an_entry_is_resolved_whatever_its_spelling() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (link, file) = (root.join("link"), root.join("file"));
    std::os::unix::fs::symlink("gone", &link).unwrap();
    std::fs::write(&file, "").unwrap();
    let spellings = |at: &Path| {
        let at = at.display();
        [
            format!("{at}"),
            format!("{at}/"),
            format!("{at}/."),
            format!("{at}//"),
        ]
    };
    for spelled in spellings(&link) {
        let unread = super::resolved(Path::new(&spelled)).unwrap_err();
        assert_eq!(unread.kind(), std::io::ErrorKind::NotFound, "{spelled}");
    }
    for spelled in spellings(&file) {
        let real = super::resolved(Path::new(&spelled)).unwrap();
        assert_eq!(real.as_deref().map(Path::as_os_str), Some(file.as_os_str()));
    }
    let absent = super::resolved(&root.join("absent/")).unwrap();
    assert_eq!(absent, None);
}

/// A workspace that is a file holds no map it can read: its place
/// refuses as unreadable, never as no map.
#[test]
fn a_map_place_that_cannot_be_read_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    std::fs::write(&file, "").unwrap();
    let refused = default_map(&file).unwrap_err();
    let map = file.join("realms.json");
    let unreadable = std::fs::metadata(&map).unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!("reading {}: {unreadable}", map.display())
    );
}

#[test]
fn the_run_local_directory_is_the_state_handed_else_the_workdirs_forge() {
    let workdir = Path::new("/repo");
    assert_eq!(run_local(None, workdir), PathBuf::from("/repo/.forge"));
    let state = Path::new("/root/.brokkr/state");
    assert_eq!(run_local(Some(state), workdir), state);
}

/// A repository root holding the folder, canonical, and the directory
/// that keeps it.
fn folder_root() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    test_repository(&root);
    std::fs::create_dir(root.join(".brokkr")).unwrap();
    (dir, root)
}

/// Only a folder bundle skips its top-level `state/`; every other bundle
/// pins it, as before decision 0083. A `.brokkr` is the folder by the
/// layout's judgement and never by its name (round 634k's second
/// finding): one below the root, a library's recipe, and a library
/// root's own `.brokkr` each pin their `state/`.
#[test]
fn only_a_folder_bundle_skips_its_state() {
    clean_git_config!();
    let (_dir, root) = folder_root();
    let (folder, library) = (root.join(".brokkr"), root.join("recipes/state"));
    assert!(skips(&folder, "state"));
    assert!(!skips(&library, "state"));
    assert!(skips(&library, "dialects"));
    assert!(!skips(&folder, "roles"));
    let (nested, recipe) = (root.join("sub/.brokkr"), root.join("recipes/.brokkr"));
    std::fs::create_dir_all(&nested).unwrap();
    assert!(!skips(&nested, "state"));
    plant_library(&root);
    std::fs::create_dir_all(&recipe).unwrap();
    assert!(!skips(&recipe, "state"));
    assert!(!skips(&folder, "state"));
}

/// Only a folder bundle skips its top-level `recipes/`, the shelf (#696);
/// a library's recipe, and a library root's own `.brokkr`, pin theirs.
#[test]
fn only_a_folder_bundle_skips_its_shelf() {
    clean_git_config!();
    let (_dir, root) = folder_root();
    let (folder, recipe) = (root.join(".brokkr"), root.join("recipes/x"));
    assert!(skips(&folder, "recipes"));
    assert!(!skips(&recipe, "recipes"));
    assert!(!skips(&root.join(".brokkr/recipes/x"), "recipes"));
    plant_library(&root);
    assert!(!skips(&folder, "recipes"));
    let holds = [
        super::Skip::State,
        super::Skip::Shelf,
        super::Skip::Workspace,
    ]
    .map(super::unpinned_holds);
    assert_eq!(
        holds,
        [
            "the folder's runtime state, which a run writes",
            "the folder's shelf, whose named recipes are bundles of their own (#696)",
            "operator configuration",
        ]
    );
}

/// A folder bundle composes its base from its shelf (#696, amending
/// decision 0083 ruling 1), never the repository root; every other layer,
/// a shelf recipe and a library root's own `.brokkr` included, from its
/// parent.
#[test]
fn only_a_folder_bundle_composes_from_its_shelf() {
    let (_dir, root) = folder_root();
    let folder = root.join(".brokkr");
    assert_eq!(base_library(&folder).unwrap(), root.join(".brokkr/recipes"));
    let shelved = root.join(".brokkr/recipes/x");
    assert_eq!(
        base_library(&shelved).unwrap(),
        root.join(".brokkr/recipes")
    );
    let recipe = root.join("recipes/x");
    assert_eq!(base_library(&recipe).unwrap(), root.join("recipes"));
    plant_library(&root);
    assert_eq!(base_library(&folder).unwrap(), root);
}

/// A layer whose layout cannot be read composes no base, refused by name,
/// and pins its `state/`. A process that reads a mode-000 directory, as
/// root does, skips the case.
#[test]
fn a_folder_bundle_whose_layout_cannot_be_read_refuses_a_base() {
    clean_git_config!();
    let (_dir, root) = folder_root();
    plant_library(&root);
    let (recipes, folder) = (root.join("recipes"), root.join(".brokkr"));
    mode(&recipes, 0o000);
    let judged = (!reads_anything(&recipes)).then(|| {
        let refused = base_library(&folder).unwrap_err();
        (refused, !skips(&folder, "state"))
    });
    mode(&recipes, 0o755);
    let Some((refused, pinned)) = judged else {
        eprintln!("skipped: this process reads a mode-000 directory, as root does");
        return;
    };
    assert!(matches!(refused, crate::CompileError::Invalid(_)));
    assert_eq!(
        refused.to_string(),
        format!(
            "bundle: reading {}: Permission denied (os error 13)",
            recipes.display()
        )
    );
    assert!(pinned);
}

fn assert_beside_host_file(
    file_name: &str,
    lookup: fn(
        Option<std::ffi::OsString>,
        Option<std::ffi::OsString>,
    ) -> Result<PathBuf, crate::admission::HostError>,
) {
    let placed = |xdg: Option<&str>, home: Option<&str>| {
        let (xdg, home) = (xdg.map(Into::into), home.map(Into::into));
        let found = lookup(xdg.clone(), home.clone()).map_err(|e| e.to_string());
        let host = crate::admission::host_file(xdg, home).map_err(|e| e.to_string());
        (found, host.map(|file| file.with_file_name(file_name)))
    };
    for (xdg, home, expected) in [
        (Some("/x"), Some("/h"), format!("/x/brokkr/{file_name}")),
        (None, Some("/h"), format!("/h/.config/brokkr/{file_name}")),
        (
            Some("relative"),
            Some("/h"),
            format!("/h/.config/brokkr/{file_name}"),
        ),
    ] {
        let (found, beside) = placed(xdg, home);
        assert_eq!(found, Ok(PathBuf::from(expected)), "{xdg:?}");
        assert_eq!(found, beside, "{xdg:?}");
    }
    let unplaced = "no host configuration can be found: neither XDG_CONFIG_HOME nor HOME \
                    names an absolute directory";
    let (found, beside) = placed(None, Some("relative"));
    assert_eq!(found, Err(unplaced.to_string()));
    assert_eq!(found, beside);
    assert!(matches!(
        lookup(None, None),
        Err(crate::admission::HostError::Unplaced)
    ));
}

/// The personal shelf stands beside `host.json`, in the one directory
/// `host_file` finds it in (#697): under `$XDG_CONFIG_HOME`, else
/// `$HOME/.config`, and refused in its words where neither is absolute.
#[test]
fn the_personal_shelf_stands_beside_the_host_file() {
    assert_beside_host_file("recipes", super::personal_shelf);
}

/// The host secrets store stands beside `host.json` (#1461 ruling A):
/// `secrets.env` under `$XDG_CONFIG_HOME/brokkr`, else `$HOME/.config/brokkr`,
/// refused with `HostError::Unplaced` where neither names an absolute directory.
#[test]
fn the_host_secrets_store_stands_beside_the_host_file() {
    assert_beside_host_file("secrets.env", super::host_secrets);
}

/// #908: a path that does not start with a name has no first name, and a
/// path with a component that is not a plain name has no spelling git is
/// asked about; each answers `None` rather than a lossy guess.
#[test]
fn a_path_that_is_not_plain_names_is_never_spelled_for_git() {
    assert_eq!(super::first_name(Path::new("../x")), None);
    assert_eq!(super::first_name(Path::new("x/y")), Some("x"));
    assert_eq!(super::relative_text(Path::new("a/../b")), None);
    assert_eq!(
        super::relative_text(Path::new("a/b")),
        Some("a/b".to_string())
    );
}

/// #908: git's refusal keeps its own words, and a refusal git gave in
/// silence still names the verb and the status it answered.
#[cfg(unix)]
#[test]
fn a_git_refusal_names_its_status_with_or_without_stderr() {
    use std::os::unix::process::ExitStatusExt;
    let silent = std::process::Output {
        status: std::process::ExitStatus::from_raw(128 << 8),
        stdout: Vec::new(),
        stderr: Vec::new(),
    };
    assert_eq!(
        super::git_refusal(&silent, "check-ignore"),
        "git check-ignore answered exit status: 128"
    );
    let spoken = std::process::Output {
        stderr: b"fatal: not a git repository\n".to_vec(),
        ..silent
    };
    assert_eq!(
        super::git_refusal(&spoken, "check-ignore"),
        "git check-ignore answered exit status: 128: fatal: not a git repository"
    );
}

/// #1461 ruling B: one resolver picks one whole store in order:
/// `--secrets-file`, else workspace store if that file exists, else host store
/// if that file exists, else today's workspace spelling.
#[test]
fn resolve_secrets_store_follows_ruling_b_order() {
    use super::{resolve_secrets_store, SecretsStore, SecretsStoreSource};
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join(".brokkr/state/secrets.env");
    let host = dir.path().join("xdg/brokkr/secrets.env");
    let flag = dir.path().join("explicit.env");

    // Neither store exists -> default workspace spelling.
    let resolved = resolve_secrets_store(None, workspace.clone(), Ok(host.clone())).unwrap();
    assert_eq!(
        resolved,
        SecretsStore {
            path: workspace.clone(),
            source: SecretsStoreSource::Default,
        }
    );
    assert_eq!(resolved.source.word(), "default");

    // Host store exists, workspace does not -> host store.
    std::fs::create_dir_all(host.parent().unwrap()).unwrap();
    std::fs::write(&host, "NAME=fake-1461-value\n").unwrap();
    let resolved = resolve_secrets_store(None, workspace.clone(), Ok(host.clone())).unwrap();
    assert_eq!(
        resolved,
        SecretsStore {
            path: host.clone(),
            source: SecretsStoreSource::Host,
        }
    );
    assert_eq!(resolved.source.word(), "host");

    // Workspace store exists too -> workspace wins whole.
    std::fs::create_dir_all(workspace.parent().unwrap()).unwrap();
    std::fs::write(&workspace, "OTHER=fake-1461-value\n").unwrap();
    let resolved = resolve_secrets_store(None, workspace.clone(), Ok(host.clone())).unwrap();
    assert_eq!(
        resolved,
        SecretsStore {
            path: workspace.clone(),
            source: SecretsStoreSource::Workspace,
        }
    );
    assert_eq!(resolved.source.word(), "workspace");

    // --secrets-file wins over both.
    let resolved =
        resolve_secrets_store(Some(flag.clone()), workspace.clone(), Ok(host.clone())).unwrap();
    assert_eq!(
        resolved,
        SecretsStore {
            path: flag,
            source: SecretsStoreSource::Flag,
        }
    );
    assert_eq!(resolved.source.word(), "flag");
}

/// #1461 H1: `kept_store_place` resolves via the one `store_place` walk,
/// agrees before and after a default run-local folder is created, and refuses
/// a dangling store symlink naming both the link and its target.
#[test]
fn kept_store_place_resolves_once_and_refuses_dangling_link() {
    use super::{kept_store_place, SecretsStore, SecretsStoreError, SecretsStoreSource};
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir_all(real.join(".brokkr")).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();

    let default_before = SecretsStore {
        path: link.join(".brokkr/state/secrets.env"),
        source: SecretsStoreSource::Default,
    };
    let before = kept_store_place(&default_before, &link.join(".brokkr/state"))
        .unwrap()
        .place;
    std::fs::create_dir_all(real.join(".brokkr/state")).unwrap();
    let default_after = SecretsStore {
        path: real.join(".brokkr/state/secrets.env"),
        source: SecretsStoreSource::Default,
    };
    let after = kept_store_place(&default_after, &real.join(".brokkr/state"))
        .unwrap()
        .place;
    assert_eq!(before, after);
    assert_eq!(
        before,
        real.canonicalize()
            .unwrap()
            .join(".brokkr/state/secrets.env")
    );

    let target = real.join("missing.env");
    let dangling = real.join("dangling.env");
    std::os::unix::fs::symlink(&target, &dangling).unwrap();
    let err = kept_store_place(
        &SecretsStore {
            path: dangling.clone(),
            source: SecretsStoreSource::Flag,
        },
        &real.join(".brokkr/state"),
    )
    .unwrap_err();
    assert!(
        matches!(
            &err,
            SecretsStoreError::DanglingLink { link: l, target: t }
                if *l == std::path::absolute(&dangling).unwrap() && *t == target
        ),
        "unexpected error: {err:?}"
    );
    let msg = err.to_string();
    assert!(
        msg.contains(&dangling.display().to_string())
            && msg.contains(&target.display().to_string()),
        "{msg}"
    );
}

/// #1461 H3: candidate existence is decided fail-closed: EACCES on parent,
/// dangling workspace symlink, and non-regular file (directory) each refuse
/// with a typed error naming the path and cause rather than falling through to
/// the host store; a symlink to a regular file resolves and follows to its
/// kept canonical place.
#[test]
fn resolve_secrets_store_refuses_probe_errors_dangling_links_and_non_regular_files() {
    use super::{kept_store_place, resolve_secrets_store, SecretsStoreError, SecretsStoreSource};
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let host = dir.path().join("xdg/brokkr/secrets.env");
    std::fs::create_dir_all(host.parent().unwrap()).unwrap();
    std::fs::write(&host, "KEY=host\n").unwrap();

    // 1. Workspace store under a mode-000 parent directory refuses (EACCES)
    // and never falls through to the host store.
    let shut_dir = dir.path().join("shut");
    std::fs::create_dir_all(&shut_dir).unwrap();
    let ws_shut = shut_dir.join("secrets.env");
    std::fs::write(&ws_shut, "KEY=ws\n").unwrap();
    std::fs::set_permissions(&shut_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert_mode_000_refuses_process(&shut_dir, &ws_shut);
    let eacces = resolve_secrets_store(None, ws_shut.clone(), Ok(host.clone()));
    std::fs::set_permissions(&shut_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let eacces_err = eacces.unwrap_err();
    assert!(
        matches!(
            &eacces_err,
            SecretsStoreError::Probe { path, kind, .. }
                if *path == ws_shut && *kind == std::io::ErrorKind::PermissionDenied
        ),
        "unexpected error for mode-000 parent: {eacces_err:?}"
    );
    assert!(
        eacces_err
            .to_string()
            .contains(&ws_shut.display().to_string()),
        "{eacces_err}"
    );

    // 2. Dangling workspace store symlink refuses naming link and target.
    let missing_target = dir.path().join("gone.env");
    let ws_dangling = dir.path().join("dangling.env");
    std::os::unix::fs::symlink(&missing_target, &ws_dangling).unwrap();
    let dangling_err =
        resolve_secrets_store(None, ws_dangling.clone(), Ok(host.clone())).unwrap_err();
    assert!(
        matches!(
            &dangling_err,
            SecretsStoreError::DanglingLink { link, target }
                if *link == ws_dangling && *target == missing_target
        ),
        "unexpected error for dangling link: {dangling_err:?}"
    );

    // 3. Directory at workspace store path refuses as NotRegularFile.
    let ws_dir = dir.path().join("dir-store.env");
    std::fs::create_dir_all(&ws_dir).unwrap();
    let dir_err = resolve_secrets_store(None, ws_dir.clone(), Ok(host.clone())).unwrap_err();
    assert!(
        matches!(
            &dir_err,
            SecretsStoreError::NotRegularFile { path, file_type }
                if *path == ws_dir && *file_type == "directory"
        ),
        "unexpected error for directory: {dir_err:?}"
    );
    assert!(
        dir_err.to_string().contains("directory")
            && dir_err.to_string().contains(&ws_dir.display().to_string()),
        "{dir_err}"
    );

    // 4. Symlink to a regular file resolves as Workspace and follows to its kept place.
    let real_ws = dir.path().join("real-ws.env");
    std::fs::write(&real_ws, "KEY=ws\n").unwrap();
    let ws_link = dir.path().join("ws-link.env");
    std::os::unix::fs::symlink(&real_ws, &ws_link).unwrap();
    let chosen = resolve_secrets_store(None, ws_link.clone(), Ok(host)).unwrap();
    assert_eq!(chosen.source, SecretsStoreSource::Workspace);
    assert_eq!(
        kept_store_place(&chosen, dir.path()).unwrap().place,
        real_ws.canonicalize().unwrap()
    );
}

/// #1461 M3: when neither `XDG_CONFIG_HOME` nor `HOME` is absolute (so
/// `host_secrets` returns `HostError::Unplaced`), resolving with no flag and no
/// workspace store refuses with `SecretsStoreError::HostUnplaced`, while a
/// workspace store or flag succeeds without consulting the host.
#[test]
fn unplaced_host_refuses_when_consulted_and_skips_for_workspace_or_flag() {
    use super::{host_secrets, resolve_secrets_store, SecretsStoreError, SecretsStoreSource};
    use crate::admission::HostError;

    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join(".brokkr/state/secrets.env");
    let flag = dir.path().join("explicit.env");

    // Neither XDG_CONFIG_HOME nor HOME absolute, no flag, no workspace -> refuse.
    for (xdg, home) in [
        (None, None),
        (Some("relative/xdg".into()), Some("relative/home".into())),
    ] {
        let err =
            resolve_secrets_store(None, workspace.clone(), host_secrets(xdg, home)).unwrap_err();
        assert!(
            matches!(&err, SecretsStoreError::HostUnplaced(inner) if matches!(**inner, HostError::Unplaced)),
            "unexpected error: {err:?}"
        );
    }

    // With --secrets-file flag -> host is never consulted -> succeeds.
    let chosen = resolve_secrets_store(
        Some(flag.clone()),
        workspace.clone(),
        host_secrets(None, None),
    )
    .unwrap();
    assert_eq!(chosen.source, SecretsStoreSource::Flag);
    assert_eq!(chosen.path, flag);

    // With a workspace store present -> host is never consulted -> resolves to workspace.
    std::fs::create_dir_all(workspace.parent().unwrap()).unwrap();
    std::fs::write(&workspace, "KEY=ws\n").unwrap();
    let chosen = resolve_secrets_store(None, workspace.clone(), host_secrets(None, None)).unwrap();
    assert_eq!(chosen.source, SecretsStoreSource::Workspace);
    assert_eq!(chosen.path, workspace);
}

/// #1461 L5, S1: `kept_store_place` is the one rule shared by launch pinning
/// and the kept place: a store is the run-local folder's for `Default` and for
/// any store whose resolved parent is `run_local`'s place, and not for external
/// flags and host stores.
#[test]
fn kept_store_place_classifies_default_run_local_and_external_stores() {
    use super::{kept_store_place, SecretsStore, SecretsStoreSource};

    let dir = tempfile::tempdir().unwrap();
    let rl = dir.path().join(".brokkr/state");
    let other = dir.path().join("other");
    std::fs::create_dir_all(&rl).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    let in_run_local = |path: PathBuf, source| {
        kept_store_place(&SecretsStore { path, source }, &rl)
            .unwrap()
            .in_run_local
    };
    let (flag, default) = (SecretsStoreSource::Flag, SecretsStoreSource::Default);
    assert!(in_run_local(other.join("secrets.env"), default));
    assert!(in_run_local(rl.join("secrets.env"), flag));
    assert!(in_run_local(
        rl.join("secrets.env"),
        SecretsStoreSource::Workspace
    ));
    assert!(!in_run_local(
        other.join("secrets.env"),
        SecretsStoreSource::Host
    ));
    assert!(!in_run_local(other.join("secrets.env"), flag));
}

/// #1461 S1: a `--secrets-file` spelled through a linked ancestor of a
/// run-local folder that does not stand yet is judged by its place: it is the
/// run-local folder's, and its kept place is the canonical spelling's.
#[test]
fn kept_store_place_judges_a_store_through_a_linked_ancestor_by_its_place() {
    use super::{kept_store_place, KeptStore, SecretsStore, SecretsStoreSource};

    let dir = tempfile::tempdir().unwrap();
    let hidden = dir.path().join("real/.brokkr");
    std::fs::create_dir_all(&hidden).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(dir.path().join("real"), &link).unwrap();
    let run_local = hidden.canonicalize().unwrap().join("state");
    let flag = |path: PathBuf| SecretsStore {
        path,
        source: SecretsStoreSource::Flag,
    };

    let canonical = kept_store_place(&flag(run_local.join("secrets.env")), &run_local).unwrap();
    assert_eq!(
        canonical,
        KeptStore {
            place: run_local.join("secrets.env"),
            in_run_local: true,
        }
    );
    let spelled = flag(link.join(".brokkr/state/secrets.env"));
    assert_eq!(kept_store_place(&spelled, &run_local).unwrap(), canonical);
    // The run-local folder spelled through the link, too.
    let linked_run_local = link.join(".brokkr/state");
    assert_eq!(
        kept_store_place(&spelled, &linked_run_local).unwrap(),
        canonical
    );
    assert!(!run_local.exists());
}

/// #1461 S1: nothing else loosens. A link that leads outside the run-local
/// folder, a `..` path and a link to nowhere are each judged as before: a
/// store beside the folder is not its folder's, one in a folder that is
/// missing, or reached through one that is, refuses, and a dangling store
/// link refuses naming the link and its target.
#[test]
fn kept_store_place_still_refuses_what_it_refused_through_a_link() {
    use super::{kept_store_place, SecretsStore, SecretsStoreError, SecretsStoreSource};
    use std::io::ErrorKind::NotFound;

    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir_all(real.join(".brokkr")).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let (out, gone) = (dir.path().join("out"), dir.path().join("gone"));
    std::os::unix::fs::symlink(&elsewhere, &out).unwrap();
    std::os::unix::fs::symlink(dir.path().join("nowhere"), &gone).unwrap();
    let run_local = real.canonicalize().unwrap().join(".brokkr/state");
    let flag = |path: PathBuf| SecretsStore {
        path,
        source: SecretsStoreSource::Flag,
    };
    let refused = |path: PathBuf| match kept_store_place(&flag(path.clone()), &run_local) {
        Err(SecretsStoreError::Unresolvable { path: at, kind, .. }) if at == path => kind,
        other => panic!("expected Unresolvable for {}: {other:?}", path.display()),
    };

    // A link leading outside the run-local folder: a store in a folder that
    // stands is its own place, not the run-local folder's.
    let beside = kept_store_place(&flag(out.join("secrets.env")), &run_local).unwrap();
    assert_eq!(
        beside.place,
        elsewhere.canonicalize().unwrap().join("secrets.env")
    );
    assert!(!beside.in_run_local);
    // ... and one in a folder that does not stand refuses, though the same
    // spelling would be accepted in the run-local folder.
    assert_eq!(refused(out.join("state/secrets.env")), NotFound);
    // A `..` path cannot reach through a run-local folder that does not stand,
    // and, where it stands, reaches its neighbour, not the folder.
    assert_eq!(refused(run_local.join("../secrets.env")), NotFound);
    // A link that stands but leads nowhere, with entries below it, refuses.
    assert_eq!(refused(gone.join("state/secrets.env")), NotFound);
    std::fs::create_dir_all(&run_local).unwrap();
    let up = kept_store_place(&flag(run_local.join("../secrets.env")), &run_local).unwrap();
    assert_eq!(up.place, run_local.parent().unwrap().join("secrets.env"));
    assert!(!up.in_run_local);
    // A dangling store link refuses naming the link and its target, through
    // a linked ancestor of the folder it lies in.
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let target = dir.path().join("missing.env");
    std::os::unix::fs::symlink(&target, run_local.join("secrets.env")).unwrap();
    let spelled = link.join(".brokkr/state/secrets.env");
    let err = kept_store_place(&flag(spelled.clone()), &run_local).unwrap_err();
    assert!(
        matches!(
            &err,
            SecretsStoreError::DanglingLink { link, target: t } if *link == spelled && t == &target
        ),
        "unexpected error: {err:?}"
    );
}

/// #1461 S1 (fix round 1461cr1): a run-local folder that is a link to an
/// absent folder is no place, so a store spelled at that absent folder is
/// refused as it is in any other absent folder, not taken as the run-local
/// folder's. A store in the same absent folder where the link leads outside
/// the run-local folder is judged as before.
#[test]
fn kept_store_place_never_takes_a_dangling_run_local_link_as_a_place() {
    use super::{kept_store_place, SecretsStore, SecretsStoreError, SecretsStoreSource};
    use std::io::ErrorKind::NotFound;

    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let state_parent = base.join("repo/.brokkr");
    std::fs::create_dir_all(&state_parent).unwrap();
    let absent = base.join("absent");
    let run_local = state_parent.join("state");
    std::os::unix::fs::symlink(&absent, &run_local).unwrap();
    let flag = |path: PathBuf| SecretsStore {
        path,
        source: SecretsStoreSource::Flag,
    };

    for path in [absent.join("secrets.env"), run_local.join("secrets.env")] {
        match kept_store_place(&flag(path.clone()), &run_local) {
            Err(SecretsStoreError::Unresolvable { path: at, kind, .. }) if at == path => {
                assert_eq!(kind, NotFound);
            }
            other => panic!("expected Unresolvable for {}: {other:?}", path.display()),
        }
    }
    // The folder made, the same spelling is the folder's, as it was.
    std::fs::create_dir(&absent).unwrap();
    let made = kept_store_place(&flag(absent.join("secrets.env")), &run_local).unwrap();
    assert_eq!(made.place, absent.join("secrets.env"));
    assert!(made.in_run_local);
}

/// #1461 L6: every arm of the single store-entry classifier
/// (`classify_store_entry` / `classify_store_entry_with`): absent, regular
/// file, `symlink_metadata` error, symlink to file, dangling symlink,
/// `read_link` failure after `symlink_metadata` succeeded (never collapses to
/// `DanglingLink { target: "" }`), and symlink loop (`metadata` non-NotFound
/// error).
#[test]
fn classify_store_entry_covers_every_arm_including_failed_read_link() {
    use super::secrets::{classify_store_entry, classify_store_entry_with};
    use super::SecretsStoreError;
    use std::io::ErrorKind;
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();

    // 1. NotFound -> Ok(None)
    assert!(classify_store_entry(&dir.path().join("absent.env"))
        .unwrap()
        .is_none());

    // 2. Non-symlink regular file -> Ok(Some(meta))
    let regular = dir.path().join("regular.env");
    std::fs::write(&regular, "K=v\n").unwrap();
    let meta = classify_store_entry(&regular).unwrap().expect("some meta");
    assert!(meta.file_type().is_file());

    // 3. symlink_metadata non-NotFound error (mode-000 parent) -> Probe(PermissionDenied)
    let shut = dir.path().join("shut");
    std::fs::create_dir(&shut).unwrap();
    let blocked = shut.join("secrets.env");
    std::fs::write(&blocked, "K=v\n").unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert_mode_000_refuses_process(&shut, &blocked);
    let probe_err = classify_store_entry(&blocked);
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        matches!(
            probe_err,
            Err(SecretsStoreError::Probe { ref path, kind: ErrorKind::PermissionDenied, .. })
                if *path == blocked
        ),
        "unexpected error for mode-000 parent: {probe_err:?}"
    );

    // 4. Symlink to existing file -> Ok(Some(target_meta))
    let good_link = dir.path().join("good-link.env");
    std::os::unix::fs::symlink(&regular, &good_link).unwrap();
    let target_meta = classify_store_entry(&good_link)
        .unwrap()
        .expect("target meta");
    assert!(target_meta.file_type().is_file());

    // 5. Dangling symlink with successful read_link -> DanglingLink { link, target }
    let missing_target = dir.path().join("gone.env");
    let dangling = dir.path().join("dangling.env");
    std::os::unix::fs::symlink(&missing_target, &dangling).unwrap();
    let dangling_err = classify_store_entry(&dangling).unwrap_err();
    assert!(
        matches!(
            dangling_err,
            SecretsStoreError::DanglingLink { ref link, ref target }
                if *link == dangling && *target == missing_target
        ),
        "unexpected error for dangling link: {dangling_err:?}"
    );

    // 6. Dangling symlink where read_link fails after symlink_metadata
    // succeeded -> Probe with read_link's io::ErrorKind, never DanglingLink { target: "" }.
    let rl_err = classify_store_entry_with(&dangling, |_| {
        Err(std::io::Error::new(
            ErrorKind::PermissionDenied,
            "simulated read_link EACCES",
        ))
    })
    .unwrap_err();
    assert!(
        matches!(
            rl_err,
            SecretsStoreError::Probe { ref path, kind: ErrorKind::PermissionDenied, .. }
                if *path == dangling
        ),
        "failed read_link must refuse with typed Probe cause, not DanglingLink: {rl_err:?}"
    );

    // 7. Symlink loop (metadata returns non-NotFound error) -> Probe(FilesystemLoop)
    let loop_a = dir.path().join("loop-a.env");
    let loop_b = dir.path().join("loop-b.env");
    std::os::unix::fs::symlink(&loop_b, &loop_a).unwrap();
    std::os::unix::fs::symlink(&loop_a, &loop_b).unwrap();
    let loop_err = classify_store_entry(&loop_a).unwrap_err();
    let expected_loop = std::io::Error::from(rustix::io::Errno::LOOP).kind();
    assert!(
        matches!(
            loop_err,
            SecretsStoreError::Probe { ref path, kind, .. }
                if *path == loop_a && kind == expected_loop
        ),
        "unexpected error for symlink loop: {loop_err:?}"
    );
}

/// Assert that a planted mode-000 directory `dir` actually refuses traversal to
/// `child` in this process (#1461 I2). Restores `0o700` before panicking if the
/// premise does not hold (for example, when tests run as root with
/// `CAP_DAC_OVERRIDE`) so the suite fails loudly rather than passing untested.
pub(crate) fn assert_mode_000_refuses_process(dir: &Path, child: &Path) {
    use std::os::unix::fs::PermissionsExt;

    let check = std::fs::symlink_metadata(child);
    if !matches!(&check, Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied) {
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        panic!(
            "planted mode-000 directory '{}' did not refuse this process when probing '{}' \
             ({check:?}); refusing to pass untested (tests may be running as root)",
            dir.display(),
            child.display()
        );
    }
}

/// #1461 I2: `assert_mode_000_refuses_process` panics loudly naming root when
/// the directory does not refuse traversal.
#[test]
#[should_panic(expected = "running as root")]
fn mode_000_premise_check_panics_loudly_when_directory_is_readable() {
    let dir = tempfile::tempdir().unwrap();
    let child = dir.path().join("secrets.env");
    std::fs::write(&child, "K=v\n").unwrap();
    assert_mode_000_refuses_process(dir.path(), &child);
}

/// #1461r4 C1: `resolve_secrets_store_here` with an explicit `--secrets-file`
/// flag returns the flag's path with `SecretsStoreSource::Flag` for an
/// explicit file, a directory and a dangling link (callers validate later).
#[test]
fn resolve_secrets_store_here_with_flag_returns_flag_for_file_dir_and_dangling_link() {
    use super::{resolve_secrets_store_here, SecretsStore, SecretsStoreSource};

    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join(".brokkr/state/secrets.env");
    let explicit = dir.path().join("explicit.env");
    let as_dir = dir.path().join("flag-dir");
    std::fs::create_dir(&as_dir).unwrap();
    let dangling = dir.path().join("flag-dangling.env");
    std::os::unix::fs::symlink(dir.path().join("absent.env"), &dangling).unwrap();

    for candidate in [explicit, as_dir, dangling] {
        let resolved = resolve_secrets_store_here(Some(candidate.clone()), workspace.clone())
            .expect("explicit flag must always resolve to Flag");
        assert_eq!(
            resolved,
            SecretsStore {
                path: candidate,
                source: SecretsStoreSource::Flag,
            }
        );
    }
}

/// #1461r4 C1: non-regular workspace candidates (FIFO, Unix socket, character
/// device) each refuse with `NotRegularFile` naming their kind and path, and
/// `file_type_label` falls back to `"non-regular file"` for uncategorised kinds.
#[test]
fn resolve_secrets_store_refuses_fifo_socket_and_char_device_by_kind() {
    use super::{resolve_secrets_store, SecretsStoreError};
    use std::os::unix::net::UnixListener;

    let dir = tempfile::tempdir().unwrap();
    let host = dir.path().join("xdg/brokkr/secrets.env");
    let assert_kind = |candidate: PathBuf, expected: &str| {
        let err = resolve_secrets_store(None, candidate.clone(), Ok(host.clone())).unwrap_err();
        assert!(
            matches!(
                &err,
                SecretsStoreError::NotRegularFile { path, file_type }
                    if *path == candidate && *file_type == expected
            ),
            "expected NotRegularFile({expected}) for {}: {err:?}",
            candidate.display()
        );
        let msg = err.to_string();
        assert!(
            msg.contains(expected) && msg.contains(&candidate.display().to_string()),
            "{msg}"
        );
    };

    let fifo = dir.path().join("store.fifo");
    let made = std::process::Command::new("mkfifo").arg(&fifo).status();
    assert!(made.unwrap().success(), "mkfifo {}", fifo.display());
    assert_kind(fifo, "FIFO");

    let sock = dir.path().join("s.sock");
    let _listener = UnixListener::bind(&sock).expect("bind unix socket");
    assert_kind(sock, "socket");

    assert_kind(PathBuf::from("/dev/null"), "character device");

    let link = dir.path().join("link.env");
    std::os::unix::fs::symlink(dir.path().join("target.env"), &link).unwrap();
    let link_type = std::fs::symlink_metadata(&link).unwrap().file_type();
    assert_eq!(
        super::secrets::file_type_label(link_type),
        "non-regular file"
    );
}

/// #1461r4 C1, S1: a `run_local` that cannot be placed (the one input
/// `std::path::absolute` refuses) is no folder a store is in, and a store link
/// that loops is refused by the walk, not taken for a place.
#[test]
fn kept_store_place_handles_an_unplaced_run_local_and_a_looping_link() {
    use super::{kept_store_place, SecretsStore, SecretsStoreError, SecretsStoreSource};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secrets.env");
    let flag = SecretsStore {
        path: path.clone(),
        source: SecretsStoreSource::Flag,
    };
    let kept = kept_store_place(&flag, Path::new("")).unwrap();
    assert_eq!(
        kept.place,
        dir.path().canonicalize().unwrap().join("secrets.env")
    );
    assert!(!kept.in_run_local);

    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    std::os::unix::fs::symlink(&b, &a).unwrap();
    std::os::unix::fs::symlink(&a, &b).unwrap();
    let looped = SecretsStore {
        path: a.clone(),
        source: SecretsStoreSource::Default,
    };
    let err = kept_store_place(&looped, dir.path()).unwrap_err();
    assert!(
        matches!(&err, SecretsStoreError::Unresolvable { path, .. } if *path == a),
        "unexpected error: {err:?}"
    );
}

/// #1461r4 C1: `kept_store_place` covers empty path (`absolute` refusal),
/// parentless root `"/"` fallthrough, non-`NotFound` error on the run-local
/// parent probe (`EACCES`), and `store_place(parent)` refusal when the
/// run-local grandparent is absent.
#[test]
fn kept_store_place_handles_empty_root_eacces_and_missing_grandparent() {
    use super::{kept_store_place, SecretsStore, SecretsStoreError, SecretsStoreSource};
    use std::io::ErrorKind;
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let rl = dir.path().join(".brokkr/state");
    let assert_unresolvable = |err: SecretsStoreError, expected_path: &Path, expected_kind| {
        assert!(
            matches!(
                &err,
                SecretsStoreError::Unresolvable { path, kind, .. }
                    if path == expected_path && *kind == expected_kind
            ),
            "expected Unresolvable({expected_kind:?}, {}): {err:?}",
            expected_path.display()
        );
    };

    // 1. Empty store path -> absolute() refuses with InvalidInput.
    let empty_store = SecretsStore {
        path: PathBuf::new(),
        source: SecretsStoreSource::Flag,
    };
    assert_unresolvable(
        kept_store_place(&empty_store, &rl).unwrap_err(),
        Path::new(""),
        ErrorKind::InvalidInput,
    );

    // 2. Root "/" has neither parent nor file_name -> falls through to store_place("/").
    let root_store = SecretsStore {
        path: PathBuf::from("/"),
        source: SecretsStoreSource::Default,
    };
    assert_eq!(
        kept_store_place(&root_store, &rl).unwrap().place,
        PathBuf::from("/")
    );

    // 3. Run-local parent under a mode-000 directory -> symlink_metadata(parent)
    // returns PermissionDenied (!= NotFound), falling through to store_place(&abs).
    let shut = dir.path().join("shut");
    let shut_state = shut.join("state");
    std::fs::create_dir_all(&shut_state).unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
    assert_mode_000_refuses_process(&shut, &shut_state);
    let shut_store = SecretsStore {
        path: shut_state.join("secrets.env"),
        source: SecretsStoreSource::Default,
    };
    let eacces_res = kept_store_place(&shut_store, &shut_state);
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_unresolvable(
        eacces_res.unwrap_err(),
        &shut_store.path,
        ErrorKind::PermissionDenied,
    );

    // 4. Run-local parent missing AND its grandparent missing -> store_place(parent) refuses.
    let missing_parent = dir.path().join("no-such-grandparent/state");
    let missing_store = SecretsStore {
        path: missing_parent.join("secrets.env"),
        source: SecretsStoreSource::Default,
    };
    assert_unresolvable(
        kept_store_place(&missing_store, &missing_parent).unwrap_err(),
        &missing_store.path,
        ErrorKind::NotFound,
    );
}

#[test]
fn dispatched_run_local_canonicalizes_symlinked_db_and_keeps_state_outside_tree() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("managed/alpha/WO-1");
    let dot_forge = tree.join(".forge");
    let external = dir.path().join("external-hearth");
    let xdg_state = dir.path().join("xdg-state");
    for d in [&dot_forge, &external, &xdg_state] {
        std::fs::create_dir_all(d).unwrap();
    }
    let real_external_db = external.join("forge.db");
    std::fs::write(&real_external_db, b"").unwrap();
    let symlink_db = dot_forge.join("forge.db");
    std::os::unix::fs::symlink(&real_external_db, &symlink_db).unwrap();

    // Symlinked --db inside <tree>/.forge pointing to external journal resolves beside external journal.
    let via_symlink = super::dispatched_run_local_in(
        &symlink_db,
        &tree,
        "run-sym",
        Some(xdg_state.as_os_str().to_os_string()),
        None,
    )
    .unwrap();
    let real_tree = tree.canonicalize().unwrap();
    assert_eq!(
        via_symlink,
        external.canonicalize().unwrap().join("runs/run-sym")
    );
    assert!(!via_symlink.starts_with(&real_tree));

    // Real journal file inside <tree>/.forge routes dispatched run state to external XDG state root.
    let inside_db = dot_forge.join("local.db");
    std::fs::write(&inside_db, b"").unwrap();
    let routed = super::dispatched_run_local_in(
        &inside_db,
        &tree,
        "run-in-tree",
        Some(xdg_state.as_os_str().to_os_string()),
        None,
    )
    .unwrap();
    assert_eq!(
        routed,
        xdg_state
            .canonicalize()
            .unwrap()
            .join("brokkr/runs/run-in-tree")
    );
    assert!(!routed.starts_with(&real_tree));

    // Inside-tree journal with no external state root outside the tree refuses fail-closed.
    let err =
        super::dispatched_run_local_in(&inside_db, &tree, "run-refused", None, None).unwrap_err();
    assert!(matches!(err, PlacesError::DispatchedStateInsideTree { .. }));
    assert!(err.to_string().contains("outside the tree"), "{err}");

    // Root path journal_state_dir edge case.
    assert_eq!(
        super::journal_state_dir(Path::new("/")).unwrap(),
        PathBuf::from(".")
    );
}

#[test]
fn dispatched_run_local_canonicalizes_runs_and_run_id_children_against_tree() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("checkout");
    let leaked_runs = tree.join("leaked_runs");
    let state = dir.path().join("state");
    let xdg_state = dir.path().join("xdg");
    for d in [&leaked_runs, &state, &xdg_state] {
        std::fs::create_dir_all(d).unwrap();
    }
    let real_tree = tree.canonicalize().unwrap();
    let journal = state.join("forge.db");
    std::fs::write(&journal, b"").unwrap();

    // /state/runs -> <checkout>/leaked_runs MUST NOT resolve inside <checkout>.
    std::os::unix::fs::symlink(&leaked_runs, state.join("runs")).unwrap();
    let routed = super::dispatched_run_local_in(
        &journal,
        &tree,
        "run-1",
        Some(xdg_state.as_os_str().to_os_string()),
        None,
    )
    .unwrap();
    assert_eq!(
        routed,
        xdg_state.canonicalize().unwrap().join("brokkr/runs/run-1")
    );
    assert!(!routed.starts_with(&real_tree));

    let routed_root = super::dispatched_runs_root_in(
        &journal,
        &tree,
        Some(xdg_state.as_os_str().to_os_string()),
        None,
    )
    .unwrap();
    assert_eq!(
        routed_root,
        xdg_state.canonicalize().unwrap().join("brokkr/runs")
    );

    // If the XDG fallback's `runs` component ALSO resolves inside <checkout>, fail closed.
    let xdg_brokkr = xdg_state.join("brokkr");
    std::fs::create_dir_all(&xdg_brokkr).unwrap();
    std::os::unix::fs::symlink(&leaked_runs, xdg_brokkr.join("runs")).unwrap();
    let err = super::dispatched_run_local_in(
        &journal,
        &tree,
        "run-1",
        Some(xdg_state.as_os_str().to_os_string()),
        None,
    )
    .unwrap_err();
    assert!(matches!(err, PlacesError::DispatchedStateInsideTree { .. }));

    // /state/runs outside checkout, but /state/runs/<run_id> -> <checkout>/leaked_runs:
    // fails closed when no safe external fallback exists.
    std::fs::remove_file(state.join("runs")).unwrap();
    std::fs::create_dir_all(state.join("runs")).unwrap();
    std::os::unix::fs::symlink(&leaked_runs, state.join("runs/run-escaped")).unwrap();
    let escaped_err =
        super::dispatched_run_local_in(&journal, &tree, "run-escaped", None, None).unwrap_err();
    assert!(matches!(
        escaped_err,
        PlacesError::DispatchedStateInsideTree { .. }
    ));

    // dispatched_run_local_xdg rejects unsafe run ids cleanly.
    let bad_xdg = super::dispatched_run_local_xdg_in(&tree, "../escape", None, None).unwrap_err();
    assert!(matches!(bad_xdg, PlacesError::UnsafeRunId { .. }));
}

fn inside_tree_journal_fixture() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().canonicalize().unwrap().join("work");
    let tree = work.join("tree");
    let journal = tree.join(".forge/forge.db");
    std::fs::create_dir_all(journal.parent().unwrap()).unwrap();
    std::fs::write(&journal, b"").unwrap();
    (dir, work, tree, journal)
}

#[test]
fn dispatched_state_refuses_dotdot_traversal_over_missing_parent_into_checkout() {
    let (_dir, work, tree, journal) = inside_tree_journal_fixture();

    // /work/missing does NOT exist yet; raw starts_with would miss `..` collapsing into /work/tree!
    let sneaky_xdg = work.join("missing/../tree/state");
    assert!(!work.join("missing").exists());

    let root_err = super::dispatched_runs_root_in(
        &journal,
        &tree,
        Some(sneaky_xdg.as_os_str().to_os_string()),
        None,
    )
    .expect_err("unresolved .. traversing back into checkout must fail closed");
    assert!(matches!(
        root_err,
        PlacesError::DispatchedStateInsideTree { .. }
    ));

    let run_err = super::dispatched_run_local_in(
        &journal,
        &tree,
        "run-dotdot",
        Some(sneaky_xdg.as_os_str().to_os_string()),
        None,
    )
    .expect_err("unresolved .. traversing back into checkout must fail closed for run dir");
    assert!(matches!(
        run_err,
        PlacesError::DispatchedStateInsideTree { .. }
    ));
}

#[test]
fn dispatched_runs_root_refuses_symlink_cycles_fail_closed() {
    use std::os::unix::fs::symlink;

    let (_dir, base, tree, journal) = inside_tree_journal_fixture();

    let loop_a = base.join("loop-a");
    let loop_b = base.join("loop-b");
    symlink(&loop_b, &loop_a).unwrap();
    symlink(&loop_a, &loop_b).unwrap();

    // Symlink cycle in XDG_STATE_HOME fails closed with PlacesError::SymlinkCycle.
    let xdg_err = super::dispatched_runs_root_in(
        &journal,
        &tree,
        Some(loop_a.as_os_str().to_os_string()),
        None,
    )
    .expect_err("cyclic XDG_STATE_HOME must fail closed");
    assert!(
        matches!(xdg_err, PlacesError::SymlinkCycle { .. }),
        "expected SymlinkCycle, got {xdg_err:?}"
    );

    // Symlink cycle in journal or tree path also fails closed.
    let journal_err =
        super::dispatched_runs_root_in(&loop_a.join("forge.db"), &tree, None, None).unwrap_err();
    assert!(matches!(journal_err, PlacesError::SymlinkCycle { .. }));
    let tree_err = super::dispatched_runs_root_in(&journal, &loop_a, None, None).unwrap_err();
    assert!(matches!(tree_err, PlacesError::SymlinkCycle { .. }));
}

#[test]
fn remote_dispatch_state_uses_an_external_host_root() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let tree = base.join("tree");
    let host_state = base.join("host");
    std::fs::create_dir(&tree).unwrap();
    assert_eq!(
        super::remote_dispatched_path_in(
            &tree,
            Some("run-123"),
            Some(host_state.into_os_string()),
            None
        )
        .unwrap(),
        base.join("host/brokkr/runs/run-123")
    );
    let error = super::remote_dispatched_path_in(
        &tree,
        None,
        Some(tree.join("state").into_os_string()),
        None,
    )
    .unwrap_err();
    assert!(
        matches!(error, PlacesError::RemoteDispatchedStateInsideTree { tree: path } if path == tree)
    );
}

/// Commission 1088b14 finding 2: a directory below a checkout root carrying
/// a FIFO `.git` entry must refuse through the shared resolver instead of
/// falling back to an unpinned read that Git discovers upward into the
/// enclosing repository's redirected `commondir`.
#[test]
fn git_ignored_refuses_unclassifiable_git_entry_and_poisoned_commondir() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    test_repository(&repo);
    let evil = repo.join(".git/evil");
    std::fs::create_dir(&evil).unwrap();
    std::fs::write(evil.join("config"), "[user]\n\tname = from-evil\n").unwrap();
    let commondir = repo.join(".git/commondir");
    std::fs::write(&commondir, "evil\n").unwrap();

    let root_outcome = super::git_ignored(&repo, "file");
    assert!(
        matches!(
            root_outcome,
            Err(crate::places::SkipError::Pin(
                brokkr_hands::hands::GitPinError::PrimaryCommonDir { .. }
            ))
        ),
        "expected typed commondir pin refusal, got {root_outcome:?}"
    );

    let sub = repo.join("sub");
    std::fs::create_dir(&sub).unwrap();
    let mkfifo = std::process::Command::new("mkfifo")
        .arg(sub.join(".git"))
        .status()
        .unwrap();
    assert!(mkfifo.success());
    let expected = sub.canonicalize().unwrap().join(".git");
    let outcome = super::git_ignored(&sub, "file");
    assert!(
        matches!(
            outcome,
            Err(crate::places::SkipError::Pin(
                brokkr_hands::hands::GitPinError::UnresolvableEntry { ref path, cause: brokkr_hands::hands::EntryCause::WrongKind }
            )) if path.as_path() == expected
        ),
        "expected typed FIFO pin refusal, got {outcome:?}"
    );
}

/// A stalled bundle repository is refused by name, before or at the ignore
/// question, and never read as "not ignored". Mutation: `run` answering
/// a stall with a failed status.
#[test]
fn a_stalled_bundle_repository_refuses_the_ignore_question_after_one_wait() {
    crate::engine::tests::own_engine!();
    use brokkr_hands::hands::corpus::{fifo, stall_included_config, stalled};
    let stalls: [fn(&Path); 2] = [
        |repo| drop(stall_included_config(repo)),
        |repo| {
            let exclude = repo.join(".git/info/exclude");
            let _ = std::fs::remove_file(&exclude);
            std::fs::create_dir_all(exclude.parent().unwrap()).unwrap();
            fifo(&exclude, 0o600);
        },
    ];
    for stall in stalls {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().canonicalize().unwrap();
        crate::engine::tests::git_commit(&repo, "base");
        stall(&repo);
        let (ignored, waited) = stalled(|| super::git_ignored(&repo, "file"));
        let told = ignored.unwrap_err().to_string();
        assert!(told.contains("git question reached its deadline"), "{told}");
        assert_eq!(waited, 1, "{told}");
    }
}
