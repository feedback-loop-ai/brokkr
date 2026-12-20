//! MS2. Controls run plain Git on independent disposable layouts.

use super::super::answers::{ConfigEntry, ConfigSource, ConfigValue};
use super::super::corpus::observe::{Observation, Plain, Probe};
use super::super::corpus::{observation, write, Hooks, Include, Layout, Ordinary, Route};
use super::super::ConfigListing;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

#[test]
fn same_hooks_base_and_later_value_do_not_hide_earlier_changes() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let base = f.repo.join("tools/hooks");
    let included = f.repo.join("fixture.cfg");
    let own = f.repo.join(".git/config");
    write(&included, observation("other"));
    f.config("core.hooksPath", "tools/hooks");
    f.config("fixture.observation", "arm");
    f.config("include.path", included.to_str().unwrap());
    let control = Plain::at(&f, &f.repo);
    let list = control.listing(Probe::Scoped);
    let check = |list: &ConfigListing, first: &str| {
        control.local(
            list,
            "fixture.observation",
            &[
                (Path::new(".git/config"), &own, first),
                (&included, &included, "other"),
            ],
        )
    };
    check(&list, "arm");
    control.hooks(&base, "fixture-only", None);
    write(base.join("fixture-only"), "content\n");
    control.hooks(&base, "fixture-only", Some(b"content\n"));
    control.check(Probe::Scoped, Observation::Listing(list));
    f.config("fixture.observation", "close");
    check(&control.listing(Probe::Scoped), "close");
}

#[test]
fn included_file_and_relative_hooks_have_one_base_from_both_starts() {
    let f = Layout::Route(Route::Include(Include::TrackedInclude)).build();
    let base = f.repo.join(".githooks");
    let child = "post-index-change";
    f.config("core.hooksPath", ".githooks");
    write(base.join(child), "refresh\n");
    let sub = f.repo.join("src");
    assert!(!sub.join(".git/config").try_exists().unwrap());
    let own = f.repo.join(".git/config");
    let included = f.repo.join("tools/git.config");
    for start in [&f.repo, &sub] {
        let control = Plain::at(&f, start);
        let list = control.listing(Probe::Scoped);
        control.local(
            &list,
            "include.path",
            &[(Path::new(".git/config"), &own, "../tools/git.config")],
        );
        control.local(
            &list,
            "fixture.observation",
            &[(Path::new(".git/../tools/git.config"), &included, "tracked")],
        );
        for operation in ["status", "diff"] {
            f.run(start, &[operation]);
            control.hooks(&base, child, Some(b"refresh\n"));
        }
    }
}

#[test]
fn branch_switch_replaces_only_the_tracked_child_at_the_selected_base() {
    let f = Layout::Ordinary(Ordinary::Hooks(Hooks::Relative)).build();
    let base = f.repo.join(".githooks");
    f.run(&f.repo, &["switch", "-c", "other"]);
    write(base.join("pre-commit"), "other\n");
    f.run(&f.repo, &["commit", "-am", "other"]);
    let control = Plain::at(&f, &f.repo);
    for (branch, bytes) in [("main", b"tracked\n".as_slice()), ("other", b"other\n")] {
        f.run(&f.repo, &["switch", branch]);
        control.hooks(&base, "pre-commit", Some(bytes));
    }
}

#[test]
fn conditional_include_selects_the_feature_hook_only_after_switch() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let config = f.repo.join("tools/feat.cfg");
    write(&config, "[core]\n hooksPath = .feathooks\n");
    f.config("includeIf.onbranch:feat/**.path", "../tools/feat.cfg");
    let control = Plain::at(&f, &f.repo);
    let child = "post-index-change";
    let main = control.listing(Probe::Scoped);
    control.local(
        &main,
        "includeif.onbranch:feat/**.path",
        &[(
            Path::new(".git/config"),
            &f.repo.join(".git/config"),
            "../tools/feat.cfg",
        )],
    );
    control.local(&main, "core.hookspath", &[]);
    control.check(
        Probe::Own(&config),
        Observation::Listing(ConfigListing(vec![ConfigEntry {
            source: ConfigSource::File,
            key: b"core.hookspath".to_vec(),
            value: ConfigValue::Explicit(b".feathooks".to_vec()),
        }])),
    );
    control.hooks(&f.repo.join(".git/hooks"), child, None);
    f.run(&f.repo, &["switch", "-c", "feat/x"]);
    let active = control.listing(Probe::Scoped);
    control.local(
        &active,
        "core.hookspath",
        &[(Path::new(".git/../tools/feat.cfg"), &config, ".feathooks")],
    );
    let base = f.repo.join(".feathooks");
    control.hooks(&base, child, None);
    write(base.join(child), "feature\n");
    control.hooks(&base, child, Some(b"feature\n"));
}

#[test]
fn command_scope_preserves_subsections_and_pins_the_effective_monitor() {
    use super::super::answers::{ConfigOrigin, ListedScope};
    use super::super::corpus::Fixture;
    use super::super::env::{EngineReadEnv, ObservedEnv};
    use super::super::GitEnvironment;

    let mut f = Layout::Ordinary(Ordinary::Plain).build();
    let include = f.repo.join("settings.cfg");
    write(&include, "[core]\n fsmonitor = true\n");
    f.config("include.path", include.to_str().unwrap());
    f.set("GIT_CONFIG_COUNT", "2");
    f.set("GIT_CONFIG_KEY_0", "Fixture.KeepCase.Observation");
    f.set("GIT_CONFIG_VALUE_0", "count");
    f.set("GIT_CONFIG_KEY_1", "core.fsmonitor");
    f.set("GIT_CONFIG_VALUE_1", "yes");
    f.set(
        "GIT_CONFIG_PARAMETERS",
        "'Fixture.KeepCase.Observation=params' 'core.fsmonitor=on'",
    );
    let git = GitEnvironment::from(&f);
    let observed = ObservedEnv::judge(&git.inherited).unwrap();
    let isolated = || EngineReadEnv(&git.inherited).command(&git.program);
    let controlled = || observed.command(&git.program);
    let listing = |mut command: std::process::Command| {
        command.current_dir(&f.repo);
        let out = Fixture::output_command(
            command,
            &["config", "--list", "--show-origin", "--show-scope", "-z"],
        );
        assert_eq!(out.status.code(), Some(0));
        ConfigListing::report(&out.stdout).unwrap()
    };
    let mut plain = f.command(&f.repo);
    plain.args(["-c", "Fixture.KeepCase.Observation=dashc"]);
    let command = |key: &str, value: &str| ConfigEntry {
        source: ConfigSource::Report(ListedScope::Command, ConfigOrigin::CommandLine),
        key: key.as_bytes().to_vec(),
        value: ConfigValue::Explicit(value.as_bytes().to_vec()),
    };
    let marker = |value| command("fixture.KeepCase.observation", value);
    let monitor = |value| command("core.fsmonitor", value);
    let rows = |listing: ConfigListing| {
        listing
            .0
            .into_iter()
            .filter(|row| row.source.scope() == Some(ListedScope::Command))
            .collect::<Vec<_>>()
    };
    let inherited = [
        marker("count"),
        monitor("yes"),
        marker("params"),
        monitor("on"),
    ];
    let mut expected = inherited.to_vec();
    expected.push(marker("dashc"));
    assert_eq!(rows(listing(plain)), expected);
    for (builder, prefix) in [(controlled(), inherited.as_slice()), (isolated(), &[])] {
        let list = listing(builder);
        let first = list
            .0
            .iter()
            .find(|row| row.key == b"core.fsmonitor")
            .unwrap();
        assert_eq!(first.value, ConfigValue::Explicit(b"true".to_vec()));
        let actual = rows(list);
        assert!(actual.starts_with(prefix));
        let effective = actual
            .into_iter()
            .skip(prefix.len())
            .filter(|row| row.key == b"core.fsmonitor")
            .collect::<Vec<_>>();
        assert_eq!(effective, [monitor("false")]);
    }
    for mut cmd in [controlled(), isolated()] {
        cmd.current_dir(&f.repo);
        let out = Fixture::output_command(cmd, &["config", "--bool", "--get", "core.fsmonitor"]);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(out.stdout, b"false\n");
    }
}

fn image(path: &Path) -> (u64, Vec<u8>) {
    let meta = fs::symlink_metadata(path).unwrap();
    assert!(meta.is_file());
    (meta.ino(), fs::read(path).unwrap())
}

fn mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn initialized_update_replaces_only_the_module_config_and_requires_write_access() {
    let f = Layout::Ordinary(Ordinary::Module).build();
    let module = f.repo.join(".git/modules/lib");
    let config = module.join("config");
    let gitfile = f.repo.join("lib/.git");
    let own = f.repo.join(".git/config");
    let before = (image(&own), image(&gitfile));
    let (inode, bytes) = image(&config);
    let list = Plain::at(&f, &f.repo).listing(Probe::Own(&config));
    assert!(list.0.contains(&ConfigEntry {
        source: ConfigSource::File,
        key: b"core.worktree".to_vec(),
        value: ConfigValue::Explicit(b"../../../lib".to_vec())
    }));
    f.run(&f.repo, &["submodule", "update", "--init"]);
    let after = image(&config);
    assert_ne!(after.0, inode);
    assert_eq!(after.1, bytes);
    assert_eq!((image(&own), image(&gitfile)), before);
    mode(&module, 0o555);
    let out = f.output(&f.repo, &["submodule", "update"]);
    mode(&module, 0o755);
    assert_eq!(
        out.status.code(),
        Some(128),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(image(&config), after);
}

#[test]
fn relative_registration_rewrites_config_once_and_names_each_gitfile() {
    let f = Layout::Route(Route::Relative { added: false }).build();
    let config = f.repo.join(".git/config");
    let control = Plain::at(&f, &f.repo);
    let extension = |list: ConfigListing| {
        list.0
            .into_iter()
            .filter(|row| row.key == b"extensions.relativeworktrees")
            .collect::<Vec<_>>()
    };
    assert!(extension(control.listing(Probe::Own(&config))).is_empty());
    for (branch, first) in [("first", true), ("second", false)] {
        let path = f.root.join(branch);
        let admin = f.repo.join(".git/worktrees").join(branch);
        assert!(!admin.try_exists().unwrap());
        // Keep the old inode live across all of Git's lockfile renames.
        let held = fs::File::open(&config).unwrap();
        let previous = image(&config);
        f.run(
            &f.repo,
            &["worktree", "add", "-b", branch, path.to_str().unwrap()],
        );
        let after = image(&config);
        assert_eq!(after.0 != previous.0, first);
        assert_eq!(after.1 != previous.1, first);
        drop(held);
        assert_eq!(
            extension(control.listing(Probe::Own(&config))),
            [ConfigEntry {
                source: ConfigSource::File,
                key: b"extensions.relativeworktrees".to_vec(),
                value: ConfigValue::Explicit(b"true".to_vec()),
            }]
        );
        let raw = fs::read_to_string(admin.join("gitdir")).unwrap();
        let relative = Path::new(raw.strip_suffix('\n').unwrap());
        assert!(relative.is_relative());
        assert_eq!(
            admin.join(relative).canonicalize().unwrap(),
            path.join(".git")
        );
    }
}

#[test]
fn global_rows_appear_only_when_the_file_and_parent_are_readable() {
    use super::super::answers::{ConfigOrigin, ListedScope};
    use super::super::corpus::Environment;
    use super::super::route::SpelledPath;
    let f = Layout::Route(Route::Environment(Environment::Unreadable)).build();
    let file = f.root.join("home/.gitconfig");
    let parent = f.root.join("home/.config/git");
    let xdg = parent.join("config");
    mode(&parent, 0o755);
    write(&xdg, observation("xdg"));
    mode(&parent, 0o000);
    let control = Plain::at(&f, &f.repo);
    let rows = || {
        control
            .listing(Probe::Scoped)
            .0
            .into_iter()
            .filter(|row| row.key == b"fixture.observation")
            .collect::<Vec<_>>()
    };
    let row = |file: &Path, value: &str| ConfigEntry {
        source: ConfigSource::Report(
            ListedScope::Global,
            ConfigOrigin::File(SpelledPath::observed(file)),
        ),
        key: b"fixture.observation".to_vec(),
        value: ConfigValue::Explicit(value.as_bytes().to_vec()),
    };
    let hidden = rows();
    mode(&parent, 0o755);
    assert_eq!(hidden, []);
    assert_eq!(rows(), [row(&xdg, "xdg")]);
    mode(&file, 0o644);
    assert_eq!(rows(), [row(&xdg, "xdg"), row(&file, "unreadable")]);
}

#[test]
fn include_cycle_fails_discovery_and_both_data_queries_only_when_active() {
    let f = Layout::Route(Route::IncludeLoop).build();
    let control = Plain::at(&f, &f.repo);
    control.local(
        &control.listing(Probe::Scoped),
        "includeif.onbranch:inactive.path",
        &[(
            Path::new(".git/config"),
            &f.repo.join(".git/config"),
            "a.cfg",
        )],
    );
    let commands: &[&[&str]] = &[
        &["rev-parse", "--absolute-git-dir"],
        &["config", "--list", "--show-origin", "--show-scope", "-z"],
        STAGE,
        IGNORED,
        &["status", "--short"],
    ];
    for args in commands {
        assert_eq!(f.output(&f.repo, args).status.code(), Some(0), "{args:?}");
    }
    f.run(&f.repo, &["switch", "-c", "inactive"]);
    for args in commands {
        let out = f.output(&f.repo, args);
        assert_eq!(out.status.code(), Some(128), "{args:?}");
        assert!(!out.stderr.is_empty());
    }
}

#[test]
fn direct_git_dir_refuses_both_the_main_and_linked_worktree() {
    use super::super::{ArmRefusal, GitEnvironment, GitPinError, GitPinTrust, GitPins};
    for layout in [Ordinary::Plain, Ordinary::Linked] {
        let mut f = Layout::Ordinary(layout).build();
        let dir = if layout == Ordinary::Plain {
            f.repo.join(".git")
        } else {
            f.root.join("R/.git/worktrees/linked")
        };
        let arm =
            |git: &GitEnvironment, repo: &Path| GitPins::arm_in(repo, GitPinTrust::Namespace, git);
        f.set("GIT_DIR", &dir);
        assert!(matches!(arm(&GitEnvironment::from(&f),&f.repo),
            Err(GitPinError::Arm(ArmRefusal::Environment {variable,value}))
            if variable.name()=="GIT_DIR" && value==dir.as_os_str()));
        f.env.remove(std::ffi::OsStr::new("GIT_DIR"));
        let pins = arm(&GitEnvironment::from(&f), &f.repo).unwrap();
        assert_eq!(pins.git_dir(), Some(dir.as_path()));
    }
}

fn failed_line(out: &std::process::Output, partial: bool) -> &str {
    assert_eq!(out.status.code(), Some(128));
    assert_eq!(!out.stdout.is_empty(), partial);
    std::str::from_utf8(&out.stderr)
        .unwrap()
        .lines()
        .next()
        .unwrap()
}

fn bad_index_control(
    f: &super::super::corpus::Fixture,
    top: &Path,
    git: &Path,
    questions: &[&[&str]],
) {
    let index = git.join("index");
    assert_eq!(image(&index).1, b"bad");
    for question in questions {
        let mut cmd = f.command(top);
        cmd.env("GIT_COMMON_DIR", git)
            .arg("--git-dir")
            .arg(git)
            .arg("--work-tree")
            .arg(top);
        let output = super::super::corpus::Fixture::output_command(cmd, question);
        let line = failed_line(&output, false);
        assert!(
            line.contains(index.to_str().unwrap()),
            "{question:?} {line}"
        );
        eprintln!("{question:?} {line}");
    }
}

const STAGE: &[&str] = &["ls-files", "--stage", "-z"];
const IGNORED: &[&str] = &[
    "ls-files",
    "-z",
    "--others",
    "--ignored",
    "--exclude-standard",
    "--directory",
];

#[test]
fn truncated_nested_index_breaks_both_data_queries_after_seven_complete_route_answers() {
    use super::super::corpus::Refusal;
    let mut f = Layout::Refusal(Refusal::TruncatedIndex).build();
    let top = f.repo.join("nested");
    let store = top.join(".git");
    f.set("GIT_CEILING_DIRECTORIES", f.repo.clone());
    let control = Plain::at(&f, &top);
    for (probe, expected) in [
        (Probe::GitDir, store.clone()),
        (Probe::CommonDir, store.clone()),
        (Probe::Toplevel, top.clone()),
        (Probe::Hooks, store.join("hooks")),
    ] {
        control.check(probe, Observation::Directory(expected));
    }
    for probe in [Probe::Scoped, Probe::Own(&store.join("config"))] {
        let rows = control.listing(probe);
        assert!(rows
            .0
            .iter()
            .any(|row| row.key == b"core.bare"
                && row.value == ConfigValue::Explicit(b"false".to_vec())));
    }
    control.check(Probe::CountObjects, Observation::Alternates(Vec::new()));
    bad_index_control(&f, &top, &store, &[STAGE, IGNORED]);
}

#[test]
fn bad_operated_and_module_indexes_name_their_respective_stores() {
    for (layout, top, store) in [
        (Ordinary::Plain, "", ".git"),
        (Ordinary::Module, "lib", ".git/modules/lib"),
    ] {
        let f = Layout::Ordinary(layout).build();
        let top = f.repo.join(top);
        let store = f.repo.join(store);
        let control = Plain::at(&f, &top);
        control.check(Probe::GitDir, Observation::Directory(store.clone()));
        write(store.join("index"), b"bad");
        bad_index_control(&f, &top, &store, &[STAGE]);
    }
}

#[test]
fn unknown_extension_already_fails_directory_discovery() {
    use super::super::corpus::Refusal;
    let f = Layout::Refusal(Refusal::UnknownExtension).build();
    let top = f.repo.join("vendor/ext");
    let out = f.output(
        &top,
        &["rev-parse", "--path-format=absolute", "--absolute-git-dir"],
    );
    assert_eq!(
        failed_line(&out, false),
        "fatal: unknown repository extension found:"
    );
}

#[test]
fn include_value_and_condition_distinguish_success_from_partial_output() {
    use super::super::corpus::Refusal;
    use super::super::Listing;
    for bare in [true, false] {
        let diagnostic = if bare { "missing value" } else { "directory" };
        for active in [false, true] {
            let f = Layout::Refusal(Refusal::FileInclude { active, bare }).build();
            let config = f.repo.join(".git/config");
            let file = |flag| {
                f.output(
                    &f.repo,
                    &[
                        "config",
                        "--file",
                        config.to_str().unwrap(),
                        flag,
                        "--list",
                        "-z",
                    ],
                )
            };
            let raw = file("--no-includes");
            assert_eq!(raw.status.code(), Some(0));
            let branch = if active { "main" } else { "inactive" };
            let key = format!("includeif.onbranch:{branch}.path");
            let ending = if bare { "\0" } else { "\n\0" };
            let suffix = format!("{key}{ending}");
            let value = if bare {
                ConfigValue::Bare
            } else {
                ConfigValue::Explicit(Vec::new())
            };
            let check = |out: &std::process::Output, rows: ConfigListing| {
                assert!(out.stdout.ends_with(suffix.as_bytes()));
                let row = rows.0.last().unwrap();
                assert_eq!(row.key, key.as_bytes());
                assert_eq!(row.value, value);
            };
            check(
                &raw,
                ConfigListing::parse(&raw.stdout, Listing::OwnFile).unwrap(),
            );
            let git = f.output(
                &f.repo,
                &["rev-parse", "--path-format=absolute", "--absolute-git-dir"],
            );
            let report = f.output(
                &f.repo,
                &["config", "--list", "--show-origin", "--show-scope", "-z"],
            );
            let included = file("--includes");
            if active {
                for (out, partial) in [(&git, false), (&report, true), (&included, true)] {
                    let line = failed_line(out, partial);
                    eprintln!("bare={bare} {line}");
                    assert!(line.contains(diagnostic), "{line}");
                }
            } else {
                for out in [&git, &report, &included] {
                    assert_eq!(out.status.code(), Some(0));
                }
                assert_eq!(
                    super::super::answers::directory(&git.stdout).unwrap(),
                    f.repo.join(".git")
                );
                check(&report, ConfigListing::report(&report.stdout).unwrap());
                check(
                    &included,
                    ConfigListing::parse(&included.stdout, Listing::IncludingFile).unwrap(),
                );
            }
        }
    }
}

#[test]
fn each_relative_next_step_starts_from_the_name_git_read() {
    use super::super::corpus::RelativeFile;
    for kind in [
        RelativeFile::Gitfile,
        RelativeFile::Common,
        RelativeFile::Alternates,
        RelativeFile::Config,
    ] {
        let f = Layout::Route(Route::RelativeFile(kind)).build();
        let top = if kind == RelativeFile::Gitfile {
            f.repo.join("lib")
        } else {
            f.repo.clone()
        };
        let control = Plain::at(&f, &top);
        match kind {
            RelativeFile::Gitfile => {
                let git = top.join(".git");
                assert_eq!(fs::read_link(&git).unwrap(), Path::new("../d1/d2/gf"));
                assert_eq!(fs::read(&git).unwrap(), b"gitdir: ../real\n");
                control.check(Probe::GitDir, Observation::Directory(f.repo.join("real")));
            }
            RelativeFile::Common => {
                let common = f.root.join("R/.git");
                let path = common.join("worktrees/linked/commondir");
                assert_eq!(fs::read_link(&path).unwrap(), f.root.join("aux/a/b/cd"));
                assert_eq!(fs::read(&path).unwrap(), b"../..\n");
                control.check(Probe::CommonDir, Observation::Directory(common));
            }
            RelativeFile::Alternates => {
                let path = f.repo.join(".git/objects/info/alternates");
                assert_eq!(fs::read_link(&path).unwrap(), f.root.join("aux/p/q/alt"));
                assert_eq!(fs::read(&path).unwrap(), b"../../../mirror/objects\n");
                control.check(
                    Probe::CountObjects,
                    Observation::Alternates(vec![f.root.join("mirror/objects")]),
                );
            }
            RelativeFile::Config => {
                let path = f.repo.join("conf/main.cfg");
                assert_eq!(
                    fs::read_link(&path).unwrap(),
                    Path::new("../vendor/main.cfg")
                );
                let list = control.listing(Probe::Scoped);
                control.local(
                    &list,
                    "fixture.observation",
                    &[(
                        Path::new(".git/../conf/data.cfg"),
                        &f.repo.join("conf/data.cfg"),
                        "conf",
                    )],
                );
            }
        }
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn stale_administration_disappears_only_if_the_prune_can_remove_it() {
    let gc: &[&str] = &["-c", "gc.worktreePruneExpire=now", "gc"];
    let prune: &[&str] = &["worktree", "prune", "--expire=now"];
    for sibling in [true, false] {
        let f = Layout::Route(Route::Stale { sibling }).build();
        let parent = f.repo.join(".git/worktrees");
        let stale = parent.join("stale");
        let live = parent.join("live");
        let before = if sibling {
            vec!["live", "stale"]
        } else {
            vec!["stale"]
        };
        assert_eq!(names(&parent), before);
        let survivor =
            || sibling.then(|| (image(&live.join("commondir")), image(&live.join("gitdir"))));
        let unchanged = survivor();
        let entries = names(&stale);
        let key = stale.join("gitdir");
        let gitdir = image(&key);
        let listing = f.output(&f.repo, &["worktree", "list", "--porcelain", "-z"]);
        assert_eq!(listing.status.code(), Some(0));
        let mut attrs = listing.stdout.split(|&b| b == 0);
        let record = format!("worktree {}", f.root.join("stale").display());
        assert!(attrs.any(|a| a == record.as_bytes()));
        assert!(attrs
            .take_while(|a| !a.is_empty())
            .any(|a| a.starts_with(b"prunable ")));
        for operation in [gc, prune] {
            mode(&stale, 0o555);
            let out = f.output(&f.repo, operation);
            mode(&stale, 0o755);
            assert_eq!(out.status.code(), Some(0));
            assert_eq!(names(&parent), before);
            assert_eq!(names(&stale), entries);
            assert_eq!(image(&key), gitdir);
            assert_eq!(survivor(), unchanged);
        }
        f.run(&f.repo, gc);
        assert!(!stale.try_exists().unwrap());
        assert_eq!(parent.try_exists().unwrap(), sibling);
        if sibling {
            assert_eq!(names(&parent), ["live"]);
        }
        assert_eq!(survivor(), unchanged);
    }
}

#[test]
fn hooks_selection_follows_the_intermediate_link_including_the_linked_common_store() {
    use super::super::corpus::Intermediate::{ConfiguredHooks, DefaultHooks, LinkedHooks};
    for (case, entry, first, second) in [
        (ConfiguredHooks, ".hk", "tools", "evil"),
        (DefaultHooks, ".hk2", "tools", "evil"),
        (LinkedHooks, ".hk3", "tools3", "evil3"),
    ] {
        let f = Layout::Route(Route::Intermediate(case)).build();
        let link = f.repo.join(entry);
        let common = f.root.join("R/.git");
        let config = image(&common.join("config"));
        let hooks = common.join("hooks");
        let fixed = || (case != ConfiguredHooks).then(|| fs::read_link(&hooks).unwrap());
        let before = fixed();
        let control = Plain::at(&f, &f.repo);
        for dir in [first, second] {
            if dir == second {
                repoint(&link, dir);
            }
            assert_eq!(image(&common.join("config")), config);
            assert_eq!(fixed(), before);
            assert_eq!(fs::read_link(&link).unwrap(), Path::new(dir));
            let base = f.repo.join(dir).join("hooks");
            assert_eq!(link.join("hooks").canonicalize().unwrap(), base);
            control.check(Probe::CommonDir, Observation::Directory(common.clone()));
            control.hooks(&base, "post-commit", Some(dir.as_bytes()));
        }
    }
}

fn repoint(link: &Path, destination: impl AsRef<Path>) {
    fs::remove_file(link).unwrap();
    std::os::unix::fs::symlink(&destination, link).unwrap();
    assert_eq!(fs::read_link(link).unwrap(), destination.as_ref());
}

#[test]
fn external_module_link_alone_moves_both_stores_and_the_local_origin() {
    let f = Layout::Route(Route::ExternalMods).build();
    let lib = f.repo.join("lib");
    let link = f.repo.join("mods");
    let gitfile = image(&lib.join(".git"));
    assert_eq!(gitfile.1, b"gitdir: ../mods/lib\n");
    let stores = || {
        ["old", "new"].map(|name| {
            let store = f.root.join(name).join("lib");
            (
                fs::metadata(&store).unwrap().ino(),
                image(&store.join("config")),
            )
        })
    };
    let before = stores();
    let control = Plain::at(&f, &lib);
    for value in ["old", "new"] {
        let parent = f.root.join(value);
        let store = parent.join("lib");
        if value == "new" {
            repoint(&link, &parent);
        }
        assert_eq!(fs::read_link(&link).unwrap(), parent);
        assert_eq!(link.join("lib").canonicalize().unwrap(), store);
        f.run(&f.repo, &["status", "--short"]);
        for probe in [Probe::GitDir, Probe::CommonDir] {
            control.check(probe, Observation::Directory(store.clone()));
        }
        let config = store.join("config");
        control.local(
            &control.listing(Probe::Scoped),
            "fixture.observation",
            &[(&config, &config, value)],
        );
        assert_eq!(image(&lib.join(".git")), gitfile);
        assert_eq!(stores(), before);
    }
}

#[test]
fn worktree_link_moves_the_commit_base_while_the_hooks_query_stays_at_the_start() {
    use super::super::corpus::ModuleRoute;
    let f = Layout::Route(Route::ModuleRoute(ModuleRoute::WorktreeLink)).build();
    let lib = f.repo.join("lib");
    let link = f.repo.join("w");
    let gitdir = f.repo.join(".git/modules/lib");
    let config = gitdir.join("config");
    let unchanged = || (image(&lib.join(".git")), image(&config));
    let before = unchanged();
    let control = Plain::at(&f, &lib);
    for (target, top, contents) in [
        (".", lib.clone(), b"original".as_slice()),
        ("alt", f.repo.join("alt/lib"), b"alternate"),
    ] {
        if target == "alt" {
            repoint(&link, target);
        }
        assert_eq!(fs::read_link(&link).unwrap(), Path::new(target));
        let list = control.listing(Probe::Scoped);
        control.local(
            &list,
            "core.worktree",
            &[(&config, &config, "../../../w/lib")],
        );
        control.local(&list, "core.hookspath", &[(&config, &config, ".hk")]);
        assert_eq!(gitdir.join("../../../w/lib").canonicalize().unwrap(), top);
        control.check(Probe::Toplevel, Observation::Directory(top.clone()));
        control.hooks(&lib.join(".hk"), "post-commit", Some(b"original"));
        control.check(
            Probe::Child(&top.join(".hk"), "post-commit"),
            Observation::Regular {
                mode: 0o644,
                bytes: contents.to_vec(),
            },
        );
        let result = f.output(&lib, &["commit", "--allow-empty", "-m", "fixture"]);
        assert_eq!(result.status.code(), Some(0));
        assert!(String::from_utf8_lossy(&result.stderr).contains(".hk/post-commit"));
        assert_eq!(unchanged(), before);
    }
}

#[test]
fn module_dot_dot_leaves_the_store_at_the_depth_reached_through_modules() {
    use std::os::unix::fs::symlink;
    let f = Layout::Ordinary(Ordinary::Module).build();
    let modules = f.repo.join(".git/modules");
    let store = f.repo.join("store/x/modules");
    fs::create_dir_all(store.parent().unwrap()).unwrap();
    fs::rename(&modules, &store).unwrap();
    symlink("../store/x/modules", &modules).unwrap();
    let lib = f.repo.join("lib");
    let top = f.repo.join("store/lib");
    let path = modules.join("lib/../../../lib");
    assert_eq!(
        path.parent().unwrap().canonicalize().unwrap(),
        f.repo.join("store")
    );
    let args = ["rev-parse", "--path-format=absolute", "--show-toplevel"];
    let result = f.output(&lib, &args);
    assert!(failed_line(&result, false).contains("cannot chdir to '../../../lib'"));
    fs::create_dir(&top).unwrap();
    assert_eq!(path.canonicalize().unwrap(), top);
    Plain::at(&f, &lib).check(Probe::Toplevel, Observation::Directory(top));
}

#[test]
fn template_link_controls_the_content_copied_at_each_init() {
    use super::super::corpus::Intermediate;
    let f = Layout::Route(Route::Intermediate(Intermediate::TemplateLink)).build();
    let link = f.repo.join("tl");
    let config = f.root.join("home/.gitconfig");
    let before = image(&config);
    for (dest, bytes) in [("good", None), ("evil", Some(b"second\n".as_slice()))] {
        let fresh = f.root.join(format!("created-{dest}"));
        if dest == "evil" {
            repoint(&link, dest);
        }
        assert_eq!(
            link.join("tpl").canonicalize().unwrap(),
            f.repo.join(dest).join("tpl")
        );
        assert!(!fresh.try_exists().unwrap());
        f.run(&f.root, &["init", "-b", "main", fresh.to_str().unwrap()]);
        let git = fresh.join(".git");
        let control = Plain::at(&f, &fresh);
        control.check(Probe::GitDir, Observation::Directory(git.clone()));
        control.hooks(&git.join("hooks"), "post-checkout", bytes);
        let rows = control.listing(Probe::Own(&git.join("config")));
        assert!(rows.0.contains(&ConfigEntry {
            source: ConfigSource::File,
            key: b"fixture.observation".to_vec(),
            value: ConfigValue::Explicit(dest.as_bytes().to_vec())
        }));
        assert_eq!(image(&config), before);
    }
}
