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
        &["ls-files", "--stage", "-z"],
        &[
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
        ],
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
