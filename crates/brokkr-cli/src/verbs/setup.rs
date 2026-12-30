//! The verbs that prepare the workspace, its libraries and its drivers:
//! `init`, `doctor`, `library compile`, `library recipes`, `library agents`,
//! `runs muninn`, `system secrets`, `driver` and the hidden `fake-driver`.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use brokkr_core::policy::audit::SWEEP_BUDGET;
use brokkr_runtime::bundle::is_engine_owned;
use brokkr_runtime::bundle::Bundle;
use brokkr_runtime::launch::{self, BundleSource};
use brokkr_runtime::places::{SecretsStore, FOLDER, SECRETS};
use brokkr_runtime::realms::World;
use serde_json::{json, Value};

use crate::cli_args::{CompileArgs, DoctorArgs, DriverArgs, FakeDriverArgs, InitArgs};
use crate::folder::{DoctorDefaults, Layout};
use crate::recipes::personal::Onto::Project;
use crate::{agents, doctor, init, muninn, recipes};
use crate::{driver_payload, now_rfc3339};
use crate::{world_and_hearths, AgentsCmd, Exit, MuninnCmd, RecipesCmd, SecretsCmd};

pub(crate) mod host;

#[derive(clap::Subcommand)]
pub(crate) enum ConfigurationCmd {
    /// Manage the operator-side secrets store: bundles
    /// and journals carry NAMES only; values live in this env-format
    /// file outside version control. There is no value-printing verb.
    Secrets {
        #[command(subcommand)]
        command: SecretsCmd,
    },
    /// Manage the machine's host configuration.
    Host {
        #[command(subcommand)]
        command: host::HostCmd,
    },
}

pub(crate) fn configuration(workspace: &Path, command: ConfigurationCmd) -> Result<ExitCode> {
    match command {
        ConfigurationCmd::Secrets { command } => secrets(workspace, command),
        ConfigurationCmd::Host { command } => host::run(command),
    }
}

/// `brokkr init`: write the `.brokkr/` folder at the repository root
/// `dir`, read for its own manifests so the implement and verify seats
/// are told commands that would actually run there (decision 0083 ruling
/// 5; the operator's ruling 2 of 2026-10-13: one path).
pub(crate) fn init(InitArgs { dir, cli }: InitArgs) -> Result<ExitCode> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let root = crate::folder::admit::root(&dir)?;
    let home = std::env::var_os("HOME").unwrap_or_default();
    let os = std::env::consts::OS;
    let scaffold = scaffold_with_host(&root, &path, os, &home, &cli)?;
    let folder = root.join(FOLDER);
    eprintln!(
        "initialized {} (digest {}), writing:",
        folder.display(),
        scaffold.digest
    );
    for written in &scaffold.written {
        eprintln!("  {}", written.display());
    }
    // Which agent CLI the seats are hired from, and which boundary
    // the realm declares — the two facts read off this machine. Then
    // what SI2 rules on the operator's MCP servers, in the words the
    // scaffold's README uses.
    for note in &scaffold.notes {
        eprintln!("{note}");
    }
    eprintln!("{}", init::AMBIENT_MCP);
    // Decision 0046: the scaffolded seats run under the realm's
    // boundary, and `namespace` — the default — is the one that
    // needs bubblewrap; a realm may declare `harness` instead, and
    // a scaffold that already did asks nothing of bubblewrap.
    if let (true, Err(reason)) = (scaffold.namespace, brokkr_hands::hands::bwrap_on(&path)) {
        let quoted: Vec<String> = scaffold.hands.iter().map(|s| format!("\"{s}\"")).collect();
        eprintln!(
            "warning: {reason}; the scaffolded seats [{}] declare hands and \
             run under the realm's boundary — `namespace`, \
             the default, needs bubblewrap on PATH, and a realm may declare \
             `harness` instead (decision 0046)",
            quoted.join(", ")
        );
    }
    // Discovery reads the folder from anywhere in the repository once it
    // is committed, and the ship gate closes out only on a clean tree.
    eprintln!("commit the folder: git add {FOLDER} && git commit");
    // A dsh scaffold ends with doctor's own key check (#717), each seat's
    // home modelled from the scaffold's compile, so the remedy is read
    // before a run parks on it.
    let adapters = folder.join(brokkr_runtime::bundle::DEFAULT_ADAPTERS_DIR);
    for line in crate::dsh_key::of_folder(&adapters, &root, Some(&scaffold.bundle)) {
        eprintln!("{}: {}", line.what(), line.detail());
    }
    Ok(Exit::Completed.into())
}

fn scaffold_with_host(
    root: &Path,
    path: &OsStr,
    os: &str,
    home: &OsStr,
    cli: &[init::Cli],
) -> Result<init::Scaffold> {
    let mut scaffold = init::init(root, path, os, Path::new(home), cli.iter().copied())?;
    let host_file = brokkr_runtime::admission::host_file(
        std::env::var_os("XDG_CONFIG_HOME"),
        Some(home.to_owned()),
    );
    let bundle = &scaffold.bundle;
    let notes = seeded(host_file, |file| host::seed(file, bundle));
    scaffold.notes.extend(notes);
    Ok(scaffold)
}

/// Ask E's host file, seeded after the folder is written. Seeding never
/// refuses `init`: a host file that cannot be placed or written is a note
/// saying why, beside the folder `init` already made (1193c's review,
/// finding 3).
fn seeded(
    file: Result<std::path::PathBuf, brokkr_runtime::admission::HostError>,
    seed: impl FnOnce(&Path) -> Result<Vec<String>>,
) -> Vec<String> {
    match file
        .map_err(anyhow::Error::from)
        .and_then(|file| seed(&file))
    {
        Ok(notes) => notes,
        Err(error) => vec![format!(
            "No host file was seeded: {error:#}. The .brokkr folder is written; \
             declare a host file by hand (contracts/host.v5.schema.json)."
        )],
    }
}

/// `brokkr doctor`: tools, drivers, the database and optionally a bundle.
pub(crate) fn doctor(
    DoctorArgs {
        bundle,
        realms,
        db,
        store,
        secrets_file,
    }: DoctorArgs,
) -> Result<ExitCode> {
    let cwd = std::env::current_dir().unwrap_or_default();
    let report = doctor::doctor(
        bundle.as_deref(),
        (db.as_deref(), store.as_deref()),
        &DoctorDefaults::of_in(
            cwd,
            secrets_file,
            brokkr_runtime::places::host_secrets_here(),
        )
        .with_personal(recipes::personal::placed()),
        realms.as_deref(),
    );
    println!("{}", report.render());
    Ok(if report.healthy {
        Exit::Completed.into()
    } else {
        Exit::Failed.into()
    })
}

/// `brokkr library compile`: validate a bundle and print its pinned manifest,
/// and decision 0050's sweep of its table on stderr.
pub(crate) fn compile(
    workspace: &Path,
    CompileArgs {
        bundle,
        crew,
        seat,
        model,
    }: CompileArgs,
) -> Result<ExitCode> {
    print_compiled_with_crew(workspace, (&bundle, None), crew.as_deref(), &seat, &model)
}

/// What `library compile` and `library recipes show` both print: the bundle at `leaf`'s
/// directory compiled on the one path a run starts on, in the workspace's
/// realm and across `leaf`'s project shelf, the one `--dir` selected, if
/// any ([`launch::compile_on`]), so the two cannot drift apart (#350,
/// #697). The workspace is the discovered folder's root, where there is
/// one.
fn print_compiled(workspace: &Path, leaf: (&Path, Option<&Path>)) -> Result<ExitCode> {
    print_compiled_with_crew(workspace, leaf, None, &[], &[])
}

fn print_compiled_with_crew(
    workspace: &Path,
    leaf: (&Path, Option<&Path>),
    crew: Option<&str>,
    seat: &[String],
    model: &[String],
) -> Result<ExitCode> {
    // An old layout is refused as every verb refuses it (ruling 4).
    let layout = Layout::discover(workspace)?;
    layout.refuse_old()?;
    let crew = super::delivery::parse_crew(&layout, crew, seat, model)?;
    let workspace = &layout.workspace();
    let world = World::discover(workspace, None)?;
    let bundle =
        launch::compile_on_with_crew(workspace, leaf, world.as_ref(), workspace, crew.as_ref())?;
    println!(
        "{}",
        serde_json::to_string_pretty(&compiled_view(&bundle, world.as_ref()))?
    );
    // The compiler refused a table past the budget (decision 0050, ruling
    // 4), so the sweep runs; what it can still show is a v1 table's
    // presence finding.
    eprint!(
        "{}",
        bundle.machine.audit_with(SWEEP_BUDGET, is_engine_owned)?
    );
    Ok(Exit::Completed.into())
}

/// `brokkr library recipes`: list, add or show a recipe.
pub(crate) fn recipes(workspace: &Path, command: RecipesCmd) -> Result<ExitCode> {
    let layout = Layout::discover(workspace)?;
    layout.refuse_old()?;
    let found = &layout.workspace();
    match command {
        RecipesCmd::List { dir } => {
            let (dir, shelf, on) = layout.listing(dir);
            recipes::personal::list(found, (&dir, on.as_deref()), shelf)?
        }
        RecipesCmd::Add {
            source,
            name,
            path,
            personal,
        } => add_recipe(&layout, (&source, &name, path.as_deref()), personal)?,
        RecipesCmd::Show { name, dir } => {
            let (project, shelf) = layout.selecting(dir);
            let recipe = BundleSource::Recipe {
                recipes_dir: recipes::personal::holding(Some(&name), project)?,
                name,
            };
            return print_compiled(workspace, (&recipe.resolve()?, shelf.as_deref()));
        }
        RecipesCmd::Usage {
            name,
            journal,
            json,
        } => recipes::verb::usage(workspace, name, journal, json)?,
    }
    Ok(Exit::Completed.into())
}

/// `brokkr library recipes add`: install `source` as `name`, from `path` inside a
/// clone, onto the repository's shelf, or onto the personal one.
fn add_recipe(
    layout: &Layout,
    (source, name, path): (&str, &str, Option<&str>),
    personal: bool,
) -> Result<()> {
    let (root, shelf) = layout.install_shelf();
    match personal {
        true => {
            let project = layout.recipes(None);
            recipes::personal::add(&root, &project, source, name, path)
        }
        false => recipes::add(&root, &shelf, Project, source, name, path),
    }
}

/// `brokkr library agents`: list the agent library or show one definition.
pub(crate) fn agents(workspace: &Path, command: AgentsCmd) -> Result<ExitCode> {
    // Semantic lint reads the OPERATOR's capability definitions
    // (decision 0065; design D2): beside the active map, else in
    // the workspace — wherever `--agents-dir` points the library. An old
    // layout is refused as every verb refuses it (decision 0083 ruling 4).
    let layout = Layout::discover(workspace)?;
    layout.refuse_old()?;
    let workspace = &layout.workspace();
    let world = World::discover(workspace, None)?;
    let operator_root = launch::capability_context(workspace, world.as_ref(), None, workspace).root;
    match command {
        AgentsCmd::List { agents_dir } => agents::list(&layout.agents(agents_dir), &operator_root)?,
        AgentsCmd::Show {
            name,
            agents_dir,
            adapters_dir,
        } => {
            let (agents, adapters) = (layout.agents(agents_dir), layout.adapters(adapters_dir));
            agents::show(&name, &agents, &adapters, &operator_root)?
        }
    }
    Ok(Exit::Completed.into())
}

/// `brokkr runs muninn`: read the fleet and record proposals, or list them.
pub(crate) fn muninn(workspace: &Path, command: MuninnCmd) -> Result<ExitCode> {
    match command {
        MuninnCmd::Run {
            realms,
            db,
            agents_dir,
            adapters_dir,
            record,
        } => {
            // `world_and_hearths`, not `hearths_of`: the raven reports
            // a moved crossing as a finding, so it reads the world
            // with `runs inspect` and keeps the resolved map beside the
            // journals it names (decision 0057).
            let escape = db.is_some();
            let (world, hearths) = world_and_hearths(workspace, realms, db)?;
            let layout = Layout::discover(workspace)?;
            muninn::run(
                &hearths,
                world.as_ref(),
                &layout.agents(agents_dir),
                &layout.adapters(adapters_dir),
                &record_of(&layout, escape, record)?,
                &now_rfc3339(),
            )
        }
        MuninnCmd::List { record, json } => {
            let layout = Layout::discover(workspace)?;
            layout.refuse_old()?;
            muninn::list(&record_of(&layout, false, record)?, json)?;
            Ok(Exit::Completed.into())
        }
    }
}

/// Muninn's record: the flag, else its place in the run-local state.
fn record_of(layout: &Layout, escape: bool, flag: Option<PathBuf>) -> Result<PathBuf> {
    let place = || layout.state_file(escape, muninn::RECORD);
    Ok(flag.map_or_else(place, Ok)?)
}

/// Resolve the secrets store for `brokkr system secrets` and
/// `brokkr system probe harness` (`probe::read_places`): `--host`, else
/// `--secrets-file`, else the one resolver over the workspace and host stores
/// (decision 0012 addendum, #1461 rulings A and B).
pub(super) fn resolve_secrets_target(
    layout: &Layout,
    host: bool,
    flag: Option<PathBuf>,
) -> Result<SecretsStore> {
    use brokkr_runtime::places::{
        host_secrets_here, resolve_secrets_store_here, SecretsStoreSource,
    };
    if host {
        return Ok(SecretsStore {
            path: host_secrets_here()?,
            source: SecretsStoreSource::Host,
        });
    }
    // `resolve_secrets_store` returns `Ok(Flag)` unconditionally when `flag` is
    // `Some` (proved by `resolve_secrets_store_here_with_flag_returns_flag_for_file_dir_and_dangling_link`);
    // one call avoids an unreachable `?` on a `Some`-only arm while leaving
    // `layout.state_file` untouched when `--secrets-file` is passed.
    let workspace = match flag {
        Some(_) => PathBuf::new(),
        None => layout.state_file(false, SECRETS)?,
    };
    Ok(resolve_secrets_store_here(flag, workspace)?)
}

/// Create any missing directories leading to the host secrets store with mode
/// `0700` without altering the permissions of any directory that already
/// exists (#1461 ruling A).
pub(super) fn ensure_host_dir(store: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let Some(parent) = store.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return Ok(());
    };
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)
}

/// `brokkr system secrets`: set, list or remove a name in the secrets store
/// (decision 0012 addendum, #1461).
pub(crate) fn secrets(workspace: &Path, command: SecretsCmd) -> Result<ExitCode> {
    let layout = Layout::discover(workspace)?;
    layout.refuse_old()?;
    let (host, secrets_file) = match &command {
        SecretsCmd::Set {
            host, secrets_file, ..
        }
        | SecretsCmd::List { host, secrets_file }
        | SecretsCmd::Remove {
            host, secrets_file, ..
        } => (*host, secrets_file.clone()),
    };
    let store = resolve_secrets_target(&layout, host, secrets_file)?;
    match command {
        SecretsCmd::Set { name, .. } => secrets_set(&store, &name, host),
        SecretsCmd::List { .. } => secrets_list(&store),
        SecretsCmd::Remove { name, .. } => secrets_remove(&store, &name),
    }?;
    Ok(Exit::Completed.into())
}

fn secrets_set(store: &SecretsStore, name: &str, host: bool) -> Result<()> {
    let value =
        std::io::read_to_string(std::io::stdin()).context("reading the secret value from stdin")?;
    // stdin values arrive newline-terminated; the value
    // itself must be single-line (validated in the store).
    let value = value.strip_suffix('\n').unwrap_or(&value);
    let value = value.strip_suffix('\r').unwrap_or(value);
    if host {
        ensure_host_dir(&store.path).with_context(|| {
            format!(
                "creating host secrets directory for {}",
                store.path.display()
            )
        })?;
    }
    let warning = brokkr_hands::secret::store_set(&store.path, name, value)
        .map_err(|e| anyhow::anyhow!(e))?;
    if let Some(warning) = warning {
        eprintln!("{warning}");
    }
    eprintln!("set {name} in {} ({})", store.path.display(), store.source);
    Ok(())
}

fn secrets_list(store: &SecretsStore) -> Result<()> {
    for name in brokkr_hands::secret::store_names(&store.path).map_err(anyhow::Error::msg)? {
        println!("{name}");
    }
    Ok(())
}

fn secrets_remove(store: &SecretsStore, name: &str) -> Result<()> {
    let removed =
        brokkr_hands::secret::store_remove(&store.path, name).map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        removed,
        "no secret named '{name}' in {}",
        store.path.display()
    );
    eprintln!(
        "removed {name} from {} ({})",
        store.path.display(),
        store.source
    );
    Ok(())
}

/// Why `brokkr driver` refused its own process arguments before starting any
/// built-in adapter (#1481). Held in one place so every refusal names what the
/// engine's reader saw and the one spelling it reads.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "refused driver '{requested}': {reading}; the engine reads a built-in driver only as <engine> driver <kind> [--] ..."
)]
pub(crate) struct DriverDispatchRefusal {
    requested: String,
    reading: DriverReading,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DriverReading {
    /// `Dispatch::of` returned `Raw` (or non-UTF-8 arguments behind `argv[0]`).
    Raw,
    /// `Dispatch::of` read a different driver token than the verb parsed
    /// (for example `brokkr driver -- <kind>`, where the engine reads `'--'`).
    OtherKind(String),
    /// `Dispatch::of` read the same kind, but the tail it computed differs
    /// from the payload the verb would hand the adapter (for example two
    /// leading `--` escapes on an adapter whose payload drops the second).
    TailMismatch {
        engine_tail: Vec<String>,
        driver_tail: Vec<String>,
    },
}

impl std::fmt::Display for DriverReading {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Raw => write!(f, "engine read no built-in driver (raw command)"),
            Self::OtherKind(kind) => write!(f, "engine read driver '{kind}'"),
            Self::TailMismatch {
                engine_tail,
                driver_tail,
            } => write!(
                f,
                "engine read tail [{}] while the driver would receive [{}]",
                format_tokens(engine_tail),
                format_tokens(driver_tail),
            ),
        }
    }
}

fn format_tokens(tokens: &[String]) -> String {
    tokens
        .iter()
        .map(|token| format!("'{token}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn argv_strings(argv: &[OsString]) -> Option<Vec<String>> {
    let (program, rest) = argv.split_first()?;
    let mut out = Vec::with_capacity(argv.len());
    out.push(program.to_string_lossy().into_owned());
    for token in rest {
        out.push(token.to_str()?.to_owned());
    }
    Some(out)
}

/// Admit `brokkr driver` only when the engine's own reader
/// ([`brokkr_runtime::argv::driver_dispatch`]) reads the process argv as a
/// built-in dispatch of the exact same `kind` and computes the exact same tail
/// the driver will receive (#1481).
pub(crate) fn resolve_driver(
    DriverArgs { kind, args }: DriverArgs,
    argv: &[OsString],
) -> Result<(brokkr_drivers::adapters::AdapterKind, Vec<String>)> {
    let raw = argv_strings(argv);
    let (dispatched, tail) = match raw
        .as_deref()
        .and_then(brokkr_runtime::argv::driver_dispatch)
    {
        Some((dispatched, tail)) if dispatched == kind => (dispatched, tail),
        Some((dispatched, _)) => {
            return Err(DriverDispatchRefusal {
                requested: kind,
                reading: DriverReading::OtherKind(dispatched.to_owned()),
            }
            .into());
        }
        None => {
            return Err(DriverDispatchRefusal {
                requested: kind,
                reading: DriverReading::Raw,
            }
            .into());
        }
    };
    use brokkr_drivers::adapters::AdapterKind;
    let adapter = AdapterKind::parse(dispatched).ok_or_else(|| {
        let known = AdapterKind::ALL
            .iter()
            .map(|kind| kind.command_name())
            .collect::<Vec<_>>();
        anyhow::anyhow!("unknown driver '{dispatched}'; known: {}", known.join(", "))
    })?;
    let extra = driver_payload(adapter, args);
    if extra.as_slice() != tail {
        return Err(DriverDispatchRefusal {
            requested: kind,
            reading: DriverReading::TailMismatch {
                engine_tail: tail.to_vec(),
                driver_tail: extra,
            },
        }
        .into());
    }
    Ok((adapter, extra))
}

/// Expand a non-bundle seat's composed command (e.g. `muninn`) and refuse if
/// composition or placeholder expansion changed its driver dispatch reading
/// from its adapter's declared `driver` (#1481).
pub(crate) fn expand_checked_command(
    adapters: &brokkr_runtime::Adapters,
    seat: &str,
    provider: &str,
    dir: &Path,
    composed: &[String],
) -> Result<Vec<String>> {
    let adapter = adapters.adapter(provider).ok_or_else(|| {
        anyhow::anyhow!("seat '{seat}': adapter '{provider}' not found in loaded adapters")
    })?;
    let expanded = brokkr_runtime::bundle::expand_command(
        &brokkr_runtime::argv::Executable::current(),
        dir,
        composed,
    );
    let declared = brokkr_runtime::argv::driver_dispatch(&adapter.driver).map(|(k, _)| k);
    let after = brokkr_runtime::argv::driver_dispatch(&expanded).map(|(k, _)| k);
    if declared != after {
        let reading = |kind: Option<&str>| match kind {
            Some(kind) => format!("driver '{kind}'"),
            None => "raw command".to_string(),
        };
        anyhow::bail!(
            "seat '{seat}': adapter '{provider}' declared driver reads as {}, but composed \
             command reads as {}; the driver kind must be declared in the adapter's driver array",
            reading(declared),
            reading(after),
        );
    }
    Ok(expanded)
}

/// `brokkr driver`: serve a built-in forge-driver/v1 adapter.
pub(crate) fn driver(args: DriverArgs, argv: &[OsString]) -> Result<ExitCode> {
    let (kind, extra) = resolve_driver(args, argv)?;
    if let Some(result) = brokkr_drivers::serve_grok_gate(kind, &extra) {
        result?;
        return Ok(Exit::Completed.into());
    }
    let services = brokkr_drivers::services::DriverServices {
        opencode: Some(std::rc::Rc::new(brokkr_provider_io::OpenCodeSqlite)),
        vibe: Some(std::rc::Rc::new(brokkr_provider_io::VibeOidc)),
    };
    brokkr_drivers::adapters::serve_with_services(kind, extra, confine, services)?;
    Ok(Exit::Completed.into())
}

/// What a driver sets on itself before it spawns a harness the engine brokers
/// MCP for (U9b1b's ruling F1): `no_new_privs`, which that harness and its
/// broker inherit, as MB3's observer requires of a managed writer. It runs on
/// this process's main thread, the one that spawns the harness and the one
/// `/proc/<pid>/status` reads.
#[cfg(target_os = "linux")]
fn confine() -> std::io::Result<()> {
    rustix::thread::set_no_new_privs(true).map_err(std::io::Error::from)
}

/// No server box stands off Linux, where the MCP fence stands, so a brokered
/// launch never reaches here; one that did refuses.
#[cfg(not(target_os = "linux"))]
fn confine() -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// `brokkr fake-driver`: the scripted driver the machine proof runs.
pub(crate) fn fake_driver(
    FakeDriverArgs {
        script,
        state,
        model,
        effort,
        mcp_config: _,
    }: FakeDriverArgs,
) -> Result<ExitCode> {
    brokkr_drivers::fake::run_fake_driver(&script, &state, model.as_deref(), effort.as_deref())?;
    Ok(Exit::Completed.into())
}

#[cfg(test)]
mod tests;

/// Every crossing the WORLD draws, per realm: what each realm publishes,
/// with the path it was read from and the digest of the bytes that were
/// there, and what each realm consumes, with the realm that publishes it
/// and the pin the map carries.
///
/// Printed beside the compiled bundle and never written INTO it. A
/// crossing is the realm's, exactly as the boundary is (decision 0046
/// ruling 1 prints one under each hands site and keeps it out of no
/// manifest it does not own; decision 0057 ruling 1), and what a run
/// STOOD ON is recorded at run start on the run manifest
/// (run-manifest/v10). Adding a `crossings` key to `bundle.manifest`
/// would move every affected bundle's `manifest_digest` for a fact no
/// bundle owns.
///
/// Omitted entirely when no realm draws one, so a world without
/// crossings prints exactly what it printed before this existed.
pub(crate) fn crossings_view(world: &World) -> Option<Value> {
    let mut realms = serde_json::Map::new();
    for realm in &world.map.realms {
        if realm.published().is_empty() && realm.consumed().is_empty() {
            continue;
        }
        let published = realm
            .published()
            .iter()
            .map(|crossing| {
                let mut row = json!({"name": crossing.name, "path": crossing.path});
                // Always resolved here: `compile` reads its world through
                // `World::discover`, which refuses a published file it
                // could not read before this view is built.
                if let Some(resolved) = world.crossing(&realm.name, &crossing.name) {
                    row["source"] = json!(resolved.source);
                    row["sha256"] = json!(resolved.sha256);
                }
                row
            })
            .collect::<Vec<_>>();
        let consumed = realm
            .consumed()
            .iter()
            .map(|crossing| {
                json!({
                    "name": crossing.name,
                    "realm": crossing.realm,
                    "sha256": crossing.sha256,
                })
            })
            .collect::<Vec<_>>();
        realms.insert(
            realm.name.clone(),
            json!({"publishes": published, "consumes": consumed}),
        );
    }
    (!realms.is_empty()).then_some(Value::Object(realms))
}

/// What a compiled bundle looks like to an operator. `brokkr library compile` and
/// `brokkr library recipes show` print this and nothing else, from here, so the
/// two surfaces can never drift. `composed_from` is omitted entirely
/// when nothing was composed, so a plain bundle's output is unchanged —
/// and so is `crossings`, which belongs to the world a verb discovered
/// and not to the bundle, which is why `recipes show` passes none.
fn compiled_view(bundle: &Bundle, world: Option<&World>) -> Value {
    let mut view = json!({
        "bundle": bundle.name,
        "digest": bundle.manifest_digest(),
        "phases": bundle.machine.phases,
        "seats": bundle.seats.keys().collect::<Vec<_>>(),
        "manifest": bundle.manifest,
    });
    if !bundle.chain.is_empty() {
        view["composed_from"] = Value::Array(
            bundle
                .chain
                .iter()
                .map(|ancestor| {
                    json!({
                        "recipe": ancestor.name,
                        "digest": ancestor.digest,
                        "dir": ancestor.dir.display().to_string(),
                    })
                })
                .collect(),
        );
    }
    // Each layer's origin, the chain a run's start records (#697 ruling 5).
    if let Some(layers) = bundle.layers() {
        view["layers"] = json!(layers);
    }
    if let Some(crossings) = world.and_then(crossings_view) {
        view["crossings"] = crossings;
    }
    if let Some(chain) = bundle.manifest.get("chain") {
        view["chain"] = chain.clone();
    }
    view
}
