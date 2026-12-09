//! Shared library, agent and repository setup for linear and junction chains.

use std::path::{Path, PathBuf};

use brokkr_runtime::bundle::{Bundle, CompileError, CrewRequest};
use serde_json::{json, Value};

pub(crate) fn write_json(path: &Path, value: &Value) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, serde_json::to_string_pretty(value).unwrap()).unwrap();
}

pub(crate) fn seed_library(
    worker_description: &str,
    reviewer_description: &str,
) -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    for sub in ["agents/charters", "adapters", "crews", "recipes"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for adapter in ["claude.json", "exec.json"] {
        let path = PathBuf::from("adapters").join(adapter);
        std::fs::copy(workspace.join(&path), dir.join(path)).unwrap();
    }
    for (name, charter, body, description, model, effort) in [
        (
            "worker",
            "work",
            "# Work\n",
            worker_description,
            "opus",
            "high",
        ),
        (
            "reviewer",
            "review",
            "# Review\n",
            reviewer_description,
            "fable",
            "xhigh",
        ),
    ] {
        let charter_path = format!("charters/{charter}.md");
        std::fs::write(dir.join("agents").join(&charter_path), body).unwrap();
        write_json(
            &dir.join(format!("agents/{name}.json")),
            &json!({
                "description": description,
                "charter": charter_path,
                "models": [model],
                "efforts": {model: effort}
            }),
        );
    }
    root
}

pub(crate) fn hire_office(root: &Path, name: &str, command: &[String], trusted: bool) {
    let args: Vec<&str> = command.iter().map(String::as_str).collect();
    crate::office::hire(root, name, &args, None);
    if trusted {
        let path = root.join(format!("adapters/{name}.json"));
        let mut adapter: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        adapter["trust_tier"] = json!("trusted");
        adapter["judges"] = json!([name]);
        write_json(&path, &adapter);
    }
}

pub(crate) fn compile(
    root: &Path,
    relative_recipe: &str,
    crew: Option<&CrewRequest>,
) -> Result<Bundle, CompileError> {
    Bundle::compile_with_crew(
        &root.join(relative_recipe),
        &root.join("agents"),
        &root.join("adapters"),
        crew,
    )
}

pub(crate) fn write_chain(root: &Path, name: &str, doc: &Value) -> PathBuf {
    let dir = root.join("recipes").join(name);
    write_json(&dir.join("bundle.json"), doc);
    dir
}

pub(crate) fn init_repository(dir: &Path, name: &str, email: &str, readme: &str) {
    std::fs::create_dir_all(dir).unwrap();
    let git = |args: &[&str]| {
        let out = crate::git::run(dir, args);
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.email", email]);
    git(&["config", "user.name", name]);
    git(&["config", "commit.gpgsign", "false"]);
    std::fs::write(dir.join("README.md"), readme).unwrap();
    git(&["add", "README.md"]);
    git(&["commit", "-q", "-m", "init"]);
}

pub(crate) fn review_policy(work_phase: &str, endings: &[&str], rules: Value) -> Value {
    let phases: Vec<_> = [work_phase, "review"]
        .into_iter()
        .chain(endings.iter().copied())
        .collect();
    json!({
        "schema": "forge.phase-machine/v2",
        "phases": phases,
        "initial": work_phase,
        "terminal": endings,
        "rules": rules
    })
}
