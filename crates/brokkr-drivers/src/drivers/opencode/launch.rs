//! The owned configuration, catalog and exact launch of one opencode seat.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use brokkr_protocol::adapter_data::{AdapterKind, KEPT_SESSION_HOME};
use brokkr_protocol::DeclaredTranscriptKind;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::adapters::{self, mcp};
use crate::drivers::{ArgvBuilder, LaunchContext};
use crate::hands::SERVER_NAME;

use super::workspace_tool;

mod store;
use store::DurableHome;
pub(crate) use store::Store;

const REJOIN_STANDING: ((&str, &str), &str) = {
    let Some(standing) = AdapterKind::Opencode.kept_rejoin_standing() else {
        panic!("missing opencode kept rejoin standing");
    };
    standing
};
const VERSION: &str = "1.19.6";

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
    #[error("could not check opencode configuration at '{0}': {1}")]
    ConfigCheck(PathBuf, std::io::Error),
    #[error("could not stage the opencode engine directory: {0}")]
    Stage(#[from] std::io::Error),
    #[error("could not read or write opencode configuration: {0}")]
    Config(#[from] serde_json::Error),
    #[error("{0}")]
    Composition(String),
    #[error("{}", .0.at_launch())]
    Isolation(#[from] mcp::McpRefusal),
}

/// A rejected offer, with the existing seat-record refusal token and its
/// diagnostic. A cold launch still has to pass all ordinary launch checks.
#[derive(Debug, Error)]
pub(crate) enum Decline {
    #[error("{}", self.token())]
    Unsupported,
    #[error("{}", self.token())]
    Restrictions,
    #[error("{}", self.token())]
    Version,
    #[error("{}", self.token())]
    Gate(&'static str),
    #[error("{token}: {0}", token = self.token())]
    Target(#[from] LaunchError),
    #[error("{}: kept directory '{}' differs from attempt working directory '{}'", self.token(), .kept.display(), .attempt.display())]
    Directory { kept: PathBuf, attempt: PathBuf },
    #[error("{token}: {0}", token = self.token())]
    Export(#[source] crate::adapters::opencode::TurnError),
}

impl Decline {
    pub(crate) fn token(&self) -> &'static str {
        match self {
            Self::Unsupported => "unsupported-resume",
            Self::Restrictions => "restrictions-unavailable",
            Self::Version => "unverified-harness",
            Self::Gate(token) => token,
            Self::Target(_) | Self::Directory { .. } | Self::Export(_) => "instance-changed",
        }
    }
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
    bash: BTreeMap<&'a str, Permission>,
    external_directory: Permission,
    doom_loop: Permission,
    read: BTreeMap<&'static str, Permission>,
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
    tools: BTreeMap<String, bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mcp: Option<BTreeMap<&'static str, LocalServer>>,
    snapshot: bool,
}

impl<'a> Config<'a> {
    fn new(pin: &'a Pin, hands: Hands<'a>, instructions: Option<&'a Path>) -> Self {
        use Permission::{Allow, Deny};
        let (permission, tools, mcp) = match hands {
            Hands::Native(grants) => {
                let mut bash = BTreeMap::from([("*", Deny)]);
                bash.extend(grants.into_iter().map(|glob| (glob, Allow)));
                let permission = Permissions::Native(NativePermissions {
                    other: Allow,
                    bash,
                    external_directory: Deny,
                    doom_loop: Deny,
                    read: BTreeMap::from([("*", Allow), ("*.env", Deny), ("*.env.*", Deny)]),
                });
                (
                    permission,
                    BTreeMap::from([("webfetch".into(), false)]),
                    None,
                )
            }
            Hands::Boxed(command) => {
                let permission = Permissions::Boxed(BoxedPermissions {
                    other: Deny,
                    tools: BTreeMap::from([(workspace_tool(), Allow)]),
                    external_directory: Deny,
                    doom_loop: Deny,
                });
                let tools =
                    BTreeMap::from([("*".into(), false), (format!("{SERVER_NAME}_*"), true)]);
                let server = LocalServer {
                    kind: Local::Local,
                    command,
                    enabled: true,
                };
                (
                    permission,
                    tools,
                    Some(BTreeMap::from([(SERVER_NAME, server)])),
                )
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
            tools,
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
    engine: tempfile::TempDir,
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
        let standing = resume_qualified(ctx, declared, isolated)?;
        let directory = working_directory(ctx.workdir)?;
        let engine = stage(ctx)?;
        let StoreChoice {
            offered,
            store,
            decline,
        } = choose_store(ctx, &directory, engine.path(), durable.as_ref(), &standing)?;
        let env = configured_environment(engine.path(), &directory, &pin, hands, &store)?;
        let argv = argv(ctx.bin, &pin, &directory, offered.as_deref(), boxed)?;
        Ok(Self {
            store,
            transcript: declared && durable.is_some(),
            qualify: standing.is_ok() && durable.is_some(),
            offered,
            decline,
            durable,
            engine,
            env,
            directory,
            managed: managed.into(),
            argv,
            pin,
            boxed,
        })
    }

    pub(crate) fn decline_rejoin(&mut self, bin: &str, reason: Decline) -> Result<(), LaunchError> {
        self.store = Store::cold(self.durable.as_ref(), self.engine.path())?;
        self.env
            .insert("OPENCODE_DB".into(), self.store.database().into());
        self.argv = argv(bin, &self.pin, &self.directory, None, false)?;
        self.offered = None;
        self.decline = Some(reason);
        Ok(())
    }
}

fn declared_home(
    ctx: &LaunchContext<'_>,
    boxed: bool,
) -> Result<(bool, Option<DurableHome>), LaunchError> {
    let declared = !boxed
        && DeclaredTranscriptKind::read_from(ctx.input)?
            == Some(DeclaredTranscriptKind::OpencodeSession);
    let home = ctx.input.get(KEPT_SESSION_HOME).filter(|_| declared);
    let durable = home
        .map(|home| {
            let path = home.as_str().ok_or(LaunchError::Target)?;
            DurableHome::open(Path::new(path))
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
    standing: &Result<(), Decline>,
) -> Result<StoreChoice, LaunchError> {
    let decline = match ctx.session {
        Some(id) => match rejoin(ctx, id, directory, durable, standing) {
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

fn resume_qualified(
    ctx: &LaunchContext<'_>,
    transcript: bool,
    isolated: bool,
) -> Result<Result<(), Decline>, LaunchError> {
    use adapters::resume_gate::{resume_gate, standing_markers, ResumeGate};
    let (standing, shape) = REJOIN_STANDING;
    let declared = DeclaredTranscriptKind::read_root_session_from(ctx.input)?
        == Some(DeclaredTranscriptKind::OpencodeSession);
    let assessment = if !transcript || !declared {
        Err(Decline::Unsupported)
    } else if !isolated || standing_markers(ctx.input) != Some(standing) {
        Err(Decline::Restrictions)
    } else {
        match resume_gate(ctx.input, shape) {
            ResumeGate::Enabled { applies_to } if applies_to == VERSION => Ok(()),
            ResumeGate::Enabled { .. } => Err(Decline::Version),
            ResumeGate::Disabled(token) => Err(Decline::Gate(token)),
        }
    };
    Ok(assessment)
}

fn rejoin(
    ctx: &LaunchContext<'_>,
    id: &str,
    directory: &Path,
    durable: Option<&DurableHome>,
    standing: &Result<(), Decline>,
) -> Result<Store, Decline> {
    if let Err(decline) = standing {
        return Err(Decline::Gate(decline.token()));
    }
    let version = ctx
        .input
        .pointer("/resume_context/originating_harness_version");
    if version.and_then(serde_json::Value::as_str) != Some(VERSION) {
        return Err(Decline::Version);
    }
    let store = Store::rejoin(ctx, id, durable.ok_or(LaunchError::Target)?)?;
    let kept = adapters::opencode::kept_directory(&store, id)?;
    if kept != directory {
        return Err(Decline::Directory {
            kept,
            attempt: directory.into(),
        });
    }
    Ok(store)
}

fn argv(
    bin: &str,
    pin: &Pin,
    directory: &Path,
    offered: Option<&str>,
    boxed: bool,
) -> Result<Vec<String>, LaunchError> {
    let mut argv = ArgvBuilder::new(bin)
        .args(["run", "--pure"])
        .args(boxed.then_some("--print-logs"))
        .args([
            "--format",
            "json",
            "--title",
            "Brokkr",
            "-m",
            &pin.model,
            "--variant",
            &pin.effort,
        ]);
    if let Some(id) = offered {
        let directory = directory.to_str().ok_or(LaunchError::Target)?;
        argv = argv.args(["-s", id, "--dir", directory]);
    }
    Ok(argv.build())
}

pub(crate) fn measured_version() -> &'static str {
    VERSION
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
        isolated.resumes_sealed("opencode", REJOIN_STANDING.1),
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

fn stage(ctx: &LaunchContext<'_>) -> Result<tempfile::TempDir, std::io::Error> {
    let root = mcp::host_config_root(ctx.workdir, ctx.input)?;
    let engine = mcp::private_config_dir(&root, "brokkr-opencode-")?;
    for name in ["config/opencode", "data", "cache", "state", "tmp"] {
        fs::create_dir_all(engine.path().join(name))?;
    }
    let config_mode = fs::Permissions::from_mode(0o555);
    fs::set_permissions(engine.path().join("config/opencode"), config_mode)?;
    fs::write(engine.path().join("catalog.json"), CATALOG)?;
    Ok(engine)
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
        ("OPENCODE_PURE", "1".into()),
        ("OPENCODE_DISABLE_PROJECT_CONFIG", "1".into()),
        ("OPENCODE_DISABLE_CLAUDE_CODE", "1".into()),
        ("OPENCODE_DISABLE_EXTERNAL_SKILLS", "1".into()),
        ("OPENCODE_DISABLE_AUTOUPDATE", "1".into()),
        ("OPENCODE_DISABLE_MODELS_FETCH", "1".into()),
        (
            "OPENCODE_CONFIG_CONTENT",
            serde_json::to_string(config)?.into(),
        ),
    ]))
}

#[cfg(test)]
pub(crate) mod tests;
