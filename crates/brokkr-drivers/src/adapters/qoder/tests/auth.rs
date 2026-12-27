//! Staging of Qoder CLI's nested login, `.auth/user` and `.auth/machine_id`,
//! into the kept config root.

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::adapters::qoder::config;

const USER: &str = r#"{"token":"login-token-123","nested":{"refresh":["refresh-456"]},"n":1}"#;
const NOT_A_DIR: &str = "qoder auth dir is not a directory";
const NOT_A_FILE: &str = "qoder auth entry is not a regular file";

/// An empty config root and an operator root holding a nested login.
struct Roots {
    _dir: tempfile::TempDir,
    root: PathBuf,
    config: PathBuf,
    operator: PathBuf,
}

impl Roots {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let (config, operator) = (root.join("config"), root.join("operator"));
        fs::create_dir(&config).unwrap();
        login(&operator);
        Roots {
            _dir: dir,
            root,
            config,
            operator,
        }
    }

    fn stage(&self) -> std::io::Result<Vec<String>> {
        config::stage_auth(&self.config, Some(&self.operator)).map(|secrets| {
            secrets
                .into_iter()
                .map(|(name, bytes)| {
                    assert_eq!(name, "QODER_AUTH_CREDENTIAL");
                    String::from_utf8(bytes).unwrap()
                })
                .collect()
        })
    }

    fn refused(&self) -> String {
        self.stage().unwrap_err().to_string()
    }
}

fn login(root: &Path) {
    fs::create_dir_all(root.join(".auth")).unwrap();
    fs::write(root.join(".auth/user"), USER).unwrap();
    fs::write(root.join(".auth/machine_id"), "machine-789\n").unwrap();
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn chmod(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn fifo(path: &Path) {
    // By the POSIX utility: rustix offers `mknodat` on Linux only.
    let made = std::process::Command::new("mkfifo").arg(path).status();
    assert!(made.unwrap().success(), "mkfifo {}", path.display());
}

#[test]
fn the_nested_login_is_staged_alone_and_owner_only() {
    let roots = Roots::new();
    let source = roots.operator.join(".auth");
    for other in ["dynamic-error-codes.json", "dynamic-texts.json"] {
        fs::write(source.join(other), r#"{"text":"not-a-login"}"#).unwrap();
    }
    fs::create_dir(source.join("logs")).unwrap();
    fs::write(roots.operator.join("settings.json"), "{}").unwrap();
    chmod(&source, 0o755);
    chmod(&source.join("user"), 0o644);

    let read = ["login-token-123", "refresh-456", "machine-789"];
    let mut staged = roots.stage().unwrap();
    staged.sort();
    let mut expected = read.to_vec();
    expected.sort();
    assert_eq!(staged, expected);

    let target = roots.config.join(".auth");
    assert_eq!(names(&roots.config), [".auth"]);
    assert_eq!(names(&target), ["machine_id", "user"]);
    assert_eq!(fs::read_to_string(target.join("user")).unwrap(), USER);
    assert_eq!(
        fs::read_to_string(target.join("machine_id")).unwrap(),
        "machine-789\n"
    );
    assert_eq!(mode(&target), 0o700);
    assert_eq!(mode(&target.join("user")), 0o600);
    assert_eq!(mode(&target.join("machine_id")), 0o600);
    // The operator's own login keeps its modes.
    assert_eq!(mode(&source), 0o755);
    assert_eq!(mode(&source.join("user")), 0o644);

    // A later stage narrows a widened directory and replaces the login, and
    // the login staged before it stays masked.
    chmod(&target, 0o755);
    fs::write(source.join("user"), r#"{"token":"rotated-token-321"}"#).unwrap();
    let secrets = roots.stage().unwrap();
    assert_eq!(mode(&target), 0o700);
    assert!(secrets.contains(&"login-token-123".to_string()));
    assert!(secrets.contains(&"rotated-token-321".to_string()));
}

#[test]
fn flat_and_nested_logins_are_staged_together_and_either_alone() {
    let roots = Roots::new();
    fs::write(roots.operator.join("auth.json"), r#"{"t":"flat-token"}"#).unwrap();
    fs::remove_file(roots.operator.join(".auth/machine_id")).unwrap();
    let secrets = roots.stage().unwrap();
    assert_eq!(names(&roots.config), [".auth", "auth.json"]);
    assert_eq!(names(&roots.config.join(".auth")), ["user"]);
    assert!(secrets.contains(&"flat-token".to_string()));
    assert!(secrets.contains(&"login-token-123".to_string()));

    let flat = Roots::new();
    fs::remove_dir_all(flat.operator.join(".auth")).unwrap();
    fs::write(flat.operator.join("auth.json"), r#"{"t":"flat-token"}"#).unwrap();
    assert_eq!(flat.stage().unwrap(), ["flat-token"]);
    assert_eq!(names(&flat.config), ["auth.json"]);
}

#[test]
fn staged_nested_login_values_are_bound_for_masking() {
    let roots = Roots::new();
    roots.stage().unwrap();
    let bindings = config::auth_bindings(&roots.config).unwrap();
    assert_eq!(
        crate::secret::mask_projected("a login-token-123 b refresh-456 c machine-789", &bindings),
        "a [secret:QODER_AUTH_CREDENTIAL] b [secret:QODER_AUTH_CREDENTIAL] c \
         [secret:QODER_AUTH_CREDENTIAL]"
    );
}

/// Put each kind of entry that is no directory at `<root>/.auth`, and each
/// that is no regular file at its members, and hold `refusal` to the words.
fn each_unsafe_entry(roots: &Roots, at: &Path, refusal: impl Fn() -> String) {
    let elsewhere = roots.root.join("elsewhere");
    login(&elsewhere);
    let dir = at.join(".auth");
    fs::remove_dir_all(&dir).unwrap();
    symlink(elsewhere.join(".auth"), &dir).unwrap();
    assert_eq!(refusal(), NOT_A_DIR);
    fs::remove_file(&dir).unwrap();
    fs::write(&dir, "file").unwrap();
    assert_eq!(refusal(), NOT_A_DIR);
    fs::remove_file(&dir).unwrap();
    fifo(&dir);
    assert_eq!(refusal(), NOT_A_DIR);
    fs::remove_file(&dir).unwrap();

    for name in ["user", "machine_id"] {
        login(at);
        let member = dir.join(name);
        fs::remove_file(&member).unwrap();
        symlink(elsewhere.join(".auth").join(name), &member).unwrap();
        assert_eq!(refusal(), NOT_A_FILE, "{name}");
        fs::remove_file(&member).unwrap();
        fifo(&member);
        assert_eq!(refusal(), NOT_A_FILE, "{name}");
        fs::remove_file(&member).unwrap();
        fs::create_dir(&member).unwrap();
        assert_eq!(refusal(), NOT_A_FILE, "{name}");
        fs::remove_dir(&member).unwrap();
    }
}

#[test]
fn an_unsafe_operator_login_entry_refuses_the_stage() {
    let roots = Roots::new();
    each_unsafe_entry(&roots, &roots.operator, || roots.refused());
}

#[test]
fn an_unsafe_staged_login_entry_refuses_the_stage_and_the_bindings() {
    let roots = Roots::new();
    roots.stage().unwrap();
    each_unsafe_entry(&roots, &roots.config, || {
        let refused = roots.refused();
        let read = config::auth_bindings(&roots.config).err().unwrap();
        assert_eq!(read.to_string(), refused);
        refused
    });
}
