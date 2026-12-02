//! Cross-crate harness-dispersion gate (decision 0075 ruling 1; proposed
//! decision 0133 ruling 7; `#347` Slice 3).
//!
//! Ensures every production crate outside `brokkr-drivers` and
//! `brokkr-protocol` (derived dynamically from workspace `Cargo.toml` members,
//! automatically covering `brokkr-seatbelt-probe` and any newly added crate)
//! does not silently scatter switches on built-in harness names,
//! `AdapterKind::<Variant>` (including aliased, grouped, and glob imports),
//! parallel per-harness enum variants (`Format::Claude`, `Cli::Codex`,
//! `LegacyProvenance::LaneTally`, etc.), or harness-prefixed string literals
//! (`"claude-"`, `"codex-thread"`, etc.) outside the exact, bidirectional
//! `(file, sorted_hits)` allowlist pinned below.
//!
//! Both vocabulary sets are derived directly from `AdapterKind::ALL` (no
//! hand-copied list that can drift behind a new kind). The allowlist pins the
//! exact sorted list of matched hits per file: adding, removing, or swapping a
//! hit (even at the same count, e.g. `"exec"` -> `"agy"`) fails the gate.

use brokkr_protocol::adapter_data::AdapterKind;

use super::scan::{
    cfg_test_gated, closing, is_ident, lex_with_literals, parse_use_item, resolve_modules, text,
    Import, Token,
};
use super::*;

/// Workspace crates exempt from the dispersion gate: `brokkr-drivers` owns the
/// per-harness driver implementations and `brokkr-protocol` defines
/// `AdapterKind`, pure `adapter_data`, and `native_controls` (decision 0133
/// ruling 7).
const EXEMPT_CRATES: [&str; 2] = ["brokkr-drivers", "brokkr-protocol"];

/// Derive every production crate target root (excluding `test`, `bench`, and
/// `example` targets so `lib`, `bin`, `cdylib`, `rlib`, `dylib`, `staticlib`,
/// `proc-macro`, and `custom-build` are all scanned fail-closed) from
/// workspace members outside [`EXEMPT_CRATES`].
fn scanned_roots_from<'a>(
    root: &Path,
    packages: impl IntoIterator<Item = &'a Package>,
) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for package in packages {
        if EXEMPT_CRATES.contains(&package.name.as_str()) {
            continue;
        }
        for target in &package.targets {
            if target
                .kind
                .iter()
                .all(|kind| !matches!(kind.as_str(), "test" | "bench" | "example"))
            {
                let relative = target
                    .src_path
                    .strip_prefix(root)
                    .expect("workspace member target under workspace root")
                    .to_path_buf();
                roots.push(relative);
            }
        }
    }
    roots.sort();
    roots
}

fn scanned_roots(root: &Path) -> Vec<PathBuf> {
    scanned_roots_from(root, members(metadata()))
}

/// Exhaustive variant spelling for every [`AdapterKind`] (compile-time bound so
/// an added kind cannot be omitted).
fn adapter_variant_name(kind: AdapterKind) -> &'static str {
    match kind {
        AdapterKind::Claude => "Claude",
        AdapterKind::Lanetally => "Lanetally",
        AdapterKind::Codex => "Codex",
        AdapterKind::Dsh => "Dsh",
        AdapterKind::Qoder => "Qoder",
        AdapterKind::Agy => "Agy",
        AdapterKind::Exec => "Exec",
    }
}

/// Whether `ident` is a PascalCase enum variant spelling matching a built-in
/// harness in [`AdapterKind::ALL`]. When `include_exec` is `false`, `Exec` is
/// excluded so POSIX `execve(2)` error variants like `Refusal::Exec` are not
/// mistaken for a harness switch, while `AdapterKind::Exec` is always caught.
fn matches_harness_variant(ident: &str, include_exec: bool) -> bool {
    if !ident.starts_with(|c: char| c.is_ascii_uppercase()) {
        return false;
    }
    AdapterKind::ALL.iter().any(|&kind| {
        if !include_exec && kind == AdapterKind::Exec {
            return false;
        }
        ident == adapter_variant_name(kind) || ident.eq_ignore_ascii_case(kind.command_name())
    })
}

/// Whether `inner` (the unquoted contents of a string literal) is an exact
/// built-in harness command name from [`AdapterKind::ALL`] (including `"exec"`)
/// or a model-harness prefix (`"<harness>-..."` / `"<harness>_..."`).
fn matches_harness_literal(inner: &str) -> bool {
    AdapterKind::ALL.iter().any(|&kind| {
        let name = kind.command_name();
        if inner == name {
            return true;
        }
        if kind == AdapterKind::Exec {
            return false;
        }
        inner
            .strip_prefix(name)
            .is_some_and(|rest| rest.starts_with('-') || rest.starts_with('_'))
    })
}

/// Shared sorted hit list for exhaustive two-match `AdapterKind` tables.
const ALL_ADAPTER_KINDS_TWICE: &[&str] = &[
    "AdapterKind::Agy",
    "AdapterKind::Agy",
    "AdapterKind::Claude",
    "AdapterKind::Claude",
    "AdapterKind::Codex",
    "AdapterKind::Codex",
    "AdapterKind::Dsh",
    "AdapterKind::Dsh",
    "AdapterKind::Exec",
    "AdapterKind::Exec",
    "AdapterKind::Lanetally",
    "AdapterKind::Lanetally",
    "AdapterKind::Qoder",
    "AdapterKind::Qoder",
];

/// Exact bidirectional `(file, sorted_hits)` allowlist of production files
/// outside [`EXEMPT_CRATES`] that currently reference a built-in harness
/// literal or harness enum variant.
const ALLOWED_FILES: &[(&str, &[&str])] = &[
    // brokkr-core: historical journal/transcript markers.
    (
        "crates/brokkr-core/src/seat.rs",
        &["literal \"agy-conversation\""],
    ),
    (
        "crates/brokkr-core/src/seat/meter.rs",
        &["literal \"claude-\""],
    ),
    // brokkr-hands: boxed exec session label.
    ("crates/brokkr-hands/src/hands.rs", &["literal \"exec\""]),
    // brokkr-view: historical pre-v7 legacy provenance & transcript-kind decoders.
    (
        "crates/brokkr-view/src/participant.rs",
        &[
            "LegacyProvenance::Claude",
            "LegacyProvenance::LaneTally",
            "literal \"claude\"",
            "literal \"lanetally\"",
        ],
    ),
    (
        "crates/brokkr-view/src/transcript.rs",
        &[
            "LegacyProvenance::Claude",
            "LegacyProvenance::LaneTally",
            "literal \"claude-session\"",
            "literal \"claude-session\"",
            "literal \"codex-thread\"",
            "literal \"codex-thread\"",
            "literal \"dsh-session\"",
            "literal \"dsh-session\"",
        ],
    ),
    // brokkr-runtime: adapter-data, bundle-compile, MCP-policy, exec dispatch,
    // and capability-call replay boundary.
    (
        "crates/brokkr-runtime/src/agents/kinds.rs",
        ALL_ADAPTER_KINDS_TWICE,
    ),
    (
        "crates/brokkr-runtime/src/agents/load/route.rs",
        &["literal \"dsh\""],
    ),
    (
        "crates/brokkr-runtime/src/agents/mcp.rs",
        &[
            "AdapterKind::Agy",
            "AdapterKind::Claude",
            "AdapterKind::Codex",
            "AdapterKind::Dsh",
            "AdapterKind::Exec",
            "AdapterKind::Lanetally",
            "AdapterKind::Qoder",
        ],
    ),
    ("crates/brokkr-runtime/src/argv.rs", &["literal \"exec\""]),
    (
        "crates/brokkr-runtime/src/bundle.rs",
        &[
            "literal \"claude\"",
            "literal \"codex\"",
            "literal \"codex\"",
            "literal \"codex\"",
            "literal \"codex\"",
            "literal \"exec\"",
            "literal \"exec\"",
            "literal \"lanetally\"",
        ],
    ),
    (
        "crates/brokkr-runtime/src/bundle/capability_record.rs",
        &["literal \"exec\"", "literal \"exec\""],
    ),
    (
        "crates/brokkr-runtime/src/bundle/charters.rs",
        &["literal \"exec\""],
    ),
    (
        "crates/brokkr-runtime/src/bundle/compose/folder.rs",
        &["literal \"exec\""],
    ),
    (
        "crates/brokkr-runtime/src/bundle/mcp.rs",
        ALL_ADAPTER_KINDS_TWICE,
    ),
    (
        "crates/brokkr-runtime/src/bundle/model_policy.rs",
        &[
            "literal \"claude\"",
            "literal \"codex\"",
            "literal \"dsh\"",
            "literal \"dsh\"",
            "literal \"lanetally\"",
        ],
    ),
    (
        "crates/brokkr-runtime/src/bundle/route_policy.rs",
        &["literal \"exec\""],
    ),
    (
        "crates/brokkr-runtime/src/bundle/sandbox.rs",
        &["literal \"codex\"", "literal \"codex\""],
    ),
    (
        "crates/brokkr-runtime/src/capabilities.rs",
        &["AdapterKind::Exec", "literal \"dsh\""],
    ),
    (
        "crates/brokkr-runtime/src/engine/boxed.rs",
        &["literal \"exec\""],
    ),
    (
        "crates/brokkr-runtime/src/engine/capability_calls.rs",
        &["Format::Claude", "Format::Codex", "Format::Dsh"],
    ),
    (
        "crates/brokkr-runtime/src/engine/input.rs",
        &["literal \"codex\""],
    ),
    (
        "crates/brokkr-runtime/src/engine/resume/legacy.rs",
        &["literal \"codex-thread\""],
    ),
    (
        "crates/brokkr-runtime/src/engine/sequence/dialect.rs",
        &["literal \"exec\""],
    ),
    // brokkr-cli: composition root, cold-command wiring, init scaffolds, dsh-key, doctor.
    (
        "crates/brokkr-cli/src/cold_command.rs",
        &[
            "ColdCommand::Claude",
            "ColdCommand::Codex",
            "ColdCommand::Dsh",
            "ColdCommand::Lanetally",
            "literal \"claude\"",
            "literal \"codex\"",
            "literal \"dsh\"",
            "literal \"lanetally\"",
        ],
    ),
    (
        "crates/brokkr-cli/src/doctor/providers.rs",
        &["literal \"dsh\""],
    ),
    (
        "crates/brokkr-cli/src/dsh_key.rs",
        &["AdapterKind::Dsh", "literal \"dsh\""],
    ),
    (
        "crates/brokkr-cli/src/dsh_key/home.rs",
        &["literal \"dsh\""],
    ),
    (
        "crates/brokkr-cli/src/init.rs",
        &[
            "Cli::Claude",
            "Cli::Claude",
            "Cli::Claude",
            "Cli::Claude",
            "Cli::Claude",
            "Cli::Claude",
            "Cli::Claude",
            "Cli::Claude",
            "Cli::Codex",
            "Cli::Codex",
            "Cli::Codex",
            "Cli::Codex",
            "Cli::Codex",
            "Cli::Codex",
            "Cli::Dsh",
            "Cli::Dsh",
            "Cli::Dsh",
            "Cli::Dsh",
            "Cli::Dsh",
            "Cli::Dsh",
            "literal \"claude\"",
            "literal \"codex\"",
            "literal \"dsh\"",
        ],
    ),
    (
        "crates/brokkr-cli/src/init/adapters.rs",
        &[
            "Cli::Claude",
            "Cli::Codex",
            "Cli::Dsh",
            "literal \"claude\"",
            "literal \"claude\"",
            "literal \"claude\"",
            "literal \"claude-fable-5-2\"",
            "literal \"claude-haiku-4-5-20251001\"",
            "literal \"claude-opus-5-5\"",
            "literal \"claude-sonnet-5-5\"",
        ],
    ),
    (
        "crates/brokkr-cli/src/init/bundle.rs",
        &["literal \"exec\"", "literal \"exec\""],
    ),
    (
        "crates/brokkr-cli/src/init/choice.rs",
        &["Cli::Claude", "Cli::Claude", "Cli::Claude", "Cli::Dsh"],
    ),
    (
        "crates/brokkr-cli/src/init/claims.rs",
        &["Cli::Claude", "Cli::Codex", "Cli::Dsh"],
    ),
    ("crates/brokkr-cli/src/lib.rs", &["AdapterKind::Dsh"]),
];

/// Unquote a Rust plain, raw, byte, or C-string literal (`"foo"`, `b"foo"`,
/// `c"foo"`, `r"foo"`, `r#"foo"#`, `br#"foo"#`, `cr#"foo"#`).
fn unquote_string(raw: &str) -> Option<&str> {
    let body = raw
        .strip_prefix('b')
        .or_else(|| raw.strip_prefix('c'))
        .unwrap_or(raw);
    if let Some(inner) = body.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        return Some(inner);
    }
    let after_r = body.strip_prefix('r')?;
    let hashes = after_r.bytes().take_while(|&b| b == b'#').count();
    let quoted = after_r.get(hashes..)?.strip_prefix('"')?;
    let tail = quoted.strip_suffix(&"#".repeat(hashes))?;
    tail.strip_suffix('"')
}

/// Token ranges belonging to inline `#[cfg(test)]` items (`mod`, `fn`, `use`,
/// etc.) so unit tests colocated in production files are excluded from the scan.
fn cfg_test_spans(tokens: &[Token]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        let kw = text(tokens, at);
        if matches!(
            kw,
            "mod"
                | "fn"
                | "use"
                | "type"
                | "trait"
                | "const"
                | "static"
                | "struct"
                | "enum"
                | "impl"
        ) && cfg_test_gated(tokens, at)
        {
            if let Some(end) = item_end(tokens, at) {
                spans.push((at, end));
                at = end + 1;
                continue;
            }
        }
        at += 1;
    }
    spans
}

fn item_end(tokens: &[Token], from: usize) -> Option<usize> {
    let mut idx = from;
    while idx < tokens.len() {
        match text(tokens, idx) {
            ";" => return Some(idx),
            "{" => return closing(tokens, idx),
            _ => idx += 1,
        }
    }
    None
}

fn in_spans(idx: usize, spans: &[(usize, usize)]) -> bool {
    spans.iter().any(|&(a, b)| idx >= a && idx <= b)
}

/// Whether `tok` is an identifier that can name an import alias (excluding `_`),
/// sharing `scan::is_ident` as the single identifier rule (decision 0071 ruling 5).
fn is_alias_ident(tok: &str) -> bool {
    tok != "_" && is_ident(tok)
}

/// Try to parse a `use` item starting at `idx` (excluding `use<...>` precise
/// capturing bounds), returning `(imports, semicolon_idx)` on success.
fn try_parse_use(tokens: &[Token], idx: usize) -> Option<(Vec<Import>, usize)> {
    if text(tokens, idx) != "use" || text(tokens, idx + 1) == "<" {
        return None;
    }
    let mut end = idx + 1;
    parse_use_item(tokens, &mut end).map(|imports| (imports, end))
}

/// Collect `(open_brace, close_brace)` spans of inline `mod <ident> { ... }`
/// blocks outside `test_spans`, used to scope `AdapterKind` import aliases to
/// their declaring module.
fn inline_mod_spans(tokens: &[Token], test_spans: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut at = 0;
    while at + 2 < tokens.len() {
        if !in_spans(at, test_spans)
            && text(tokens, at) == "mod"
            && is_ident(text(tokens, at + 1))
            && text(tokens, at + 2) == "{"
        {
            if let Some(close) = closing(tokens, at + 2) {
                spans.push((at + 2, close));
            }
        }
        at += 1;
    }
    spans
}

/// The innermost inline `mod` span enclosing token `idx`, or `None` for the
/// file's root module.
fn enclosing_mod(idx: usize, mod_spans: &[(usize, usize)]) -> Option<(usize, usize)> {
    mod_spans
        .iter()
        .copied()
        .filter(|&(a, b)| idx > a && idx < b)
        .min_by_key(|&(a, b)| b - a)
}

/// Parse every production `use` item outside `test_spans` through
/// [`parse_use_item`], flattening nested and redundant brace groups and tagging
/// each import with its enclosing inline module scope.
fn collect_imports(
    tokens: &[Token],
    test_spans: &[(usize, usize)],
    mod_spans: &[(usize, usize)],
) -> Vec<(Option<(usize, usize)>, Import)> {
    let mut imports = Vec::new();
    let mut idx = 0;
    while idx < tokens.len() {
        if !in_spans(idx, test_spans) {
            if let Some((parsed, end)) = try_parse_use(tokens, idx) {
                let scope = enclosing_mod(idx, mod_spans);
                for import in parsed {
                    imports.push((scope, import));
                }
                idx = end + 1;
                continue;
            }
        }
        idx += 1;
    }
    imports
}

/// The item segment an import path names, resolving trailing `self` (e.g.
/// `AdapterKind::{self as K}` or `AdapterKind::{{self as K}}`) to its parent.
fn import_target(path: &[String]) -> Option<&str> {
    match path.last().map(String::as_str) {
        Some("self") => path.len().checked_sub(2).map(|i| path[i].as_str()),
        other => other,
    }
}

/// Collect every name visible in `scope` that refers to `AdapterKind`:
/// `AdapterKind` itself plus any aliased import in `scope` (or imported from
/// its parent module via `use super::...`). Sibling inline modules cannot
/// pollute one another's alias set.
fn adapter_kind_aliases(
    imports: &[(Option<(usize, usize)>, Import)],
    scope: Option<(usize, usize)>,
    mod_spans: &[(usize, usize)],
) -> BTreeSet<String> {
    let mut aliases = BTreeSet::from(["AdapterKind".to_string()]);
    if let Some((open, _)) = scope {
        let parent = enclosing_mod(open, mod_spans);
        let parent_aliases = adapter_kind_aliases(imports, parent, mod_spans);
        for (imp_scope, imp) in imports {
            if *imp_scope != scope || imp.path.first().map(String::as_str) != Some("super") {
                continue;
            }
            if imp.path.len() == 2 && imp.path[1] == "*" {
                aliases.extend(parent_aliases.iter().cloned());
                continue;
            }
            let Some(target) = import_target(&imp.path).filter(|t| parent_aliases.contains(*t))
            else {
                continue;
            };
            let bound = imp.alias.as_deref().unwrap_or(target);
            if is_alias_ident(bound) {
                aliases.insert(bound.to_string());
            }
        }
    }
    let mut changed = true;
    while changed {
        changed = false;
        for (imp_scope, import) in imports {
            if *imp_scope != scope {
                continue;
            }
            let Some(alias) = import.alias.as_deref() else {
                continue;
            };
            if is_alias_ident(alias)
                && import_target(&import.path).is_some_and(|target| aliases.contains(target))
            {
                changed |= aliases.insert(alias.to_string());
            }
        }
    }
    aliases
}

/// Record a `<prefix>::<leaf>` harness switch or `<adapter_alias>::*` glob hit.
fn record_path_hit(
    line: usize,
    prefix: &str,
    leaf: &str,
    adapter_aliases: &BTreeSet<String>,
    hits: &mut Vec<(usize, String)>,
) {
    let is_adapter = adapter_aliases.contains(prefix);
    if is_adapter && leaf == "*" {
        hits.push((line, format!("{prefix}::*")));
    } else if matches_harness_variant(leaf, is_adapter) {
        hits.push((line, format!("{prefix}::{leaf}")));
    }
}

/// Scan a `<prefix>::{ ... }` brace group in fallback token mode (e.g. an
/// unreadable `macro_rules!` `use $crate::...::AdapterKind::{Claude, Exec};`)
/// so group hits are not lost when `parse_use_item` declines the item.
fn scan_brace_group(
    tokens: &[Token],
    open_idx: usize,
    prefix: &str,
    adapter_aliases: &BTreeSet<String>,
    hits: &mut Vec<(usize, String)>,
) {
    let Some(close_idx) = closing(tokens, open_idx) else {
        return;
    };
    let mut i = open_idx + 1;
    let mut depth = 0usize;
    let mut after_as = false;
    while i < close_idx {
        let (line, ref tok) = tokens[i];
        match tok.as_str() {
            "{" => {
                depth += 1;
                after_as = false;
            }
            "}" => {
                depth = depth.saturating_sub(1);
                after_as = false;
            }
            "," => after_as = false,
            "as" => after_as = true,
            _ if depth == 0 && !after_as && text(tokens, i + 1) != "::" => {
                record_path_hit(line, prefix, tok, adapter_aliases, hits);
            }
            _ => {}
        }
        i += 1;
    }
}

/// Record a switch hit at a non-`use` token (`::` path or string literal).
fn record_token_hit(
    tokens: &[Token],
    literals: &BTreeMap<usize, String>,
    idx: usize,
    adapter_aliases: &BTreeSet<String>,
    hits: &mut Vec<(usize, String)>,
) {
    let (line, ref tok) = tokens[idx];
    if tok == "::" {
        let prefix = idx.checked_sub(1).map_or("", |prev| text(tokens, prev));
        let next = text(tokens, idx + 1);
        if next == "{" {
            scan_brace_group(tokens, idx + 1, prefix, adapter_aliases, hits);
        } else {
            record_path_hit(line, prefix, next, adapter_aliases, hits);
        }
    } else if let Some(inner) = literals.get(&idx).and_then(|raw| unquote_string(raw)) {
        if matches_harness_literal(inner) {
            hits.push((line, format!("literal \"{inner}\"")));
        }
    }
}

/// Find every production built-in harness switch in `source`, returning
/// `(line, description)` pairs.
fn harness_switches(source: &str) -> Vec<(usize, String)> {
    let (tokens, literals) = lex_with_literals(source);
    let test_spans = cfg_test_spans(&tokens);
    let mod_spans = inline_mod_spans(&tokens, &test_spans);
    let imports = collect_imports(&tokens, &test_spans, &mod_spans);
    let mut scope_aliases: BTreeMap<Option<(usize, usize)>, BTreeSet<String>> = BTreeMap::new();

    let mut hits = Vec::new();
    let mut idx = 0;
    while idx < tokens.len() {
        if in_spans(idx, &test_spans) {
            idx += 1;
            continue;
        }
        let scope = enclosing_mod(idx, &mod_spans);
        let adapter_aliases = scope_aliases
            .entry(scope)
            .or_insert_with(|| adapter_kind_aliases(&imports, scope, &mod_spans));
        if let Some((parsed, end)) = try_parse_use(&tokens, idx) {
            for import in &parsed {
                if let [.., prefix, leaf] = import.path.as_slice() {
                    record_path_hit(import.line, prefix, leaf, adapter_aliases, &mut hits);
                }
            }
            idx = end + 1;
            continue;
        }
        record_token_hit(&tokens, &literals, idx, adapter_aliases, &mut hits);
        idx += 1;
    }
    hits
}

/// Return matched `(line, description)` switch hits for `source`, sorted by
/// description then line number.
fn sorted_hits(source: &str) -> Vec<(usize, String)> {
    let mut hits = harness_switches(source);
    hits.sort_by(|(line_a, what_a), (line_b, what_b)| what_a.cmp(what_b).then(line_a.cmp(line_b)));
    hits
}

/// Format located switch hits as `L<line>: <description>` for drift diagnostics.
fn format_located_hits(hits: &[(usize, String)]) -> Vec<String> {
    hits.iter()
        .map(|(line, what)| format!("L{line}: {what}"))
        .collect()
}

/// Compare observed per-file sorted `(line, hit)` lists against the exact
/// allowlist, returning `(unexpected_or_drifted, stale_allowlist_entries)`.
fn dispersion_drift(
    observed: &BTreeMap<String, Vec<(usize, String)>>,
    allowed: &[(&str, &[&str])],
) -> (Vec<String>, Vec<String>) {
    let allowed_map: BTreeMap<&str, &[&str]> = allowed.iter().copied().collect();
    let mut unexpected = Vec::new();
    for (file, hits) in observed {
        match allowed_map.get(file.as_str()) {
            None => unexpected.push(format!(
                "{file} (unallowlisted): {:?}",
                format_located_hits(hits)
            )),
            Some(&expected)
                if hits
                    .iter()
                    .map(|(_, what)| what.as_str())
                    .ne(expected.iter().copied()) =>
            {
                unexpected.push(format!(
                    "{file}: expected {expected:?}, observed {:?}",
                    format_located_hits(hits)
                ));
            }
            Some(_) => {}
        }
    }
    let stale: Vec<String> = allowed_map
        .keys()
        .filter(|&&file| !observed.contains_key(file))
        .map(|&file| file.to_string())
        .collect();
    (unexpected, stale)
}

#[test]
fn the_harness_dispersion_scanner_catches_switches_and_ignores_comments_and_tests() {
    // Vocabulary stays bound to `AdapterKind::ALL`.
    for &kind in AdapterKind::ALL {
        assert!(matches_harness_literal(kind.command_name()));
        assert!(matches_harness_variant(adapter_variant_name(kind), true));
    }

    let clean = r#"
        // "claude", "exec", AdapterKind::Codex in line comment
        /* "dsh", Format::Claude, Cli::Dsh in block comment */
        #[cfg(test)]
        use brokkr_protocol::adapter_data::AdapterKind as TestUseAlias;
        #[cfg(test)]
        use brokkr_protocol::adapter_data::AdapterKind::{Exec, self as GroupedTestAlias};
        fn generic(name: &str) -> Option<AdapterKind> {
            let _ = <AdapterKind as crate::Parse>::parse(name);
            let _ = (
                AdapterKind::ALL,
                Refusal::Exec,
                crate::Exec,
                TestUseAlias::Exec,
                GroupedTestAlias::Exec,
                b'a',
                b"unrelated",
                c"other",
            );
            AdapterKind::parse(name)
        }
        #[cfg(test)]
        mod tests {
            use brokkr_protocol::adapter_data::AdapterKind as Refusal;
            use brokkr_protocol::adapter_data::AdapterKind as TestAlias;
            fn ok() {
                let _ = ("claude", b"agy", c"dsh", "exec", "claude-", AdapterKind::Exec, Refusal::Exec, TestAlias::Exec, Format::Codex);
            }
        }
    "#;
    assert_eq!(harness_switches(clean), Vec::<(usize, String)>::new());

    let leaky = r##"
        use brokkr_protocol::adapter_data::AdapterKind::{Claude, Exec};
        use brokkr_protocol::adapter_data::AdapterKind::{{Exec}};
        use brokkr_protocol::adapter_data::AdapterKind::*;
        use brokkr_protocol::adapter_data::AdapterKind::{{*}};
        use crate::init::Cli::{Codex, Dsh};
        fn bad(kind: AdapterKind, fmt: Format, prov: LegacyProvenance, name: &str) -> bool {
            matches!(kind, AdapterKind::Exec | AdapterKind::Agy)
                || matches!(fmt, Format::Claude)
                || matches!(prov, LegacyProvenance::LaneTally)
                || name == "exec"
                || name == "claude"
                || name == r#"qoder"#
                || name.starts_with("claude-")
                || name.as_bytes() == b"agy"
                || name.as_bytes() == br#"codex"#
                || name.as_bytes().starts_with(b"claude-")
                || c"dsh".to_bytes() == cr#"qoder"#.to_bytes()
        }
    "##;
    let found: Vec<String> = harness_switches(leaky)
        .into_iter()
        .map(|(_, what)| what)
        .collect();
    assert_eq!(
        found,
        vec![
            "AdapterKind::Claude",
            "AdapterKind::Exec",
            "AdapterKind::Exec",
            "AdapterKind::*",
            "AdapterKind::*",
            "Cli::Codex",
            "Cli::Dsh",
            "AdapterKind::Exec",
            "AdapterKind::Agy",
            "Format::Claude",
            "LegacyProvenance::LaneTally",
            "literal \"exec\"",
            "literal \"claude\"",
            "literal \"qoder\"",
            "literal \"claude-\"",
            "literal \"agy\"",
            "literal \"codex\"",
            "literal \"claude-\"",
            "literal \"dsh\"",
            "literal \"qoder\"",
        ]
    );
}

#[test]
fn aliased_adapter_kind_exec_fails_when_unallowlisted() {
    assert!(!is_alias_ident("_"));
    assert!(!is_alias_ident(";"));
    assert!(!is_alias_ident(""));
    assert!(!is_alias_ident("0Bad"));
    assert!(is_alias_ident("_Kind"));
    assert!(is_alias_ident("État"));
    assert!(is_alias_ident("Ki\u{0301}nd"));
    assert!(is_alias_ident("\u{2118}"));
    assert!(is_alias_ident("A\u{00B7}B"));

    let aliased = concat!(
        "mod chained {\n",
        "    use super::Kind as Chained;\n",
        "    fn f(k: Chained) -> bool { matches!(k, Chained::Exec) }\n",
        "}\n",
        "#[cfg(test)]\n",
        "use brokkr_protocol::adapter_data::AdapterKind as TestOnlyAlias;\n",
        "use brokkr_protocol::adapter_data::AdapterKind as _;\n",
        "use brokkr_protocol::adapter_data::AdapterKind as _Kind;\n",
        "use brokkr_protocol::adapter_data::AdapterKind as État;\n",
        "use brokkr_protocol::adapter_data::AdapterKind as Ki\u{0301}nd;\n",
        "use brokkr_protocol::adapter_data::AdapterKind as\u{200E}LrmAlias;\n",
        "use brokkr_protocol::adapter_data::AdapterKind as \u{2118};\n",
        "use brokkr_protocol::adapter_data::AdapterKind as Kind;\n",
        "use brokkr_protocol::adapter_data::{AdapterKind as Grouped};\n",
        "use brokkr_protocol::adapter_data::AdapterKind::{nested::{self as Refusal}, self as SelfAlias};\n",
        "use brokkr_protocol::adapter_data::AdapterKind::{{self as DoubleBrace}};\n",
        "use Kind::{{Exec}};\n",
        "use Kind::{{*}};\n",
        "fn check(k: Kind) -> bool {\n",
        "    let _ = <AdapterKind as crate::Parse>::parse(\"x\");\n",
        "    matches!(k, Kind::Exec)\n",
        "        || matches!(k, _Kind::Exec)\n",
        "        || matches!(k, État::Exec)\n",
        "        || matches!(k, Ki\u{0301}nd::Exec)\n",
        "        || matches!(k, LrmAlias::Exec)\n",
        "        || matches!(k, \u{2118}::Exec)\n",
        "        || matches!(k, Grouped::Exec)\n",
        "        || matches!(k, SelfAlias::Exec)\n",
        "        || matches!(k, DoubleBrace::Exec)\n",
        "        || matches!(k, Refusal::Exec)\n",
        "        || matches!(k, crate::Exec)\n",
        "        || matches!(k, TestOnlyAlias::Exec)\n",
        "}\n",
    );
    let (tokens, _) = lex_with_literals(aliased);
    let test_spans = cfg_test_spans(&tokens);
    let mod_spans = inline_mod_spans(&tokens, &test_spans);
    let imports = collect_imports(&tokens, &test_spans, &mod_spans);
    let aliases = adapter_kind_aliases(&imports, None, &mod_spans);
    for forbidden in ["_", "Refusal", "crate", "TestOnlyAlias"] {
        assert!(
            !aliases.contains(forbidden),
            "forbidden name `{forbidden}` must not pollute AdapterKind aliases: {aliases:?}"
        );
    }

    let hits = sorted_hits(aliased);
    let hit_names: Vec<&str> = hits.iter().map(|(_, what)| what.as_str()).collect();
    assert_eq!(
        hit_names,
        vec![
            "Chained::Exec",
            "DoubleBrace::Exec",
            "Grouped::Exec",
            "Kind::*",
            "Kind::Exec",
            "Kind::Exec",
            "Ki\u{0301}nd::Exec",
            "LrmAlias::Exec",
            "SelfAlias::Exec",
            "_Kind::Exec",
            "État::Exec",
            "\u{2118}::Exec",
        ]
    );

    let observed = BTreeMap::from([("crates/brokkr-runtime/src/aliased.rs".to_string(), hits)]);
    let (unexpected, stale) = dispersion_drift(&observed, &[]);
    assert_eq!(stale, Vec::<String>::new());
    assert_eq!(
        unexpected,
        vec![
            "crates/brokkr-runtime/src/aliased.rs (unallowlisted): [\"L3: Chained::Exec\", \"L29: DoubleBrace::Exec\", \"L27: Grouped::Exec\", \"L18: Kind::*\", \"L17: Kind::Exec\", \"L21: Kind::Exec\", \"L24: Ki\\u{301}nd::Exec\", \"L25: LrmAlias::Exec\", \"L28: SelfAlias::Exec\", \"L22: _Kind::Exec\", \"L23: État::Exec\", \"L26: \u{2118}::Exec\"]"
        ]
    );
}

#[test]
fn same_count_hit_swap_in_allowlisted_file_is_rejected() {
    let file = "crates/brokkr-hands/src/hands.rs";
    let allowed: &[(&str, &[&str])] = &[(file, &["literal \"exec\""])];

    let matching = BTreeMap::from([(
        file.to_string(),
        sorted_hits("fn f() { let _ = \"exec\"; }"),
    )]);
    assert_eq!(
        dispersion_drift(&matching, allowed),
        (Vec::new(), Vec::new())
    );

    let swapped = BTreeMap::from([(file.to_string(), sorted_hits("fn f() { let _ = \"agy\"; }"))]);
    let (unexpected, stale) = dispersion_drift(&swapped, allowed);
    assert_eq!(stale, Vec::<String>::new());
    assert_eq!(
        unexpected,
        vec![
            "crates/brokkr-hands/src/hands.rs: expected [\"literal \\\"exec\\\"\"], observed [\"L1: literal \\\"agy\\\"\"]"
        ]
    );

    let (empty_unexpected, stale_only) = dispersion_drift(&BTreeMap::new(), allowed);
    assert_eq!(empty_unexpected, Vec::<String>::new());
    assert_eq!(stale_only, vec![file.to_string()]);
}

#[test]
fn scanned_roots_filters_production_targets_and_sorts_deterministically() {
    let root = Path::new("/ws");
    let target = |kind: &str, rel: &str| Target {
        kind: vec![kind.to_string()],
        src_path: root.join(rel),
    };
    let pkg = |name: &str, targets: Vec<Target>| Package {
        id: name.to_string(),
        name: name.to_string(),
        version: "0.0.0".to_string(),
        source: None,
        dependencies: Vec::new(),
        targets,
        manifest_path: root.join("crates").join(name).join("Cargo.toml"),
        features: BTreeMap::new(),
    };
    // Planted in unsorted order so removing `roots.sort()` fails immediately.
    let packages = vec![
        pkg(
            "brokkr-drivers",
            vec![target("lib", "crates/brokkr-drivers/src/lib.rs")],
        ),
        pkg(
            "brokkr-protocol",
            vec![target("lib", "crates/brokkr-protocol/src/lib.rs")],
        ),
        pkg(
            "brokkr-zeta",
            vec![
                target("bin", "crates/brokkr-zeta/src/main.rs"),
                target("custom-build", "crates/brokkr-zeta/build.rs"),
                target("cdylib", "crates/brokkr-zeta/src/lib.rs"),
                target("test", "crates/brokkr-zeta/tests/it.rs"),
                target("bench", "crates/brokkr-zeta/benches/perf.rs"),
                target("example", "crates/brokkr-zeta/examples/demo.rs"),
            ],
        ),
        pkg(
            "brokkr-alpha",
            vec![target("proc-macro", "crates/brokkr-alpha/src/lib.rs")],
        ),
    ];
    assert_eq!(
        scanned_roots_from(root, &packages),
        vec![
            PathBuf::from("crates/brokkr-alpha/src/lib.rs"),
            PathBuf::from("crates/brokkr-zeta/build.rs"),
            PathBuf::from("crates/brokkr-zeta/src/lib.rs"),
            PathBuf::from("crates/brokkr-zeta/src/main.rs"),
        ]
    );
}

/// Decision 0075 ruling 1 / Decision 0133 ruling 7: production code outside
/// `brokkr-drivers` and `brokkr-protocol` never scatters switches on built-in
/// harness names, `AdapterKind::<Variant>` (including aliases), parallel
/// harness enums, or harness-prefixed literals outside the exact
/// `(file, sorted_hits)` allowlist.
#[test]
fn non_driver_crates_do_not_scatter_harness_switches_outside_allowlist() {
    let root = workspace();
    let roots = scanned_roots(&root);
    assert!(
        roots.contains(&PathBuf::from("crates/brokkr-seatbelt-probe/src/main.rs")),
        "workspace-derived roots must include brokkr-seatbelt-probe: {roots:?}"
    );
    assert!(
        roots
            .iter()
            .all(|p| !p.starts_with("crates/brokkr-drivers")
                && !p.starts_with("crates/brokkr-protocol")),
        "exempt crates must not be scanned: {roots:?}"
    );

    let mut production = BTreeSet::new();
    let mut refused = Vec::new();
    for entry in &roots {
        let tree = resolve_modules(&root, entry);
        production.extend(tree.production);
        refused.extend(tree.refused);
    }
    assert_eq!(
        refused,
        Vec::<String>::new(),
        "every production module must resolve cleanly"
    );

    let mut observed: BTreeMap<String, Vec<(usize, String)>> = BTreeMap::new();
    for relative in &production {
        let source = std::fs::read_to_string(root.join(relative)).expect("readable source");
        let hits = sorted_hits(&source);
        if !hits.is_empty() {
            observed.insert(relative.to_string_lossy().into_owned(), hits);
        }
    }

    let (unexpected, stale) = dispersion_drift(&observed, ALLOWED_FILES);
    assert!(
        unexpected.is_empty() && stale.is_empty(),
        "cross-crate harness dispersion drifted (decision 0075 ruling 1; decision 0133 ruling 7).\n\
         unexpected or hit-drifted files: {unexpected:#?}\n\
         stale allowlist entries (remove from ALLOWED_FILES): {stale:#?}"
    );
}

#[test]
fn leading_bom_macro_use_group_and_sibling_module_aliases_behave_accurately() {
    // Leading UTF-8 BOM must not fuse onto the first token (`mod`, `use`, etc.).
    let bom_source =
        "\u{FEFF}use brokkr_protocol::AdapterKind;\nfn f() { let _ = AdapterKind::Exec; }\n";
    let (tokens, _) = lex_with_literals(bom_source);
    assert_eq!(text(&tokens, 0), "use");
    assert_eq!(
        sorted_hits(bom_source)
            .into_iter()
            .map(|(_, what)| what)
            .collect::<Vec<_>>(),
        vec!["AdapterKind::Exec"]
    );

    // Unreadable macro `use $crate::...::AdapterKind::{Claude, Exec};` must
    // still report its brace-group hits through the fallback token scan.
    let macro_use =
        "macro_rules! m { () => { use $crate::adapter_data::AdapterKind::{Claude, Exec}; }; }\n";
    assert_eq!(
        sorted_hits(macro_use)
            .into_iter()
            .map(|(_, what)| what)
            .collect::<Vec<_>>(),
        vec!["AdapterKind::Claude", "AdapterKind::Exec"]
    );

    // Sibling inline modules must not share `AdapterKind` aliases unless they
    // explicitly inherit via `use super::*;`.
    let sibling_mods = concat!(
        "mod a { use brokkr_protocol::AdapterKind as Kind; }\n",
        "mod b { enum Kind { Exec } fn f() { let _ = Kind::Exec; } }\n",
        "mod c { use brokkr_protocol::AdapterKind as K; mod inner { use super::*; fn g() { let _ = K::Exec; } } }\n",
    );
    assert_eq!(
        sorted_hits(sibling_mods)
            .into_iter()
            .map(|(_, what)| what)
            .collect::<Vec<_>>(),
        vec!["K::Exec"]
    );
}
