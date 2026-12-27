use super::*;
use crate::hands::git::corpus::{Environment, Fixture, Layout, Refusal, Route, Variable};
use crate::hands::{CanonicalPath, GitPinError, GitPinTrust, GitPins};

#[path = "env_inventory.rs"]
mod inventory;

fn reviewed() -> impl Iterator<Item = (&'static str, GitEnvVar)> {
    inventory::REVIEWED
        .into_iter()
        .chain(inventory::HELPERS.iter().copied())
}

#[test]
fn every_reviewed_name_has_its_expected_class() {
    for (name, expected) in reviewed() {
        assert_eq!(classify_env(OsStr::new(name)), expected, "{name}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn installed_git_programs_use_only_reviewed_names() {
    use std::collections::BTreeSet;
    use std::fs;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    let out = Command::new("git")
        .env_remove("GIT_EXEC_PATH")
        .arg("--exec-path")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let dir = Path::new(OsStr::from_bytes(out.stdout.strip_suffix(b"\n").unwrap()));
    let mut seen = BTreeSet::new();
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let meta = fs::metadata(&path).unwrap();
        if !meta.is_file() || meta.mode() & 0o111 == 0 || !seen.insert((meta.dev(), meta.ino())) {
            continue;
        }
        let bytes = fs::read(path).unwrap();
        for part in bytes.split(|byte| !matches!(byte,b'A'..=b'Z'|b'0'..=b'9'|b'_')) {
            if let Some(first) = part.windows(4).position(|prefix| prefix == b"GIT_") {
                if part.len() > first + 4 {
                    names.insert(std::str::from_utf8(&part[first..]).unwrap().to_owned());
                }
            }
        }
    }
    assert!(names.contains("GIT_DIR"));
    for (key, _) in reviewed() {
        names.remove(key);
    }
    assert_eq!(names, BTreeSet::new(), "unreviewed Git environment names");
}

fn inherited(values: &[(&str, &str)]) -> InheritedEnv {
    InheritedEnv {
        variables: values
            .iter()
            .map(|&(key, value)| (key.into(), value.into()))
            .collect(),
    }
}

#[test]
fn arm_retains_locations_and_command_pairs_and_refuses_six_direction_names() {
    let mut env = inherited(&[
        ("HOME", "/home"),
        ("XDG_CONFIG_HOME", ""),
        ("OTHER", "unchanged"),
        ("GIT_CONFIG_KEY_0", "test.key"),
        ("GIT_CONFIG_VALUE_0", "one"),
        ("GIT_CONFIG_VALUE_1", "outside"),
        ("GIT_CONFIG_KEY_01", "spurious"),
    ]);
    let mut refused = Vec::new();
    for (key, class) in reviewed() {
        if let GitEnvVar::Direction(var) = class {
            let input = inherited(&[(key, "")]);
            assert_eq!(
                ObservedEnv::judge(&input).err(),
                Some(ArmRefusal::Environment {
                    variable: RefusedVariable::Direction(var),
                    value: OsString::new()
                })
            );
            refused.push(key);
        } else {
            env.variables.insert(
                key.into(),
                if key == "GIT_CONFIG_COUNT" { "1" } else { "" }.into(),
            );
        }
    }
    assert_eq!(
        refused,
        [
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            "GIT_COMMON_DIR",
            "GIT_DIR",
            "GIT_OBJECT_DIRECTORY",
            "GIT_TEMPLATE_DIR",
            "GIT_WORK_TREE"
        ]
    );
    let observed = ObservedEnv::judge(&env).unwrap();
    assert_eq!(
        observed.variables,
        inherited(&[
            ("HOME", "/home"),
            ("XDG_CONFIG_HOME", ""),
            ("OTHER", "unchanged"),
            ("GIT_CONFIG_KEY_0", "test.key"),
            ("GIT_CONFIG_VALUE_0", "one"),
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_PARAMETERS", ""),
            ("GIT_CONFIG_GLOBAL", ""),
            ("GIT_CONFIG_SYSTEM", ""),
            ("GIT_CONFIG_NOSYSTEM", ""),
        ])
        .variables
        .iter()
        .map(|(k, v)| (k.as_os_str(), v.as_os_str()))
        .collect()
    );
}

fn arm(f: &Fixture) -> Result<GitPins, GitPinError> {
    let git = GitEnvironment::from(f);
    GitPins::arm_in(&f.repo, GitPinTrust::Namespace, &git)
}

#[test]
fn nonempty_locations_must_be_absolute_without_dot_components_or_newlines() {
    for (key, location) in [
        ("HOME", LocationVar::Home),
        ("XDG_CONFIG_HOME", LocationVar::Xdg),
        ("GIT_CONFIG_GLOBAL", LocationVar::Global),
        ("GIT_CONFIG_SYSTEM", LocationVar::System),
    ] {
        for value in [
            "relative",
            "~/file",
            "/dir/./file",
            "/dir/../file",
            "/path\nfile",
        ] {
            let env = inherited(&[(key, value)]);
            assert_eq!(
                ObservedEnv::judge(&env).err(),
                Some(ArmRefusal::Environment {
                    variable: RefusedVariable::Location(location),
                    value: value.into(),
                })
            );
        }
    }
    let f = Layout::Route(Route::Environment(Environment::HomeTilde)).build();
    assert_eq!(arm(&f).unwrap().toplevel(), Some(f.repo.as_path()));
}

#[test]
fn first_variable_precedes_the_primary_commondir() {
    let mut f = Layout::Refusal(Refusal::Variable(Variable::Both)).build();
    f.env
        .insert("GIT_WORK_TREE".into(), f.repo.clone().into_os_string());
    let git = f.repo.join(".git");
    let refusal = GitPinError::Arm(ArmRefusal::Environment {
        variable: RefusedVariable::Direction(DirectionVar::Dir),
        value: git.clone().into_os_string(),
    });
    assert_eq!(arm(&f), Err(refusal.clone()));
    assert_eq!(
        refusal.to_string(),
        format!(
            "git direction cannot be pinned with GIT_DIR={}",
            git.display()
        )
    );
    f.env.remove(OsStr::new("GIT_DIR"));
    f.env.remove(OsStr::new("GIT_WORK_TREE"));
    assert_eq!(
        arm(&f),
        Err(GitPinError::PrimaryCommonDir {
            path: CanonicalPath::of(&git.join("commondir")).unwrap()
        })
    );
}

#[test]
fn classify_env_index_edge_cases_and_debug_format() {
    assert_eq!(
        classify_env(OsStr::new("GIT_CONFIG_KEY_00")),
        GitEnvVar::OtherGit
    );
    assert_eq!(
        classify_env(OsStr::new("GIT_CONFIG_KEY_1a")),
        GitEnvVar::OtherGit
    );
    assert_eq!(
        classify_env(OsStr::new("GIT_CONFIG_KEY_0")),
        GitEnvVar::CommandScope(CommandScopeVar::Key(0))
    );
    assert_eq!(
        classify_env(OsStr::new("GIT_CONFIG_KEY_10")),
        GitEnvVar::CommandScope(CommandScopeVar::Key(10))
    );
    let debug = format!("{:?}", GitEnvironment::capture());
    assert!(debug.contains("GitEnvironment"));
    assert!(debug.contains("program"));
}
