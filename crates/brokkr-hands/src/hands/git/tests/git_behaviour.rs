//! MS2. Controls run plain Git on independent disposable layouts.

use super::super::answers::{ConfigEntry, ConfigSource, ConfigValue};
use super::super::corpus::observe::{Observation, Plain, Probe};
use super::super::corpus::{observation, write, Fixture, Hooks, Include, Layout, Ordinary, Route};
use super::super::ConfigListing;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

mod creation;
mod selection;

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

fn bad_index_control(f: &Fixture, top: &Path, git: &Path, questions: &[&[&str]]) {
    let index = git.join("index");
    assert_eq!(image(&index).1, b"bad");
    for question in questions {
        let mut cmd = f.command(top);
        cmd.env("GIT_COMMON_DIR", git)
            .arg("--git-dir")
            .arg(git)
            .arg("--work-tree")
            .arg(top);
        let output = Fixture::output_command(cmd, question);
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

const ABS_GIT: &[&str] = &["rev-parse", "--path-format=absolute", "--absolute-git-dir"];
const ABS_HOOKS: &[&str] = &["rev-parse", "--path-format=absolute", "--git-path", "hooks"];
const REPORT: &[&str] = &["config", "--list", "--show-origin", "--show-scope", "-z"];

#[test]
fn empty_hooks_distinguish_the_child_query_and_the_absolute_base() {
    use super::super::corpus::{Refusal, Setting};
    for effective in [false, true] {
        let f = Layout::Refusal(Refusal::Setting(Setting::HooksEmpty { effective })).build();
        let control = Plain::at(&f, &f.repo);
        for probe in [Probe::GitDir, Probe::CommonDir] {
            control.check(probe, Observation::Directory(f.repo.join(".git")));
        }
        control.check(Probe::Toplevel, Observation::Directory(f.repo.clone()));
        let report = control.listing(Probe::Scoped);
        let suffix = b"core.hookspath\n\0";
        let path = if effective {
            ".git/config"
        } else {
            "tools/empty.cfg"
        };
        let own = f.output(
            &f.repo,
            &["config", "--file", path, "--no-includes", "--list", "-z"],
        );
        assert_eq!(own.status.code(), Some(0));
        assert!(own.stdout.ends_with(suffix));
        let answer = f.run(&f.repo, &["rev-parse", "--git-path", "hooks/post-commit"]);
        if effective {
            control.local(
                &report,
                "core.hookspath",
                &[(Path::new(path), &f.repo.join(path), "")],
            );
            assert_eq!(answer, "/post-commit\n");
            let out = f.output(&f.repo, ABS_HOOKS);
            assert_eq!(
                failed_line(&out, false),
                "fatal: The empty string is not a valid path"
            );
        } else {
            control.local(&report, "core.hookspath", &[]);
            assert_eq!(answer, ".git/hooks/post-commit\n");
            control.check(
                Probe::Hooks,
                Observation::Directory(f.repo.join(".git/hooks")),
            );
        }
    }
}

#[test]
fn command_includes_without_a_file_base_only_list_while_inactive() {
    use super::super::corpus::{CommandValue, Encoding, Refusal};
    for encoding in [Encoding::Pairs, Encoding::Parameters] {
        for active in [false, true] {
            let f = Layout::Refusal(Refusal::Command(
                encoding,
                CommandValue::RelativeInclude { active },
            ))
            .build();
            if active {
                for args in [ABS_GIT, ABS_HOOKS, REPORT] {
                    let result = f.output(&f.repo, args);
                    assert_eq!(
                        failed_line(&result, false),
                        "error: relative config includes must come from files"
                    );
                }
            } else {
                let control = Plain::at(&f, &f.repo);
                control.check(Probe::GitDir, Observation::Directory(f.repo.join(".git")));
                control.check(
                    Probe::Hooks,
                    Observation::Directory(f.repo.join(".git/hooks")),
                );
                let report = f.output(&f.repo, REPORT);
                assert_eq!(report.status.code(), Some(0));
                assert!(report.stdout.ends_with(b"command\0command line:\0includeif.onbranch:inactive-clarify-example.path\nsettings.cfg\0"));
                let list = ConfigListing::report(&report.stdout).unwrap();
                assert_eq!(
                    list.0.last().unwrap().value,
                    ConfigValue::Explicit(b"settings.cfg".to_vec())
                );
            }
        }
    }
}

fn probe_start(f: &Fixture, start: &Path, expected: Option<&Path>) {
    for args in [ABS_GIT, &["status", "--porcelain"]] {
        let mut cmd = f.command(&f.root);
        cmd.arg("-C").arg(start);
        let out = Fixture::output_command(cmd, args);
        if let Some(dir) = expected {
            assert_eq!(out.status.code(), Some(0), "{start:?} {args:?}");
            if args == ABS_GIT {
                assert_eq!(super::super::answers::directory(&out.stdout).unwrap(), dir);
            }
        } else {
            assert!(!failed_line(&out, false).is_empty());
        }
    }
}

#[test]
fn discovery_distinguishes_directory_file_lost_and_external_starts() {
    let f = Layout::Route(Route::DirectoryLinks).build();
    let file = f.repo.join("file-alias");
    std::os::unix::fs::symlink("src/one", &file).unwrap();
    let git = f.repo.join(".git");
    for name in ["src", "alias", "empty"] {
        probe_start(&f, &f.repo.join(name), Some(&git));
    }
    probe_start(&f, &file, None);
    fs::remove_dir(f.repo.join("empty")).unwrap();
    probe_start(&f, &f.repo.join("empty"), None);
    probe_start(
        &f,
        &f.repo.join("outside"),
        Some(&f.root.join("source/.git")),
    );

    let f = Layout::Route(Route::ExternalMods).build();
    for branch in ["main", "census"] {
        if branch == "census" {
            f.run(&f.repo, &["switch", "-c", branch]);
        }
        assert_eq!(
            f.run(&f.repo, &["branch", "--show-current"]),
            format!("{branch}\n")
        );
        let lib = f.repo.join("lib");
        probe_start(&f, &lib, Some(&f.root.join("old/lib")));
        Plain::at(&f, &lib).check(Probe::Toplevel, Observation::Directory(lib.clone()));
        probe_start(&f, &f.repo.join("mods"), None);
    }
}

#[test]
fn first_admin_additions_make_only_the_planned_child_and_gitfile() {
    for sibling in [false, true] {
        for path in ["wt2", "build/wt", "lib"] {
            let module = path == "lib";
            let route = if module {
                Route::Registered { sibling }
            } else {
                Route::Absolute { sibling }
            };
            let f = Layout::Route(route).build();
            let config = image(&f.repo.join(".git/config"));
            let (container, other) = if module {
                ("modules", "sibling")
            } else {
                ("worktrees", "live")
            };
            let parent = f.repo.join(".git").join(container);
            let name = Path::new(path).file_name().unwrap().to_str().unwrap();
            let store = parent.join(name);
            let top = f.repo.join(path);
            let file = top.join(".git");
            let mut children = Vec::new();
            assert_eq!(parent.try_exists().unwrap(), sibling);
            let survivor = || sibling.then(|| image(&parent.join(other).join("HEAD")));
            let existing = survivor();
            if sibling {
                children.push(other);
                assert_eq!(names(&parent), children);
            }
            assert!(!file.try_exists().unwrap());
            assert!(!store.try_exists().unwrap());
            if module {
                f.run(
                    &f.repo,
                    &[
                        "-c",
                        "protocol.file.allow=always",
                        "submodule",
                        "update",
                        "lib",
                    ],
                );
            } else {
                f.run(&f.repo, &["worktree", "add", path]);
            }
            assert_eq!(image(&f.repo.join(".git/config")).1, config.1);
            let expected = if module {
                "gitdir: ../.git/modules/lib\n".into()
            } else {
                format!("gitdir: {}\n", store.display())
            };
            assert_eq!(image(&file).1, expected.as_bytes());
            children.push(name);
            children.sort();
            assert_eq!(names(&parent), children);
            assert_eq!(survivor(), existing);
            let control = Plain::at(&f, &top);
            control.check(Probe::GitDir, Observation::Directory(store));
            control.check(Probe::Toplevel, Observation::Directory(top.clone()));
            if !module {
                control.hooks(&top.join(".githooks"), "pre-commit", Some(b"tracked\n"));
            }
        }
    }
}

#[test]
fn bare_template_keeps_installation_samples_but_empty_suppresses_them() {
    use super::super::Listing;
    let mut defaults = Vec::new();
    for (layout, entry) in [
        (Layout::Ordinary(Ordinary::Plain), None),
        (
            Layout::Route(Route::BareTemplate),
            Some(b"init.templatedir\0".as_slice()),
        ),
        (
            Layout::Route(Route::EmptyTemplate),
            Some(b"init.templatedir\n\0".as_slice()),
        ),
    ] {
        let f = layout.build();
        let global = f.root.join("home/.gitconfig");
        if let Some(raw) = entry {
            let file = f.output(
                &f.repo,
                &[
                    "config",
                    "--file",
                    global.to_str().unwrap(),
                    "--no-includes",
                    "--list",
                    "-z",
                ],
            );
            assert_eq!(file.status.code(), Some(0));
            assert_eq!(file.stdout, raw);
            let report = f.output(&f.repo, REPORT);
            assert_eq!(report.status.code(), Some(0));
            let prefix = format!("global\0file:{}\0", global.display());
            assert!(report
                .stdout
                .starts_with(&[prefix.as_bytes(), raw].concat()));
            let own = ConfigListing::parse(&file.stdout, Listing::OwnFile).unwrap();
            let scoped = ConfigListing::report(&report.stdout).unwrap();
            assert_eq!(own.0[0].value, scoped.0[0].value);
        }
        let fresh = f.root.join("fresh");
        assert!(!fresh.try_exists().unwrap());
        f.run(&f.root, &["init", "fresh"]);
        f.run(&fresh, &["status"]);
        let hooks = fresh.join(".git/hooks");
        if layout == Layout::Route(Route::EmptyTemplate) {
            assert!(!hooks.try_exists().unwrap());
        } else if entry.is_none() {
            defaults = names(&hooks);
            assert!(defaults.iter().any(|name| name == "pre-commit.sample"));
        } else {
            assert_eq!(names(&hooks), defaults);
        }
    }
}

fn explicit(bytes: &str) -> ConfigValue {
    ConfigValue::Explicit(bytes.as_bytes().to_vec())
}

fn values(list: &ConfigListing, key: &str) -> Vec<ConfigValue> {
    list.0
        .iter()
        .filter(|row| row.key == key.as_bytes())
        .map(|row| row.value.clone())
        .collect()
}

#[test]
fn raw_configuration_keeps_entry_boundaries_in_all_three_framings() {
    use super::super::Listing;
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let config = f.repo.join(".git/config");
    let mut bytes = fs::read(&config).unwrap();
    bytes.extend_from_slice(b"[sample]\n bare\n empty =\n multi = \"one\\ntwo\"\n");
    write(&config, bytes);
    let entries = [
        b"sample.bare\0".as_slice(),
        b"sample.empty\n\0",
        b"sample.multi\none\ntwo\0",
    ];
    let rows = |prefix: &[u8]| {
        entries
            .iter()
            .flat_map(|entry| [prefix, *entry].concat())
            .collect::<Vec<u8>>()
    };
    let file = f.output(
        &f.repo,
        &[
            "config",
            "--file",
            ".git/config",
            "--no-includes",
            "--list",
            "-z",
        ],
    );
    let guard = f.output(&f.repo, &["config", "--show-scope", "--null", "--list"]);
    let report = f.output(&f.repo, REPORT);
    for (out, prefix) in [
        (&file, b"".as_slice()),
        (&guard, b"local\0"),
        (&report, b"local\0file:.git/config\0"),
    ] {
        assert_eq!(out.status.code(), Some(0));
        assert!(out.stdout.ends_with(&rows(prefix)));
    }
    for list in [
        ConfigListing::parse(&file.stdout, Listing::OwnFile).unwrap(),
        ConfigListing::guard(&guard.stdout).unwrap(),
        ConfigListing::report(&report.stdout).unwrap(),
    ] {
        assert_eq!(values(&list, "sample.bare"), [ConfigValue::Bare]);
        assert_eq!(values(&list, "sample.empty"), [explicit("")]);
        assert_eq!(values(&list, "sample.multi"), [explicit("one\ntwo")]);
    }
}

#[test]
fn own_extension_wins_even_when_the_include_or_command_disables_it() {
    use super::super::corpus::Refusal;
    use super::super::Listing;
    for linked in [false, true] {
        let f = Layout::Refusal(Refusal::Masked { linked }).build();
        let common = f.root.join("R/.git");
        let store = if linked {
            common.join("worktrees/linked")
        } else {
            common.clone()
        };
        let config = common.join("config");
        let control = Plain::at(&f, &f.repo);
        let extension = "extensions.worktreeconfig";
        let own = control.listing(Probe::Own(&config));
        assert_eq!(values(&own, extension), [explicit("true")]);
        let expanded = f.output(
            &f.repo,
            &[
                "config",
                "--file",
                config.to_str().unwrap(),
                "--includes",
                "--list",
                "-z",
            ],
        );
        assert_eq!(expanded.status.code(), Some(0));
        let list = ConfigListing::parse(&expanded.stdout, Listing::IncludingFile).unwrap();
        assert_eq!(
            values(&list, extension),
            [explicit("true"), explicit("false")]
        );
        let before = control.listing(Probe::Scoped);
        assert_eq!(values(&before, extension), values(&list, extension));
        assert_eq!(before.reported_worktree_file(), None);
        let wt = store.join("config.worktree");
        write(&wt, observation("per-worktree"));
        let args = [&["-c", "extensions.worktreeConfig=false"][..], REPORT].concat();
        let original = fs::read_to_string(&config).unwrap();
        let enable = "worktreeConfig = true";
        assert!(original.contains(enable));
        for (setting, enabled) in [
            (" = true", true),
            ("", true),
            (" =", false),
            (" = false", false),
        ] {
            write(
                &config,
                original.replace(enable, &format!("worktreeConfig{setting}")),
            );
            let expanded = control.listing(Probe::Scoped);
            assert_eq!(
                values(&expanded, extension).last(),
                Some(&explicit("false"))
            );
            let report = f.output(&f.repo, &args);
            assert_eq!(report.status.code(), Some(0));
            let list = ConfigListing::report(&report.stdout).unwrap();
            let origin = if linked {
                wt.as_path()
            } else {
                Path::new(".git/config.worktree")
            };
            assert_eq!(list.reported_worktree_file(), enabled.then_some(origin));
            assert_eq!(
                values(&list, "fixture.observation"),
                if enabled {
                    vec![explicit("per-worktree")]
                } else {
                    vec![]
                }
            );
        }
    }
}

fn file_values(control: &Plain<'_>, path: &Path, key: &str) -> Vec<ConfigValue> {
    values(&control.listing(Probe::Own(path)), key)
}

#[test]
fn disabling_sparse_checkout_preserves_both_module_update_histories() {
    use super::super::corpus::Refusal;
    for intervening in [false, true] {
        let f = Layout::Refusal(Refusal::Sparse { held: false }).build();
        let top = f.repo.join("lib");
        let module = f.repo.join(".git/modules/lib");
        let config = module.join("config");
        let worktree = module.join("config.worktree");
        let control = Plain::at(&f, &f.repo);
        let extension = || file_values(&control, &config, "extensions.worktreeconfig");
        let key = || file_values(&control, &config, "core.worktree");
        let relative = explicit("../../../lib");
        assert_eq!(extension(), [explicit("true")]);
        assert!(key().is_empty());
        assert_eq!(
            file_values(&control, &worktree, "core.worktree"),
            std::slice::from_ref(&relative)
        );
        for name in ["core.sparsecheckout", "core.sparsecheckoutcone"] {
            assert_eq!(file_values(&control, &worktree, name), [explicit("true")]);
        }
        let source = top.join("src/one");
        assert!(!source.try_exists().unwrap());
        if intervening {
            let before = image(&config);
            f.run(&f.repo, &["submodule", "update"]);
            let after = image(&config);
            assert_ne!(before.0, after.0);
            assert_ne!(before.1, after.1);
            assert_eq!(key(), [relative]);
        }
        f.run(&top, &["sparse-checkout", "disable"]);
        assert_eq!(fs::read(source).unwrap(), b"one\n");
        assert_eq!(extension(), [explicit("true")]);
        f.run(&top, &["config", "--unset", "extensions.worktreeConfig"]);
        assert!(extension().is_empty());
        assert_eq!(!key().is_empty(), intervening);
        for args in [
            &["submodule", "update"][..],
            &["submodule", "update", "--init", "--recursive"],
        ] {
            let before = image(&config);
            f.run(&f.repo, args);
            let after = image(&config);
            assert_eq!(before.0 != after.0, intervening);
            assert_eq!(before.1, after.1);
            assert_eq!(f.run(&f.repo, &["status", "--porcelain"]), "");
        }
    }
}

#[test]
fn held_sparse_module_retains_the_extension_and_reactivates_sparse() {
    use super::super::corpus::Refusal;
    let f = Layout::Refusal(Refusal::Sparse { held: true }).build();
    let top = f.repo.join("lib");
    let module = f.repo.join(".git/modules/lib");
    let inode = fs::metadata(&module).unwrap().ino();
    let config = module.join("config");
    let control = Plain::at(&f, &f.repo);
    assert_eq!(
        file_values(&control, &config, "extensions.worktreeconfig"),
        [explicit("true")]
    );
    assert!(file_values(&control, &config, "core.worktree").is_empty());
    assert_eq!(
        file_values(&control, &module.join("config.worktree"), "core.worktree"),
        [explicit("../../../lib")]
    );
    f.run(&f.repo, &["submodule", "update", "--init", "lib"]);
    assert_eq!(fs::metadata(&module).unwrap().ino(), inode);
    assert_eq!(
        file_values(&control, &config, "core.worktree"),
        [explicit("../../../lib")]
    );
    assert_eq!(fs::read(top.join("d1/a")).unwrap(), b"a\n");
    assert!(!top.join("src/one").try_exists().unwrap());
    f.run(&top, &["sparse-checkout", "disable"]);
    f.run(&top, &["config", "--unset", "extensions.worktreeConfig"]);
    assert_eq!(fs::read(top.join("src/one")).unwrap(), b"one\n");
    let before = image(&config);
    f.run(&f.repo, &["submodule", "update"]);
    let after = image(&config);
    assert_ne!(before.0, after.0);
    assert_eq!(before.1, after.1);
}

#[test]
fn sparse_clone_reads_the_included_template_worktree_entry() {
    use super::super::answers::{ConfigOrigin, ListedScope};
    use super::super::corpus::CopyTemplate;
    use super::super::route::SpelledPath;
    let f = Layout::Route(Route::CopyTemplate(CopyTemplate::TemplateWorktree)).build();
    let path = f.repo.join("tools/x.cfg");
    let top = f.root.join("sparse");
    assert!(!top.try_exists().unwrap());
    f.run(
        &f.root,
        &["clone", "--sparse", f.repo.to_str().unwrap(), "sparse"],
    );
    let control = Plain::at(&f, &top);
    let list = control.listing(Probe::Scoped);
    assert_eq!(
        file_values(
            &control,
            &top.join(".git/config"),
            "extensions.worktreeconfig"
        ),
        [explicit("true")]
    );
    for (origin, key, value) in [
        (
            Path::new(".git/config.worktree"),
            "include.path",
            path.to_str().unwrap(),
        ),
        (&path, "fixture.observation", "template-include"),
    ] {
        assert!(
            list.0.contains(&ConfigEntry {
                source: ConfigSource::Report(
                    ListedScope::Worktree,
                    ConfigOrigin::File(SpelledPath::observed(origin))
                ),
                key: key.as_bytes().to_vec(),
                value: explicit(value),
            }),
            "{list:?}"
        );
    }
}

#[test]
fn newline_and_nul_framing_keeps_the_whole_path() {
    use super::super::answers::{Ignored, IndexStage, Worktree, WorktreeList};
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let top = f.root.join("two\nlines");
    fs::rename(&f.repo, &top).unwrap();
    let dir = top.join(".git");
    let single = f.output(&top, ABS_GIT);
    assert_eq!(single.status.code(), Some(0));
    assert_eq!(single.stdout, format!("{}\n", dir.display()).as_bytes());
    assert_eq!(
        super::super::answers::directory(&single.stdout).unwrap(),
        dir
    );
    let combined = f.run(
        &top,
        &[
            "rev-parse",
            "-z",
            "--absolute-git-dir",
            "--git-common-dir",
            "--show-toplevel",
        ],
    );
    assert_eq!(
        combined,
        format!("-z\n{}\n.git\n{}\n", dir.display(), top.display())
    );
    assert_eq!(
        f.run(&top, &["rev-parse", "--git-path", "hooks"]),
        ".git/hooks\n"
    );
    for command in [
        &["version", "-z"][..],
        &["count-objects", "-v", "-z"],
        &["var", "-z"],
    ] {
        let out = f.output(&top, command);
        assert_eq!(out.status.code(), Some(129), "{command:?}");
        assert!(out.stdout.is_empty());
    }
    let raw = f.output(&top, &["worktree", "list", "--porcelain", "-z"]);
    assert_eq!(raw.status.code(), Some(0));
    assert!(raw.stdout.ends_with(b"branch refs/heads/main\0\0"));
    assert_eq!(
        WorktreeList::parse(&raw.stdout).unwrap().0,
        [Worktree {
            path: top.clone(),
            bare: false
        }]
    );
    write(top.join("tracked\nfile"), "file\n");
    write(top.join(".gitignore"), "ignored*\n");
    write(top.join("ignored\nfile"), "ignored\n");
    f.run(&top, &["add", "tracked\nfile"]);
    let stage = f.output(&top, STAGE);
    assert_eq!(stage.status.code(), Some(0));
    assert!(stage.stdout.ends_with(b"\ttracked\nfile\0"));
    assert!(IndexStage::parse(&stage.stdout)
        .unwrap()
        .tracked
        .contains(b"tracked\nfile".as_slice()));
    let ignored = f.output(&top, IGNORED);
    assert_eq!(ignored.status.code(), Some(0));
    assert_eq!(ignored.stdout, b"ignored\nfile\0");
    assert_eq!(
        Ignored::parse(&ignored.stdout).unwrap().0,
        std::collections::BTreeSet::from([b"ignored\nfile".to_vec()])
    );
}

#[test]
fn alternates_accept_git_quoting_and_follow_the_object_link() {
    let f = Layout::Route(Route::PrimaryStoreLink).build();
    let info = f.repo.join(".git/objects/info/alternates");
    let first = f.root.join("mir\"é");
    let second = f.root.join("another");
    for dir in [&first, &second] {
        f.run(&f.repo, &["init", "--template=", dir.to_str().unwrap()]);
    }
    let first = first.join(".git/objects");
    let second = second.join(".git/objects");
    let quote = format!("\"{}/mir\\\"\\303\\251/.git/objects\"", f.root.display());
    write(
        &info,
        format!("{}\n{}\n", first.display(), second.display()),
    );
    let raw = f.run(&f.repo, &["count-objects", "-v"]);
    assert!(
        raw.lines()
            .any(|line| line == format!("alternate: {quote}")),
        "{raw}"
    );
    write(&info, format!("{quote}\n{}\n", second.display()));
    let control = Plain::at(&f, &f.repo);
    control.check(
        Probe::CountObjects,
        Observation::Alternates(vec![first, second]),
    );
}

#[test]
fn reference_requires_its_mirror_until_repacked_and_detached() {
    let mut f = Layout::Route(Route::Reference).build();
    let mirror = f.root.join("mirror");
    // Item 56 requires no objects of our own. A local clone can hardlink them.
    f.run(
        &f.root,
        &[
            "clone",
            "--no-local",
            "--reference",
            "mirror",
            "R",
            "borrower",
        ],
    );
    f.repo = f.root.join("borrower");
    let counts = f.run(&f.repo, &["count-objects", "-v"]);
    for key in ["count: 0", "in-pack: 0"] {
        assert!(counts.lines().any(|line| line == key), "{counts}");
    }
    let hidden = f.root.join("hidden");
    let alt = f.repo.join(".git/objects/info/alternates");
    Plain::at(&f, &f.repo).check(
        Probe::CountObjects,
        Observation::Alternates(vec![mirror.join("objects")]),
    );
    for detached in [false, true] {
        if detached {
            fs::rename(&hidden, &mirror).unwrap();
            f.run(&f.repo, &["repack", "-a", "-d"]);
            fs::remove_file(&alt).unwrap();
        }
        fs::rename(&mirror, &hidden).unwrap();
        for args in [
            &["status"][..],
            &["commit", "--allow-empty", "-m", "fixture"],
        ] {
            let out = f.output(&f.repo, args);
            assert_eq!(
                out.status.code(),
                Some(if detached { 0 } else { 128 }),
                "{args:?} {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}

#[test]
fn a_common_directory_is_followed_once_even_when_it_names_another() {
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let first = f.repo.join(".git");
    for name in ["B", "C"] {
        f.run(&f.root, &["init", "--bare", "--template=", name]);
    }
    write(first.join("commondir"), "../../B\n");
    write(f.root.join("B/commondir"), "../C\n");
    let out = f.run(
        &f.repo,
        &[
            "--git-dir=.git",
            "rev-parse",
            "--path-format=absolute",
            "--git-common-dir",
        ],
    );
    assert_eq!(out, format!("{}/B\n", f.root.display()));
}

#[test]
fn ignored_directories_and_symlinks_are_listed_by_the_owning_region() {
    use super::super::answers::Ignored;
    let f = Layout::Route(Route::DirectoryLinks).build();
    let lib = f.repo.join("lib");
    write(f.repo.join("untracked/.gitignore"), "*\n");
    write(f.repo.join("untracked/data"), "file\n");
    write(f.repo.join(".gitignore"), "empty/\nalias2\n");
    std::os::unix::fs::symlink("src", f.repo.join("alias2")).unwrap();
    let ignored = |cwd: &Path, args: &[&str]| {
        let out = f.output(cwd, args);
        assert_eq!(out.status.code(), Some(0));
        Ignored::parse(&out.stdout).unwrap().0
    };
    let expected = |names: &[&str]| {
        names
            .iter()
            .map(|name| name.as_bytes().to_vec())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let top = ignored(&f.repo, IGNORED);
    assert_eq!(
        top,
        expected(&[
            "alias2",
            "by-excludes",
            "empty",
            "untracked",
            "untracked/.gitignore",
            "untracked/data"
        ])
    );
    assert_eq!(ignored(&lib, IGNORED), expected(&["build"]));
    let nonempty = [IGNORED, &["--no-empty-directory"]].concat();
    assert_eq!(
        ignored(&f.repo, &nonempty),
        expected(&["alias2", "untracked"])
    );
    let stage = f.output(&f.repo, STAGE);
    assert_eq!(stage.status.code(), Some(0));
    let stage = super::super::IndexStage::parse(&stage.stdout).unwrap();
    assert_eq!(stage.gitlinks, expected(&["lib"]));
    assert!(!stage.tracked.iter().any(|path| path.starts_with(b"lib/")));
}

fn global_locations(f: &Fixture, locations: &[&Path]) {
    use super::super::answers::{global_paths, GitVersion};
    let version = f.run(&f.root, &["version"]);
    if !GitVersion::parse(version.as_bytes())
        .unwrap()
        .reports_global()
    {
        eprintln!("Skipping git var GIT_CONFIG_GLOBAL on {version}");
        return;
    }
    let out = f.output(&f.repo, &["var", "GIT_CONFIG_GLOBAL"]);
    assert_eq!(out.status.code(), Some(i32::from(locations.is_empty())));
    assert_eq!(global_paths(&out.stdout).unwrap(), locations);
}

fn markers(f: &Fixture) -> Vec<ConfigValue> {
    let report = Plain::at(f, &f.repo).listing(Probe::Scoped);
    values(&report, "fixture.observation")
}

#[test]
fn global_locations_track_creation_absence_and_literal_tildes() {
    use super::super::corpus::Environment;
    use std::ffi::OsStr;
    let mut f = Layout::Route(Route::Environment(Environment::HomeTilde)).build();
    let home = f.root.join("home/~");
    let file = home.join(".gitconfig");
    let default = home.join(".config/git/config");
    global_locations(&f, &[&default, &file]);
    assert!(markers(&f).is_empty());
    write(&file, observation("literal"));
    assert_eq!(markers(&f), [explicit("literal")]);
    let xdg = f.root.join("xdg");
    let other = xdg.join("git/config");
    write(&other, observation("xdg"));
    f.set("XDG_CONFIG_HOME", &xdg);
    global_locations(&f, &[&other, &file]);
    assert_eq!(markers(&f), [explicit("xdg"), explicit("literal")]);
    f.set("GIT_CONFIG_GLOBAL", "");
    global_locations(&f, &[]);
    assert!(markers(&f).is_empty());
    f.run(&f.repo, &["status"]);
    f.env.remove(OsStr::new("GIT_CONFIG_GLOBAL"));
    f.env.remove(OsStr::new("HOME"));
    global_locations(&f, &[&other]);
    assert_eq!(markers(&f), [explicit("xdg")]);
    f.env.remove(OsStr::new("XDG_CONFIG_HOME"));
    global_locations(&f, &[]);
    assert!(markers(&f).is_empty());
    f.run(&f.repo, &["status"]);
}

#[test]
fn system_and_global_dot_dot_have_different_bases() {
    let mut f = Layout::Ordinary(Ordinary::Plain).build();
    fs::create_dir_all(f.root.join("target/b")).unwrap();
    std::os::unix::fs::symlink("target/b", f.root.join("link")).unwrap();
    let spelling = f.root.join("link/../cfg");
    let lexical = f.root.join("cfg");
    write(&lexical, observation("lexical"));
    write(f.root.join("target/cfg"), observation("physical"));
    f.set("GIT_CONFIG_GLOBAL", &spelling);
    f.set("GIT_CONFIG_SYSTEM", &spelling);
    global_locations(&f, &[&lexical]);
    for value in ["0", "false", ""] {
        f.set("GIT_CONFIG_NOSYSTEM", value);
        assert_eq!(markers(&f), [explicit("lexical"), explicit("physical")]);
    }
    for value in ["1", "yes", "2", "0x1"] {
        f.set("GIT_CONFIG_NOSYSTEM", value);
        assert_eq!(markers(&f), [explicit("physical")]);
    }
    f.set("GIT_CONFIG_NOSYSTEM", "maybe");
    let out = f.output(&f.repo, REPORT);
    assert_eq!(out.status.code(), Some(128));
}

#[test]
fn relative_global_paths_are_literal_at_each_start() {
    let mut f = Layout::Ordinary(Ordinary::Plain).build();
    f.set("GIT_CONFIG_GLOBAL", "~/relative.cfg");
    write(f.root.join("home/relative.cfg"), observation("expanded"));
    for (start, value) in [(&f.root, "outer"), (&f.repo, "inner")] {
        write(start.join("~/relative.cfg"), observation(value));
        let list = Plain::at(&f, start).listing(Probe::Scoped);
        assert_eq!(values(&list, "fixture.observation"), [explicit(value)]);
    }
}

#[test]
fn file_and_command_include_rows_keep_their_distinct_origins() {
    use super::super::answers::{ConfigOrigin, ListedScope};
    use super::super::corpus::Environment;
    use super::super::route::SpelledPath;
    let f = Layout::Route(Route::Environment(Environment::Command)).build();
    let included = f.root.join("home/inc");
    let report = Plain::at(&f, &f.repo).listing(Probe::Scoped);
    let command = |origin, key: &str, value| ConfigEntry {
        source: ConfigSource::Report(ListedScope::Command, origin),
        key: key.as_bytes().to_vec(),
        value,
    };
    assert!(report.0.ends_with(&[
        command(
            ConfigOrigin::CommandLine,
            "include.path",
            explicit(included.to_str().unwrap())
        ),
        command(
            ConfigOrigin::File(SpelledPath::observed(&included)),
            "fixture.observation",
            explicit("command")
        ),
    ]));
}

#[test]
fn file_queries_and_data_queries_wait_for_each_fifo() {
    use super::super::corpus::Refusal;
    use std::os::unix::net::UnixListener;
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let fifo = f.repo.join("settings");
    let file = [
        "config",
        "--file",
        "settings",
        "--no-includes",
        "--list",
        "-z",
    ];
    for (args, code) in [
        (&file, 128),
        (
            &[
                "config",
                "--file",
                "/dev/null",
                "--no-includes",
                "--list",
                "-z",
            ],
            0,
        ),
    ] {
        assert_eq!(f.output(&f.repo, args).status.code(), Some(code));
    }
    fs::create_dir(&fifo).unwrap();
    assert_eq!(f.output(&f.repo, &file).status.code(), Some(128));
    fs::remove_dir(&fifo).unwrap();
    let listener = UnixListener::bind(&fifo).unwrap();
    assert_eq!(f.output(&f.repo, &file).status.code(), Some(128));
    drop(listener);
    fs::remove_file(&fifo).unwrap();
    f.config("include.path", "../settings");
    let wait = |f: &Fixture, args: &[&str]| {
        use brokkr_protocol::process::Launched;
        use std::time::{Duration, Instant};
        let mut command = f.command(&f.repo);
        command
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let git = Launched::spawn(&mut command).unwrap();
        let start = Instant::now();
        while !git.exited() && start.elapsed() < Duration::from_millis(500) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let status = git.end().unwrap();
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{args:?} {status}");
    };
    let make_fifo =
        |path: &Path| rustix::fs::mkfifoat(rustix::fs::CWD, path, rustix::fs::Mode::RUSR).unwrap();
    make_fifo(&fifo);
    wait(&f, &file);
    wait(&f, STAGE);
    fs::remove_file(&fifo).unwrap();
    make_fifo(&f.repo.join(".gitignore"));
    wait(&f, IGNORED);
    wait(&Layout::Refusal(Refusal::FifoIndex).build(), STAGE);
}
