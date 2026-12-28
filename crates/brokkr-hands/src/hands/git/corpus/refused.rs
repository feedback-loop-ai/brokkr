//! Refusal layouts are prepared last, so a failed Git invocation cannot
//! accidentally be used to construct the very case under test.

use super::{link, name, observation, ordinary, routes, write, Fixture, NestedKind, Route};
use std::ffi::OsStr;
use std::fs;
use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Entry {
    EmptyDir,
    EmptyFile,
    Invalid,
    Missing,
    Loop,
    Fifo,
    MissingHead,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Bare {
    Root,
    Below,
    Between,
    Walked,
    Competing,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Main {
    Inside,
    Separate,
    Configured,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Variable {
    GitDir,
    EmptyDir,
    WorkTree,
    CommonDir,
    Objects,
    Alternates,
    Template,
    Relative,
    Dot,
    Parent,
    Newline,
    Both,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Setting {
    IncludePrefix,
    IncludeUser,
    IncludeMissingHome,
    InactiveUser,
    HooksPrefix,
    HooksUser,
    HooksOptional,
    HooksEmpty { effective: bool },
    RelativeTemplate,
    OptionalTemplate,
    GlobalRelativeHooks,
    HeldRelativeHooks,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Template {
    Hooks,
    Include,
    Worktree,
    HooksLink,
    FileLink,
    ObjectsLink,
    Common,
    Alternates,
    Modules,
    Worktrees,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Encoding {
    Pairs,
    Parameters,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum CommandValue {
    OptionalHooks,
    RelativeInclude { active: bool },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Special {
    Directory,
    Socket,
    Fifo,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Refusal {
    Entry(Entry),
    Alias,
    Bare(Bare),
    WrongTop,
    Main(Main),
    InnerGitfile,
    InnerCommon,
    WalkedLink,
    WalkedCommon,
    Variable(Variable),
    Setting(Setting),
    Template(Template),
    Command(Encoding, CommandValue),
    FileInclude { active: bool, bare: bool },
    Special(Special),
    TruncatedIndex,
    UnknownExtension,
    MissingGit,
    FifoIndex,
    ModuleBudget,
    Sparse { held: bool },
    NestedExtension,
    Masked { linked: bool },
}

pub(super) fn build(f: &mut Fixture, case: Refusal) {
    let git = f.repo.join(".git");
    match case {
        Refusal::Entry(kind) => entry(&f.repo.join("vendor/bad/.git"), kind),
        Refusal::Alias => fs::create_dir_all(f.repo.join("z/.GIT")).unwrap(),
        Refusal::Bare(kind) => bare(f, kind),
        Refusal::WrongTop => {
            routes::nested(f, NestedKind::Nested);
            f.run(
                &f.repo.join("nested"),
                &["config", "core.worktree", name(&f.repo)],
            );
        }
        Refusal::Main(kind) => main_worktree(f, kind),
        Refusal::InnerGitfile => {
            ordinary::module(f, "lib");
            link(".git/modules", f.repo.join("mods"));
            write(f.repo.join("lib/.git"), "gitdir: ../mods/lib\n");
        }
        Refusal::InnerCommon => {
            routes::nested(f, NestedKind::Nested);
            link(".git", f.repo.join("common"));
            write(f.repo.join("nested/.git/commondir"), "../../common\n");
        }
        Refusal::WalkedLink | Refusal::WalkedCommon => {
            let layout = if case == Refusal::WalkedLink {
                NestedKind::IgnoredLink
            } else {
                NestedKind::IgnoredCommon
            };
            routes::nested(f, layout);
            fs::remove_file(f.repo.join(".gitignore")).unwrap();
            f.ignored.clear();
        }
        other => build_config_refusal(f, &git, other),
    }
}

fn build_config_refusal(f: &mut Fixture, git: &Path, case: Refusal) {
    match case {
        Refusal::Variable(var) => variable(f, var),
        Refusal::Setting(value) => setting(f, value),
        Refusal::Template(kind) => template(f, kind),
        Refusal::Command(encoding, value) => command(f, encoding, value),
        Refusal::FileInclude { active, bare } => {
            let branch = if active { "main" } else { "inactive" };
            let row = if bare { "path" } else { "path =" };
            let config = git.join("config");
            let original = fs::read_to_string(&config).unwrap();
            write(
                config,
                format!("{original}\n[includeIf \"onbranch:{branch}\"]\n {row}\n"),
            );
        }
        Refusal::Special(kind) => special(&git.join("config"), kind),
        Refusal::TruncatedIndex => {
            routes::nested(f, NestedKind::Nested);
            write(f.repo.join("nested/.git/index"), b"bad");
        }
        other => build_extension_refusal(f, git, other),
    }
}

fn build_extension_refusal(f: &mut Fixture, git: &Path, case: Refusal) {
    match case {
        Refusal::UnknownExtension => {
            let dir = f.repo.join("vendor/ext");
            f.init(&dir);
            f.run(&dir, &["config", "core.repositoryformatversion", "1"]);
            f.run(&dir, &["config", "extensions.unknown", "true"]);
        }
        Refusal::MissingGit => f.program = f.root.join("absent-git"),
        Refusal::FifoIndex => special(&git.join("index"), Special::Fifo),
        Refusal::ModuleBudget => {
            ordinary::module(f, "lib");
            fill(&git.join("modules/lib/info"));
        }
        Refusal::Sparse { held } => {
            routes::sparse(f);
            if held {
                ordinary::deinit(f, "lib");
            }
        }
        Refusal::Masked { linked } => {
            if linked {
                ordinary::linked(f);
            }
            write(
                git.join("mask.cfg"),
                "[extensions]\n worktreeConfig = false\n",
            );
            f.config("extensions.worktreeConfig", "true");
            f.config("include.path", "mask.cfg");
            assert!(!git.join("config.worktree").exists());
        }
        _ => {
            routes::nested(f, NestedKind::Nested);
            f.run(
                &f.repo.join("nested"),
                &["config", "extensions.worktreeConfig", "true"],
            );
        }
    }
}

fn entry(path: &Path, kind: Entry) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    match kind {
        Entry::EmptyDir => fs::create_dir(path).unwrap(),
        Entry::EmptyFile => write(path, ""),
        Entry::Invalid => write(path, "garbage\n"),
        Entry::Missing => link("missing", path),
        Entry::Loop => link(".git", path),
        Entry::Fifo => special(path, Special::Fifo),
        Entry::MissingHead => write(path, "gitdir: ..\n"),
    }
}

fn bare(f: &mut Fixture, kind: Bare) {
    let path = match kind {
        Bare::Root | Bare::Below => f.root.join("bare"),
        Bare::Between | Bare::Walked | Bare::Competing => f.repo.join("a"),
    };
    f.run(&f.root, &["clone", "--bare", "R", name(&path)]);
    match kind {
        Bare::Root => f.repo = path,
        Bare::Below | Bare::Between => {
            f.repo = path.join("sub");
            fs::create_dir(&f.repo).unwrap();
        }
        Bare::Walked => (),
        Bare::Competing => fs::create_dir_all(f.repo.join("z/.GIT")).unwrap(),
    }
}

fn main_worktree(f: &mut Fixture, kind: Main) {
    if kind == Main::Separate {
        routes::build(f, Route::Separate);
    }
    f.config("core.hooksPath", ".githooks");
    write(f.repo.join(".gitignore"), "inner/\n");
    f.track(&[".gitignore"]);
    let main = f.repo.clone();
    ordinary::linked(f);
    let inner = f.repo.join("inner/m");
    fs::create_dir_all(inner.parent().unwrap()).unwrap();
    match kind {
        Main::Inside => {
            fs::rename(main, &inner).unwrap();
            write(
                f.repo.join(".git"),
                format!("gitdir: {}/.git/worktrees/linked\n", inner.display()),
            );
        }
        Main::Separate => fs::rename(main, &inner).unwrap(),
        Main::Configured => {
            fs::create_dir(&inner).unwrap();
            f.run(&main, &["config", "core.worktree", name(&inner)]);
        }
    }
    write(inner.join(".githooks/post-index-change"), "main\n");
}

fn variable(f: &mut Fixture, var: Variable) {
    let git = f.repo.join(".git");
    match var {
        Variable::GitDir | Variable::Both => {
            if var == Variable::Both {
                write(git.join("commondir"), ".\n");
            }
            f.set("GIT_DIR", git);
        }
        Variable::EmptyDir => f.set("GIT_DIR", ""),
        Variable::WorkTree => f.set("GIT_WORK_TREE", f.repo.clone()),
        Variable::CommonDir => f.set("GIT_COMMON_DIR", git),
        Variable::Objects => f.set("GIT_OBJECT_DIRECTORY", git.join("objects")),
        Variable::Alternates => f.set("GIT_ALTERNATE_OBJECT_DIRECTORIES", git.join("objects")),
        Variable::Template => {
            ordinary::fresh_clone(f);
            let dir = f.repo.join("tpl");
            write(dir.join("config"), observation("environment"));
            f.set("GIT_TEMPLATE_DIR", dir);
        }
        Variable::Relative => f.set("GIT_CONFIG_GLOBAL", "relative"),
        Variable::Dot => f.set("HOME", f.root.join("./home")),
        Variable::Parent => f.set("HOME", f.root.join("home/../home")),
        Variable::Newline => f.set("HOME", f.root.join("home\nline")),
    }
}

fn setting(f: &mut Fixture, value: Setting) {
    match value {
        Setting::IncludePrefix => f.config("include.path", "%(prefix)/x.cfg"),
        Setting::IncludeUser => f.config("include.path", "~nosuchuser9/x.cfg"),
        Setting::IncludeMissingHome => {
            f.config("include.path", "~/x.cfg");
            f.env.remove(OsStr::new("HOME"));
        }
        Setting::InactiveUser => f.config("includeIf.onbranch:feat/**.path", "~nosuchuser9/x.cfg"),
        Setting::HooksPrefix => f.config("core.hooksPath", "%(prefix)/h"),
        Setting::HooksUser => f.config("core.hooksPath", "~nosuchuser9/h"),
        Setting::HooksOptional => f.config("core.hooksPath", ":(optional)h"),
        Setting::HooksEmpty { effective } => {
            if effective {
                f.config("core.hooksPath", "");
            } else {
                write(f.repo.join("tools/empty.cfg"), "[core]\n hooksPath =\n");
                f.config(
                    "includeIf.onbranch:inactive-clarify-example.path",
                    "../tools/empty.cfg",
                );
            }
        }
        Setting::RelativeTemplate => f.global("[init]\n templateDir = tpl\n"),
        Setting::OptionalTemplate => f.global("[init]\n templateDir = :(optional)tpl\n"),
        Setting::GlobalRelativeHooks | Setting::HeldRelativeHooks => {
            ordinary::module(f, "lib");
            if value == Setting::HeldRelativeHooks {
                f.run(&f.repo.join("lib"), &["config", "core.hooksPath", ".mh"]);
            }
            ordinary::deinit(f, "lib");
            if value == Setting::GlobalRelativeHooks {
                f.global("[core]\n hooksPath = .githooks\n");
            }
        }
    }
}

fn fill(dir: &Path) {
    for i in 0..513 {
        write(dir.join(format!("entry-{i:03}")), "data\n");
    }
}

fn template(f: &mut Fixture, kind: Template) {
    ordinary::fresh_clone(f);
    let tpl = f.root.join("template");
    match kind {
        Template::Hooks => write(tpl.join("config"), "[core]\n hooksPath = .githooks\n"),
        Template::Include => write(tpl.join("config"), "[include]\n path = x.cfg\n"),
        Template::Worktree => write(tpl.join("config"), "[core]\n worktree = ..\n"),
        Template::HooksLink => {
            write(f.repo.join("hk/post-checkout"), "template\n");
            link("../../../hk", tpl.join("hooks"));
        }
        Template::FileLink => {
            write(tpl.join("entry"), "template\n");
            link("../entry", tpl.join("hooks/post-commit"));
        }
        Template::ObjectsLink => {
            let objects = f.root.join("objects");
            fill(&objects);
            link(objects, tpl.join("objects"));
        }
        Template::Common => {
            write(f.repo.join(".gitignore"), "hidden/\n");
            let hidden = f.repo.join("hidden");
            f.init(&hidden);
            write(
                tpl.join("commondir"),
                format!("{}/.git\n", hidden.display()),
            );
        }
        Template::Alternates => write(
            tpl.join("objects/info/alternates"),
            format!("{}/.git/objects\n", f.repo.display()),
        ),
        Template::Modules => fs::create_dir_all(tpl.join("modules/lib")).unwrap(),
        Template::Worktrees => fs::create_dir_all(tpl.join("worktrees/x")).unwrap(),
    }
    routes::configure_template(f, &tpl);
}

fn command(f: &mut Fixture, encoding: Encoding, value: CommandValue) {
    let (key, value) = match value {
        CommandValue::OptionalHooks => match encoding {
            Encoding::Pairs => ("core.hooksPath", ":(optional)h"),
            Encoding::Parameters => ("Core.HooksPath", ":(optional)p"),
        },
        CommandValue::RelativeInclude { active: true } => ("include.path", "settings.cfg"),
        CommandValue::RelativeInclude { active: false } => (
            "includeIf.onbranch:inactive-clarify-example.path",
            "settings.cfg",
        ),
    };
    match encoding {
        Encoding::Pairs => {
            f.set("GIT_CONFIG_COUNT", "1");
            f.set("GIT_CONFIG_KEY_0", key);
            f.set("GIT_CONFIG_VALUE_0", value);
        }
        Encoding::Parameters => f.set("GIT_CONFIG_PARAMETERS", format!("'{key}'='{value}'")),
    }
}

pub(super) fn special(path: &Path, kind: Special) {
    if path.exists() {
        fs::remove_file(path).unwrap();
    }
    match kind {
        Special::Directory => fs::create_dir(path).unwrap(),
        Special::Socket => drop(std::os::unix::net::UnixListener::bind(path).unwrap()),
        Special::Fifo => super::fifo(path, 0o400),
    }
}

/// DD27 scenario 3. These are inputs to the pure report comparison.
/// A repository with intentionally broken discovery cannot supply them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DestinationPair {
    pub config: &'static str,
    pub alternate: &'static str,
    pub first_missing: &'static str,
}

impl DestinationPair {
    pub const CASES: [Self; 3] = [
        Self {
            config: "a.cfg",
            alternate: "z-store",
            first_missing: "a.cfg",
        },
        Self {
            config: "z.cfg",
            alternate: "a-store",
            first_missing: "a-store",
        },
        Self {
            config: "same",
            alternate: "same",
            first_missing: "same",
        },
    ];
}

#[test]
fn destination_pairs_cover_both_path_orders_and_a_tie() {
    use std::cmp::Ordering::{Equal, Greater, Less};

    let orders = DestinationPair::CASES.map(|pair| {
        assert_eq!(pair.first_missing, pair.config.min(pair.alternate));
        pair.config.cmp(pair.alternate)
    });
    assert_eq!(orders, [Less, Greater, Equal]);
}
