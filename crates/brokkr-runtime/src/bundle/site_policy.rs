use super::*;

/// A site's decision-0021 class, as written. ABSENT is `Work`: the
/// division is a declaration, and a site that declares nothing claims no
/// judging authority, so nothing about it is being trusted. A class the
/// vocabulary does not name is a refusal, in the manner of an unknown
/// aggregate — the closed vocabularies of this engine all fail the same
/// way.
pub(super) fn parse_class(what: &str, raw: &Value) -> Result<SeatClass, CompileError> {
    let Some(declared) = raw.get("class") else {
        return Ok(SeatClass::Work);
    };
    declared.as_str().and_then(SeatClass::parse).ok_or_else(|| {
        CompileError::Invalid(format!(
            "seat '{what}' has unknown class {declared}; known: work, gate \
             (decision 0021 ruling 1) — an undeclared site is work"
        ))
    })
}

/// The bundle's egress minimum (decision 0036 ruling 4): the class a
/// seat's resolved route must MEET before that seat may declare secret
/// bindings. It is the operator's bar, ruled per bundle, and an absent
/// one is `contracted` — exactly what the superseded `binding_grant:
/// true` meant — so every bundle on disk keeps its present behaviour and
/// its present digest. Read whether or not this bundle turns out to need
/// the adapters: a bar written in a vocabulary this engine does not
/// speak is a refusal wherever it is written, never a silent default.
pub(super) fn parse_egress_minimum(config: &Value) -> Result<EgressClass, CompileError> {
    let Some(declared) = config.get("egress_minimum") else {
        return Ok(crate::capabilities::ABSENT_EGRESS_MINIMUM);
    };
    declared
        .as_str()
        .and_then(EgressClass::parse)
        .ok_or_else(|| {
            CompileError::Invalid(format!(
                "bundle 'egress_minimum' is {declared}; the egress vocabulary is \
                 closed — {} — and an absent minimum is \"contracted\" \
                 (decision 0036 ruling 4)",
                EgressClass::VOCABULARY
            ))
        })
}

/// A panel or a sequence has no driver of its own, so it has no class of
/// its own: `recipes/triage`'s `design` seat is a panel of work positions,
/// a work chief and a gate check, and a single word on the seat could
/// only be an approximation of all three. Refused rather than averaged.
pub(super) fn refuse_class_without_a_driver(what: &str, raw: &Value) -> Result<(), CompileError> {
    match raw.get("class") {
        None => Ok(()),
        Some(_) => Err(CompileError::Invalid(format!(
            "seat '{what}' declares a class but bears no driver of its own; \
             decision 0021 ruling 1 classes each driver-bearing site, so a \
             panel's members and a sequence's steps each carry their own"
        ))),
    }
}

/// The driver an INLINE site names, read structurally off its raw
/// (pre-expansion) command: decision 0009's dispatch convention is
/// `<engine> driver <name> -- …`, so the token after the literal
/// `driver` IS the driver, the same way `{brokkr}` is a protocol marker
/// this compiler already recognises. The engine token itself is not
/// matched on — a bundle may spell it `{brokkr}` or the absolute path
/// of the binary it means, and both are the same dispatch. `None` for any other shape: a raw process is a driver that
/// declares nothing, which decision 0021 reads as untrusted and
/// ungranted rather than as exempt.
pub(crate) fn dispatch_driver(parts: &[String]) -> Option<String> {
    match Dispatch::of(parts) {
        Dispatch::Driver { kind, .. } => Some(kind.to_string()),
        Dispatch::Raw => None,
    }
}

/// A resolved route, as a refusal says it out loud. One phrase for the
/// unrouted case, written once: an adapter that named no route for this
/// id answers on its own declared destination, and a driver no adapter
/// declares has only that destination to be judged on either.
pub(super) fn destination((route, egress): (Option<&str>, EgressClass)) -> (String, EgressClass) {
    match route {
        Some(route) => (format!("on route '{route}'"), egress),
        None => ("on its own declared destination".to_string(), egress),
    }
}

/// The same phrase for a site whose pin could not be read, naming the
/// flags decision 0040 ruling 1's read actually used — one where the
/// declared flag IS `--model`, both where they differ and either was
/// illegible or the two named different destinations.
pub(super) fn unreadable_destination(flags: &[String]) -> String {
    let named: Vec<String> = flags.iter().map(|flag| format!("'{flag}'")).collect();
    let (pin, is) = match named.len() {
        1 => ("pin", "is"),
        _ => ("pins", "are"),
    };
    format!(
        "on a destination it does not name (its {} {pin} {is} not one readable \
         concrete model id, so no route can be read off it)",
        named.join(" and "),
    )
}

/// Decision 0021's two compile-time prohibitions, at one driver-bearing
/// site. Both are a lookup and a comparison — deterministic code with an
/// exit status (decision 0025 ruling 6), refusing before any prompt
/// exists to leak, in the manner of a digest mismatch:
///
/// - a GATE-class site whose driver lacks the trusted tier (ruling 2);
/// - a site under a seat that declares secret bindings, whose resolved
///   ROUTE does not meet the bundle's egress minimum (ruling 4, as
///   enacted by decision 0036 ruling 4).
///
/// The two axes stay separate all the way down: the gate refusal reads
/// `trust_tier` and nothing else, because decision 0036 ruling 3 holds
/// that local is structural and confers no standing to judge — a model
/// on the operator's own hardware may be the most private worker in the
/// fleet and remain the least qualified to be the check.
///
/// Both fail closed on ABSENCE — an undeclared tier is untrusted, an
/// undeclared class is uncontracted, and a driver no adapter declares
/// has neither. `candidates` is the resolved fallback chain of an agent
/// site and empty for an inline one; EVERY link is checked, because
/// ruling 5 says an unavailable driver parks rather than substitutes,
/// and a chain that could fall back to an untrusted judge at run time
/// would have defeated the gate at compile time.
///
/// A site that SURVIVES both is witnessed when it is inline: the adapter
/// whose declaration authorised it is pinned into the manifest, so the
/// bundle's identity carries what let it judge. An agent site needs no
/// entry here — its resolution record already pins every adapter its
/// chain consulted. Returns the site's class, read where ruling 1 is.
pub(super) fn enforce_model_policy(
    what: &str,
    raw: &Value,
    candidates: &[Candidate],
    secrets: &[String],
    agents: &mut Opened<'_>,
    law: SiteLaw<'_>,
    sites: &mut BTreeMap<String, SiteFacts>,
) -> Result<SeatClass, CompileError> {
    // The hands law is the FIRST statement (decision 0046 ruling 4;
    // design DD22): it judges every site that declares hands whatever
    // its class, so the work-class early return below cannot bypass it,
    // and it reads the adapters only on the chain path, where the
    // `agent` key opened them — a bundle whose only hands site is a
    // work-class exec seat compiles with no `adapters/` in sight.
    enforce_hands_boundary(what, raw, candidates, law, agents)?;
    let class = parse_class(what, raw)?;
    // A gate's tier and judges are read out of the adapters.
    if class == SeatClass::Gate {
        agents.adapters()?;
    }
    // The route is read off the model pin, so a site the pin walk refuses by
    // this `model_unpinned` over this argv has no route to judge here.
    if !model_unpinned(&command_parts(raw)) {
        enforce_route_policy(what, raw, candidates, secrets, agents, sites)?;
        if class == SeatClass::Gate && law.boundary == Boundary::Harness {
            let adapters = agents
                .loaded()
                .expect("gate sites load adapters before route policy");
            admit_harness_gate(what, raw, candidates, law, adapters, sites)?;
        }
    }
    // Design D5.3, LAST: a typed sandbox class is admitted only where an
    // existing engine fragment expresses it exactly, after every standing
    // refusal above has had its say, so none of them loses precedence.
    admit_local_sandbox(what, raw, candidates, law, agents, sites)?;
    Ok(class)
}

/// Decision 0021's two prohibitions proper — the gate tier, the judges
/// list and the egress bar — at one site, after the hands law has spoken.
pub(super) fn enforce_route_policy(
    what: &str,
    raw: &Value,
    candidates: &[Candidate],
    secrets: &[String],
    agents: &mut Opened<'_>,
    sites: &mut BTreeMap<String, SiteFacts>,
) -> Result<(), CompileError> {
    let class = tier::admitted(what, raw, candidates, agents)?;
    if class == SeatClass::Work && secrets.is_empty() {
        return Ok(());
    }
    // Read the adapter data without writing beside it: the inline
    // witness now lands in the one canonical site table (design D10 F1),
    // so no split borrow of the context is needed.
    let minimum = agents.egress_minimum;
    let adapters = agents.adapters()?;
    let mut authorised = Map::new();
    for (link, driver, adapter, abstract_model, pin) in
        route_links(what, raw, candidates, adapters)?
    {
        let named = match &driver {
            Some(provider) => format!("driver '{provider}'"),
            None => "an unnamed driver (the command is no driver dispatch)".to_string(),
        };
        let at = RouteLink {
            what,
            link,
            driver,
            adapter,
            abstract_model,
            pin,
            named,
        };
        judge_link(&at, class, raw, secrets, minimum)?;
        // Both prohibitions passed, so an adapter answered for this
        // driver. Only an inline site is recorded: `candidates` is empty
        // exactly there.
        if let (Some(provider), Some(adapter)) =
            (at.driver.filter(|_| candidates.is_empty()), at.adapter)
        {
            authorised.insert(provider, Value::String(adapter.digest.clone()));
        }
    }
    if !authorised.is_empty() {
        site_facts(sites, what).driver = Some(authorised);
    }
    Ok(())
}

/// Each link of a site as (link, driver, abstract model, concrete model
/// pin): the id is what carries the ROUTE (decision 0036 ruling 2), and
/// an agent chain's abstract name becomes concrete through the adapter
/// that maps it.
type RouteEntry<'a> = (
    usize,
    Option<String>,
    Option<&'a crate::agents::Adapter>,
    Option<String>,
    ModelPin,
);

pub(super) fn route_links<'a>(
    what: &str,
    raw: &Value,
    candidates: &[Candidate],
    adapters: &'a Adapters,
) -> Result<Vec<RouteEntry<'a>>, CompileError> {
    if candidates.is_empty() {
        // Inline routes read the adapter's `model_flag` and `--model` (decision
        // 0040 ruling 1); the borrow goes through `inline_adapter` (#1481).
        let parts = command_parts(raw);
        let driver = dispatch_driver(&parts);
        let adapter = driver
            .as_deref()
            .map(|provider| inline_adapter(what, provider, adapters))
            .transpose()?
            .flatten();
        let pin = inline_route_pin(&parts, adapter);
        let abstract_model = adapter.and_then(|adapter| match &pin {
            ModelPin::Concrete(concrete) => adapter
                .models
                .iter()
                .find_map(|(name, id)| (id == concrete).then(|| name.clone())),
            _ => None,
        });
        return Ok(vec![(1, driver, adapter, abstract_model, pin)]);
    }
    Ok(candidates
        .iter()
        .enumerate()
        .map(|(index, candidate)| {
            let (adapter, concrete) = adapters
                .serving(&candidate.model)
                .expect("resolution mapped every link of the chain");
            (
                index + 1,
                Some(candidate.provider.clone()),
                Some(adapter),
                Some(candidate.model.clone()),
                ModelPin::Concrete(concrete.to_string()),
            )
        })
        .collect())
}

/// The hands law (decision 0046 ruling 4; design DD22): one function,
/// total over class, that rules what a site's hands MEAN under the
/// boundary the bundle compiles under. A site without hands returns at
/// once. Under a boundary Brokkr builds (`namespace`, `seatbelt`,
/// `container`) it returns at once too: what hands mean under a box is
/// decision 0043's law, unchanged. Under `harness` and `open` three
/// arms:
///
/// - an inline exec site is admitted only for the bundle's own pinned
///   script, judged by [`pinned_script`] against the declaring layer —
///   work or gate, the class unread (proposal D32);
/// - an inline model site is refused naming the repair: its argv is the
///   author's and carries the box's own tokens (D10);
/// - an agent-resolved site is judged by its chain against the adapters
///   the `agent` key opened: under `harness` every link must declare the
///   `hands.harness` fragment its class selects — `gate` for a gate,
///   `work` for a work seat (DD7) — and under `open` a gate is refused
///   while a work seat runs at the harness's default (D11). The class is
///   read here and nowhere else in the law, because here it selects a
///   fragment.
pub(super) fn enforce_hands_boundary(
    what: &str,
    raw: &Value,
    candidates: &[Candidate],
    law: SiteLaw<'_>,
    agents: &mut Opened<'_>,
) -> Result<(), CompileError> {
    let has_hands = law.agent_hands.is_some() || raw.get("hands").is_some();
    // A remote work turn uses neither local unboxed mechanism (0186).
    if !has_hands || !matches!(law.boundary, Boundary::Harness | Boundary::Open) {
        return Ok(());
    }
    if candidates.is_empty() {
        return inline_hands_boundary(what, raw, law);
    }
    let adapters = agents.adapters()?;
    let class = parse_class(what, raw)?;
    for (index, candidate) in candidates.iter().enumerate() {
        let link = index + 1;
        let provider = &candidate.provider;
        // The adapter is the one the resolution mapped; the Candidate
        // carries its `hands.harness` so the engine, which holds no
        // adapter at spawn, can compose from it too.
        let harness = &adapters
            .adapter(provider)
            .expect("resolution mapped every link of the chain")
            .harness;
        // Only the two local unboxed mechanisms reach here, and
        // the class selects the fragment, which is the one thing ruling
        // 1 gives class to do under `harness`.
        let under_harness = law.boundary == Boundary::Harness;
        match class {
            SeatClass::Gate if !under_harness => {
                return Err(CompileError::Invalid(format!(
                    "seat '{what}' is a gate with hands under the `open` boundary, where \
                     nothing at all stands between a model's hands and the machine; `open` \
                     never holds a model gate (decision 0046 ruling 4)"
                )));
            }
            SeatClass::Gate => {
                if harness.gate.is_none() {
                    return Err(CompileError::Invalid(format!(
                        "seat '{what}' gate link {link} resolves to provider '{provider}', \
                         which declares no `hands.harness.gate` fragment{}; under the \
                         `harness` boundary a model may judge only under its harness's own \
                         read-only sandbox as the adapter addresses it (decision 0046 ruling 4)",
                        measured(&harness.gate_gap)
                    )));
                }
            }
            SeatClass::Work if under_harness => {
                if harness.work.is_none() {
                    return Err(CompileError::Invalid(format!(
                        "seat '{what}' link {link} resolves to provider '{provider}', which \
                         declares no `hands.harness.work` fragment{}: a capability gap — \
                         under the `harness` boundary a work seat with hands writes the tree \
                         only under the harness's own writable sandbox as the adapter \
                         addresses it (decision 0046 rulings 1 and 4)",
                        measured(&harness.work_gap)
                    )));
                }
            }
            // A work seat under `open` runs at the harness's default;
            // whether that default writes is the harness's fact (D11).
            SeatClass::Work => {}
        }
    }
    Ok(())
}

/// The hands law's inline arms, under `harness` and `open`: an exec site
/// names the bundle's own pinned script, and any other is refused.
pub(super) fn inline_hands_boundary(
    what: &str,
    raw: &Value,
    law: SiteLaw<'_>,
) -> Result<(), CompileError> {
    let boundary = law.boundary;
    let parts = command_parts(raw);
    match dispatch_driver(&parts).as_deref() {
        Some("exec") => {
            pinned_script_under(law.dir, &parts, crate::container::hands_boundary(boundary))
                .map(drop)
                .map_err(|problem| {
                    CompileError::Invalid(format!(
                        "seat '{what}' declares hands under the `{boundary}` boundary, where no \
                 box stands, so its exec command must name the bundle's own pinned \
                 script: {problem} (decision 0046 ruling 4; decision 0021)"
                    ))
                })
        }
        Some(driver) => Err(CompileError::Invalid(format!(
            "seat '{what}' is an inline `{driver}` site that declares hands under the \
             `{boundary}` boundary; its argv is the author's own and carries the \
             box's tokens, which no harness stands behind unboxed. Seat it through an \
             agent, whose adapter declares how the harness stands under `harness`, or \
             run the realm under a boxed boundary (decision 0046 ruling 4)"
        ))),
        None => Err(CompileError::Invalid(format!(
            "seat '{what}' declares hands under the `{boundary}` boundary, where no box \
             stands, and its command is a bare program rather than a `{{brokkr}} driver \
             exec` dispatch of the bundle's own pinned script (decision 0046 ruling 4; \
             decision 0021)"
        ))),
    }
}

/// Decision 0043: record one site's hands — the agent's when the site
/// names an agent, the site's own `hands` value when it is inline. A
/// site with hands and secret bindings is refused under every boundary: the
/// `namespace` box clears the environment, and a binding that cannot reach
/// its seat is a binding silently dropped.
pub(super) fn record_hands(
    what: &str,
    raw: &Value,
    from_agent: Option<HandsSpec>,
    secrets: &[String],
    sites: &mut BTreeMap<String, SiteFacts>,
) -> Result<(), CompileError> {
    let spec = match (from_agent, raw.get("hands")) {
        (Some(spec), _) => Some(spec),
        (None, Some(declared)) => Some(HandsSpec::parse(declared).map_err(|problem| {
            CompileError::Invalid(format!("seat '{what}' hands: {problem} (decision 0043)"))
        })?),
        (None, None) => None,
    };
    let state = match spec {
        Some(spec) => {
            if !secrets.is_empty() {
                return Err(CompileError::Invalid(format!(
                    "seat '{what}' declares hands and secret bindings {secrets:?}; under \
                     every boundary a seat with hands receives no binding, as the \
                     `namespace` box clears the environment (decision 0043)"
                )));
            }
            HandsState::Hands(spec)
        }
        // The declaration was read successfully and establishes no
        // hands: an affirmative fact, distinct from an unregistered or
        // unresolved site (design D10 F1).
        None => HandsState::NoHands,
    };
    site_facts(sites, what).hands = state;
    Ok(())
}

/// One executable site's asks at its own canonical class (GP1), read once
/// for every candidate it resolves against: what the site itself declares,
/// never its container's class, a neighbour's or its execution label.
pub(super) fn site_asks(
    what: &str,
    raw: &Value,
    agent: Option<(&str, &crate::capabilities::Requests)>,
) -> Result<crate::capabilities::SiteAsks, CompileError> {
    let class = parse_class(what, raw)?;
    crate::capabilities::SiteAsks::at(class, what, agent, raw.get("capabilities"))
        .map_err(CompileError::Invalid)
}
