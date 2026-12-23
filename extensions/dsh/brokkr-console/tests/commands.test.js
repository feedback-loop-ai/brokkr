// The command path (design D4): the head check, the command ids, the
// reconciliation of a lost answer, retry then resume, and Brokkr's refusal
// carried verbatim. The `brokkr` here is the stub binary; its call log is
// what was sent.
import assert from 'node:assert/strict'
import { test } from 'node:test'

import { brokkrOf } from '../lib/host/brokkr.js'
import { deskOf, RequestRefused } from '../lib/host/commands.js'
import { journalRow, json, runViewDoc, stubBrokkr } from './support/world.js'

const RUN = 'encrypt-the-token-store-41d0a9c2'
const ID = '0b6f1c2e-5d4a-4e8b-9f10-3c2d1e0f9a8b'
const TAG = ` (console command ${ID})`
const DB = '--db=/hearths/brokkr/forge.db'

function deskWith(rules, over = {}) {
  const brokkr = stubBrokkr(rules, over)
  const desk = deskOf({
    brokkr: brokkrOf(brokkr.config),
    resume: brokkr.config.resume,
    locate: (realm, runId) => (realm === 'brokkr' && runId === RUN ? { run_id: RUN, journal: '/hearths/brokkr/forge.db' } : null),
  })
  return { desk, calls: () => brokkr.calls().map((argv) => argv.join(' ')) }
}

/** A press as the console sends it: a stop or a close names how the run ended. */
const press = (command, over = {}) => {
  const ending = ['stop', 'conclude'].includes(command) ? { cause: 'withdrawn' } : {}
  return { command_id: ID, realm: 'brokkr', run_id: RUN, command, reason: 'the owner-only change landed', ...ending, expected_seq: 12, ...over }
}
const inspect = `runs inspect --run=${RUN} ${DB} --json`

test('a head that moved since the card was opened is not sent, and the fresh view comes back', async () => {
  const { desk, calls } = deskWith([{ match: ['runs', 'inspect'], responses: [json(runViewDoc({ seq: 13 }))] }])
  const outcome = await desk.submit(press('stop'))
  assert.deepEqual([outcome.outcome, outcome.why, outcome.view.summary.seq], ['not_sent', 'head_moved', 13])
  assert.deepEqual(calls(), [inspect])
})

test('a repeated command id gets the first answer and sends nothing', async () => {
  const { desk, calls } = deskWith([
    { match: ['runs', 'inspect'], responses: [json(runViewDoc())] },
    { match: ['runs', 'operator', 'stop'], responses: [{ stdout: 'accepted' }] },
  ])
  const first = await desk.submit(press('stop'))
  const sent = calls()
  const again = await desk.submit(press('stop', { reason: 'pressed twice' }))
  assert.deepEqual(first, { command: 'stop', outcome: 'done' })
  assert.equal(again, first)
  assert.deepEqual(calls(), sent)
})

test('retry is followed by resume, under the configured recipe, in the run’s worktree', async () => {
  const { desk, calls } = deskWith([
    { match: ['runs', 'inspect'], responses: [json(runViewDoc())] },
    { match: ['runs', 'operator', 'retry'], responses: [{ stdout: 'accepted' }] },
    { match: ['resume'], responses: [{ sleep_ms: 2000 }] },
  ])
  const outcome = await desk.submit(press('retry'))
  assert.deepEqual(outcome, { command: 'retry', outcome: 'done', stage: 'resume' })
  assert.deepEqual(calls(), [
    inspect,
    `runs operator retry --run=${RUN} ${DB} --reason=the owner-only change landed${TAG}`,
    `resume --run=${RUN} ${DB} --recipe=self --repo=/work/brokkr --no-view`,
  ])
})

for (const command of ['stop', 'conclude']) {
  test(`${command} is not followed by resume`, async () => {
    const { desk, calls } = deskWith([
      { match: ['runs', 'inspect'], responses: [json(runViewDoc())] },
      { match: command === 'stop' ? ['runs', 'operator', 'stop'] : ['runs', 'conclude'], responses: [{ stdout: 'done' }] },
    ])
    assert.deepEqual(await desk.submit(press(command)), { command, outcome: 'done' })
    assert.equal(calls().filter((argv) => argv.startsWith('resume')).length, 0)
  })
}

test('a stop and a close carry how the run ended, and the run or commit it cites as written, to Brokkr', async () => {
  const { desk, calls } = deskWith([
    { match: ['runs', 'inspect'], responses: [json(runViewDoc()), json(runViewDoc())] },
    { match: ['runs', 'operator', 'stop'], responses: [{ stdout: 'accepted' }] },
    { match: ['runs', 'conclude'], responses: [{ stdout: 'concluded' }] },
  ])
  const superseded = press('stop', { cause: 'superseded', by_run: ' later-run-0a1b2c3d ' })
  assert.deepEqual(await desk.submit(superseded), { command: 'stop', outcome: 'done' })
  const landed = press('conclude', { command_id: `${ID}-2`, cause: 'delivered-elsewhere', by_ref: '  https://example.test/pull/317  ' })
  assert.deepEqual(await desk.submit(landed), { command: 'conclude', outcome: 'done' })
  const reason = 'the owner-only change landed'
  assert.deepEqual(calls(), [
    inspect,
    `runs operator stop --run=${RUN} ${DB} --cause=superseded --by-run= later-run-0a1b2c3d  --reason=${reason}${TAG}`,
    inspect,
    `runs conclude --run=${RUN} ${DB} --cause=delivered-elsewhere --by-ref=  https://example.test/pull/317   --reason=${reason} (console command ${ID}-2)`,
  ])
})

test('an empty reason, a missing cause, a cause off Stop and Close, or a citation that is no word are refused before anything is read or sent', async () => {
  const { desk, calls } = deskWith([])
  assert.throws(() => desk.submit(press('stop', { reason: '   ' })), new RequestRefused('a reason is required'))
  for (const command of ['stop', 'conclude']) {
    for (const cause of [undefined, '  ', 7]) {
      assert.throws(() => desk.submit(press(command, { cause })), new RequestRefused('how the run ended is required'))
    }
  }
  for (const over of [{ cause: 'withdrawn' }, { by_run: 'later' }, { by_ref: 'abc123' }]) {
    assert.throws(() => desk.submit(press('retry', over)), new RequestRefused('only Stop and Close say how a run ended'))
  }
  for (const over of [{ by_run: 7 }, { by_ref: ' ' }]) {
    assert.throws(() => desk.submit(press('stop', over)), new RequestRefused('a citation is a run id or a commit'))
  }
  assert.deepEqual(calls(), [])
})

test('a verb that refuses answers with its own words, verbatim, and nothing is retried', async () => {
  const words = 'error: run concluded: the journal moved beneath the conclusion; something is still driving this run'
  const { desk, calls } = deskWith([
    { match: ['runs', 'inspect'], responses: [json(runViewDoc())] },
    { match: ['runs', 'conclude'], responses: [{ stderr: `${words}\n`, code: 1 }] },
  ])
  assert.deepEqual(await desk.submit(press('conclude')), { command: 'conclude', outcome: 'refused', text: words })
  assert.equal(calls().filter((argv) => argv.startsWith('runs conclude')).length, 1)
})

test('a command the fresh view refuses is answered with Brokkr’s text and never invoked', async () => {
  const { desk, calls } = deskWith([{ match: ['runs', 'inspect'], responses: [json(runViewDoc())] }])
  const outcome = await desk.submit(press('resume'))
  assert.deepEqual([outcome.outcome, outcome.text], ['refused', 'refused operator resume'])
  assert.deepEqual(calls(), [inspect])
})

test('a lost answer is reconciled from the record by command id, and nothing is resent', async () => {
  const accepted = runViewDoc({ journal: [journalRow(13, 'operator/commanded', { command: 'stop' }), journalRow(14, 'operator/accepted', { reason: `the owner-only change landed${TAG}` })] })
  const { desk, calls } = deskWith(
    [
      { match: ['runs', 'inspect'], responses: [json(runViewDoc()), json(accepted)] },
      { match: ['runs', 'operator', 'stop'], responses: [{ sleep_ms: 3000 }] },
    ],
    { timeoutMs: 1000 },
  )
  assert.deepEqual(await desk.submit(press('stop')), { command: 'stop', outcome: 'done' })
  assert.deepEqual(calls().filter((argv) => argv.startsWith('runs operator')).length, 1)
  assert.equal(calls().at(-1), inspect)
})

test('an answer past the output bound is never done: with no trace in the record it is not sent', async () => {
  const { desk, calls } = deskWith(
    [
      { match: ['runs', 'inspect'], responses: [json(runViewDoc())] },
      { match: ['runs', 'operator', 'stop'], responses: [{ bytes: 200_000 }] },
    ],
    { maxBytes: 64 * 1024 },
  )
  const outcome = await desk.submit(press('stop'))
  assert.deepEqual([outcome.outcome, outcome.why], ['not_sent', 'unconfirmed'])
  assert.deepEqual(calls().filter((argv) => argv.startsWith('runs operator')).length, 1)
})

test('a timeout whose record cannot be read stays checking, and a repeat re-reads without resending', async () => {
  const { desk, calls } = deskWith(
    [
      { match: ['runs', 'inspect'], responses: [json(runViewDoc()), { sleep_ms: 3000 }, json(runViewDoc())] },
      { match: ['runs', 'operator', 'stop'], responses: [{ sleep_ms: 3000 }] },
    ],
    { timeoutMs: 1000 },
  )
  assert.deepEqual(await desk.submit(press('stop')), { command: 'stop', outcome: 'checking' })
  const again = await desk.submit(press('stop'))
  assert.deepEqual([again.outcome, again.why], ['not_sent', 'unconfirmed'])
  assert.equal(calls().filter((argv) => argv.startsWith('runs operator')).length, 1)
})

test('with no override, a retry resumes under the recipe the run’s start recorded', async () => {
  const { desk, calls } = deskWith(
    [
      { match: ['runs', 'inspect'], responses: [json(runViewDoc())] },
      { match: ['runs', 'operator', 'retry'], responses: [{ stdout: 'accepted' }] },
      { match: ['resume'], responses: [{ sleep_ms: 2000 }] },
    ],
    { resume: { kind: 'none' } },
  )
  const outcome = await desk.submit(press('retry'))
  assert.deepEqual(outcome, { command: 'retry', outcome: 'done', stage: 'resume' })
  assert.equal(calls().at(-1), `resume --run=${RUN} ${DB} --recipe=triage --repo=/work/brokkr --no-view`)
})

test('a retry is not sent when neither an override nor the run’s start names a recipe', async () => {
  const { desk, calls } = deskWith([{ match: ['runs', 'inspect'], responses: [json(runViewDoc({ recipe: null }))] }], { resume: { kind: 'none' } })
  const outcome = await desk.submit(press('retry'))
  assert.deepEqual([outcome.outcome, outcome.why], ['not_sent', 'resume_unconfigured'])
  assert.deepEqual(calls(), [inspect])
})

test('an override names the bundle every run is resumed under, over the run’s own recipe', async () => {
  const { desk, calls } = deskWith(
    [
      { match: ['runs', 'inspect'], responses: [json(runViewDoc())] },
      { match: ['runs', 'operator', 'retry'], responses: [{ stdout: 'accepted' }] },
      { match: ['resume'], responses: [{ sleep_ms: 2000 }] },
    ],
    { resume: { kind: 'bundle', path: '/bundles/night' } },
  )
  await desk.submit(press('retry'))
  assert.equal(calls().at(-1), `resume --run=${RUN} ${DB} --bundle=/bundles/night --repo=/work/brokkr --no-view`)
})

test('a run the fleet does not list is not sent and nothing is read', async () => {
  const { desk, calls } = deskWith([])
  assert.deepEqual(await desk.submit(press('stop', { run_id: 'someone-else' })), { command: 'stop', outcome: 'not_sent', why: 'unknown_run' })
  assert.deepEqual(calls(), [])
})
