//! Host Git selection at the boundary between the starting directory,
//! discovery, a repository's own config and configuration in other scopes.
use super::*;
use crate::hands::git::answers::{Worktree, WorktreeList};
use crate::hands::git::corpus::{Bare, Entry, Main, ModuleRoute, Refusal, Setting, Special};
use crate::hands::git::{git_command_for, GitEnvironment, GitPinTrust, GitPins};

#[test]
fn discovery_skips_inert_markers_but_stops_at_an_invalid_gitfile() {
    for kind in [Entry::EmptyDir, Entry::Missing, Entry::Fifo, Entry::Invalid] {
        let f = Layout::Refusal(Refusal::Entry(kind)).build();
        let start = f.repo.join("vendor/bad");
        if kind == Entry::Invalid {
            let out = f.output(&start, ABS_GIT);
            assert!(failed_line(&out, false).contains("invalid gitfile format"));
        } else if kind == Entry::Fifo {
            let out = f.output(&start, ABS_GIT);
            if out.status.success() {
                Plain::at(&f, &start)
                    .check(Probe::GitDir, Observation::Directory(f.repo.join(".git")));
            } else {
                // Git 2.56+ refuses a non-regular `.git` entry during discovery
                // instead of skipping past it.
                assert!(failed_line(&out, false).contains("not a regular file"));
            }
        } else {
            Plain::at(&f, &start).check(Probe::GitDir, Observation::Directory(f.repo.join(".git")));
        }
    }
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let nested = f.repo.join("nested");
    f.run(&f.repo, &["init", "--template=", "nested"]);
    let upper = nested.join(".GIT");
    fs::rename(nested.join(".git"), &upper).unwrap();
    let expected = if nested.join(".git").try_exists().unwrap() {
        nested.join(".git")
    } else {
        f.repo.join(".git")
    };
    Plain::at(&f, &nested).check(Probe::GitDir, Observation::Directory(expected));
}

#[test]
fn bare_discovery_uses_the_nearest_entry_and_its_common_hooks() {
    for kind in [Bare::Root, Bare::Below, Bare::Between] {
        let f = Layout::Refusal(Refusal::Bare(kind)).build();
        let dir = if kind == Bare::Between {
            f.root.join("R/a")
        } else {
            f.root.join("bare")
        };
        let hooks = dir.join("hooks");
        write(hooks.join("reference-transaction"), "bare\n");
        let control = Plain::at(&f, &f.repo);
        control.check(Probe::GitDir, Observation::Directory(dir.clone()));
        control.hooks(&hooks, "reference-transaction", Some(b"bare\n"));
        let top = f.output(&f.repo, &["rev-parse", "--show-toplevel"]);
        assert!(failed_line(&top, false).contains("work tree"));
        let shell = f.root.join("admin");
        let start = shell.join("below");
        fs::create_dir_all(&start).unwrap();
        write(shell.join("HEAD"), fs::read(dir.join("HEAD")).unwrap());
        write(shell.join("commondir"), format!("{}\n", dir.display()));
        let admin = Plain::at(&f, &start);
        admin.check(Probe::GitDir, Observation::Directory(shell));
        admin.check(Probe::CommonDir, Observation::Directory(dir.clone()));
        admin.hooks(&hooks, "reference-transaction", Some(b"bare\n"));
        let nearer = dir.join("nearer");
        f.run(&dir, &["init", "--template=", "nearer"]);
        Plain::at(&f, &nearer).check(Probe::GitDir, Observation::Directory(nearer.join(".git")));
    }
}

fn worktree_outputs(f: &Fixture, store: &Path, common: &Path) -> [Vec<u8>; 2] {
    let args = ["worktree", "list", "--porcelain", "-z"];
    let pins = GitPins::from_dirs(&f.repo, Some(&f.repo), store, common);
    let pinned = git_command_for(&pins, GitPinTrust::Namespace);
    [f.command(&f.repo), pinned].map(|cmd| {
        let out = Fixture::output_command(cmd, &args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    })
}

pub(super) fn check_stale(f: &Fixture) {
    let store = f.repo.join(".git");
    let record = format!("worktree {}", f.root.join("stale").display());
    for bytes in worktree_outputs(f, &store, &store) {
        let mut attrs = bytes.split(|&b| b == 0);
        assert!(attrs.any(|a| a == record.as_bytes()));
        assert!(attrs
            .take_while(|a| !a.is_empty())
            .any(|a| a.starts_with(b"prunable ")));
    }
}

fn worktrees(f: &Fixture, store: &Path, common: &Path, expected: &[Worktree]) {
    for bytes in worktree_outputs(f, store, common) {
        assert_eq!(WorktreeList::parse(&bytes).unwrap().0, expected);
    }
}

fn tree(path: &Path) -> Worktree {
    Worktree {
        path: path.to_path_buf(),
        bare: false,
    }
}

#[test]
fn linked_worktree_lists_keep_the_main_entry_even_when_its_top_moves() {
    for kind in [Main::Inside, Main::Separate, Main::Configured] {
        let f = Layout::Refusal(Refusal::Main(kind)).build();
        let inside = f.repo.join("inner/m");
        let (main, common) = match kind {
            Main::Inside => (inside.clone(), inside.join(".git")),
            Main::Separate => (f.root.join("store"), f.root.join("store")),
            Main::Configured => (f.root.join("R"), f.root.join("R/.git")),
        };
        let store = common.join("worktrees/linked");
        worktrees(&f, &store, &common, &[tree(&main), tree(&f.repo)]);
        let control = Plain::at(&f, &f.repo);
        control.check(Probe::Toplevel, Observation::Directory(f.repo.clone()));
        let start = if kind == Main::Configured {
            &main
        } else {
            &inside
        };
        let actual = Plain::at(&f, start);
        actual.check(Probe::Toplevel, Observation::Directory(inside.clone()));
        let base = inside.join(".githooks");
        actual.check(
            Probe::Child(&base, "post-index-change"),
            Observation::Regular {
                mode: 0o644,
                bytes: b"main\n".to_vec(),
            },
        );
        assert_eq!(
            f.run(&f.repo, &["status", "--ignored", "--porcelain"]),
            "!! inner/\n"
        );
    }
}

#[test]
fn named_common_stores_are_main_entries_and_only_the_module_has_a_worktree_there() {
    for route in [
        Route::Separate,
        Route::BareLinked,
        Route::ModuleRoute(ModuleRoute::OperatedModule),
    ] {
        let f = Layout::Route(route).build();
        let module = matches!(route, Route::ModuleRoute(_));
        let linked = route == Route::BareLinked;
        let common = if linked {
            f.root.join("bare")
        } else if module {
            f.root.join("R/.git/modules/lib")
        } else {
            f.root.join("store")
        };
        let store = if linked {
            common.join("worktrees/linked")
        } else {
            common.clone()
        };
        let mut entries = vec![Worktree {
            path: common.clone(),
            bare: linked,
        }];
        if linked {
            entries.push(tree(&f.repo));
        }
        worktrees(&f, &store, &common, &entries);
        if module {
            Plain::at(&f, &common).check(Probe::Toplevel, Observation::Directory(f.repo.clone()));
        } else {
            let out = f.output(&common, &["status"]);
            assert!(failed_line(&out, false).contains("work tree"));
        }
    }
}

#[test]
fn ignored_linked_checkout_uses_its_own_relative_hooks() {
    let f = Layout::Route(Route::Absolute { sibling: false }).build();
    f.run(&f.repo, &["worktree", "add", "build/wt"]);
    let top = f.repo.join("build/wt");
    let store = f.repo.join(".git");
    worktrees(&f, &store, &store, &[tree(&f.repo), tree(&top)]);
    assert_eq!(
        f.run(&f.repo, &["status", "--ignored", "--porcelain"]),
        "!! build/\n"
    );
    Plain::at(&f, &top).hooks(&top.join(".githooks"), "pre-commit", Some(b"tracked\n"));
}

#[test]
fn variables_override_their_own_location_and_config_only_changes_the_config_command() {
    use crate::hands::git::env::ObservedEnv;
    use std::ffi::OsStr;
    let mut f = Layout::Ordinary(Ordinary::Plain).build();
    let other = f.root.join("other");
    f.run(&f.root, &["clone", "--no-local", "R", "other"]);
    f.run(&other, &["config", "fixture.observation", "elsewhere"]);
    let dir = other.join(".git");
    let objects = dir.join("objects");
    for (name, path, probe) in [
        ("GIT_DIR", &dir, Probe::GitDir),
        ("GIT_COMMON_DIR", &dir, Probe::CommonDir),
        ("GIT_WORK_TREE", &other, Probe::Toplevel),
    ] {
        f.set(name, path);
        Plain::at(&f, &f.repo).check(probe, Observation::Directory(path.clone()));
        if name == "GIT_COMMON_DIR" {
            assert_eq!(markers(&f), [explicit("elsewhere")]);
        }
        f.env.remove(OsStr::new(name));
    }
    f.set("GIT_OBJECT_DIRECTORY", &objects);
    let path = f.run(
        &f.repo,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "objects",
        ],
    );
    assert_eq!(path, format!("{}\n", objects.display()));
    f.env.remove(OsStr::new("GIT_OBJECT_DIRECTORY"));
    f.set("GIT_ALTERNATE_OBJECT_DIRECTORIES", &objects);
    Plain::at(&f, &f.repo).check(Probe::CountObjects, Observation::Alternates(vec![objects]));
    f.env.remove(OsStr::new("GIT_ALTERNATE_OBJECT_DIRECTORIES"));
    let cfg = f.root.join("only.cfg");
    write(&cfg, "[core]\n hooksPath = different\n");
    f.set("GIT_CONFIG", cfg);
    assert_eq!(
        f.run(&f.repo, &["config", "--get", "core.hooksPath"]),
        "different\n"
    );
    Plain::at(&f, &f.repo).check(
        Probe::Hooks,
        Observation::Directory(f.repo.join(".git/hooks")),
    );
    f.set("GIT_EXEC_PATH", f.root.join("exec"));
    f.set("GIT_INDEX_FILE", f.root.join("missing"));
    let git = GitEnvironment::from(&f);
    let cmd = ObservedEnv::judge(&git.inherited)
        .unwrap()
        .command(&git.program);
    for key in ["GIT_CONFIG", "GIT_INDEX_FILE", "GIT_EXEC_PATH"] {
        assert!(!cmd.get_envs().any(|(name, _)| name == key));
    }
}

#[test]
fn an_inactive_include_leaves_special_files_alone() {
    for kind in [Special::Directory, Special::Socket, Special::Fifo] {
        let f = Layout::Route(Route::Inactive(kind)).build();
        f.run(&f.repo, &["status"]);
        let list = Plain::at(&f, &f.repo).listing(Probe::Scoped);
        assert_eq!(
            values(&list, "includeif.onbranch:inactive.path"),
            [explicit("target")]
        );
        if kind != Special::Fifo {
            f.config("include.path", "target");
            assert_eq!(f.output(&f.repo, &["status"]).status.code(), Some(128));
        }
    }
}

#[test]
fn include_expansion_errors_are_local_to_the_repository_and_condition() {
    for value in [
        Setting::IncludeUser,
        Setting::IncludeMissingHome,
        Setting::InactiveUser,
    ] {
        let f = Layout::Refusal(Refusal::Setting(value)).build();
        let path = f.repo.join(".git/config");
        let file = ["config", "--file", path.to_str().unwrap(), "--list", "-z"];
        let expected = if value == Setting::InactiveUser {
            0
        } else {
            128
        };
        for args in [ABS_GIT, &file, REPORT, &["status"]] {
            let out = f.output(&f.repo, args);
            assert_eq!(out.status.code(), Some(expected), "{args:?}");
        }
        assert_eq!(f.output(&f.root, &file).status.code(), Some(0));
    }
    let f = Layout::Refusal(Refusal::Setting(Setting::HooksUser)).build();
    for args in [
        ABS_HOOKS,
        &["status"],
        &["commit", "--allow-empty", "-m", "fixture"],
    ] {
        assert_eq!(f.output(&f.repo, args).status.code(), Some(128), "{args:?}");
    }
}

#[test]
fn format_zero_one_and_bare_enable_the_worktree_scope_only_in_the_own_file() {
    for version in ["0", "1"] {
        for setting in ["", " = true"] {
            let f = Layout::Ordinary(Ordinary::Plain).build();
            let store = f.repo.join(".git");
            let config = store.join("config");
            let other = f.root.join("other");
            fs::create_dir(&other).unwrap();
            f.config("core.repositoryFormatVersion", version);
            write(
                store.join("config.worktree"),
                format!(
                    "[core]\n worktree = {}\n{}",
                    other.display(),
                    observation("enabled")
                ),
            );
            let control = Plain::at(&f, &f.repo);
            control.check(Probe::Toplevel, Observation::Directory(f.repo.clone()));
            let original = fs::read_to_string(&config).unwrap();
            write(
                &config,
                format!("{original}\n[extensions]\n worktreeConfig{setting}\n"),
            );
            let report = control.listing(Probe::Scoped);
            assert_eq!(
                report.reported_worktree_file(),
                Some(Path::new(".git/config.worktree"))
            );
            assert_eq!(
                values(&report, "fixture.observation"),
                [explicit("enabled")]
            );
            control.check(Probe::Toplevel, Observation::Directory(other));
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Indirect {
    Include,
    Conditional,
    Global,
    Pairs,
    Parameters,
    DashC,
}

#[test]
fn indirect_worktree_values_neither_enable_the_extension_nor_move_the_top() {
    use Indirect::*;
    for via in [Include, Conditional, Global, Pairs, Parameters, DashC] {
        let mut f = Layout::Ordinary(Ordinary::Plain).build();
        let other = f.root.join("other");
        fs::create_dir(&other).unwrap();
        let store = f.repo.join(".git");
        write(store.join("config.worktree"), observation("hidden"));
        let settings = format!(
            "[core]\n worktree = {}\n[extensions]\n worktreeConfig = true\n",
            other.display()
        );
        let target = format!("core.worktree={}", other.display());
        let extension = "extensions.worktreeConfig=true";
        let mut args = Vec::new();
        match via {
            Include | Conditional => {
                write(store.join("indirect.cfg"), settings);
                let key = if via == Include {
                    "include.path"
                } else {
                    "includeIf.onbranch:main.path"
                };
                f.config(key, "indirect.cfg");
            }
            Global => write(f.root.join("home/.gitconfig"), settings),
            Pairs => {
                f.set("GIT_CONFIG_COUNT", "2");
                f.set("GIT_CONFIG_KEY_0", "core.worktree");
                f.set("GIT_CONFIG_VALUE_0", &other);
                f.set("GIT_CONFIG_KEY_1", "extensions.worktreeConfig");
                f.set("GIT_CONFIG_VALUE_1", "true");
            }
            Parameters => f.set("GIT_CONFIG_PARAMETERS", format!("'{target}' '{extension}'")),
            DashC => args.extend(["-c", target.as_str(), "-c", extension]),
        }
        let query = |tail: &[&str]| {
            let out = f.output(&f.repo, &[args.as_slice(), tail].concat());
            assert_eq!(
                out.status.code(),
                Some(0),
                "{via:?} {}",
                String::from_utf8_lossy(&out.stderr)
            );
            out.stdout
        };
        let report = ConfigListing::report(&query(REPORT)).unwrap();
        assert_eq!(
            values(&report, "core.worktree"),
            [explicit(other.to_str().unwrap())]
        );
        assert_eq!(
            values(&report, "extensions.worktreeconfig"),
            [explicit("true")]
        );
        assert_eq!(report.reported_worktree_file(), None);
        assert!(values(&report, "fixture.observation").is_empty());
        let answer = query(&["rev-parse", "--show-toplevel"]);
        assert_eq!(
            crate::hands::git::answers::directory(&answer).unwrap(),
            f.repo,
            "{via:?}"
        );
    }
}

#[test]
fn scoped_listing_orders_five_sources_including_the_linked_worktree() {
    use crate::hands::git::answers::{ConfigOrigin, ListedScope::*};
    use crate::hands::git::route::SpelledPath;
    let mut f = Layout::Ordinary(Ordinary::Linked).build();
    let system = f.root.join("system");
    let global = f.root.join("home/.gitconfig");
    let own = f.root.join("R/.git/config");
    let wt = f.root.join("R/.git/worktrees/linked/config.worktree");
    f.config("extensions.worktreeConfig", "true");
    f.config("fixture.observation", "local");
    f.run(
        &f.repo,
        &["config", "--worktree", "fixture.observation", "worktree"],
    );
    write(&system, observation("system"));
    write(&global, observation("global"));
    f.set("GIT_CONFIG_NOSYSTEM", "0");
    f.set("GIT_CONFIG_SYSTEM", &system);
    f.set("GIT_CONFIG_PARAMETERS", "'fixture.observation=command'");
    let report = Plain::at(&f, &f.repo).listing(Probe::Scoped);
    let rows = report
        .0
        .into_iter()
        .filter(|row| row.key == b"fixture.observation")
        .collect::<Vec<_>>();
    let file = |path: &Path| ConfigOrigin::File(SpelledPath::observed(path));
    let expected = [
        (System, file(&system), "system"),
        (Global, file(&global), "global"),
        (Local, file(&own), "local"),
        (Worktree, file(&wt), "worktree"),
        (Command, ConfigOrigin::CommandLine, "command"),
    ];
    assert_eq!(rows.len(), expected.len());
    for (row, (scope, origin, value)) in rows.into_iter().zip(expected) {
        assert_eq!(row.source, ConfigSource::Report(scope, origin));
        assert_eq!(row.value, explicit(value));
    }
}

#[test]
fn data_updates_deepen_shallow_history_and_materialize_the_split_index() {
    let shallow = Layout::Ordinary(Ordinary::Shallow).build();
    let file = shallow.repo.join(".git/shallow");
    let head = shallow.run(&shallow.repo, &["rev-parse", "HEAD"]);
    assert_eq!(fs::read_to_string(&file).unwrap(), head);
    shallow.run(&shallow.repo, &["fetch", "--deepen", "1"]);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        shallow.run(&shallow.repo, &["rev-parse", "HEAD^"])
    );
    assert_eq!(
        shallow.run(&shallow.repo, &["rev-list", "--count", "HEAD"]),
        "2\n"
    );
    let split = Layout::Route(Route::SplitIndex).build();
    let git = split.repo.join(".git");
    let path = split.run(&split.repo, &["rev-parse", "--shared-index-path"]);
    let path = Path::new(path.trim_end());
    let suffix = path
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .strip_prefix("sharedindex.")
        .unwrap();
    assert!(matches!(suffix.len(), 40 | 64) && suffix.bytes().all(|b| b.is_ascii_hexdigit()));
    assert!(split.repo.join(path).is_file());
    let config = git.join("config");
    let before = image(&config);
    split.config("fixture.observation", "after");
    let after = image(&config);
    assert_ne!(before.0, after.0);
    assert_ne!(before.1, after.1);
    assert!(!git.join("config.lock").try_exists().unwrap());
}

#[test]
fn host_monitor_reports_unsupported_or_creates_its_ipc_and_state() {
    use std::os::unix::fs::FileTypeExt;
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let store = f.repo.join(".git");
    let ipc = store.join("fsmonitor--daemon.ipc");
    let state = store.join("fsmonitor--daemon");
    assert!(!ipc.try_exists().unwrap() && !state.try_exists().unwrap());
    let out = f.output(&f.repo, &["fsmonitor--daemon", "start"]);
    if out.status.code() == Some(128) {
        let line = failed_line(&out, false);
        assert!(line.contains("not supported"), "{line}");
        eprintln!("{} {line}", f.run(&f.root, &["version"]).trim_end());
        return;
    }
    assert_eq!(out.status.code(), Some(0));
    let socket = fs::symlink_metadata(&ipc);
    let dir = fs::symlink_metadata(&state);
    f.run(&f.repo, &["fsmonitor--daemon", "stop"]);
    assert!(socket.unwrap().file_type().is_socket());
    assert!(dir.unwrap().is_dir());
}

#[test]
fn prefix_and_known_user_expand_while_a_bad_template_fails_only_on_creation() {
    let id = Fixture::output_command(std::process::Command::new("id"), &["-un"]);
    assert_eq!(id.status.code(), Some(0));
    let user = format!("~{}", std::str::from_utf8(&id.stdout).unwrap().trim_end());
    for base in ["%(prefix)", user.as_str()] {
        let f = Layout::Ordinary(Ordinary::Plain).build();
        let unique = f.root.file_name().unwrap().to_str().unwrap();
        let path = format!("{base}/{unique}");
        f.config("core.hooksPath", &path);
        f.config("include.path", &format!("{path}/absent"));
        f.run(&f.repo, &["status"]);
        let list = Plain::at(&f, &f.repo).listing(Probe::Scoped);
        assert_eq!(values(&list, "core.hookspath"), [explicit(&path)]);
        let expanded = f.run(
            &f.repo,
            &["config", "--type=path", "--get", "core.hooksPath"],
        );
        let actual = Path::new(expanded.strip_suffix('\n').unwrap());
        assert!(actual.is_absolute());
        assert_eq!(actual.file_name().unwrap(), unique);
        assert!(!actual.starts_with(&f.repo));
        Plain::at(&f, &f.repo).check(Probe::Hooks, Observation::Directory(actual.to_path_buf()));
    }
    let f = Layout::Ordinary(Ordinary::Plain).build();
    write(
        f.root.join("home/.gitconfig"),
        "[init]\n templateDir = ~nosuchuser9/t\n",
    );
    for args in [ABS_GIT, REPORT, &["status"]] {
        assert_eq!(f.output(&f.repo, args).status.code(), Some(0));
    }
    let init = f.output(&f.root, &["init", "dest"]);
    assert_eq!(init.status.code(), Some(128));
    assert!(String::from_utf8_lossy(&init.stderr).contains("expand"));
}

#[test]
fn effective_location_kinds_distinguish_direct_and_included_readings() {
    use std::os::unix::fs::symlink;
    use std::os::unix::net::UnixListener;
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let path = f.root.join("location");
    let file = ["config", "--file", path.to_str().unwrap(), "--list", "-z"];
    let check = |direct, global, included| {
        assert_eq!(f.output(&f.root, &file).status.code(), Some(direct));
        let status = |cwd: &Path| f.output(cwd, &["status", "--short"]).status.code();
        let mut git = f.command(&f.repo);
        git.env("GIT_CONFIG_GLOBAL", &path);
        let result = Fixture::output_command(git, &["status", "--short"]);
        assert_eq!(result.status.code(), Some(global));
        assert_eq!(status(&f.root.join("included")), Some(included));
    };
    f.run(&f.root, &["init", "--template=", "included"]);
    f.run(
        &f.root.join("included"),
        &["config", "include.path", path.to_str().unwrap()],
    );
    check(128, 0, 0);
    symlink("missing", &path).unwrap();
    check(128, 0, 0);
    fs::remove_file(&path).unwrap();
    symlink("/dev/null", &path).unwrap();
    check(0, 0, 0);
    fs::remove_file(&path).unwrap();
    write(&path, observation("location"));
    check(0, 0, 0);
    mode(&path, 0o000);
    check(128, 0, 128);
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    check(128, 128, 128);
    fs::remove_dir(&path).unwrap();
    let _listener = UnixListener::bind(&path).unwrap();
    check(128, 128, 128);
}
