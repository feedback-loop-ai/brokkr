# 0179 — A harness's credits, billed requests and context ratio are journaled, an exhausted allowance is named, and an unreported figure is never a zero

Status: accepted — ruled by the commission for #1266 and #1267, 2026-12-20, which orders seat-record v10 minted under an accepted decision
Date: 2026-12-20
Built: built

## Context

Qoder CLI bills in credits. The controller measured Qoder CLI 1.2.1 on
Linux on 2026-12-20
([the record](../evidence/adapters/qoder-cli-1-2.md#credits-context-ratio-and-quota-measured-2026-12-20)):

- a billed `assistant` row's `message.usage` carries `credits`,
  `original_credits`, `billable`, `request_id` and `context_usage_ratio`;
- the `result` row carries `total_credits` and
  `modelUsage.<key>.credits`, keyed by Qoder's internal code;
- tokens, `contextWindow` and `total_cost_usd` are `0` on every surface;
- an exhausted allowance is `error_code: "112"`, or HTTP 403 with a
  `pricingUrl`, and the CLI then exits 1.

`seat-record/v9` has no field for a credit or a context ratio, so the
driver dropped them, and the exhausted allowance ended as an unexplained
exit 1. `brokkr stats costs` then printed `"cost_usd": 0.0` for a seat
that had spent an amount nobody reported, which reads as free.

Decision 0031 rules the words `not reported` for an unknown model, and
decision 0175 rules that a zero is absence. This decision extends both to
what a run cost.

## Rulings

1. **`seat-record/v10` adds a harness's own billing unit, unconverted.**
   It is `v9` plus optional, closed and unit-named members:
   - on a checkpoint, `credits` and `original_credits` (only beside a
     `turn`), `total_credits`, `billed_requests` and
     `context_usage_ratio`;
   - on a result, `total_credits`, `billed_requests` and
     `context_usage_ratio`;
   - in a `model_usage` entry, `credits`.

   Credits are numbers above zero, `billed_requests` is a positive count,
   and the ratio is above 0 and at most 1. Each is absent where it is
   zero or unreported. A credit is never converted to a dollar, and no
   dollar field ever holds one. The `0.20` engine line and later write
   v10; `v1` through `v9` keep their bytes and their readers.
   **Enforcement binding:** `seat_record::v10_tests` in `brokkr-store` and
   `frozen_contracts::the_frozen_contracts_and_the_corpus_keep_their_exact_bytes`.
2. **A request is charged once, on the turn it was billed for.** Qoder
   writes a message as several rows, and only the last states its charge.
   The driver folds that charge onto the first checkpoint of that row,
   once by `request_id`. A row marked `billable: false` is no spend.
   **Enforcement binding:** `adapters::qoder::tests::billing::a_recorded_tools_turn_charges_each_request_to_one_row_and_sums_them`,
   `…::a_request_is_charged_once_by_its_id` and
   `…::what_was_not_billed_is_not_spent`.
3. **The session record states what this launch spent.** On a cold
   launch that is Qoder's `total_credits` and its per-model credits,
   unless the rows sum to more. On a warm rejoin it is always the rows'
   own sum: whether `total_credits` then covers the session or only this
   launch is not measured, and reading it could count earlier spend
   twice. The per-model key is Qoder's internal code, reported as Qoder
   writes it.
   **Enforcement binding:** `adapters::qoder::tests::billing::a_session_total_stands_only_where_it_covers_this_turn`
   and `…::a_breakdown_names_plain_codes_within_its_bound`.
4. **A session's total settles its turns.** In the cost fold, a session
   record's or a result's `total_credits` replaces the sum of the same
   opening's turn credits. A turn's credits stand alone where no total
   was written, so an attempt that died keeps what it spent. Attempts and
   members are summed as dollars are. The seat's context ratio is the
   last one reported.
   **Enforcement binding:** `seat::costs::billing::tests` in
   `brokkr-core`, which reads each case from the journal and from the
   persisted seat rows alike.
5. **An unknown figure prints `not reported`.** `brokkr stats costs` and
   `brokkr runs compare` print those words for a seat's `cost_usd`,
   `input_tokens` and `output_tokens`, a run's `total_cost_usd` and the
   comparison's `cost_delta_usd` where nothing reported them, never `0.0`
   and never a missing key. They print `credits`, `billed_requests` and
   `context_usage_ratio` per seat, credits per model, and
   `total_credits` and `credits_by_model` over the run, each only where
   it was reported. A sum of zero dollars is read as unreported because
   no contract admits a `total_cost_usd` of zero.
   **Enforcement binding:** `compare::tests::costs_of_a_run_billed_in_credits_print_these_bytes`
   and `compare::tests::compare_states_credits_and_no_delta_from_an_unpriced_run`.
6. **An exhausted allowance is a rate-limit refusal with its own name.**
   `error_code` 112, or HTTP 403 with a `pricingUrl`, is classified
   `quota_exhausted` in the rate-limit class, in fixed words that quote no
   byte of the provider's error or its URL. Before the seat's first turn
   it is a refusal to start. After it, the words name the failed exit. On
   a warm rejoin they are the turn's error. Only what the harness itself
   writes is read for it: a row's machine fields, the error text of a row
   that states an error, and stderr. A model's or a tool's text is not.
   **Enforcement binding:** `adapters::qoder::tests::quota` and
   `adapters::qoder::tests::kept::a_rejoin_out_of_allowance_ends_naming_it`.
7. **Qoder's tokens and dollars are declared unreported.** The evidence
   record and the provider guide state that all four surfaces emit `0` on
   1.2.1. The driver writes no token or dollar field from a zero, so a
   later version that reports a positive count is journaled without a
   change here.
   **Enforcement binding:** `adapters::qoder::tests::dollars_and_tokens_of_zero_are_not_reported_beside_the_credits_that_are`.

## Consequences

- `seat-record/v9` becomes a reader. Its last whole writer line is `0.19`,
  and its reader stays through `0.22`. The tagged `v0.20.0` wrote v9
  records; each is a valid v10 record, because v10 only adds optional
  members.
- A consumer that read `cost_usd`, `total_cost_usd` or `cost_delta_usd` as
  a number must now also accept the words `not reported`.
- The persisted seat rows gain four columns, so a journal's rows are
  refolded once when a writer next opens it.
- The Looper bridge withholds the new checkpoint members by name until its
  consumer rules on them.
- The exact stream row an exhausted allowance arrives in was not recorded,
  so the driver reads each surface named in ruling 6. A recorded refusal
  would let that list be shortened.
- `original_credits` is journaled on the turn and is not summed by any
  readout.
