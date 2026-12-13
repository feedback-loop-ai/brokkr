//! Doctor names the model id behind each alias, and says where an adapter
//! maps one to a different id than this release's `init` writes (#1204).

use std::path::{Path, PathBuf};

use super::providers::version_tests::measured_present as present;
use super::{doctor_with_probe, Report};
use crate::init::{init, Cli};

fn no_ambient(_: &str) -> bool {
    false
}

/// A starter as this release's `init` writes it for claude, with the
/// adapter a codex `init` writes beside it, then each `(provider, alias,
/// id)` written into that provider's adapter: the folder an older `init`
/// left, or an operator's edit. Returns doctor's report on it.
fn doctor_on(root: &Path, ids: &[(&str, &str, &str)]) -> String {
    report_on(root, ids).render()
}

fn report_on(root: &Path, ids: &[(&str, &str, &str)]) -> Report {
    let folder = |cli: Cli, name: &str| -> PathBuf {
        let [bins, repo] = [format!("{name}-bin"), name.to_string()].map(|at| root.join(at));
        std::fs::create_dir_all(&bins).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(bins.join(name), "").unwrap();
        init(&repo, bins.as_os_str(), "linux", root, Some(cli)).unwrap();
        repo.join(".brokkr")
    };
    let starter = folder(Cli::Claude, "claude");
    let adapters = starter.join("adapters");
    let codex = folder(Cli::Codex, "codex").join("adapters/codex.json");
    std::fs::copy(codex, adapters.join("codex.json")).unwrap();
    for (provider, alias, id) in ids {
        let file = adapters.join(format!("{provider}.json"));
        let mut adapter: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        adapter["models"][alias] = serde_json::json!(id);
        std::fs::write(&file, serde_json::to_vec_pretty(&adapter).unwrap()).unwrap();
    }
    let agents = starter.join("agents");
    let secrets = root.join("secrets.env");
    doctor_with_probe(
        None,
        &root.join("journal.db"),
        &agents,
        &adapters,
        &secrets,
        present,
        no_ambient,
    )
}

fn info_lines(rendered: &str) -> Vec<&str> {
    rendered
        .lines()
        .filter(|line| line.starts_with("info "))
        .collect()
}

fn line<'a>(rendered: &'a str, prefix: &str) -> &'a str {
    rendered
        .lines()
        .find(|line| line.starts_with(prefix))
        .unwrap_or_else(|| panic!("no line starting {prefix:?} in:\n{rendered}"))
}

/// The issue's acceptance: a folder carrying 0.14.0's ids prints each
/// alias with its id and one info line for each of the four, naming both
/// ids. An alias the scaffold does not define (`luna`) has none.
#[test]
fn a_folder_carrying_older_ids_names_each_and_says_which_differ() {
    let root = tempfile::tempdir().unwrap();
    let rendered = doctor_on(
        root.path(),
        &[
            ("claude", "fable", "claude-fable-5-1"),
            ("codex", "sol", "gpt-6.1-sol"),
            ("codex", "astra", "gpt-6-astra"),
            ("codex", "terra", "gpt-5.6-terra"),
            ("codex", "luna", "gpt-6-luna"),
        ],
    );
    assert_eq!(
        info_lines(&rendered),
        [
            "info     claude: fable maps to claude-fable-5-1; this release's init writes \
             claude-fable-5-2",
            "info     codex: astra maps to gpt-6-astra; this release's init writes gpt-6.3-astra",
            "info     codex: sol maps to gpt-6.1-sol; this release's init writes gpt-6.2-sol",
            "info     codex: terra maps to gpt-5.6-terra; this release's init writes gpt-6.1-terra",
        ],
        "{rendered}"
    );
    assert_eq!(
        line(&rendered, "ok       codex:"),
        "ok       codex: 0.164.0 · serves astra (gpt-6-astra), luna (gpt-6-luna), \
         sol (gpt-6.1-sol), terra (gpt-5.6-terra)"
    );
    assert!(
        rendered.contains("would run fable (claude-fable-5-1) via claude here (chain fable → "),
        "{rendered}"
    );
}

#[test]
fn astra_on_6_2_names_the_new_scaffold_id() {
    let root = tempfile::tempdir().unwrap();
    let rendered = doctor_on(root.path(), &[("codex", "astra", "gpt-6.2-astra")]);
    assert_eq!(
        info_lines(&rendered),
        ["info     codex: astra maps to gpt-6.2-astra; this release's init writes gpt-6.3-astra"],
        "{rendered}"
    );
}

/// An info line is information only: a folder whose ids drifted is as
/// healthy as a fresh one.
#[test]
fn an_info_line_leaves_the_folder_healthy() {
    let [drifted, fresh] = [(); 2].map(|()| tempfile::tempdir().unwrap());
    let drifted = report_on(drifted.path(), &[("claude", "fable", "claude-fable-5-1")]);
    assert_eq!(info_lines(&drifted.render()).len(), 1);
    let fresh = report_on(fresh.path(), &[]);
    assert_eq!(
        (drifted.healthy, fresh.healthy),
        (true, true),
        "{}",
        fresh.render()
    );
}

/// A fresh starter prints no info line, and its provider line carries
/// every alias with the id `init` wrote, in alias order.
#[test]
fn a_fresh_folder_prints_each_id_and_no_info_line() {
    let root = tempfile::tempdir().unwrap();
    let rendered = doctor_on(root.path(), &[]);
    assert_eq!(info_lines(&rendered), Vec::<&str>::new(), "{rendered}");
    assert_eq!(
        line(&rendered, "ok       claude:"),
        "ok       claude: 2.1.308 · serves fable (claude-fable-5-2), \
         haiku (claude-haiku-4-5-20251001), opus (claude-opus-5-5), sonnet (claude-sonnet-5-5)"
    );
}

/// An id is adapter-file text bound for a terminal: an escape in it is
/// stripped on the provider line, the agent line and the info line alike.
#[test]
fn an_id_holding_a_terminal_escape_is_printed_escaped_on_every_line() {
    let root = tempfile::tempdir().unwrap();
    let rendered = doctor_on(
        root.path(),
        &[("claude", "fable", "claude-fable\u{1b}[2J-5-1")],
    );
    assert!(!rendered.contains('\u{1b}'), "{rendered:?}");
    assert!(
        line(&rendered, "ok       claude:").contains("serves fable (claude-fable[2J-5-1), haiku"),
        "{rendered}"
    );
    assert!(
        rendered.contains("would run fable (claude-fable[2J-5-1) via claude here"),
        "{rendered}"
    );
    assert_eq!(
        info_lines(&rendered),
        [
            "info     claude: fable maps to claude-fable[2J-5-1; this release's init writes \
          claude-fable-5-2"
        ],
        "{rendered}"
    );
}
