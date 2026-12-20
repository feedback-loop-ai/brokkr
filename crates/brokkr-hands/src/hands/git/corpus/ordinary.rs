use super::{link, name, observation, write, Fixture};
use std::fs;
use std::path::Path;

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
    for i in 1..=21 {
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
    f.global("[filter \"lfs\"]\n clean = git-lfs clean -- %f\n smudge = git-lfs smudge -- %f\n process = git-lfs filter-process\n required = true\n");
    assert_eq!(f.repo.join(".git/lfs").exists(), seeded);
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
