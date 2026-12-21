//! Disposable layouts shared by pins, engine and namespace tests (DD15).
//! Builders specify paths before observation. No production resolver supplies
//! expected destinations, and every copy owns a separate home and store.

mod expectations;
pub mod launch;
#[cfg(test)]
pub(super) mod observe;
mod operations;
mod ordinary;
mod refused;
mod routes;

#[cfg(test)]
pub(in crate::hands::git) use routes::configure_template;

pub use expectations::{expect, BoxRefusal, Expect};
pub use launch::{LaunchLogError, LaunchStart, Launcher};
pub use operations::{operations, Operation};
pub use ordinary::{Activation, Discovery, DiscoveryStart, Hooks, Ordinary, Store};
pub use refused::{
    Bare, CommandValue, DestinationPair, Encoding, Entry, Main, Refusal, Setting, Special,
    Template, Variable,
};
pub use routes::{
    CopyTemplate, Environment, Held, Include, Intermediate, ModuleRoute, NestedKind, RelativeFile,
    Route,
};

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Layout {
    Ordinary(Ordinary),
    Route(Route),
    Refusal(Refusal),
}

/// F is canonical even where the system temporary directory has an alias.
/// R may be a linked worktree, submodule or separate checkout within F.
pub struct Fixture {
    _owner: tempfile::TempDir,
    ignored: Vec<PathBuf>,
    gitfiles: BTreeMap<PathBuf, PathBuf>,
    pub root: PathBuf,
    pub repo: PathBuf,
    pub program: PathBuf,
    pub env: BTreeMap<OsString, OsString>,
}

impl Fixture {
    fn new() -> Self {
        let owner = tempfile::tempdir().unwrap();
        let root = owner.path().canonicalize().unwrap();
        let home = root.join("home");
        fs::create_dir(&home).unwrap();
        let env = [
            ("HOME", home.into_os_string()),
            ("GIT_CONFIG_NOSYSTEM", "1".into()),
            ("GIT_AUTHOR_NAME", "Fixture".into()),
            ("GIT_AUTHOR_EMAIL", "fixture@example.invalid".into()),
            ("GIT_COMMITTER_NAME", "Fixture".into()),
            ("GIT_COMMITTER_EMAIL", "fixture@example.invalid".into()),
            ("GIT_TERMINAL_PROMPT", "0".into()),
            ("LC_ALL", "C".into()),
        ]
        .into_iter()
        .map(|(key, value)| (key.into(), value))
        .collect();
        let fixture = Self {
            _owner: owner,
            ignored: Vec::new(),
            gitfiles: BTreeMap::new(),
            repo: root.join("R"),
            program: "git".into(),
            root,
            env,
        };
        let discovery = fixture.output(&fixture.root, &["rev-parse", "--git-dir"]);
        assert_eq!(
            discovery.status.code(),
            Some(128),
            "fixture inside a repository"
        );
        fixture.init(&fixture.repo);
        fixture
    }

    pub fn command(&self, cwd: &Path) -> Command {
        use std::os::unix::process::CommandExt;

        let mut git = Command::new(&self.program);
        // Keep template and checkout copies at the planned permissions
        // without changing the concurrent test runner's mask.
        // SAFETY: the child calls only the async-signal-safe umask.
        unsafe {
            git.pre_exec(|| {
                libc::umask(0o022);
                Ok(())
            });
        }
        git.current_dir(cwd).env_clear().envs(&self.env);
        git
    }

    /// Capture into regular files so a large answer cannot fill a pipe
    /// while the parent watches the deadline.
    pub fn output(&self, cwd: &Path, args: &[&str]) -> std::process::Output {
        Self::output_command(self.command(cwd), args)
    }

    pub(in crate::hands::git) fn output_command(
        mut command: Command,
        args: &[&str],
    ) -> std::process::Output {
        use std::io::{Read, Seek};
        use std::process::Stdio;
        use std::time::{Duration, Instant};
        let mut stdout = tempfile::tempfile().unwrap();
        let mut stderr = tempfile::tempfile().unwrap();
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(stdout.try_clone().unwrap())
            .stderr(stderr.try_clone().unwrap());
        let mut child = crate::process::spawned::spawn(&mut command).unwrap();
        let until = Instant::now() + Duration::from_secs(30);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= until {
                let _ = child.kill();
                child.wait().unwrap();
                panic!(
                    "Git deadline at {:?} for {args:?}",
                    command.get_current_dir()
                );
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        let collect = |file: &mut fs::File| {
            file.rewind().unwrap();
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).unwrap();
            bytes
        };
        std::process::Output {
            status,
            stdout: collect(&mut stdout),
            stderr: collect(&mut stderr),
        }
    }

    pub fn run(&self, cwd: &Path, args: &[&str]) -> String {
        let out = self.output(cwd, args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{cwd:?} {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn git(&self, args: &[&str]) {
        self.run(&self.repo, args);
    }

    fn init(&self, dir: &Path) {
        fs::create_dir_all(dir).unwrap();
        self.run(dir, &["init", "--template=", "-b", "main"]);
        // Keep the ordinary git directory shape without installation sample
        // hooks or info/exclude: `git gc` writes its data file info/refs.
        fs::create_dir_all(dir.join(".git/info")).unwrap();
        write(dir.join("src/one"), "one\n");
        self.run(dir, &["add", "src/one"]);
        self.run(dir, &["commit", "-m", "initial"]);
    }

    fn track(&self, paths: &[&str]) {
        let mut args = vec!["add", "--"];
        args.extend(paths);
        self.git(&args);
        self.git(&["commit", "-m", "fixture"]);
    }

    pub(in crate::hands::git) fn config(&self, key: &str, value: &str) {
        self.git(&["config", "--local", key, value]);
    }

    pub(in crate::hands::git) fn set(&mut self, key: &str, value: impl AsRef<OsStr>) {
        self.env.insert(key.into(), value.as_ref().to_owned());
    }

    fn global(&self, content: &str) {
        write(self.root.join("home/.gitconfig"), content);
    }
}

fn name(path: &Path) -> &str {
    path.to_str().unwrap()
}

pub(in crate::hands::git) fn write(path: impl AsRef<Path>, data: impl AsRef<[u8]>) {
    let path = path.as_ref();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
}

fn link(target: impl AsRef<Path>, entry: impl AsRef<Path>) {
    let entry = entry.as_ref();
    fs::create_dir_all(entry.parent().unwrap()).unwrap();
    symlink(target, entry).unwrap();
}

pub(in crate::hands::git) fn observation(value: &str) -> String {
    format!("[fixture]\n\tobservation = {value}\n")
}

// CC9. The administrative records are the root, config, hooks, info,
// objects, objects/info and its absent alternates. The live repository
// pays for its own listing outside this budget. A held module also pays
// for config.worktree and the two own listings.
fn fill_admin(store: &Path, total: usize, extra: usize) {
    for name in ["hooks", "info"] {
        fs::create_dir_all(store.join(name)).unwrap();
    }
    assert!(store.join("objects/info").is_dir());
    assert!(!store.join("objects/info/alternates").try_exists().unwrap());
    for slot in 7 + extra..total {
        write(store.join(format!("info/base-{slot:03}")), b"x");
    }
}

impl Fixture {
    /// Apply to a plain checkout before the CC9 flood.
    pub fn prepare_flood(&self) {
        self.config("fixture.observation", "first");
        fill_admin(&self.repo.join(".git"), 510, 0);
    }

    pub fn flood(&self, change_config: bool) {
        let git = self.repo.join(".git");
        if change_config {
            let path = git.join("config");
            let before = fs::read_to_string(&path).unwrap();
            let after = before.replace("observation = first", "observation = other");
            assert_ne!(before, after);
            assert_eq!(before.len(), after.len());
            write(path, after);
        }
        let flood = git.join("info/flood");
        fs::create_dir(&flood).unwrap();
        for n in (0..520).rev() {
            write(flood.join(format!("entry-{n:03}")), b"x");
        }
    }
}

impl Layout {
    pub const ALL: &'static [Self] = &[
        Self::Ordinary(Ordinary::Plain),
        Self::Ordinary(Ordinary::Module),
        Self::Ordinary(Ordinary::ManyModules),
        Self::Ordinary(Ordinary::Uninitialized),
        Self::Ordinary(Ordinary::OutsideWorktree),
        Self::Ordinary(Ordinary::Linked),
        Self::Ordinary(Ordinary::LinkedModule),
        Self::Ordinary(Ordinary::Shallow),
        Self::Ordinary(Ordinary::Lfs { seeded: false }),
        Self::Ordinary(Ordinary::Lfs { seeded: true }),
        Self::Ordinary(Ordinary::Shared(Store::NewWorkdir)),
        Self::Ordinary(Ordinary::Shared(Store::Classic)),
        Self::Ordinary(Ordinary::Shared(Store::Current)),
        Self::Ordinary(Ordinary::Hooks(Hooks::ExternalLink)),
        Self::Ordinary(Ordinary::Hooks(Hooks::TrackedLink)),
        Self::Ordinary(Ordinary::Hooks(Hooks::Absolute)),
        Self::Ordinary(Ordinary::Hooks(Hooks::Relative)),
        Self::Route(Route::Held {
            module: Held::Lib,
            hook: false,
        }),
        Self::Route(Route::Held {
            module: Held::Lib,
            hook: true,
        }),
        Self::Route(Route::Held {
            module: Held::Vendor,
            hook: false,
        }),
        Self::Route(Route::Held {
            module: Held::Vendor,
            hook: true,
        }),
        Self::Route(Route::Held {
            module: Held::LinkedVendor,
            hook: false,
        }),
        Self::Route(Route::Held {
            module: Held::LinkedVendor,
            hook: true,
        }),
        Self::Route(Route::ExternalMods),
        Self::Route(Route::NestedKind(NestedKind::Nested)),
        Self::Route(Route::NestedKind(NestedKind::ExternalNested)),
        Self::Route(Route::NestedKind(NestedKind::ExternalObjects)),
        Self::Route(Route::NestedKind(NestedKind::UnderObjects)),
        Self::Route(Route::NestedKind(NestedKind::IgnoredLink)),
        Self::Route(Route::NestedKind(NestedKind::IgnoredCommon)),
        Self::Route(Route::Separate),
        Self::Route(Route::BareLinked),
        Self::Route(Route::ModuleRoute(ModuleRoute::OperatedModule)),
        Self::Route(Route::ModuleRoute(ModuleRoute::WorktreeLink)),
        Self::Route(Route::ModuleRoute(ModuleRoute::ModulesLink)),
        Self::Route(Route::InfoLink),
        Self::Route(Route::Intermediate(Intermediate::ConfiguredHooks)),
        Self::Route(Route::Intermediate(Intermediate::DefaultHooks)),
        Self::Route(Route::Intermediate(Intermediate::LinkedHooks)),
        Self::Route(Route::Intermediate(Intermediate::TemplateLink)),
        Self::Route(Route::Include(Include::TrackedInclude)),
        Self::Route(Route::Include(Include::IncludeLink)),
        Self::Route(Route::Include(Include::Conditional)),
        Self::Route(Route::Include(Include::Optional)),
        Self::Route(Route::Reference),
        Self::Route(Route::SplitIndex),
        Self::Route(Route::Environment(Environment::Global)),
        Self::Route(Route::Environment(Environment::GlobalLink)),
        Self::Route(Route::Environment(Environment::GlobalNull)),
        Self::Route(Route::Environment(Environment::Command)),
        Self::Route(Route::Environment(Environment::SystemAbsent)),
        Self::Route(Route::Environment(Environment::SystemNull)),
        Self::Route(Route::Environment(Environment::HomeTilde)),
        Self::Route(Route::Environment(Environment::Unreadable)),
        Self::Route(Route::BareTemplate),
        Self::Route(Route::EmptyTemplate),
        Self::Route(Route::CopyTemplate(CopyTemplate::Template)),
        Self::Route(Route::CopyTemplate(CopyTemplate::TemplateTree)),
        Self::Route(Route::CopyTemplate(CopyTemplate::TemplateInclude)),
        Self::Route(Route::CopyTemplate(CopyTemplate::TemplateWorktree)),
        Self::Route(Route::SparseRestored { update: false }),
        Self::Route(Route::SparseRestored { update: true }),
        Self::Route(Route::IncludedExtension),
        Self::Route(Route::Stale { sibling: false }),
        Self::Route(Route::Stale { sibling: true }),
        Self::Route(Route::Absolute { sibling: false }),
        Self::Route(Route::Absolute { sibling: true }),
        Self::Route(Route::Relative { added: false }),
        Self::Route(Route::Relative { added: true }),
        Self::Route(Route::DirectoryLinks),
        Self::Refusal(Refusal::Entry(Entry::EmptyDir)),
        Self::Refusal(Refusal::Entry(Entry::EmptyFile)),
        Self::Refusal(Refusal::Entry(Entry::Invalid)),
        Self::Refusal(Refusal::Entry(Entry::Missing)),
        Self::Refusal(Refusal::Entry(Entry::Loop)),
        Self::Refusal(Refusal::Entry(Entry::Fifo)),
        Self::Refusal(Refusal::Entry(Entry::MissingHead)),
        Self::Refusal(Refusal::Alias),
        Self::Refusal(Refusal::Bare(Bare::Root)),
        Self::Refusal(Refusal::Bare(Bare::Below)),
        Self::Refusal(Refusal::Bare(Bare::Between)),
        Self::Refusal(Refusal::Bare(Bare::Walked)),
        Self::Refusal(Refusal::Bare(Bare::Competing)),
        Self::Refusal(Refusal::WrongTop),
        Self::Refusal(Refusal::Main(Main::Inside)),
        Self::Refusal(Refusal::Main(Main::Separate)),
        Self::Refusal(Refusal::Main(Main::Configured)),
        Self::Refusal(Refusal::InnerGitfile),
        Self::Refusal(Refusal::InnerCommon),
        Self::Refusal(Refusal::WalkedLink),
        Self::Refusal(Refusal::WalkedCommon),
        Self::Refusal(Refusal::Variable(Variable::GitDir)),
        Self::Refusal(Refusal::Variable(Variable::EmptyDir)),
        Self::Refusal(Refusal::Variable(Variable::WorkTree)),
        Self::Refusal(Refusal::Variable(Variable::CommonDir)),
        Self::Refusal(Refusal::Variable(Variable::Objects)),
        Self::Refusal(Refusal::Variable(Variable::Alternates)),
        Self::Refusal(Refusal::Variable(Variable::Template)),
        Self::Refusal(Refusal::Variable(Variable::Relative)),
        Self::Refusal(Refusal::Variable(Variable::Dot)),
        Self::Refusal(Refusal::Variable(Variable::Parent)),
        Self::Refusal(Refusal::Variable(Variable::Newline)),
        Self::Refusal(Refusal::Variable(Variable::Both)),
        Self::Refusal(Refusal::Setting(Setting::IncludePrefix)),
        Self::Refusal(Refusal::Setting(Setting::IncludeUser)),
        Self::Refusal(Refusal::Setting(Setting::IncludeMissingHome)),
        Self::Refusal(Refusal::Setting(Setting::InactiveUser)),
        Self::Refusal(Refusal::Setting(Setting::HooksPrefix)),
        Self::Refusal(Refusal::Setting(Setting::HooksUser)),
        Self::Refusal(Refusal::Setting(Setting::HooksOptional)),
        Self::Refusal(Refusal::Setting(Setting::HooksEmpty { effective: true })),
        Self::Refusal(Refusal::Setting(Setting::HooksEmpty { effective: false })),
        Self::Refusal(Refusal::Setting(Setting::RelativeTemplate)),
        Self::Refusal(Refusal::Setting(Setting::OptionalTemplate)),
        Self::Refusal(Refusal::Setting(Setting::GlobalRelativeHooks)),
        Self::Refusal(Refusal::Setting(Setting::HeldRelativeHooks)),
        Self::Refusal(Refusal::Template(Template::Hooks)),
        Self::Refusal(Refusal::Template(Template::Include)),
        Self::Refusal(Refusal::Template(Template::Worktree)),
        Self::Refusal(Refusal::Template(Template::HooksLink)),
        Self::Refusal(Refusal::Template(Template::FileLink)),
        Self::Refusal(Refusal::Template(Template::ObjectsLink)),
        Self::Refusal(Refusal::Template(Template::Common)),
        Self::Refusal(Refusal::Template(Template::Alternates)),
        Self::Refusal(Refusal::Template(Template::Modules)),
        Self::Refusal(Refusal::Template(Template::Worktrees)),
        Self::Refusal(Refusal::Command(
            Encoding::Pairs,
            CommandValue::OptionalHooks,
        )),
        Self::Refusal(Refusal::Command(
            Encoding::Pairs,
            CommandValue::RelativeInclude { active: true },
        )),
        Self::Refusal(Refusal::Command(
            Encoding::Pairs,
            CommandValue::RelativeInclude { active: false },
        )),
        Self::Refusal(Refusal::Command(
            Encoding::Parameters,
            CommandValue::OptionalHooks,
        )),
        Self::Refusal(Refusal::Command(
            Encoding::Parameters,
            CommandValue::RelativeInclude { active: true },
        )),
        Self::Refusal(Refusal::Command(
            Encoding::Parameters,
            CommandValue::RelativeInclude { active: false },
        )),
        Self::Refusal(Refusal::FileInclude {
            active: true,
            bare: true,
        }),
        Self::Refusal(Refusal::FileInclude {
            active: true,
            bare: false,
        }),
        Self::Refusal(Refusal::FileInclude {
            active: false,
            bare: true,
        }),
        Self::Refusal(Refusal::FileInclude {
            active: false,
            bare: false,
        }),
        Self::Refusal(Refusal::Special(Special::Directory)),
        Self::Refusal(Refusal::Special(Special::Socket)),
        Self::Refusal(Refusal::Special(Special::Fifo)),
        Self::Refusal(Refusal::TruncatedIndex),
        Self::Refusal(Refusal::UnknownExtension),
        Self::Refusal(Refusal::MissingGit),
        Self::Refusal(Refusal::FifoIndex),
        Self::Refusal(Refusal::ModuleBudget),
        Self::Refusal(Refusal::Sparse { held: true }),
        Self::Refusal(Refusal::Sparse { held: false }),
        Self::Refusal(Refusal::NestedExtension),
        Self::Refusal(Refusal::Masked { linked: true }),
        Self::Refusal(Refusal::Masked { linked: false }),
        Self::Route(Route::RelativeFile(RelativeFile::Gitfile)),
        Self::Route(Route::RelativeFile(RelativeFile::Common)),
        Self::Route(Route::RelativeFile(RelativeFile::Alternates)),
        Self::Route(Route::RelativeFile(RelativeFile::Config)),
        Self::Route(Route::Registered { sibling: true }),
        Self::Route(Route::Registered { sibling: false }),
        Self::Route(Route::Converging { overflow: false }),
        Self::Route(Route::Converging { overflow: true }),
        Self::Route(Route::ConvergingLate { overflow: false }),
        Self::Route(Route::ConvergingLate { overflow: true }),
        Self::Route(Route::Inactive(Special::Socket)),
        Self::Route(Route::Inactive(Special::Fifo)),
        Self::Route(Route::Inactive(Special::Directory)),
        Self::Route(Route::AbsentInclude),
        Self::Route(Route::DanglingGlobal),
        Self::Route(Route::IncludeLoop),
        Self::Route(Route::SharedOrdering),
        Self::Route(Route::HooksSubdir),
        Self::Route(Route::HooksGenerated),
        Self::Route(Route::FsMonitor),
        Self::Route(Route::Component { common: false }),
        Self::Route(Route::Component { common: true }),
        Self::Route(Route::NestedClone),
        Self::Route(Route::ModuleEmptyTemplate),
        Self::Route(Route::PrimaryStoreLink),
        Self::Route(Route::MissingGlobal),
        Self::Route(Route::InsideHooks),
        Self::Route(Route::Ipc(Special::Socket)),
        Self::Route(Route::Ipc(Special::Fifo)),
    ];

    pub fn build(self) -> Fixture {
        let mut f = Fixture::new();
        match self {
            Self::Ordinary(case) => ordinary::build(&mut f, case),
            Self::Route(case) => routes::build(&mut f, case),
            Self::Refusal(case) => refused::build(&mut f, case),
        }
        f
    }
}

#[test]
fn supported_layouts_are_git_checkouts() {
    let mut cases = std::collections::HashSet::new();
    for &layout in Layout::ALL {
        eprintln!("{layout:?}");
        assert!(cases.insert(layout), "duplicate fixture {layout:?}");
        let fixture = layout.build();
        if layout == Layout::Refusal(Refusal::MissingGit) {
            let error =
                crate::process::spawned::output(fixture.command(&fixture.repo).arg("version"))
                    .unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
        } else if !matches!(layout, Layout::Refusal(_)) {
            fixture.git(&["status"]);
            for start in DiscoveryStart::plan(&fixture) {
                let answer = fixture.output(&start.spelling, &["rev-parse", "--absolute-git-dir"]);
                match start.expected {
                    Discovery::Repository { ref git, .. } => {
                        assert_eq!(answer.status.code(), Some(0), "{start:?}");
                        assert_eq!(
                            answer.stdout,
                            format!("{}\n", git.display()).as_bytes(),
                            "{:?}",
                            start.spelling
                        );
                    }
                    Discovery::Outside { .. } => {
                        assert_eq!(answer.status.code(), Some(128));
                        assert!(answer.stdout.is_empty());
                    }
                }
            }
        }
    }
}

#[test]
fn budget_inputs_count_real_entries_and_declared_missing_locations() {
    let plain = Layout::Ordinary(Ordinary::Plain).build();
    plain.prepare_flood();
    let info = plain.repo.join(".git/info");
    assert_eq!(info.read_dir().unwrap().count(), 503);
    assert!(!info.join("flood").try_exists().unwrap());
    plain.flood(true);
    assert_eq!(info.join("flood").read_dir().unwrap().count(), 520);
    assert_eq!(
        plain.run(&plain.repo, &["config", "fixture.observation"]),
        "other\n"
    );
    for overflow in [false, true] {
        let f = Layout::Route(Route::Converging { overflow }).build();
        let store = f.repo.join(".git/modules/lib");
        assert_eq!(store.join("info").read_dir().unwrap().count(), 501);
        assert!(store.join("config.worktree").is_file());
        let global = fs::read_to_string(f.root.join("home/.gitconfig")).unwrap();
        let missing: std::collections::BTreeSet<_> = global
            .lines()
            .filter_map(|row| row.strip_prefix(" path = missing-"))
            .collect();
        assert_eq!(
            f.root.components().count() + 6 + missing.len(),
            if overflow { 509 } else { 508 }
        );
        let file = f.root.join("z/a.cfg");
        assert!(global
            .lines()
            .any(|line| line == format!(" path = {}", file.display())));
        assert_eq!(
            f.run(
                &f.repo,
                &[
                    "config",
                    "--file",
                    name(&store.join("config")),
                    "--includes",
                    "init.templateDir"
                ]
            )
            .trim_end(),
            name(&f.root.join("tpl"))
        );
    }
}

/// A single copy, revision, instrument and phase own each plan. Callers
/// supply their typed context and operation. The position in the frozen
/// list is the occurrence, including when a question repeats verbatim.
/// Use OsString because Path equality can conceal a changed spelling.
#[derive(Debug, PartialEq, Eq)]
pub struct ObservationKey<C, Q> {
    pub context: C,
    pub layout: Layout,
    pub start: OsString,
    pub question: Q,
}

pub struct ObservationPlan<C, Q> {
    expected: std::vec::IntoIter<ObservationKey<C, Q>>,
    occurrence: usize,
}

impl<C: std::fmt::Debug + Eq, Q: std::fmt::Debug + Eq> ObservationPlan<C, Q> {
    pub fn freeze(keys: Vec<ObservationKey<C, Q>>) -> Self {
        assert!(!keys.is_empty());
        for key in &keys {
            assert!(Path::new(&key.start).is_absolute(), "{key:?}");
        }
        Self {
            expected: keys.into_iter(),
            occurrence: 0,
        }
    }

    pub fn observe(&mut self, actual: ObservationKey<C, Q>) {
        self.occurrence += 1;
        assert_eq!(
            self.expected.next(),
            Some(actual),
            "observation {}",
            self.occurrence
        );
    }

    pub fn finish(mut self) {
        assert_eq!(
            self.expected.next(),
            None,
            "after observation {}",
            self.occurrence
        );
    }
}

/// DD27 scenario 5. Decide from directory entry bytes first. In
/// particular two names of the same inode are two occupied entries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Occupancy {
    Absent,
    Occupied,
    Alias,
}

impl Fixture {
    /// The caller plans the three creation kinds per absent spelling.
    /// This read-only control never follows a discovery entry itself.
    pub fn discovery_names(&self, parent: &Path) -> [Occupancy; 2] {
        use std::os::unix::fs::MetadataExt;

        assert!(parent.starts_with(&self.root));
        assert_eq!(
            parent.canonicalize().unwrap().as_os_str(),
            parent.as_os_str()
        );
        let names = [".git", ".GIT"];
        let entries = parent
            .read_dir()
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect::<Vec<_>>();
        let lookup = names.map(|name| match parent.join(name).symlink_metadata() {
            Ok(meta) => Some((meta.dev(), meta.ino())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => panic!("lookup at {parent:?}/{name}: {e}"),
        });
        let exact = names.map(|name| entries.iter().any(|entry| entry == name));
        [0, 1].map(|i| match (exact[i], lookup[i]) {
            (true, Some(_)) => Occupancy::Occupied,
            (false, None) => Occupancy::Absent,
            (false, Some(id)) => {
                let other = 1 - i;
                assert!(exact[other], "unaccounted alias at {parent:?}");
                assert_eq!(lookup[other], Some(id));
                Occupancy::Alias
            }
            (true, None) => panic!("missing listed entry at {parent:?}"),
        })
    }
}

#[test]
fn discovery_names_distinguish_absence_aliases_and_existing_entries() {
    use Occupancy::*;
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let child = f.repo.join("src");
    assert_eq!(f.discovery_names(&child), [Absent, Absent]);

    // Establish the volume's rule independently with a third spelling.
    let git = f.repo.join(".git");
    let folding = f.repo.join(".Git").try_exists().unwrap();
    let second = if folding { Alias } else { Absent };
    assert_eq!(f.discovery_names(&f.repo), [Occupied, second]);
    link("missing", child.join(".git"));
    assert_eq!(f.discovery_names(&child), [Occupied, second]);
    assert!(git.is_dir());

    if !folding {
        fs::remove_file(child.join(".git")).unwrap();
        write(child.join(".git"), "one");
        fs::hard_link(child.join(".git"), child.join(".GIT")).unwrap();
        assert_eq!(f.discovery_names(&child), [Occupied, Occupied]);
    }
}

#[test]
fn discovery_plan_keeps_tracked_parents_links_and_the_negative_start() {
    let f = Layout::Route(Route::DirectoryLinks).build();
    let starts = DiscoveryStart::plan(&f);
    let paths = starts
        .iter()
        .map(|s| name(s.spelling.strip_prefix(&f.repo).unwrap()))
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        [
            "",
            "alias",
            "lib",
            "lib/d1",
            "lib/src",
            "outside",
            "src",
            "untracked"
        ]
    );
    let external = Layout::Route(Route::ExternalMods).build();
    let expected = vec![
        DiscoveryStart {
            spelling: external.repo.join("lib"),
            expected: Discovery::Repository {
                top: external.repo.join("lib"),
                git: external.root.join("old/lib"),
            },
        },
        DiscoveryStart {
            spelling: external.repo.join("mods"),
            expected: Discovery::Outside {
                target: external.root.join("old"),
            },
        },
    ];
    let starts = DiscoveryStart::plan(&external);
    for start in expected {
        assert!(starts.contains(&start), "{start:?} missing in {starts:?}");
    }
}

#[test]
fn expectations_cover_refusal_kinds_and_the_named_layouts() {
    use super::refusal::{ArmRefusalKind, Decision0164Kind, RefusalKind};
    use crate::hands::HandsBoundary::{Container, Namespace};
    let mut kinds = std::collections::BTreeSet::new();
    for &layout in Layout::ALL {
        for boundary in [Container, Namespace] {
            if let Expect::RefusedAtArm(RefusalKind::Numbered(kind)) = expect(layout, boundary) {
                kinds.insert(kind.number());
            }
        }
    }
    let expected: std::collections::BTreeSet<u8> = ArmRefusalKind::ALL
        .into_iter()
        .map(ArmRefusalKind::number)
        .filter(|number| *number != 9)
        .collect();
    assert_eq!(kinds, expected, "every refusal kind but 9 has a layout");

    let namespace = |layout| expect(layout, Namespace);
    for (layout, expected) in [
        (
            Layout::Ordinary(Ordinary::Shared(Store::NewWorkdir)),
            Expect::BoxRefused(BoxRefusal::LeafIsSymlink),
        ),
        (
            Layout::Ordinary(Ordinary::Shared(Store::Classic)),
            Expect::BoxRefused(BoxRefusal::LeafIsSymlink),
        ),
        (
            Layout::Ordinary(Ordinary::Shared(Store::Current)),
            Expect::BoxRefused(BoxRefusal::StoreNotShown),
        ),
        (
            Layout::Route(Route::InfoLink),
            Expect::BoxRefused(BoxRefusal::LeafIsSymlink),
        ),
        (
            Layout::Route(Route::RelativeFile(RelativeFile::Common)),
            Expect::BoxRefused(BoxRefusal::LeafIsSymlink),
        ),
        (
            Layout::Route(Route::Reference),
            Expect::BoxRefused(BoxRefusal::AlternateNotShown),
        ),
        (
            Layout::Route(Route::RelativeFile(RelativeFile::Alternates)),
            Expect::BoxRefused(BoxRefusal::AlternateNotShown),
        ),
        (
            Layout::Route(Route::PrimaryStoreLink),
            Expect::BoxRefused(BoxRefusal::StoreNotShown),
        ),
        (
            Layout::Route(Route::SparseRestored { update: false }),
            Expect::Arms,
        ),
        (
            Layout::Route(Route::SparseRestored { update: true }),
            Expect::Arms,
        ),
        (
            Layout::Route(Route::CopyTemplate(CopyTemplate::Template)),
            Expect::Arms,
        ),
        (
            Layout::Route(Route::CopyTemplate(CopyTemplate::TemplateTree)),
            Expect::Arms,
        ),
        (
            Layout::Route(Route::CopyTemplate(CopyTemplate::TemplateInclude)),
            Expect::Arms,
        ),
        (
            Layout::Route(Route::CopyTemplate(CopyTemplate::TemplateWorktree)),
            Expect::Arms,
        ),
        (
            Layout::Refusal(Refusal::Sparse { held: false }),
            Expect::RefusedAtArm(RefusalKind::Decision0164(
                Decision0164Kind::WorktreeConfigEnabled,
            )),
        ),
        (
            Layout::Refusal(Refusal::Masked { linked: true }),
            Expect::RefusedAtArm(RefusalKind::Decision0164(
                Decision0164Kind::WorktreeConfigEnabled,
            )),
        ),
        (
            Layout::Refusal(Refusal::NestedExtension),
            Expect::RefusedAtArm(RefusalKind::Decision0164(
                Decision0164Kind::WorktreeConfigEnabled,
            )),
        ),
        (
            Layout::Refusal(Refusal::ModuleBudget),
            Expect::RefusedAtArm(RefusalKind::Numbered(ArmRefusalKind::Refusal11)),
        ),
        (
            Layout::Route(Route::Converging { overflow: false }),
            Expect::Arms,
        ),
        (
            Layout::Route(Route::Converging { overflow: true }),
            Expect::RefusedAtArm(RefusalKind::Numbered(ArmRefusalKind::Refusal11)),
        ),
        (Layout::Route(Route::IncludedExtension), Expect::Arms),
        (
            Layout::Route(Route::NestedKind(NestedKind::ExternalObjects)),
            Expect::Arms,
        ),
    ] {
        assert_eq!(namespace(layout), expected, "{layout:?}");
    }

    // Q110, Q111 and Q114 route expectations.
    for (layout, boundary, expected) in [
        (
            Layout::Route(Route::Held {
                module: Held::Lib,
                hook: false,
            }),
            Namespace,
            Expect::Arms,
        ),
        (
            Layout::Route(Route::Held {
                module: Held::Lib,
                hook: true,
            }),
            Namespace,
            Expect::Arms,
        ),
        (
            Layout::Route(Route::Intermediate(Intermediate::LinkedHooks)),
            Container,
            Expect::Arms,
        ),
        (
            Layout::Route(Route::Intermediate(Intermediate::LinkedHooks)),
            Namespace,
            Expect::Arms,
        ),
        (
            Layout::Route(Route::Include(Include::TrackedInclude)),
            Namespace,
            Expect::Arms,
        ),
        (
            Layout::Refusal(Refusal::Setting(Setting::GlobalRelativeHooks)),
            Namespace,
            Expect::RefusedAtArm(RefusalKind::Numbered(ArmRefusalKind::Refusal8)),
        ),
        (
            Layout::Refusal(Refusal::Setting(Setting::HeldRelativeHooks)),
            Namespace,
            Expect::RefusedAtArm(RefusalKind::Numbered(ArmRefusalKind::Refusal8)),
        ),
        (
            Layout::Refusal(Refusal::Setting(Setting::RelativeTemplate)),
            Namespace,
            Expect::RefusedAtArm(RefusalKind::Numbered(ArmRefusalKind::Refusal8)),
        ),
        (
            Layout::Refusal(Refusal::Template(Template::Worktree)),
            Namespace,
            Expect::RefusedAtArm(RefusalKind::Numbered(ArmRefusalKind::Refusal8)),
        ),
        (
            Layout::Refusal(Refusal::Command(
                Encoding::Pairs,
                CommandValue::RelativeInclude { active: true },
            )),
            Namespace,
            Expect::RefusedAtArm(RefusalKind::Numbered(ArmRefusalKind::Refusal10)),
        ),
        (
            Layout::Refusal(Refusal::Command(
                Encoding::Pairs,
                CommandValue::RelativeInclude { active: false },
            )),
            Namespace,
            Expect::RefusedAtArm(RefusalKind::Numbered(ArmRefusalKind::Refusal8)),
        ),
        (
            Layout::Refusal(Refusal::Setting(Setting::HooksEmpty { effective: true })),
            Namespace,
            Expect::RefusedAtArm(RefusalKind::Numbered(ArmRefusalKind::Refusal10)),
        ),
        (
            Layout::Refusal(Refusal::Setting(Setting::HooksEmpty { effective: false })),
            Namespace,
            Expect::RefusedAtArm(RefusalKind::Numbered(ArmRefusalKind::Refusal8)),
        ),
        (
            Layout::Refusal(Refusal::FileInclude {
                active: true,
                bare: true,
            }),
            Namespace,
            Expect::RefusedAtArm(RefusalKind::Numbered(ArmRefusalKind::Refusal10)),
        ),
        (
            Layout::Refusal(Refusal::FileInclude {
                active: false,
                bare: true,
            }),
            Namespace,
            Expect::RefusedAtArm(RefusalKind::Numbered(ArmRefusalKind::Refusal8)),
        ),
    ] {
        assert_eq!(expect(layout, boundary), expected, "{layout:?}");
    }
}

#[test]
fn every_arms_layout_has_applicable_operations_and_others_have_none() {
    use crate::hands::HandsBoundary::{Container, Namespace};
    for &layout in Layout::ALL {
        for boundary in [Container, Namespace] {
            let expected = matches!(expect(layout, boundary), Expect::Arms);
            let ops = operations(layout, boundary);
            assert_eq!(
                !ops.is_empty(),
                expected,
                "{layout:?} {boundary:?}: {ops:?}"
            );
            for op in ops {
                assert!(op.applies(boundary), "{layout:?} {boundary:?}: {op:?}");
            }
        }
    }
}
