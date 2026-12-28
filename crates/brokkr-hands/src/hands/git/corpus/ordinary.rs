use super::{link, name, observation, write, Fixture};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Hooks {
    ExternalLink,
    TrackedLink,
    Absolute,
    Relative,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Store {
    NewWorkdir,
    Classic,
    Current,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Ordinary {
    Plain,
    Module,
    ManyModules,
    Uninitialized,
    OutsideWorktree,
    Linked,
    LinkedModule,
    Shared(Store),
    Hooks(Hooks),
    Shallow,
    Lfs { seeded: bool },
}

pub(super) fn build(f: &mut Fixture, case: Ordinary) {
    match case {
        Ordinary::Plain => (),
        Ordinary::Module => module(f, "lib"),
        Ordinary::ManyModules => many(f),
        Ordinary::Uninitialized => fresh_clone(f),
        Ordinary::OutsideWorktree => sibling(f, "sibling"),
        Ordinary::Linked => linked(f),
        Ordinary::LinkedModule => {
            module(f, "lib");
            linked(f);
            update(f);
        }
        Ordinary::Shared(store) => shared(f, store),
        Ordinary::Hooks(kind) => hooks(f, kind),
        Ordinary::Shallow => {
            f.git(&["commit", "--allow-empty", "-m", "next"]);
            let url = format!("file://{}", f.repo.display());
            f.run(&f.root, &["clone", "--depth=1", &url, "shallow"]);
            f.repo = f.root.join("shallow");
            assert!(f.repo.join(".git/shallow").is_file());
        }
        Ordinary::Lfs { seeded } => lfs(f, seeded),
    }
}

pub(super) fn sibling(f: &Fixture, branch: &str) {
    f.git(&["worktree", "add", "-b", branch, name(&f.root.join(branch))]);
}

pub(super) fn linked(f: &mut Fixture) {
    sibling(f, "linked");
    let admin = f.repo.join(".git/worktrees/linked");
    f.gitfiles.insert(f.root.join("linked"), admin);
    f.repo = f.root.join("linked");
}

pub(super) fn update(f: &Fixture) {
    f.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "update",
        "--init",
        "--recursive",
    ]);
}

fn add(f: &Fixture, source: &Path, path: &str) {
    f.git(&[
        "-c",
        "protocol.file.allow=always",
        "submodule",
        "add",
        name(source),
        path,
    ]);
}

pub(super) fn module(f: &Fixture, path: &str) {
    let source = f.root.join("source");
    if !source.is_dir() {
        f.init(&source);
        write(source.join("d1/a"), "a\n");
        write(source.join(".gitignore"), "build/\n");
        f.run(&source, &["add", "d1", ".gitignore"]);
        f.run(&source, &["commit", "-m", "module"]);
    }
    add(f, &source, path);
    f.git(&["commit", "-m", "add module"]);
}

pub(super) fn deinit(f: &Fixture, path: &str) {
    f.git(&["submodule", "deinit", "-f", "--", path]);
    let store = f.repo.join(".git/modules").join(path);
    assert!(store.join("HEAD").symlink_metadata().unwrap().is_file());
    assert!(!f.repo.join(path).join(".git").try_exists().unwrap());
}

pub(super) fn fresh_clone(f: &mut Fixture) {
    module(f, "lib");
    f.run(
        &f.root,
        &["clone", "--no-recurse-submodules", name(&f.repo), "fresh"],
    );
    f.repo = f.root.join("fresh");
    assert!(!f.repo.join(".git/modules/lib").try_exists().unwrap());
}

fn many(f: &Fixture) {
    module(f, "lib");
    let source = f.root.join("source");
    let parent = f.root.join("parent");
    f.init(&parent);
    f.run(
        &parent,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            name(&source),
            "child",
        ],
    );
    f.run(&parent, &["commit", "-m", "child"]);
    for i in 1..=20 {
        add(f, &source, &format!("module{i}"));
    }
    add(f, &source, "vendor/lib");
    add(f, &parent, "parent");
    add(f, &source, "held");
    f.git(&["commit", "-m", "many modules"]);
    update(f);
    deinit(f, "held");
    f.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        "160000",
        f.run(&source, &["rev-parse", "HEAD"]).trim(),
        "pending",
    ]);
    f.git(&[
        "config",
        "-f",
        ".gitmodules",
        "submodule.pending.path",
        "pending",
    ]);
    f.git(&[
        "config",
        "-f",
        ".gitmodules",
        "submodule.pending.url",
        name(&source),
    ]);
    f.track(&[".gitmodules"]);
    assert!(!f.repo.join(".git/modules/pending").exists());
    assert!(f.repo.join("parent/child/.git").is_file());
}

fn hooks(f: &Fixture, kind: Hooks) {
    let external = f.root.join("hooks");
    fs::create_dir(&external).unwrap();
    write(f.repo.join(".githooks/pre-commit"), "tracked\n");
    f.track(&[".githooks"]);
    let entry = f.repo.join(".git/hooks");
    match kind {
        Hooks::ExternalLink => link(external, entry),
        Hooks::TrackedLink => link("../.githooks", entry),
        Hooks::Absolute => f.config("core.hooksPath", name(&external)),
        Hooks::Relative => f.config("core.hooksPath", ".githooks"),
    }
}

fn lfs(f: &Fixture, seeded: bool) {
    write(
        f.repo.join(".gitattributes"),
        "*.payload filter=lfs diff=lfs merge=lfs -text\n",
    );
    f.track(&[".gitattributes"]);
    if seeded {
        use sha2::{Digest, Sha256};
        let bytes = b"already present\n";
        let hash = hex::encode(Sha256::digest(bytes));
        write(
            f.repo
                .join(".git/lfs/objects")
                .join(&hash[..2])
                .join(&hash[2..4])
                .join(hash),
            bytes,
        );
    }
    f.config("lfs.repositoryformatversion", "0");
    maybe_update_lfs(f, "git-lfs", seeded);
    f.global("[filter \"lfs\"]\n clean = git-lfs clean -- %f\n smudge = git-lfs smudge -- %f\n process = git-lfs filter-process\n required = true\n");
    assert_eq!(f.repo.join(".git/lfs").exists(), seeded);
}

fn maybe_update_lfs(f: &Fixture, program: &str, seeded: bool) {
    if std::process::Command::new(program)
        .arg("version")
        .output()
        .is_ok_and(|out| out.status.success())
    {
        let status = std::process::Command::new(program)
            .arg("update")
            .current_dir(&f.repo)
            .env("HOME", f.root.join("home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(status.success(), "git-lfs update failed");
        use std::os::unix::fs::PermissionsExt;
        for hook in ["pre-push", "post-checkout", "post-commit", "post-merge"] {
            let _ = fs::set_permissions(
                f.repo.join(".git/hooks").join(hook),
                fs::Permissions::from_mode(0o644),
            );
        }
        if !seeded {
            let _ = fs::remove_dir_all(f.repo.join(".git/lfs"));
        }
    }
}

#[cfg(test)]
mod lfs_tests {
    use super::*;
    use crate::hands::git::corpus::Layout;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn maybe_update_lfs_covers_missing_and_seeded_branches() {
        let f = Layout::Ordinary(Ordinary::Plain).build();
        maybe_update_lfs(&f, "/nonexistent-git-lfs-1088", true);

        let mock = f.root.join("mock-git-lfs");
        fs::write(
            &mock,
            "#!/bin/sh\nif [ \"$1\" = update ]; then mkdir -p .git/lfs; fi\nexit 0\n",
        )
        .unwrap();
        fs::set_permissions(&mock, fs::Permissions::from_mode(0o755)).unwrap();
        let mock_str = mock.to_string_lossy().into_owned();

        maybe_update_lfs(&f, &mock_str, false);
        assert!(!f.repo.join(".git/lfs").exists());

        maybe_update_lfs(&f, &mock_str, true);
        assert!(f.repo.join(".git/lfs").exists());
    }
}

/// Commit incompressible data before adding the loose objects. A tiny store
/// would also pass a walker which mistakenly descended into the data.
fn large_store(f: &Fixture) {
    use sha2::{Digest, Sha256};
    let mut payload = Vec::new();
    for i in 0..34000_u32 {
        payload.extend(Sha256::digest(i.to_le_bytes()));
    }
    write(f.repo.join("payload"), payload);
    f.track(&["payload"]);
    f.git(&["repack", "-ad"]);
    let pack = f.repo.join(".git/objects/pack");
    assert!(fs::read_dir(pack)
        .unwrap()
        .flatten()
        .any(|e| e.path().extension() == Some("pack".as_ref())
            && e.metadata().unwrap().len() > 1024 * 1024));
    let mut names = vec!["hash-object".to_owned(), "-w".to_owned()];
    for i in 0..600 {
        let path = f.root.join(format!("loose/{i}"));
        write(&path, format!("loose {i}"));
        names.push(name(&path).to_owned());
    }
    f.git(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let counts = f.run(&f.repo, &["count-objects", "-v"]);
    let count = counts
        .lines()
        .next()
        .unwrap()
        .strip_prefix("count: ")
        .unwrap();
    assert!(count.parse::<usize>().unwrap() >= 600);
}

pub(super) fn reference(f: &mut Fixture) {
    f.run(&f.root, &["clone", "--mirror", "R", "mirror"]);
    f.run(&f.root, &["clone", "--reference", "mirror", "R", "wd"]);
    f.repo = f.root.join("wd");
    let alternates = f.repo.join(".git/objects/info/alternates");
    assert_eq!(
        fs::read_to_string(alternates).unwrap().trim(),
        name(&f.root.join("mirror/objects"))
    );
}

fn shared(f: &mut Fixture, store: Store) {
    reference(f);
    large_store(f);
    let dot = f.repo.join(".git");
    let original = match store {
        Store::NewWorkdir => f.root.join("orig/.git"),
        Store::Classic | Store::Current => f.root.join(".repo/projects/project.git"),
    };
    fs::create_dir_all(original.parent().unwrap()).unwrap();
    fs::rename(&dot, &original).unwrap();
    if store != Store::NewWorkdir {
        let data = f.root.join(".repo/project-objects/project.git/objects");
        fs::create_dir_all(data.parent().unwrap()).unwrap();
        fs::rename(original.join("objects"), &data).unwrap();
        link(data, original.join("objects"));
    }
    if store == Store::Current {
        link(original, dot);
        return;
    }
    for entry in ["HEAD", "index"] {
        write(dot.join(entry), fs::read(original.join(entry)).unwrap());
    }
    for entry in ["objects", "refs", "packed-refs", "config", "hooks", "info"] {
        link(original.join(entry), dot.join(entry));
    }
    let rest: &[&str] = match store {
        Store::NewWorkdir => &["logs/refs", "remotes", "rr-cache"],
        Store::Classic | Store::Current => &["logs", "shallow"],
    };
    for entry in rest {
        link(original.join(entry), dot.join(entry));
    }
    if store == Store::NewWorkdir {
        write(f.repo.join("tools/x.cfg"), observation("workdir"));
        write(f.root.join("orig/tools/x.cfg"), observation("original"));
        f.config("include.path", "../tools/x.cfg");
        assert!(dot.join("config").is_symlink());
    }
}

/// Q110. The moved gitlink retains its store. The added gitlink must
/// fetch the declared entry from a new repository.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Activation {
    MoveGlobal,
    MoveOwn,
    Add,
}

impl Activation {
    pub fn layout(self) -> super::Layout {
        use super::{Layout, Refusal, Setting};
        Layout::Refusal(Refusal::Setting(match self {
            Self::MoveGlobal | Self::Add => Setting::GlobalRelativeHooks,
            Self::MoveOwn => Setting::HeldRelativeHooks,
        }))
    }

    fn destination(self) -> &'static str {
        match self {
            Self::MoveGlobal | Self::MoveOwn => "lib2",
            Self::Add => "x",
        }
    }

    fn hooks(self) -> &'static str {
        match self {
            Self::MoveGlobal | Self::Add => ".githooks",
            Self::MoveOwn => ".mh",
        }
    }

    pub fn prepare(self) -> Fixture {
        let f = self.layout().build();
        assert!(!f.repo.join(self.destination()).try_exists().unwrap());
        let store = f.repo.join(".git/modules/lib");
        assert!(store.join("config").is_file());
        assert_eq!(
            f.output(
                &f.repo,
                &[
                    "config",
                    "--file",
                    name(&store.join("config")),
                    "--get",
                    "core.worktree"
                ]
            )
            .status
            .code(),
            Some(1)
        );
        let config = match self {
            Self::MoveOwn => store.join("config"),
            Self::MoveGlobal | Self::Add => f.root.join("home/.gitconfig"),
        };
        assert_eq!(
            f.run(
                &f.repo,
                &["config", "--file", name(&config), "core.hooksPath"]
            )
            .trim_end(),
            self.hooks()
        );
        if self == Self::Add {
            write(f.repo.join(".gitignore"), "build/\n");
            f.track(&[".gitignore"]);
            assert!(!f.repo.join(".git/modules/x").try_exists().unwrap());
        }
        f
    }

    pub fn edit(self, f: &Fixture) {
        match self {
            Self::MoveGlobal | Self::MoveOwn => {
                f.git(&["mv", "lib", "lib2"]);
                let child = Path::new(self.hooks()).join("post-checkout");
                write(f.repo.join("lib2").join(&child), "moved\n");
                write(f.repo.join("lib").join(child), "original\n");
            }
            Self::Add => {
                let source = f.repo.join("build/source");
                f.init(&source);
                write(source.join(".githooks/post-checkout"), "fetched\n");
                f.run(&source, &["add", ".githooks"]);
                f.run(&source, &["commit", "-m", "inert entry"]);
                let oid = f.run(&source, &["rev-parse", "HEAD"]);
                f.git(&["config", "--file", ".gitmodules", "submodule.x.path", "x"]);
                f.git(&[
                    "config",
                    "--file",
                    ".gitmodules",
                    "submodule.x.url",
                    name(&source),
                ]);
                f.git(&["add", ".gitmodules"]);
                f.git(&[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    "160000",
                    oid.trim_end(),
                    "x",
                ]);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Selection {
    Git,
    Common,
    Top,
    Hooks,
    HooksSetting,
    Child(&'static str),
}

/// The context identifies the comparison run. This instrument is plain
/// Git on the independent copy after the gitlink edit.
pub struct ActivationControl<C> {
    case: Activation,
    context: C,
    fixture: Fixture,
    plan: super::ObservationPlan<(C, Activation), Selection>,
}

impl Activation {
    pub fn control<C: Copy + Eq + std::fmt::Debug>(self, context: C) -> ActivationControl<C> {
        use Selection::*;
        let fixture = self.prepare();
        let top = fixture.repo.join(self.destination());
        let queries = [
            Git,
            Common,
            Top,
            Hooks,
            HooksSetting,
            Child("post-checkout"),
        ];
        let keys = queries
            .into_iter()
            .map(|question| super::ObservationKey {
                layout: self.layout(),
                context: (context, self),
                start: top.clone().into_os_string(),
                question,
            })
            .collect();
        ActivationControl {
            case: self,
            context,
            fixture,
            plan: super::ObservationPlan::freeze(keys),
        }
    }
}

impl<C: Copy + Eq + std::fmt::Debug> ActivationControl<C> {
    fn activate(&self) -> PathBuf {
        use std::os::unix::fs::MetadataExt;
        let f = &self.fixture;
        let case = self.case;
        let top = f.repo.join(case.destination());
        let store = f
            .repo
            .join(".git/modules")
            .join(if case == Activation::Add { "x" } else { "lib" });
        let identity = || {
            let meta = store.symlink_metadata().unwrap();
            assert!(meta.is_dir());
            (meta.dev(), meta.ino())
        };
        let retained = (case != Activation::Add).then(identity);
        case.edit(f);
        if let Some(id) = retained {
            assert_eq!(identity(), id);
        } else {
            assert!(!store.try_exists().unwrap());
            assert!(!top.try_exists().unwrap());
        }
        f.git(&[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "update",
            "--init",
            "--",
            case.destination(),
        ]);
        if let Some(id) = retained {
            assert_eq!(identity(), id);
        }
        store
    }

    pub fn check(mut self) {
        use std::os::unix::fs::MetadataExt;
        use Selection::*;
        let store = self.activate();
        let f = &self.fixture;
        let case = self.case;
        let top = f.repo.join(case.destination());
        let mut observe = |question| {
            self.plan.observe(super::ObservationKey {
                layout: case.layout(),
                context: (self.context, case),
                start: top.clone().into_os_string(),
                question,
            })
        };
        for (question, arg, destination) in [
            (Git, "--git-dir", &store),
            (Common, "--git-common-dir", &store),
            (Top, "--show-toplevel", &top),
        ] {
            let answer = f.run(&top, &["rev-parse", "--path-format=absolute", arg]);
            observe(question);
            assert_eq!(answer, format!("{}\n", destination.display()));
        }
        let answer = f.run(
            &top,
            &["rev-parse", "--path-format=absolute", "--git-path", "hooks"],
        );
        observe(Hooks);
        let hooks = top.join(case.hooks());
        assert_eq!(answer, format!("{}\n", hooks.display()));
        let (scope, origin) = match case {
            Activation::MoveOwn => ("local", store.join("config")),
            Activation::Add | Activation::MoveGlobal => ("global", f.root.join("home/.gitconfig")),
        };
        let rows = f.run(
            &top,
            &[
                "config",
                "--show-origin",
                "--show-scope",
                "--get-all",
                "core.hooksPath",
            ],
        );
        observe(HooksSetting);
        assert_eq!(
            rows,
            format!("{scope}\tfile:{}\t{}\n", origin.display(), case.hooks())
        );
        assert_eq!(origin.canonicalize().unwrap(), origin);
        let child = "post-checkout";
        let path = Path::new(answer.trim_end()).join(child);
        let meta = path.symlink_metadata().unwrap();
        observe(Child(child));
        assert!(meta.is_file());
        assert_eq!(meta.mode() & 0o7777, 0o644);
        let expected = match case {
            Activation::Add => "fetched\n",
            Activation::MoveGlobal | Activation::MoveOwn => {
                assert_eq!(
                    fs::read(f.repo.join("lib").join(case.hooks()).join(child)).unwrap(),
                    b"original\n"
                );
                "moved\n"
            }
        };
        assert_eq!(fs::read(path).unwrap(), expected.as_bytes());
        self.plan.finish();
    }
}

#[test]
fn activation_selects_the_entry_under_the_actual_module_top() {
    for case in [Activation::MoveGlobal, Activation::MoveOwn, Activation::Add] {
        case.control(()).check();
    }
}

/// Discovery starts taken from the disposable layout before an arm.
/// The spelling of a directory link is a start of its own. Its physical
/// target determines the answer, never the spelling's enclosing region.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiscoveryStart {
    pub spelling: PathBuf,
    pub expected: Discovery,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Discovery {
    Repository { top: PathBuf, git: PathBuf },
    Outside { target: PathBuf },
}

impl DiscoveryStart {
    pub fn plan(f: &Fixture) -> Vec<DiscoveryStart> {
        let mut starts = Vec::new();
        let mut pending = vec![f.repo.clone()];
        while let Some(dir) = pending.pop() {
            let expected = Discovery::at(f, &dir);
            for item in dir.read_dir().unwrap() {
                let item = item.unwrap();
                if item.file_name() == ".git" {
                    continue;
                }
                let path = item.path();
                let kind = item.file_type().unwrap();
                if kind.is_symlink() && path.is_dir() {
                    starts.push(DiscoveryStart {
                        expected: Discovery::at(f, &path),
                        spelling: path,
                    });
                } else if kind.is_dir() && !f.ignored.contains(&path) {
                    pending.push(path);
                }
            }
            starts.push(DiscoveryStart {
                spelling: dir,
                expected,
            });
        }
        starts.sort_by(|a, b| a.spelling.as_os_str().cmp(b.spelling.as_os_str()));
        starts
    }
}
impl Discovery {
    // Custom gitfile layouts declare the intended destination when
    // building it. Ordinary module stores nest under their parent's
    // administrative root, including slashed names and linked parents.
    // Never use the gitfile under test to predict what Git should read.
    fn store(f: &Fixture, top: &Path) -> PathBuf {
        if let Some(store) = f.gitfiles.get(top) {
            return store.clone();
        }
        let entry = top.join(".git");
        if entry.is_dir() {
            return entry;
        }
        let parent = top
            .ancestors()
            .skip(1)
            .take_while(|dir| dir.starts_with(&f.root))
            .find(|dir| dir.join(".git").try_exists().unwrap())
            .expect("module has an enclosing checkout");
        Self::store(f, parent)
            .join("modules")
            .join(top.strip_prefix(parent).unwrap())
    }

    fn at(f: &Fixture, start: &Path) -> Self {
        let target = start.canonicalize().unwrap();
        assert!(target.starts_with(&f.root));
        let mut top = target.clone();
        while top != f.root {
            let entry = top.join(".git");
            if entry.try_exists().unwrap() {
                let git = Self::store(f, &top);
                return Discovery::Repository {
                    top,
                    git: git.canonicalize().unwrap(),
                };
            }
            assert!(top.pop());
        }
        assert_eq!(start, f.repo.join("mods"));
        assert_eq!(target, f.root.join("old"));
        Discovery::Outside { target }
    }
}
