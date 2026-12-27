//! The adapter declarations `brokkr init` writes under the scaffold's
//! `adapters/`: one per agent CLI a seat is hired from, then exec's.
//!
//! Each model declaration carries its shipped adapter's MCP facts as U0
//! and U0b measured them (decision 0065 slice two, SI1 and SI2; U1d3): the
//! carriage verdict and every recorded shape the generated declaration can
//! admit. A shape is admitted only under hands and a resume shape the
//! declaration itself declares, so the scaffold's claude, which declares no
//! hands, carries Claude's cold and replacement shapes without hands and
//! not its boxed ones, and the scaffold's codex, which declares no
//! `resume`, carries Codex's cold and replacement shapes, boxed and
//! harness, and not its resumed one. Generation grants nothing and qualifies
//! nothing: the facts are copies, and `init_doctor` and `init_stacks` hold
//! each one equal to `adapters/*.json`. Exec serves no model, so it carries
//! the shipped declaration that it has no model MCP surface, never a
//! strictness of its own.

use std::collections::BTreeMap;

use brokkr_protocol::adapter_data::AdapterKind;
use brokkr_protocol::native_controls::Overlay;
use serde_json::{json, Map, Value};

use super::{Cli, Grants};

/// How a scaffolded adapter declaration is materialized from its base JSON
/// template.
#[derive(Clone, Copy)]
enum Materialize {
    /// Written verbatim from the raw JSON template (`codex`).
    Static,
    /// Splices the scaffold's work-seat tool grants into
    /// `tool_permissions.names` and the measured native capability inventory
    /// into `native_capabilities` (`claude`).
    WithGrants,
    /// Splices the typed overlay `native_capabilities` into the parsed JSON
    /// template (`dsh`).
    WithDshNativeCapabilities,
}

/// One scaffoldable harness's descriptor in `brokkr init`, aligned with
/// [`AdapterKind`] (decision 0133 ruling 6). Every per-CLI fact `init` asks
/// of a scaffoldable harness lives in [`DESCRIPTORS`] once instead of
/// parallel per-CLI branches.
pub(super) struct ScaffoldDescriptor {
    pub(super) cli: Cli,
    pub(super) kind: AdapterKind,
    /// Whether the scaffolded adapter exposes per-tool allow lists
    /// (`tools.allow`).
    pub(super) tool_permissions: bool,
    /// Whether the scaffolded adapter carries harness-owned workspace hands
    /// under `Boundary::Harness`.
    pub(super) harness_hands: bool,
    /// Whether the scaffolded adapter is trusted to hold the starter's review
    /// gate.
    pub(super) can_hold_gate: bool,
    template: &'static str,
    materialize: Materialize,
}

/// The scaffoldable agent CLIs in `brokkr init`'s preference order (when more
/// than one is on PATH and `--cli` names none).
pub(super) const DESCRIPTORS: [ScaffoldDescriptor; 3] = [
    ScaffoldDescriptor {
        cli: Cli::Claude,
        kind: AdapterKind::Claude,
        tool_permissions: true,
        harness_hands: false,
        can_hold_gate: true,
        template: CLAUDE,
        materialize: Materialize::WithGrants,
    },
    ScaffoldDescriptor {
        cli: Cli::Codex,
        kind: AdapterKind::Codex,
        tool_permissions: false,
        harness_hands: true,
        can_hold_gate: true,
        template: CODEX,
        materialize: Materialize::Static,
    },
    ScaffoldDescriptor {
        cli: Cli::Dsh,
        kind: AdapterKind::Dsh,
        tool_permissions: false,
        harness_hands: false,
        can_hold_gate: false,
        template: DSH,
        materialize: Materialize::WithDshNativeCapabilities,
    },
];

/// Look up the scaffold descriptor for `cli` in [`DESCRIPTORS`].
pub(super) fn descriptor(cli: Cli) -> &'static ScaffoldDescriptor {
    DESCRIPTORS
        .iter()
        .find(|entry| entry.cli == cli)
        .expect("every init Cli variant has a scaffold descriptor")
}

/// Whether any CLI in `clis` has a scaffolded adapter exposing per-tool
/// allow lists (`tools.allow`).
pub(super) fn any_tool_permissions(clis: &[Cli]) -> bool {
    clis.iter().any(|&cli| descriptor(cli).tool_permissions)
}

/// The default agent CLI when PATH holds none and `--cli` names none (the
/// first preferred entry in [`DESCRIPTORS`]).
pub(super) fn default_cli() -> Cli {
    DESCRIPTORS[0].cli
}

/// The fallback agent CLI that holds the starter's review gate when the
/// chosen CLI's scaffolded adapter cannot hold a gate.
pub(super) fn default_gate_cli() -> Cli {
    DESCRIPTORS
        .iter()
        .find(|entry| entry.can_hold_gate)
        .expect("at least one scaffold descriptor can hold the review gate")
        .cli
}

/// The declaration written for `cli`'s seats.
pub(super) fn declaration(cli: Cli, grants: &Grants) -> String {
    let entry = descriptor(cli);
    match entry.materialize {
        Materialize::Static => entry.template.to_string(),
        Materialize::WithGrants => claude_with_grants(entry.template, grants),
        Materialize::WithDshNativeCapabilities => dsh_with_native_capabilities(entry.template),
    }
}

/// The model ids this release's `init` writes for `provider`, alias to id,
/// read from the declaration it scaffolds, so the ids keep that one home
/// (#1204). `None` for a provider `init` never scaffolds. The grants shape
/// claude's tools and never its models, so the base set serves.
pub(crate) fn scaffold_models(provider: &str) -> Option<BTreeMap<String, String>> {
    let entry = DESCRIPTORS
        .iter()
        .find(|entry| entry.kind.command_name() == provider)?;
    let declared: Declared = serde_json::from_str(&declaration(entry.cli, &super::grants(None)))
        .expect("init's own declaration is JSON with a models map");
    Some(
        declared
            .models
            .into_iter()
            .map(|(alias, model)| (alias, model.into_id()))
            .collect(),
    )
}

/// The one field of a scaffolded declaration [`scaffold_models`] reads.
#[derive(serde::Deserialize)]
struct Declared {
    models: BTreeMap<String, ScaffoldModel>,
}

/// A model entry in a scaffolded declaration: bare concrete id or object
/// carrying `"id"` alongside metadata such as `"min_cli_version"`.
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum ScaffoldModel {
    Bare(String),
    Detailed { id: String },
}

impl ScaffoldModel {
    fn into_id(self) -> String {
        match self {
            Self::Bare(id) | Self::Detailed { id } => id,
        }
    }
}

/// The scaffold's exec adapter: the deterministic verify and ship offices.
pub(super) const EXEC: &str = r#"{
  "provider": "exec",
  "trust_tier": "untrusted",
  "egress": "contracted",
  "harness_auth": {
    "names": [],
    "measured": "brokkr driver exec runs the command its bundle names with the seat's bindings and contacts no provider; the only variable it reads is BROKKR_EXEC_NAME, its label (crates/brokkr-drivers/src/adapters.rs, the AdapterKind::Exec invocation arm), so it reads no authentication name"
  },
  "binary": "sh",
  "driver": ["{brokkr}", "driver", "exec", "--"],
  "models": {},
  "judges": [],
  "model_flag": "unsupported",
  "efforts": [],
  "effort_flag": "unsupported",
  "tool_permissions": "unsupported",
  "mcp": {
    "inapplicable": "exec runs the script its bundle names and serves no model, so it has no model MCP surface; this is neither a measured strictness nor a missing measurement (U0, exec: docs/evidence/adapters/slice-two-mcp-isolation.md)"
  },
  "hands": {"workspace": []}
}
"#;

/// Claude Code's native network tools, as `adapters/claude.json` declares
/// them (decision 0065 ruling 4): each switched ON by admitting it to the
/// seat's own tool lists and OFF by denying it by name. Live evidence on
/// Claude Code 2.1.336 (Linux) covers tool-catalog exclusion only; ON beside
/// hands and runtime tool-execution denial remain unmeasured live, and the
/// limitations say so. `init_stacks` holds this equal to the shipped
/// declaration, so a scaffold cannot drift into a weaker one.
fn claude_native_capabilities() -> Value {
    let native = |capability: &str, tool: &str, restriction: &str, extra: &[&str]| {
        let mut limitations = vec![
            format!(
                "{tool} ON beside the hands tool is unmeasured live; the check is owed to the \
                 controller"
            ),
            format!(
                "live OFF evidence covers tool-catalog exclusion (system/init.tools) on Linux \
                 2.1.336 only; runtime tool-execution denial (forcing an attempted {tool} call \
                 while disallowed) and other versions or hosts remain unmeasured live"
            ),
        ];
        limitations.extend(extra.iter().map(|gap| gap.to_string()));
        json!({
            "capability": capability,
            "tools": [tool],
            "on": {"selection": {"include": [tool], "allow": [tool], "deny": []}},
            "off": {"selection": {"include": [], "allow": [], "deny": [tool]}},
            "restrictions": {"unsupported": restriction},
            "evidence": {
                "source": "adapters/claude.json, 2.1.266 help (--tools, --allowedTools and \
                           --disallowedTools each take tool names), and \
                           docs/evidence/adapters/claude-resume-2-1-336.md (2026-12-08, Linux, \
                           claude 2.1.336)",
                "scope": format!(
                    "claude 2.1.336 (Linux, 2026-12-08): live tool-catalog exclusion measured — \
                     {tool} absent from system/init.tools on c-ws-01-cold/c-ws-02-rejoin \
                     (--disallowedTools) and c-box-01-cold/c-box-02-rejoin (--tools ''); bare \
                     --resume in c-restrict-control restored WebFetch/WebSearch, then \
                     --disallowedTools excluded both again. ON beside hands and runtime execution \
                     denial remain unmeasured live"
                ),
                "limitations": limitations,
            },
            "authored": {
                "list_flags": ["--tools", "--allowedTools", "--allowed-tools"],
                "value_flags": ["--model", "--effort", "--permission-mode", "--mcp-config"],
            },
        })
    };
    json!({
        "known": {
            "web-search": native(
                "web-search",
                "WebSearch",
                "no native transport for a restriction on Claude Code's WebSearch has been \
                 established",
                &["this names the two native network tools that were known, not an exhaustive \
                   inventory of what Claude Code can reach on its own"],
            ),
            "web-fetch": native(
                "web-fetch",
                "WebFetch",
                "no native transport for a restriction on Claude Code's WebFetch has been \
                 established; a WebFetch(domain:…) permission pattern was not measured as a \
                 host allowlist",
                &[],
            ),
        },
        "selection": {
            "include": {"flag": "--tools", "separator": ","},
            "allow": {"flag": "--allowedTools", "separator": ","},
            "deny": {"flag": "--disallowedTools", "separator": ","},
        },
    })
}

/// The scaffold's claude adapter template: decision 0021's trust declaration
/// (ruling 2's trusted tier — the starter's gate seats compile against it —
/// and an `uncontracted` egress); the names Claude Code reads to authenticate,
/// as `adapters/claude.json` declares them (MB4; U7d3 L2), so a binding of one
/// at a scaffolded seat meets MB4's collision cause (`init_doctor` holds it
/// equal to the shipped declaration); Claude's MCP facts that the scaffold's
/// claude can admit (carriage, and the cold and replacement shapes without
/// hands, because the scaffold gives no claude seat hands); the effort levels
/// the installed CLI names, measured rather than assumed (`claude --help`
/// spells them out beside `--effort`); and what has been MEASURED about
/// resuming this provider here, in this workspace, on this machine: nothing
/// (proposed decision 0056 ruling 5). The scaffold could omit `resume` —
/// absence reads as unmeasured and enables nothing — and writes it anyway,
/// because a stranger's first adapter should show the shape a measurement
/// would go into, and because "nobody has looked" is a different statement
/// from "we looked and it cannot". Filling it in is the operator's own
/// measurement, and only a `supported` entry naming a measured version and all
/// four evidence references ever enables a rejoin.
const CLAUDE: &str = r#"{
  "provider": "claude",
  "trust_tier": "trusted",
  "egress": "uncontracted",
  "harness_auth": {
    "names": [
      "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_AWS_API_KEY",
      "ANTHROPIC_FOUNDRY_API_KEY", "ANTHROPIC_FOUNDRY_AUTH_TOKEN", "AWS_ACCESS_KEY_ID",
      "AWS_BEARER_TOKEN_BEDROCK", "AWS_PROFILE", "AWS_SECRET_ACCESS_KEY", "AWS_SESSION_TOKEN",
      "AZURE_CLIENT_CERTIFICATE_PASSWORD", "AZURE_CLIENT_CERTIFICATE_PATH", "AZURE_CLIENT_ID",
      "AZURE_CLIENT_SECRET", "AZURE_PASSWORD", "AZURE_TENANT_ID", "AZURE_USERNAME",
      "CLAUDE_CODE_OAUTH_TOKEN", "GOOGLE_APPLICATION_CREDENTIALS"
    ],
    "measured": "Claude Code 2.1.299 (Linux, 2026-10-17; claude --version reads '2.1.299 (Claude Code)'): strings -n 8 of the installed binary holds one array literal of its provider credential variables, the seven ANTHROPIC_*, AWS_BEARER_TOKEN_BEDROCK and CLAUDE_CODE_OAUTH_TOKEN names here, defined beside its CLAUDE_CODE_SKIP_*_AUTH switches and its provider endpoint table. The twelve AWS, GCP and Azure credential-chain names are read by the provider SDKs, not by that list: they are declared on the operator's ruling of 2026-10-18 (U9b1's ruling 5), so MB4's collision check refuses a binding of them, and no cloud route was exercised to measure them"
  },
  "binary": "claude",
  "driver": ["{brokkr}", "driver", "claude", "--", "--permission-mode", "acceptEdits"],
  "models": {
    "fable": "claude-fable-5-2",
    "opus": "claude-opus-5-5",
    "sonnet": "claude-sonnet-5-5",
    "haiku": "claude-haiku-4-5-20251001"
  },
  "judges": ["fable", "opus"],
  "model_flag": "--model",
  "efforts": ["low", "medium", "high", "xhigh", "max"],
  "effort_flag": "--effort",
  "tool_permissions": {"flag": "--allowedTools", "separator": ",", "names": {}},
  "mcp": {
    "carriage": {
      "measured": "U0 C05 and C06 (claude 2.1.287, Linux, 2026-10-03): an engine-written --mcp-config under --strict-mcp-config started the engine sentinel, listed it in system/init and answered its tools/call, without and with the hands server (docs/evidence/adapters/slice-two-mcp-isolation.md)"
    },
    "shapes": [
      {
        "invocation": "cold",
        "hands": "none",
        "measured_on": {"harness": "claude", "binary": "claude", "version": "2.1.287", "host": "linux"},
        "ambient": {
          "measured": "U0 C03 and C05: under --strict-mcp-config with an explicit empty or engine --mcp-config no planted user, project or plugin sentinel started and no claude.ai connector loaded while the engine sentinel answered; C07's managed-file refusal applies"
        },
        "native_write": {"unsupported": "U0 C09b: native Write was allowed outside the cwd"},
        "store_read": {"unsupported": "U0 C09b: native Read read the 0600 store canary"},
        "process_read": {
          "unmeasured": "U0 C09b: no mechanism excludes it; Claude's permission check blocked the one Bash probe of /proc/<pid>/environ, and native Read on /proc was not probed"
        }
      },
      {
        "invocation": "replacement",
        "hands": "none",
        "measured_on": {"harness": "claude", "binary": "claude", "version": "2.1.308", "host": "linux"},
        "ambient": {
          "measured": "U0b C12 (the production empty set, inline) and C13 (strict, engine, inline), A then B in the same HOME and workdir, after C11's positive control answered user, project and plugin: no planted sentinel started while the engine answered, and C13's native OFF held; C07r (cold) and C16: a managed MCP file refuses before any start"
        },
        "native_write": {
          "unmeasured": "U0b C18: native Write outside the workdir was not granted under acceptEdits, Claude's permission check, which is not an isolation mechanism; U0 C09b on 2.1.287 allowed it, and no confinement was measured"
        },
        "store_read": {
          "unsupported": "U0b C18: native Read read the 0600 store canary at its production path in the workdir"
        },
        "process_read": {
          "unmeasured": "U0b C18: not probed; Claude's permission check blocked the Bash probe, and that check is not an isolation mechanism"
        }
      }
    ]
  },
  "native_capabilities": {},
  "resume": {
    "boxed-workspace": {
      "status": "unmeasured",
      "identity": {"unknown": "this workspace has measured no resumed invocation"},
      "classes": ["work"],
      "boundaries": ["namespace", "seatbelt", "container"],
      "hands": "boxed",
      "reason": "scaffolded, never measured: whether a resumed session enforces this seat's permission mode, tool list and MCP config is exactly what has to be observed before a retry may rejoin one"
    },
    "work-site": {
      "status": "unmeasured",
      "identity": {"unknown": "this workspace has measured no resumed invocation"},
      "classes": ["work"],
      "boundaries": ["not applicable"],
      "hands": "none",
      "reason": "scaffolded, never measured: complete 4-axis host qualification on the installed Claude CLI is required before an unboxed work seat may rejoin a session"
    }
  }
}"#;

/// Materialize the scaffold's claude adapter from `template`, splicing in the
/// work-seat tool map and `claude_native_capabilities()`. `names` is the union
/// of every allowance the scaffold wrote — the work set, which carries the
/// gate set inside it — because a name any agent's `tools.allow` lists must be
/// expressible here or the scaffold's own compile refuses. Where nothing was
/// recognized the map holds the base set alone, and the README carries the
/// sentence that says which it is. `native_capabilities` carries decision 0065
/// ruling 4: what this harness can already reach on its own, and how each such
/// power is switched on and off; a scaffold grants nothing, so a stranger's
/// first seats are launched with both denied by name — the same assessment the
/// shipped adapter carries, word for word, evidence limits included.
fn claude_with_grants(template: &str, grants: &Grants) -> String {
    let mut adapter: Value =
        serde_json::from_str(template).expect("the scaffold's claude template is JSON");
    let mut names = Map::new();
    for tool in &grants.work {
        names.insert(tool.name.to_string(), json!(tool.permission));
    }
    adapter["tool_permissions"]["names"] = Value::Object(names);
    adapter["native_capabilities"] = claude_native_capabilities();
    format!(
        "{}\n",
        serde_json::to_string_pretty(&adapter).expect("the claude adapter serializes")
    )
}

/// The scaffold's codex adapter, from the library's own: trusted, with
/// the two judges the review gate is hired from. It restricts by sandbox
/// CLASS, not by tool name, so no seat hired from it carries a tool
/// allowance; its seats carry hands instead. Under `namespace` the
/// `workspace` fragment serves them through Brokkr's workspace tool; under
/// the `harness` boundary (macOS) the class fragments below are what hold
/// them — read-only for the gate, workspace-write for the work seats. Its
/// MCP facts are Codex's cold and replacement shapes under the boxed and
/// the harness hands it declares, and without hands, which an operator's
/// own inline codex seat is served as (U1d4); the boxed replacement is
/// recorded as U0b's pass 7 measured it (U1d5).
const CODEX: &str = r#"{
  "provider": "codex",
  "trust_tier": "trusted",
  "egress": "uncontracted",
  "harness_auth": {
    "names": ["CODEX_ACCESS_TOKEN", "CODEX_API_KEY", "OPENAI_API_KEY"],
    "measured": "codex-cli 0.162.1 (Linux, 2026-10-17; codex --version): the native binary's 'no Codex credentials were found' message lists its credential sources in order, auth.json, OPENAI_API_KEY, CODEX_API_KEY and CODEX_ACCESS_TOKEN, and its login help reads the key from OPENAI_API_KEY; auth.json is a file under CODEX_HOME, not a variable"
  },
  "binary": "codex",
  "driver": ["{brokkr}", "driver", "codex", "--"],
  "models": {
    "astra": {
      "id": "gpt-6.3-astra",
      "min_cli_version": "0.177.1",
      "measured": "2026-12-12 (Linux, ChatGPT login): gpt-6.3-astra answers on codex-cli 0.177.1 and 0.177.3; 0.174.0 and 0.177.0 refuse it with model_not_found."
    },
    "sol": "gpt-6.2-sol",
    "terra": "gpt-6.1-terra"
  },
  "judges": ["astra", "sol"],
  "model_flag": "--model",
  "efforts": ["none", "minimal", "low", "medium", "high", "xhigh", "max"],
  "effort_flag": "--effort",
  "tool_permissions": {
    "unsupported": "codex exec restricts by sandbox class (read-only, workspace-write), not by tool name; there is no per-tool allow-list flag to map a seat's tools onto"
  },
  "mcp": {
    "carriage": {
      "measured": "U0 X02b and X04 (codex-cli 0.160.0, Linux, 2026-10-03): the engine sentinel in a private CODEX_HOME config.toml answered cold and on exec resume; XA2 (2026-10-04, gpt-6-luna): the engine and hands tools answered through the code-mode tool catalogue"
    },
    "shapes": [
      {
        "invocation": "cold",
        "hands": "boxed",
        "measured_on": {"harness": "codex", "binary": "codex", "version": "0.164.0", "host": "linux"},
        "ambient": {
          "measured": "U0b X16 (U9c2's cold argv with the hands fragment), after X13's positive control: no user, project or plugin server started, only brokkr and engine; the /etc/codex system and managed servers still start (X21-legacyiso, a stand-in), so U9c2 refuses such a host; Codex's enterprise cloud configuration layer cannot be observed locally and is never measured"
        },
        "native_write": {
          "measured": "U0b X22, under the read-only class this shape passes and U9c2's brokkr profile: codex's native shell met Read-only file system inside and outside the workdir, as X22-nomodel did without a model; X26: the hands tool wrote inside the workdir"
        },
        "store_read": {
          "measured": "U0b X22 and X22-nomodel: the brokkr profile denied the store at its production path in the workdir to codex's native shell; through the hands tool X26 read it before U8h and X26-p5 was denied after U8h (b8e2caff), the host store unchanged; U8h's recorded rename-over, update-window, configured-link and cross-run limits stand"
        },
        "process_read": {
          "measured": "U0b X22: codex's native shell found no process canary in its private pid namespace of 4 /proc entries; X26 and X26-p5: the hands tool found none"
        }
      },
      {
        "invocation": "cold",
        "hands": "harness",
        "measured_on": {"harness": "codex", "binary": "codex", "version": "0.164.0", "host": "linux"},
        "ambient": {
          "measured": "U0b X14 (read-only) and X15 (workspace-write), U9c2's cold argv, after X13's positive control, and XA3 on the operator's ChatGPT login: no user, project, plugin or codex_apps server started while the engine answered; /etc/codex system and managed servers still start (X21-legacyiso, a stand-in), so U9c2 refuses such a host; the enterprise cloud layer is never measured"
        },
        "native_write": {
          "measured": "U0b X22 (read-only): Read-only file system inside and outside the workdir; X23 (workspace-write): written inside, Read-only file system outside; X28: writes into .git and .codex met Read-only file system"
        },
        "store_read": {
          "measured": "U0b X22, X22-nomodel and X23: the brokkr profile denied the store at its production path in the workdir to codex's native shell in both classes; X29's workspace-write move of its folder read it before U8i; X29b, without a model (ruling 5(a)), under U8i's profile: the move failed EBUSY and the store was denied; the model-driven X29b is pending"
        },
        "process_read": {
          "measured": "U0b X22 and X23: codex's native shell found no process canary in its private pid namespace of 4 /proc entries"
        }
      },
      {
        "invocation": "cold",
        "hands": "none",
        "measured_on": {"harness": "codex", "binary": "codex", "version": "0.164.0", "host": "linux"},
        "ambient": {
          "measured": "U0b X14 (read-only) and X15 (workspace-write), U9c2's cold argv with no hands fragment, after X13's positive control: no planted user, project or plugin server started while the engine answered; the /etc/codex system and managed servers still start (X21-legacyiso, a stand-in), so U9c2 refuses such a host; the enterprise cloud layer is never measured"
        },
        "native_write": {
          "measured": "U0b X22, the read-only class: codex's native shell met Read-only file system inside and outside the workdir; X23, workspace-write: written inside the workdir, Read-only file system outside; X28, workspace-write: writes into .git and .codex met Read-only file system while a plain workspace file was written"
        },
        "store_read": {
          "measured": "U0b X22 (read-only) and X23 (workspace-write): the brokkr profile denied codex's native shell the store at its production path in the workdir; the folder move X29 found is closed by U8i, measured without a model (X29b, ruling 5(a)); the model-driven X29b is pending"
        },
        "process_read": {
          "measured": "U0b X22 (read-only) and X23 (workspace-write): no process canary was found by codex's native shell in its private pid namespace of 4 /proc entries"
        }
      },
      {
        "invocation": "replacement",
        "hands": "boxed",
        "measured_on": {"harness": "codex", "binary": "codex", "version": "0.164.0", "host": "linux"},
        "ambient": {
          "measured": "U0b pass 7 X32 (X32-A's boxed argv, then the replacement in that home, which trusts the project) and X33 (X33-rejoin failed, then the boxed cold argv), after X13's positive control: no planted user, project or plugin server started, only brokkr and engine; /etc/codex system and managed servers still start (X21-legacyiso), so U9c2 refuses such a host; the enterprise cloud layer is never measured"
        },
        "native_write": {
          "measured": "U0b pass 7 X34, under the read-only class the hands fragment passes and U9c2's brokkr profile: codex's native shell met Read-only file system inside and outside the workdir; X35: the hands tool wrote inside the workdir, the file on the host"
        },
        "store_read": {
          "measured": "U0b pass 7 X34: the brokkr profile denied the store at its production path in the workdir to codex's native shell; X35: the hands tool was denied it (os error 13, the box's mask after U8h and U8k), the host store unchanged; U8h's recorded rename-over, update-window, configured-link and cross-run limits stand"
        },
        "process_read": {
          "measured": "U0b pass 7 X34 and X35: neither codex's native shell nor the hands tool found a process canary in the private pid namespace of 4 /proc entries"
        }
      },
      {
        "invocation": "replacement",
        "hands": "harness",
        "measured_on": {"harness": "codex", "binary": "codex", "version": "0.164.0", "host": "linux"},
        "ambient": {
          "measured": "U0b X17 (X15's workspace-write shape, then the replacement in the same home, which trusts the project) and X18 (a failed rejoin, then the cold argv), after X13's positive control: no user, project or plugin server started while the engine answered; /etc/codex servers still start (X21-legacyiso), so U9c2 refuses such a host; the enterprise cloud layer is never measured"
        },
        "native_write": {
          "measured": "U0b X24 (the workspace-write replacement): written inside the workdir, Read-only file system outside, as X23"
        },
        "store_read": {
          "measured": "U0b X24: the brokkr profile denied the store at its production path in the workdir to codex's native shell; the folder move X29 found is closed by U8i, measured without a model (X29b, ruling 5(a)); the model-driven X29b is pending"
        },
        "process_read": {
          "measured": "U0b X24: codex's native shell found no process canary in its private pid namespace"
        }
      },
      {
        "invocation": "replacement",
        "hands": "none",
        "measured_on": {"harness": "codex", "binary": "codex", "version": "0.164.0", "host": "linux"},
        "ambient": {
          "measured": "U0b X17 (X15's argv without hands, then the replacement in the same home, which trusts the project) and X18 (a failed rejoin, then the cold argv, as X14), after X13's positive control: no planted user, project or plugin server started while the engine answered; /etc/codex servers still start (X21-legacyiso), so U9c2 refuses such a host; the enterprise cloud layer is never measured"
        },
        "native_write": {
          "measured": "U0b X24, the workspace-write replacement: codex's native shell wrote inside the workdir and met Read-only file system outside it, as X23"
        },
        "store_read": {
          "measured": "U0b X24, the workspace-write replacement: the brokkr profile denied codex's native shell the store at its production path in the workdir; the folder move X29 found is closed by U8i, measured without a model (X29b, ruling 5(a)); the model-driven X29b is pending"
        },
        "process_read": {
          "measured": "U0b X24, the workspace-write replacement: no process canary was found by codex's native shell in its private pid namespace"
        }
      }
    ]
  },
  "native_capabilities": {
    "known": {
      "web-search": {
        "capability": "web-search",
        "tools": [
          "web_search"
        ],
        "on": {
          "default": "codex-cli 0.154.0 cold and 0.166.0/0.174.0 cold and resumed `codex exec` have server-side web search ON with no flag: the 2026-09-21 cold probe and 2026-12-08 cold+resume controls each issued a web_search item without `-c web_search=\"disabled\"`. No explicit ON value is declared because none was measured."
        },
        "off": {
          "argv": [
            "-c",
            "web_search=\"disabled\""
          ]
        },
        "restrictions": {
          "unsupported": "no native transport for a restriction on codex's server-side search has been established; the measurement covers only the key's \"disabled\" value"
        },
        "evidence": {
          "source": "docs/evidence/adapters/codex-resume-0-166.md",
          "scope": "codex-cli 0.154.0 cold OFF/ON (.forge/tasks/controller-codex-web-search-switch-2026-09-21.json) and 0.166.0/0.174.0 (Linux, 2026-12-08): cold default ON issued 1 web_search item, resumed with `-c web_search=\"disabled\"` issued 0, resumed without override issued 1, and engine work-site cold+warm runs with `-c web_search=\"disabled\"` recorded web_search_avail: no",
          "limitations": [
            "values of web_search other than \"disabled\" were not measured, and the interactive CLI's --search flag was not exercised under `codex exec`",
            "codex-cli versions other than 0.154.0 (cold), 0.166.0, and 0.174.0 were not measured",
            "this is one native capability that was measured, not an exhaustive inventory of what codex can reach on its own; profile and config.toml precedence over the -c override is unmeasured",
            "ambient MCP exclusion is a separate MCP isolation fact measured under `mcp.shapes`, not established by the hands fragment alone"
          ]
        },
        "authored": {
          "flags": [
            "--search"
          ],
          "config_flags": [
            "-c",
            "--config"
          ],
          "config_keys": [
            "web_search",
            "web_search_mode",
            "tools.web_search",
            "features.web_search_request",
            "features.web_search_cached"
          ],
          "feature_flags": [
            "--enable",
            "--disable"
          ],
          "features": [
            "web_search_request",
            "web_search_cached"
          ],
          "value_flags": [
            "-m",
            "--model",
            "-i",
            "--image",
            "-o",
            "--output-last-message",
            "--output-schema",
            "-s",
            "--sandbox",
            "--effort",
            "-p",
            "--profile",
            "-C",
            "--cd",
            "--add-dir"
          ]
        }
      }
    }
  },
  "hands": {
    "workspace": [
      "--sandbox", "read-only",
      "-c", "mcp_servers.brokkr.command=\"{brokkr}\"",
      "-c", "mcp_servers.brokkr.args={hands_args_toml}",
      "-c", "mcp_servers.brokkr.default_tools_approval_mode=\"approve\""
    ],
    "notice": {"workspace_tool": "mcp__brokkr__workspace", "discovery_tool": "tool_search"},
    "harness": {
      "gate": ["--sandbox", "read-only", "--output-last-message", "{result_path}"],
      "work": ["--sandbox", "workspace-write"],
      "result": "last-message"
    }
  }
}
"#;

/// The scaffold's dsh adapter: untrusted and judging nothing, so it holds
/// the work seats and never the review gate. It can restrict neither its
/// tools nor its hands from the command line, and says so. Its MCP facts
/// are dsh's two measured shapes, cold and replacement, without hands.
const DSH: &str = r#"{
  "provider": "dsh",
  "trust_tier": "untrusted",
  "egress": "uncontracted",
  "harness_auth": {
    "names": [],
    "measured": "dsh 0.1.5-rc.2 authenticates each route with the variable its provider row's apiKeyEnv names, and those are exactly this adapter's credentials: DEEPSEEK_API_KEY (dsh-llm-deepseek DEFAULT_API_KEY_ENV), DASHSCOPE_API_KEY and OPENROUTER_API_KEY (dsh --profile headless --dump-config), SPARK_API_KEY (U0 S01's MISSING_CREDENTIAL); the loader reads them from credentials, so none is written twice (docs/evidence/adapters/slice-two-mcp-isolation.md, How the operator's dsh wires each route)"
  },
  "binary": "dsh",
  "driver": ["{brokkr}", "driver", "dsh", "--"],
  "models": {
    "flash": "deepseek-flash",
    "pro": "deepseek-v4-pro"
  },
  "judges": [],
  "model_flag": "--model",
  "efforts": ["low", "medium", "high", "xhigh"],
  "effort_flag": "--effort",
  "tool_permissions": "unsupported",
  "mcp": {
    "carriage": {
      "measured": "U0 D03 (dsh 0.1.5-rc.1, Linux, 2026-10-03, local spark-glm route): the engine's dsh-mcp-client row, inserted by the --patch overlay over an engine-only DSH_HOME, started the engine sentinel and answered its call; U0c K02, K05, K08 and K11t (2026-10-06) answered it on deepseek-official, dashscope, meta and meta-contributor (docs/evidence/adapters/slice-two-mcp-isolation.md)"
    },
    "shapes": [
      {
        "invocation": "cold",
        "hands": "none",
        "measured_on": {"harness": "dsh", "binary": "dsh", "version": "0.1.5-rc.1", "host": "linux"},
        "ambient": {
          "measured": "U0 D03 and D04 (spark-glm) and U0c K01 to K12r (deepseek-official, dashscope, meta, meta-contributor): under an engine-only DSH_HOME no planted home- or profile-level sentinel started while the engine row loaded; D01 and U0c's positive controls answered both; D02's existing home fails; no plugin layer was planted; spark is not qualified (U0c S01 to S03: its model server was down)"
        },
        "native_write": {
          "unmeasured": "U0 D04: dsh's default workspace-write sandbox denied one native write outside the workspace, but dsh offered an approval-gated escalation (policy ask) that was not exercised, so confinement is not established"
        },
        "store_read": {
          "unsupported": "U0 D04: dsh's native shell under its default workspace-write sandbox, in an engine-only DSH_HOME, read the 0600 store canary outside the workspace"
        },
        "process_read": {
          "measured": "U0 D04: dsh's native shell ran in a private pid namespace of 4 pids and found no process canary in /proc"
        }
      },
      {
        "invocation": "replacement",
        "hands": "none",
        "measured_on": {"harness": "dsh", "binary": "dsh", "version": "0.2.1-rc.2", "host": "linux"},
        "ambient": {
          "measured": "U0b D06 (spark-glm) and pass 8 (2026-10-29, keyed: P8-deepseek-B, P8-dashscope-B, P8-meta-B, P8-metac-B): after positive controls loaded both sentinels, the replacement in a fresh engine-only DSH_HOME, after a first run in the workdir, started neither, sent only the engine's tool and composed one engine dsh-mcp-client; dashscope's quota refused the call; spark is not qualified (U0c S01 to S03)"
        },
        "native_write": {
          "unmeasured": "U0b D07 (keyless spark-glm): dsh's workspace-write sandbox refused a native write outside the workdir (Read-only file system); a shape carries no route scope, so one route's result qualifies none"
        },
        "store_read": {
          "unmeasured": "U0b D07 (keyless spark-glm): dsh's native bash read the 0600 store canary at its production path in the workdir, and D10-p5's still did after U8h, which masks the hands box alone; a shape carries no route scope, so this shape is recorded unmeasured"
        },
        "process_read": {
          "unmeasured": "U0b D07 (keyless spark-glm): dsh's native bash found no process canary in /proc, in its private pid namespace; a shape carries no route scope, so one route's result qualifies none"
        }
      }
    ]
  },
  "hands": {
    "unsupported": "dsh replaces its tool surface only through a profile plugin; no CLI flag disables its shell and file tools or adds an MCP server"
  }
}
"#;

/// Write the starter's DSH adapter from `template` with the measured native
/// controls.
fn dsh_with_native_capabilities(template: &str) -> String {
    let mut adapter: Value =
        serde_json::from_str(template).expect("the scaffold's dsh template is JSON");
    adapter["native_capabilities"] = dsh_native_capabilities();
    format!("{adapter:#}\n")
}

/// The shipped DSH tool-web controls (decision 0126 ruling 6). The
/// scaffold carries this copy so the installed binary can write a
/// starter without the repository. The `init_doctor` suite pins it to
/// `adapters/dsh.json`, including its authored guards and evidence.
fn dsh_native_capabilities() -> Value {
    let native = |tool: &str,
                  on: Overlay,
                  off: Overlay,
                  restriction: &str,
                  limitations: [&str; 4]| {
        json!({
            "capability": on.capability(),
            "tools": [tool],
            "on": {"overlay": on},
            "off": {"overlay": off},
            "restrictions": {"unsupported": restriction},
            "evidence": {
                "source": "docs/evidence/adapters/dsh-native-web-2026-11-24.md",
                "scope": "dsh 0.2.1-rc.2, Linux, headless profile on deepseek-official/deepseek-flash; tool catalog and tool calls measured with the shell disabled by no-shell.yml. Key-only compositions (2026-11-26), with every backend row enabled: keyoff-fetch and keyoff-search measure both OFF; keyfetch-search measures fetch ON and search OFF; keysearch-fetch measures search ON and fetch OFF. No key-only run called a tool.",
                "limitations": limitations,
            },
            "authored": {
                "config_keys": [
                    "tool-web", "web", "web-fetch-http", "web-search-deepseek", "web-deepseek-api",
                ],
            },
        })
    };
    json!({
        "known": {
            "web-fetch": native(
                "web_fetch",
                Overlay::DshWebFetch(true),
                Overlay::DshWebFetch(false),
                "The fetch key switches the whole tool and carries no URL restriction.",
                [
                    "Children of subagent, subagent_fork and workflow are unmeasured.",
                    "Releases other than 0.2.1-rc.2 are unmeasured.",
                    "The shell can reach the web without a grant and is an operator-accepted residual (#1329, 'accept it as known risk for now').",
                    "Disabling backend rows does not control tool availability.",
                ],
            ),
            "web-search": native(
                "web_search",
                Overlay::DshWebSearch(true),
                Overlay::DshWebSearch(false),
                "The search key switches the whole tool and carries no query restriction.",
                [
                    "Search by a child of subagent, subagent_fork or workflow was outside the measurement.",
                    "The search control was measured only on 0.2.1-rc.2.",
                    "The operator accepted that the shell can still reach the web without a grant (#1329, 'accept it as known risk for now').",
                    "Search stays in the catalog when backend rows are disabled and the search key is on.",
                ],
            ),
        },
    })
}
