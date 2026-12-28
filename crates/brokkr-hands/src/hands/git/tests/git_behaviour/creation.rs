//! Creation and reactivation have different preconditions. All cases
//! below use an isolated source and non-executable template content.

use super::*;
use crate::hands::git::corpus::{configure_template, Activation, Held, Refusal, Template};
use std::os::unix::fs::symlink;

fn identity(dir: &Path) -> (u64, u64) {
    let meta = fs::symlink_metadata(dir).unwrap();
    assert!(meta.is_dir());
    (meta.dev(), meta.ino())
}

fn update(f: &Fixture, path: &str) {
    f.run(
        &f.repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
            "--",
            path,
        ],
    );
}

#[test]
fn fresh_module_copies_the_template_while_reactivation_keeps_the_held_store() {
    for retained in [false, true] {
        let f = Layout::Ordinary(if retained {
            Ordinary::Module
        } else {
            Ordinary::Uninitialized
        })
        .build();
        let store = f.repo.join(".git/modules/lib");
        let top = f.repo.join("lib");
        let marker = store.join("fixture-info");
        let hooks = store.join("hooks");
        let link = f.repo.join("hk");
        let tpl = f.root.join("template");
        write(tpl.join("fixture-info"), "copied\n");
        symlink("../../../hk", tpl.join("hooks")).unwrap();
        write(link.join("post-checkout"), "selected\n");
        if retained {
            f.run(&f.repo, &["submodule", "deinit", "-f", "lib"]);
            assert!(!hooks.is_symlink());
        } else {
            assert!(!store.try_exists().unwrap());
        }
        let before = retained.then(|| identity(&store));
        assert!(!marker.try_exists().unwrap());
        configure_template(&f, &tpl);
        let config = f.repo.join(".git/config");
        let outer = Plain::at(&f, &f.repo);
        assert!(file_values(&outer, &config, "submodule.lib.url").is_empty());
        update(&f, "lib");
        let list = outer.listing(Probe::Own(&config));
        assert_eq!(
            values(&list, "submodule.lib.url"),
            [explicit(f.root.join("source").to_str().unwrap())]
        );
        assert_eq!(values(&list, "submodule.lib.active"), [explicit("true")]);
        let control = Plain::at(&f, &top);
        control.check(Probe::GitDir, Observation::Directory(store.clone()));
        control.check(Probe::Toplevel, Observation::Directory(top.clone()));
        assert_eq!(
            file_values(&control, &store.join("config"), "core.worktree"),
            [explicit("../../../lib")]
        );
        if let Some(id) = before {
            assert_eq!(identity(&store), id);
            assert!(!marker.try_exists().unwrap());
            assert!(!hooks.is_symlink());
            control.hooks(&hooks, "post-checkout", None);
        } else {
            assert_eq!(fs::read_link(&hooks).unwrap(), Path::new("../../../hk"));
            assert_eq!(hooks.canonicalize().unwrap(), link);
            control.check(
                Probe::Child(&store, "fixture-info"),
                Observation::Regular {
                    mode: 0o644,
                    bytes: b"copied\n".to_vec(),
                },
            );
            control.hooks(&link, "post-checkout", Some(b"selected\n"));
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HeldEdit {
    Quiet,
    Include,
    Hook,
}

fn check_held(module: Held, edit: HeldEdit) {
    let f = Layout::Route(Route::Held {
        module,
        hook: false,
    })
    .build();
    let top = f.repo.join(module.path());
    let store = f.repo.join(".git/modules").join(module.path());
    let config = store.join("config");
    let hooks = f.repo.join("H");
    let file = f.repo.join("tools/x.cfg");
    let relative = if module == Held::Lib {
        "../../../tools/x.cfg"
    } else {
        "../../../../tools/x.cfg"
    };
    if module != Held::Lib {
        assert_eq!(names(store.parent().unwrap()), ["lib"]);
    }
    for entry in ["HEAD", "objects", "refs", "config"] {
        assert!(store.join(entry).try_exists().unwrap());
    }
    let id = identity(&store);
    let linked = module == Held::LinkedVendor;
    assert_eq!(config.is_symlink(), linked);
    let saved = config.canonicalize().unwrap();
    let outer = Plain::at(&f, &f.repo);
    let own = outer.listing(Probe::Own(&saved));
    assert_eq!(values(&own, "include.path"), [explicit(relative)]);
    assert_eq!(
        values(&own, "core.hookspath"),
        [explicit(hooks.to_str().unwrap())]
    );
    assert!(values(&own, "core.worktree").is_empty());
    assert!(!hooks.join("post-checkout").try_exists().unwrap());
    let value = match edit {
        HeldEdit::Include => {
            write(&file, observation("changed"));
            "changed"
        }
        HeldEdit::Hook => {
            write(hooks.join("post-checkout"), "new inert entry\n");
            "held"
        }
        HeldEdit::Quiet => "held",
    };
    let raw = store.join(relative);
    let declared = f.run(
        &f.repo,
        &[
            "--git-dir",
            store.to_str().unwrap(),
            "config",
            "--show-origin",
            "--get",
            "fixture.observation",
        ],
    );
    assert_eq!(declared, format!("file:{}\t{value}\n", raw.display()));
    update(&f, module.path());
    assert_eq!(identity(&store), id);
    assert_eq!(config.is_symlink(), linked);
    assert_eq!(config.canonicalize().unwrap(), saved);
    let module = Plain::at(&f, &top);
    module.check(Probe::GitDir, Observation::Directory(store.clone()));
    module.check(Probe::Toplevel, Observation::Directory(top.clone()));
    let list = module.listing(Probe::Scoped);
    module.local(&list, "include.path", &[(&config, &saved, relative)]);
    module.local(&list, "fixture.observation", &[(&raw, &file, value)]);
    module.hooks(
        &hooks,
        "post-checkout",
        (edit == HeldEdit::Hook).then_some(b"new inert entry\n".as_slice()),
    );
}

#[test]
fn retained_modules_read_the_same_include_through_direct_and_linked_configs() {
    for module in [Held::Lib, Held::Vendor, Held::LinkedVendor] {
        for edit in [HeldEdit::Quiet, HeldEdit::Include, HeldEdit::Hook] {
            check_held(module, edit);
        }
    }
}

#[test]
fn a_new_gitlink_requires_file_transport_before_fetching_its_inert_entry() {
    let f = Activation::Add.prepare();
    Activation::Add.edit(&f);
    let store = f.repo.join(".git/modules/x");
    let top = f.repo.join("x");
    let out = f.output(&f.repo, &["submodule", "update", "--init", "x"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("transport 'file' not allowed"));
    assert!(!store.try_exists().unwrap());
    update(&f, "x");
    let control = Plain::at(&f, &top);
    control.check(Probe::GitDir, Observation::Directory(store));
    control.hooks(&top.join(".githooks"), "post-checkout", Some(b"fetched\n"));
}

#[test]
fn gitmodules_rejects_an_empty_command_and_ignores_a_parent_component() {
    for invalid_name in [true, false] {
        let f = Layout::Ordinary(Ordinary::Uninitialized).build();
        let path = f.repo.join(".gitmodules");
        let original = fs::read_to_string(&path).unwrap();
        let updated = if invalid_name {
            original.replace("\"lib\"", "\"../../elsewhere\"")
        } else {
            format!("{original}\n update = !\n")
        };
        assert_ne!(original, updated);
        write(path, updated);
        let out = f.output(
            &f.repo,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
            ],
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        if invalid_name {
            assert_eq!(out.status.code(), Some(128), "{stderr}");
            assert!(
                stderr.contains("ignoring suspicious submodule name"),
                "{stderr}"
            );
        } else {
            assert_eq!(out.status.code(), Some(128), "{stderr}");
            assert!(
                stderr.contains("invalid value for 'submodule.lib.update'"),
                "{stderr}"
            );
        }
        assert!(!f.repo.join("elsewhere").try_exists().unwrap());
        assert!(!f.repo.join("lib/.git").try_exists().unwrap());
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TemplateSource {
    System,
    Global,
    Command,
    Own,
    Environment,
    Empty,
}

fn select_template(f: &mut Fixture, source: TemplateSource, dir: &Path) {
    match source {
        TemplateSource::System => {
            let file = f.root.join("system.cfg");
            write(&file, format!("[init]\n templateDir = {}\n", dir.display()));
            f.set("GIT_CONFIG_NOSYSTEM", "0");
            f.set("GIT_CONFIG_SYSTEM", file);
        }
        TemplateSource::Global => configure_template(f, dir),
        TemplateSource::Command => {
            f.set("GIT_CONFIG_COUNT", "1");
            f.set("GIT_CONFIG_KEY_0", "init.templateDir");
            f.set("GIT_CONFIG_VALUE_0", dir);
        }
        TemplateSource::Own => f.config("init.templateDir", dir.to_str().unwrap()),
        TemplateSource::Environment | TemplateSource::Empty => {
            let unused = f.root.join("other");
            write(unused.join("config"), observation("other"));
            configure_template(f, &unused);
            f.set(
                "GIT_TEMPLATE_DIR",
                if source == TemplateSource::Environment {
                    dir
                } else {
                    Path::new("")
                },
            );
            let report = Plain::at(f, &f.repo).listing(Probe::Scoped);
            assert_eq!(
                values(&report, "init.templatedir"),
                [explicit(unused.to_str().unwrap())]
            );
        }
    }
}

#[test]
fn template_source_selects_each_created_store_but_no_worktree_admin() {
    use TemplateSource::*;
    for source in [System, Global, Command, Own, Environment, Empty] {
        let mut f = Layout::Ordinary(Ordinary::Uninitialized).build();
        let tpl = f.root.join("tpl");
        write(tpl.join("config"), observation("created"));
        write(tpl.join("hooks/post-checkout"), "copied\n");
        select_template(&mut f, source, &tpl);
        let init = f.repo.join("initialized");
        let clone = f.repo.join("clone");
        let module = f.repo.join("lib");
        let store = f.repo.join(".git/modules/lib");
        assert!(
            !init.try_exists().unwrap()
                && !clone.try_exists().unwrap()
                && !store.try_exists().unwrap()
        );
        f.run(&f.repo, &["init", "initialized"]);
        f.run(&f.repo, &["clone", "--no-recurse-submodules", ".", "clone"]);
        update(&f, "lib");
        let copies = !matches!(source, Own | Empty);
        for (top, git) in [
            (&init, init.join(".git")),
            (&clone, clone.join(".git")),
            (&module, store),
        ] {
            let control = Plain::at(&f, top);
            control.check(Probe::GitDir, Observation::Directory(git.clone()));
            let list = control.listing(Probe::Own(&git.join("config")));
            let expected: Vec<_> = copies.then(|| explicit("created")).into_iter().collect();
            assert_eq!(
                values(&list, "fixture.observation"),
                expected,
                "{source:?} {git:?}"
            );
            control.hooks(
                &git.join("hooks"),
                "post-checkout",
                copies.then_some(b"copied\n".as_slice()),
            );
            if source == Empty {
                assert!(!git.join("hooks").try_exists().unwrap());
            }
        }
        let admin = f.repo.join(".git/worktrees/sibling");
        assert!(!admin.try_exists().unwrap());
        f.run(&f.repo, &["worktree", "add", "../sibling"]);
        assert!(admin.join("HEAD").is_file());
        assert!(!admin.join("config").try_exists().unwrap());
        assert!(!admin.join("hooks").try_exists().unwrap());
    }
}

#[test]
fn relative_templates_use_each_new_repository_as_base() {
    for env in [true, false] {
        let mut f = Layout::Ordinary(Ordinary::Plain).build();
        if env {
            f.set("GIT_TEMPLATE_DIR", "tpl");
        } else {
            configure_template(&f, Path::new("tpl"));
        }
        write(f.root.join("tpl/config"), observation("outside"));
        for name in ["one", "two"] {
            let top = f.root.join(name);
            write(top.join("tpl/config"), observation(name));
            let git = top.join(".git");
            assert!(!git.try_exists().unwrap());
            f.run(&f.root, &["init", name]);
            let control = Plain::at(&f, &top);
            assert_eq!(
                file_values(&control, &git.join("config"), "fixture.observation"),
                [explicit(name)]
            );
        }
    }
}

#[test]
fn template_links_resolve_from_the_copy_and_init_writes_through_config() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let tpl = f.root.join("template");
    fs::create_dir(&tpl).unwrap();
    let target = f.root.join("settings");
    write(&target, observation("original"));
    symlink(&target, tpl.join("config")).unwrap();
    symlink("../hk", tpl.join("hooks")).unwrap();
    configure_template(&f, &tpl);
    let top = f.root.join("new");
    let store = top.join(".git");
    write(top.join("hk/post-commit"), "entry\n");
    assert!(!store.try_exists().unwrap());
    f.run(&f.root, &["init", "new"]);
    assert_eq!(fs::read_link(store.join("config")).unwrap(), target);
    assert_eq!(
        fs::read_link(store.join("hooks")).unwrap(),
        Path::new("../hk")
    );
    let control = Plain::at(&f, &top);
    control.hooks(&top.join("hk"), "post-commit", Some(b"entry\n"));
    let list = control.listing(Probe::Own(&target));
    for (key, value) in [
        ("fixture.observation", "original"),
        ("core.bare", "false"),
        ("core.repositoryformatversion", "0"),
        ("core.logallrefupdates", "true"),
    ] {
        assert_eq!(values(&list, key), [explicit(value)]);
    }
    assert_eq!(values(&list, "core.filemode").len(), 1);
}

#[test]
fn init_copies_common_alternates_and_file_links_under_their_own_names() {
    for kind in [Template::Common, Template::Alternates, Template::FileLink] {
        let f = Layout::Refusal(Refusal::Template(kind)).build();
        let dest = f.root.join("new");
        let store = dest.join(".git");
        assert!(!dest.try_exists().unwrap());
        f.run(&f.root, &["init", "new"]);
        let control = Plain::at(&f, &dest);
        if kind == Template::Common {
            let hidden = f.repo.join("hidden/.git");
            assert_eq!(
                fs::read_to_string(store.join("commondir")).unwrap(),
                format!("{}\n", hidden.display())
            );
            control.check(Probe::CommonDir, Observation::Directory(hidden));
        } else if kind == Template::Alternates {
            let objects = f.repo.join(".git/objects");
            assert_eq!(
                fs::read_to_string(store.join("objects/info/alternates")).unwrap(),
                format!("{}\n", objects.display())
            );
            control.check(Probe::CountObjects, Observation::Alternates(vec![objects]));
        } else {
            let copied = store.join("hooks/post-commit");
            assert_eq!(fs::read_link(&copied).unwrap(), Path::new("../entry"));
            assert_eq!(copied.canonicalize().unwrap(), store.join("entry"));
            control.check(
                Probe::Child(&store, "entry"),
                Observation::Regular {
                    mode: 0o644,
                    bytes: b"template\n".to_vec(),
                },
            );
        }
    }
}

#[test]
fn init_skips_dot_names_and_special_files_but_keeps_head_and_root_gitdir() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let tpl = f.root.join("tpl");
    configure_template(&f, &tpl);
    write(tpl.join("HEAD"), "ref: refs/heads/trunk\n");
    write(tpl.join("gitdir"), "copied\n");
    for dir in [tpl.clone(), tpl.join("hooks")] {
        write(dir.join(".ignore"), "dot\n");
        write(dir.join(".dir/entry"), "hidden\n");
        symlink("ignored", dir.join(".link")).unwrap();
    }
    crate::hands::git::corpus::fifo(&tpl.join("fifo"), 0o400);
    let dest = f.root.join("dest");
    assert!(!dest.try_exists().unwrap());
    let out = f.output(&f.root, &["init", "dest"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stderr).contains("ignoring template"));
    let store = dest.join(".git");
    for name in ["gitdir", "HEAD"] {
        assert_eq!(image(&store.join(name)).1, image(&tpl.join(name)).1);
    }
    for dir in [store.clone(), store.join("hooks")] {
        for entry in [".ignore", ".dir", ".link", "fifo"] {
            assert_eq!(
                fs::symlink_metadata(dir.join(entry)).unwrap_err().kind(),
                std::io::ErrorKind::NotFound
            );
        }
    }
    assert_eq!(f.run(&dest, &["branch", "--show-current"]), "trunk\n");
    f.run(&dest, &["status"]);
}

#[test]
fn copied_administration_selects_the_copied_module_and_lists_the_worktree() {
    use crate::hands::git::answers::WorktreeList;
    let f = Layout::Ordinary(Ordinary::Uninitialized).build();
    let tpl = f.root.join("tpl");
    let lib = tpl.join("modules/lib");
    f.run(&f.root, &["clone", "--bare", "source", "tpl/modules/lib"]);
    f.run(&lib, &["config", "core.bare", "false"]);
    f.run(&lib, &["config", "fixture.observation", "module"]);
    let admin = tpl.join("worktrees/x");
    write(admin.join("HEAD"), b"ref: refs/heads/x\n");
    write(admin.join("commondir"), "../..\n");
    write(
        admin.join("gitdir"),
        format!("{}/x/.git\n", f.root.display()),
    );
    configure_template(&f, &tpl);
    let cloned = f.root.join("created");
    assert!(!cloned.try_exists().unwrap());
    f.run(
        &f.root,
        &["clone", "--no-recurse-submodules", "fresh", "created"],
    );
    let store = cloned.join(".git/modules/lib");
    let copied = identity(&store);
    let control = Plain::at(&f, &cloned);
    let config = store.join("config");
    assert_eq!(
        file_values(&control, &config, "fixture.observation"),
        [explicit("module")]
    );
    f.run(&cloned, &["submodule", "update", "--init", "lib"]);
    assert_eq!(identity(&store), copied);
    assert_eq!(
        file_values(&control, &config, "core.worktree"),
        [explicit("../../../lib")]
    );
    let top = cloned.join("lib");
    let module = Plain::at(&f, &top);
    module.check(Probe::GitDir, Observation::Directory(store));
    assert_eq!(
        values(&module.listing(Probe::Scoped), "fixture.observation"),
        [explicit("module")]
    );
    let init = f.root.join("init");
    assert!(!init.try_exists().unwrap());
    f.run(&f.root, &["init", "init"]);
    let list = f.output(&init, &["worktree", "list", "--porcelain", "-z"]);
    assert_eq!(list.status.code(), Some(0));
    let entries = WorktreeList::parse(&list.stdout).unwrap().0;
    assert_eq!(
        entries.into_iter().map(|w| w.path).collect::<Vec<_>>(),
        [init, f.root.join("x")]
    );
    assert!(list
        .stdout
        .split(|&b| b == 0)
        .any(|line| line.starts_with(b"prunable ")));
}

#[test]
fn template_configuration_uses_the_new_git_directory_and_worktree() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let tpl = f.root.join("tpl");
    configure_template(&f, &tpl);
    write(
        tpl.join("config"),
        "[include]\n path = ../rel.cfg\n[core]\n hooksPath = .th\n",
    );
    write(f.root.join("rel.cfg"), observation("original"));
    let fresh = f.root.join("new");
    write(fresh.join("rel.cfg"), observation("copy"));
    write(fresh.join(".th/post-commit"), "entry\n");
    assert!(!fresh.join(".git").try_exists().unwrap());
    f.run(&f.root, &["init", "new"]);
    let control = Plain::at(&f, &fresh);
    let rows = control.listing(Probe::Scoped);
    assert_eq!(values(&rows, "fixture.observation"), [explicit("copy")]);
    control.hooks(&fresh.join(".th"), "post-commit", Some(b"entry\n"));
    let selected = f.root.join("other");
    fs::create_dir(&selected).unwrap();
    write(
        tpl.join("config"),
        format!("[core]\n worktree = {}\n", selected.display()),
    );
    write(tpl.join("config.worktree"), observation("inactive"));
    for (name, args) in [
        ("initialized", &["init", "initialized"][..]),
        ("cloned", &["clone", "R", "cloned"]),
    ] {
        let top = f.root.join(name);
        assert!(!top.try_exists().unwrap());
        f.run(&f.root, args);
        let control = Plain::at(&f, &top);
        control.check(Probe::Toplevel, Observation::Directory(selected.clone()));
        let copied = top.join(".git/config.worktree");
        assert_eq!(image(&copied).1, observation("inactive").as_bytes());
        assert!(values(&control.listing(Probe::Scoped), "fixture.observation").is_empty());
    }
}

fn git_supports_optional_prefix(f: &Fixture) -> bool {
    let out = f.output(
        &f.repo,
        &[
            "-c",
            "core.hooksPath=:(optional)missing-hooks",
            "rev-parse",
            "--git-path",
            "hooks",
        ],
    );
    out.status.success() && !String::from_utf8_lossy(&out.stdout).contains(":(optional)")
}

#[test]
fn optional_hooks_fall_back_to_default_then_select_the_new_child() {
    let probe = Layout::Ordinary(Ordinary::Plain).build();
    if !git_supports_optional_prefix(&probe) {
        return;
    }
    use crate::hands::git::corpus::{CommandValue, Encoding, Setting};
    for (case, name) in [
        (Refusal::Setting(Setting::HooksOptional), "h"),
        (
            Refusal::Command(Encoding::Pairs, CommandValue::OptionalHooks),
            "h",
        ),
        (
            Refusal::Command(Encoding::Parameters, CommandValue::OptionalHooks),
            "p",
        ),
    ] {
        let f = Layout::Refusal(case).build();
        write(
            f.root.join("home/.gitconfig"),
            "[core]\n hooksPath = earlier\n",
        );
        let child = "post-index-change";
        write(f.repo.join("earlier").join(child), "earlier\n");
        let default = f.repo.join(".git/hooks");
        let later = f.repo.join(name);
        write(default.join(child), "default\n");
        let sub = f.repo.join("src");
        write(sub.join(name).join(child), "wrong base\n");
        for start in [&f.repo, &sub] {
            Plain::at(&f, start).hooks(&default, child, Some(b"default\n"));
        }
        write(later.join(child), "later\n");
        for start in [&f.repo, &sub] {
            Plain::at(&f, start).hooks(&later, child, Some(b"later\n"));
        }
    }
}

#[test]
fn optional_template_uses_the_literal_path_only_while_the_destination_is_absent() {
    let probe = Layout::Ordinary(Ordinary::Plain).build();
    if !git_supports_optional_prefix(&probe) {
        return;
    }
    for present in [false, true] {
        let f = Layout::Ordinary(Ordinary::Uninitialized).build();
        let target = f.root.join("template");
        let setting = format!(":(optional){}", target.display());
        configure_template(&f, Path::new(&setting));
        let literal = f.repo.join(&setting);
        let child = "post-checkout";
        write(literal.join("config"), observation("literal"));
        write(literal.join("hooks").join(child), "literal hook\n");
        let expected = if present {
            write(target.join("config"), observation("selected"));
            write(target.join("hooks").join(child), "selected hook\n");
            "selected"
        } else {
            assert!(!target.try_exists().unwrap());
            "literal"
        };
        let store = f.repo.join(".git/modules/lib");
        assert!(!store.try_exists().unwrap());
        update(&f, "lib");
        let top = f.repo.join("lib");
        let module = Plain::at(&f, &top);
        module.check(Probe::GitDir, Observation::Directory(store.clone()));
        assert_eq!(
            values(&module.listing(Probe::Scoped), "fixture.observation"),
            [explicit(expected)]
        );
        module.hooks(
            &store.join("hooks"),
            child,
            Some(format!("{expected} hook\n").as_bytes()),
        );
    }
}

#[test]
fn include_and_worktree_read_the_optional_prefix_literally() {
    let f = Layout::Route(Route::Include(Include::Optional)).build();
    let control = Plain::at(&f, &f.repo);
    assert_eq!(
        values(&control.listing(Probe::Scoped), "fixture.observation"),
        [explicit("literal")]
    );
    f.config("includeIf.onbranch:*.path", ":(optional)x.cfg");
    assert_eq!(
        values(&control.listing(Probe::Scoped), "fixture.observation"),
        [explicit("literal"), explicit("literal")]
    );
    let value = format!(":(optional){}", f.repo.display());
    f.config("core.worktree", &value);
    let out = f.output(&f.repo, &["rev-parse", "--show-toplevel"]);
    assert!(failed_line(&out, false).contains(&format!("cannot chdir to '{value}'")));
    let actual = f.repo.join(".git").join(value);
    fs::create_dir_all(&actual).unwrap();
    control.check(Probe::Toplevel, Observation::Directory(actual));
}
