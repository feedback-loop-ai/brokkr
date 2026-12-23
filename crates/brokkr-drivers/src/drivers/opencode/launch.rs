//! The owned configuration, catalog and exact launch of one opencode seat.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use brokkr_protocol::adapter_data::{
    AdapterKind, KEPT_SESSION_HOME, OPENCODE_ULTRA_BOXING, OPENCODE_ULTRA_ROUTE,
};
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
const ULTRA_FOUR_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh"];
const ULTRA_CARBON_EFFORTS: &[&str] = &["low", "medium", "high"];
const HELIUM_MODEL_ID: &str = "gemini-helium";
const MODEL_EFFORTS: &[(&str, &[&str])] = &[
    ("deepseek/deepseek-flash", STANDARD_EFFORTS),
    ("deepseek/deepseek-v4-pro", STANDARD_EFFORTS),
    ("alibaba-token-plan/qwen4-max", &["low", "high", "xhigh"]),
    ("alibaba-token-plan/glm-5.4", STANDARD_EFFORTS),
    ("google-ai-plan/gemini-4-neon", ULTRA_FOUR_EFFORTS),
    ("google-ai-plan/gemini-4-carbon", ULTRA_CARBON_EFFORTS),
    ("google-ai-plan/gemini-4-hydrogen", ULTRA_FOUR_EFFORTS),
    ("google-ai-plan/gemini-helium", ULTRA_FOUR_EFFORTS),
];

#[derive(Debug, Error)]
pub(crate) enum LaunchError {
    #[error("{OPENCODE_ULTRA_BOXING}")]
    UltraUnboxed,
    #[error(transparent)]
    UltraCredential(#[from] super::auth::StageError),
    #[error(transparent)]
    StageRoot(#[from] mcp::StageRootError),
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
    #[error("opencode model is outside the pinned catalog")]
    Model,
    #[error("opencode model '{model}' does not offer the requested effort")]
    Effort { model: String },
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
    #[serde(default)]
    api: Option<String>,
    #[serde(default)]
    env: Vec<String>,
}

#[derive(Debug)]
pub(crate) enum PinAuth {
    ApiKey { key: String, base_url: String },
    GoogleAiPlan,
}

#[derive(Debug)]
pub(crate) struct Pin {
    pub(crate) model: String,
    pub(crate) effort: String,
    pub(crate) provider: String,
    pub(crate) model_id: String,
    pub(crate) auth: PinAuth,
}

impl Pin {
    fn read(ctx: &LaunchContext<'_>) -> Result<Self, LaunchError> {
        let model = ctx.seat.model.as_deref().ok_or(LaunchError::MissingPin)?;
        let effort = ctx.seat.effort.as_deref().ok_or(LaunchError::MissingPin)?;
        Self::new(model, effort)
    }

    pub(crate) fn new(model: &str, effort: &str) -> Result<Self, LaunchError> {
        Self::new_in(model, effort, CATALOG)
    }

    fn new_in(model: &str, effort: &str, catalog: &[u8]) -> Result<Self, LaunchError> {
        let ((_, efforts), (provider, model_id)) = MODEL_EFFORTS
            .iter()
            .find(|(id, _)| *id == model)
            .zip(model.split_once('/'))
            .ok_or(LaunchError::Model)?;
        if !efforts.contains(&effort) {
            return Err(LaunchError::Effort {
                model: model.into(),
            });
        }
        let auth = if provider == OPENCODE_ULTRA_ROUTE {
            PinAuth::GoogleAiPlan
        } else {
            let mut catalog: HashMap<String, CatalogProvider> = serde_json::from_slice(catalog)?;
            let CatalogProvider { api, mut env } =
                catalog.remove(provider).ok_or(LaunchError::Model)?;
            let base_url = api.ok_or(LaunchError::Model)?;
            let key = env.pop().ok_or(LaunchError::Model)?;
            PinAuth::ApiKey { key, base_url }
        };
        Ok(Self {
            model: model.into(),
            effort: effort.into(),
            provider: provider.into(),
            model_id: model_id.into(),
            auth,
        })
    }

    pub(crate) fn is_ultra(&self) -> bool {
        matches!(self.auth, PinAuth::GoogleAiPlan)
    }

    pub(crate) fn key(&self) -> Option<&str> {
        match &self.auth {
            PinAuth::ApiKey { key, .. } => Some(key.as_str()),
            PinAuth::GoogleAiPlan => None,
        }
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
    #[serde(skip_serializing_if = "Option::is_none")]
    options: Option<ProviderOptions<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    models: Option<BTreeMap<&'static str, DeclaredModel>>,
}

#[derive(Serialize)]
struct ProviderOptions<'a> {
    #[serde(rename = "baseURL")]
    base_url: &'a str,
}

#[derive(Serialize)]
struct DeclaredModel {
    id: &'static str,
    name: &'static str,
    limit: ModelLimit,
    variants: BTreeMap<&'static str, ModelVariant>,
}

#[derive(Serialize)]
struct ModelLimit {
    context: u64,
    output: u64,
}

#[derive(Serialize)]
struct ModelVariant {
    #[serde(rename = "thinkingLevel")]
    thinking_level: &'static str,
}

fn helium_provider<'a>() -> Provider<'a> {
    let variants = ULTRA_FOUR_EFFORTS
        .iter()
        .map(|&level| {
            (
                level,
                ModelVariant {
                    thinking_level: level,
                },
            )
        })
        .collect();
    let model = DeclaredModel {
        id: HELIUM_MODEL_ID,
        name: "Gemini Helium",
        limit: ModelLimit {
            context: 1_000_000,
            output: 65_536,
        },
        variants,
    };
    Provider {
        options: None,
        models: Some(BTreeMap::from([(HELIUM_MODEL_ID, model)])),
    }
}

#[derive(Serialize)]
struct Config<'a> {
    enabled_providers: [&'a str; 1],
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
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
        let mut provider = BTreeMap::new();
        match &pin.auth {
            PinAuth::ApiKey { base_url, .. } => {
                provider.insert(
                    pin.provider.as_str(),
                    Provider {
                        options: Some(ProviderOptions { base_url }),
                        models: None,
                    },
                );
            }
            PinAuth::GoogleAiPlan if pin.model_id == HELIUM_MODEL_ID => {
                provider.insert(pin.provider.as_str(), helium_provider());
            }
            PinAuth::GoogleAiPlan => {}
        }
        Self {
            enabled_providers: [&pin.provider],
            provider,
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
    watched_secrets: Option<crate::drivers::secret_mask::AttemptSecrets>,
}

fn check_boxed_constraints(pin: &Pin, boxed: bool, has_session: bool) -> Result<(), LaunchError> {
    if pin.is_ultra() && !boxed {
        return Err(LaunchError::UltraUnboxed);
    }
    if boxed && has_session {
        return Err(LaunchError::BoxedResume);
    }
    Ok(())
}

fn stage_ultra_secrets(
    ctx: &LaunchContext<'_>,
    pin: &Pin,
    store: &Store,
    engine_path: &Path,
) -> Result<Option<crate::drivers::secret_mask::AttemptSecrets>, LaunchError> {
    if !pin.is_ultra() {
        return Ok(None);
    }
    let secrets = super::auth::stage(store, engine_path)?;
    ctx.secrets.watch_staged_database(
        store.database(),
        secrets,
        super::auth::read_refreshed_secrets,
    );
    Ok(Some(ctx.secrets.clone()))
}

impl Plan {
    pub(crate) fn build(ctx: &LaunchContext<'_>, managed: &Path) -> Result<Self, LaunchError> {
        check_managed(managed)?;
        let pin = Pin::read(ctx)?;
        let (hands, isolated) = planned_hands(ctx)?;
        let boxed = matches!(hands, Hands::Boxed(_));
        check_boxed_constraints(&pin, boxed, ctx.session.is_some())?;
        let (declared, durable) = declared_home(ctx, boxed)?;
        let standing = REJOIN.assess(ctx.input, declared, isolated, durable.as_ref())?;
        let qualify = standing.is_ok();
        let directory = working_directory(ctx.workdir).map_err(LaunchError::Stage)?;
        let engine = stage(ctx, pin.is_ultra())?;
        let StoreChoice {
            offered,
            store,
            decline,
        } = choose_store(ctx, &directory, engine.path(), durable.as_ref(), standing)?;
        let watched_secrets = stage_ultra_secrets(ctx, &pin, &store, engine.path())?;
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
            watched_secrets,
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

impl Drop for Plan {
    fn drop(&mut self) {
        if let Some(secrets) = &self.watched_secrets {
            secrets.unwatch_staged();
        }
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
        return Err(LaunchError::Options(options_diagnostic(
            &[composed.extra, composed.managed].concat(),
        )));
    }
    Ok(mcp::isolated(provider, edge, extra, ctx.session.is_some())?)
}

fn child_environment(
    fixed: BTreeMap<&str, OsString>,
    key: Option<&str>,
    read: impl Fn(&str) -> Option<OsString>,
) -> BTreeMap<String, OsString> {
    let extra = ["PATH", "LANG", "LC_ALL"]
        .into_iter()
        .chain(key)
        .filter_map(|name| read(name).map(|value| (name, value)));
    fixed
        .into_iter()
        .chain(extra)
        .map(|(name, value)| (name.into(), value))
        .collect()
}

/// Name the refused options without echoing any flag value: a duplicate
/// `--variant` (or any other unadmitted option) can carry a secret, and this
/// refusal runs before credential staging so no mask knows it.
fn options_diagnostic(extra: &[String]) -> String {
    let mut flags = Vec::new();
    let mut at = 0;
    while at < extra.len() {
        let token = &extra[at];
        if matches!(token.as_str(), "-m" | "--variant" | GRANTS_FLAG) {
            flags.push(token.as_str());
            at += 2;
            continue;
        }
        if let Some(flag) = option_flag(token) {
            flags.push(flag);
        }
        at += 1;
    }
    if flags.is_empty() {
        "unadmitted seat arguments".to_owned()
    } else {
        flags.join(" ")
    }
}

/// Name only the flag itself: a joined short option like `-mVALUE` carries
/// its value after the flag character, which must never enter a diagnostic.
fn option_flag(token: &str) -> Option<&str> {
    let rest = token.strip_prefix('-')?;
    if let Some(long) = rest.strip_prefix('-') {
        let flag = long.split_once('=').map_or(long, |(flag, _)| flag);
        return (!flag.is_empty()).then_some(&token[..2 + flag.len()]);
    }
    let short = rest.chars().next()?;
    Some(&token[..1 + short.len_utf8()])
}

fn bash_grants(extra: &[String]) -> Result<Vec<&str>, LaunchError> {
    let raw = match extra {
        [] => return Ok(Vec::new()),
        [flag, raw] if flag == GRANTS_FLAG => raw,
        _ => return Err(LaunchError::Options(options_diagnostic(extra))),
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

enum EngineRoot {
    Standard(tempfile::TempDir),
    Ultra(mcp::UltraStageDir),
}

impl EngineRoot {
    fn path(&self) -> &Path {
        match self {
            Self::Standard(dir) => dir.path(),
            Self::Ultra(dir) => dir.path(),
        }
    }
}

struct EngineHome {
    root: EngineRoot,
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

fn stage(ctx: &LaunchContext<'_>, ultra: bool) -> Result<EngineHome, LaunchError> {
    let root = if ultra {
        EngineRoot::Ultra(mcp::create_ultra_stage_dir(
            ctx.workdir,
            ctx.input,
            "brokkr-opencode-",
        )?)
    } else {
        let base = mcp::host_config_root(ctx.workdir, ctx.input).map_err(LaunchError::Stage)?;
        EngineRoot::Standard(
            mcp::private_config_dir(&base, "brokkr-opencode-").map_err(LaunchError::Stage)?,
        )
    };
    populate_engine_home(root).map_err(LaunchError::Stage)
}

fn populate_engine_home(root: EngineRoot) -> Result<EngineHome, std::io::Error> {
    use std::io::Write;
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
    Ok(child_environment(env, pin.key(), |name| {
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
