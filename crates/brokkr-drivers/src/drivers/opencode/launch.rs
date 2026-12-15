//! The owned configuration, catalog and exact launch of one opencode seat.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use brokkr_protocol::adapter_data::{AdapterKind, KEPT_SESSION_HOME};
use brokkr_protocol::DeclaredTranscriptKind;
use serde::{ser::SerializeMap, Deserialize, Serialize};
use thiserror::Error;

use crate::adapters::{self, mcp};
use crate::drivers::durable_home::DurableHome;
use crate::drivers::kept_rejoin::{Decline, Rule};
use crate::drivers::{ArgvBuilder, LaunchContext};
use crate::hands::SERVER_NAME;

use super::workspace_tool;

mod store;
pub(crate) use store::Store;

const VERSION: &str = "2.5.1";
pub(crate) const INVOCATION_FLAGS: [&str; 2] = ["--standalone", "--print-logs"];
pub(crate) const REJOIN: Rule = Rule::kept(
    AdapterKind::Opencode,
    DeclaredTranscriptKind::OpencodeSession,
    VERSION,
);

pub(crate) const GRANTS_FLAG: &str = "--brokkr-bash-globs";
const CATALOG: &[u8] = include_bytes!("catalog-pin.json");
const STANDARD_EFFORTS: &[&str] = &["low", "high", "max"];
const MODEL_EFFORTS: &[(&str, &[&str])] = &[
    ("deepseek/deepseek-flash", STANDARD_EFFORTS),
    ("deepseek/deepseek-v4-pro", STANDARD_EFFORTS),
    ("alibaba-token-plan/qwen4-max", &["low", "high", "xhigh"]),
    ("alibaba-token-plan/glm-5.4", STANDARD_EFFORTS),
];

#[derive(Debug, Error)]
pub(crate) enum LaunchError {
    #[error("opencode cannot rejoin with boxed hands")]
    BoxedResume,
    #[error("opencode cannot rejoin: the owned session store address differs")]
    Target,
    #[error("opencode could not open the kept session store: {0}")]
    KeptStore(#[source] std::io::Error),
    #[error("opencode could not place the durable store: {0}")]
    Protected(#[from] brokkr_hands::protected::Unprotected),
    #[error("opencode could not open the kept session home: {0}")]
    KeptSite(#[source] std::io::Error),
    #[error(transparent)]
    TranscriptKind(#[from] brokkr_protocol::InvalidDeclaredTranscriptKind),
    #[error(transparent)]
    RootKind(#[from] brokkr_protocol::InvalidDeclaredRootSessionKind),
    #[error("opencode needs an explicit -m provider/model and --variant effort")]
    MissingPin,
    #[error("opencode model '{0}' is outside the pinned catalog")]
    Model(String),
    #[error("opencode model '{model}' does not offer effort '{effort}'")]
    Effort { model: String, effort: String },
    #[error("opencode does not admit these seat arguments: {0}")]
    Options(String),
    #[error("opencode does not admit the bash grant '{0}'")]
    Grant(String),
    #[error("opencode refuses managed configuration at '{0}'")]
    Managed(PathBuf),
    #[error("opencode refuses background service state at '{0}'")]
    Service(PathBuf),
    #[error("could not check opencode configuration at '{0}': {1}")]
    ConfigCheck(PathBuf, std::io::Error),
    #[error("could not stage the opencode engine directory: {0}")]
    Stage(#[source] std::io::Error),
    #[error("could not read or write opencode configuration: {0}")]
    Config(#[from] serde_json::Error),
    #[error("{0}")]
    Composition(String),
    #[error("{}", .0.at_launch())]
    Isolation(#[from] mcp::McpRefusal),
}

#[derive(Deserialize)]
struct CatalogProvider {
    api: String,
    env: [String; 1],
}

#[derive(Debug)]
pub(crate) struct Pin {
    pub(crate) model: String,
    pub(crate) effort: String,
    pub(crate) provider: String,
    pub(crate) model_id: String,
    pub(crate) key: String,
    base_url: String,
}

impl Pin {
    fn read(ctx: &LaunchContext<'_>) -> Result<Self, LaunchError> {
        let model = ctx.seat.model.as_deref().ok_or(LaunchError::MissingPin)?;
        let effort = ctx.seat.effort.as_deref().ok_or(LaunchError::MissingPin)?;
        Self::new(model, effort)
    }

    pub(crate) fn new(model: &str, effort: &str) -> Result<Self, LaunchError> {
        let ((_, efforts), (provider, model_id)) = MODEL_EFFORTS
            .iter()
            .find(|(id, _)| *id == model)
            .zip(model.split_once('/'))
            .ok_or(LaunchError::Model(model.into()))?;
        if !efforts.contains(&effort) {
            return Err(LaunchError::Effort {
                model: model.into(),
                effort: effort.into(),
            });
        }
        let mut catalog: HashMap<String, CatalogProvider> = serde_json::from_slice(CATALOG)?;
        let CatalogProvider { api, env: [key] } = catalog
            .remove(provider)
            .ok_or(LaunchError::Model(model.into()))?;
        Ok(Self {
            model: model.into(),
            effort: effort.into(),
            provider: provider.into(),
            model_id: model_id.into(),
            key,
            base_url: api,
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Permission {
    Allow,
    Deny,
}

#[derive(Serialize)]
struct NativePermissions<'a> {
    #[serde(rename = "*")]
    other: Permission,
    read: BTreeMap<&'static str, Permission>,
    edit: Permission,
    write: Permission,
    glob: Permission,
    grep: Permission,
    skill: Permission,
    shell: ShellPermissions<'a>,
    execute: Permission,
    webfetch: Permission,
    websearch: Permission,
    question: Permission,
    external_directory: Permission,
    doom_loop: Permission,
}

/// OpenCode applies matching shell rules in serialization order (record item 30).
struct ShellPermissions<'a>(Vec<&'a str>);

impl Serialize for ShellPermissions<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use Permission::{Allow, Deny};
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("*", &Deny)?;
        for grant in &self.0 {
            map.serialize_entry(grant, &Allow)?;
        }
        // Item 34 measures shell parsing of chains and substitutions, while
        // `ls -1 > redir.txt` passed an `ls *` grant. Emit operator deny globs
        // after the grants as defence in depth (unmeasured against parsed redirections).
        for pattern in ["*;*", "*&*", "*|*", "*$(*", "*`*", "*>*", "*<*", "*\n*"] {
            map.serialize_entry(pattern, &Deny)?;
        }
        map.end()
    }
}

#[derive(Serialize)]
#[serde(untagged)]
enum Permissions<'a> {
    Native(NativePermissions<'a>),
    Boxed(BoxedPermissions),
}

#[derive(Serialize)]
struct BoxedPermissions {
    #[serde(rename = "*")]
    other: Permission,
    #[serde(flatten)]
    tools: BTreeMap<String, Permission>,
    execute: Permission,
    external_directory: Permission,
    doom_loop: Permission,
}

#[derive(Serialize)]
struct LocalServer {
    #[serde(rename = "type")]
    kind: Local,
    command: Vec<String>,
    enabled: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Local {
    Local,
}

enum Hands<'a> {
    Native(Vec<&'a str>),
    Boxed(Vec<String>),
}

#[derive(Serialize)]
struct Provider<'a> {
    options: ProviderOptions<'a>,
}

#[derive(Serialize)]
struct ProviderOptions<'a> {
    #[serde(rename = "baseURL")]
    base_url: &'a str,
}

#[derive(Serialize)]
struct Config<'a> {
    enabled_providers: [&'a str; 1],
    provider: BTreeMap<&'a str, Provider<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    instructions: Option<[&'a Path; 1]>,
    permission: Permissions<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mcp: Option<BTreeMap<&'static str, LocalServer>>,
    snapshot: bool,
}

impl<'a> Config<'a> {
    fn new(pin: &'a Pin, hands: Hands<'a>, instructions: Option<&'a Path>) -> Self {
        use Permission::{Allow, Deny};
        let (permission, mcp) = match hands {
            Hands::Native(grants) => (
                Permissions::Native(NativePermissions {
                    other: Deny,
                    read: BTreeMap::from([("*", Allow), ("*.env", Deny), ("*.env.*", Deny)]),
                    edit: Allow,
                    write: Allow,
                    glob: Allow,
                    grep: Allow,
                    skill: Allow,
                    shell: ShellPermissions(grants),
                    execute: Deny,
                    webfetch: Deny,
                    websearch: Deny,
                    question: Deny,
                    external_directory: Deny,
                    doom_loop: Deny,
                }),
                None,
            ),
            Hands::Boxed(command) => {
                let permission = Permissions::Boxed(BoxedPermissions {
                    other: Deny,
                    tools: BTreeMap::from([(workspace_tool(), Allow)]),
                    execute: Deny,
                    external_directory: Deny,
                    doom_loop: Deny,
                });
                let server = LocalServer {
                    kind: Local::Local,
                    command,
                    enabled: true,
                };
                (permission, Some(BTreeMap::from([(SERVER_NAME, server)])))
            }
        };
        Self {
            enabled_providers: [&pin.provider],
            provider: BTreeMap::from([(
                pin.provider.as_str(),
                Provider {
                    options: ProviderOptions {
                        base_url: &pin.base_url,
                    },
                },
            )]),
            instructions: instructions.map(|path| [path]),
            permission,
            mcp,
            snapshot: false,
        }
    }
}

pub(crate) struct Plan {
    pub(crate) store: Store,
    pub(crate) transcript: bool,
    pub(crate) qualify: bool,
    pub(crate) offered: Option<String>,
    pub(crate) decline: Option<Decline>,
    durable: Option<DurableHome>,
    engine: EngineHome,
    pub(crate) session: String,
    pub(crate) env: BTreeMap<String, OsString>,
    pub(crate) directory: PathBuf,
    pub(crate) managed: PathBuf,
    pub(crate) argv: Vec<String>,
    pub(crate) pin: Pin,
    pub(crate) boxed: bool,
}

impl Plan {
    pub(crate) fn build(ctx: &LaunchContext<'_>, managed: &Path) -> Result<Self, LaunchError> {
        check_managed(managed)?;
        let pin = Pin::read(ctx)?;
        let (hands, isolated) = planned_hands(ctx)?;
        let boxed = matches!(hands, Hands::Boxed(_));
        if boxed && ctx.session.is_some() {
            return Err(LaunchError::BoxedResume);
        }
        let (declared, durable) = declared_home(ctx, boxed)?;
        let standing = REJOIN.assess(ctx.input, declared, isolated, durable.as_ref())?;
        let qualify = standing.is_ok();
        let directory = working_directory(ctx.workdir).map_err(LaunchError::Stage)?;
        let engine = stage(ctx).map_err(LaunchError::Stage)?;
        let StoreChoice {
            offered,
            store,
            decline,
        } = choose_store(ctx, &directory, engine.path(), durable.as_ref(), standing)?;
        let mut env = configured_environment(engine.path(), &directory, &pin, hands, &store)?;
        if mcp::sealed_container(ctx.input).is_some() {
            let (key, value) = crate::hands::environment::seat_git_environment_for(&directory);
            env.insert(key.into(), value.into());
        }
        let session = offered.clone().unwrap_or_else(cold_session);
        let argv = argv(ctx.bin, &pin, &session);
        Ok(Self {
            store,
            transcript: declared && durable.is_some(),
            qualify,
            offered,
            decline,
            durable,
            engine,
            session,
            env,
            directory,
            managed: managed.into(),
            argv,
            pin,
            boxed,
        })
    }

    pub(crate) fn check_isolation(&self) -> Result<(), LaunchError> {
        check_managed(&self.managed)?;
        let state = self.engine.path().join("state/opencode/service.json");
        if present(&state)? {
            return Err(LaunchError::Service(state));
        }
        Ok(())
    }

    pub(crate) fn decline_rejoin(&mut self, bin: &str, reason: Decline) -> Result<(), LaunchError> {
        self.offered = None;
        self.decline = Some(reason);
        self.store = Store::cold(self.durable.as_ref(), self.engine.path())?;
        self.env
            .insert("OPENCODE_DB".into(), self.store.database().into());
        self.session = cold_session();
        self.argv = argv(bin, &self.pin, &self.session);
        Ok(())
    }
}

fn declared_home(
    ctx: &LaunchContext<'_>,
    boxed: bool,
) -> Result<(bool, Option<DurableHome>), LaunchError> {
    let declared = !boxed && DeclaredTranscriptKind::read_from(ctx.input)? == Some(REJOIN.kind);
    let home = ctx.input.get(KEPT_SESSION_HOME).filter(|_| declared);
    let durable = home
        .map(|home| {
            let path = home.as_str().ok_or(LaunchError::Target)?;
            DurableHome::open_for_launch(Path::new(path), LaunchError::Target)
        })
        .transpose()?;
    Ok((declared, durable))
}

struct StoreChoice {
    offered: Option<String>,
    store: Store,
    decline: Option<Decline>,
}

fn choose_store(
    ctx: &LaunchContext<'_>,
    directory: &Path,
    engine: &Path,
    durable: Option<&DurableHome>,
    standing: Result<&DurableHome, Decline>,
) -> Result<StoreChoice, LaunchError> {
    if let Some(home) = durable {
        home.check_site_for_launch(LaunchError::KeptSite)?;
    }
    let decline = match ctx.session {
        Some(id) => match rejoin(ctx, id, directory, standing) {
            Ok(store) => {
                return Ok(StoreChoice {
                    offered: Some(id.to_owned()),
                    store,
                    decline: None,
                })
            }
            Err(reason) => Some(reason),
        },
        None => None,
    };
    Ok(StoreChoice {
        offered: None,
        store: Store::cold(durable, engine)?,
        decline,
    })
}

fn rejoin(
    ctx: &LaunchContext<'_>,
    id: &str,
    directory: &Path,
    standing: Result<&DurableHome, Decline>,
) -> Result<Store, Decline> {
    let durable = REJOIN.offer(ctx.input, standing)?;
    let store = Store::rejoin(ctx, id, durable).map_err(Decline::instance_changed)?;
    let kept = adapters::opencode::kept_directory(&store, id).map_err(Decline::instance_changed)?;
    if kept != directory {
        return Err(Decline::Directory {
            kept,
            attempt: directory.into(),
        });
    }
    Ok(store)
}

fn cold_session() -> String {
    format!("ses_{}", uuid::Uuid::new_v4().simple())
}

fn argv(bin: &str, pin: &Pin, session: &str) -> Vec<String> {
    ArgvBuilder::new(bin)
        .arg("run")
        .args(INVOCATION_FLAGS)
        .args(["--format", "json", "--title", "Brokkr", "-m"])
        .arg(format!("{}#{}", pin.model, pin.effort))
        .args(["-s", session])
        .build()
}

fn planned_hands<'a>(ctx: &LaunchContext<'a>) -> Result<(Hands<'a>, bool), LaunchError> {
    let edge = mcp::Edge::new(ctx.input);
    let isolated = check_composition(ctx, &edge)?;
    let grants = bash_grants(&ctx.seat.passthrough)?;
    let hands = match mcp::boxed_hands("opencode", &edge, &isolated, ctx.workdir)? {
        Some((program, args)) => Hands::Boxed(ArgvBuilder::new(program).args(args).build()),
        None => Hands::Native(grants),
    };
    Ok((
        hands,
        isolated.resumes_sealed("opencode", REJOIN.standing.1),
    ))
}

fn check_composition(
    ctx: &LaunchContext<'_>,
    edge: &mcp::Edge<'_>,
) -> Result<mcp::Isolated, LaunchError> {
    let provider = "opencode";
    let extra = ctx.seat.raw();
    let composed =
        adapters::composed_launch(provider, extra, ctx.input).map_err(LaunchError::Composition)?;
    // Opaque composition keeps the verified authored and fragment argv
    // intact. opencode_composition_keeps_the_verified_argv binds that invariant.
    if !composed.managed.is_empty() {
        return Err(LaunchError::Options(
            [composed.extra, composed.managed].concat().join(" "),
        ));
    }
    Ok(mcp::isolated(provider, edge, extra, ctx.session.is_some())?)
}

fn child_environment(
    fixed: BTreeMap<&str, OsString>,
    key: &str,
    read: impl Fn(&str) -> Option<OsString>,
) -> BTreeMap<String, OsString> {
    let extra = ["PATH", "LANG", "LC_ALL", key]
        .into_iter()
        .filter_map(|name| read(name).map(|value| (name, value)));
    fixed
        .into_iter()
        .chain(extra)
        .map(|(name, value)| (name.into(), value))
        .collect()
}

fn bash_grants(extra: &[String]) -> Result<Vec<&str>, LaunchError> {
    let raw = match extra {
        [] => return Ok(Vec::new()),
        [flag, raw] if flag == GRANTS_FLAG => raw,
        _ => return Err(LaunchError::Options(extra.join(" "))),
    };
    raw.split(',')
        .map(|glob| {
            let prefix = glob.strip_suffix(" *").unwrap_or("");
            if prefix.is_empty()
                || !prefix.split(' ').all(|word| {
                    !word.is_empty()
                        && word
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                })
            {
                return Err(LaunchError::Grant(glob.into()));
            }
            Ok(glob)
        })
        .collect()
}

pub(super) fn managed_dir() -> &'static Path {
    #[cfg(target_os = "macos")]
    return Path::new("/Library/Application Support/opencode");
    #[cfg(target_os = "linux")]
    Path::new("/etc/opencode")
}

pub(crate) fn check_managed(directory: &Path) -> Result<(), LaunchError> {
    for name in ["opencode.json", "opencode.jsonc"] {
        let file = directory.join(name);
        if present(&file)? {
            return Err(LaunchError::Managed(file));
        }
    }
    Ok(())
}

fn present(path: &Path) -> Result<bool, LaunchError> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(LaunchError::ConfigCheck(path.into(), error)),
    }
}

fn working_directory(workdir: &str) -> std::io::Result<PathBuf> {
    if workdir.is_empty() {
        std::env::current_dir()
    } else {
        fs::canonicalize(workdir)
    }
}

struct EngineHome {
    root: tempfile::TempDir,
    config: fs::File,
}

impl EngineHome {
    fn path(&self) -> &Path {
        self.root.path()
    }
}

impl Drop for EngineHome {
    fn drop(&mut self) {
        // The temporary directory must be able to unlink service.json.
        let _ = self
            .config
            .set_permissions(fs::Permissions::from_mode(0o700));
    }
}

fn stage(ctx: &LaunchContext<'_>) -> Result<EngineHome, std::io::Error> {
    use std::io::Write;
    let root = mcp::host_config_root(ctx.workdir, ctx.input)?;
    let root = mcp::private_config_dir(&root, "brokkr-opencode-")?;
    for name in ["config/opencode", "data", "cache", "state", "tmp"] {
        fs::create_dir_all(root.path().join(name))?;
    }
    fs::write(root.path().join("catalog.json"), CATALOG)?;
    let config = root.path().join("config/opencode");
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(config.join("service.json"))?
        .write_all(br#"{"disabled":true}"#)?;
    let config = fs::File::open(config)?;
    config.set_permissions(fs::Permissions::from_mode(0o555))?;
    Ok(EngineHome { root, config })
}

fn configured_environment(
    engine: &Path,
    directory: &Path,
    pin: &Pin,
    hands: Hands<'_>,
    store: &Store,
) -> Result<BTreeMap<String, OsString>, LaunchError> {
    let instructions = directory.join("AGENTS.md");
    let config = Config::new(
        pin,
        hands,
        present(&instructions)?.then_some(instructions.as_path()),
    );
    let mut env = environment(engine, &config)?;
    env.insert("OPENCODE_DB", store.database().into());
    Ok(child_environment(env, &pin.key, |name| {
        std::env::var_os(name)
    }))
}

fn environment(
    root: &Path,
    config: &Config<'_>,
) -> Result<BTreeMap<&'static str, OsString>, serde_json::Error> {
    Ok(BTreeMap::from([
        ("HOME", root.as_os_str().into()),
        ("XDG_CONFIG_HOME", root.join("config").into()),
        ("XDG_DATA_HOME", root.join("data").into()),
        ("XDG_CACHE_HOME", root.join("cache").into()),
        ("XDG_STATE_HOME", root.join("state").into()),
        ("TMPDIR", root.join("tmp").into()),
        ("OPENCODE_MODELS_PATH", root.join("catalog.json").into()),
        ("OPENCODE_DISABLE_PROJECT_CONFIG", "1".into()),
        ("OPENCODE_DISABLE_CLAUDE_CODE", "1".into()),
        ("OPENCODE_DISABLE_AUTOUPDATE", "1".into()),
        ("OPENCODE_DISABLE_FREE_MODELS", "1".into()),
        ("OPENCODE_PTY_SOCKET_DIR", root.join("tmp").into()),
        ("OPENCODE_DISABLE_MODELS_FETCH", "1".into()),
        (
            "OPENCODE_CONFIG_CONTENT",
            serde_json::to_string(config)?.into(),
        ),
    ]))
}

#[cfg(test)]
pub(crate) mod tests;
