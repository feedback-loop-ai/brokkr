use super::*;
use crate::seat::row::tests::journals;
use crate::summary::Account;

/// Every row of every hand-built seat journal is read back from its data
/// as the row it was: a panel's, a carried member's, a retried seat's.
#[test]
fn every_hand_built_row_reads_back_from_its_data() {
    let mut read = 0;
    for (name, events) in journals::journals() {
        for row in Account::whole("run", &events).seats() {
            let data = row.data();
            assert_eq!(data.len(), SeatRow::COLUMNS.len(), "{name}");
            assert_eq!(SeatRow::of_data(data).as_ref(), Some(row), "{name}");
            read += 1;
        }
    }
    assert_eq!(read, 87);
}

#[test]
fn every_outcome_is_kept_by_its_word() {
    let outcomes = [
        Outcome::Working,
        Outcome::Succeeded,
        Outcome::Failed,
        Outcome::Indeterminate,
        Outcome::Carried,
    ];
    let words: Vec<&str> = outcomes.iter().map(|outcome| outcome.word()).collect();
    assert_eq!(
        words,
        ["working", "succeeded", "failed", "indeterminate", "carried"]
    );
    let concluded: Vec<Option<Outcome>> = words
        .iter()
        .chain(&["done"])
        .map(|word| Outcome::concluded(word))
        .collect();
    assert_eq!(
        concluded,
        [
            None,
            Some(Outcome::Succeeded),
            Some(Outcome::Failed),
            Some(Outcome::Indeterminate),
            None,
            None,
        ]
    );
}

/// A member's row every column of which a member's row may hold holds a
/// value, as a writer writes it: each count 1, each word its column's
/// name, each list that name as its one entry, a step's seq 1, each
/// boundary `namespace`, its pin `failed` and each price the bits 1; but
/// no end, as a member's row never holds one, its turns'
/// meter does not settle, as no turn's does, its session record is no
/// turn, as none is, each meter's total is 2, its input and output
/// summed, and no accounting, as only a request's own row holds one.
fn full() -> Vec<Datum> {
    SeatRow::COLUMNS
        .iter()
        .map(|(name, kind)| match (*name, *kind) {
            ("ended_seq" | "ended", _) => Datum::Null,
            (costs, _) if costs.starts_with("costs_") => Datum::Null,
            ("pin", _) => text("failed"),
            ("boundary" | "stamp", _) => text("namespace"),
            ("metered_settles" | "session_turn", _) => Datum::Integer(0),
            (
                "metered_total_tokens"
                | "session_total_tokens"
                | "metered_cache_write_tokens"
                | "session_cache_write_tokens",
                _,
            ) => Datum::Integer(2),
            ("started_ms" | "opening", _) => Datum::Null,
            ("phase_key", _) => text("phase"),
            ("provider_key", _) => text("provider"),
            ("model_key", _) => text("model"),
            ("steps", _) => text("1:15:steps"),
            ("models", _) => text("6:models"),
            ("early_tags", _) => text("1:110:early_tags"),
            ("early_lines", _) => text("6:+early1:-1:-1:-"),
            (_, "TEXT") => text(name),
            _ => Datum::Integer(1),
        })
        .collect()
}

/// A seat's own row, [`full`] as its seat's: no member, pin or carry,
/// and an end `failed`, then each of `columns` holding its value.
fn seat<'a>(columns: &[(&'a str, Datum)]) -> Vec<(&'a str, Datum)> {
    let mut seat = vec![
        ("member", Datum::Null),
        ("pin_seq", Datum::Null),
        ("pin", Datum::Null),
        ("finish_at", Datum::Null),
        ("finish_outcome", Datum::Null),
        ("carried_seq", Datum::Null),
        ("carried_attempt_id", Datum::Null),
        ("carried_ordinal", Datum::Null),
        ("ended_seq", Datum::Integer(1)),
        ("ended", text("failed")),
    ];
    seat.extend_from_slice(columns);
    seat
}

/// A request's own row, [`seat`]'s naming no attempt, holding its effect's
/// accounting: each count 1, each set its column's name as its one entry;
/// then each of `columns` holding its value.
fn own<'a>(columns: &[(&'a str, Datum)]) -> Vec<(&'a str, Datum)> {
    let mut own = seat(&[("attempt_id", Datum::Null)]);
    let costs = SeatRow::COLUMNS
        .iter()
        .filter(|(name, _)| name.starts_with("costs_"));
    own.extend(costs.map(|(name, kind)| match (*name, *kind) {
        ("costs_model_usage", _) => (
            *name,
            text(r#"{"m":{"input_tokens":1,"cost_bits":4607182418800017408}}"#),
        ),
        (_, "TEXT") => (*name, text(&format!("{}:{name}", name.len()))),
        _ => (*name, Datum::Integer(1)),
    }));
    own.extend_from_slice(columns);
    own
}

/// Every column of an effect's accounting whose name has `part` in it
/// held as none.
fn uncosted(part: &str) -> Vec<(&'static str, Datum)> {
    let costs = SeatRow::COLUMNS.iter().filter(|(name, _)| {
        name.strip_prefix("costs_")
            .is_some_and(|name| name.contains(part))
    });
    costs.map(|(name, _)| (*name, Datum::Null)).collect()
}

/// [`full`] with each named column holding its value, its group keys and
/// metering rule re-derived from the columns they are of.
fn with(columns: &[(&str, Datum)]) -> Vec<Datum> {
    let mut data = full();
    for (name, datum) in columns {
        let at = SeatRow::COLUMNS
            .iter()
            .position(|(column, _)| column == name);
        data[at.unwrap()] = datum.clone();
    }
    derived(&mut data);
    data
}

/// The row's group keys and metering rule, as a writer derives them from
/// the columns they are of, set on `data`.
fn derived(data: &mut [Datum]) {
    let at = |name: &str| {
        SeatRow::COLUMNS
            .iter()
            .position(|(column, _)| *column == name)
            .expect("the row's columns")
    };
    let text_at = |data: &[Datum], name: &str| match &data[at(name)] {
        Datum::Text(text) => Some(text.clone()),
        _ => None,
    };
    let int_at = |data: &[Datum], name: &str| match &data[at(name)] {
        Datum::Integer(value) => Some(*value),
        _ => None,
    };
    let started = text_at(data, "started_at").and_then(|at| crate::stamp::parse_millis(&at));
    data[at("started_ms")] = started.map_or(Datum::Null, Datum::Integer);
    let key = |data: &[Datum], whole: &str, bound: usize| {
        text_at(data, whole).map_or(Datum::Null, |whole| {
            Datum::Text(
                crate::summary::Bounded::within(&whole, bound)
                    .cut
                    .to_string(),
            )
        })
    };
    data[at("phase_key")] = key(data, "phase", crate::summary::NAME_BYTES);
    data[at("provider_key")] = match int_at(data, "provider_seq") {
        Some(_) => key(data, "provider", crate::summary::NAME_BYTES),
        None => Datum::Null,
    };
    data[at("model_key")] = match int_at(data, "model_seq") {
        Some(_) => key(data, "model", crate::summary::MODEL_BYTES),
        None => Datum::Null,
    };
    let usage = |data: &[Datum], meter: &str| {
        let count = |name: &str| int_at(data, &format!("{meter}{name}")).map(|v| v as u64);
        let input = count("input_tokens");
        let output = count("output_tokens");
        let total = count("total_tokens");
        let summed = input
            .zip(output)
            .map(|(input, output)| input.saturating_add(output))
            .or_else(|| input.or(output).map(|_| 0));
        let says = summed.is_some()
            || count("cache_read_tokens").is_some()
            || count("cache_write_tokens").is_some()
            || count("reasoning_output_tokens").is_some();
        (total == summed && says).then_some(())
    };
    let turns = int_at(data, "metered_turn") == Some(1) && usage(data, "metered_").is_some();
    let settles = int_at(data, "session_settles") == Some(1) && usage(data, "session_").is_some();
    let metering = match (turns, settles) {
        (true, true) => 2,
        (true, false) => 1,
        (false, _) => 0,
    };
    data[at("metering")] = Datum::Integer(metering);
}

fn text(word: &str) -> Datum {
    Datum::Text(word.to_string())
}

/// Every token count of the meter whose columns start with `meter` held
/// as none.
fn untokened(meter: &str) -> Vec<(&'static str, Datum)> {
    let counts = SeatRow::COLUMNS.iter().filter(|(name, _)| {
        name.strip_prefix(meter)
            .is_some_and(|count| count.ends_with("_tokens"))
    });
    counts.map(|(name, _)| (*name, Datum::Null)).collect()
}

/// Each value a row may hold without its every part reads back as the
/// data it was read from: a provider named by none, a carried member's
/// source named by none, a member's finish pinning no outcome, a session
/// reporting no cost, a session record with no tokens and so settling
/// nothing, a meter with no input or output and so no total; and a
/// finish pinning `working`, a cost summed past `f64::MAX`, a total
/// saturated at `u64::MAX`, and a seat's own row, which ended; and a
/// request's own row holding its effect's accounting, one naming no seat
/// holding it or none, its sets and counters none, and its cost summed
/// past `f64::MAX`.
#[test]
fn a_row_holding_each_part_it_may_omit_reads_back_as_its_data() {
    let mut unsettled = untokened("session_");
    unsettled.push(("session_settles", Datum::Integer(0)));
    let max = || Datum::Integer(u64::MAX as i64);
    let mut unseated = uncosted("");
    unseated.push(("seat", Datum::Null));
    let counted = ["costs_attempts", "costs_turns", "costs_cost"];
    let mut unlisted = uncosted("");
    unlisted.retain(|(name, _)| !counted.contains(name));
    let costs_variants = [
        own(&[]),
        own(&unseated),
        own(&[("seat", Datum::Null)]),
        own(&unlisted),
        own(&[("costs_cost", Datum::Integer(f64::INFINITY.to_bits() as i64))]),
    ];
    let variants = [
        vec![
            ("metered_input_tokens", Datum::Null),
            ("metered_output_tokens", Datum::Null),
            ("metered_total_tokens", Datum::Null),
        ],
        vec![
            ("session_input_tokens", max()),
            ("session_total_tokens", max()),
        ],
        vec![],
        vec![("provider", Datum::Null)],
        vec![("carried_ordinal", Datum::Null)],
        vec![("pin", Datum::Null)],
        vec![("session_cost", Datum::Null)],
        unsettled,
        vec![("pin", text("working"))],
        vec![("spent", Datum::Integer(f64::INFINITY.to_bits() as i64))],
        seat(&[]),
        vec![("finish_outcome", Datum::Null)],
        vec![("session_id", Datum::Null)],
        vec![("seat_turn_target", Datum::Null)],
        vec![
            ("seat_turn_seq", Datum::Null),
            ("seat_turn", Datum::Null),
            ("seat_turn_tool", Datum::Null),
            ("seat_turn_target", Datum::Null),
        ],
        vec![
            ("steps", Datum::Null),
            ("tagged_seq", Datum::Null),
            ("models", Datum::Null),
            ("early_tags", Datum::Null),
            ("early_lines", Datum::Null),
        ],
        vec![("live", Datum::Integer(0))],
        vec![("site", Datum::Null), ("opening", Datum::Integer(1))],
    ];
    for columns in variants.into_iter().chain(costs_variants) {
        let data = with(&columns);
        let row = SeatRow::of_data(data.clone());
        assert_eq!(row.map(|row| row.data()), Some(data), "{columns:?}");
    }
}

/// What a record says, kept in part, which no row writes (#753, slice
/// 2b): a finish with no time, or a time or an outcome with no finish; a
/// session's id with no session record; a turn's seq, turn or tool
/// without the rest, and a target without its turn.
fn unsaid() -> Vec<Vec<(&'static str, Datum)>> {
    let none = || Datum::Null;
    let unfinished = || vec![("pin_seq", none()), ("pin", none())];
    let with_unfinished = |column: &'static str| {
        let mut columns = unfinished();
        columns.push((column, text(column)));
        columns.push((
            if column == "finish_at" {
                "finish_outcome"
            } else {
                "finish_at"
            },
            none(),
        ));
        columns
    };
    let unturned = ["seat_turn_seq", "seat_turn", "seat_turn_tool"];
    let mut sessionless: Vec<(&str, Datum)> = SeatRow::COLUMNS
        .iter()
        .filter(|(name, _)| name.starts_with("session_") && *name != "session_id")
        .map(|(name, _)| (*name, none()))
        .collect();
    sessionless.push(("session_id", text("s")));
    let mut found = vec![
        vec![("finish_at", none())],
        with_unfinished("finish_at"),
        with_unfinished("finish_outcome"),
        sessionless,
    ];
    found.extend(unturned.map(|column| vec![(column, none())]));
    let targeted = unturned.map(|column| (column, none()));
    found.push(targeted.to_vec());
    found
}

/// An effect's accounting no row keeps (decision 0089 slice 3): on a
/// request's own row naming a seat, none; on a member's row or an
/// attempt's, one; a start count, turns or cost without the rest, a set or
/// a counter without them, a cost no sum reaches, a set out of order,
/// twice or cut short, and a value of another type than its column's.
fn uncounted() -> Vec<Vec<(&'static str, Datum)>> {
    let none = || Datum::Null;
    let mut found = vec![
        own(&uncosted("")),
        own(&[("member", text("m"))]),
        own(&[("attempt_id", text("a"))]),
        own(&[("costs_attempts", none())]),
        own(&[("costs_turns", none())]),
        own(&[("costs_cost", none())]),
        own(&[("costs_cost", Datum::Integer(f64::NAN.to_bits() as i64))]),
        own(&[("costs_models", text("1:b1:a"))]),
        own(&[("costs_efforts", text("1:a1:a"))]),
        own(&[("costs_boundaries", text("2:a"))]),
        own(&[("costs_models", Datum::Integer(1))]),
        own(&[("costs_turn_input_tokens", text("1"))]),
        own(&[("costs_finishing_reasoning_output_tokens", text("1"))]),
    ];
    for kept in ["costs_models", "costs_turn_output_tokens"] {
        let mut uncounted = uncosted("");
        uncounted.retain(|(name, _)| *name != kept);
        found.push(own(&uncounted));
    }
    found
}

/// Data no row writes is no row: a value of another type than its
/// column's, a flag that is neither, a word no outcome is or one its
/// column's writer never writes, a cost no record states or a sum no
/// costs reach, a turns' meter no turn writes, a session meter that is a
/// turn's or settles no output, a meter's total its input and output do
/// not sum to, a part of a value without the rest, a list its writer does
/// not write, and more or fewer values than columns.
#[test]
fn data_no_row_writes_reads_as_none() {
    let none = || Datum::Null;
    let bits = |cost: f64| Datum::Integer(cost.to_bits() as i64);
    let session_unmetered: Vec<(&str, Datum)> = SeatRow::COLUMNS
        .iter()
        .filter(|(name, _)| name.starts_with("session_") && *name != "session_cost")
        .map(|(name, _)| (*name, Datum::Null))
        .collect();
    let metered_untagged = [("metered_turn", none()), ("metered_settles", none())];
    let refused: Vec<Vec<(&str, Datum)>> = vec![
        seat(&[("ended", text("carried"))]),
        seat(&[("ended", text("working"))]),
        vec![("pin", text("carried"))],
        vec![("request_seq", none())],
        vec![("effect_id", none())],
        vec![("since", text("1"))],
        vec![("seat", Datum::Integer(1))],
        vec![("spent", text("0.5"))],
        vec![("spent", bits(f64::NAN))],
        vec![("session_cost", bits(f64::NAN))],
        vec![("session_cost", bits(f64::INFINITY))],
        vec![("session_cost", bits(f64::NEG_INFINITY))],
        vec![("metered_turn", Datum::Integer(2))],
        vec![("metered_turn", Datum::Integer(0))],
        vec![("metered_settles", Datum::Integer(1))],
        untokened("metered_"),
        vec![("session_turn", Datum::Integer(1))],
        vec![("session_output_tokens", none())],
        untokened("session_"),
        vec![("metered_total_tokens", Datum::Integer(999))],
        vec![("session_total_tokens", Datum::Integer(999))],
        vec![("session_total_tokens", none())],
        vec![
            ("metered_input_tokens", none()),
            ("metered_output_tokens", none()),
        ],
        vec![("started_at", none())],
        vec![("model_seq", none())],
        vec![("provider_seq", none())],
        seat(&[("ended", text("done"))]),
        vec![("pin_seq", none())],
        vec![("carried_seq", none())],
        vec![("carried_seq", none()), ("carried_attempt_id", none())],
        metered_untagged.to_vec(),
        vec![("metered_settles", none())],
        vec![("session_seq", none())],
        session_unmetered,
        vec![("transcript_seq", none())],
        vec![("transcript_locator", none())],
        vec![("transcript_home", none())],
        vec![("steps", text("1:16:steps"))],
        vec![("steps", Datum::Integer(1))],
        vec![("tagged_seq", text("1"))],
        vec![("models", text(""))],
        vec![("early_lines", text("1:-"))],
        vec![("early_lines", Datum::Integer(1))],
        vec![("live", none())],
        vec![("live", Datum::Integer(2))],
        vec![("opening", Datum::Integer(1))],
        vec![("site", none()), ("opening", Datum::Integer(0))],
        own(&[("site", none()), ("opening", Datum::Integer(1))]),
    ];
    for columns in refused.into_iter().chain(unsaid()).chain(uncounted()) {
        assert_eq!(SeatRow::of_data(with(&columns)), None, "{columns:?}");
    }
    let mut fewer = full();
    fewer.pop();
    assert_eq!(SeatRow::of_data(fewer), None);
    let mut more = full();
    more.push(Datum::Null);
    assert_eq!(SeatRow::of_data(more), None);
}

/// A row's start reads as the attempt's first start in milliseconds, so a
/// window's seats can be found by their start (decision 0089 ruling 7).
#[test]
fn a_row_s_start_reads_as_its_milliseconds() {
    use crate::envelope::EventType;
    use crate::summary::test_support::journal;
    use serde_json::json;

    let events = journal(&[
        (
            EventType::PhaseEntered,
            json!({"phase": "implement"}),
            "2026-01-01T00:00:00Z",
        ),
        (
            EventType::EffectRequested,
            json!({"effect_id": "fx", "seat": "worker", "phase": "implement"}),
            "2026-01-01T00:00:01Z",
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a",
                   "provenance": [{"member": null, "provider": "anthropic"}]}),
            "2026-01-01T00:00:02Z",
        ),
    ]);
    let account = Account::whole("r", &events);
    let row = account
        .seats()
        .iter()
        .find(|row| row.attempt_id.as_deref() == Some("a"))
        .expect("the attempt's row");
    let at = SeatRow::COLUMNS
        .iter()
        .position(|(column, _)| *column == "started_ms")
        .unwrap();
    assert_eq!(row.data()[at], Datum::Integer(1_767_225_602_000));
}

/// A row no site opened whose model key is not the one its whole model
/// derives reads as no row, as its provider key is checked beside it.
#[test]
fn a_non_site_row_s_model_key_is_checked_beside_its_provider() {
    let events = journals::turns();
    let account = Account::whole("run", &events);
    let row = account
        .seats()
        .iter()
        .find(|row| row.site.is_none() && row.provider.is_none())
        .expect("a row no site opened");
    let at = SeatRow::COLUMNS
        .iter()
        .position(|(name, _)| *name == "model_key")
        .unwrap();
    let mut data = row.data();
    data[at] = Datum::Text("other".to_string());
    assert!(SeatRow::of_data(data).is_none());
}

/// A row no site opened whose provider key is not the one its whole named
/// provider derives reads as no row, as its model key is checked beside
/// it; the key the writer keeps is the named provider's own.
#[test]
fn a_non_site_row_s_provider_key_is_checked_beside_its_model() {
    use crate::envelope::EventType;
    use crate::summary::test_support::journal;
    use serde_json::json;

    let events = journal(&[
        (
            EventType::EffectRequested,
            json!({"effect_id": "fx", "seat": "worker"}),
            "2026-01-01T00:00:00Z",
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "fx",
                   "provenance": [{"member": null, "provider": "anthropic"}]}),
            "2026-01-01T00:00:01Z",
        ),
    ]);
    let account = Account::whole("run", &events);
    let row = &account.seats()[0];
    assert!(row.site.is_none());
    let at = SeatRow::COLUMNS
        .iter()
        .position(|(name, _)| *name == "provider_key")
        .unwrap();
    let mut data = row.data();
    assert_eq!(data[at], Datum::Text("anthropic".to_string()));
    data[at] = Datum::Text("other".to_string());
    assert!(SeatRow::of_data(data).is_none());
}

#[test]
fn costs_model_usage_roundtrips_positive_infinity_and_rejects_nan_negative_and_empty_entries() {
    // Two valid finite 1e308 per-model costs sum to +inf, matching `spent` and
    // `costs_cost`; +inf must round-trip cleanly rather than leaving the row stale.
    let inf_bits = f64::INFINITY.to_bits();
    let inf_json = format!(r#"{{"m":{{"cost_bits":{inf_bits}}}}}"#);
    let inf_row = SeatRow::of_data(with(&own(&[("costs_model_usage", text(&inf_json))])));
    assert!(inf_row.is_some());

    for bad_cost in [f64::NAN, f64::NEG_INFINITY, -1.0] {
        let bits = bad_cost.to_bits();
        let bad = format!(r#"{{"m":{{"cost_bits":{bits}}}}}"#);
        assert!(
            SeatRow::of_data(with(&own(&[("costs_model_usage", text(&bad))]))).is_none(),
            "must reject {bad_cost}"
        );
    }
    assert!(SeatRow::of_data(with(&own(&[("costs_model_usage", text(r#"{"m":{}}"#))]))).is_none());
    assert!(SeatRow::of_data(with(&own(&[(
        "costs_model_usage",
        text(r#"{"m":{"input_tokens":1}}"#)
    )])))
    .is_some());
}

#[test]
fn kept_model_usage_round_trips_a_reported_zero_cost() {
    use crate::seat::costs::{Cost, ModelUsage};
    use std::collections::BTreeMap;

    let models = BTreeMap::from([(
        "opus".to_string(),
        ModelUsage {
            cost_usd: Some(Cost(0.0)),
            ..ModelUsage::default()
        },
    )]);
    let kept = costs::kept_model_usage(&models).expect("a reported zero cost is kept");
    assert_eq!(costs::parse_model_usage(Some(kept)), Some(models));
}

#[test]
fn any_kept_cost_detail_requires_accounting_totals() {
    let no_usage = || std::array::from_fn(|_| Usage::default());
    let mut usages = no_usage();
    usages[0].input = Some(1);

    let credits = [Some(1), None, None, None];
    for (sets, usages, models, billed) in [
        (
            [Some("opus".into()), None, None],
            no_usage(),
            None,
            [None; 4],
        ),
        ([None, None, None], usages, None, [None; 4]),
        (
            [None, None, None],
            no_usage(),
            Some(r#"{"opus":{"input_tokens":1}}"#.into()),
            [None; 4],
        ),
        ([None, None, None], no_usage(), None, credits),
    ] {
        assert_eq!(costs::accounting(None, sets, usages, models, billed), None);
    }
}

/// The billing columns read back only as a writer writes them: an amount
/// above zero, whatever its sum overflows to, and a context ratio beside the
/// seq that stated it, each alike inside a model's entry.
#[test]
fn kept_billing_reads_back_only_what_a_writer_writes() {
    let bits = |figure: f64| Datum::Integer(figure.to_bits() as i64);
    let read = |columns: &[(&str, Datum)]| SeatRow::of_data(with(&own(columns))).is_some();
    let model = |figure: f64| {
        let entry = format!(r#"{{"m":{{"credits_bits":{}}}}}"#, figure.to_bits());
        read(&[("costs_model_usage", text(&entry))])
    };
    for kept in [0.5, f64::INFINITY] {
        assert!(read(&[("costs_credits", bits(kept))]), "{kept}");
        assert!(read(&[("costs_context_usage_ratio", bits(kept))]), "{kept}");
        assert!(model(kept), "{kept}");
    }
    for refused in [0.0, -0.5, f64::NAN] {
        assert!(!read(&[("costs_credits", bits(refused))]), "{refused}");
        assert!(!read(&[("costs_context_usage_ratio", bits(refused))]));
        assert!(!model(refused), "{refused}");
    }
    let none = || Datum::Null;
    assert!(read(&[("costs_credits", none())]));
    assert!(read(&[("costs_billed_requests", none())]));
    assert!(!read(&[("costs_context_seq", none())]));
    assert!(!read(&[("costs_context_usage_ratio", none())]));
    assert!(read(&[
        ("costs_context_seq", none()),
        ("costs_context_usage_ratio", none()),
    ]));
}
