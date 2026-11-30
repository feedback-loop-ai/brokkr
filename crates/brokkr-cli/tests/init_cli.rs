//! `brokkr init --cli <claude|codex|dsh>[,…]` (#717, #1203): the agent
//! CLIs the scaffold is written for, the first named in place of the first
//! of claude, codex and dsh on PATH. A host whose CLIs share one
//! directory, as volta installs codex and dsh beside npm, could otherwise
//! never be scaffolded for dsh. What follows the CLI follows the first
//! named — the seats' hiring, the adapters written and the dsh key check —
//! and what follows the stack does not move. Each CLI named after it that
//! no seat is hired from adds its adapter file and one note, and nothing
//! else. Without `--cli` nothing changes, which every other `init` test
//! holds.

use std::path::Path;

use serde_json::Value;
use tempfile::TempDir;

use crate::brokkr_folder::{bins_holding, files_under};
use crate::init_stacks::{brokkr_with, doctored, repository_of, TOOL_HOMES};

/// `brokkr init . <extra>` in `repo` under `PATH` = `bins` alone, with
/// `HOME` at `home` and no tool's home variable: its exit code and stderr.
fn init_under(repo: &Path, bins: &Path, home: &Path, extra: &[&str]) -> (Option<i32>, String) {
    let args: Vec<&str> = ["init", "."].iter().chain(extra).copied().collect();
    let (code, _, stderr) = brokkr_with(&args, repo, |command| {
        command.env("PATH", bins).env("HOME", home);
        command.env("XDG_CONFIG_HOME", home.join(".config"));
        for name in TOOL_HOMES {
            command.env_remove(name);
        }
    });
    (code, stderr)
}

/// A fresh repository scaffolded by `brokkr init . --cli <named>` with only
/// the agent CLIs `present` on PATH: the repository, the directory beside
/// it that holds PATH and HOME, `init`'s exit code and its stderr.
fn scaffolded(present: &[&str], named: &str) -> (TempDir, TempDir, Option<i32>, String) {
    scaffolded_in(crate::brokkr_folder::repository(), present, named)
}

/// `scaffolded`, in the repository `repo`.
fn scaffolded_in(
    repo: TempDir,
    present: &[&str],
    named: &str,
) -> (TempDir, TempDir, Option<i32>, String) {
    let aside = tempfile::tempdir().unwrap();
    let bins = bins_holding(aside.path(), present);
    let (code, stderr) = init_under(repo.path(), &bins, aside.path(), &["--cli", named]);
    (repo, aside, code, stderr)
}

/// The scaffold `more` wrote beside the one `less` wrote, each read
/// whole under `.brokkr/`: every file but `adapter`, which only `more`
/// holds, and `agents/README.md` is the same, byte for byte. Returns
/// `more`'s `adapter` and the two READMEs.
fn beside(more: &Path, less: &Path, adapter: &str) -> (Vec<u8>, String, String) {
    let (mut more, mut less) = (
        files_under(&more.join(".brokkr")),
        files_under(&less.join(".brokkr")),
    );
    let adapter = more.remove(Path::new(adapter)).unwrap();
    let readme = Path::new("agents/README.md");
    let text = |bytes: Option<Vec<u8>>| String::from_utf8(bytes.unwrap()).unwrap();
    let (more_readme, less_readme) = (text(more.remove(readme)), text(less.remove(readme)));
    assert_eq!(more, less);
    (adapter, more_readme, less_readme)
}

/// How the README `more` differs from `less`, by paragraph: those only
/// `more` holds but its note, the note itself, which `init` printed once
/// to `stderr`, and those only `less` holds. Every other paragraph stands
/// in both, in the same order.
fn apart<'a>(more: &'a str, less: &'a str, stderr: &str) -> (Vec<&'a str>, &'a str, Vec<&'a str>) {
    let (more, less): (Vec<&str>, Vec<&str>) =
        (more.split("\n\n").collect(), less.split("\n\n").collect());
    let split = |one: &[&'a str], other: &[&'a str]| -> (Vec<&'a str>, Vec<&'a str>) {
        one.iter().partition(|paragraph| other.contains(paragraph))
    };
    let ((kept, added), (stood, dropped)) = (split(&more, &less), split(&less, &more));
    assert_eq!(kept, stood);
    let printed = |paragraph: &&str| stderr.lines().filter(|line| line == paragraph).count();
    let (notes, added): (Vec<&str>, Vec<&str>) = added
        .into_iter()
        .partition(|paragraph| printed(paragraph) > 0);
    let [note] = notes[..] else {
        panic!("{notes:?}: {stderr}")
    };
    assert_eq!(printed(&note), 1, "{stderr}");
    (added, note, dropped)
}

/// The adapters a scaffold wrote, by file name, sorted.
fn adapters(repo: &Path) -> Vec<String> {
    let dir = repo.join(".brokkr/adapters");
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Each model office's chain, as the scaffold's agents hire it.
fn chains(repo: &Path) -> Vec<(&'static str, Value)> {
    ["intake", "implementer", "reviewer"]
        .into_iter()
        .map(|agent| {
            let file = repo.join(format!(".brokkr/agents/{agent}.json"));
            let definition: Value =
                serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
            (agent, definition["models"].clone())
        })
        .collect()
}

/// A dsh scaffold's chains: intake and implement on dsh, the gate on
/// claude, which dsh cannot hold (decision 0021).
fn dsh_chains() -> Vec<(&'static str, Value)> {
    vec![
        ("intake", serde_json::json!(["flash", "pro"])),
        ("implementer", serde_json::json!(["pro", "flash"])),
        ("reviewer", serde_json::json!(["fable", "opus"])),
    ]
}

/// What each of the dsh key check's lines in `stderr` is about: the line
/// up to its first colon, ahead of the detail that names this host's paths.
fn key_lines(stderr: &str) -> Vec<&str> {
    let check = ["dsh key ", "dsh home ", "dsh workdir:"];
    let lines = stderr.lines();
    let lines = lines.filter(|line| check.iter().any(|lead| line.starts_with(lead)));
    lines.map(|line| line.split(':').next().unwrap()).collect()
}

/// claude, codex and dsh all on PATH, whose order chooses claude:
/// `--cli dsh` writes a dsh scaffold, says `--cli` chose it, and ends with
/// the dsh key check.
#[test]
fn a_named_dsh_beside_claude_and_codex_scaffolds_for_dsh() {
    let repo = crate::brokkr_folder::repository();
    let aside = tempfile::tempdir().unwrap();
    let bins = bins_holding(aside.path(), &["claude", "codex", "dsh"]);
    let (code, stderr) = init_under(repo.path(), &bins, aside.path(), &["--cli", "dsh"]);
    assert_eq!(code, Some(0), "{stderr}");
    let said = "Scaffolded for `dsh`, as --cli named.";
    assert_eq!(
        stderr.lines().filter(|line| *line == said).count(),
        1,
        "{stderr}"
    );
    assert!(
        stderr.contains("and `agents/reviewer.json` is hired from claude.\n"),
        "{stderr}"
    );
    assert_eq!(
        adapters(repo.path()),
        ["claude.json", "dsh.json", "exec.json"]
    );
    assert_eq!(chains(repo.path()), dsh_chains());
    let routes = ["dsh key deepseek-official", "dsh home deepseek-official"];
    assert_eq!(key_lines(&stderr), routes, "{stderr}");
}

/// `--cli dsh` where PATH holds no dsh: the scaffold is written for dsh
/// all the same, and its note names the binary to install.
#[test]
fn a_named_dsh_absent_from_path_is_scaffolded_for_and_named_to_install() {
    let repo = crate::brokkr_folder::repository();
    let aside = tempfile::tempdir().unwrap();
    let bins = bins_holding(aside.path(), &["claude"]);
    let (code, stderr) = init_under(repo.path(), &bins, aside.path(), &["--cli", "dsh"]);
    assert_eq!(code, Some(0), "{stderr}");
    let said = "Scaffolded for `dsh`, as --cli named, but no `dsh` was found on PATH. \
                Install `dsh` before the first run.";
    assert_eq!(
        stderr.lines().filter(|line| *line == said).count(),
        1,
        "{stderr}"
    );
    assert_eq!(
        adapters(repo.path()),
        ["claude.json", "dsh.json", "exec.json"]
    );
    assert_eq!(chains(repo.path()), dsh_chains());
}

/// A CLI `init` does not scaffold for is clap's refusal, and nothing is
/// written.
#[test]
fn an_unknown_cli_is_refused_by_clap() {
    let repo = crate::brokkr_folder::repository();
    let aside = tempfile::tempdir().unwrap();
    let bins = bins_holding(aside.path(), &["claude"]);
    let (code, stderr) = init_under(repo.path(), &bins, aside.path(), &["--cli", "gemini"]);
    let refused = "error: invalid value 'gemini' for '--cli <CLI>'\n  \
                   [possible values: claude, codex, dsh]\n\n\
                   For more information, try '--help'.\n";
    assert_eq!((code, stderr.as_str()), (Some(2), refused));
    assert!(!repo.path().join(".brokkr").exists());
}

/// The issue's acceptance: `--cli claude,codex,dsh` with all three on
/// PATH hires every seat as `--cli claude` does, writes all three
/// adapters, proves them by its own compile, and doctor names all three.
#[test]
fn several_named_clis_hire_from_the_first_and_write_every_adapter() {
    let (repo, _aside, code, stderr) = scaffolded(&["claude", "codex", "dsh"], "claude,codex,dsh");
    assert_eq!(code, Some(0), "{stderr}");
    let (single, _single_aside, code, stderr) = scaffolded(&["claude", "codex", "dsh"], "claude");
    assert_eq!(code, Some(0), "{stderr}");
    let all = ["claude.json", "codex.json", "dsh.json", "exec.json"];
    assert_eq!(adapters(repo.path()), all);
    assert_eq!(chains(repo.path()), chains(single.path()));
    let Some(alone) = crate::isolated::alone() else {
        return;
    };
    // Doctor gives each adapter's provider a line of its own, under its name.
    let (_, stdout, _) = doctored(&alone, &["doctor"], repo.path());
    let named: Vec<&str> = ["claude", "codex", "dsh", "exec"]
        .into_iter()
        .filter(|provider| {
            let lead = format!("{provider}:");
            let mut lines = stdout.lines();
            lines.any(|line| line.split_whitespace().nth(1) == Some(lead.as_str()))
        })
        .collect();
    assert_eq!(named, ["claude", "codex", "dsh", "exec"], "{stdout}");
}

/// The seats follow the first CLI named, never the last: `--cli dsh,codex`
/// hires as `--cli dsh` does, its gate on claude (decision 0021), and
/// writes codex's adapter beside the three a dsh scaffold writes.
#[test]
fn the_first_named_cli_is_the_one_the_seats_are_hired_from() {
    let (repo, _aside, code, stderr) = scaffolded(&["claude", "codex", "dsh"], "dsh,codex");
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(chains(repo.path()), dsh_chains());
    let all = ["claude.json", "codex.json", "dsh.json", "exec.json"];
    assert_eq!(adapters(repo.path()), all);
}

/// `--cli claude,codex` writes `--cli claude`'s scaffold byte for byte,
/// plus `--cli codex`'s own `codex.json`, and a README that differs from
/// `--cli claude`'s by one paragraph, the note `init` also prints.
#[test]
fn a_further_cli_adds_its_adapter_and_one_note_and_nothing_else() {
    let present = ["claude", "codex"];
    let (both, _both_aside, code, stderr) = scaffolded(&present, "claude,codex");
    assert_eq!(code, Some(0), "{stderr}");
    let (claude, _claude_aside, code, _) = scaffolded(&present, "claude");
    assert_eq!(code, Some(0));
    let (codex, _codex_aside, code, _) = scaffolded(&present, "codex");
    assert_eq!(code, Some(0));
    let adapter = "adapters/codex.json";
    let (declared, more, less) = beside(both.path(), claude.path(), adapter);
    let codex = files_under(&codex.path().join(".brokkr"));
    assert_eq!(Some(&declared), codex.get(Path::new(adapter)));
    // The README's paragraphs: the inserted note is all that differs.
    let (added, note, dropped) = apart(&more, &less, &stderr);
    assert_eq!((added, dropped), (vec![], vec![]));
    assert!(note.contains("`codex`"), "{note}");
}

/// `--cli codex,claude` on a cargo repository writes `--cli codex`'s
/// scaffold byte for byte, plus `--cli claude`'s own `claude.json` with
/// its tool map, and a README true of it: it differs from `--cli codex`'s
/// in the adapter list, the tool grants and the one note.
#[test]
fn a_further_claude_is_named_by_the_readme_beside_its_tool_map() {
    let present = ["claude", "codex"];
    let named = |cli| scaffolded_in(repository_of("rust"), &present, cli);
    let (both, _both_aside, code, stderr) = named("codex,claude");
    assert_eq!(code, Some(0), "{stderr}");
    let (codex, _codex_aside, code, _) = named("codex");
    assert_eq!(code, Some(0));
    let (claude, _claude_aside, code, _) = named("claude");
    assert_eq!(code, Some(0));
    let adapter = "adapters/claude.json";
    let (declared, more, less) = beside(both.path(), codex.path(), adapter);
    let claude = files_under(&claude.path().join(".brokkr"));
    assert_eq!(Some(&declared), claude.get(Path::new(adapter)));
    let declared: Value = serde_json::from_slice(&declared).unwrap();
    assert!(
        declared["tool_permissions"]["names"].is_object(),
        "{declared}"
    );
    let (added, note, dropped) = apart(&more, &less, &stderr);
    assert!(note.contains("`claude`"), "{note}");
    let ([list, grants], [was_list, was_grants]) = (&added[..], &dropped[..]) else {
        panic!("{added:#?}\n{dropped:#?}")
    };
    let (codex, both) = (
        "`adapters/codex.json` and",
        "`adapters/codex.json`, `adapters/claude.json` and",
    );
    assert_eq!(*list, was_list.replace(codex, both));
    assert!(
        was_grants.ends_with("no adapter carries a tool map to edit."),
        "{was_grants}"
    );
    let unread = "None. No seat is hired from claude, so no agent under `agents/`\n\
                  declares a `tools` list. `adapters/claude.json`, written because\n\
                  `--cli` named it, carries the tool map a seat hired from claude\n\
                  would read.";
    assert_eq!(*grants, unread);
}

/// A further CLI a seat is already hired from changes nothing:
/// `--cli dsh,claude` writes what `--cli dsh` writes, byte for byte.
#[test]
fn a_further_cli_already_hired_from_writes_nothing_more() {
    let present = ["claude", "dsh"];
    let (both, _both_aside, code, stderr) = scaffolded(&present, "dsh,claude");
    assert_eq!(code, Some(0), "{stderr}");
    let (dsh, _dsh_aside, code, stderr) = scaffolded(&present, "dsh");
    assert_eq!(code, Some(0), "{stderr}");
    let folder = |repo: &Path| files_under(&repo.join(".brokkr"));
    assert_eq!(folder(both.path()), folder(dsh.path()));
}

/// A further CLI PATH lacks is written for all the same, and its note
/// names the binary to install.
#[test]
fn a_further_cli_absent_from_path_is_written_and_named_to_install() {
    let (repo, _aside, code, stderr) = scaffolded(&["claude"], "claude,codex");
    assert_eq!(code, Some(0), "{stderr}");
    let all = ["claude.json", "codex.json", "exec.json"];
    assert_eq!(adapters(repo.path()), all);
    let install = "No `codex` was found on PATH. Install `codex` before a seat is hired from it.";
    let named = stderr.lines().filter(|line| line.ends_with(install));
    assert_eq!(named.count(), 1, "{stderr}");
}

/// A CLI named twice is refused before anything is written, naming it,
/// never silently deduplicated (decision 0006).
#[test]
fn a_cli_named_twice_is_refused_naming_it() {
    let (repo, _aside, code, stderr) = scaffolded(&["claude", "codex"], "codex,codex");
    assert_eq!(code, Some(1), "{stderr}");
    let refused = "--cli names `codex` twice; name each agent CLI once";
    assert!(stderr.contains(refused), "{stderr}");
    assert!(!repo.path().join(".brokkr").exists());
}

/// The acceptance shape of decision 0091's slice 3d: an npm folder on a
/// host whose volta home holds npm, node, codex and dsh in one `bin`.
/// `--cli dsh` scaffolds for dsh and still binds the volta home for npm's
/// verify; without `--cli`, PATH order scaffolds for codex.
#[test]
fn a_volta_bin_holding_codex_and_dsh_scaffolds_for_the_named_one() {
    let named: (&[&str], &[&str]) = (&["--cli", "dsh"], &["claude.json", "dsh.json", "exec.json"]);
    let ordered: (&[&str], &[&str]) = (&[], &["codex.json", "exec.json"]);
    for (extra, written) in [named, ordered] {
        let repo = repository_of("node-npm");
        let aside = tempfile::tempdir().unwrap();
        let home = aside.path().canonicalize().unwrap().join("home");
        let bin = home.join(".volta/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(home.join(".volta/tools/image/node/20.11.0/bin")).unwrap();
        for file in ["volta-shim", "codex", "dsh"] {
            std::fs::write(bin.join(file), "").unwrap();
            let runs = std::os::unix::fs::PermissionsExt::from_mode(0o755);
            std::fs::set_permissions(bin.join(file), runs).unwrap();
        }
        for shim in ["npm", "node"] {
            std::os::unix::fs::symlink("volta-shim", bin.join(shim)).unwrap();
        }
        crate::brokkr_folder::plant_git(&bin);
        let (code, stderr) = init_under(repo.path(), &bin, &home, extra);
        assert_eq!(code, Some(0), "{stderr}");
        assert_eq!(adapters(repo.path()), written, "{extra:?}: {stderr}");
        let bundle = std::fs::read_to_string(repo.path().join(".brokkr/bundle.json")).unwrap();
        let bundle: Value = serde_json::from_str(&bundle).unwrap();
        assert_eq!(
            bundle["seats"]["verify"]["hands"]["binds"],
            serde_json::json!([{"path": "~/.volta", "mode": "ro"}]),
            "{extra:?}"
        );
    }
}

#[test]
fn init_seeds_exactly_the_installed_providers_and_leaves_a_legacy_host_unchanged() {
    use brokkr_runtime::admission::{declared_routes, HostRoutes};

    let repo = crate::brokkr_folder::repository();
    let aside = tempfile::tempdir().unwrap();
    let bins = bins_holding(aside.path(), &["claude", "codex", "dsh"]);
    let host = aside.path().join(".config/brokkr/host.json");
    let (code, output) = init_under(repo.path(), &bins, aside.path(), &["--cli", "dsh"]);
    assert_eq!(code, Some(0), "{output}");

    let parsed: Value = serde_json::from_slice(&std::fs::read(&host).unwrap()).unwrap();
    assert_eq!(parsed["schema"], "forge.host/v5");
    assert_eq!(
        parsed["providers"],
        serde_json::json!({"claude":{"ceiling":1}, "dsh":{"ceiling":1}, "exec":{"ceiling":1}})
    );
    assert_eq!(
        parsed["floors"],
        serde_json::json!([{"place":"seat-scratch", "floor_bytes":30_000_000_000u64}])
    );
    let HostRoutes::Declared(routes) = declared_routes(&host).unwrap() else {
        panic!("the host loader did not read the init draft");
    };
    assert_eq!(
        routes.keys().map(String::as_str).collect::<Vec<_>>(),
        ["claude", "dsh", "exec"]
    );
    let lines: Vec<_> = output
        .lines()
        .filter(|line| line.ends_with("(placeholder to tune)"))
        .collect();
    let mut placeholders: Vec<_> = ["claude", "dsh", "exec"]
        .map(|provider| {
            format!(
                "{}: providers.{provider}.ceiling = 1 (placeholder to tune)",
                host.display()
            )
        })
        .into();
    placeholders.push(format!(
        "{}: floors[seat-scratch].floor_bytes = 30000000000 (placeholder to tune)",
        host.display()
    ));
    assert_eq!(lines, placeholders);

    let old = r#"{"schema":"forge.host/v1","providers":{"existing":{"ceiling":2e0}},"floors":[{"place":"temp","floor_bytes":1}],"boxed_builds":{"ceiling":5}}"#;
    std::fs::write(&host, old).unwrap();
    let second = crate::brokkr_folder::repository();
    let (code, output) = init_under(second.path(), &bins, aside.path(), &["--cli", "codex"]);
    assert_eq!(code, Some(0), "{output}");
    assert_eq!(std::fs::read(&host).unwrap(), old.as_bytes());
    let expected = format!(
        "Left existing host file {} as it was. Run `brokkr system host upgrade` to upgrade it.",
        host.display()
    );
    assert_eq!(
        output.lines().filter(|line| *line == expected).count(),
        1,
        "{output}"
    );
}

/// `brokkr system host upgrade` through the binary, on a host file under
/// its own XDG_CONFIG_HOME: `--check` prints the change and exits 1,
/// writing nothing; the upgrade writes v5; a second run says it is current.
#[test]
fn system_host_upgrade_checks_writes_and_then_reads_current() {
    let aside = tempfile::tempdir().unwrap();
    let config = aside.path().join("config");
    let host = config.join("brokkr/host.json");
    std::fs::create_dir_all(host.parent().unwrap()).unwrap();
    let old = r#"{"schema":"forge.host/v1","providers":{"exec":{"ceiling":2}},"floors":[{"place":"temp","floor_bytes":1}],"boxed_builds":{"ceiling":5}}"#;
    std::fs::write(&host, old).unwrap();
    let upgrade = |extra: &[&str]| {
        let args: Vec<&str> = ["system", "host", "upgrade"]
            .iter()
            .chain(extra)
            .copied()
            .collect();
        brokkr_with(&args, aside.path(), |command| {
            command
                .env("HOME", aside.path())
                .env("XDG_CONFIG_HOME", &config);
        })
    };
    let (code, stdout, stderr) = upgrade(&["--check"]);
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stdout.contains("+{\"schema\":\"forge.host/v5\""),
        "{stdout}"
    );
    assert_eq!(std::fs::read_to_string(&host).unwrap(), old);
    let (code, _, stderr) = upgrade(&[]);
    assert_eq!(code, Some(0), "{stderr}");
    let upgraded = old.replace("forge.host/v1", "forge.host/v5");
    assert_eq!(std::fs::read_to_string(&host).unwrap(), upgraded);
    let (code, stdout, stderr) = upgrade(&[]);
    assert_eq!(code, Some(0), "{stderr}");
    let current = format!("{} is current (forge.host/v5)\n", host.display());
    assert_eq!(stdout, current);

    // With no absolute HOME or XDG_CONFIG_HOME, there is no host file to name.
    let (code, _, stderr) = brokkr_with(&["system", "host", "upgrade"], aside.path(), |command| {
        command.env("HOME", "relative-home");
    });
    assert_ne!(code, Some(0), "{stderr}");
    assert!(
        stderr.contains("no host configuration can be found"),
        "{stderr}"
    );
}
