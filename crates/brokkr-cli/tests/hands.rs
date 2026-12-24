//! Decision 0043 through the binary: `brokkr hands serve` speaks MCP on
//! stdio and `brokkr hands exec` runs a command whole inside the box.
//! Linux only, like the boundary.

#![cfg(target_os = "linux")]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::Value;

use crate::engine::{brokkr_in, dead_pid, home_in};

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The engine's artifact root as it makes one under `dir`, handed to
/// `hands serve` and `hands exec` (U8a).
fn artifact_root(dir: &Path) -> PathBuf {
    let artifacts = dir.join("artifacts");
    std::fs::create_dir_all(&artifacts).unwrap();
    artifacts
}

/// The reach a box of `spec` in `work` is sealed under `home`, as
/// `--reach` carries it to both verbs (U8a2c), sealing the key of the run
/// state `state`, as admission does (#1091 ar14, W3).
fn reach_of(
    spec: &brokkr_hands::hands::HandsSpec,
    home: &Path,
    work: &Path,
    state: &Path,
) -> String {
    use brokkr_hands::hands::{git_facts, seal, StateKey};
    let sealed = seal(spec, home, work, &git_facts(work).unwrap(), None);
    serde_json::to_string(&sealed.for_run_state(StateKey::of(state))).unwrap()
}

/// [`reach_of`] the default box, its HOME beside the worktree, the test's
/// own and made ([`home_in`]): the root of the run state `state` beside the
/// worktree stands under it (#1091 ar14, W2).
fn reach(work: &Path) -> String {
    let beside = work.parent().unwrap();
    reach_of(
        &Default::default(),
        &home_in(beside),
        work,
        &beside.join("state"),
    )
}

/// The root of the run state `state` under the HOME [`reach`] seals beside
/// the worktree `tmp/work` (#1091 ar14, W2).
fn keyed(tmp: &Path, state: &Path) -> brokkr_hands::hands::Keyed {
    brokkr_hands::hands::Keyed::of(&home_in(tmp), state)
}

/// Ask the boundary itself, quietly, before a test claims it can build a box.
/// Nesting is refused by the engine-owned marker, not by an accidental kernel
/// policy or namespace nesting limit.
fn namespace_probe(program: &str) -> bool {
    Command::new(program)
        .args(["--ro-bind", "/", "/", "--", "true"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn can_create_namespace() -> bool {
    if std::env::var_os(brokkr_hands::hands::HANDS_BOX_ENV).is_some() {
        return false;
    }
    namespace_probe("bwrap")
}

#[test]
fn namespace_probe_requires_a_successful_namespace_not_only_a_binary() {
    assert!(!namespace_probe("/bin/false"));
    assert!(!namespace_probe("/definitely/not/a/binary"));
}

#[test]
fn hands_serve_lists_one_tool_and_runs_it_in_the_box() {
    if !can_create_namespace() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    // A recipe library's root, in the worktree the box binds (U8a).
    let artifacts = artifact_root(&work.join(".forge"));
    std::fs::write(work.join("hello.txt"), "from the worktree\n").unwrap();
    let (work_arg, root_arg) = (work.to_str().unwrap(), artifacts.to_str().unwrap());
    let mut child = crate::built::brokkr([
        "hands",
        "serve",
        "--workdir",
        work_arg,
        "--artifacts",
        root_arg,
        "--reach",
        &reach(&work),
        "--spec",
        "\"workspace\"",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap();
    {
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2025-06-18"}}}}"#).unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
        )
        .unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list"}}"#).unwrap();
        writeln!(stdin, r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"workspace","arguments":{{"command":"cat hello.txt; ls /home | wc -l"}}}}}}"#).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let replies: Vec<Value> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(replies.len(), 3);
    assert_eq!(replies[1]["result"]["tools"][0]["name"], "workspace");
    let text = replies[2]["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("from the worktree"), "{text}");
    assert!(
        text.contains("\n0\n"),
        "the host's homes are not in the box: {text}"
    );
    assert!(text.ends_with("[exit code: 0]"), "{text}");
}

/// A running `hands serve` pinged, answering: by then its session tree
/// stands.
fn pinged(server: &mut std::process::Child) {
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    writeln!(server.stdin.as_mut().unwrap(), "{ping}").unwrap();
    let mut reply = String::new();
    let mut out = std::io::BufReader::new(server.stdout.as_mut().unwrap());
    std::io::BufRead::read_line(&mut out, &mut reply).unwrap();
    assert_eq!(reply, "{\"id\":1,\"jsonrpc\":\"2.0\",\"result\":{}}\n");
}

/// The session root of the run state `tmp/state` that [`serving`] hands
/// its server, where every session tree stands: its root's, under the
/// HOME its reach seals (#1091 ar8, P1; ar14, W2).
fn sessions(tmp: &Path) -> PathBuf {
    keyed(tmp, &tmp.join("state")).path().join("hands")
}

/// A `hands serve` whose temporary directory is `tmp`, answering: its
/// session tree exists and its signal handler stands. Returns the server
/// and its tree. Its worktree is `tmp/work` and its run state `tmp/state`,
/// so its session tree stands beside the worktree, never in it (#1091), in
/// the run state's session root, never in `tmp` (#1091 ar8).
fn serving(tmp: &Path) -> (std::process::Child, PathBuf) {
    serving_under(tmp, "022")
}

/// [`serving`], the server started under `umask`, set in its own shell
/// before it execs, so no parallel test's umask moves.
fn serving_under(tmp: &Path, umask: &str) -> (std::process::Child, PathBuf) {
    let mut server = serve_command(tmp, umask).spawn().unwrap();
    pinged(&mut server);
    let prefix = format!("brokkr-hands-serve-{}-", server.id());
    let trees: Vec<PathBuf> = std::fs::read_dir(sessions(tmp))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with(&prefix)
        })
        .collect();
    assert_eq!(trees.len(), 1, "{trees:?}");
    (server, trees[0].clone())
}

/// The server [`serving_under`] starts, not started.
fn serve_command(tmp: &Path, umask: &str) -> Command {
    let artifacts = artifact_root(&tmp.join("state"));
    let work = tmp.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let (work_arg, root_arg) = (work.to_str().unwrap(), artifacts.to_str().unwrap());
    let set = "umask \"$1\"; shift; exec \"$@\"";
    let argv = crate::built_argv!([
        "hands",
        "serve",
        "--workdir",
        work_arg,
        "--artifacts",
        root_arg,
        "--reach",
        &reach(&work),
        "--spec",
        "\"workspace\"",
    ]);
    let mut server = Command::new("/bin/sh");
    server
        .args(["-c", set, "sh", umask])
        .args(&argv)
        .env_remove("XDG_CONFIG_HOME")
        .env("TMPDIR", tmp)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    server
}

/// A bundle a start admits, its seats' driver failing: the reap lines
/// are said before any seat speaks, so a failing driver is enough.
pub(crate) fn reap_bundle(tmp: &Path) -> PathBuf {
    let bundle = tmp.join("bundle");
    std::fs::create_dir_all(&bundle).unwrap();
    let policy = r#"{"phases":["work","review","done"],"initial":"work","terminal":["done"],
        "rules":[{"id":"W","from":"work","result":"complete","next":"review","reason":"built"},
                 {"id":"R","from":"review","result":"clean","next":"done","reason":"done"}]}"#;
    std::fs::write(bundle.join("policy.json"), policy).unwrap();
    std::fs::write(bundle.join("role.md"), "# seat\n").unwrap();
    // The exec driver's `false`: a failing seat with no model surface,
    // which SI2 does not judge past the lifted fence (U9b1).
    let seat = |result: &str| {
        format!(
            r#"{{"results":["{result}"],"role":"role.md","driver":{{"command":["{{brokkr}}","driver","exec","--","/bin/false"]}}}}"#
        )
    };
    let seats = format!(
        r#"{{"work":{},"review":{}}}"#,
        seat("complete"),
        seat("clean")
    );
    let config = format!(r#"{{"name":"reap","policy":"policy.json","seats":{seats}}}"#);
    std::fs::write(bundle.join("bundle.json"), config).unwrap();
    bundle
}

/// A start whose temporary directory is `tmp`, so it reaps and holds
/// `tmp`'s trees; its stderr names the run and says the reaping.
fn start_run(tmp: &Path, bundle: &Path) -> std::process::Output {
    let run = ["run", "--bundle", bundle.to_str().unwrap()];
    brokkr_in(tmp, &run)
        .args(["--feature", "reap"])
        .args(["--db", tmp.join("j.db").to_str().unwrap()])
        .args(["--repo", tmp.to_str().unwrap()])
        .output()
        .unwrap()
}

/// The next hands start in [`serving`]'s run state, its stdin closed so it
/// ends once its session stands: what it said on stderr. With every session
/// tree in the run state's session root, never under `TMPDIR`, it is the
/// start that reaps them (#1091 ar8, P1).
fn next_start(tmp: &Path) -> String {
    let started = started_in(tmp);
    assert!(started.status.success(), "{started:?}");
    String::from_utf8_lossy(&started.stderr).into_owned()
}

/// A hands start over `tmp/work` in the run state `tmp/state`, its stdin
/// closed so it ends once its session stands, or once it is refused.
fn started_in(tmp: &Path) -> std::process::Output {
    let (work, artifacts) = (tmp.join("work"), tmp.join("state/artifacts"));
    crate::built::brokkr([
        "hands",
        "serve",
        "--workdir",
        work.to_str().unwrap(),
        "--artifacts",
        artifacts.to_str().unwrap(),
        "--reach",
        &reach(&work),
    ])
    .stdin(Stdio::null())
    .output()
    .unwrap()
}

/// The launch's overlay version probe runs after layout discovery. At
/// that instant the test moves the adopter's folder. The boxed exec
/// reaches session placement before the evidence check refuses the
/// redirected artifact root. The stub never enters a namespace.
fn redirect_on_overlay_probe(root: &Path) -> std::ffi::OsString {
    bwrap_stub(
        root,
        r#"#!/bin/sh
if [ "$1" = --version ]; then
    if [ ! -L .brokkr ]; then
        mv .brokkr ../zzz && ln -s ../zzz .brokkr || exit 1
    fi
    printf 'bubblewrap 0.11.0\n'
    exit 0
fi
exit 65
"#,
    )
}

fn bwrap_stub(root: &Path, script: &str) -> std::ffi::OsString {
    use std::os::unix::fs::PermissionsExt;

    let bin = root.join("bin");
    std::fs::create_dir(&bin).unwrap();
    let probe = bin.join("bwrap");
    std::fs::write(&probe, script).unwrap();
    std::fs::set_permissions(probe, std::fs::Permissions::from_mode(0o700)).unwrap();
    let existing = std::env::var_os("PATH").unwrap();
    let paths = std::iter::once(bin).chain(std::env::split_paths(&existing));
    std::env::join_paths(paths).unwrap()
}

#[test]
fn the_boxed_dispatch_places_its_session_after_the_adopter_folder_moves() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let outer = repository(&root, "/nested/\n", &[]);
    let checkout = repository(&outer, "/.brokkr/state/\n", &[".brokkr/marker"]);
    let nested = outer.join("nested");
    std::fs::rename(checkout, &nested).unwrap();
    let state = nested.join(".brokkr/state");
    std::fs::create_dir(&state).unwrap();
    let home = home_in(&root);
    let keyed = brokkr_hands::hands::Keyed::of(&home, &state).path();
    let overlay = root.join("cache");
    std::fs::create_dir(&overlay).unwrap();
    let bundle = reap_bundle(&root);
    let config = bundle.join("bundle.json");
    let mut authored: Value = serde_json::from_slice(&std::fs::read(&config).unwrap()).unwrap();
    authored["seats"]["work"]["limits"] =
        serde_json::json!({"max_attempts": 1, "timeout_seconds": 30});
    authored["seats"]["work"]["hands"] =
        serde_json::json!({"kind": "workspace", "binds": [{"path": overlay, "mode": "overlay"}]});
    std::fs::write(config, authored.to_string()).unwrap();

    let db = root.join("run.db");
    let mut command = crate::built::brokkr([
        "run",
        "--no-view",
        "--feature",
        "redirected adopter",
        "--bundle",
    ]);
    command
        .current_dir(&nested)
        .env("HOME", &home)
        .env("TMPDIR", &root)
        .env("PATH", redirect_on_overlay_probe(&root))
        .arg(&bundle)
        .arg("--db")
        .arg(&db);
    let ran = own_git_rules(&mut command, &root).output().unwrap();

    let redirected = outer.join("zzz/state");
    assert_eq!(
        std::fs::read_link(nested.join(".brokkr")).unwrap(),
        Path::new("../zzz")
    );
    assert!(redirected.join("results").is_dir(), "{ran:?}");
    assert!(redirected.join("artifacts").is_dir(), "{ran:?}");
    assert!(redirected.join("secrets.env").is_file(), "{ran:?}");
    assert_eq!(ran.status.code(), Some(2), "{ran:?}");
    let sessions = keyed.join("hands");
    assert_eq!(std::fs::read_dir(&sessions).unwrap().count(), 0, "{ran:?}");
    assert!(keyed.join("scratch").is_dir(), "{ran:?}");
    for name in ["hands", "scratch"] {
        assert!(!redirected.join(name).exists());
    }
}

/// Each verb uses its own fresh sealed key, independently of the
/// artifacts path. The exec stub returns without running a seat; inside a
/// hands box (`/sys` unmounted), `exec` still places and cleans up its
/// session at its sealed key before H7's `/sys/block` scan refuses the box.
#[test]
fn serve_and_exec_each_place_a_session_at_their_sealed_key() {
    let tmp = tempfile::tempdir().unwrap();
    let (work, elsewhere) = (tmp.path().join("work"), tmp.path().join("elsewhere"));
    std::fs::create_dir_all(&work).unwrap();
    let artifacts = artifact_root(&elsewhere);
    let home = home_in(tmp.path());
    let path = bwrap_stub(tmp.path(), "#!/bin/sh\nexit 65\n");
    let boxed = std::env::var_os(brokkr_hands::hands::HANDS_BOX_ENV).is_some();
    for (verb, code) in [("serve", 0), ("exec", 65)] {
        let state = tmp.path().join(format!("{verb}-state"));
        let reach = reach_of(&Default::default(), &home, &work, &state);
        let sessions = keyed(tmp.path(), &state).path().join("hands");
        assert!(!sessions.exists());
        let mut command = crate::built::brokkr([
            "hands",
            verb,
            "--workdir",
            work.to_str().unwrap(),
            "--artifacts",
            artifacts.to_str().unwrap(),
            "--reach",
            &reach,
        ]);
        command.env("PATH", &path).env("HOME", &home);
        if verb == "exec" {
            command.args(["--", "true"]);
        }
        let ran = command.stdin(Stdio::null()).output().unwrap();
        if boxed && verb == "exec" {
            let refusal = "error: hands namespace: hands box: loop backing at '/sys/block' \
                           cannot be read (entity not found); no box is built\n";
            assert_eq!(ran.status.code(), Some(1), "{ran:?}");
            assert_eq!(String::from_utf8_lossy(&ran.stderr), refusal);
        } else {
            assert_eq!(ran.status.code(), Some(code), "{ran:?}");
        }
        assert_eq!(std::fs::read_dir(&sessions).unwrap().count(), 0);
    }
    let beside: Vec<_> = std::fs::read_dir(&elsewhere)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(beside, [artifacts]);
}

#[test]
fn sweep_and_doctor_list_a_linked_adopter_folder_without_reading_through_it() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let repo = repository(&root, "/.brokkr/\n", &[]);
    let outside = root.join("outside/state/scratch");
    std::fs::create_dir_all(&outside).unwrap();
    let data = outside.join("preserved");
    std::fs::write(&data, b"legacy data").unwrap();
    let link = repo.join(".brokkr");
    std::os::unix::fs::symlink("../outside", &link).unwrap();
    let home = home_in(&root);
    let db = root.join("journal.db");
    drop(brokkr_store::Store::open(&db).unwrap());
    let reason = "a link on the chain of an old layout position, so nothing through it is read";

    let run = |command: &mut Command| {
        command
            .current_dir(&repo)
            .env("HOME", &home)
            .arg("--db")
            .arg(&db);
        own_git_rules(command, &root).output().unwrap()
    };
    for args in [
        &["queue", "sweep"][..],
        &["queue", "sweep", "--dry-run"],
        &["doctor"],
    ] {
        let result = if args[0] == "doctor" {
            let Some(alone) = crate::isolated::alone() else {
                continue;
            };
            run(&mut alone.brokkr(args))
        } else {
            run(&mut crate::built::brokkr(args))
        };
        let said = String::from_utf8(result.stdout).unwrap();
        let expected = match args[0] {
            "doctor" => format!("warn     tree: {}: kept: {reason}", link.display()),
            "queue" => format!("sweep: kept {}: {reason}", link.display()),
            _ => unreachable!(),
        };
        assert!(
            said.lines().any(|line| line == expected),
            "{args:?}: {said}"
        );
        assert_eq!(std::fs::read(&data).unwrap(), b"legacy data");
        assert_eq!(std::fs::read_link(&link).unwrap(), Path::new("../outside"));
    }
}

/// #415, both halves: a SIGKILLed server leaves its tree, and the next
/// start reaps it while a live server's tree stays; SIGTERM ends a server
/// that removes its own tree on the way out, all of it however long that
/// takes: the server's own Git questions leave the signal to it. Mutation:
/// the signal observed only once the session stands.
#[test]
fn a_killed_servers_tree_is_reaped_at_the_next_start_and_a_live_ones_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let (mut killed, killed_tree) = serving(tmp.path());
    let (mut live, live_tree) = serving(tmp.path());
    killed.kill().unwrap();
    killed.wait().unwrap();
    assert!(killed_tree.is_dir(), "SIGKILL runs no cleanup");

    let stderr = next_start(tmp.path());
    // The start says each tree it reaped, once, before anything else.
    assert_eq!(
        stderr.lines().collect::<Vec<_>>(),
        [format!(
            "hands: reaped {}: its owner is dead and holds no lock",
            killed_tree.display()
        )],
        "{stderr}"
    );
    assert!(
        !killed_tree.exists(),
        "the start reaped the dead server's tree"
    );
    assert!(live_tree.is_dir(), "and kept the live one's");

    // Enough to remove that an exit beside the removal would leave some.
    let many = live_tree.join("many");
    std::fs::create_dir(&many).unwrap();
    for entry in 0..20_000 {
        std::fs::write(many.join(entry.to_string()), "").unwrap();
    }
    let term = Command::new("kill")
        .args(["-TERM", &live.id().to_string()])
        .status()
        .unwrap();
    assert!(term.success());
    // `wait` closes the child's stdin first, and an EOF that beat the
    // signal handler would end the server cleanly with 0. Hold it open,
    // so only the signal can end it.
    let stdin = live.stdin.take();
    assert_eq!(live.wait().unwrap().code(), Some(143));
    drop(stdin);
    assert!(!live_tree.exists(), "SIGTERM removes the server's own tree");
}

/// #1088: a server still waiting on Git for its place, here over a FIFO its
/// repository's configuration includes, is ended by the signal and not by the
/// question's deadline, and leaves no Git behind. Mutation: the signal
/// answered only once a session stands, or the exit without the question's
/// end.
#[test]
fn a_server_whose_placement_git_stalls_ends_at_the_signal() {
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let work = repository(tmp.path(), "", &[]);
    let mut server = serve_command(tmp.path(), "022");
    let (config, included) = (work.join(".git/config"), work.join(".git/inc.cfg"));
    let mut text = std::fs::read(&config).unwrap();
    text.extend(b"[include]\n\tpath = inc.cfg\n");
    std::fs::write(config, text).unwrap();
    let made = Command::new("mkfifo").arg(&included).status().unwrap();
    assert!(made.success());
    let mut server = server.spawn().unwrap();
    let within = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let poll = || {
        assert!(std::time::Instant::now() < within, "nothing in 30 s");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    // This open succeeds once Git waits to read, and its close lets Git go.
    let mut writer = std::fs::OpenOptions::new();
    writer.write(true).custom_flags(libc::O_NONBLOCK);
    let _writer = loop {
        match writer.open(&included) {
            Ok(writer) => break writer,
            Err(_) => poll(),
        }
    };
    let pid = rustix::process::Pid::from_child(&server);
    rustix::process::kill_process(pid, rustix::process::Signal::TERM).unwrap();
    let ended = loop {
        match server.try_wait().unwrap() {
            Some(ended) => break ended,
            None => poll(),
        }
    };
    assert_eq!(ended.code(), Some(143));
    assert!(!sessions(tmp.path()).exists(), "no session was made");
    let read = writer.open(&included).map_err(|error| error.raw_os_error());
    assert_eq!(read.err(), Some(Some(libc::ENXIO)), "Git still reads it");
}

/// #1091 ar4, A4: a server started under umask 0777 makes its lock 0600,
/// so once it is SIGKILLed the next start's reaper can open it, and
/// removes the dead tree.
#[test]
fn a_server_killed_under_umask_777_has_its_tree_reaped_at_the_next_start() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let (mut killed, tree) = serving_under(tmp.path(), "777");
    let lock = std::fs::metadata(tree.join(".owner.lock")).unwrap();
    let lock = lock.permissions().mode() & 0o7777;
    killed.kill().unwrap();
    let killed = killed.wait().unwrap();
    assert!(
        !killed.success() && tree.is_dir(),
        "SIGKILL runs no cleanup"
    );
    let (stderr, reaped) = reaping(tmp.path(), &tree);
    assert!(stderr.lines().any(|line| line == reaped), "{stderr}");
    assert!(!tree.exists(), "the start reaped the dead server's tree");
    assert_eq!(lock, 0o600, "its lock was its owner's to read");
}

/// #1091 ar11, R2: no reap touches a tree before its chain is admitted. A
/// run state whose session root is a real directory at 0755, holding a
/// dead owner's free tree at 0500, and whose seat scratch root is a file:
/// a start in it refuses, as its session cannot be placed there, and its
/// reap kept the root whole and said why, so the tree and both modes
/// stand as they were. Removal control: reap before admitting again (the
/// judgement in the protocol's `admitted::entered` skipped), and the tree
/// is removed.
#[test]
fn a_start_in_a_rejected_run_state_leaves_its_trees_and_their_modes() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    // The run state's root, under the test's HOME, made by the walk.
    let root = keyed(tmp.path(), &tmp.path().join("state"));
    root.anchor().unwrap();
    let state = root.path();
    let (sessions, work) = (sessions(tmp.path()), tmp.path().join("work"));
    std::fs::create_dir_all(&work).unwrap();
    let uuid = "123e4567-e89b-12d3-a456-426614174000";
    let tree = sessions.join(format!("brokkr-hands-serve-{}-{uuid}", dead_pid()));
    std::fs::create_dir_all(&tree).unwrap();
    unheld(&tree);
    std::fs::write(state.join("scratch"), "").unwrap();
    artifact_root(&tmp.path().join("state"));
    mode(&sessions, 0o755);
    mode(&tree, 0o500);
    let started = started_in(tmp.path());
    let stderr = String::from_utf8_lossy(&started.stderr);
    assert!(!started.status.success(), "{stderr}");
    let kept = format!(
        "hands: kept {}: its run state is not admitted, so nothing in it is reaped: {}: Not a \
         directory (os error 20)",
        sessions.display(),
        state.join("scratch").display()
    );
    assert_eq!(stderr.lines().next(), Some(kept.as_str()), "{stderr}");
    let mode_of = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o7777;
    assert!(tree.is_dir(), "the tree stands");
    assert_eq!((mode_of(&sessions), mode_of(&tree)), (0o755, 0o500));
    mode(&tree, 0o700);
}

/// #1091 ar15, H1: an ordinary run's start never reaps, counts or names a
/// tree at an old layout position. A dead owner's free tree in
/// `<repo>/.forge/hands`, its chain the engine's at 0700, stands after
/// `brokkr run`, and nothing the start says names it. Removal control: the
/// parent commit's `reap_at_start`, which called `reap_run_state`, reaps
/// it (this test inverts that commit's
/// `a_runs_start_reaps_a_dead_tree_in_its_run_states_session_root`).
#[test]
fn a_runs_start_never_reaps_a_tree_at_an_old_layout_position() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join(".forge");
    for root in [&state, &state.join("hands"), &state.join("scratch")] {
        std::fs::create_dir_all(root).unwrap();
        mode(root, 0o700);
    }
    let uuid = "123e4567-e89b-12d3-a456-426614174000";
    let tree = (state.join("hands")).join(format!("brokkr-hands-serve-{}-{uuid}", dead_pid()));
    std::fs::create_dir(&tree).unwrap();
    unheld(&tree);
    let started = start_run(tmp.path(), &reap_bundle(tmp.path()));
    let stderr = String::from_utf8_lossy(&started.stderr);
    assert!(!stderr.contains(&tree.display().to_string()), "{stderr}");
    assert!(tree.is_dir(), "the legacy tree stands: {stderr}");
}

/// #1091 ar12, H3: no cleanup of the engine's temporary directory runs
/// before its admission. A library's run state whose session root is a
/// real directory at 0755, a chain the run state's admission refuses,
/// holding a dead owner's free tree at 0500: an ordinary run's start, the
/// sweep's dry run and its pass, each with `TMPDIR` aliasing that session
/// root, by its own path and through a link, leave the tree and both
/// modes, and none names the tree. Removal control: open the temporary
/// directory as named, following a link, and judge nothing
/// (`admitted::temporary` listing it at once), and the start reaps the
/// tree.
#[test]
fn a_temporary_directory_aliasing_a_rejected_session_root_is_never_reaped() {
    let tmp = tempfile::tempdir().unwrap();
    let (sessions, alias) = (tmp.path().join(".forge/hands"), tmp.path().join("alias"));
    std::os::unix::fs::symlink(".forge/hands", &alias).unwrap();
    never_reaped(tmp.path(), &sessions, &[&sessions, &alias]);
}

/// #1091 ar13, O1: no reap reaches a session root through a link at a
/// parent component of the engine's temporary directory. Another
/// library's run state beside the workspace's, its session root a real
/// directory at 0755 holding a dead owner's free tree at 0500, named as
/// `TMPDIR` through a link at its parent (`up -> other/.forge`): an
/// ordinary run's start, the sweep's dry run and its pass each leave the
/// tree and both modes, none names the tree, and each says the temporary
/// directory is refused at that link, typed as a link (`Misplaced::Linked`,
/// ar14 M5). Removal control: open the directory
/// above the temporary directory as named again, following a link
/// (admitted.rs's old `above`), and the start reaps the tree.
#[test]
fn a_link_at_a_parent_of_the_temporary_directory_refuses_its_reap() {
    let tmp = tempfile::tempdir().unwrap();
    let (up, other) = (tmp.path().join("up"), tmp.path().join("other/.forge"));
    std::os::unix::fs::symlink("other/.forge", &up).unwrap();
    let aliased = up.join("hands");
    let said = never_reaped(tmp.path(), &other.join("hands"), &[&aliased]);
    let kept = format!(
        " {}: the temporary directory is not admitted, so nothing in it is reaped: hands run \
         state '{}' would be placed through '{}', which is a link; no run state is placed \
         through one, so its sessions and seat scratch stand only where it is named\n",
        aliased.display(),
        tmp.path().display(),
        up.display()
    );
    for said in said {
        assert!(said.contains(&kept), "{said}");
    }
}

/// A dead owner's free tree at 0500 in the session root `sessions` at
/// 0755, a chain its run state's admission refuses, beside the library's
/// own run state at `tmp`: an ordinary run's start, the sweep's dry run and
/// its pass there, each with `TMPDIR` at each of `aliases`, leave the tree
/// and both modes, and none names the tree. What each said.
fn never_reaped(tmp: &Path, sessions: &Path, aliases: &[&Path]) -> Vec<String> {
    use std::os::unix::fs::PermissionsExt;
    let state = tmp.join(".forge");
    let theirs = sessions.parent().unwrap();
    for root in [&state, &state.join("hands"), &state.join("scratch")] {
        std::fs::create_dir_all(root).unwrap();
        mode(root, 0o700);
    }
    for root in [theirs, sessions, &theirs.join("scratch")] {
        std::fs::create_dir_all(root).unwrap();
        mode(root, 0o700);
    }
    let uuid = "123e4567-e89b-12d3-a456-426614174000";
    let tree = sessions.join(format!("brokkr-hands-serve-{}-{uuid}", dead_pid()));
    std::fs::create_dir(&tree).unwrap();
    unheld(&tree);
    let (bundle, db) = (reap_bundle(tmp), state.join("forge.db"));
    let journal = ["--db", db.to_str().unwrap()];
    let run = [
        "run",
        "--bundle",
        bundle.to_str().unwrap(),
        "--feature",
        "reap",
    ];
    let run = [&run[..], &journal, &["--repo", tmp.to_str().unwrap()]].concat();
    let (dry, pass) = (
        ["queue", "sweep", "--dry-run", journal[0], journal[1]],
        ["queue", "sweep", journal[0], journal[1]],
    );
    // The journal the dry run opens, made by a pass whose `TMPDIR` is
    // the test's own, once the run state's chain is one it refuses.
    mode(sessions, 0o755);
    let made = brokkr_in(tmp, &pass).output().unwrap();
    assert!(made.status.success(), "{made:?}");
    let mode_of = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o7777;
    let mut saids = Vec::new();
    for aliased in aliases {
        for args in [&dry[..], &pass, &run] {
            mode(sessions, 0o755);
            mode(&tree, 0o500);
            let ran = brokkr_in(tmp, args)
                .env("TMPDIR", aliased)
                .output()
                .unwrap();
            let (out, err) = (ran.stdout, ran.stderr);
            let said = String::from_utf8_lossy(&[out, err].concat()).into_owned();
            assert!(ran.status.success() || args[0] == "run", "{args:?}: {said}");
            assert!(tree.is_dir(), "{args:?} over {aliased:?}: {said}");
            assert_eq!((mode_of(sessions), mode_of(&tree)), (0o755, 0o500));
            assert!(!said.contains(&tree.display().to_string()), "{said}");
            saids.push(said);
        }
    }
    mode(&tree, 0o700);
    saids
}

/// The next start on [`serving`]'s run state: what it said on stderr, and
/// the line that says it reaped `tree`.
fn reaping(tmp: &Path, tree: &Path) -> (String, String) {
    let reaped = format!(
        "hands: reaped {}: its owner is dead and holds no lock",
        tree.display()
    );
    (next_start(tmp), reaped)
}

/// The first file `mktemp` made in a call's private tmp under a server's
/// `tree`, once one stands: the call's scratch is `call-<uuid>`.
fn a_calls_temporary_file(tree: &Path) -> Option<PathBuf> {
    let calls = std::fs::read_dir(tree).ok()?.flatten();
    let tmps = calls.filter(|call| call.file_name().to_string_lossy().starts_with("call-"));
    let made = tmps.filter_map(|call| std::fs::read_dir(call.path().join("tmp")).ok());
    let mut made = made.flatten().flatten();
    made.find(|file| file.file_name().to_string_lossy().starts_with("tmp."))
        .map(|file| file.path())
}

/// #1091, the kill: a server SIGKILLed while its call's `mktemp` file
/// stands in the call's private tmp leaves both in the server's tree, and
/// the next start's hands reaper, the one that reaps every dead session,
/// removes the tree and the file with it.
#[test]
fn a_killed_calls_mktemp_file_is_reaped_with_its_servers_tree() {
    if !can_create_namespace() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let (mut server, tree) = serving(tmp.path());
    let call = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"workspace","arguments":{"command":"mktemp && sleep 60","timeoutMs":120000}}}"#;
    writeln!(server.stdin.as_mut().unwrap(), "{call}").unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let made = loop {
        if let Some(made) = a_calls_temporary_file(&tree) {
            break made;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no mktemp file in {tree:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    server.kill().unwrap();
    server.wait().unwrap();
    assert!(made.is_file(), "SIGKILL runs no cleanup");

    let (stderr, reaped) = reaping(tmp.path(), &tree);
    assert_eq!(stderr.lines().next(), Some(reaped.as_str()), "{stderr}");
    assert!(!made.exists() && !tree.exists(), "the reaper took both");
}

/// #468: a hostile tree name reaches the terminal through the same safe
/// renderer as every other operator-facing line. For a directory planted
/// under a shared `TMPDIR`, the renderer marks bidi characters and drops
/// ESC, CR and LF. A newline inside the name cannot pose as one of the
/// renderer's own separators.
#[test]
fn a_hostile_tree_name_is_said_sanitized() {
    let tmp = tempfile::tempdir().unwrap();
    let dead = dead_pid().to_string();
    let uuid = "123e4567-e89b-12d3-a456-426614174000";
    let esc_bidi = tmp
        .path()
        .join(format!("brokkr-hands-\u{1b}esc\u{202e}bidi-{dead}-{uuid}"));
    std::fs::create_dir_all(&esc_bidi).unwrap();
    let line_break = tmp.path().join(format!(
        "brokkr-hands-x\nhands: reaped FORGED\r\n-{dead}-{uuid}"
    ));
    std::fs::create_dir_all(&line_break).unwrap();
    unheld(&esc_bidi);
    unheld(&line_break);

    let bundle = reap_bundle(tmp.path());
    let started = start_run(tmp.path(), &bundle);
    let stderr = String::from_utf8_lossy(&started.stderr);

    let golden = |name: String| {
        format!(
            "hands: reaped {}: its owner is dead and holds no lock",
            tmp.path().join(name).display()
        )
    };
    let mut said = stderr
        .lines()
        .filter(|line| line.starts_with("hands: reaped "))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let mut expected = vec![
        golden(format!("brokkr-hands-esc<U+202E>bidi-{dead}-{uuid}")),
        golden(format!("brokkr-hands-xhands: reaped FORGED-{dead}-{uuid}")),
    ];
    said.sort_unstable();
    expected.sort_unstable();
    assert_eq!(said, expected, "{stderr}");
    assert!(
        !stderr.contains(['\u{1b}', '\u{202e}', '\r']),
        "the hostile bytes do not reach the terminal: {stderr}"
    );
    assert!(
        !esc_bidi.exists() && !line_break.exists(),
        "the start reaped the hostile trees"
    );
}

/// A dead owner's lock file outlives it, and the reaper reads one no
/// process holds as free. A tree with no lock file at all is kept and
/// said, never reaped (0.13.0), so a reaping test plants this.
fn unheld(tree: &Path) {
    std::fs::write(tree.join(".owner.lock"), "").unwrap();
}

fn mode(path: &Path, bits: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(bits)).unwrap();
}

/// #620: a dead tree the start would reap but cannot remove is said on
/// stderr, with the removal's error, and its root is left for the next
/// pass. The walk unseals and empties the tree first, and fails on the
/// root's own unlink, so the reaping root itself is read-only while the
/// journal stays in the writable directory above it.
#[test]
fn an_unremovable_dead_tree_is_said_at_the_start() {
    let tmp = tempfile::tempdir().unwrap();
    let reap = tmp.path().join("reap");
    std::fs::create_dir(&reap).unwrap();
    let uuid = "123e4567-e89b-12d3-a456-426614174000";
    let tree = reap.join(format!("brokkr-hands-exec-{}-{uuid}", dead_pid()));
    let sealed = tree.join("sealed");
    std::fs::create_dir_all(&sealed).unwrap();
    std::fs::write(sealed.join("call"), "").unwrap();
    unheld(&tree);
    mode(&sealed, 0o500);

    let bundle = reap_bundle(tmp.path());
    let mut command = brokkr_in(tmp.path(), &["run", "--bundle", bundle.to_str().unwrap()]);
    command
        .env("TMPDIR", &reap)
        .args(["--feature", "reap"])
        .args(["--db", tmp.path().join("j.db").to_str().unwrap()])
        .args(["--repo", tmp.path().to_str().unwrap()]);
    mode(&reap, 0o500);
    let started = command.output().unwrap();
    mode(&reap, 0o700);
    let stderr = String::from_utf8_lossy(&started.stderr);

    assert_eq!(
        stderr.lines().nth(1),
        Some(
            format!(
                "hands: kept {}: it cannot be removed: Permission denied (os error 13)",
                tree.display()
            )
            .as_str()
        ),
        "{stderr}"
    );
    assert!(tree.is_dir(), "the root is left for the next pass");
    assert!(
        !sealed.exists(),
        "the walk unsealed and emptied the tree first"
    );
}

#[test]
fn hands_exec_runs_the_command_whole_and_returns_its_code() {
    if !can_create_namespace() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (work, artifacts) = (dir.path().join("work"), artifact_root(dir.path()));
    std::fs::create_dir_all(&work).unwrap();
    let secret = dir.path().join("secret");
    std::fs::write(&secret, "x").unwrap();
    // `hands exec` over the worktree, beside the engine's artifact root,
    // built from the reach sealed for it.
    let sealed = reach(&work);
    let exec = |rest: &[&str]| {
        let (work, artifacts) = (work.to_str().unwrap(), artifacts.to_str().unwrap());
        let mut command =
            crate::built::brokkr(["hands", "exec", "--workdir", work, "--artifacts", artifacts]);
        command.args(["--reach", &sealed]).args(rest);
        command
    };
    let ok = exec(&["--", "bash", "-c", "echo boxed > out.txt"])
        .status()
        .unwrap();
    assert!(ok.success());
    assert_eq!(
        std::fs::read_to_string(work.join("out.txt")).unwrap(),
        "boxed\n"
    );
    let hidden = exec(&["--", "cat", secret.to_str().unwrap()])
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert_eq!(hidden.code(), Some(1), "the host file is not in the box");
    let code = exec(&["--", "bash", "-c", "exit 7"]).status().unwrap();
    assert_eq!(code.code(), Some(7));
    // A spec that does not parse is refused before anything spawns.
    let bad = exec(&["--spec", "{\"kind\":\"mitten\"}", "--", "true"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("--spec"));
    // And the boxed binary can call itself: the exec driver dispatch shape.
    let version = crate::built_argv!(["--version"]);
    let child: Vec<_> = std::iter::once("--")
        .chain(version.iter().map(String::as_str))
        .collect();
    let selfcall = exec(&child).output().unwrap();
    assert!(
        selfcall.status.success(),
        "{}",
        String::from_utf8_lossy(&selfcall.stderr)
    );
    assert!(String::from_utf8_lossy(&selfcall.stdout).starts_with("brokkr "));

    let bundle = dir.path().join("bundle");
    std::fs::create_dir_all(&bundle).unwrap();
    std::fs::write(
        bundle.join("outside.sh"),
        "#!/bin/sh\nprintf 'bundle script ran\\n' > bundle-ran.txt\n",
    )
    .unwrap();
    let bundle = bundle.to_str().unwrap();
    let outside = exec(&[
        "--bundle-root",
        bundle,
        "--",
        "sh",
        "/runtime/bundle/outside.sh",
    ])
    .output()
    .unwrap();
    assert!(
        outside.status.success(),
        "{}",
        String::from_utf8_lossy(&outside.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(work.join("bundle-ran.txt")).unwrap(),
        "bundle script ran\n"
    );
}

/// #570: the box's private `/tmp` and its home are owner-only whatever
/// the caller's umask. Under 002, Ubuntu's default, a umask-made
/// directory would be group-writable 775, and the capability broker's
/// ancestry guard refuses every plan whose path walks one, so no plan
/// would ever serve. The umask is process-wide, so it is set in the
/// child that execs the binary, never in this test process, where it
/// would race every parallel test.
#[test]
fn the_box_private_tmp_and_home_are_owner_only_under_umask_002() {
    if !can_create_namespace() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("tree");
    std::fs::create_dir(&work).unwrap();
    let seen = Command::new("sh")
        .args([
            "-c",
            &format!(
                "umask 002; exec {} --workdir \"$1\" --artifacts \"$2\" \
                 --reach \"$3\" -- stat -c '%a %n' /tmp /runtime/home",
                crate::built_shell_line!(["hands", "exec"])
            ),
            "sh",
            work.to_str().unwrap(),
            artifact_root(dir.path()).to_str().unwrap(),
            &reach(&work),
        ])
        .output()
        .unwrap();
    assert!(
        seen.status.success(),
        "{}",
        String::from_utf8_lossy(&seen.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&seen.stdout),
        "700 /tmp\n700 /runtime/home\n",
        "the box's private dirs ignore the caller's umask"
    );
}

/// The verifier runs CI's non-Rust lint list from the repository's own
/// `scripts/` before clippy; a verifier workspace has no file those lints
/// read, so its list is one that reports so.
fn lint_list(work: &Path) {
    std::fs::create_dir_all(work.join("scripts")).unwrap();
    std::fs::write(
        work.join("scripts/lint-non-rust.sh"),
        "echo 'lint-non-rust: 0 of 0 lints ran clean'\n",
    )
    .unwrap();
}

fn verifier_workspace() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::create_dir_all(dir.path().join("scripts")).unwrap();
    std::fs::create_dir_all(dir.path().join("recipes/self")).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../recipes/brokkr-fast/scripts/verify-seat.sh"),
        dir.path().join("scripts/verify-seat.sh"),
    )
    .unwrap();
    lint_list(dir.path());
    std::fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname='brokkr-cli'\nversion='0.0.0'\nedition='2021'\n",
    )
    .unwrap();
    // Byte for byte what cargo writes, header included: a lockfile cargo
    // rewrites would dirty the tree the verify seat is verifying.
    std::fs::write(
        dir.path().join("Cargo.lock"),
        "# This file is automatically @generated by Cargo.\n\
         # It is not intended for manual editing.\n\
         version = 4\n\n[[package]]\nname = \"brokkr-cli\"\nversion = \"0.0.0\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("src/main.rs"),
        r#"fn main() {}
#[test]
fn named_pass() {
    assert_eq!(2 + 2, 4);
}
#[test]
fn named_fail_when_requested() {
    if std::path::Path::new("FAIL").exists() {
        panic!("FAILED DECISIVE\tRED\rLINE");
    }
}
"#,
    )
    .unwrap();
    let result = dir.path().join("result.json");
    std::fs::write(
        dir.path().join("prompt.md"),
        format!("result contract\n\n    {}\n", result.display()),
    )
    .unwrap();
    dir
}

/// A deliberately tiny named suite proves both result arms. If its Cargo
/// process encounters any box-building test, that test sees `BROKKR_HANDS_BOX`
/// and skips explicitly; termination never depends on the host kernel refusing
/// another namespace.
#[test]
fn boxed_verify_seat_reports_pass_and_quotes_a_real_failure() {
    if !can_create_namespace() {
        return;
    }
    // A HOME of the test's own, the operator's toolchain linked in it, which
    // the reach seals and the run state's root stands under, never the
    // operator's (#1091 ar14, W2).
    let homes = tempfile::tempdir().unwrap();
    let own = crate::engine::toolchain_home_in(homes.path());
    let home = own.display();
    let spec = serde_json::json!({
        "kind": "workspace", "network": false,
        "binds": [
            {"path": format!("{home}/.cargo"), "mode": "overlay", "mask": ["credentials.toml", "credentials"]},
            {"path": format!("{home}/.rustup"), "mode": "ro"}
        ]
    })
    .to_string();
    let work = verifier_workspace();
    let artifacts = artifact_root(work.path());
    let parsed = brokkr_hands::hands::HandsSpec::parse(&serde_json::from_str(&spec).unwrap());
    let sealed = reach_of(&parsed.unwrap(), &own, work.path(), work.path());
    for (failing, expected) in [(false, "pass"), (true, "fail")] {
        if failing {
            std::fs::write(work.path().join("FAIL"), "fail this named test\n").unwrap();
        }
        let output = crate::built::brokkr([
            "hands",
            "exec",
            "--workdir",
            work.path().to_str().unwrap(),
            "--artifacts",
            artifacts.to_str().unwrap(),
            "--reach",
            &sealed,
            "--spec",
            &spec,
            "--",
            "bash",
            "scripts/verify-seat.sh",
            "prompt.md",
        ])
        .output()
        .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let result: Value =
            serde_json::from_slice(&std::fs::read(work.path().join("result.json")).unwrap())
                .unwrap();
        assert_eq!(result["result"], expected, "{result}");
        if failing {
            let notes = result["notes"].as_str().unwrap();
            assert!(notes.contains("DECISIVE\tRED\rLINE"), "{result}");
            let failed_test = notes.find("named_fail_when_requested").unwrap();
            let panic = notes.find("panicked at").unwrap();
            let failed_summary = notes.find("test result: FAILED").unwrap();
            let counts = notes.find("counts:").unwrap();
            assert!(failed_test < panic, "{result}");
            assert!(panic < failed_summary, "{result}");
            assert!(failed_summary < counts, "{result}");
        }
    }
}

/// Compile and execute a shipped exec site, not a hand-built `hands exec`
/// argv. The repository deliberately has no scripts directory: reaching the
/// terminal verify-fail rule proves the `./` entry resolved through the
/// shipped bundle root inside the box and wrote a valid result.
#[test]
fn a_shipped_compiled_exec_site_runs_its_script_outside_the_worktree() {
    if !can_create_namespace() {
        return;
    }
    let output = shipped_exec_site(&std::env::temp_dir());
    assert_eq!(
        output.status.code(),
        Some(3),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Run the shipped verify bundle, its box's session under `tmp`.
fn shipped_exec_site(tmp: &Path) -> std::process::Output {
    let work = verifier_workspace();
    std::fs::remove_dir_all(work.path().join("scripts")).unwrap();
    std::fs::write(work.path().join("FAIL"), "select the named failing test\n").unwrap();
    let journal = tempfile::tempdir().unwrap();
    let root = workspace().canonicalize().unwrap();
    crate::built::brokkr([
        "run",
        "--bundle",
        root.join("recipes/verify").to_str().unwrap(),
        "--feature",
        "prove the shipped bundle script mount",
        "--db",
        journal.path().join("canonical.db").to_str().unwrap(),
        "--repo",
        work.path().to_str().unwrap(),
    ])
    .current_dir(&root)
    .env("TMPDIR", tmp)
    .env("HOME", crate::engine::toolchain_home_in(journal.path()))
    .output()
    .unwrap()
}

/// A scratch repository holding the shipped shipper, `fast`'s, which
/// every recipe with an exec ship seat runs (#359).
fn ship_seat_work() -> tempfile::TempDir {
    let work = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(work.path().join("scripts")).unwrap();
    std::fs::copy(
        workspace().join("recipes/fast/scripts/ship-seat.sh"),
        work.path().join("scripts/ship-seat.sh"),
    )
    .unwrap();
    assert!(Command::new("git")
        .args(["init", "-q"])
        .current_dir(work.path())
        .status()
        .unwrap()
        .success());
    work
}

#[test]
fn ship_seat_exits_nonzero_when_ledger_generation_fails() {
    let work = ship_seat_work();
    let result = work.path().join("result.json");
    std::fs::write(
        work.path().join("prompt.md"),
        format!(
            "Run context (journal-derived, read-only):\n```json\n{{\n  \"journal\": \"state/custom.db\",\n  \"last_decision\": {{\n    \"inputs\": {{\n      \"rule_id\": \"SHIP-READY\"\n    }},\n    \"rule_id\": \"REVIEW-CLEAN\"\n  }},\n  \"run_id\": \"known-run\"\n}}\n```\n\n## Result contract — MANDATORY\n\n    {}\n",
            result.display()
        ),
    )
    .unwrap();
    let output = Command::new("bash")
        .args(["scripts/ship-seat.sh", "prompt.md", "/bin/false"])
        .current_dir(work.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(!result.exists(), "a failed ledger must not type ready");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("ledger generation failed"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn closeout_result(recorded: Option<&str>, dirty: bool) -> Value {
    let work = ship_seat_work();
    for args in [
        ["config", "user.email", "proof@example.invalid"].as_slice(),
        ["config", "user.name", "Proof"].as_slice(),
    ] {
        assert!(Command::new("git")
            .args(args)
            .current_dir(work.path())
            .status()
            .unwrap()
            .success());
    }
    std::fs::write(work.path().join("tracked"), "clean\n").unwrap();
    std::fs::write(
        work.path().join(".gitignore"),
        ".forge/\nprompt.md\nresult.json\nscripts/\n",
    )
    .unwrap();
    assert!(Command::new("git")
        .args(["add", "tracked", ".gitignore"])
        .current_dir(work.path())
        .status()
        .unwrap()
        .success());
    assert!(Command::new("git")
        .args(["-c", "commit.gpgsign=false", "commit", "-qm", "base"])
        .current_dir(work.path())
        .status()
        .unwrap()
        .success());
    let head = String::from_utf8(
        Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(work.path())
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    if let Some(recorded) = recorded {
        let recorded = if recorded == "HEAD" {
            head.trim()
        } else {
            recorded
        };
        std::fs::create_dir_all(work.path().join(".forge/ledger")).unwrap();
        std::fs::write(
            work.path().join(".forge/ledger/known-run.md"),
            format!("Repository head: `{recorded}`\n"),
        )
        .unwrap();
    }
    if dirty {
        std::fs::write(work.path().join("tracked"), "dirty\n").unwrap();
    }
    let result = work.path().join("result.json");
    std::fs::write(
        work.path().join("prompt.md"),
        format!(
            "Run context (journal-derived, read-only):\n```json\n{{\n  \"last_decision\": {{\n    \"rule_id\": \"SHIP-READY\"\n  }},\n  \"run_id\": \"known-run\"\n}}\n```\n\n    {}\n",
            result.display()
        ),
    )
    .unwrap();
    let output = Command::new("bash")
        .args(["scripts/ship-seat.sh", "prompt.md"])
        .current_dir(work.path())
        .output()
        .unwrap();
    assert!(output.status.success());
    serde_json::from_slice(&std::fs::read(result).unwrap()).unwrap()
}

#[test]
fn ship_closeout_states_every_discrepancy_plainly() {
    for (recorded, dirty, phrase) in [
        (None, false, "ledger .forge/ledger/known-run.md is missing"),
        (Some("0000000"), true, "close-out discrepancies"),
        (Some("HEAD"), true, "HEAD still matches ledger"),
        (Some("0000000"), false, "worktree is clean"),
        (Some("HEAD"), false, "close-out confirmed"),
    ] {
        let result = closeout_result(recorded, dirty);
        assert_eq!(result["result"], "shipped");
        assert!(
            result["notes"].as_str().unwrap().contains(phrase),
            "{result}"
        );
    }
}

#[test]
fn ship_first_entry_records_a_dirty_tree_after_writing_the_ledger() {
    let work = ship_seat_work();
    std::fs::write(work.path().join("dirty"), "yes\n").unwrap();
    let fake = work.path().join("ledger-command");
    std::fs::write(
        &fake,
        "#!/bin/sh\n[ \"$1 $2\" = 'stats ledger' ] || exit 9\nmkdir -p .forge/ledger\nprintf 'Repository head: `none`\\n' > .forge/ledger/known-run.md\n",
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&fake).unwrap().permissions();
    use std::os::unix::fs::PermissionsExt;
    permissions.set_mode(0o755);
    std::fs::set_permissions(&fake, permissions).unwrap();
    let result = work.path().join("result.json");
    std::fs::write(
        work.path().join("prompt.md"),
        format!(
            "```json\n{{\n  \"journal\": \"journal.db\",\n  \"last_decision\": {{\n    \"rule_id\": \"REVIEW-CLEAN\"\n  }},\n  \"run_id\": \"known-run\"\n}}\n```\n\n    {}\n",
            result.display()
        ),
    )
    .unwrap();
    let output = Command::new("bash")
        .args(["scripts/ship-seat.sh", "prompt.md", fake.to_str().unwrap()])
        .current_dir(work.path())
        .output()
        .unwrap();
    assert!(output.status.success());
    let result: Value = serde_json::from_slice(&std::fs::read(result).unwrap()).unwrap();
    assert_eq!(result["result"], "ready");
    assert!(result["notes"]
        .as_str()
        .unwrap()
        .contains("worktree discrepancy"));
}

#[test]
fn a_machine_proof_runs_the_boxed_verify_and_ship_scripts_end_to_end() {
    if !can_create_namespace() {
        return;
    }
    let (work, output) = machine_proof(&std::env::temp_dir());
    assert!(
        output.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let ledger_dir = work.path().join(".forge/ledger");
    assert_eq!(std::fs::read_dir(ledger_dir).unwrap().count(), 1);
}

/// Run the boxed verify and ship scripts through a one-off bundle; the
/// workspace is returned for the ledger the ship seat writes into it. The
/// boxes' sessions go under `tmp`.
fn machine_proof(tmp: &Path) -> (tempfile::TempDir, std::process::Output) {
    let work = verifier_workspace();
    let journal = tempfile::tempdir().unwrap();
    let journal_db = journal.path().join("canonical.db");
    std::fs::remove_dir_all(work.path().join("scripts")).unwrap();
    lint_list(work.path());
    std::fs::create_dir_all(work.path().join("adapters")).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters/exec.json"),
        work.path().join("adapters/exec.json"),
    )
    .unwrap();
    let strategy = tempfile::tempdir().unwrap();
    let bundle = strategy.path().join("bundle");
    std::fs::create_dir_all(&bundle).unwrap();
    std::fs::create_dir_all(bundle.join("scripts")).unwrap();
    // Brokkr's verifier is brokkr-fast's (decision 0091 ruling 3); the
    // shipper is fast's.
    for (layer, script) in [("brokkr-fast", "verify-seat.sh"), ("fast", "ship-seat.sh")] {
        std::fs::copy(
            workspace()
                .join("recipes")
                .join(layer)
                .join("scripts")
                .join(script),
            bundle.join("scripts").join(script),
        )
        .unwrap();
    }
    std::fs::write(
        bundle.join("policy.json"),
        r#"{
      "schema":"forge.phase-machine/v1","phases":["verify","ship","done","stop"],
      "initial":"verify","terminal":["done","stop"],"shippable_from":["ship"],"rules":[
        {"id":"V","from":"verify","result":"pass","next":"ship","reason":"green"},
        {"id":"VF","from":"verify","result":"fail","next":"stop","reason":"red"},
        {"id":"SHIP-READY","from":"ship","result":"ready","next":"ship","reason":"ledger"},
        {"id":"S","from":"ship","result":"shipped","next":"done","reason":"closed"}
      ]}"#,
    )
    .unwrap();
    // The run's own HOME, its toolchain linked in: the box binds the
    // toolchain from where the run's HOME names it.
    let home = crate::engine::toolchain_home_in(journal.path());
    let home = home.display();
    let hands = serde_json::json!({"kind":"workspace","network":false,"binds":[
        {"path":format!("{home}/.cargo"),"mode":"overlay","mask":["credentials.toml","credentials"]},
        {"path":format!("{home}/.rustup"),"mode":"ro"}
    ]});
    let config = serde_json::json!({"name":"script-proof","policy":"policy.json","protected_phase":"ship","seats":{
        "verify":{"results":["pass","fail"],"class":"gate","hands":hands.clone(),
          "driver":{"command":["{brokkr}","driver","exec","--","bash","./scripts/verify-seat.sh","{prompt_file}"]}},
        "ship":{"results":["ready","shipped"],"class":"gate","hands":{"kind":"workspace","network":false,"binds":[]},
          "driver":{"command":["{brokkr}","driver","exec","--","bash","./scripts/ship-seat.sh","{prompt_file}","{brokkr}"]}}
    }});
    std::fs::write(
        bundle.join("bundle.json"),
        serde_json::to_vec_pretty(&config).unwrap(),
    )
    .unwrap();
    // The run's own state, which the engine writes under the folder's
    // `state/` as `init` ignores it (decision 0083), the journal and the
    // build are ignored; committed with the rest, so the verified
    // candidate (decision 0122) and the ship gate meet a clean tree.
    std::fs::write(
        work.path().join(".gitignore"),
        ".brokkr/state/\n.forge/\ntarget/\n",
    )
    .unwrap();
    crate::engine::library(work.path());
    for args in [
        vec!["init", "-q"],
        vec!["config", "user.email", "proof@example.invalid"],
        vec!["config", "user.name", "Proof"],
        vec!["config", "commit.gpgsign", "false"],
        vec!["add", "."],
        vec!["commit", "-q", "-m", "proof"],
    ] {
        assert!(Command::new("git")
            .args(args)
            .current_dir(work.path())
            .status()
            .unwrap()
            .success());
    }
    // Instrumented seats whose fixed environment clears LLVM_PROFILE_FILE
    // leave their default profile in the tree, and a verified candidate
    // counts every untracked file (decision 0122).
    std::fs::write(work.path().join(".git/info/exclude"), "*.profraw\n").unwrap();
    let output = crate::built::brokkr([
        "run",
        "--bundle",
        bundle.to_str().unwrap(),
        "--feature",
        "script proof",
        "--db",
        journal_db.to_str().unwrap(),
        "--repo",
        work.path().to_str().unwrap(),
    ])
    .current_dir(work.path())
    .env("TMPDIR", tmp)
    .env("HOME", home.to_string())
    .output()
    .unwrap();
    (work, output)
}

/// #504's stress harness, run by hand and never by CI: the two boxed exec
/// runs above, side by side, `RUNS` times, beside two busy loops per core
/// and four writers that sync what they write. The boxes' sessions are on
/// the target's disk beside the writers, as a CI runner's `/tmp` is. While
/// an exec box's overlay upper layer lived there, the box's pid-namespace
/// init, outlived by bwrap's outer process, spent seconds in its exit
/// syncing that disk as it unmounted the overlay, and was read as a
/// descendant still running after the kill; the upper layer is now a tmpfs
/// inside the box. Every failed run is printed with its park reason, then
/// counted:
///
/// `cargo test -p brokkr-cli --test it -- --ignored --exact --nocapture hands::boxed_exec_settles_under_load`
#[test]
#[ignore = "a stress harness for #504, run by hand"]
fn boxed_exec_settles_under_load() {
    const RUNS: usize = 20;
    assert!(
        can_create_namespace(),
        "the harness needs bwrap's namespaces"
    );
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let scratch = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let busy = (0..cores * 2).map(|_| {
        let stop = stop.clone();
        std::thread::spawn(move || {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                std::hint::spin_loop();
            }
        })
    });
    let writers = (0..4).map(|writer| {
        let (stop, file) = (stop.clone(), scratch.path().join(writer.to_string()));
        std::thread::spawn(move || {
            let block = vec![0; 1 << 20];
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let mut out = std::fs::File::create(&file).unwrap();
                for _ in 0..256 {
                    out.write_all(&block).unwrap();
                }
                out.sync_all().unwrap();
            }
        })
    });
    let load: Vec<_> = busy.chain(writers).collect();
    let mut failed = Vec::new();
    for run in 1..=RUNS {
        let tmp = scratch.path().to_path_buf();
        let shipped = std::thread::spawn(move || shipped_exec_site(&tmp));
        let (_work, proof) = machine_proof(scratch.path());
        let shipped = shipped.join().unwrap();
        for (name, output, passed) in [
            ("shipped", &shipped, shipped.status.code() == Some(3)),
            ("proof", &proof, proof.status.success()),
        ] {
            if !passed {
                let said = [&output.stdout, &output.stderr].map(|out| String::from_utf8_lossy(out));
                eprintln!("run {run} {name} failed: {}{}", said[0], said[1]);
                failed.push((run, name));
            }
        }
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    load.into_iter().for_each(|thread| thread.join().unwrap());
    eprintln!(
        "boxed_exec_settles_under_load: {} of {} boxed runs failed beside {} busy loops",
        failed.len(),
        RUNS * 2,
        cores * 2
    );
    assert_eq!(failed, Vec::<(usize, &str)>::new());
}

/// `command` asking Git only the repository's own rules: no global or
/// system configuration, and no default excludes file, so the host's own
/// ignore rules decide nothing here.
fn own_git_rules<'c>(command: &'c mut Command, dir: &Path) -> &'c mut Command {
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("XDG_CONFIG_HOME", dir.join("xdg"))
}

/// A Git repository at `dir/work`, its `.gitignore` holding `ignore` and
/// each of `tracked` committed, so `git status --porcelain` reads it clean.
fn repository(dir: &Path, ignore: &str, tracked: &[&str]) -> PathBuf {
    let work = dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join(".gitignore"), ignore).unwrap();
    for file in tracked {
        let at = work.join(file);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, "tracked\n").unwrap();
    }
    let who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
    for args in [
        &["init", "-q"][..],
        &["add", "-A"],
        &[who[0], who[1], who[2], who[3], "commit", "-q", "-m", "base"],
    ] {
        let git = own_git_rules(Command::new("git").args(args), dir)
            .current_dir(&work)
            .output();
        let git = git.unwrap();
        assert!(
            git.status.success(),
            "{}",
            String::from_utf8_lossy(&git.stderr)
        );
    }
    work
}

/// What `git status --porcelain` says of `work`, its own rules alone.
fn porcelain(work: &Path, dir: &Path) -> String {
    let mut git = Command::new("git");
    own_git_rules(git.args(["status", "--porcelain", "--ignored=no"]), dir);
    String::from_utf8(git.current_dir(work).output().unwrap().stdout).unwrap()
}

/// `brokkr hands <verb>` over `work`, handed the artifact root of the run
/// state `state` as the engine makes it, its engine's TMPDIR outside
/// everything, its stdin closed: a refused placement exits before any
/// session entry is made (#1091 ar8, P1: the run state, not TMPDIR, places
/// the session).
fn verb_in_state(verb: &str, work: &Path, state: &Path, dir: &Path) -> std::process::Output {
    let artifacts = artifact_root(state);
    let tmp = dir.join("engine-tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let (work_arg, root_arg) = (work.to_str().unwrap(), artifacts.to_str().unwrap());
    let mut command = crate::built::brokkr([
        "hands",
        verb,
        "--workdir",
        work_arg,
        "--artifacts",
        root_arg,
        "--reach",
        &reach_of(&Default::default(), &home_in(dir), work, state),
    ]);
    if verb == "exec" {
        command.args(["--", "true"]);
    }
    let command = own_git_rules(command.env("TMPDIR", tmp), dir);
    command.stdin(Stdio::null()).output().unwrap()
}

/// #1091 ar3, G4; ar14, W2: `hands serve` whose run state is an unignored
/// directory of its worktree places its session under that run state's
/// root under the engine's protected per-user root, never in the worktree:
/// no session root, staged tree or `.owner.lock` is made in it, and `git
/// status --porcelain` stays empty. Removal control: put the session back
/// under `<state>/hands`, and the placement is refused as unignored.
#[test]
fn serve_with_an_unignored_run_state_in_its_worktree_places_its_session_outside_it() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().canonicalize().unwrap();
    let work = repository(&dir, "", &[]);
    served_outside(&work, &work.join("state"), &work, &dir);
}

/// `hands serve --workdir <workdir>` in the run state `state`, inside the
/// worktree `work` beneath no ignored path, its stdin closed: it served and
/// ended, its session made and removed under the run state's root under the
/// HOME its reach seals, none in `state`, and `work`'s porcelain empty.
fn served_outside(workdir: &Path, state: &Path, work: &Path, dir: &Path) {
    let served = verb_in_state("serve", workdir, state, dir);
    assert!(served.status.success(), "{served:?}");
    let root = keyed(dir, &state.canonicalize().unwrap())
        .path()
        .join("hands");
    assert_eq!(
        std::fs::read_dir(&root).unwrap().count(),
        0,
        "made and removed"
    );
    assert!(!state.join("hands").exists(), "nothing in the worktree");
    assert_eq!(porcelain(work, dir), "");
}

/// #1091 ar3, G4: a run state inside a worktree whose repository Git
/// cannot read (its `.git` names a directory that is not there) refuses
/// with the typed pin refusal by name, with nothing made: since the
/// worktree is Git's own answer (#1091 ar7, B2), at the question that
/// names it (commission 1088b15 item 3).
#[test]
fn a_run_state_in_a_worktree_git_cannot_read_refuses_with_pin_words() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().canonicalize().unwrap();
    let work = dir.join("work");
    std::fs::create_dir(&work).unwrap();
    std::fs::write(work.join(".git"), "gitdir: /nonexistent-1091\n").unwrap();
    let state = work.join("state");
    let served = verb_in_state("serve", &work, &state, &dir);
    let said = String::from_utf8_lossy(&served.stderr);
    let head = format!(
        "error: hands workdir '{}' stands in a Git checkout, and Git could not name its \
         worktree: git repository pin refused at '{}': malformed or unreadable .git gitfile",
        work.display(),
        work.join(".git").display()
    );
    assert!(said.starts_with(&head), "{said}");
    assert!(!state.join("hands").exists(), "nothing is made");
}

/// #1091 ar3, G4; ar14, W2: a run state spelled
/// `beside/../work/new-state`, `beside` standing, is a name for its key,
/// and `hands serve` places its session with nothing made in the worktree.
#[test]
fn a_run_state_through_dotdot_into_the_worktree_makes_nothing_there() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().canonicalize().unwrap();
    let work = repository(&dir, "", &[]);
    std::fs::create_dir(dir.join("beside")).unwrap();
    let state = dir.join("beside/../work/new-state");
    served_outside(&work, &state, &work, &dir);
}

/// #1091 ar3, G4; ar14, W2: no run state's session stands in the worktree,
/// whatever Git ignores. In an adopter's layout (decision 0083), `.forge`
/// tracked and `.brokkr/state` ignored, each, and one outside the worktree
/// too, answers with its session tree in its root under the protected
/// per-user root, and the worktree reads clean.
#[test]
fn every_run_states_session_stands_outside_the_worktree_whatever_git_ignores() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().canonicalize().unwrap();
    let work = repository(&dir, "/.brokkr/state/\n", &[".forge/keep"]);
    for state in [
        work.join(".forge"),
        work.join(".brokkr/state"),
        dir.join("outside"),
    ] {
        serves_clean(&work, &state, &dir.join("engine-tmp"), &dir);
    }
}

/// `hands serve` over `work` in the run state `state`, its engine's
/// TMPDIR `tmp`, answers with its one session tree in the session root of
/// the run state's root under the HOME its reach seals and none under
/// `tmp`, the worktree reading clean, and ends cleanly.
fn serves_clean(work: &Path, state: &Path, tmp: &Path, dir: &Path) {
    let artifacts = artifact_root(state);
    std::fs::create_dir_all(tmp).unwrap();
    let before = std::fs::read_dir(tmp).unwrap().count();
    let mut server = crate::built::brokkr([
        "hands",
        "serve",
        "--workdir",
        work.to_str().unwrap(),
        "--artifacts",
        artifacts.to_str().unwrap(),
        "--reach",
        &reach_of(&Default::default(), &home_in(dir), work, state),
    ]);
    let server = own_git_rules(server.env("TMPDIR", tmp), dir);
    let mut server = server
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    pinged(&mut server);
    let root = keyed(dir, &state.canonicalize().unwrap())
        .path()
        .join("hands");
    let trees = std::fs::read_dir(root).unwrap().count();
    assert_eq!(trees, 1, "{}: its session tree", state.display());
    assert!(!state.join("hands").exists(), "{}", state.display());
    let after = std::fs::read_dir(tmp).unwrap().count();
    assert_eq!(after, before, "nothing under TMPDIR {}", tmp.display());
    assert_eq!(porcelain(work, dir), "", "{}", state.display());
    drop(server.stdin.take());
    assert!(server.wait().unwrap().success());
}

/// #1091 ar8, P1: an engine TMPDIR beneath an ignored part of the
/// worktree, `target/tmp`, places nothing: the session tree is made in the
/// run state's session root, `.forge/hands`, `target/tmp` stays empty and
/// the worktree reads clean. Removal control: place the session under the
/// engine's TMPDIR again, and the tree is made in `target/tmp`.
#[test]
fn an_engine_tmpdir_under_an_ignored_part_of_the_worktree_holds_no_session_tree() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().canonicalize().unwrap();
    let work = repository(&dir, "/.forge/\n/target/\n", &[]);
    let tmp = work.join("target/tmp");
    serves_clean(&work, &work.join(".forge"), &tmp, &dir);
    assert_eq!(
        std::fs::read_dir(&tmp).unwrap().count(),
        0,
        "nothing made there"
    );
}

/// #1091 ar4, A5, the adversarial position's case; ar14, W2: `hands serve
/// --workdir <repo>/subdir` with its run state `<repo>/state`, no ignore
/// rule, places its session outside the worktree, and `git status` at the
/// repository root shows nothing.
#[test]
fn a_run_state_beside_a_subdirectory_workdir_in_its_worktree_makes_nothing_there() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().canonicalize().unwrap();
    let work = repository(&dir, "", &["subdir/keep"]);
    served_outside(&work.join("subdir"), &work.join("state"), &work, &dir);
}

/// #1091 ar7, B2; ar14, W2: a stray, empty `.git` directory in a
/// subdirectory of the checkout, the workdir there and the run state
/// `<repo>/state` with no ignore rule: `hands serve` places its session
/// outside the worktree, `git status` showing nothing.
#[test]
fn a_stray_git_entry_in_a_subdirectory_does_not_stand_for_the_worktree() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().canonicalize().unwrap();
    let work = repository(&dir, "", &["sub/keep"]);
    std::fs::create_dir(work.join("sub/.git")).unwrap();
    served_outside(&work.join("sub"), &work.join("state"), &work, &dir);
}

/// #1091 ar7, B2: the same stray entry, the run state beneath a path the
/// checkout's own rules ignore: admitted, its session tree made there, and
/// the worktree reads clean.
#[test]
fn a_stray_git_entry_leaves_an_ignored_run_state_admitted() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().canonicalize().unwrap();
    let work = repository(&dir, "/state/\n", &["sub/keep"]);
    std::fs::create_dir(work.join("sub/.git")).unwrap();
    serves_clean(&work.join("sub"), &work.join("state"), &dir.join("t"), &dir);
}

/// #1091 ar4, A5: the session root, not standing yet, exactly at a
/// directory an `/ignored/hands/` rule names, is asked of Git as the
/// directory it will be (`ignored/hands/`), so it is admitted, made, and
/// the worktree reads clean.
#[test]
fn a_missing_session_root_at_an_ignored_directory_is_admitted() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().canonicalize().unwrap();
    let work = repository(&dir, "/ignored/hands/\n/ignored/artifacts/\n", &[]);
    let state = work.join("ignored");
    assert!(!state.join("hands").exists());
    serves_clean(&work, &state, &dir.join("t"), &dir);
}

mod encoded;
