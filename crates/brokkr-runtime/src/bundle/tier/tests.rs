//! Decision 0075 ruling 5, arm by arm: a provisional model is
//! refused at a gate whatever the list says, refused in an office the
//! operator did not list, admitted in one they did, and judged on every
//! link of a chain. Every provider here is invented; the shipped tree is
//! read only to prove it declares nothing provisional.

use super::*;
use crate::agents::{LibraryError, TrustTier};
use crate::bundle::{Bundle, Invocation, SeatBody};
use crate::places::places_tests::clean_git_config;
use brokkr_protocol::adapter_data::StrictCause;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// A workspace of one adapter, `newcomer`, mapping a promoted `steady`
/// and a provisional `fresh`, plus the agents and bundle a test writes.
struct Workspace {
    dir: tempfile::TempDir,
}

impl Workspace {
    fn new() -> Workspace {
        let workspace = Workspace {
            dir: tempfile::tempdir().unwrap(),
        };
        std::fs::create_dir_all(workspace.path("agents/charters")).unwrap();
        std::fs::create_dir_all(workspace.path("adapters")).unwrap();
        workspace.adapter(json!({"id": "fresh-1", "tier": "provisional"}));
        workspace.agent("reviewer", &["steady"]);
        workspace
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.dir.path().join(relative)
    }

    /// The one adapter, with `fresh` written as given: the provisional
    /// declaration, or the bare id a promotion leaves behind.
    fn adapter(&self, fresh: Value) {
        self.adapter_as("newcomer", fresh, &[]);
    }

    /// The same adapter under another provider's name, declaring `efforts`
    /// on `--effort` where it names any: a built-in kind is what an inline
    /// seat can spawn, and what the optional inline read loads the adapters
    /// for.
    fn adapter_as(&self, provider: &str, fresh: Value, efforts: &[&str]) {
        let models = json!({"steady": "steady-1", "fresh": fresh});
        self.adapter_with(provider, models, "--model", efforts);
    }

    /// An adapter of `provider` mapping `models`, every one a judge, told
    /// a model on `model_flag`.
    fn adapter_with(&self, provider: &str, models: Value, model_flag: &str, efforts: &[&str]) {
        let effort_flag = if efforts.is_empty() {
            "unsupported"
        } else {
            "--effort"
        };
        let judges: Vec<&String> = models.as_object().unwrap().keys().collect();
        let adapter = json!({
            "provider": provider, "binary": provider, "trust_tier": "trusted",
            "egress": "contracted", "driver": ["{brokkr}", "driver", provider, "--"],
            "models": models, "judges": judges,
            "model_flag": model_flag, "efforts": efforts, "effort_flag": effort_flag,
            "tool_permissions": "unsupported", "mcp": "unsupported",
        });
        let file = self.path(&format!("adapters/{provider}.json"));
        std::fs::write(file, adapter.to_string()).unwrap();
    }

    fn agent(&self, name: &str, models: &[&str]) {
        std::fs::write(
            self.path(&format!("agents/charters/{name}.md")),
            "# charter\n",
        )
        .unwrap();
        let body = json!({"description": "a fixture office", "charter": format!("charters/{name}.md"), "models": models});
        std::fs::write(self.path(&format!("agents/{name}.json")), body.to_string()).unwrap();
    }

    /// Compile a bundle whose `work` seat is `work`, under a map listing
    /// `offices`. The review seat hires a promoted model through an agent.
    fn compile(&self, work: Value, offices: &[&str]) -> Result<Bundle, CompileError> {
        let review = json!({"results": ["clean"], "agent": "reviewer"});
        self.compile_beside(work, review, offices)
    }

    /// The same, with the review seat as given.
    fn compile_beside(
        &self,
        work: Value,
        review: Value,
        offices: &[&str],
    ) -> Result<Bundle, CompileError> {
        let bundle = self.path("bundle");
        std::fs::create_dir_all(bundle.join("roles")).unwrap();
        std::fs::write(bundle.join("roles/role.md"), "# role\n").unwrap();
        let policy = json!({
            "schema": "forge.phase-machine/v1", "phases": ["work", "review", "done"],
            "initial": "work", "terminal": ["done"], "shippable_from": ["review"],
            "rules": [
                {"id": "W", "from": "work", "result": "pass", "next": "review", "reason": "worked"},
                {"id": "R", "from": "review", "result": "clean", "next": "done", "reason": "read"},
            ],
        });
        std::fs::write(bundle.join("policy.json"), policy.to_string()).unwrap();
        let config = json!({"name": "tier", "policy": "policy.json", "seats": {"work": work, "review": review}});
        std::fs::write(bundle.join("bundle.json"), config.to_string()).unwrap();
        Bundle::compile_under(
            &bundle,
            &self.path("agents"),
            &self.path("adapters"),
            RealmLaw {
                boundary: Boundary::Namespace,
                provisional_offices: offices.iter().map(|office| office.to_string()).collect(),
            },
        )
    }

    fn refusal(&self, work: Value, offices: &[&str]) -> ProvisionalRefusal {
        provisional(self.compile(work, offices))
    }
}

fn provisional(compiled: Result<Bundle, CompileError>) -> ProvisionalRefusal {
    match compiled {
        Err(CompileError::Provisional(refusal)) => refusal,
        other => panic!("expected a provisional refusal, got {other:?}"),
    }
}

fn seat(agent: &str, class: &str) -> Value {
    json!({"results": ["pass"], "agent": agent, "class": class})
}

fn inline(class: &str, model: &str) -> Value {
    inline_on("newcomer", class, &["--model", model])
}

/// An inline seat on `driver`, its tail as given.
fn inline_on(driver: &str, class: &str, tail: &[&str]) -> Value {
    let mut command = vec!["{brokkr}", "driver", driver, "--"];
    command.extend(tail);
    json!({"role": "roles/role.md", "results": ["pass"], "class": class,
           "driver": {"command": command}})
}

fn chain(bundle: &Bundle) -> Vec<&str> {
    match &bundle.seats["work"].body {
        SeatBody::Invocation(Invocation::Single { candidates, .. }) => {
            candidates.iter().map(|c| c.model.as_str()).collect()
        }
        other => panic!("a single seat, got {other:?}"),
    }
}

/// The one place each refusal's words are pinned.
#[test]
fn a_provisional_model_at_a_gate_is_refused_even_where_its_office_is_listed() {
    let workspace = Workspace::new();
    workspace.agent("researcher", &["fresh"]);
    let refusal = workspace.refusal(seat("researcher", "gate"), &["researcher"]);
    assert_eq!(
        refusal,
        ProvisionalRefusal::Gate {
            seat: "work".into(),
            link: 1,
            model: "fresh".into(),
            adapter: "newcomer".into(),
        }
    );
    // The refusal is the error's own text, not its source: a report that
    // walks the chain prints it once.
    let error = CompileError::Provisional(refusal);
    assert_eq!(
        std::error::Error::source(&error).map(ToString::to_string),
        None
    );
    assert_eq!(
        error.to_string(),
        "bundle: seat 'work' is gate class but link 1 seats model 'fresh', which adapter \
         'newcomer' declares provisional; a provisional model never holds a gate, whatever \
         provisional_offices lists (decision 0075 ruling 5)"
    );
}

#[test]
fn a_provisional_model_compiles_in_a_listed_work_office_and_nowhere_else() {
    let workspace = Workspace::new();
    workspace.agent("researcher", &["fresh"]);
    let listed = workspace
        .compile(seat("researcher", "work"), &["researcher"])
        .unwrap();
    assert_eq!(chain(&listed), ["fresh"]);

    let refusal = workspace.refusal(seat("researcher", "work"), &["review-correctness"]);
    assert_eq!(
        refusal,
        ProvisionalRefusal::Unlisted {
            seat: "work".into(),
            link: 1,
            model: "fresh".into(),
            adapter: "newcomer".into(),
            office: Some("researcher".into()),
        }
    );
    assert_eq!(
        refusal.to_string(),
        "seat 'work' link 1 seats model 'fresh', which adapter 'newcomer' declares \
         provisional, in office 'researcher', which realms.json does not list in \
         provisional_offices; a provisional model holds only the offices the operator lists, \
         and an absent or empty list names none (decision 0075 ruling 5)"
    );
    // Absent or empty, the list names no office at all.
    assert_eq!(workspace.refusal(seat("researcher", "work"), &[]), refusal);
}

/// A chain that reaches the provisional model only by falling back is
/// refused the same way, naming the link a run could have fallen to.
#[test]
fn a_provisional_model_reached_only_by_fallback_is_refused_the_same_way() {
    let workspace = Workspace::new();
    workspace.agent("steady-hand", &["steady", "fresh"]);
    let office = Some("steady-hand".to_string());
    assert_eq!(
        workspace.refusal(seat("steady-hand", "work"), &[]),
        ProvisionalRefusal::Unlisted {
            seat: "work".into(),
            link: 2,
            model: "fresh".into(),
            adapter: "newcomer".into(),
            office,
        }
    );
    assert_eq!(
        workspace.refusal(seat("steady-hand", "gate"), &["steady-hand"]),
        ProvisionalRefusal::Gate {
            seat: "work".into(),
            link: 2,
            model: "fresh".into(),
            adapter: "newcomer".into(),
        }
    );
    let listed = workspace
        .compile(seat("steady-hand", "work"), &["steady-hand"])
        .unwrap();
    assert_eq!(chain(&listed), ["steady", "fresh"]);
}

/// An inline command names no agent, so it holds no office: its pinned
/// provisional model is seatable nowhere, and never at a gate. A pin on
/// a promoted model and a command that dispatches no driver are not the
/// tier's to judge; a driver no adapter declares declares no id, so its
/// pin is refused.
#[test]
fn an_inline_command_pinning_a_provisional_model_holds_no_office() {
    let workspace = Workspace::new();
    workspace.agent("researcher", &["steady"]);
    let refusal = workspace.refusal(inline("work", "fresh-1"), &["researcher"]);
    assert_eq!(
        refusal.to_string(),
        "seat 'work' link 1 seats model 'fresh', which adapter 'newcomer' declares \
         provisional, in no office (an inline command names no agent), which realms.json does \
         not list in provisional_offices; a provisional model holds only the offices the \
         operator lists, and an absent or empty list names none (decision 0075 \
         ruling 5)"
    );
    assert_eq!(
        refusal,
        ProvisionalRefusal::Unlisted {
            seat: "work".into(),
            link: 1,
            model: "fresh".into(),
            adapter: "newcomer".into(),
            office: None,
        }
    );
    assert!(matches!(
        workspace.refusal(inline("gate", "fresh-1"), &[]),
        ProvisionalRefusal::Gate { link: 1, .. }
    ));
    assert_eq!(
        workspace.refusal(inline_on("ghost", "gate", &["--model", "fresh-1"]), &[]),
        ProvisionalRefusal::Undeclared {
            seat: "work".into(),
            adapter: "newcomer".into(),
            flags: vec!["--model".into()],
            value: "fresh-1".into(),
        }
    );
    for admitted in [
        inline("gate", "steady-1"),
        json!({"role": "roles/role.md", "results": ["pass"], "class": "gate",
               "driver": {"command": ["./judge.sh"]}}),
    ] {
        assert!(
            !matches!(
                workspace.compile(admitted.clone(), &[]),
                Err(CompileError::Provisional(_))
            ),
            "{admitted}"
        );
    }
}

/// An inline pin the tier cannot read, here `--model` twice with one pin
/// on the provisional id, may reach the provisional model, so it is
/// refused naming the flag read, at a work seat as at a gate. Under an
/// adapter that declares nothing provisional the tier has nothing to
/// judge, and a gate's own refusal of the unreadable pin stands.
#[test]
fn an_inline_pin_the_tier_cannot_read_is_refused_where_the_adapter_declares_a_provisional_model() {
    let workspace = Workspace::new();
    let twice = |class: &str| {
        let mut site = inline(class, "fresh-1");
        site["driver"]["command"]
            .as_array_mut()
            .unwrap()
            .extend([json!("--model"), json!("steady-1")]);
        site
    };
    let refusal = workspace.refusal(twice("work"), &[]);
    assert_eq!(
        refusal,
        ProvisionalRefusal::Unreadable {
            seat: "work".into(),
            adapter: "newcomer".into(),
            flags: vec!["--model".into()],
        }
    );
    assert_eq!(
        refusal.to_string(),
        "seat 'work' pins its model on '--model', which this compiler cannot read as one \
         concrete id, and adapter 'newcomer' declares a provisional model the pin may reach; a \
         pin the tier cannot read is refused, never read as promoted (decision 0075 \
         ruling 5)"
    );
    assert_eq!(workspace.refusal(twice("gate"), &[]), refusal);

    workspace.adapter(json!("fresh-1"));
    assert_eq!(workspace.compile(twice("work"), &[]).unwrap().name, "tier");
    match workspace.compile(twice("gate"), &[]) {
        Err(CompileError::Invalid(message)) => assert_eq!(
            message,
            "seat 'work' gate link 1 names model '<unmapped>', which driver 'newcomer' does not \
             declare in 'judges' (decision 0041 ruling 3 — an absent declaration is empty)"
        ),
        other => panic!("expected the judges refusal, got {other:?}"),
    }
}

/// An inline command's `--fallback-model` is the model a run falls to, so
/// it is link 2 of the chain and judged as link 1 is: a provisional id
/// there is refused at a work seat and at a gate, a fallback pinned twice
/// is unreadable, and a promoted one is not the tier's.
#[test]
fn an_inline_fallback_model_is_judged_as_a_second_link() {
    let workspace = Workspace::new();
    let falling = |class: &str, tail: &[&str]| {
        let mut site = inline(class, "steady-1");
        let command = site["driver"]["command"].as_array_mut().unwrap();
        command.extend(tail.iter().map(|word| json!(word)));
        site
    };
    let to_fresh = ["--fallback-model", "fresh-1"];
    assert_eq!(
        workspace.refusal(falling("work", &to_fresh), &[]),
        ProvisionalRefusal::Unlisted {
            seat: "work".into(),
            link: 2,
            model: "fresh".into(),
            adapter: "newcomer".into(),
            office: None,
        }
    );
    assert_eq!(
        workspace.refusal(falling("gate", &["--fallback-model=fresh-1"]), &[]),
        ProvisionalRefusal::Gate {
            seat: "work".into(),
            link: 2,
            model: "fresh".into(),
            adapter: "newcomer".into(),
        }
    );
    let twice = [
        "--fallback-model",
        "steady-1",
        "--fallback-model",
        "fresh-1",
    ];
    assert_eq!(
        workspace.refusal(falling("work", &twice), &[]),
        ProvisionalRefusal::Unreadable {
            seat: "work".into(),
            adapter: "newcomer".into(),
            flags: vec!["--fallback-model".into()],
        }
    );
    let steady = falling("work", &["--fallback-model", "steady-1"]);
    assert_eq!(workspace.compile(steady, &[]).unwrap().name, "tier");
}

/// An inline pin that is the id of no model the adapter declares, the
/// alias `fresh` a harness may resolve itself or an id the file never
/// names, may reach the provisional model, so it is refused naming the
/// flags its link is read on, on link 1 and link 2 alike. Promoted, the
/// same pin is not the tier's.
#[test]
fn an_inline_pin_on_no_declared_id_is_refused_where_the_adapter_declares_a_provisional_model() {
    let workspace = Workspace::new();
    let refusal = workspace.refusal(inline("work", "fresh"), &[]);
    assert_eq!(
        refusal,
        ProvisionalRefusal::Undeclared {
            seat: "work".into(),
            adapter: "newcomer".into(),
            flags: vec!["--model".into()],
            value: "fresh".into(),
        }
    );
    assert_eq!(
        refusal.to_string(),
        "seat 'work' pins 'fresh' on '--model', which is the id of no model the seat's own \
         adapter declares, and adapter 'newcomer' declares a provisional model; an alias or an \
         undeclared id may reach that model, so a pin the tier cannot map to a declared id is \
         refused, never read as promoted (decision 0075 ruling 5)"
    );
    assert_eq!(workspace.refusal(inline("gate", "fresh"), &[]), refusal);
    let mut falling = inline("work", "steady-1");
    let command = falling["driver"]["command"].as_array_mut().unwrap();
    command.extend([json!("--fallback-model"), json!("other-9")]);
    assert_eq!(
        workspace.refusal(falling.clone(), &[]),
        ProvisionalRefusal::Undeclared {
            seat: "work".into(),
            adapter: "newcomer".into(),
            flags: vec!["--fallback-model".into()],
            value: "other-9".into(),
        }
    );

    workspace.adapter(json!("fresh-1"));
    assert_eq!(workspace.compile(falling, &[]).unwrap().name, "tier");
}

/// A model pin is the engine's to compose, where the tier judges it, so an
/// adapter whose own argv names a model flag is refused at load: in each
/// hands fragment, in either spelling, and a short `model_flag` with its
/// value attached. A longer flag of the same family is not a pin.
#[test]
fn an_adapter_fragment_that_names_a_model_flag_is_refused_at_load() {
    let workspace = Workspace::new();
    let file = adapter_file(&workspace);
    let path = workspace.path("adapters/newcomer.json");
    let declared: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let load = |edits: Value| {
        let mut adapter = declared.clone();
        adapter
            .as_object_mut()
            .unwrap()
            .extend(edits.as_object().unwrap().clone());
        std::fs::write(&path, adapter.to_string()).unwrap();
        Adapters::load(&workspace.path("adapters")).map(drop)
    };
    let tail = |words: &[&str]| {
        let mut driver = declared["driver"].clone();
        let command = driver.as_array_mut().unwrap();
        command.extend(words.iter().map(|word| json!(word)));
        driver
    };
    let harness = |member: &str, words: &[&str]| json!({"hands": {"workspace": [], "harness": {member: words}}});
    for (edits, at, flag) in [
        (
            json!({"hands": {"workspace": ["--model=fresh-1"]}}),
            "hands.workspace",
            "--model",
        ),
        (
            harness("gate", &["--model", "x"]),
            "hands.harness.gate",
            "--model",
        ),
        (
            harness("work", &["--fallback-model", "fresh-1"]),
            "hands.harness.work",
            "--fallback-model",
        ),
        (
            json!({"driver": tail(&["--fallback-model=fresh-1"])}),
            "driver",
            "--fallback-model",
        ),
        (
            json!({"model_flag": "-m", "driver": tail(&["-mfresh-1"])}),
            "driver",
            "-m",
        ),
    ] {
        match load(edits) {
            Err(LibraryError::Invalid(message)) => assert_eq!(
                message,
                format!(
                    "{file} '{at}' names the model flag '{flag}'; a model pin is the engine's to \
                     compose from a seat's chain, where the provisional tier judges it, and one \
                     an adapter carries would seat a model no tier check reads (decision 0075 \
                     ruling 5)"
                )
            ),
            other => panic!("expected '{at}' refused, got {other:?}"),
        }
    }
    load(json!({"model_flag": "-m"})).unwrap();
    load(json!({"driver": tail(&["--model-x", "fresh-1"])})).unwrap();
}

/// The same refusal on the shipped tree: a driver tail opens an inline
/// template's command, as `recipes/fast`'s review gate composes it from
/// claude's tools.allow lowering, and every agent candidate's command, as
/// `recipes/panel-review`'s positions hire claude. A copy of the shipped
/// adapters with claude's tail carrying `--fallback-model` refuses both.
#[test]
fn a_shipped_recipe_is_refused_once_its_adapter_tail_names_a_model() {
    clean_git_config!();
    let root = shipped();
    let copy = shipped_adapters_with(|adapter| {
        if adapter["provider"] == "claude" {
            let driver = adapter["driver"].as_array_mut().unwrap();
            driver.extend([json!("--fallback-model"), json!("claude-opus-5-5")]);
        }
    });
    let claude = copy.path().canonicalize().unwrap().join("claude.json");
    let refusal = format!(
        "adapter 'claude' ({}) 'driver' names the model flag '--fallback-model'",
        claude.display()
    );
    for recipe in ["fast", "panel-review"] {
        let compiled = Bundle::compile_under(
            &root.join("recipes").join(recipe),
            &root.join("agents"),
            copy.path(),
            Boundary::Namespace,
        );
        match compiled {
            // panel-review composes fast (#359), so its refusal carries
            // the composed bundle's `bundle: ` wrapper and chain note.
            Err(CompileError::Invalid(message)) => {
                let unwrapped = message.strip_prefix("bundle: ").unwrap_or(&message);
                assert!(unwrapped.starts_with(&refusal), "{recipe}: {message}");
            }
            other => panic!("expected {recipe} refused, got {other:?}"),
        }
    }
}

/// An inline command that pins no model on the adapter's flag leaves the
/// model to the harness's default, which may be the provisional one, so
/// it is refused at a work seat as at a gate — whether a later rule would
/// demand a pin or not. Promoted, the same commands are not the tier's.
#[test]
fn an_inline_command_that_pins_no_model_is_refused_where_the_adapter_declares_a_provisional_model()
{
    let workspace = Workspace::new();
    let unpinned = |class: &str, tail: &[&str]| inline_on("newcomer", class, tail);
    let refusal = workspace.refusal(unpinned("work", &[]), &[]);
    assert_eq!(
        refusal,
        ProvisionalRefusal::Unpinned {
            seat: "work".into(),
            adapter: "newcomer".into(),
        }
    );
    assert_eq!(
        refusal.to_string(),
        "seat 'work' pins no model, and adapter 'newcomer' declares a provisional model the \
         harness's own default may be; pin a promoted model's id on the adapter's model flag, \
         because a seat whose model the tier cannot read is refused, never read as promoted \
         (decision 0075 ruling 5)"
    );
    assert_eq!(workspace.refusal(unpinned("gate", &[]), &[]), refusal);
    // A flag the model read walks past pins nothing either.
    assert_eq!(
        workspace.refusal(unpinned("work", &["--model-x", "fresh-1"]), &[]),
        refusal
    );

    workspace.adapter(json!("fresh-1"));
    assert_eq!(
        workspace.compile(unpinned("work", &[]), &[]).unwrap().name,
        "tier"
    );
    let gate = workspace.compile(unpinned("gate", &[]), &[]);
    assert!(
        !matches!(gate, Err(CompileError::Provisional(_))),
        "{gate:?}"
    );
}

/// A bundle that names no agent, seats no gate and binds no secret still
/// reads the adapters for its inline built-in model drivers (decision 0066
/// ruling 1), so a seat that leaves its class undeclared — work — is
/// judged. With no adapter data nothing is declared provisional, and the
/// bundle compiles with none in sight.
#[test]
fn an_inline_seat_is_judged_where_the_bundle_names_no_agent_and_no_gate() {
    let workspace = Workspace::new();
    std::fs::remove_file(workspace.path("adapters/newcomer.json")).unwrap();
    let fresh = json!({"id": "fresh-1", "tier": "provisional"});
    workspace.adapter_as("lanetally", fresh, &["high"]);
    let unclassed = |model: &str| {
        let command = [
            "{brokkr}",
            "driver",
            "lanetally",
            "--",
            "--model",
            model,
            "--effort",
            "high",
        ];
        json!({"role": "roles/role.md", "results": ["pass"], "driver": {"command": command}})
    };
    let mut review = unclassed("steady-1");
    review["results"] = json!(["clean"]);
    let compile = |work: Value| workspace.compile_beside(work, review.clone(), &[]);
    assert_eq!(
        provisional(compile(unclassed("fresh-1"))),
        ProvisionalRefusal::Unlisted {
            seat: "work".into(),
            link: 1,
            model: "fresh".into(),
            adapter: "lanetally".into(),
            office: None,
        }
    );
    assert_eq!(compile(unclassed("steady-1")).unwrap().name, "tier");
    std::fs::remove_dir_all(workspace.path("adapters")).unwrap();
    assert_eq!(compile(unclassed("fresh-1")).unwrap().name, "tier");
}

/// The tier is the id's, not the entry's. `sibling` declares nothing
/// provisional but maps `borrowed` to `fresh-1`, the id `newcomer` declares
/// provisional, so an inline pin on it, a gate's fallback on it, and an
/// agent hiring it are each refused naming `newcomer` and its `fresh`, as
/// a second alias of the id inside `newcomer` itself is.
#[test]
fn a_model_is_judged_by_the_adapter_that_declares_its_id_provisional_whichever_serves_it() {
    let workspace = Workspace::new();
    let sibling = json!({"plain": "steady-1", "borrowed": "fresh-1"});
    workspace.adapter_with("sibling", sibling, "--model", &[]);
    let unlisted = |link: usize, office: Option<&str>| ProvisionalRefusal::Unlisted {
        seat: "work".into(),
        link,
        model: "fresh".into(),
        adapter: "newcomer".into(),
        office: office.map(str::to_string),
    };
    let pinned = inline_on("sibling", "work", &["--model", "fresh-1"]);
    assert_eq!(workspace.refusal(pinned, &[]), unlisted(1, None));
    let falling = ["--model", "steady-1", "--fallback-model", "fresh-1"];
    assert_eq!(
        workspace.refusal(inline_on("sibling", "gate", &falling), &[]),
        ProvisionalRefusal::Gate {
            seat: "work".into(),
            link: 2,
            model: "fresh".into(),
            adapter: "newcomer".into(),
        }
    );
    workspace.agent("borrower", &["plain", "borrowed"]);
    let borrower = seat("borrower", "work");
    assert_eq!(
        workspace.refusal(borrower.clone(), &[]),
        unlisted(2, Some("borrower"))
    );
    let listed = workspace.compile(borrower, &["borrower"]).unwrap();
    assert_eq!(chain(&listed), ["plain", "borrowed"]);

    let aliased = json!({"steady": "steady-1", "fresh": {"id": "fresh-1", "tier": "provisional"},
                         "fresh-b": "fresh-1"});
    workspace.adapter_with("newcomer", aliased, "--model", &[]);
    workspace.agent("aliaser", &["fresh-b"]);
    assert_eq!(
        workspace.refusal(seat("aliaser", "work"), &[]),
        unlisted(1, Some("aliaser"))
    );
}

/// Once any loaded adapter declares a provisional model, an inline seat on
/// an adapter that declares none must pin an id its own adapter declares:
/// the alias `fresh` may resolve to the provisional id, so it is refused
/// naming the adapter that declares one, and no pin is refused as it is on
/// `newcomer`. A driver that declares no model and can be told none,
/// exec's shape, is not the tier's, and with the model promoted neither
/// refusal stands.
#[test]
fn an_inline_pin_its_own_adapter_does_not_declare_is_refused_once_any_adapter_declares_one() {
    let workspace = Workspace::new();
    workspace.adapter_with("sibling", json!({"plain": "steady-1"}), "--model", &[]);
    workspace.adapter_with("shell", json!({}), "unsupported", &[]);
    let alias = inline_on("sibling", "work", &["--model", "fresh"]);
    assert_eq!(
        workspace.refusal(alias.clone(), &[]),
        ProvisionalRefusal::Undeclared {
            seat: "work".into(),
            adapter: "newcomer".into(),
            flags: vec!["--model".into()],
            value: "fresh".into(),
        }
    );
    assert_eq!(
        workspace.refusal(inline_on("sibling", "work", &[]), &[]),
        ProvisionalRefusal::Unpinned {
            seat: "work".into(),
            adapter: "newcomer".into(),
        }
    );
    let declared = inline_on("sibling", "work", &["--model", "steady-1"]);
    assert_eq!(workspace.compile(declared, &[]).unwrap().name, "tier");
    let shell = inline_on("shell", "work", &["bash", "./verify.sh"]);
    assert_eq!(workspace.compile(shell, &[]).unwrap().name, "tier");

    workspace.adapter(json!("fresh-1"));
    assert_eq!(workspace.compile(alias, &[]).unwrap().name, "tier");
}

/// Promotion is data only: the provisional entry with its tier removed,
/// or rewritten as its bare id, compiles where it was refused, and maps
/// the model to the same id.
#[test]
fn removing_the_tier_promotes_the_model_and_nothing_else_changes() {
    let workspace = Workspace::new();
    workspace.agent("researcher", &["fresh"]);
    let adapters = || Adapters::load(&workspace.path("adapters")).unwrap();
    let before = adapters().adapter("newcomer").unwrap().clone();
    assert_eq!(before.provisional, ["fresh".to_string()].into());
    for promoted in [json!({"id": "fresh-1"}), json!("fresh-1")] {
        workspace.adapter(json!({"id": "fresh-1", "tier": "provisional"}));
        assert!(matches!(
            workspace.refusal(seat("researcher", "gate"), &[]),
            ProvisionalRefusal::Gate { .. }
        ));
        workspace.adapter(promoted.clone());
        let after = adapters().adapter("newcomer").unwrap().clone();
        assert_eq!(after.provisional, Default::default(), "{promoted}");
        assert_eq!(before.models, after.models, "{promoted}");
        let compiled = workspace.compile(seat("researcher", "gate"), &[]).unwrap();
        assert_eq!(chain(&compiled), ["fresh"], "{promoted}");
    }
}

/// The tier is declared inside a `models` entry, closed, and the only
/// word it takes is `provisional`; every other shape of `models` is
/// refused in the words it always was.
#[test]
fn the_model_tier_is_a_closed_declaration_inside_the_models_map() {
    let workspace = Workspace::new();
    let refused = |fresh: Value| {
        workspace.adapter(fresh);
        invalid(&workspace)
    };
    let file = adapter_file(&workspace);
    assert_eq!(
        refused(json!({"id": "fresh-1", "tier": "promoted"})),
        format!(
            "{file} 'models.fresh' declares tier 'promoted'; the only tier a model declares is \
             \"provisional\", and a model that declares none is promoted (decision 0075 \
             ruling 5)"
        )
    );
    // A tier that is written is read: one that cannot be is refused, not
    // taken for the promotion only an absent key declares.
    assert_eq!(
        refused(json!({"id": "fresh-1", "tier": null})),
        format!("{file} 'models.fresh' needs a non-empty string 'tier'")
    );
    assert_eq!(
        refused(json!({"tier": "provisional"})),
        format!("{file} 'models.fresh' needs a non-empty string 'id'")
    );
    assert_eq!(
        refused(json!({"id": "fresh-1", "tier": "provisional", "since": "0075"})),
        format!("{file} 'models.fresh' has unknown key 'since'; known keys: id, tier, measured, min_cli_version")
    );
    assert_eq!(
        refused(json!(7)),
        format!("{file} 'models.fresh' must be a non-empty string")
    );
    let mut adapter: Value =
        serde_json::from_slice(&std::fs::read(workspace.path("adapters/newcomer.json")).unwrap())
            .unwrap();
    adapter["models"] = json!(["steady"]);
    std::fs::write(
        workspace.path("adapters/newcomer.json"),
        adapter.to_string(),
    )
    .unwrap();
    assert_eq!(
        invalid(&workspace),
        format!("{file} needs 'models' as an object of strings")
    );
}

/// A provisional entry written twice, the second copy bare, is refused by
/// the strict reader rather than promoted by whichever copy came second,
/// in an adapter that declares no native capabilities as in one that
/// does: every adapter is authority data.
#[test]
fn a_model_written_twice_is_refused_rather_than_promoted_by_its_second_copy() {
    let workspace = Workspace::new();
    workspace.agent("researcher", &["fresh"]);
    let path = workspace.path("adapters/newcomer.json");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("native_capabilities"), "{text}");
    let declared = r#""fresh":{"id":"fresh-1","tier":"provisional"}"#;
    let bare = r#","fresh":"fresh-1""#;
    let twice = text.replacen(declared, &format!("{declared}{bare}"), 1);
    assert_ne!(twice, text);
    std::fs::write(&path, &twice).unwrap();
    // The parser reports the one-based column of the quote that closed
    // the repeated value.
    let column = twice.find(bare).unwrap() + bare.len();
    let refusal = format!(
        "{}: key 'fresh' is written twice at line 1 column {column}",
        adapter_file(&workspace)
    );
    assert_eq!(invalid(&workspace), refusal);
    match workspace.compile(seat("researcher", "gate"), &["researcher"]) {
        Err(CompileError::Invalid(message)) => assert!(
            message.starts_with(&format!("{refusal}; the adapter data is")),
            "{message}"
        ),
        other => panic!("expected the duplicate refused, got {other:?}"),
    }
}

/// A workspace that loads Qoder's example adapter beside the fixture one,
/// as the guide tells an operator to copy it in (#1178), with a
/// `researcher` office hiring `qoder-fast` at `high` with two grants.
fn qoder_workspace() -> Workspace {
    provisional_workspace("qoder", "qoder-fast")
}

fn write_office(workspace: &Workspace, body: &Value) {
    std::fs::write(
        workspace.path("agents/charters/researcher.md"),
        "# charter\n",
    )
    .unwrap();
    std::fs::write(workspace.path("agents/researcher.json"), body.to_string()).unwrap();
}

fn provisional_workspace(provider: &str, model: &str) -> Workspace {
    let workspace = Workspace::new();
    let adapter = format!("adapters/{provider}.json");
    let example = shipped().join("docs/examples").join(&adapter);
    std::fs::copy(example, workspace.path(&adapter)).unwrap();
    let body = json!({
        "description": "a fixture office", "charter": "charters/researcher.md",
        "models": [model], "efforts": {(model): "high"},
        "tools": {"allow": ["cargo", "git"]},
    });
    write_office(&workspace, &body);
    workspace
}

#[test]
fn pi_serves_only_provisional_work_in_a_listed_office() {
    let workspace = provisional_workspace("pi", "pi-deepseek-flash");
    let adapters = Adapters::load(&workspace.path("adapters")).unwrap();
    let pi = adapters.adapter("pi").unwrap();
    assert_eq!(
        pi.provisional.iter().collect::<Vec<_>>(),
        pi.models.keys().collect::<Vec<_>>()
    );
    assert_eq!(pi.models.len(), 8);
    for (alias, pin) in [
        ("pi-gemini-helium", "google-ai-ultra/gemini-helium"),
        ("pi-gemini4-neon", "google-ai-ultra/gemini-4-neon"),
        ("pi-gemini4-carbon", "google-ai-ultra/gemini-4-carbon"),
        ("pi-gemini4-hydrogen", "google-ai-ultra/gemini-4-hydrogen"),
    ] {
        assert_eq!(pi.models[alias], pin);
    }
    assert_eq!(pi.judges, Vec::<String>::new());
    assert_eq!(pi.hands, Some(Vec::new()));
    assert_eq!(
        pi.mcp.carries("pi"),
        Err(crate::agents::Uncarried {
            provider: "pi".into(),
            reason: "The Pi 1.9.0 boxed driver admits only the engine workspace server. Brokered capability servers are unsupported.".into(),
        })
    );

    provisional_office_refusals(&workspace, "pi-deepseek-flash", "pi");

    let bundle = workspace
        .compile(seat("researcher", "work"), &["researcher"])
        .unwrap();
    assert_eq!(
        pi_argv(&bundle),
        [
            "driver",
            "pi",
            "--",
            "--model",
            "deepseek/deepseek-flash",
            "--thinking",
            "high",
            "--allow-bash",
            "cargo,git",
        ]
    );
}

fn pi_argv(bundle: &Bundle) -> &[String] {
    let SeatBody::Invocation(Invocation::Single { candidates, .. }) = &bundle.seats["work"].body
    else {
        panic!("a single seat");
    };
    &candidates[0].argv[1..]
}

#[cfg(target_os = "linux")]
#[test]
fn pi_admits_cold_isolation_with_and_without_boxed_hands() {
    let workspace = provisional_workspace("pi", "pi-deepseek-flash");
    assert_eq!(chain(&si2(&workspace).unwrap()), ["pi-deepseek-flash"]);
    let boxed = boxed_pi_office(&workspace);
    assert_eq!(chain(&boxed), ["pi-deepseek-flash"]);
    assert_pi_boxed_argv(&boxed, "deepseek/deepseek-flash");
}

#[cfg(target_os = "linux")]
fn boxed_pi_office(workspace: &Workspace) -> Bundle {
    si2(boxed_office(workspace)).unwrap()
}

#[cfg(target_os = "linux")]
fn assert_pi_boxed_argv(bundle: &Bundle, pin: &str) {
    assert_eq!(
        pi_argv(bundle),
        ["driver", "pi", "--", "--model", pin, "--thinking", "high"]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn pi_ultra_office_compiles_only_with_boxed_hands() {
    for (alias, pin) in [
        ("pi-gemini-helium", "google-ai-ultra/gemini-helium"),
        ("pi-gemini4-carbon", "google-ai-ultra/gemini-4-carbon"),
    ] {
        let workspace = provisional_workspace("pi", alias);
        let refusal = si2(&workspace).unwrap_err();
        assert!(matches!(refusal, CompileError::Invalid(_)), "{refusal}");
        assert!(
            refusal
                .to_string()
                .contains(brokkr_protocol::adapter_data::PI_ULTRA_BOXING),
            "{refusal}"
        );
        let bundle = boxed_pi_office(&workspace);
        assert_eq!(chain(&bundle), [alias]);
        assert_pi_boxed_argv(&bundle, pin);
    }
}

#[test]
fn pi_ultra_inline_pin_refuses_unboxed_hands_at_compile_time() {
    let workspace = provisional_workspace("pi", "pi-gemini4-neon");
    let command = inline_on(
        "pi",
        "work",
        &[
            "--model",
            "google-ai-ultra/gemini-4-neon",
            "--thinking",
            "high",
        ],
    );
    let Err(CompileError::Invalid(words)) = workspace.compile(command, &[]) else {
        panic!("expected the inline boxing refusal");
    };
    assert_eq!(
        words,
        concat!(
            "seat 'work': pi's google-ai-ultra models require boxed hands (O1): ",
            "unboxed tools can read the refresh token and DPoP private key"
        )
    );
}

#[test]
fn pi_ultra_inline_pin_compiles_with_boxed_hands() {
    let workspace = Workspace::new();
    workspace.adapter(json!("fresh-1"));
    let mut command = inline_on(
        "pi",
        "work",
        &[
            "--model",
            "google-ai-ultra/gemini-4-neon",
            "--thinking",
            "high",
        ],
    );
    command["hands"] = json!("workspace");
    let bundle = workspace.compile(command, &[]).unwrap();
    let SeatBody::Invocation(Invocation::Single { written, .. }) = &bundle.seats["work"].body
    else {
        panic!("a single inline seat");
    };
    assert_eq!(
        &written[1..],
        [
            "driver",
            "pi",
            "--",
            "--model",
            "google-ai-ultra/gemini-4-neon",
            "--thinking",
            "high",
        ]
    );
}

#[test]
fn pi_ultra_aliases_record_the_third_party_pilot_end() {
    let path = shipped().join("docs/examples/adapters/pi.json");
    let adapter: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let models = adapter["models"].as_object().unwrap();
    let measured = models
        .values()
        .filter(|model| {
            model["id"]
                .as_str()
                .is_some_and(|id| id.starts_with("google-ai-ultra/"))
        })
        .map(|model| model["measured"].as_str().unwrap());
    assert_eq!(
        measured
            .map(|evidence| evidence.rsplit(". ").next().unwrap())
            .collect::<Vec<_>>(),
        ["Google's third-party pilot ends 2027-01-09."; 4]
    );
    assert_eq!(
        models["pi-gemini-helium"]["measured"].as_str().unwrap(),
        "docs/evidence/adapters/pi-cli-1-9-google-ai-ultra.md, the 2026-12-18 pi 1.10.0 addendum. This alias requires boxed hands. An unboxed seat needs a later, explicit operator grant because native read can reach the refresh token and DPoP private key. Google's third-party pilot ends 2027-01-09."
    );
}

#[test]
fn pi_ultra_model_evidence_requires_a_nonempty_string() {
    let workspace = provisional_workspace("pi", "pi-gemini4-hydrogen");
    let path = workspace.path("adapters/pi.json");
    let mut adapter: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    adapter["models"]["pi-gemini4-hydrogen"]["measured"] = json!(5);
    std::fs::write(&path, adapter.to_string()).unwrap();
    assert_eq!(
        invalid(&workspace),
        format!(
            "adapter 'pi' ({}) 'models.pi-gemini4-hydrogen' needs a non-empty string 'measured'",
            path.canonicalize().unwrap().display()
        )
    );
}

#[test]
fn a_qoder_seat_in_a_listed_office_launches_its_pin_effort_and_grants() {
    let workspace = qoder_workspace();
    let compiled = workspace.compile(seat("researcher", "work"), &["researcher"]);
    assert_eq!(
        qoder_argv(compiled),
        [
            "driver",
            "qoder",
            "--",
            "-m",
            "Fast",
            "--reasoning-effort",
            "high",
            "--allowed-tools",
            "Bash(cargo:*),Bash(git:*)",
        ]
    );
}

#[test]
fn a_qoder_seat_outside_the_listed_offices_or_at_a_gate_is_refused() {
    let workspace = qoder_workspace();
    provisional_office_refusals(&workspace, "qoder-fast", "qoder");
}

#[test]
fn muse_serves_only_provisional_work_in_a_listed_office() {
    let alias = "muse-spark-1-3";
    let workspace = provisional_workspace("muse", alias);
    provisional_office_refusals(&workspace, alias, "muse");
    let admitted = workspace
        .compile(seat("researcher", "work"), &["researcher"])
        .unwrap();
    assert_eq!(chain(&admitted), [alias]);
    let SeatBody::Invocation(Invocation::Single { candidates, .. }) = &admitted.seats["work"].body
    else {
        panic!("expected a single Muse seat");
    };
    assert_eq!(
        &candidates[0].argv[4..6],
        [brokkr_protocol::adapter_data::MUSE_BINARY_FLAG, "muse"]
    );
}

#[test]
fn muse_inline_dispatch_needs_an_office_even_without_the_adapter() {
    let workspace = Workspace::new();
    let raw = inline_on(
        "muse",
        "gate",
        &["--model", "muse-spark-1.3", "--reasoning-effort", "low"],
    );
    let refused = workspace.compile(raw, &["researcher"]).unwrap_err();
    assert!(matches!(
        refused,
        CompileError::Provisional(ProvisionalRefusal::InlineHarness { seat, harness })
            if seat == "work" && harness == "muse"
    ));
}

fn provisional_office_refusals(workspace: &Workspace, alias: &str, provider: &str) {
    let unlisted = workspace.refusal(seat("researcher", "work"), &["reviewer"]);
    assert_eq!(
        unlisted,
        ProvisionalRefusal::Unlisted {
            seat: "work".into(),
            link: 1,
            model: alias.into(),
            adapter: provider.into(),
            office: Some("researcher".into()),
        }
    );
    let gate = workspace.refusal(seat("researcher", "gate"), &["researcher"]);
    assert_eq!(
        gate,
        ProvisionalRefusal::Gate {
            seat: "work".into(),
            link: 1,
            model: alias.into(),
            adapter: provider.into(),
        }
    );
}

/// Qoder's example declares its five models provisional, none a judge,
/// every sentence of its own, and loads as the guide copies it.
#[test]
fn the_qoder_example_declares_five_provisional_models_and_no_judge() {
    let workspace = qoder_workspace();
    let adapters = Adapters::load(&workspace.path("adapters")).unwrap();
    let qoder = adapters.adapter("qoder").unwrap();
    let models: Vec<(&str, &str)> = qoder
        .models
        .iter()
        .map(|(alias, id)| (alias.as_str(), id.as_str()))
        .collect();
    assert_eq!(
        models,
        [
            ("qoder-deepseek4-pro", "DeepSeek-V4-Pro"),
            ("qoder-fast", "Fast"),
            ("qoder-glm53", "GLM-5.3"),
            ("qoder-kimi31-pro", "Kimi-K3.1-Pro"),
            ("qoder-qwen4-max", "Qwen4-Max"),
        ]
    );
    assert_eq!(
        qoder.provisional.iter().collect::<Vec<_>>(),
        qoder.models.keys().collect::<Vec<_>>()
    );
    assert_eq!(qoder.judges, Vec::<String>::new());
    // Its hands ride the engine's MCP file, which the driver writes, so the
    // fragment is empty, and it declares no notice and no harness (#1235).
    assert_eq!(qoder.hands, Some(Vec::new()));
    assert_eq!(qoder.hands_notice, None);
    assert_eq!(qoder.harness, Default::default());
}

/// Qoder's example declares its four measured MCP shapes on Linux on Qoder
/// CLI 1.1.95 (#1235, C3) and its two resume shapes measured on Qoder CLI
/// 1.2.1: unboxed and boxed work seats, each under its own hands and with
/// its own record_kinds declaration.
#[test]
fn the_qoder_example_declares_its_boxed_and_resume_shapes() {
    use crate::agents::{McpAxis, McpHands, McpHost, McpInvocation, McpSupport};
    let workspace = qoder_workspace();
    let adapters = Adapters::load(&workspace.path("adapters")).unwrap();
    let McpSupport::Declared { shapes, .. } = &adapters.adapter("qoder").unwrap().mcp else {
        panic!("declared MCP facts");
    };
    let measured = |axis: &McpAxis| matches!(axis, McpAxis::Measured { .. });
    let declared: Vec<_> = (shapes.iter())
        .map(|(shape, measurement)| {
            let axes = &measurement.isolation;
            let read = [
                &axes.ambient,
                &axes.native_write,
                &axes.store_read,
                &axes.process_read,
            ];
            let shape = (shape.invocation.clone(), shape.hands, shape.host);
            (shape, measurement.version.as_str(), read.map(measured))
        })
        .collect();
    let (cold, replacement) = (McpInvocation::Cold, McpInvocation::Replacement);
    let linux = McpHost::Linux;
    assert_eq!(
        declared,
        [
            ((cold.clone(), McpHands::Boxed, linux), "1.1.95", [true; 4]),
            (
                (cold, McpHands::NoHands, linux),
                "1.1.95",
                [true, false, false, false]
            ),
            (
                (replacement.clone(), McpHands::Boxed, linux),
                "1.1.95",
                [true; 4]
            ),
            (
                (replacement, McpHands::NoHands, linux),
                "1.1.95",
                [true, false, false, false]
            ),
            (
                (
                    McpInvocation::Resume("print-work-site".into()),
                    McpHands::NoHands,
                    linux
                ),
                "1.2.1",
                [true, false, false, false]
            ),
            (
                (
                    McpInvocation::Resume("print-work-site-boxed".into()),
                    McpHands::Boxed,
                    linux
                ),
                "1.2.1",
                [true; 4]
            ),
        ]
    );
}

#[test]
fn the_qoder_example_declares_record_kinds_and_both_resume_shapes() {
    let workspace = qoder_workspace();
    let adapters = Adapters::load(&workspace.path("adapters")).unwrap();
    let qoder = adapters.adapter("qoder").unwrap();
    let record_kinds = qoder.record_kinds.as_ref().expect("record_kinds declared");
    assert_eq!(record_kinds.transcript, "qoder-session");
    let root = record_kinds.root_session.as_ref().expect("root kind");
    assert_eq!(root.kind, "qoder-session");
    assert_eq!(
        root.resume_shape,
        ["print-work-site", "print-work-site-boxed"]
    );
    for (name, hands, boundary) in [
        ("print-work-site", "none", "not applicable"),
        ("print-work-site-boxed", "boxed", "namespace"),
    ] {
        let shape = qoder.resume.shape(name).unwrap();
        assert_eq!(
            shape.status,
            crate::agents::ResumeStatus::Supported,
            "{name}"
        );
        assert!(
            matches!(
                &shape.identity,
                crate::agents::ResumeIdentity::Measured {
                    version,
                    applies_to,
                    wrapper_digest: None,
                    semver_compatible: false,
                } if version == "1.2.1" && applies_to == "1.2.1"
            ),
            "{name}"
        );
        assert_eq!(
            (shape.boundaries.clone(), shape.hands.clone()),
            (vec![boundary.to_string()], hands.to_string()),
            "{name}"
        );
        assert_eq!(shape.classes, ["work"], "{name}");
        assert!(
            shape.evidence.interface.is_some()
                && shape.evidence.restrictions.is_some()
                && shape.evidence.root.is_some()
                && shape.evidence.accounting.is_some(),
            "{name}"
        );
    }
}

/// `workspace`'s copy of Qoder's example with its `mcp` shapes kept where
/// `keep` holds of a shape's invocation and hands.
#[cfg(target_os = "linux")]
fn qoder_shapes(workspace: &Workspace, keep: impl Fn(&str, &str) -> bool) -> &Workspace {
    let file = workspace.path("adapters/qoder.json");
    let mut adapter: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let shapes = adapter["mcp"]["shapes"].as_array_mut().unwrap();
    shapes.retain(|shape| {
        let invocation = match &shape["invocation"] {
            Value::String(word) => word.clone(),
            Value::Object(map) => map
                .get("resume")
                .and_then(Value::as_str)
                .map(|name| format!("resume:{name}"))
                .unwrap_or_default(),
            _ => String::new(),
        };
        let hands = shape["hands"].as_str().unwrap().to_string();
        keep(&invocation, &hands)
    });
    std::fs::write(file, adapter.to_string()).unwrap();
    workspace
}

/// `workspace` with its `researcher` office boxing its hands.
fn boxed_office(workspace: &Workspace) -> &Workspace {
    let office = workspace.path("agents/researcher.json");
    let mut body: Value = serde_json::from_slice(&std::fs::read(&office).unwrap()).unwrap();
    body["hands"] = json!("workspace");
    std::fs::write(office, body.to_string()).unwrap();
    workspace
}

/// The `researcher` work seat of `workspace` compiled beside an exec gate,
/// which serves no model, past the lifted fence.
fn si2(workspace: &Workspace) -> Result<Bundle, CompileError> {
    let exec = shipped().join("adapters/exec.json");
    std::fs::copy(exec, workspace.path("adapters/exec.json")).unwrap();
    let command = json!(["{brokkr}", "driver", "exec", "--", "true"]);
    let review = json!({"results": ["clean"], "driver": {"command": command}});
    let _lift = crate::capabilities::McpFence::lift();
    workspace.compile_beside(seat("researcher", "work"), review, &["researcher"])
}

/// [`si2`]'s refusal, which must be a capability refusal: its words.
fn si2_refusal(workspace: &Workspace) -> String {
    match si2(workspace) {
        Err(refused @ CompileError::Capability(_)) => refused.to_string(),
        other => panic!("not a capability refusal: {:?}", other.map(drop)),
    }
}

/// The typed SI2 cause the survey keeps for the `work` seat of the bundle
/// [`si2_refusal`] refused, read before the compile renders it to words
/// (#1224): the survey records every serving's verdict past the fence.
fn si2_cause(workspace: &Workspace) -> Option<StrictCause> {
    use crate::capabilities::{CapabilityContext, UNMAPPED};
    let shelves = crate::places::Shelves::default();
    let (_, resolved) =
        super::super::survey::composed(&workspace.path("bundle"), &shelves).unwrap();
    let law = RealmLaw {
        boundary: Boundary::Namespace,
        provisional_offices: vec!["researcher".into()],
    };
    let context = CapabilityContext::no_grants(UNMAPPED, workspace.dir.path());
    let roots = (workspace.path("agents"), workspace.path("adapters"));
    let at = (roots.0.as_path(), roots.1.as_path());
    let law = (None, None, law);
    let survey = super::super::survey::surveyed_for_tests(&resolved, at, law, &context);
    survey.unwrap().strict["work"][0].clone()
}

/// The one `qoder-fast` candidate's argv of `compiled`'s work seat, behind
/// the engine's executable.
fn qoder_argv(compiled: Result<Bundle, CompileError>) -> Vec<String> {
    let bundle = compiled.unwrap();
    assert_eq!(chain(&bundle), ["qoder-fast"]);
    let SeatBody::Invocation(Invocation::Single { candidates, .. }) = &bundle.seats["work"].body
    else {
        panic!("a single seat");
    };
    candidates[0].argv[1..].to_vec()
}

/// [`si2`]'s one candidate's argv ([`qoder_argv`]).
#[cfg(target_os = "linux")]
fn si2_argv(workspace: &Workspace) -> Vec<String> {
    qoder_argv(si2(workspace))
}

/// SI2 past the lifted fence on Linux (#1178, #1235), the one host the
/// record measured: the example's measured cold and replacement shapes
/// admit a work seat without hands and the same office boxing its hands,
/// each by its own hands' shapes, and every one of the four is needed.
#[cfg(target_os = "linux")]
#[test]
fn si2_admits_a_qoder_seat_without_hands_or_boxed_by_its_own_shapes() {
    let unboxed = si2_argv(&qoder_workspace());
    // The boxed seat's tools are dormant beside its hands: it carries no
    // grant of its own, so the driver's refusal of one never meets it.
    let boxed = si2_argv(boxed_office(&qoder_workspace()));
    assert_eq!(boxed, unboxed[..unboxed.len() - 2]);
    assert_eq!(
        boxed,
        [
            "driver",
            "qoder",
            "--",
            "-m",
            "Fast",
            "--reasoning-effort",
            "high"
        ]
    );
    for office in ["unboxed", "boxed"] {
        let hands = if office == "boxed" { "boxed" } else { "none" };
        let resume = if office == "boxed" {
            "print-work-site-boxed"
        } else {
            "print-work-site"
        };
        for missing in ["cold", "replacement", resume] {
            let workspace = qoder_workspace();
            if office == "boxed" {
                boxed_office(&workspace);
            }
            let kept = |invocation: &str, kind: &str| {
                !(kind == hands
                    && (invocation == missing || invocation == format!("resume:{missing}")))
            };
            assert_eq!(
                si2_refusal(qoder_shapes(&workspace, kept)),
                format!(
                    "bundle: seat 'work' (office 'researcher') in realm '<unmapped>': provider \
                     'qoder' has no measured strict MCP configuration for '{missing}'"
                ),
                "{office}"
            );
        }
    }
}

/// A boxed qoder seat is held to decision 0075 ruling 5 as an unboxed one
/// is (#1235, C8): refused at a gate, and outside the listed offices.
#[test]
fn a_boxed_qoder_seat_outside_the_listed_offices_or_at_a_gate_is_refused() {
    let workspace = qoder_workspace();
    boxed_office(&workspace);
    let unlisted = workspace.refusal(seat("researcher", "work"), &["reviewer"]);
    assert!(
        matches!(&unlisted, ProvisionalRefusal::Unlisted { model, .. } if model == "qoder-fast"),
        "{unlisted:?}"
    );
    let gate = workspace.refusal(seat("researcher", "gate"), &["researcher"]);
    assert!(
        matches!(&gate, ProvisionalRefusal::Gate { model, .. } if model == "qoder-fast"),
        "{gate:?}"
    );
}

/// `workspace`'s copy of Qoder's example with every shape measured on
/// `host`.
fn qoder_hosted<'a>(workspace: &'a Workspace, host: &str) -> &'a Workspace {
    let file = workspace.path("adapters/qoder.json");
    let mut adapter: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    for shape in adapter["mcp"]["shapes"].as_array_mut().unwrap() {
        shape["measured_on"]["host"] = json!(host);
    }
    std::fs::write(file, adapter.to_string()).unwrap();
    workspace
}

/// Under the standing fence, macOS's production fence, which keeps every
/// other harness's SI2 verdict on its record (#1235, D2; decision 0115): a
/// boxed qoder seat on a host its adapter declares no shape for is refused
/// when the bundle compiles, in the words a missing measured shape draws
/// past the lifted fence, and on the host its shapes are measured on it
/// compiles. The same seat without hands still waits on the fence.
#[test]
fn the_standing_fence_refuses_a_boxed_qoder_seat_on_a_host_with_no_measured_shape() {
    let (here, other) = match cfg!(target_os = "macos") {
        true => ("macos", "linux"),
        false => ("linux", "macos"),
    };
    let compiled = |host: &str, boxed: bool| {
        let workspace = qoder_workspace();
        qoder_hosted(&workspace, host);
        if boxed {
            boxed_office(&workspace);
        }
        workspace.compile(seat("researcher", "work"), &["researcher"])
    };
    match compiled(other, true) {
        Err(refused @ CompileError::Capability(_)) => assert_eq!(
            refused.to_string(),
            "bundle: seat 'work' (office 'researcher') in realm '<unmapped>': provider 'qoder' \
             has no measured strict MCP configuration for 'cold'"
        ),
        other => panic!("not a capability refusal: {:?}", other.map(drop)),
    }
    assert_eq!(qoder_argv(compiled(here, true))[..2], ["driver", "qoder"]);
    assert_eq!(qoder_argv(compiled(other, false))[..2], ["driver", "qoder"]);
}

/// SI2 past the lifted fence on macOS (#1178; decision 0063): the record
/// measured Linux only, so the same seat's cold shape is absent there, as
/// a Linux shape removed is above, and it is a capability refusal.
#[cfg(target_os = "macos")]
#[test]
fn si2_refuses_a_qoder_seat_on_macos_where_nothing_is_measured() {
    assert_eq!(
        si2_refusal(&qoder_workspace()),
        "bundle: seat 'work' (office 'researcher') in realm '<unmapped>': provider 'qoder' has \
         no measured strict MCP configuration for 'cold'"
    );
}

/// A workspace that loads Agy's example adapter as the guide tells an
/// operator to copy it in (#1200), with a `researcher` office hiring
/// `agy-neon` at `xhigh` with two grants.
fn agy_workspace() -> Workspace {
    let workspace = Workspace::new();
    let adapter = "adapters/agy.json";
    let example = shipped().join("docs/examples").join(adapter);
    std::fs::copy(example, workspace.path(adapter)).unwrap();
    let charter = workspace.path("agents/charters/researcher.md");
    std::fs::write(charter, "# an agy charter\n").unwrap();
    let office = json!({
        "description": "an agy office", "charter": "charters/researcher.md",
        "models": ["agy-neon"], "efforts": {"agy-neon": "xhigh"},
        "tools": {"allow": ["git", "gh-pr-view"]},
    });
    let path = workspace.path("agents/researcher.json");
    std::fs::write(path, office.to_string()).unwrap();
    workspace
}

#[test]
fn an_agy_seat_in_a_listed_office_launches_its_pin_effort_and_rules() {
    let workspace = agy_workspace();
    let compiled = workspace.compile(seat("researcher", "work"), &["researcher"]);
    let tail = ["--allow", "command(git),command(gh pr view)"];
    assert_agy_neon_launch(&compiled.unwrap(), &tail);
}

/// `bundle`'s one `work` seat is `agy-neon` alone, launched as the driver
/// with its pin, its effort and `tail`.
fn assert_agy_neon_launch(bundle: &Bundle, tail: &[&str]) {
    assert_eq!(chain(bundle), ["agy-neon"]);
    let SeatBody::Invocation(Invocation::Single { candidates, .. }) = &bundle.seats["work"].body
    else {
        panic!("one agy seat");
    };
    let head = [
        "driver",
        "agy",
        "--",
        "--model",
        "gemini-4-neon",
        "--effort",
        "xhigh",
    ];
    assert_eq!(candidates[0].argv[1..], [&head[..], tail].concat());
}

/// [`agy_workspace`] with its `researcher` office hiring `model` alone at
/// `effort`.
fn agy_office_with_effort(model: &str, effort: &str) -> Workspace {
    let workspace = agy_workspace();
    let office = workspace.path("agents/researcher.json");
    let mut hired: Value = serde_json::from_slice(&std::fs::read(&office).unwrap()).unwrap();
    hired["models"] = json!([model]);
    hired["efforts"] = json!({ model: effort });
    std::fs::write(office, hired.to_string()).unwrap();
    workspace
}

/// [`agy_workspace`] with its `researcher` office hiring `model` alone, at
/// `high`, an effort every agy model takes.
fn agy_office(model: &str) -> Workspace {
    agy_office_with_effort(model, "high")
}

/// Decision 0021's addendum of 2026-11-22 (#1252), #1382 and #1563: every
/// promoted agy model holds a work office the realm does not list. The
/// provisional `agy-helium` is held to the operator's list instead.
#[test]
fn every_promoted_agy_model_holds_an_office_no_provisional_list_names() {
    for model in [
        "agy-carbon",
        "agy-claude-opus",
        "agy-claude-sonnet",
        "agy-hydrogen",
        "agy-neon",
    ] {
        let workspace = agy_office(model);
        let compiled = workspace.compile(seat("researcher", "work"), &[]);
        assert_eq!(chain(&compiled.unwrap()), [model]);
    }
}

/// #1382: the two Claude 5.5 aliases compose `brokkr driver agy` launches for
/// each of their three measured efforts (`low`, `medium`, `high`).
#[test]
fn the_agy_claude_models_launch_at_their_three_measured_efforts() {
    for (alias, slug) in [
        ("agy-claude-opus", "claude-opus-5-5"),
        ("agy-claude-sonnet", "claude-sonnet-5-5"),
    ] {
        assert_agy_model_launches(alias, slug, &["low", "medium", "high"], &[]);
    }
}

/// Each of `efforts` composes `alias` to `slug`'s concrete model in a work
/// seat of `offices`, carrying the office's two grants.
fn assert_agy_model_launches(alias: &str, slug: &str, efforts: &[&str], offices: &[&str]) {
    for effort in efforts {
        let workspace = agy_office_with_effort(alias, effort);
        let bundle = workspace
            .compile(seat("researcher", "work"), offices)
            .unwrap();
        assert_eq!(chain(&bundle), [alias]);
        let SeatBody::Invocation(Invocation::Single { candidates, .. }) =
            &bundle.seats["work"].body
        else {
            panic!("one agy seat");
        };
        assert_eq!(
            candidates[0].argv[1..],
            [
                "driver",
                "agy",
                "--",
                "--model",
                slug,
                "--effort",
                effort,
                "--allow",
                "command(git),command(gh pr view)",
            ]
        );
    }
}

/// Decision 0021's addendum (#1252), #1382 and #1563: Neon and Carbon are agy's
/// judges, so a gate seats either, while Hydrogen, Claude Opus and Claude
/// Sonnet draw the refusal of a promoted model outside `judges` (decision 0041
/// ruling 3). The provisional `agy-helium` draws the tier's gate refusal
/// instead (decision 0075 ruling 5), tested beside its measured launch.
#[test]
fn an_agy_gate_seats_neon_and_carbon_and_refuses_its_other_models_as_no_judge() {
    for judge in ["agy-neon", "agy-carbon"] {
        let workspace = agy_office(judge);
        let compiled = workspace.compile(seat("researcher", "gate"), &[]);
        assert_eq!(chain(&compiled.unwrap()), [judge]);
    }
    for model in ["agy-hydrogen", "agy-claude-opus", "agy-claude-sonnet"] {
        let workspace = agy_office(model);
        let refused = workspace.compile(seat("researcher", "gate"), &[]);
        let Err(CompileError::Invalid(words)) = refused else {
            panic!("not a judges refusal: {:?}", refused.map(drop));
        };
        assert_eq!(
            words,
            format!(
                "seat 'work' gate link 1 names model '{model}', which driver 'agy' does not \
                 declare in 'judges' (decision 0041 ruling 3 — an absent declaration is empty)"
            )
        );
    }
}

/// Agy's example maps six aliases to their base slugs — three Gemini 4 models
/// holding decision 0021's promotion ruling (#1252, after Argon left Antigravity
/// CLI 1.5.30 in #1563), two Claude 5.5 work models without a promotion ruling
/// (#1382), and the provisional Gemini Helium model (`agy-helium`, decision
/// 0075 ruling 5) — with Carbon and Neon its judges, and hands that ride no
/// argument (#1224): the engine HOME's document carries the server.
#[test]
fn the_agy_example_maps_six_aliases_one_provisional_two_judges_and_argumentless_hands() {
    let workspace = agy_workspace();
    let loaded = Adapters::load(&workspace.path("adapters")).unwrap();
    let agy = loaded.adapter("agy").unwrap();
    let slugs: Vec<(&str, &str)> = (agy.models.iter())
        .map(|(alias, slug)| (alias.as_str(), slug.as_str()))
        .collect();
    let expected = [
        ("agy-carbon", "gemini-4-carbon"),
        ("agy-claude-opus", "claude-opus-5-5"),
        ("agy-claude-sonnet", "claude-sonnet-5-5"),
        ("agy-helium", "gemini-helium"),
        ("agy-hydrogen", "gemini-4-hydrogen"),
        ("agy-neon", "gemini-4-neon"),
    ];
    assert_eq!(slugs, expected);
    assert_eq!(
        agy.provisional
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["agy-helium"]
    );
    assert_eq!(
        agy.efforts,
        ["low", "medium", "high", "xhigh"],
        "Antigravity CLI 1.6.1 refuses max for gemini-helium"
    );
    assert_eq!(agy.trust_tier, TrustTier::Trusted);
    assert_eq!(agy.judges, ["agy-carbon", "agy-neon"]);
    assert_eq!(agy.hands, Some(Vec::new()));
    assert_eq!(agy.hands_notice, None);
}

/// Agy's provisional `agy-helium` (decision 0075 ruling 5): it compiles as a
/// work seat only in an office `provisional_offices` lists, never at a gate,
/// and composes `--model gemini-helium --effort <level>` for each of Antigravity
/// CLI 1.6.1's four measured levels (`low`, `medium`, `high`, `xhigh`).
#[test]
fn agy_helium_is_provisional_and_launches_its_four_measured_efforts() {
    let workspace = agy_office("agy-helium");
    provisional_office_refusals(&workspace, "agy-helium", "agy");
    assert_agy_model_launches(
        "agy-helium",
        "gemini-helium",
        &["low", "medium", "high", "xhigh"],
        &["researcher"],
    );
}

/// `workspace`'s copy of Agy's example with the `mcp` shapes of `hands`
/// for `missing` (cold, replacement, or a resume shape name) taken out.
#[cfg(target_os = "linux")]
fn agy_without_shape<'w>(workspace: &'w Workspace, missing: &str, hands: &str) -> &'w Workspace {
    let path = workspace.path("adapters/agy.json");
    let mut example: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let declared = example["mcp"]["shapes"].as_array_mut().unwrap();
    declared.retain(|declared| {
        let matches_inv = declared["invocation"] == missing
            || declared["invocation"].get("resume").and_then(Value::as_str) == Some(missing);
        !matches_inv || declared["hands"] != hands
    });
    std::fs::write(path, example.to_string()).unwrap();
    workspace
}

/// SI2 past the lifted fence on Linux (#1200, #1227 slice 3), the one host
/// the record measured: the example's cold, replacement and `stream-work-site`
/// resume shapes without hands admit an unboxed work seat, and each is needed.
#[cfg(target_os = "linux")]
#[test]
fn si2_admits_an_agy_seat_without_hands_on_its_measured_shapes() {
    assert_eq!(chain(&si2(&agy_workspace()).unwrap()), ["agy-neon"]);
    for missing in ["cold", "replacement", "stream-work-site"] {
        let workspace = agy_workspace();
        let refused = si2_refusal(agy_without_shape(&workspace, missing, "none"));
        let cause = agy_unmeasured(missing);
        assert_eq!(si2_cause(&workspace), Some(cause.clone()), "{missing}");
        assert_eq!(refused, format!("{SI2_WORK_SEAT}: {cause}"));
    }
    // Unboxed work seat does not need the boxed resume row (S5).
    let workspace = agy_workspace();
    assert_eq!(
        chain(
            &si2(agy_without_shape(
                &workspace,
                "stream-work-site-boxed",
                "boxed"
            ))
            .unwrap()
        ),
        ["agy-neon"]
    );
}

/// Who an SI2 refusal of the `researcher` work seat names.
const SI2_WORK_SEAT: &str = "bundle: seat 'work' (office 'researcher') in realm '<unmapped>'";

/// The SI2 cause of agy's `shape` left unmeasured.
fn agy_unmeasured(shape: &str) -> StrictCause {
    StrictCause::Unmeasured {
        provider: "agy".into(),
        shape: shape.into(),
    }
}

/// The operator's words for agy's unmeasured shape, pinned once for every
/// agy SI2 test here, on both hosts.
#[test]
fn an_unmeasured_agy_shape_names_its_provider_and_shape() {
    assert_eq!(
        agy_unmeasured("cold").to_string(),
        "provider 'agy' has no measured strict MCP configuration for 'cold'"
    );
}

/// [`agy_workspace`] with its `researcher` office, which grants two tools,
/// boxing its hands (#1224).
fn boxed_agy_workspace() -> Workspace {
    let workspace = agy_workspace();
    let office = workspace.path("agents/researcher.json");
    let mut hired: Value = serde_json::from_slice(&std::fs::read(&office).unwrap()).unwrap();
    hired["hands"] = json!("workspace");
    std::fs::write(office, hired.to_string()).unwrap();
    workspace
}

/// B7 of #1224 on Linux, past the lifted fence: an agy seat at a site that
/// boxes its hands compiles for a work office the realm lists, carrying its
/// pin and effort and none of the office's grants, which brokkr driver agy
/// would refuse beside boxed hands; the hands ride no argument.
#[cfg(target_os = "linux")]
#[test]
fn si2_admits_a_boxed_agy_work_seat_in_a_listed_office() {
    assert_agy_neon_launch(&si2(&boxed_agy_workspace()).unwrap(), &[]);
}

/// A boxed agy seat on Neon, a judge since decision 0021's addendum of
/// 2026-11-22, holds a gate, and is refused where the adapter does not
/// declare the boxed shape measured.
#[cfg(target_os = "linux")]
#[test]
fn a_boxed_agy_seat_holds_a_gate_and_is_refused_on_an_undeclared_shape() {
    let workspace = boxed_agy_workspace();
    let gate = workspace.compile(seat("researcher", "gate"), &[]);
    assert_eq!(chain(&gate.unwrap()), ["agy-neon"]);
    for missing in ["cold", "replacement", "stream-work-site-boxed"] {
        let workspace = boxed_agy_workspace();
        let refused = si2_refusal(agy_without_shape(&workspace, missing, "boxed"));
        let cause = agy_unmeasured(missing);
        assert_eq!(si2_cause(&workspace), Some(cause.clone()), "{missing}");
        assert_eq!(refused, format!("{SI2_WORK_SEAT}: {cause}"));
    }
    // Boxed work seat does not need the unboxed resume row (S5).
    let workspace = boxed_agy_workspace();
    assert_agy_neon_launch(
        &si2(agy_without_shape(&workspace, "stream-work-site", "none")).unwrap(),
        &[],
    );
}

/// SI2 past the lifted fence on macOS (#1200; decision 0063): the record
/// measured Linux only, so the seat's cold shape is unmeasured there, and
/// it is a capability refusal.
#[cfg(target_os = "macos")]
#[test]
fn si2_refuses_an_agy_seat_on_macos_where_nothing_is_measured() {
    let workspace = agy_workspace();
    let refused = si2_refusal(&workspace);
    let cause = agy_unmeasured("cold");
    assert_eq!(si2_cause(&workspace), Some(cause.clone()));
    assert_eq!(refused, format!("{SI2_WORK_SEAT}: {cause}"));
}

/// The adapter fixture as every load refusal names it.
fn adapter_file(workspace: &Workspace) -> String {
    let path = workspace.path("adapters/newcomer.json");
    format!(
        "adapter 'newcomer' ({})",
        path.canonicalize().unwrap().display()
    )
}

/// What loading the fixture's adapters refuses, as the variant carries it.
fn invalid(workspace: &Workspace) -> String {
    match Adapters::load(&workspace.path("adapters")) {
        Err(LibraryError::Invalid(message)) => message,
        other => panic!("expected an invalid adapter, got {other:?}"),
    }
}

fn shipped() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every model shipped today is promoted, so the check can refuse no
/// shipped recipe: each compiles as it did, with no office listed.
#[test]
fn every_shipped_model_is_promoted_and_every_shipped_recipe_still_compiles() {
    clean_git_config!();
    let root = shipped();
    let adapters = Adapters::load(&root.join("adapters")).unwrap();
    for adapter in adapters.providers() {
        assert_eq!(
            adapter.provisional,
            Default::default(),
            "{}",
            adapter.provider
        );
    }
    assert_every_shipped_compiles(&root.join("adapters"));
}

/// The removal control the test above stands on: mark the model a
/// shipped recipe pins provisional, in a copy of the shipped adapters,
/// and that recipe is refused at its first site.
#[test]
fn a_shipped_recipe_is_refused_once_a_model_it_hires_turns_provisional() {
    clean_git_config!();
    let root = shipped();
    let copy = shipped_adapters_with(|adapter| {
        if adapter["provider"] == "claude" {
            // Fast's smith leads with Opus, its base's chain, since
            // decision 0087 ruling 2.
            let id = adapter["models"]["opus"].clone();
            adapter["models"]["opus"] = json!({"id": id, "tier": "provisional"});
        }
    });
    let fast = Bundle::compile_under(
        &root.join("recipes/fast"),
        &root.join("agents"),
        copy.path(),
        Boundary::Namespace,
    );
    match fast {
        Err(CompileError::Provisional(refusal)) => assert_eq!(
            refusal,
            ProvisionalRefusal::Unlisted {
                seat: "implement".into(),
                link: 1,
                model: "opus".into(),
                adapter: "claude".into(),
                // Fast's smith is a library office since #360.
                office: Some("fast-implementer".into()),
            }
        ),
        other => panic!("expected a provisional refusal, got {other:?}"),
    }
}

/// The #487 landing's C2 on the shipped tree: once a model is declared
/// provisional, every inline pin is judged against its adapter's declared
/// ids, so a recipe pinning an id its adapter does not declare stops
/// compiling. Marking a dsh model no shipped recipe hires provisional
/// leaves every shipped recipe compiling: each inline pin names a
/// declared id, the dsh lanes `spark-glm/GLM-5.3-Flash-EXL3` (#532).
#[test]
fn every_shipped_recipe_compiles_beside_a_provisional_model_it_does_not_hire() {
    clean_git_config!();
    let copy = shipped_adapters_with(|adapter| {
        if adapter["provider"] == "dsh" {
            let id = adapter["models"]["studio-pro"].clone();
            adapter["models"]["studio-pro"] = json!({"id": id, "tier": "provisional"});
        }
    });
    assert_every_shipped_compiles(copy.path());
}

/// A copy of the shipped adapters, each edited by `edit`.
fn shipped_adapters_with(edit: impl Fn(&mut Value)) -> tempfile::TempDir {
    let copy = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(shipped().join("adapters")).unwrap() {
        let path = entry.unwrap().path();
        let mut adapter: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        edit(&mut adapter);
        std::fs::write(
            copy.path().join(path.file_name().unwrap()),
            adapter.to_string(),
        )
        .unwrap();
    }
    copy
}

/// Every shipped bundle and recipe, at least the seventeen shipped today,
/// compiles against `adapters`.
fn assert_every_shipped_compiles(adapters: &Path) {
    let compiled = shipped_compiles(adapters);
    assert!(compiled.len() >= 17, "{compiled:?}");
    for (path, result) in compiled {
        assert_eq!(result, Ok(()), "{path}");
    }
}

/// Each shipped bundle and recipe compiled against `adapters`, in no
/// realm and listing no provisional office.
fn shipped_compiles(adapters: &Path) -> Vec<(String, Result<(), String>)> {
    let root = shipped();
    let listed = |kind: &'static str| {
        let entries = std::fs::read_dir(root.join(kind)).unwrap();
        entries.map(move |entry| (kind, entry.unwrap().path()))
    };
    let mut compiled: Vec<_> = listed("recipes")
        .filter(|(_, dir)| dir.join("bundle.json").is_file())
        .map(|(kind, dir)| {
            let name = dir.file_name().unwrap().to_string_lossy().to_string();
            let outcome =
                Bundle::compile_under(&dir, &root.join("agents"), adapters, Boundary::Namespace);
            (
                format!("{kind}/{name}"),
                outcome.map(drop).map_err(|e| e.to_string()),
            )
        })
        .collect();
    compiled.sort();
    compiled
}

const OPENCODE_ALIAS: &str = "opencode-qwen4-max";

fn example_workspace(provider: &str, alias: &str, hands: bool) -> Workspace {
    let workspace = Workspace::new();
    let file = format!("adapters/{provider}.json");
    let example = shipped().join("docs/examples").join(&file);
    std::fs::copy(example, workspace.path(&file)).unwrap();
    workspace.agent("researcher", &[alias]);
    let path = workspace.path("agents/researcher.json");
    let mut agent: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    agent["efforts"] = json!({(alias): "high"});
    agent["tools"] = json!({"allow": ["cargo", "gh-pr-view"]});
    if hands {
        agent["hands"] = json!("workspace");
    }
    std::fs::write(path, agent.to_string()).unwrap();
    workspace
}

fn example_argv(workspace: &Workspace) -> Vec<String> {
    let bundle = workspace
        .compile(seat("researcher", "work"), &["researcher"])
        .unwrap();
    let SeatBody::Invocation(Invocation::Single { candidates, .. }) = &bundle.seats["work"].body
    else {
        panic!("one candidate");
    };
    candidates[0].argv.clone()
}

#[test]
fn the_opencode_example_serves_only_listed_work_offices() {
    let workspace = example_workspace("opencode", OPENCODE_ALIAS, false);
    let adapters = Adapters::load(&workspace.path("adapters")).unwrap();
    let opencode = adapters.adapter("opencode").unwrap();
    assert_eq!(opencode.models.len(), 8);
    for (alias, pin) in [
        ("opencode-gemini4-neon", "google-ai-plan/gemini-4-neon"),
        ("opencode-gemini4-carbon", "google-ai-plan/gemini-4-carbon"),
        (
            "opencode-gemini4-hydrogen",
            "google-ai-plan/gemini-4-hydrogen",
        ),
        ("opencode-gemini-helium", "google-ai-plan/gemini-helium"),
    ] {
        assert_eq!(opencode.models[alias], pin);
    }
    assert_eq!(
        opencode.provisional.iter().collect::<Vec<_>>(),
        opencode.models.keys().collect::<Vec<_>>()
    );
    assert_eq!(opencode.judges, Vec::<String>::new());
    assert_eq!(opencode.hands, Some(Vec::new()));

    assert_eq!(
        example_argv(&workspace)[1..],
        [
            "driver",
            "opencode",
            "--",
            "-m",
            "alibaba-token-plan/qwen4-max",
            "--variant",
            "high",
            "--brokkr-bash-globs",
            "cargo *,gh pr view *",
        ]
    );

    provisional_office_refusals(&workspace, OPENCODE_ALIAS, "opencode");
}

#[cfg(target_os = "linux")]
fn assert_boxed_hands_argv(workspace: &Workspace, provider: &str, tail: &[&str]) {
    let compiled = si2(workspace).unwrap();
    let SeatBody::Invocation(Invocation::Single { candidates, .. }) = &compiled.seats["work"].body
    else {
        panic!("one candidate");
    };
    assert_eq!(
        crate::bundle::mcp::McpIntent::of_candidate(&candidates[0]),
        Some(crate::bundle::mcp::McpIntent::Hands)
    );
    let mut expected = vec!["driver", provider, "--"];
    expected.extend_from_slice(tail);
    assert_eq!(candidates[0].argv[1..], expected[..]);
}

#[cfg(target_os = "linux")]
fn assert_boxed_opencode_argv(workspace: &Workspace, concrete: &str) {
    assert_boxed_hands_argv(
        workspace,
        "opencode",
        &["-m", concrete, "--variant", "high"],
    );
}

#[cfg(target_os = "linux")]
#[test]
fn si2_admits_opencode_in_the_boxed_shape_without_native_grants() {
    let workspace = example_workspace("opencode", OPENCODE_ALIAS, true);
    assert_boxed_opencode_argv(&workspace, "alibaba-token-plan/qwen4-max");
}

#[cfg(target_os = "linux")]
#[test]
fn opencode_ultra_office_compiles_only_with_boxed_hands() {
    for (alias, concrete) in [
        ("opencode-gemini4-carbon", "google-ai-plan/gemini-4-carbon"),
        ("opencode-gemini-helium", "google-ai-plan/gemini-helium"),
    ] {
        let unboxed = example_workspace("opencode", alias, false);
        let refusal = si2(&unboxed).unwrap_err();
        assert!(matches!(refusal, CompileError::Invalid(_)), "{refusal}");
        assert!(
            refusal
                .to_string()
                .contains(brokkr_protocol::adapter_data::OPENCODE_ULTRA_BOXING),
            "{refusal}"
        );
        let boxed = example_workspace("opencode", alias, true);
        assert_boxed_opencode_argv(&boxed, concrete);
    }
}

#[test]
fn opencode_ultra_inline_pin_refuses_unboxed_hands_at_compile_time() {
    for flag in ["-m", "--model"] {
        let workspace = example_workspace("opencode", "opencode-gemini4-neon", false);
        let command = inline_on(
            "opencode",
            "work",
            &[flag, "google-ai-plan/gemini-4-neon", "--variant", "high"],
        );
        let Err(CompileError::Invalid(words)) = workspace.compile(command, &[]) else {
            panic!("expected the inline boxing refusal for {flag}");
        };
        assert_eq!(
            words,
            format!(
                "seat 'work': {}",
                brokkr_protocol::adapter_data::OPENCODE_ULTRA_BOXING
            )
        );
    }
}

#[test]
fn the_grok_example_is_provisional_and_never_admits_a_gate() {
    let workspace = example_workspace("grok", "grok-47", false);
    let adapters = Adapters::load(&workspace.path("adapters")).unwrap();
    let grok = adapters.adapter("grok").unwrap();
    assert_eq!(
        grok.models
            .iter()
            .map(|(alias, id)| (alias.as_str(), id.as_str()))
            .collect::<Vec<_>>(),
        [
            ("grok-45", "grok-4.5"),
            ("grok-46", "grok-4.6"),
            ("grok-47", "grok-4.7"),
            ("grok-47-fast", "grok-4.7-build-fast"),
        ],
    );
    assert_eq!(
        grok.provisional.iter().collect::<Vec<_>>(),
        grok.models.keys().collect::<Vec<_>>()
    );
    assert_eq!(grok.judges, Vec::<String>::new());
    assert_eq!(grok.hands, Some(Vec::new()));
    assert_eq!(grok.trust_tier, TrustTier::Untrusted);
    assert_eq!(
        example_argv(&workspace)[1..],
        [
            "driver",
            "grok",
            "--",
            "-m",
            "grok-4.7",
            "--reasoning-effort",
            "high",
            "--allow-bash",
            "cargo,gh pr view",
        ]
    );
    provisional_office_refusals(&workspace, "grok-47", "grok");
}

#[cfg(target_os = "linux")]
#[test]
fn si2_admits_grok_in_the_boxed_shape_without_native_grants() {
    let workspace = example_workspace("grok", "grok-47", true);
    assert_boxed_hands_argv(
        &workspace,
        "grok",
        &["-m", "grok-4.7", "--reasoning-effort", "high"],
    );
}

#[test]
fn grok_inline_requires_an_office_even_without_a_grok_adapter() {
    let workspace = Workspace::new();
    let work = inline_on(
        "grok",
        "work",
        &["-m", "grok-4.7", "--reasoning-effort", "high"],
    );
    assert_eq!(
        workspace.refusal(work, &["researcher"]),
        ProvisionalRefusal::InlineHarness {
            seat: "work".into(),
            harness: "grok".into()
        }
    );
}

#[test]
fn a_grok_adapter_cannot_promote_its_models_or_advertise_judges() {
    let workspace = example_workspace("grok", "grok-47", false);
    let path = workspace.path("adapters/grok.json");
    let full: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for field in ["models", "judges"] {
        let mut adapter = full.clone();
        if field == "models" {
            adapter["models"]["grok-47"] = json!("grok-4.7");
        } else {
            adapter["judges"] = json!(["grok-47"]);
        }
        std::fs::write(&path, adapter.to_string()).unwrap();
        assert!(
            matches!(Adapters::load(&workspace.path("adapters")),
            Err(LibraryError::Invalid(reason)) if reason.ends_with(
                "dispatches 'grok', which requires every model to be provisional and judges to be empty"
            )),
            "{field}"
        );
    }
}

fn vibe_workspace(hands: bool) -> Workspace {
    let workspace = Workspace::new();
    let file = workspace.path("adapters/vibe.json");
    let example = shipped().join("docs/examples/adapters/vibe.json");
    std::fs::copy(example, &file).unwrap();
    let mut body = json!({
        "description": "a fixture office",
        "charter": "charters/researcher.md",
        "models": ["vibe-mistral-large-4"],
        "efforts": {"vibe-mistral-large-4": "high"},
    });
    if hands {
        body["hands"] = json!("workspace");
    }
    write_office(&workspace, &body);
    workspace
}

#[test]
fn the_vibe_example_is_provisional_with_boxed_hands_and_listed_work_offices() {
    let workspace = vibe_workspace(false);
    let adapters = Adapters::load(&workspace.path("adapters")).unwrap();
    let vibe = adapters.adapter("vibe").unwrap();
    assert_eq!(
        vibe.models
            .iter()
            .map(|(alias, id)| (alias.as_str(), id.as_str()))
            .collect::<Vec<_>>(),
        [
            ("vibe-mistral-5-flash", "mistral-5-0-flash"),
            ("vibe-mistral-5-nano", "mistral-5-0-nano"),
            ("vibe-mistral-large-4", "mistral-large-4-0"),
        ],
    );
    assert_eq!(
        vibe.provisional.iter().collect::<Vec<_>>(),
        vibe.models.keys().collect::<Vec<_>>()
    );
    assert_eq!(vibe.judges, Vec::<String>::new());
    assert_eq!(vibe.hands, Some(Vec::new()));
    assert_eq!(vibe.trust_tier, TrustTier::Untrusted);
    assert_eq!(
        example_argv(&workspace)[1..],
        [
            "driver",
            "vibe",
            "--",
            "--model",
            "mistral-large-4-0",
            "--thinking",
            "high",
        ]
    );
    provisional_office_refusals(&workspace, "vibe-mistral-large-4", "vibe");
}

#[cfg(target_os = "linux")]
#[test]
fn si2_admits_vibe_in_the_boxed_shape_without_native_grants() {
    let workspace = vibe_workspace(true);
    assert_boxed_hands_argv(
        &workspace,
        "vibe",
        &["--model", "mistral-large-4-0", "--thinking", "high"],
    );
}
