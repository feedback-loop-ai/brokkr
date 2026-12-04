//! Decision 0019's standing check over current prose and metadata.
//!
//! Historical records, frozen fixtures, contract bodies, reference heritage,
//! and archived proposals never enter this walk. Rust source contributes only
//! comments; protocol constants and tests that pin frozen bytes remain data.

use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
enum Surface {
    Prose,
    RustComments,
    JsonDescription,
    CargoDescription,
}

#[derive(Debug, PartialEq, Eq)]
struct Offense {
    file: String,
    line: usize,
    text: String,
}

const FIXED_PROSE: [&str; 9] = [
    "README.md",
    "ARCHITECTURE.md",
    "CONTRIBUTING.md",
    ".github/workflows/ci.yml",
    ".github/workflows/pr-gates.yml",
    ".github/workflows/release.yml",
    "docs/decisions/README.md",
    "docs/lore/README.md",
    "contracts/README.md",
];

const RETIRED_CRATES: [&str; 8] = [
    "forge-cli",
    "forge-core",
    "forge-store",
    "forge-view",
    "forge-runtime",
    "forge_core",
    "forge_store",
    "forge_runtime",
];
const RETIRED_PRODUCT: &str = concat!("For", "ge");
const RETIRED_REPOSITORY: &str = concat!("the-", "forge");

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("workspace root")
        .to_path_buf()
}

fn visit(
    dir: &Path,
    accept: fn(&Path) -> bool,
    surface: Surface,
    found: &mut Vec<(PathBuf, Surface)>,
) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
    {
        let entry = entry.expect("directory entry");
        let path = entry.path();
        let kind = entry.file_type().expect("file type");
        if kind.is_dir() {
            visit(&path, accept, surface, found);
        } else if kind.is_file() && accept(&path) {
            found.push((path, surface));
        }
    }
}

fn extension(path: &Path, wanted: &str) -> bool {
    path.extension().is_some_and(|value| value == wanted)
}

fn file_name(path: &Path, wanted: &str) -> bool {
    path.file_name().is_some_and(|value| value == wanted)
}

fn living_surfaces(root: &Path) -> Vec<(PathBuf, Surface)> {
    let mut found = FIXED_PROSE
        .iter()
        .map(|relative| (root.join(relative), Surface::Prose))
        .collect::<Vec<_>>();

    for relative in [
        "docs/guides",
        "openspec/specs",
        "recipes",
        "agents/charters",
    ] {
        visit(
            &root.join(relative),
            |path| extension(path, "md"),
            Surface::Prose,
            &mut found,
        );
    }
    visit(
        &root.join("recipes"),
        |path| file_name(path, "policy.json"),
        Surface::JsonDescription,
        &mut found,
    );
    visit(
        &root.join("agents"),
        |path| extension(path, "json"),
        Surface::JsonDescription,
        &mut found,
    );
    visit(
        &root.join("crates"),
        |path| extension(path, "rs"),
        Surface::RustComments,
        &mut found,
    );
    visit(
        &root.join("crates"),
        |path| file_name(path, "Cargo.toml"),
        Surface::CargoDescription,
        &mut found,
    );

    found.sort_by(|left, right| left.0.cmp(&right.0));
    found.dedup_by(|left, right| left.0 == right.0);
    found
}

fn word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn contains_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(start, _)| {
        let before = start
            .checked_sub(1)
            .and_then(|index| text.as_bytes().get(index));
        let end = start + word.len();
        let after = text.as_bytes().get(end);
        before.is_none_or(|byte| !word_byte(*byte)) && after.is_none_or(|byte| !word_byte(*byte))
    })
}

fn selected(surface: Surface, line: &str) -> bool {
    match surface {
        Surface::Prose => true,
        Surface::RustComments => line.contains("//"),
        Surface::JsonDescription => line.trim_start().starts_with("\"description\""),
        Surface::CargoDescription => {
            let line = line.trim_start();
            line.starts_with("description") || line.starts_with('#')
        }
    }
}

fn explicitly_allowed(file: &str, line: &str) -> bool {
    if line.contains("SwarmForge") {
        return true;
    }
    if matches!(file, "README.md" | "docs/lore/README.md")
        && line.contains(concat!("\"For", "ge\" survives as the verb"))
    {
        return true;
    }

    let history_file = matches!(
        file,
        "README.md"
            | "docs/lore/README.md"
            | ".github/workflows/ci.yml"
            | ".github/workflows/release.yml"
            | "crates/brokkr-cli/Cargo.toml"
    );
    history_file && (line.contains("`forge` shim") || line.contains("`{forge}` token"))
}

fn retired_name(line: &str) -> bool {
    contains_word(line, RETIRED_PRODUCT)
        || line.contains(RETIRED_REPOSITORY)
        || contains_word(line, "the forge")
        || contains_word(line, "The forge")
        || RETIRED_CRATES.iter().any(|name| line.contains(name))
}

/// Decision 0046's living specs quote these exact schema titles as data,
/// and proposed 0056's `boundary-record` amendment quotes v5's beside
/// v4's, because a new contract version keeps its siblings' spelling.
/// Remove only the quoted title, so a retired marquee elsewhere on the
/// same line remains an offense. Contract bodies already stay outside
/// the prose walk; their names do not become new product prose when cited.
fn without_contract_titles(file: &str, line: &str) -> String {
    let mut prose = line.to_string();
    if file.starts_with("openspec/specs/") {
        for title in [
            "`Forge run manifest v9`",
            "`Forge effect boundary v1`",
            "`Forge seat record v4`",
            "`Forge seat record v5`",
            "`Forge realms map v4`",
        ] {
            prose = prose.replace(title, "");
        }
    }
    prose
}

fn offenses_in(file: &str, contents: &str, surface: Surface) -> Vec<Offense> {
    contents
        .lines()
        .enumerate()
        .filter(|(_, line)| selected(surface, line))
        .filter(|(_, line)| {
            retired_name(&without_contract_titles(file, line)) && !explicitly_allowed(file, line)
        })
        .map(|(index, line)| Offense {
            file: file.to_string(),
            line: index + 1,
            text: line.trim().to_string(),
        })
        .collect()
}

fn render(offenses: &[Offense]) -> String {
    offenses
        .iter()
        .map(|offense| format!("{}:{}: {}", offense.file, offense.line, offense.text))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn allowed_history_mechanisms_and_verbs_pass() {
    let prose = concat!(
        "Brokkr forges each slice.\n",
        "A seat can forge a ruling line.\n",
        "The forged citation is left as the forging left it.\n",
        "The self-forge loop is bounded.\n",
        "Wire: forge-driver/v1; state: .forge/forge.db; ref: refs/forge/.\n",
        "SwarmForge is acknowledged.\n",
    );
    assert_eq!(offenses_in("README.md", prose, Surface::Prose), []);
    assert_eq!(
        offenses_in(
            "README.md",
            concat!(
                "**\"For",
                "ge\" survives as the verb.**\nThe `forge` shim is retired.\n"
            ),
            Surface::Prose,
        ),
        []
    );
    assert_eq!(
        offenses_in(
            ".github/workflows/ci.yml",
            "# The `{forge}` token remains a one-release fallback.\n",
            Surface::Prose,
        ),
        []
    );
}

#[test]
fn front_page_is_brief_proof_first_and_points_to_owners() {
    let root = workspace();
    let readme = std::fs::read_to_string(root.join("README.md")).expect("the front page ships");

    assert!(
        readme.lines().count() < 150,
        "README.md grew past the front-page budget"
    );
    assert!(
        readme.contains("Delivery-as-code for coding agents, compiled."),
        "the positioning line moved"
    );

    let install = readme.find("## Install").expect("install section");
    let quickstart = readme.find("## Quickstart").expect("quickstart section");
    let map = readme.find("## Read next").expect("documentation map");
    assert!(install < quickstart && quickstart < map, "{readme}");

    for proof in [
        "brokkr run --recipe brokkr-fast",
        "brokkr runs inspect --run latest",
        "brokkr stats graph",
        "assets/delivery-graph.svg",
        "REVIEW-SECURITY-HOLD",
    ] {
        assert!(readme.contains(proof), "front page lost proof: {proof}");
    }
    for owner in [
        "docs/guides/README.md",
        "docs/decisions/README.md",
        "docs/essays/README.md",
        "docs/lore/README.md",
        "docs/evidence/README.md",
        "CONTRIBUTING.md",
        "ARCHITECTURE.md",
    ] {
        assert!(readme.contains(owner), "front page lost owner: {owner}");
    }

    for moved in [
        "## The read surfaces",
        "## Recipes and composition",
        "## The agent library",
        "## Provider adapters",
        "## Secrets",
        "## The journal and verification",
        "## Repo layout",
        "## The decision culture",
    ] {
        assert!(
            !readme.contains(moved),
            "guide material returned to README.md: {moved}"
        );
    }
    assert_eq!(
        readme
            .lines()
            .filter(|line| line.contains("](CONTRIBUTING.md)"))
            .count(),
        1,
        "contributing must remain one map entry"
    );

    // Decision 0134 rulings 2 and 3: no acknowledgment heading, no decision
    // cited by number or file, and the decision record linked once.
    assert_eq!(
        acknowledgment_headings(&readme),
        Vec::<&str>::new(),
        "an acknowledgment heading returned to the front page"
    );
    assert_eq!(
        readme.matches("docs/decisions/README.md").count(),
        1,
        "the decision record must be linked once on the front page"
    );
    assert_eq!(
        readme.matches("docs/decisions/").count(),
        1,
        "only the decision index may be linked from the front page"
    );
    assert_eq!(
        decision_citations(&readme),
        Vec::<String>::new(),
        "the front page cites a decision"
    );
}

fn is_heading_line(line: &str) -> bool {
    let lower = line.trim_start().to_ascii_lowercase();
    lower.starts_with('#')
        || (lower.starts_with("<h") && lower.as_bytes().get(2).is_some_and(u8::is_ascii_digit))
}

fn acknowledgment_headings(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| is_heading_line(line) && line.to_ascii_lowercase().contains("acknowledg"))
        .collect()
}

fn decision_citations(text: &str) -> Vec<String> {
    let tokens: Vec<&str> = text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|token| !token.is_empty())
        .collect();
    let mut found = Vec::new();
    for (idx, token) in tokens.iter().enumerate() {
        let all_digits = token.bytes().all(|b| b.is_ascii_digit());
        let four_digit_zero = all_digits && token.len() == 4 && token.starts_with('0');
        let after_word = all_digits
            && idx > 0
            && (tokens[idx - 1].eq_ignore_ascii_case("decision")
                || tokens[idx - 1].eq_ignore_ascii_case("decisions"));
        if four_digit_zero || after_word {
            found.push((*token).to_string());
        }
    }
    found
}

#[test]
fn front_page_guards_catch_acknowledgment_and_citation_bypasses() {
    assert_eq!(
        acknowledgment_headings(
            "## Acknowledgments
## Acknowledgements
### Acknowledgments
<h2>Acknowledgements</h2>
Normal prose mentioning acknowledgment.
"
        ),
        vec![
            "## Acknowledgments",
            "## Acknowledgements",
            "### Acknowledgments",
            "<h2>Acknowledgements</h2>",
        ]
    );
    assert_eq!(
        decision_citations(
            "See decisions 0004 and 0005, decision
0019, 0037 ruling 1, decision 7, and docs/decisions/0134-x.md."
        ),
        vec!["0004", "0005", "0019", "0037", "7", "0134"]
    );
    assert_eq!(
        decision_citations("Read the [Decision record](docs/decisions/README.md) from 2026."),
        Vec::<String>::new()
    );
}

#[test]
fn displaced_front_page_sections_have_documentation_homes() {
    let root = workspace();
    for (relative, marker) in [
        (
            "docs/guides/read-surfaces.md",
            "`brokkr runs inspect` — one run, explained",
        ),
        (
            "docs/guides/recipe-authoring.md",
            "$ brokkr library recipes list",
        ),
        (
            "docs/guides/agent-library.md",
            "$ brokkr library agents list",
        ),
        (
            "docs/guides/provider-adapters.md",
            "A provider adapter is **data**",
        ),
        (
            "docs/guides/secrets.md",
            "$ brokkr system secrets set GITHUB_TOKEN",
        ),
        (
            "docs/guides/journal-and-verification.md",
            "$ brokkr journal verify",
        ),
        (
            "docs/guides/repository-layout.md",
            "| `crates/` | The engine:",
        ),
        ("docs/decisions/README.md", "## The decision culture"),
        (
            "docs/essays/README.md",
            "## The reading path from the determinism laws",
        ),
    ] {
        let contents = std::fs::read_to_string(root.join(relative))
            .unwrap_or_else(|error| panic!("{relative}: {error}"));
        assert!(contents.contains(marker), "{relative} lost: {marker}");
    }
}

#[test]
fn retired_names_fail_with_file_and_line() {
    let prose = concat!(
        "Brokkr is current.\n",
        "For",
        "ge was left on a living surface.\n",
        "the-",
        "forge is also retired.\n",
        "the forge is still a product noun here.\n",
        "The forge opens a sentence as the same noun.\n",
        "Dependencies: forge-core and forge_runtime.\n",
    );
    let offenses = offenses_in("docs/guides/example.md", prose, Surface::Prose);
    assert_eq!(offenses.len(), 5, "{}", render(&offenses));
    assert_eq!(offenses[0].line, 2);
    assert_eq!(offenses[4].line, 6);
    let failure = render(&offenses);
    assert!(failure.contains("docs/guides/example.md:2:"), "{failure}");
    assert!(failure.contains("docs/guides/example.md:6:"), "{failure}");

    let rust = concat!("let answer = 42; /", "/ For", "ge is retired here.\n");
    let offenses = offenses_in("crates/example/src/lib.rs", rust, Surface::RustComments);
    assert_eq!(offenses.len(), 1, "{}", render(&offenses));
    assert_eq!(offenses[0].line, 1);
}

#[test]
fn a_quoted_contract_title_is_data_and_never_licenses_retired_prose() {
    let file = "openspec/specs/boundary-record/spec.md";
    for title in [
        "Forge run manifest v9",
        "Forge effect boundary v1",
        "Forge seat record v4",
        "Forge seat record v5",
        "Forge realms map v4",
    ] {
        let citation = format!("The contract title is `{title}`.");
        assert!(offenses_in(file, &citation, Surface::Prose).is_empty());
        assert_eq!(
            offenses_in(
                file,
                &format!("{citation} Forge is the product."),
                Surface::Prose
            )
            .len(),
            1
        );
        assert_eq!(offenses_in(file, title, Surface::Prose).len(), 1);
        assert_eq!(offenses_in("README.md", &citation, Surface::Prose).len(), 1);
    }
    assert_eq!(
        offenses_in(file, "`Forge run manifest v10`", Surface::Prose).len(),
        1
    );
}

#[test]
fn living_surfaces_have_no_retired_product_or_crate_names() {
    let root = workspace();
    let surfaces = living_surfaces(&root);
    assert!(
        surfaces.len() > 100,
        "living-surface walk is suspiciously small"
    );

    let mut offenses = Vec::new();
    for (path, surface) in surfaces {
        let relative = path.strip_prefix(&root).expect("workspace-relative path");
        let relative = relative.to_string_lossy().replace('\\', "/");
        let contents = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        offenses.extend(offenses_in(&relative, &contents, surface));
    }

    assert!(
        offenses.is_empty(),
        "retired forge-to-Brokkr names remain:\n{}",
        render(&offenses)
    );
}
