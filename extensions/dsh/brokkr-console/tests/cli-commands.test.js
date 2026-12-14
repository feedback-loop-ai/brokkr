// Contract between the console's argv builders (`brokkrOf` and `toolsOf`) and
// the brokkr CLI command tree. Every command path and sample argv recorded in
// `support/console-commands.json` is verified here against what the console
// actually invokes, and in `brokkr-cli`'s `cli_reference_tests::console_tests`
// against clap's own `Cli` tree, so a move on either side breaks CI.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'

import { brokkrOf } from '../lib/host/brokkr.js'
import { toolsOf } from '../lib/host/tools.js'
import { oneRow, pasted, realmsDoc, windowOf } from './support/poller.js'
import { analyticsDoc, fleetDoc, graphDoc, json, row, runViewDoc, stubBrokkr } from './support/world.js'

const RUN = row().run_id
const TARGET = { run_id: RUN, journal: '/hearths/brokkr/forge.db' }
const SEAT = 'seat-security-1'
const MANIFEST = JSON.parse(readFileSync(new URL('./support/console-commands.json', import.meta.url), 'utf8'))

const pathOf = (argv) => argv.filter((word) => !word.startsWith('-'))

const RULES = [
  { match: ['runs', `--run=${RUN}`], responses: [json(oneRow(row()))] },
  { match: ['runs', '--limit=100'], responses: [json(windowOf([row()], null))] },
  { match: ['runs'], responses: [json(fleetDoc([['brokkr', [row()]]]))] },
  { match: ['runs', 'inspect'], responses: [json(runViewDoc())] },
  { match: ['queue', 'list'], responses: [json([])] },
  { match: ['runs', 'muninn', 'list'], responses: [json([])] },
  { match: ['system', 'realms'], responses: [json(realmsDoc(['brokkr']))] },
  { match: ['runs', 'transcript'], responses: [json({ schema: 'brokkr.transcript/v1', run_id: RUN, seat: SEAT, turns: [], truncated: false, unavailable: null, full_session: null })] },
  { match: ['stats', 'analytics'], responses: [json(analyticsDoc())] },
  { match: ['stats', 'graph'], responses: [json(graphDoc())] },
  { match: ['runs', 'operator', 'retry'], responses: [{ stdout: 'accepted\n' }] },
  { match: ['runs', 'operator', 'stop'], responses: [{ stdout: 'accepted\n' }] },
  { match: ['runs', 'conclude'], responses: [{ stdout: 'concluded\n' }] },
  { match: ['resume'], responses: [{ stdout: '' }] },
]

test('every brokkrOf method and assistant read tool matches support/console-commands.json', async () => {
  const stub = stubBrokkr(RULES)
  const brokkr = brokkrOf(stub.config)
  const bundleStub = stubBrokkr(RULES, { resume: { kind: 'bundle', path: '/bundles/self' } })
  const bundleBrokkr = brokkrOf(bundleStub.config)

  // Every exported method of `brokkrOf` must be exercised below.
  assert.deepEqual(Object.keys(brokkr).sort(), [
    'analytics',
    'command',
    'fleet',
    'fleetPage',
    'graph',
    'inspect',
    'inspectHint',
    'muninn',
    'queue',
    'realms',
    'resume',
    'runRow',
    'transcript',
  ])

  const recorded = []
  const capture = async (name, invoke, source = stub) => {
    const before = source.calls().length
    await invoke()
    const added = source.calls().slice(before)
    assert.ok(added.length >= 1, `${name} invoked brokkr`)
    const argv = added.at(-1)
    recorded.push({ name, path: pathOf(argv), argv })
  }

  await capture('brokkr.fleet', () => brokkr.fleet())
  await capture('brokkr.fleetPage', () => brokkr.fleetPage(TARGET.journal, `needs-you:1:${RUN}`))
  await capture('brokkr.runRow', () => brokkr.runRow(TARGET))
  await capture('brokkr.inspect', () => brokkr.inspect(TARGET))
  const hintArgv = pasted(brokkr.inspectHint(TARGET))
  recorded.push({ name: 'brokkr.inspectHint', path: pathOf(hintArgv), argv: hintArgv })
  await capture('brokkr.queue', () => brokkr.queue())
  await capture('brokkr.muninn', () => brokkr.muninn())
  await capture('brokkr.realms', () => brokkr.realms())
  await capture('brokkr.transcript', () => brokkr.transcript(TARGET, SEAT))
  await capture('brokkr.analytics', () => brokkr.analytics('7d', 'brokkr'))
  await capture('brokkr.graph', () => brokkr.graph('brokkr', 'self', '7d'))
  await capture('brokkr.command.retry', () => brokkr.command(TARGET, 'retry', 'retry after fix'))
  await capture('brokkr.command.stop.superseded', () => brokkr.command(TARGET, 'stop', 'replaced', { cause: 'superseded', by_run: 'later-run-0a1b2c3d' }))
  await capture('brokkr.command.stop.delivered', () => brokkr.command(TARGET, 'stop', 'landed', { cause: 'delivered-elsewhere', by_ref: 'abc1234' }))
  await capture('brokkr.command.conclude.superseded', () => brokkr.command(TARGET, 'conclude', 'replaced', { cause: 'superseded', by_run: 'later-run-0a1b2c3d' }))
  await capture('brokkr.command.conclude.delivered', () => brokkr.command(TARGET, 'conclude', 'landed', { cause: 'delivered-elsewhere', by_ref: 'abc1234' }))
  await capture('brokkr.resume.recipe', () => brokkr.resume(TARGET, { recipe: 'self', worktree: '/work/brokkr' }, 'resume-recipe'))
  await capture('brokkr.resume.bundle', () => bundleBrokkr.resume(TARGET, { recipe: null, worktree: null }, 'resume-bundle'), bundleStub)

  const tools = new Map(toolsOf({ config: stub.config, brokkr }).map((definition) => [definition.name, definition]))
  assert.deepEqual([...tools.keys()].sort(), ['brokkr_inspect', 'brokkr_queue', 'brokkr_runs', 'brokkr_suggest', 'brokkr_transcript'])
  await capture('tool.brokkr_runs', () => tools.get('brokkr_runs').execute({}))
  await capture('tool.brokkr_inspect', () => tools.get('brokkr_inspect').execute({ run: RUN }))
  await capture('tool.brokkr_queue', () => tools.get('brokkr_queue').execute({}))
  await capture('tool.brokkr_transcript', () => tools.get('brokkr_transcript').execute({ run: RUN, seat: SEAT }))

  assert.deepEqual(recorded, MANIFEST)
})
