//! Every seat's git environment reaches its shell whole (#1109): the
//! workspace box's table and the unboxed dispatch's, run through the very
//! credential scrub dsh 0.2.1's subprocess layer applies to every child,
//! still read `commit.gpgsign=false`, and git runs in them unaided. The
//! dsh harness's own child is driven through the same shell body in
//! `brokkr-drivers`' `adapters::tests::seat_git`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::json;

use super::super::{git_identity, server_environment, unboxed_environment, HandsSpec};
use super::{box_environment, seat_git_environment, volta_home};

// The scrubbed seat shell, shared with the drivers' suite.
#[path = "../../../../../tests/support/seat_git_shell.rs"]
mod shell;
use shell::{repository, scrubbed, READS_UNSIGNED, SCRUB_THEN_GIT};

/// [`SCRUB_THEN_GIT`]'s output in `repo` under exactly `table`.
fn shell_under(repo: &Path, table: &BTreeMap<String, String>) -> String {
    let out = Command::new("/bin/sh")
        .args(["-c", SCRUB_THEN_GIT])
        .current_dir(repo)
        .env_clear()
        .envs(table)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// The workspace box's table and the unboxed dispatch's, for a spec
/// binding every toolchain home, with the bundle's git identity.
fn tables(dir: &Path) -> [BTreeMap<String, String>; 2] {
    let home = dir.join("home");
    let spec = HandsSpec::parse(&json!({
        "kind": "workspace",
        "binds": (["~/.cargo", "~/.rustup", "~/.npm"].map(|path| json!({"path": path, "mode": "ro"}))),
    }))
    .unwrap();
    let identity = [
        ("GIT_AUTHOR_NAME", "Seat"),
        ("GIT_AUTHOR_EMAIL", "seat@example.invalid"),
        ("GIT_COMMITTER_NAME", "Seat"),
        ("GIT_COMMITTER_EMAIL", "seat@example.invalid"),
    ]
    .map(|(key, value)| (key.to_string(), value.to_string()));
    let engine = BTreeMap::from([(
        "PATH".to_string(),
        std::env::var("PATH").unwrap_or_default(),
    )]);
    let uncapped = super::super::cpu::CpuBudget::new(vec![0, 1], 2, None, None);
    let boxed = box_environment(&spec, &home, &uncapped)
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .chain(identity.clone())
        .collect();
    let unboxed = unboxed_environment(&engine, &home, &spec, &identity, &home, dir);
    [boxed, unboxed]
}

/// The box's and the unboxed dispatch's shells, scrubbed as dsh scrubs a
/// child, read `commit.gpgsign=false` and run `git status` without
/// unsetting anything of Brokkr's.
#[test]
fn every_hands_environment_reads_unsigned_and_runs_git_through_the_scrub() {
    let dir = tempfile::tempdir().unwrap();
    let repo = repository(dir.path());
    for table in tables(dir.path()) {
        assert_eq!(shell_under(&repo, &table), READS_UNSIGNED, "{table:?}");
    }
}

/// No name Brokkr fixes for a seat is one a credential scrub drops: the
/// seat's git setting itself, and every name of the box's and the
/// unboxed dispatch's tables with the git identity beside them. A
/// declared secret binding is deliberate and reaches the seat through
/// the binding path, not through these tables.
#[test]
fn no_fixed_seat_name_is_one_a_credential_scrub_drops() {
    assert_eq!(
        seat_git_environment(),
        ("GIT_CONFIG_PARAMETERS", "'commit.gpgsign'='false'")
    );
    assert!(!scrubbed(seat_git_environment().0));
    let dir = tempfile::tempdir().unwrap();
    for table in tables(dir.path()) {
        let dropped: Vec<_> = table.keys().filter(|name| scrubbed(name)).collect();
        assert_eq!(dropped, Vec::<&String>::new(), "{table:?}");
    }
    // The pattern is case-insensitive, as dsh's `/i` is.
    assert!(scrubbed("GIT_CONFIG_KEY_0") && scrubbed("api_token") && scrubbed("PassWord"));
    assert!(!scrubbed("GIT_CONFIG_PARAMETERS"));
}

/// Every other name Brokkr fixes for a seat or a box it reaches, read
/// from where each is made (#1109 item 2): the host identity
/// `git_identity` resolves, and the server box's fixed environment with
/// the box marker. None is one a credential scrub drops, so none needs a
/// new name; the dsh child's own (`DSH_HOME` and these) is pinned by
/// `dsh_home`'s fixed-binding test, and a claude or codex seat's launch
/// fixes none.
#[test]
fn no_other_fixed_seat_name_is_one_a_credential_scrub_drops() {
    let dir = tempfile::tempdir().unwrap();
    let repo = repository(dir.path());
    for (key, value) in [
        ("user.name", "Seat"),
        ("user.email", "seat@example.invalid"),
    ] {
        let out = Command::new("git")
            .args(["config", key, value])
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    let identity = git_identity(&repo).unwrap();
    let names: Vec<&str> = identity.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "GIT_AUTHOR_NAME",
            "GIT_COMMITTER_NAME",
            "GIT_AUTHOR_EMAIL",
            "GIT_COMMITTER_EMAIL"
        ]
    );
    let server: Vec<&str> = server_environment().collect();
    assert_eq!(
        server,
        [
            "PATH",
            "HOME",
            "TMPDIR",
            "USER",
            "LOGNAME",
            "LANG",
            "LC_ALL",
            "BROKKR_HANDS_BOX"
        ]
    );
    let dropped: Vec<&str> = names
        .into_iter()
        .chain(server)
        .filter(|name| scrubbed(name))
        .collect();
    assert_eq!(dropped, Vec::<&str>::new());
}

/// A child under a private `HOME` is told the volta home exactly where a
/// shim could read one: the engine's own `VOLTA_HOME` as it stands, the
/// operator's `~/.volta` where `PATH` reaches its `bin` (with or without a
/// trailing slash, beside entries that are not UTF-8), and nothing where
/// no shim of that home is on `PATH` or no absolute home names one.
#[test]
fn a_private_home_is_told_the_volta_home_a_shim_on_path_reads() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let home = Path::new("/operator");
    let os = |text: &'static str| Some(OsStr::new(text));
    let default = Some(("VOLTA_HOME", PathBuf::from("/operator/.volta")));
    let named = Some(("VOLTA_HOME", PathBuf::from("/srv/volta")));
    let unreadable = OsStr::from_bytes(b"/opt/\xff/bin:/operator/.volta/bin");
    for path in [
        OsStr::new("/opt/tools/bin:/operator/.volta/bin:/usr/bin"),
        OsStr::new("/operator/.volta/bin/"),
        unreadable,
    ] {
        assert_eq!(volta_home(None, Some(path), home), default, "{path:?}");
    }
    for path in [os("/operator/.volta/bin"), os("/usr/bin"), None] {
        assert_eq!(volta_home(os("/srv/volta"), path, home), named, "{path:?}");
        let unset = Path::new("");
        assert_eq!(volta_home(os("/srv/volta"), path, unset), named);
    }
    let bytes = OsStr::from_bytes(b"/srv/\xff");
    let verbatim = Some(("VOLTA_HOME", PathBuf::from(bytes)));
    assert_eq!(volta_home(Some(bytes), None, home), verbatim);
    for path in [
        os("/usr/bin:/bin"),
        os("/other/.volta/bin"),
        os("/operator/.volta"),
        os(""),
        None,
    ] {
        assert_eq!(volta_home(None, path, home), None, "{path:?}");
    }
    assert_eq!(volta_home(None, os(".volta/bin"), Path::new("")), None);
}

/// The unboxed dispatch's table carries that volta home, read from the
/// engine's own environment, and leaves it out where nothing calls for it.
#[test]
fn the_unboxed_dispatch_names_the_volta_home_its_path_reaches() {
    let home = Path::new("/operator");
    let table = |engine: &[(&str, &str)]| {
        let engine = engine
            .iter()
            .map(|(key, value)| (key.to_string(), value.to_string()));
        let engine: BTreeMap<String, String> = engine.collect();
        let (private, spec) = (Path::new("/private"), HandsSpec::default());
        unboxed_environment(&engine, home, &spec, &[], private, private)
    };
    let reaching = ("PATH", "/operator/.volta/bin:/usr/bin:/bin");
    let volta = |table: BTreeMap<String, String>| table.get("VOLTA_HOME").cloned();
    assert_eq!(
        volta(table(&[reaching])).as_deref(),
        Some("/operator/.volta")
    );
    let named = [reaching, ("VOLTA_HOME", "/srv/volta")];
    assert_eq!(volta(table(&named)).as_deref(), Some("/srv/volta"));
    assert_eq!(volta(table(&[("PATH", "/usr/bin:/bin")])), None);
}
