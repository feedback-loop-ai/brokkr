use super::{link, name, observation, ordinary, write, Fixture};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Held {
    Lib,
    Vendor,
    LinkedVendor,
}

impl Held {
    pub fn path(self) -> &'static str {
        match self {
            Self::Lib => "lib",
            Self::Vendor | Self::LinkedVendor => "vendor/lib",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Route {
    Held { module: Held, hook: bool },
    ExternalMods,
    NestedKind(NestedKind),
    Separate,
    BareLinked,
    ModuleRoute(ModuleRoute),
    InfoLink,
    Intermediate(Intermediate),
    Include(Include),
    Reference,
    SplitIndex,
    Environment(Environment),
    BareTemplate,
    EmptyTemplate,
    CopyTemplate(CopyTemplate),
    SparseRestored { update: bool },
    IncludedExtension,
    Stale { sibling: bool },
    Absolute { sibling: bool },
    Relative { added: bool },
    DirectoryLinks,
    Component { common: bool },
    NestedClone,
    ModuleEmptyTemplate,
    PrimaryStoreLink,
    MissingGlobal,
    InsideHooks,
    Ipc(super::Special),
    RelativeFile(RelativeFile),
    Registered { sibling: bool },
    Converging { overflow: bool },
    ConvergingLate { overflow: bool },
    Inactive(super::Special),
    AbsentInclude,
    DanglingGlobal,
    IncludeLoop,
    SharedOrdering,
    HooksSubdir,
    HooksGenerated,
    FsMonitor,
}

pub(super) fn build(f: &mut Fixture, case: Route) {
    use Route::*;
    match case {
        Held { module, hook } => held(f, module, hook),
        ExternalMods => external(f),
        NestedKind(kind) => nested(f, kind),
        Separate => {
            f.run(
                &f.root,
                &["clone", "--separate-git-dir=store", "R", "separate"],
            );
            f.repo = f.root.join("separate");
            f.gitfiles.insert(f.repo.clone(), f.root.join("store"));
        }
        BareLinked => bare_linked(f),
        ModuleRoute(kind) => module_route(f, kind),
        InfoLink => {
            let info = f.repo.join(".git/info");
            let target = f.root.join("info");
            fs::create_dir(&target).unwrap();
            fs::remove_dir(&info).unwrap();
            link(target, info);
        }
        Intermediate(kind) => intermediate(f, kind),
        Include(kind) => include(f, kind),
        Reference => ordinary::reference(f),
        other => build_config_route(f, other),
    }
}

fn build_config_route(f: &mut Fixture, case: Route) {
    use Route::*;
    match case {
        SplitIndex => {
            f.config("core.splitIndex", "true");
            f.git(&["update-index", "--split-index"]);
        }
        Environment(kind) => environment(f, kind),
        BareTemplate => f.global("[init]\n templateDir\n"),
        EmptyTemplate => f.global("[init]\n templateDir =\n"),
        CopyTemplate(kind) => template(f, kind),
        SparseRestored { update } => restored(f, update),
        IncludedExtension => included_extension(f),
        Stale { sibling } => {
            ordinary::sibling(f, "stale");
            fs::remove_dir_all(f.root.join("stale")).unwrap();
            if sibling {
                ordinary::sibling(f, "live");
            }
        }
        Absolute { sibling } => {
            ordinary::build(f, ordinary::Ordinary::Hooks(ordinary::Hooks::Relative));
            write(f.repo.join(".gitignore"), "build/\n");
            f.track(&[".gitignore"]);
            if sibling {
                ordinary::sibling(f, "live");
            }
        }
        other => build_worktree_route(f, other),
    }
}

fn build_worktree_route(f: &mut Fixture, case: Route) {
    use Route::*;
    match case {
        Relative { added } => {
            f.global("[worktree]\n useRelativePaths = true\n");
            if added {
                ordinary::sibling(f, "relative");
            }
        }
        DirectoryLinks => directories(f),
        Component { common } => component(f, common),
        NestedClone => {
            f.run(
                &f.repo,
                &["clone", "--no-local", name(&f.root.join("R")), "vendor/x"],
            );
        }
        ModuleEmptyTemplate => empty_template(f),
        PrimaryStoreLink => store_link(f),
        MissingGlobal => fs::create_dir_all(f.root.join("home/.config/git")).unwrap(),
        InsideHooks => {
            ordinary::build(f, ordinary::Ordinary::Hooks(ordinary::Hooks::Relative));
            fs::create_dir_all(f.repo.join(".githooks/sub")).unwrap();
        }
        Ipc(kind) => super::refused::special(&f.repo.join(".git/fsmonitor--daemon.ipc"), kind),
        RelativeFile(kind) => relative_file(f, kind),
        other => build_misc_route(f, other),
    }
}

fn build_misc_route(f: &mut Fixture, case: Route) {
    use Route::*;
    match case {
        Registered { sibling } => registered(f, sibling),
        Converging { overflow } => converging(f, overflow),
        ConvergingLate { overflow } => converging_late(f, overflow),
        Inactive(kind) => inactive(f, kind),
        AbsentInclude => f.config("include.path", "absent"),
        DanglingGlobal => link("absent", f.root.join("home/.gitconfig")),
        IncludeLoop => {
            fs::create_dir(f.repo.join(".git/d")).unwrap();
            write(f.repo.join(".git/a.cfg"), "[include]\n path = d/../a.cfg\n");
            f.config("includeIf.onbranch:inactive.path", "a.cfg");
        }
        SharedOrdering => f.global(&observation("shared")),
        HooksSubdir | HooksGenerated => {
            ordinary::build(f, ordinary::Ordinary::Hooks(ordinary::Hooks::Relative));
            write(f.repo.join(".githooks/sub/entry"), "initial\n");
            if case == HooksSubdir {
                f.track(&[".githooks/sub"]);
            }
        }
        _ => f.config("core.fsmonitor", "true"),
    }
}

fn held(f: &Fixture, module: Held, hook: bool) {
    let path = module.path();
    ordinary::module(f, path);
    let include = match module {
        Held::Lib => "../../../tools/x.cfg",
        Held::Vendor | Held::LinkedVendor => "../../../../tools/x.cfg",
    };
    write(f.repo.join("tools/x.cfg"), observation("held"));
    f.track(&["tools/x.cfg"]);
    let hooks = f.repo.join("H");
    fs::create_dir(&hooks).unwrap();
    let dir = f.repo.join(path);
    f.run(&dir, &["config", "include.path", include]);
    f.run(&dir, &["config", "core.hooksPath", name(&hooks)]);
    ordinary::deinit(f, path);
    let store = f.repo.join(".git/modules").join(path);
    assert!(!store.join("config.worktree").try_exists().unwrap());
    assert_eq!(
        store.join(include).canonicalize().unwrap(),
        f.repo.join("tools/x.cfg")
    );
    if module == Held::LinkedVendor {
        let saved = f.root.join("saved.cfg");
        fs::rename(store.join("config"), &saved).unwrap();
        link(saved, store.join("config"));
    }
    let entry = hooks.join("post-checkout");
    assert!(!entry.try_exists().unwrap());
    if hook {
        write(entry, "held entry\n");
    }
}

fn external(f: &mut Fixture) {
    let repo = f.root.join("repo");
    fs::rename(&f.repo, &repo).unwrap();
    f.repo = repo;
    for value in ["old", "new"] {
        let staging = f.root.join(format!("checkout-{value}"));
        f.init(&staging);
        f.run(&staging, &["config", "fixture.observation", value]);
        let dir = f.root.join(value);
        fs::create_dir(&dir).unwrap();
        fs::rename(staging.join(".git"), dir.join("lib")).unwrap();
        fs::remove_dir_all(staging).unwrap();
    }
    write(f.repo.join("lib/.git"), "gitdir: ../mods/lib\n");
    link(f.root.join("old"), f.repo.join("mods"));
    f.gitfiles
        .insert(f.repo.join("lib"), f.root.join("old/lib"));
}

pub(super) fn nested(f: &mut Fixture, case: NestedKind) {
    let repo = f.repo.join("nested");
    f.run(
        &f.root,
        &["clone", "--no-local", name(&f.repo), name(&repo)],
    );
    let git = repo.join(".git");
    let store = match case {
        NestedKind::Nested => return,
        NestedKind::ExternalNested => {
            let target = f.root.join("external");
            fs::rename(&git, &target).unwrap();
            let entry = f.repo.join("vendor/x/.git");
            fs::create_dir_all(f.repo.join("vendor")).unwrap();
            fs::rename(repo, entry.parent().unwrap()).unwrap();
            f.gitfiles.insert(f.repo.join("vendor/x"), target.clone());
            write(entry, format!("gitdir: {}\n", target.display()));
            return;
        }
        NestedKind::ExternalObjects => {
            let target = f.root.join("store");
            fs::rename(git.join("objects"), &target).unwrap();
            link(target, git.join("objects"));
            return;
        }
        NestedKind::UnderObjects => f.repo.join(".git/objects/nested"),
        NestedKind::IgnoredLink | NestedKind::IgnoredCommon => {
            write(f.repo.join(".gitignore"), "hidden/\n");
            f.ignored.push(f.repo.join("hidden"));
            f.repo.join("hidden")
        }
    };
    fs::rename(&git, &store).unwrap();
    if case == NestedKind::IgnoredCommon {
        write(git.join("HEAD"), fs::read(store.join("HEAD")).unwrap());
        write(git.join("commondir"), "../../hidden\n");
    } else if case == NestedKind::UnderObjects {
        f.gitfiles.insert(repo, store);
        write(git, "gitdir: ../.git/objects/nested\n");
    } else {
        link(store, git);
    }
}

pub(super) fn sparse(f: &Fixture) {
    ordinary::module(f, "lib");
    f.run(&f.repo.join("lib"), &["sparse-checkout", "set", "d1"]);
}

fn module_route(f: &mut Fixture, case: ModuleRoute) {
    ordinary::module(f, "lib");
    let lib = f.repo.join("lib");
    match case {
        ModuleRoute::OperatedModule => f.repo = lib,
        ModuleRoute::WorktreeLink => {
            link(".", f.repo.join("w"));
            f.track(&["w"]);
            f.run(&lib, &["config", "core.worktree", "../../../w/lib"]);
            f.run(&lib, &["config", "core.hooksPath", ".hk"]);
            write(lib.join(".hk/post-commit"), "original");
            write(f.repo.join("alt/lib/.hk/post-commit"), "alternate");
        }
        ModuleRoute::ModulesLink => {
            let modules = f.repo.join(".git/modules");
            fs::rename(&modules, f.repo.join(".git/stores")).unwrap();
            link("stores", modules);
        }
    }
}

fn intermediate(f: &mut Fixture, case: Intermediate) {
    let hooks = f.repo.join(".git/hooks");
    let (entry, base) = match case {
        Intermediate::ConfiguredHooks => {
            f.config("core.hooksPath", ".hk/hooks");
            (".hk", "tools")
        }
        Intermediate::DefaultHooks => {
            link("../.hk2/hooks", hooks);
            (".hk2", "tools")
        }
        Intermediate::LinkedHooks => {
            ordinary::linked(f);
            link(f.repo.join(".hk3/hooks"), hooks);
            (".hk3", "tools3")
        }
        Intermediate::TemplateLink => {
            for value in ["good", "evil"] {
                let tpl = f.repo.join(value).join("tpl");
                write(tpl.join("config"), observation(value));
                if value == "evil" {
                    write(tpl.join("hooks/post-checkout"), "second\n");
                }
            }
            link("good", f.repo.join("tl"));
            f.global(&format!(
                "[init]\n templateDir = {}/tl/tpl\n",
                f.repo.display()
            ));
            return;
        }
    };
    link(base, f.repo.join(entry));
    let second = if case == Intermediate::LinkedHooks {
        "evil3"
    } else {
        "evil"
    };
    for dir in [base, second] {
        write(f.repo.join(dir).join("hooks/post-commit"), dir);
    }
    f.track(&[entry, base, second]);
}

fn include(f: &Fixture, case: Include) {
    let (key, path) = match case {
        Include::TrackedInclude => {
            write(f.repo.join("tools/git.config"), observation("tracked"));
            f.track(&["tools/git.config"]);
            ("include.path", "../tools/git.config")
        }
        Include::IncludeLink => {
            write(f.repo.join("shared/conf/x.cfg"), observation("linked"));
            link("shared/conf", f.repo.join("conf"));
            f.track(&["shared", "conf"]);
            ("include.path", "../conf/x.cfg")
        }
        Include::Conditional => {
            write(f.repo.join("tools/next.cfg"), observation("conditional"));
            write(
                f.repo.join("tools/main.cfg"),
                "[include]\n path = next.cfg\n[core]\n hooksPath = future\n",
            );
            f.track(&["tools"]);
            ("includeIf.onbranch:census.path", "../tools/main.cfg")
        }
        Include::Optional => {
            write(f.repo.join(".git/:(optional)x.cfg"), observation("literal"));
            ("include.path", ":(optional)x.cfg")
        }
    };
    f.config(key, path);
}

fn environment(f: &mut Fixture, case: Environment) {
    let home = f.root.join("home");
    match case {
        Environment::Global => {
            write(home.join("inc"), observation("global"));
            fs::create_dir(home.join("hooks")).unwrap();
            f.global(&format!(
                "[include]\n path = inc\n[core]\n hooksPath = {}/hooks\n",
                home.display()
            ));
        }
        Environment::GlobalLink => {
            write(f.root.join("dot/gitconfig"), "[include]\n path = inc\n");
            write(home.join("inc"), observation("spelled"));
            write(f.root.join("dot/inc"), observation("target"));
            link("../dot/gitconfig", home.join(".gitconfig"));
        }
        Environment::Command => {
            write(home.join("inc"), observation("command"));
            f.set("GIT_CONFIG_COUNT", "1");
            f.set("GIT_CONFIG_KEY_0", "include.path");
            f.set("GIT_CONFIG_VALUE_0", home.join("inc"));
        }
        Environment::GlobalNull => f.set("GIT_CONFIG_GLOBAL", "/dev/null"),
        Environment::SystemAbsent | Environment::SystemNull => {
            f.set("GIT_CONFIG_NOSYSTEM", "0");
            f.set(
                "GIT_CONFIG_SYSTEM",
                if case == Environment::SystemNull {
                    "/dev/null".into()
                } else {
                    home.join("absent")
                },
            );
        }
        Environment::HomeTilde => {
            let dir = home.join("~");
            fs::create_dir(&dir).unwrap();
            f.set("HOME", dir);
        }
        Environment::Unreadable => {
            f.global(&observation("unreadable"));
            fs::create_dir_all(home.join(".config/git")).unwrap();
            for entry in [".gitconfig", ".config/git"] {
                fs::set_permissions(home.join(entry), fs::Permissions::from_mode(0o000)).unwrap();
            }
        }
    }
}

pub(in crate::hands::git) fn configure_template(f: &Fixture, dir: &Path) {
    f.global(&format!("[init]\n templateDir = {}\n", dir.display()));
}

fn template(f: &mut Fixture, case: CopyTemplate) {
    ordinary::fresh_clone(f);
    let dir = f.repo.join("tpl");
    match case {
        CopyTemplate::Template => {
            write(dir.join("config"), observation("template"));
            write(dir.join("hooks/post-checkout"), "copied\n");
        }
        CopyTemplate::TemplateTree => {
            for (file, value) in [
                ("HEAD", "ref: refs/heads/main\n"),
                ("info/exclude", "build/\n"),
                ("hooks/pre-commit", "entry\n"),
                ("gitdir", "copy\n"),
            ] {
                write(dir.join(file), value);
            }
        }
        CopyTemplate::TemplateInclude | CopyTemplate::TemplateWorktree => {
            let target = f.repo.join("tools/x.cfg");
            write(&target, observation("template-include"));
            f.track(&["tools"]);
            write(dir.join("config"), observation("template"));
            let file = if case == CopyTemplate::TemplateInclude {
                "config"
            } else {
                "config.worktree"
            };
            write(
                dir.join(file),
                format!("[include]\n path = {}\n", target.display()),
            );
        }
    }
    configure_template(f, &dir);
}

fn directories(f: &mut Fixture) {
    ordinary::module(f, "lib");
    for dir in ["untracked", "empty", "lib/build", "by-excludes"] {
        fs::create_dir_all(f.repo.join(dir)).unwrap();
    }
    for dir in ["empty", "by-excludes", "lib/build"] {
        f.ignored.push(f.repo.join(dir));
    }
    link("src", f.repo.join("alias"));
    link(f.root.join("source"), f.repo.join("outside"));
    write(f.repo.join(".gitignore"), "empty/\n");
    f.track(&["alias", "outside", ".gitignore"]);
    let excludes = f.root.join("excludes");
    write(&excludes, "by-excludes/\n");
    f.config("core.excludesFile", name(&excludes));
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum NestedKind {
    Nested,
    ExternalNested,
    ExternalObjects,
    UnderObjects,
    IgnoredLink,
    IgnoredCommon,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum ModuleRoute {
    OperatedModule,
    WorktreeLink,
    ModulesLink,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Intermediate {
    ConfiguredHooks,
    DefaultHooks,
    LinkedHooks,
    TemplateLink,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Include {
    TrackedInclude,
    IncludeLink,
    Conditional,
    Optional,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Environment {
    Global,
    GlobalLink,
    GlobalNull,
    Command,
    SystemAbsent,
    SystemNull,
    HomeTilde,
    Unreadable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum CopyTemplate {
    Template,
    TemplateTree,
    TemplateInclude,
    TemplateWorktree,
}

fn empty_template(f: &mut Fixture) {
    ordinary::fresh_clone(f);
    f.run(
        &f.repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "-c",
            "init.templateDir=",
            "submodule",
            "update",
            "--init",
        ],
    );
    assert!(!f.repo.join(".git/modules/lib/hooks").exists());
}

fn store_link(f: &mut Fixture) {
    let objects = f.repo.join(".git/objects");
    let data = f.root.join("external-objects");
    fs::rename(&objects, &data).unwrap();
    link(data, objects);
}

fn included_extension(f: &mut Fixture) {
    nested(f, NestedKind::Nested);
    let dir = f.repo.join("nested");
    write(
        dir.join(".git/ext.cfg"),
        "[extensions]\n worktreeConfig = true\n",
    );
    write(dir.join(".git/config.worktree"), observation("worktree"));
    f.run(&dir, &["config", "include.path", "ext.cfg"]);
}

fn bare_linked(f: &mut Fixture) {
    f.run(&f.root, &["clone", "--bare", "R", "bare"]);
    f.run(&f.root, &["--git-dir=bare", "worktree", "add", "linked"]);
    f.repo = f.root.join("linked");
    f.gitfiles
        .insert(f.repo.clone(), f.root.join("bare/worktrees/linked"));
}

fn restored(f: &mut Fixture, update: bool) {
    sparse(f);
    if update {
        ordinary::update(f);
    }
    let lib = f.repo.join("lib");
    f.run(&lib, &["sparse-checkout", "disable"]);
    f.run(&lib, &["config", "--unset", "extensions.worktreeConfig"]);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum RelativeFile {
    Gitfile,
    Common,
    Alternates,
    Config,
}

fn relative_file(f: &mut Fixture, kind: RelativeFile) {
    match kind {
        RelativeFile::Gitfile => {
            f.run(
                &f.root,
                &["clone", "--separate-git-dir=R/real", "R", "R/lib"],
            );
            write(f.repo.join(".gitignore"), "real/\n");
            f.ignored.push(f.repo.join("real"));
            let git = f.repo.join("lib/.git");
            fs::remove_file(&git).unwrap();
            write(f.repo.join("d1/d2/gf"), "gitdir: ../real\n");
            link("../d1/d2/gf", git);
            f.gitfiles.insert(f.repo.join("lib"), f.repo.join("real"));
        }
        RelativeFile::Common => {
            let admin = f.repo.join(".git/worktrees/linked/commondir");
            ordinary::linked(f);
            let target = f.root.join("aux/a/b/cd");
            write(&target, "../..\n");
            fs::remove_file(&admin).unwrap();
            link(target, admin);
        }
        RelativeFile::Alternates => {
            ordinary::reference(f);
            let alt = f.repo.join(".git/objects/info/alternates");
            let target = f.root.join("aux/p/q/alt");
            write(&target, "../../../mirror/objects\n");
            fs::remove_file(&alt).unwrap();
            link(target, alt);
        }
        RelativeFile::Config => {
            link("../vendor/main.cfg", f.repo.join("conf/main.cfg"));
            write(
                f.repo.join("vendor/main.cfg"),
                "[includeIf \"onbranch:main\"]\n path = data.cfg\n",
            );
            for dir in ["vendor", "conf"] {
                write(f.repo.join(dir).join("data.cfg"), observation(dir));
            }
            f.track(&["conf", "vendor"]);
            f.config("include.path", "../conf/main.cfg");
        }
    }
}

fn registered(f: &mut Fixture, sibling: bool) {
    ordinary::fresh_clone(f);
    if sibling {
        ordinary::module(f, "sibling");
    }
    f.git(&["submodule", "init", "lib"]);
    assert!(!f.repo.join(".git/modules/lib").exists());
    assert_eq!(f.repo.join(".git/modules").exists(), sibling);
}

fn converging(f: &Fixture, overflow: bool) {
    // Suppress installation-dependent sample hooks and info/exclude.
    f.global("[init]\n templateDir =\n");
    ordinary::module(f, "lib");
    let z = f.root.join("z");
    write(z.join("a.cfg"), "[include]\n path = b.cfg\n");
    let dir = f.root.join("tpl");
    fs::create_dir(&dir).unwrap();
    write(
        z.join("b.cfg"),
        format!("[init]\n templateDir = {}\n", dir.display()),
    );
    let file = z.join("a.cfg");
    f.run(
        &f.repo.join("lib"),
        &["config", "include.path", name(&file)],
    );
    ordinary::deinit(f, "lib");
    let store = f.repo.join(".git/modules/lib");
    write(store.join("config.worktree"), observation("held-worktree"));
    // Both own files are listed. The converging files belong to shared.
    super::fill_admin(&store, 511, 3);

    // Every ancestor through F (including /), home, the two global
    // locations (.config absent), the global listing, z and the template
    // route. Absent includes cost just their first missing component.
    let other = f.root.ancestors().count() + 6;
    let mut global = format!(
        "[includeIf \"onbranch:inactive\"]\n path = {}\n",
        file.display()
    );
    for n in other..508 + usize::from(overflow) {
        global.push_str(&format!(" path = missing-{n:03}\n"));
    }
    f.global(&global);
}

fn converging_late(f: &Fixture, overflow: bool) {
    // The shared reader reaches a.cfg and b.cfg only after the held module
    // has listed both (DD9's late shared reader).
    f.global("[init]\n templateDir =\n");
    ordinary::module(f, "lib");
    let z = f.root.join("z");
    write(z.join("a.cfg"), "[include]\n path = b.cfg\n");
    let dir = f.root.join("tpl");
    fs::create_dir(&dir).unwrap();
    write(
        z.join("b.cfg"),
        format!("[init]\n templateDir = {}\n", dir.display()),
    );
    let home = f.root.join("home");
    write(
        home.join("x.cfg"),
        format!("[include]\n path = {}\n", home.join("y.cfg").display()),
    );
    write(
        home.join("y.cfg"),
        format!("[include]\n path = {}\n", z.join("a.cfg").display()),
    );
    let file = z.join("a.cfg");
    f.run(
        &f.repo.join("lib"),
        &["config", "include.path", name(&file)],
    );
    ordinary::deinit(f, "lib");
    let store = f.repo.join(".git/modules/lib");
    write(store.join("config.worktree"), observation("held-worktree"));
    super::fill_admin(&store, 511, 3);

    let other = f.root.ancestors().count() + 6;
    let mut global = format!(
        "[includeIf \"onbranch:inactive\"]\n path = {}\n",
        home.join("x.cfg").display()
    );
    for n in other..(504 + usize::from(overflow)) {
        global.push_str(&format!(" path = missing-{n:03}\n"));
    }
    f.global(&global);
}

fn inactive(f: &Fixture, kind: super::Special) {
    let target = f.repo.join(".git/target");
    super::refused::special(&target, kind);
    f.config("includeIf.onbranch:inactive.path", "target");
}

fn component(f: &Fixture, common: bool) {
    ordinary::module(f, "lib");
    fs::create_dir_all(f.repo.join("x/y")).unwrap();
    let module = f.repo.join(".git/modules/lib");
    if common {
        let admin = f.repo.join("lib/.git");
        fs::remove_file(&admin).unwrap();
        write(admin.join("HEAD"), fs::read(module.join("HEAD")).unwrap());
        write(
            admin.join("commondir"),
            "../../x/y/../../.git/modules/lib\n",
        );
        f.git(&[
            "config",
            "--file",
            ".git/modules/lib/config",
            "--unset",
            "core.worktree",
        ]);
    } else {
        write(
            f.repo.join("lib/.git"),
            "gitdir: ../x/y/../../.git/modules/lib\n",
        );
    }
}
