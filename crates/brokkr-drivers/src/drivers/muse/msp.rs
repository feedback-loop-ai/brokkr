//! Decision 0173. One untrusted MSP connection per boxed visit.
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::fd::BorrowedFd;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::{
    keep::Prepared,
    launch::Pin,
    proof::{Receipt, Visit},
    same_model, wire, Error,
};
use crate::{drivers::ArgvBuilder, secret::BoundSecret};

mod events;
pub(super) mod stdio;
#[cfg(test)]
pub(super) mod tests;
pub(super) use events::Turn;
use stdio::Pipes;

pub(super) const ENGINE: &str = "engine";
pub(super) fn engine_tool(name: &str) -> bool {
    name.strip_prefix(&format!("mcp__{ENGINE}__"))
        .is_some_and(|suffix| !suffix.is_empty())
}
const CAPABILITY: &str = "sessionMcp";

pub(super) fn require(ok: bool, error: Error) -> Result<(), Error> {
    ok.then_some(()).ok_or(error)
}

#[derive(Debug, Serialize)]
pub(super) struct Server {
    transport: &'static str,
    command: String,
    args: Vec<String>,
    env: BTreeMap<String, String>,
    mode: &'static str,
    #[serde(skip)]
    prompt: String,
}

impl Server {
    pub(super) fn new(command: String, args: Vec<String>, prompt: &str) -> Self {
        Self {
            transport: "stdio",
            command,
            args,
            env: BTreeMap::new(),
            mode: "required",
            prompt: prompt.into(),
        }
    }
}

pub(super) fn launch(bin: &str, pin: &Pin, env: &mut BTreeMap<String, OsString>) -> Vec<String> {
    for (name, value) in [
        ("MUSE_EXPERIMENTAL_SESSION_MCP_ADMISSION", "1"),
        ("MUSE_DISABLE_APPROVAL_JUDGE", "1"),
        ("MUSE_TELEMETRY", "0"),
    ] {
        env.insert(name.into(), value.into());
    }
    ArgvBuilder::new(bin)
        .args([
            "serve",
            "--provider",
            "meta",
            super::MODEL_FLAG,
            &pin.model,
            "--preset",
            "empty",
            "--disable-sandbox",
            "--contributor-mode",
            "off",
            "-c",
            "telemetry.enabled=false",
            "-c",
            "approval_judge=false",
        ])
        .build()
}

// RFC 9562 §5.7. Preserve the random UUID's variant and 74 random bits.
pub(super) fn command_id() -> Uuid {
    let mut bytes = Uuid::new_v4().into_bytes();
    let millis = UNIX_EPOCH.elapsed().unwrap_or_default().as_millis();
    bytes[..6].copy_from_slice(&millis.to_be_bytes()[10..]);
    bytes[6] = 0x70 | (bytes[6] & 15);
    Uuid::from_bytes(bytes)
}

#[derive(Deserialize)]
enum Version {
    #[serde(rename = "2.0")]
    V2,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply<T> {
    #[serde(rename = "jsonrpc")]
    _version: Version,
    id: u8,
    result: T,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Initialized {
    experimental_api: bool,
    #[serde(default)]
    granted_capabilities: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Opened {
    #[serde(default)]
    admitted_session_mcp_servers: Vec<String>,
    #[serde(default)]
    applied_built_in_tools: Vec<String>,
    session: Session,
    last_turn: Option<LastTurn>,
    history: Option<events::History>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct LastTurn {
    terminal: String,
    turn_id: String,
}

impl Opened {
    fn continuity(&self, prior: Option<&Receipt>) -> Result<(), Error> {
        match (prior, &self.last_turn, &self.history) {
            (None, None, None) => Ok(()),
            (Some(old), Some(last), Some(history)) => {
                let visit = old.boxed.as_ref().ok_or(Error::Continuity)?;
                require(
                    last.terminal == "completed" && last.turn_id == visit.turn_id,
                    Error::Continuity,
                )?;
                history.verify(visit, old.turns)
            }
            _ => Err(Error::Continuity),
        }
    }
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct Session {
    #[serde(deserialize_with = "wire::uuid")]
    session_id: Uuid,
    kind: String,
    workspace_root: PathBuf,
    approval_mode: Approval,
    provider_id: String,
    model_id: String,
    turn_count: u64,
}

#[derive(Deserialize, PartialEq, Eq)]
struct Approval {
    mode: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Setup {
    #[serde(rename = "jsonrpc")]
    _version: Version,
    #[serde(rename = "emittedAtMs")]
    _timestamp: Option<u64>,
    method: SetupMethod,
    params: SetupParams,
}

#[derive(Deserialize)]
enum SetupMethod {
    #[serde(rename = "session/started")]
    Started,
    #[serde(rename = "session/approvalModeChanged")]
    Approval,
    #[serde(rename = "session/branchChanged")]
    Branch,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SetupParams {
    session: Option<Session>,
    session_id: Option<String>,
    mode: Option<String>,
    workspace_root: Option<PathBuf>,
    #[serde(rename = "sourceRange")]
    _range: Option<serde::de::IgnoredAny>,
    #[serde(rename = "viewCursor")]
    _cursor: Option<String>,
    #[serde(rename = "clientName")]
    _client: Option<String>,
    #[serde(rename = "commandId")]
    _command: Option<String>,
    #[serde(rename = "branch")]
    _branch: Option<String>,
    #[serde(rename = "vcs")]
    _vcs: Option<String>,
    #[serde(rename = "source")]
    _source: Option<String>,
}

impl Setup {
    fn verify(&self, session: &Session) -> Result<(), Error> {
        let p = &self.params;
        let sid = session.session_id.to_string();
        let valid = match self.method {
            SetupMethod::Started => p.session.is_some(),
            SetupMethod::Approval => p.mode.is_some() && p.session_id.is_some(),
            SetupMethod::Branch => p.workspace_root.is_some() && p.session_id.is_some(),
        };
        require(
            valid
                && p.session.as_ref().is_none_or(|s| s == session)
                && p.session_id.as_ref().is_none_or(|s| s == &sid)
                && p.workspace_root
                    .as_ref()
                    .is_none_or(|root| root == &session.workspace_root)
                && p.mode
                    .as_ref()
                    .is_none_or(|mode| mode == &session.approval_mode.mode),
            Error::Session,
        )
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Open<'a> {
    command_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_id: Option<String>,
    workspace_root: &'a std::path::Path,
    #[serde(skip_serializing_if = "Option::is_none")]
    approval_mode: Option<&'static str>,
    model_id: &'a str,
    config: Config<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Config<'a> {
    admit_session_mcp_servers: bool,
    mcp_servers: BTreeMap<&'static str, &'a Server>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Accepted {
    command_id: String,
    turn_id: String,
    status: String,
    disposition: String,
    started_new_turn: bool,
}

impl Pipes {
    fn request<T: DeserializeOwned>(
        &mut self,
        id: u8,
        method: &str,
        params: impl Serialize,
        mut setup: impl FnMut(Setup) -> Result<(), Error>,
    ) -> Result<T, Error> {
        self.write(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        loop {
            let frame = wire::checked_json(&self.line()?, wire::JsonSource::Stream)?;
            if frame.get("method").is_some() {
                setup(Setup::deserialize(&frame).map_err(|_| Error::Msp)?)?;
                continue;
            }
            let reply = Reply::<T>::deserialize(&frame).map_err(|_| Error::Msp)?;
            require(reply.id == id, Error::Msp)?;
            return Ok(reply.result);
        }
    }

    fn initialize(&mut self) -> Result<(), Error> {
        let reply: Initialized = self.request(1, "initialize", json!({
            "clientInfo":{"name":"brokkr","version":env!("CARGO_PKG_VERSION")},
            "capabilities":{"experimentalApi":true,"requestedCapabilities":[CAPABILITY],"userInputDialogs":false}
        }), |_| Err(Error::Msp))?;
        require(
            reply.experimental_api
                && reply
                    .granted_capabilities
                    .iter()
                    .any(|name| name == CAPABILITY),
            Error::Admission,
        )?;
        self.write(json!({"jsonrpc":"2.0","method":"initialized","params":{}}))
    }

    fn open(&mut self, prepared: &Prepared<'_>, server: &Server) -> Result<Session, Error> {
        let plan = prepared.plan;
        let prior = prepared.prior();
        let method = if prior.is_some() {
            "session/resume"
        } else {
            "session/start"
        };
        // SessionResumeParams restores approvalMode from history.
        let mut notices = Vec::new();
        let reply: Opened = self.request(
            2,
            method,
            Open {
                command_id: command_id().to_string(),
                session_id: prepared.stored_id().map(|id| id.to_string()),
                workspace_root: &plan.workdir,
                approval_mode: prior.is_none().then_some("allowAll"),
                model_id: &plan.pin.model,
                config: Config {
                    admit_session_mcp_servers: true,
                    mcp_servers: BTreeMap::from([(ENGINE, server)]),
                },
            },
            |notice| {
                notices.push(notice);
                Ok(())
            },
        )?;
        require(
            reply.admitted_session_mcp_servers == [ENGINE],
            Error::Admission,
        )?;
        require(reply.applied_built_in_tools.is_empty(), Error::Admission)?;
        reply.continuity(prior)?;
        let session = reply.session;
        prepared.check_session(session.session_id)?;
        same_model(&plan.pin.model, &session.model_id)?;
        require(
            (
                session.kind.as_str(),
                session.provider_id.as_str(),
                session.approval_mode.mode.as_str(),
            ) == ("root", "meta", "allowAll")
                && session.workspace_root == plan.workdir
                && session.turn_count == prior.map_or(0, |receipt| receipt.turns),
            Error::Session,
        )?;
        for notice in notices {
            notice.verify(&session)?;
        }
        Ok(session)
    }

    fn start(&mut self, session: Session, pin: &Pin, prompt: &str) -> Result<Turn, Error> {
        let id = command_id().to_string();
        let accepted: Accepted = self.request(
            3,
            "turn/start",
            json!({
                "commandId":id,"sessionId":session.session_id.to_string(),"reasoningEffort":pin.effort,
                "input":[{"type":"text","text":prompt}]
            }),
            |notice| notice.verify(&session),
        )?;
        require(
            (&accepted.command_id, &accepted.turn_id) == (&id, &id)
                && accepted.started_new_turn
                && (accepted.status.as_str(), accepted.disposition.as_str())
                    == ("accepted", "started"),
            Error::Msp,
        )?;
        Turn::read(|| self.line(), session.session_id, id, &pin.model)
    }
}

pub(super) fn exchange(
    prepared: &Prepared<'_>,
    server: &Server,
    bindings: &[BoundSecret],
    login: BorrowedFd<'_>,
) -> Result<Turn, Error> {
    stdio::run(
        prepared,
        &prepared.argv,
        bindings,
        login,
        stdio::Shutdown::Serve,
        |pipes| {
            pipes.initialize()?;
            let session = pipes.open(prepared, server)?;
            pipes.start(session, &prepared.plan.pin, &server.prompt)
        },
    )
}
